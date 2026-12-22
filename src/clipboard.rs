use anyhow::{anyhow, Context, Result};
use arboard::{Clipboard, ImageData};
use image::codecs::png::PngEncoder;
use image::{ExtendedColorType, ImageEncoder};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;
use tracing::{debug, error, info, warn};

use crate::config::SharedConfig;
use crate::security::{detect_active_app, is_password_manager_hint};
use crate::storage::{ClipboardEntry, ContentType, Storage};

#[derive(Debug, Clone)]
pub enum ClipboardEvent {
    Changed,
}

#[derive(Debug)]
enum ClipboardCommand {
    SetText(String),
    SetImage(Vec<u8>),
    SetFiles(Vec<String>),
    Shutdown,
}

/// Cloneable handle to send clipboard write/shutdown commands to the persistent
/// clipboard owner thread. Keeping the `arboard::Clipboard` instance alive inside
/// that thread ensures Wayland clipboard ownership is not immediately dropped.
#[derive(Clone)]
pub struct ClipboardHandle {
    tx: Sender<ClipboardCommand>,
}

impl ClipboardHandle {
    pub fn set_text(&self, text: String) -> Result<()> {
        self.tx
            .send(ClipboardCommand::SetText(text))
            .map_err(|_| anyhow!("Clipboard worker thread is no longer running"))
    }

    pub fn set_image_png(&self, png_bytes: Vec<u8>) -> Result<()> {
        self.tx
            .send(ClipboardCommand::SetImage(png_bytes))
            .map_err(|_| anyhow!("Clipboard worker thread is no longer running"))
    }

    pub fn set_files(&self, paths: Vec<String>) -> Result<()> {
        self.tx
            .send(ClipboardCommand::SetFiles(paths))
            .map_err(|_| anyhow!("Clipboard worker thread is no longer running"))
    }

    pub fn copy_entry(&self, entry: &ClipboardEntry) -> Result<()> {
        match entry.content_type {
            ContentType::Text => self.set_text(entry.content.clone()),
            ContentType::Image => {
                let data = entry
                    .image_data
                    .clone()
                    .context("Missing PNG image bytes for clipboard entry")?;
                self.set_image_png(data)
            }
            ContentType::File => {
                let paths: Vec<String> = entry
                    .content
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .collect();
                if paths.is_empty() {
                    self.set_text(entry.content.clone())
                } else {
                    self.set_files(paths)
                }
            }
        }
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(ClipboardCommand::Shutdown);
    }
}

pub struct ClipboardMonitor {
    storage: Storage,
    config: SharedConfig,
}

impl ClipboardMonitor {
    pub fn new(storage: Storage, config: SharedConfig) -> Self {
        Self { storage, config }
    }

    pub fn start(&self, event_tx: Sender<ClipboardEvent>) -> ClipboardHandle {
        let storage = self.storage.clone();
        let config = self.config.clone();
        let (cmd_tx, cmd_rx) = mpsc::channel::<ClipboardCommand>();

        thread::spawn(move || {
            let wayland_session = std::env::var_os("WAYLAND_DISPLAY").is_some();
            let has_wl_paste = wayland_session && command_exists("wl-paste");
            let has_wl_copy = wayland_session && command_exists("wl-copy");

            info!(
                "Clipboard monitor started (wayland={}, wl-paste={}, wl-copy={})",
                wayland_session, has_wl_paste, has_wl_copy
            );

            let mut clipboard = match Clipboard::new() {
                Ok(c) => c,
                Err(e) => {
                    error!("Failed to initialize clipboard: {}", e);
                    return;
                }
            };

            let mut last_text_hash: Option<String> = None;
            let mut last_image_hash: Option<String> = None;
            let mut last_file_hash: Option<String> = None;

            loop {
                let (poll_interval, max_entries, ignore_pw) = {
                    let cfg = config.read().unwrap();
                    (
                        Duration::from_millis(cfg.poll_interval_ms),
                        cfg.max_entries,
                        cfg.ignore_password_managers,
                    )
                };

                match cmd_rx.recv_timeout(poll_interval) {
                    Ok(ClipboardCommand::SetText(text)) => {
                        let hash = compute_sha256_hex(text.as_bytes());
                        if let Err(e) = clipboard.set_text(text) {
                            error!("Failed to set clipboard text: {}", e);
                        } else {
                            last_text_hash = Some(hash);
                        }
                        continue;
                    }
                    Ok(ClipboardCommand::SetImage(png_bytes)) => {
                        match decode_png_to_rgba(&png_bytes) {
                            Ok((width, height, rgba)) => {
                                let hash = compute_image_hash(width, height, &rgba);
                                let img_data = ImageData {
                                    width,
                                    height,
                                    bytes: Cow::Owned(rgba),
                                };
                                if let Err(e) = clipboard.set_image(img_data) {
                                    error!("Failed to set clipboard image: {}", e);
                                } else {
                                    last_image_hash = Some(hash);
                                }
                            }
                            Err(e) => error!("Failed to decode stored PNG image: {}", e),
                        }
                        continue;
                    }
                    Ok(ClipboardCommand::SetFiles(paths)) => {
                        let normalized = paths.join("\n");
                        let hash = compute_sha256_hex(normalized.as_bytes());
                        if has_wl_copy {
                            let uri_list = paths_to_uri_list(&paths);
                            if let Err(e) = wl_copy_mime("text/uri-list", uri_list.as_bytes()) {
                                warn!("wl-copy text/uri-list failed, falling back to text: {}", e);
                                if let Err(err) = clipboard.set_text(normalized) {
                                    error!("Failed to set fallback file text: {}", err);
                                }
                            }
                        } else if let Err(e) = clipboard.set_text(normalized) {
                            error!("Failed to set file paths as text: {}", e);
                        }
                        last_file_hash = Some(hash);
                        continue;
                    }
                    Ok(ClipboardCommand::Shutdown) => {
                        info!("Clipboard monitor shutting down");
                        break;
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        info!("Clipboard command channel disconnected, stopping monitor");
                        break;
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                }

                // 1. Check Wayland MIME metadata (password manager hint + file URI lists)
                if has_wl_paste {
                    if let Some(types) = wl_paste_list_types() {
                        if ignore_pw
                            && types
                                .iter()
                                .any(|t| t.eq_ignore_ascii_case("x-kde-passwordManagerHint"))
                        {
                            if let Some(hint) = wl_paste_type("x-kde-passwordManagerHint") {
                                if is_password_manager_hint(&hint) {
                                    debug!("Skipping secret clipboard entry (x-kde-passwordManagerHint)");
                                    continue;
                                }
                            }
                        }

                        if types
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case("text/uri-list"))
                        {
                            if let Some(uri_raw) = wl_paste_type("text/uri-list") {
                                let paths = parse_uri_list(&uri_raw);
                                if !paths.is_empty() {
                                    let content = paths.join("\n");
                                    let hash = compute_sha256_hex(content.as_bytes());
                                    if last_file_hash.as_deref() != Some(hash.as_str()) {
                                        last_file_hash = Some(hash.clone());
                                        if let Some(source_app) =
                                            check_active_app_exclusion(&config)
                                        {
                                            save_and_notify(
                                                &storage,
                                                &event_tx,
                                                max_entries,
                                                ContentType::File,
                                                &content,
                                                &hash,
                                                None,
                                                source_app.as_deref(),
                                            );
                                        }
                                    }
                                    continue;
                                }
                            }
                        }
                    }
                }

                // 2. Check text clipboard
                if let Ok(text) = clipboard.get_text() {
                    if !text.is_empty() {
                        let hash = compute_sha256_hex(text.as_bytes());
                        if last_text_hash.as_deref() != Some(hash.as_str()) {
                            last_text_hash = Some(hash.clone());
                            if let Some(source_app) = check_active_app_exclusion(&config) {
                                save_and_notify(
                                    &storage,
                                    &event_tx,
                                    max_entries,
                                    ContentType::Text,
                                    &text,
                                    &hash,
                                    None,
                                    source_app.as_deref(),
                                );
                            }
                        }
                    }
                }

                // 3. Check image clipboard (hash raw RGBA first, encode to PNG only when new)
                if let Ok(img) = clipboard.get_image() {
                    let hash = compute_image_hash(img.width, img.height, &img.bytes);
                    if last_image_hash.as_deref() != Some(hash.as_str()) {
                        last_image_hash = Some(hash.clone());
                        if let Some(source_app) = check_active_app_exclusion(&config) {
                            match storage.find_by_hash(&hash, ContentType::Image) {
                                Ok(Some(existing_id)) => {
                                    debug!("Bumping existing image entry {}", existing_id);
                                    if let Err(e) = storage.touch_entry(existing_id) {
                                        warn!("Failed to touch image entry: {}", e);
                                    } else {
                                        let _ = event_tx.send(ClipboardEvent::Changed);
                                    }
                                }
                                Ok(None) => {
                                    match encode_rgba_to_png(img.width, img.height, &img.bytes) {
                                        Ok(png_bytes) => {
                                            let label = format!("image_{}x{}", img.width, img.height);
                                            save_and_notify(
                                                &storage,
                                                &event_tx,
                                                max_entries,
                                                ContentType::Image,
                                                &label,
                                                &hash,
                                                Some(png_bytes),
                                                source_app.as_deref(),
                                            );
                                        }
                                        Err(e) => error!("Failed to encode clipboard image to PNG: {}", e),
                                    }
                                }
                                Err(e) => warn!("Image duplicate check failed: {}", e),
                            }
                        }
                    }
                }
            }
        });

        ClipboardHandle { tx: cmd_tx }
    }
}

/// Returns `Some(source_app_opt)` if the copy should be saved, or `None` if excluded.
fn check_active_app_exclusion(config: &SharedConfig) -> Option<Option<String>> {
    let source_app = detect_active_app();
    if let Some(ref app) = source_app {
        let excluded = config.read().unwrap().is_excluded(app);
        if excluded {
            debug!("Skipping clipboard content from excluded app '{}'", app);
            return None;
        }
    }
    Some(source_app)
}

#[allow(clippy::too_many_arguments)]
fn save_and_notify(
    storage: &Storage,
    event_tx: &Sender<ClipboardEvent>,
    max_entries: usize,
    content_type: ContentType,
    content: &str,
    content_hash: &str,
    image_data: Option<Vec<u8>>,
    source_app: Option<&str>,
) {
    match storage.find_by_hash(content_hash, content_type) {
        Ok(Some(existing_id)) => {
            debug!("Bumping existing {:?} entry {}", content_type, existing_id);
            if let Err(e) = storage.touch_entry(existing_id) {
                warn!("Failed to touch existing entry: {}", e);
            } else {
                let _ = event_tx.send(ClipboardEvent::Changed);
            }
        }
        Ok(None) => {
            if let Err(e) = storage.add_entry(
                content_type,
                content,
                Some(content_hash),
                image_data,
                source_app,
            ) {
                error!("Failed to save {:?} entry: {}", content_type, e);
            } else {
                let _ = event_tx.send(ClipboardEvent::Changed);
                if let Err(e) = storage.cleanup_old(max_entries) {
                    warn!("Cleanup failed: {}", e);
                }
            }
        }
        Err(e) => warn!("Duplicate check failed: {}", e),
    }
}

pub fn compute_sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub fn compute_image_hash(width: usize, height: usize, rgba: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update((width as u64).to_le_bytes());
    hasher.update((height as u64).to_le_bytes());
    hasher.update(rgba);
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

pub fn encode_rgba_to_png(width: usize, height: usize, rgba: &[u8]) -> Result<Vec<u8>> {
    let w = u32::try_from(width).context("Image width exceeds u32")?;
    let h = u32::try_from(height).context("Image height exceeds u32")?;
    let expected = width
        .checked_mul(height)
        .and_then(|px| px.checked_mul(4))
        .context("Image dimensions overflow")?;
    if rgba.len() != expected {
        return Err(anyhow!(
            "Invalid RGBA buffer length: expected {}, got {}",
            expected,
            rgba.len()
        ));
    }

    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);
    encoder
        .write_image(rgba, w, h, ExtendedColorType::Rgba8)
        .context("Failed to encode PNG")?;
    Ok(out)
}

pub fn decode_png_to_rgba(png_bytes: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
    let img = image::load_from_memory(png_bytes).context("Failed to decode PNG image")?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok((width as usize, height as usize, rgba.into_raw()))
}

/// Parse a `text/uri-list` payload into local filesystem paths.
pub fn parse_uri_list(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|line| {
            let path = line
                .strip_prefix("file://localhost")
                .or_else(|| line.strip_prefix("file://"))?;
            let decoded = percent_decode(path);
            if decoded.is_empty() {
                None
            } else {
                Some(decoded)
            }
        })
        .collect()
}

/// Format local filesystem paths as a `text/uri-list` payload.
pub fn paths_to_uri_list(paths: &[String]) -> String {
    let mut out = String::new();
    for path in paths {
        out.push_str("file://");
        out.push_str(&percent_encode_path(path));
        out.push_str("\r\n");
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for &b in path.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char);
            }
            _ => {
                use std::fmt::Write;
                let _ = write!(&mut out, "%{b:02X}");
            }
        }
    }
    out
}

fn command_exists(name: &str) -> bool {
    Command::new("which")
        .arg(name)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

fn wl_paste_list_types() -> Option<Vec<String>> {
    let output = Command::new("wl-paste")
        .arg("--list-types")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let types = String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty())
        .collect();
    Some(types)
}

fn wl_paste_type(mime: &str) -> Option<String> {
    let output = Command::new("wl-paste")
        .args(["--type", mime, "--no-newline"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn wl_copy_mime(mime: &str, data: &[u8]) -> Result<()> {
    let mut child = Command::new("wl-copy")
        .args(["--type", mime])
        .stdin(Stdio::piped())
        .spawn()
        .context("Failed to spawn wl-copy")?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(data).context("Failed to write to wl-copy")?;
    }
    let status = child.wait().context("Failed waiting for wl-copy")?;
    if !status.success() {
        return Err(anyhow!("wl-copy exited with status {}", status));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_roundtrip_rgba() {
        let width = 2;
        let height = 2;
        let rgba: Vec<u8> = vec![
            255, 0, 0, 255,   // red
            0, 255, 0, 255,   // green
            0, 0, 255, 255,   // blue
            255, 255, 0, 128, // yellow translucent
        ];

        let png = encode_rgba_to_png(width, height, &rgba).unwrap();
        assert!(png.starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

        let (dw, dh, decoded) = decode_png_to_rgba(&png).unwrap();
        assert_eq!(dw, width);
        assert_eq!(dh, height);
        assert_eq!(decoded, rgba);
    }

    #[test]
    fn png_encode_rejects_wrong_buffer_len() {
        assert!(encode_rgba_to_png(2, 2, &[0u8; 3]).is_err());
    }

    #[test]
    fn image_hash_includes_dimensions() {
        let px = vec![0u8; 24]; // 2x3 or 3x2 RGBA
        assert_ne!(compute_image_hash(2, 3, &px), compute_image_hash(3, 2, &px));
    }

    #[test]
    fn uri_list_parse_and_format_roundtrip() {
        let raw = "# comment\r\nfile:///home/thibo/Mon%20fichier%20%C3%A9t%C3%A9.pdf\r\nfile://localhost/tmp/a.png\r\n";
        let paths = parse_uri_list(raw);
        assert_eq!(
            paths,
            vec!["/home/thibo/Mon fichier été.pdf", "/tmp/a.png"]
        );

        let encoded = paths_to_uri_list(&paths);
        assert_eq!(parse_uri_list(&encoded), paths);
    }
}

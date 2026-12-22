use anyhow::{Context, Result};
use arboard::Clipboard;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;
use tracing::{debug, error, info, warn};

use crate::config::Config;
use crate::storage::{ContentType, Storage};

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub enum ClipboardEvent {
    Text(String),
    Image(Vec<u8>),
}

pub struct ClipboardMonitor {
    storage: Storage,
    config: Config,
}

impl ClipboardMonitor {
    pub fn new(storage: Storage, config: Config) -> Self {
        Self { storage, config }
    }

    pub fn start(&self, event_tx: Sender<ClipboardEvent>) {
        let storage = self.storage.clone();
        let config = self.config.clone();
        let poll_interval = Duration::from_millis(config.poll_interval_ms);

        thread::spawn(move || {
            info!("Clipboard monitor started (polling every {:?})", poll_interval);
            let mut clipboard = match Clipboard::new() {
                Ok(c) => c,
                Err(e) => {
                    error!("Failed to initialize clipboard: {}", e);
                    return;
                }
            };

            let mut last_text_hash: Option<u64> = None;
            let mut last_image_hash: Option<u64> = None;

            loop {
                thread::sleep(poll_interval);

                // Check text clipboard
                if let Ok(text) = clipboard.get_text() {
                    if !text.is_empty() {
                        let hash = compute_hash(text.as_bytes());
                        if last_text_hash != Some(hash) {
                            last_text_hash = Some(hash);
                            debug!("New text clipboard content ({} bytes)", text.len());

                            match storage.is_duplicate(&text, &ContentType::Text) {
                                Ok(true) => {
                                    debug!("Skipping duplicate text entry");
                                }
                                Ok(false) => {
                                    if let Err(e) = storage.add_entry(
                                        ContentType::Text,
                                        &text,
                                        None,
                                        None,
                                    ) {
                                        error!("Failed to save text entry: {}", e);
                                    } else {
                                        let _ = event_tx.send(ClipboardEvent::Text(text));
                                        if let Err(e) = storage.cleanup_old(config.max_entries) {
                                            warn!("Cleanup failed: {}", e);
                                        }
                                    }
                                }
                                Err(e) => warn!("Duplicate check failed: {}", e),
                            }
                        }
                    }
                }

                // Check image clipboard
                if let Ok(img) = clipboard.get_image() {
                    let img_bytes = img.bytes.into_owned();
                    let hash = compute_hash(&img_bytes);
                    if last_image_hash != Some(hash) {
                        last_image_hash = Some(hash);
                        debug!("New image clipboard content ({} bytes)", img_bytes.len());

                        if let Err(e) = storage.add_entry(
                            ContentType::Image,
                            &format!("image_{}x{}", img.width, img.height),
                            Some(img_bytes.clone()),
                            None,
                        ) {
                            error!("Failed to save image entry: {}", e);
                        } else {
                            let _ = event_tx.send(ClipboardEvent::Image(img_bytes));
                            if let Err(e) = storage.cleanup_old(config.max_entries) {
                                warn!("Cleanup failed: {}", e);
                            }
                        }
                    }
                }
            }
        });
    }
}

fn compute_hash(data: &[u8]) -> u64 {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    data.hash(&mut hasher);
    hasher.finish()
}

/// Set the system clipboard to the given text
pub fn set_clipboard_text(text: &str) -> Result<()> {
    let mut clipboard = Clipboard::new().context("Failed to access clipboard")?;
    clipboard
        .set_text(text.to_string())
        .context("Failed to set clipboard text")?;
    Ok(())
}

/// Set the system clipboard to the given image bytes (PNG)
pub fn set_clipboard_image(bytes: Vec<u8>) -> Result<()> {
    let img = image::load_from_memory(&bytes).context("Failed to decode image")?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut clipboard = Clipboard::new().context("Failed to access clipboard")?;
    let img_data = arboard::ImageData {
        width: width as usize,
        height: height as usize,
        bytes: std::borrow::Cow::Owned(rgba.into_raw()),
    };
    clipboard
        .set_image(img_data)
        .context("Failed to set clipboard image")?;
    Ok(())
}

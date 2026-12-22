use anyhow::{anyhow, Context, Result};
use std::process::Command;

const MEDIA_KEYS_SCHEMA: &str = "org.gnome.settings-daemon.plugins.media-keys";
const CUSTOM_KEY_SCHEMA: &str =
    "org.gnome.settings-daemon.plugins.media-keys.custom-keybinding";
const CUSTOM_KEY_PATH: &str =
    "/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/superclipy/";

pub fn is_gnome_desktop() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP")
        .map(|v| v.to_uppercase().contains("GNOME"))
        .unwrap_or(false)
}

pub fn gsettings_available() -> bool {
    Command::new("gsettings")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Read the currently configured GNOME custom keybinding for SuperClipy, if any.
pub fn get_gnome_shortcut() -> Option<String> {
    let schema = format!("{CUSTOM_KEY_SCHEMA}:{CUSTOM_KEY_PATH}");
    let output = Command::new("gsettings")
        .args(["get", &schema, "binding"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let val = String::from_utf8_lossy(&output.stdout)
        .trim()
        .trim_matches('\'')
        .to_string();
    if val.is_empty() {
        None
    } else {
        Some(val)
    }
}

/// Register (or update) a GNOME custom shortcut invoking `<exec> --toggle`.
pub fn install_gnome_shortcut(binding: &str, command: &str) -> Result<()> {
    let binding = binding.trim();
    if binding.is_empty() {
        return Err(anyhow!("Le raccourci ne peut pas être vide"));
    }

    let get_list = Command::new("gsettings")
        .args(["get", MEDIA_KEYS_SCHEMA, "custom-keybindings"])
        .output()
        .context("Impossible d'exécuter gsettings")?;
    if !get_list.status.success() {
        return Err(anyhow!(
            "gsettings a échoué : {}",
            String::from_utf8_lossy(&get_list.stderr).trim()
        ));
    }

    let mut paths = parse_gsettings_list(&String::from_utf8_lossy(&get_list.stdout));
    if !paths.iter().any(|p| p == CUSTOM_KEY_PATH) {
        paths.push(CUSTOM_KEY_PATH.to_string());
        run_gsettings(&[
            "set",
            MEDIA_KEYS_SCHEMA,
            "custom-keybindings",
            &format_gsettings_list(&paths),
        ])?;
    }

    let schema = format!("{CUSTOM_KEY_SCHEMA}:{CUSTOM_KEY_PATH}");
    run_gsettings(&["set", &schema, "name", "SuperClipy"])?;
    run_gsettings(&["set", &schema, "command", command])?;
    run_gsettings(&["set", &schema, "binding", binding])?;
    Ok(())
}

/// Remove the SuperClipy GNOME custom shortcut if present.
pub fn remove_gnome_shortcut() -> Result<()> {
    let get_list = Command::new("gsettings")
        .args(["get", MEDIA_KEYS_SCHEMA, "custom-keybindings"])
        .output()
        .context("Impossible d'exécuter gsettings")?;
    if !get_list.status.success() {
        return Err(anyhow!(
            "gsettings a échoué : {}",
            String::from_utf8_lossy(&get_list.stderr).trim()
        ));
    }

    let mut paths = parse_gsettings_list(&String::from_utf8_lossy(&get_list.stdout));
    paths.retain(|p| p != CUSTOM_KEY_PATH);
    run_gsettings(&[
        "set",
        MEDIA_KEYS_SCHEMA,
        "custom-keybindings",
        &format_gsettings_list(&paths),
    ])?;

    let schema = format!("{CUSTOM_KEY_SCHEMA}:{CUSTOM_KEY_PATH}");
    let _ = run_gsettings(&["reset-recursively", &schema]);
    Ok(())
}

fn run_gsettings(args: &[&str]) -> Result<()> {
    let output = Command::new("gsettings")
        .args(args)
        .output()
        .context("Impossible d'exécuter gsettings")?;
    if !output.status.success() {
        return Err(anyhow!(
            "gsettings {:?} a échoué : {}",
            args,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

/// Parse a GVariant string array output from `gsettings get`, e.g. `['a', 'b']` or `@as []`.
pub fn parse_gsettings_list(raw: &str) -> Vec<String> {
    let trimmed = raw.trim();
    let inner = trimmed
        .strip_prefix("@as")
        .map(str::trim)
        .unwrap_or(trimmed);
    let Some(body) = inner.strip_prefix('[').and_then(|s| s.strip_suffix(']')) else {
        return Vec::new();
    };
    body.split(',')
        .map(|s| s.trim().trim_matches('\'').trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Format a list of strings as a GVariant string array literal for `gsettings set`.
pub fn format_gsettings_list(paths: &[String]) -> String {
    if paths.is_empty() {
        "[]".to_string()
    } else {
        let items: Vec<String> = paths.iter().map(|p| format!("'{}'", p)).collect();
        format!("[{}]", items.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gsettings_list_roundtrip() {
        assert!(parse_gsettings_list("@as []").is_empty());
        assert!(parse_gsettings_list("[]").is_empty());

        let parsed = parse_gsettings_list(
            "['/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/custom0/', '/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/superclipy/']",
        );
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[1], CUSTOM_KEY_PATH);

        let formatted = format_gsettings_list(&parsed);
        assert_eq!(parse_gsettings_list(&formatted), parsed);
    }

    #[test]
    fn format_empty_list() {
        assert_eq!(format_gsettings_list(&[]), "[]");
    }
}

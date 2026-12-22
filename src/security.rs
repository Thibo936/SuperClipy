use std::process::Command;

/// Check whether the value of the `x-kde-passwordManagerHint` MIME type indicates a secret.
pub fn is_password_manager_hint(hint_value: &str) -> bool {
    hint_value.trim().eq_ignore_ascii_case("secret")
}

/// Best-effort detection of the currently focused application class / ID.
///
/// Supported natively without extensions:
/// - Hyprland (`hyprctl activewindow -j`)
/// - Sway (`swaymsg -t get_tree`)
/// - X11 / XWayland fallback (`xdotool`, `xprop`)
///
/// GNOME on Wayland intentionally blocks arbitrary clients from querying the
/// active window without a shell extension; in that environment this returns
/// `None` and SuperClipy relies on `x-kde-passwordManagerHint` instead.
pub fn detect_active_app() -> Option<String> {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some() {
        if let Some(app) = detect_hyprland_app() {
            return Some(app);
        }
    }

    if std::env::var_os("SWAYSOCK").is_some() {
        if let Some(app) = detect_sway_app() {
            return Some(app);
        }
    }

    // Only attempt X11 tools when DISPLAY is set (and avoid XWayland when pure Wayland
    // unless X11 really owns focus).
    if std::env::var_os("DISPLAY").is_some() {
        if let Some(app) = detect_x11_app() {
            return Some(app);
        }
    }

    None
}

fn detect_hyprland_app() -> Option<String> {
    let output = Command::new("hyprctl")
        .args(["activewindow", "-j"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_hyprland_class(&stdout)
}

fn detect_sway_app() -> Option<String> {
    let output = Command::new("swaymsg")
        .args(["-t", "get_tree"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_sway_focused_app(&stdout)
}

fn detect_x11_app() -> Option<String> {
    if let Ok(output) = Command::new("xdotool")
        .args(["getactivewindow", "getwindowclassname"])
        .output()
    {
        if output.status.success() {
            let class = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !class.is_empty() {
                return Some(class);
            }
        }
    }

    let id_out = Command::new("xprop")
        .args(["-root", "_NET_ACTIVE_WINDOW"])
        .output()
        .ok()?;
    if !id_out.status.success() {
        return None;
    }
    let window_id = parse_xprop_window_id(&String::from_utf8_lossy(&id_out.stdout))?;
    let class_out = Command::new("xprop")
        .args(["-id", &window_id, "WM_CLASS"])
        .output()
        .ok()?;
    if !class_out.status.success() {
        return None;
    }
    parse_xprop_wm_class(&String::from_utf8_lossy(&class_out.stdout))
}

/// Extract `"class"` (falling back to `"initialClass"`) from `hyprctl activewindow -j`.
pub fn parse_hyprland_class(json: &str) -> Option<String> {
    extract_json_string_field(json, "class")
        .filter(|s| !s.trim().is_empty())
        .or_else(|| extract_json_string_field(json, "initialClass"))
        .filter(|s| !s.trim().is_empty())
}

/// Extract `"app_id"` or `"class"` of the focused node from `swaymsg -t get_tree`.
pub fn parse_sway_focused_app(json: &str) -> Option<String> {
    let focused_idx = json.find("\"focused\": true")?;
    let start = json[..focused_idx].rfind('{').unwrap_or(0);
    let end = json[focused_idx..]
        .find('}')
        .map(|off| focused_idx + off + 1)
        .unwrap_or(json.len());
    let slice = &json[start..end];
    extract_json_string_field(slice, "app_id")
        .filter(|s| !s.trim().is_empty())
        .or_else(|| extract_json_string_field(slice, "class"))
        .filter(|s| !s.trim().is_empty())
}

/// Extract hex window ID from `xprop -root _NET_ACTIVE_WINDOW`.
pub fn parse_xprop_window_id(output: &str) -> Option<String> {
    let token = output.split_whitespace().last()?;
    if token.starts_with("0x") && token != "0x0" {
        Some(token.to_string())
    } else {
        None
    }
}

/// Extract class name from `xprop -id <id> WM_CLASS`.
/// Example: `WM_CLASS(STRING) = "keepassxc", "KeePassXC"` -> `Some("KeePassXC")`
pub fn parse_xprop_wm_class(output: &str) -> Option<String> {
    let rhs = output.split('=').nth(1)?;
    let quoted: Vec<&str> = rhs.split('"').collect();
    if quoted.len() >= 4 && !quoted[3].trim().is_empty() {
        Some(quoted[3].trim().to_string())
    } else if quoted.len() >= 2 && !quoted[1].trim().is_empty() {
        Some(quoted[1].trim().to_string())
    } else {
        None
    }
}

fn extract_json_string_field(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let key_pos = json.find(&needle)?;
    let after_key = &json[key_pos + needle.len()..];
    let colon_pos = after_key.find(':')?;
    let after_colon = after_key[colon_pos + 1..].trim_start();
    if after_colon.starts_with("null") || !after_colon.starts_with('"') {
        return None;
    }
    let rest = &after_colon[1..];
    let mut out = String::new();
    let mut escaped = false;
    for ch in rest.chars() {
        if escaped {
            out.push(ch);
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Some(out);
        } else {
            out.push(ch);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_manager_hint_detection() {
        assert!(is_password_manager_hint("secret"));
        assert!(is_password_manager_hint("SECRET\n"));
        assert!(!is_password_manager_hint(""));
        assert!(!is_password_manager_hint("public"));
    }

    #[test]
    fn parse_hyprland_output() {
        let sample = r#"{
            "address": "0x55a",
            "class": "org.keepassxc.KeePassXC",
            "initialClass": "KeePassXC",
            "title": "Passwords"
        }"#;
        assert_eq!(
            parse_hyprland_class(sample).as_deref(),
            Some("org.keepassxc.KeePassXC")
        );

        let fallback = r#"{"class": "", "initialClass": "Bitwarden"}"#;
        assert_eq!(parse_hyprland_class(fallback).as_deref(), Some("Bitwarden"));
    }

    #[test]
    fn parse_sway_output() {
        let sample = r#"{"name": "root", "nodes": [{"app_id": "firefox", "focused": false}, {"app_id": "org.keepassxc.KeePassXC", "focused": true}]}"#;
        assert_eq!(
            parse_sway_focused_app(sample).as_deref(),
            Some("org.keepassxc.KeePassXC")
        );
    }

    #[test]
    fn parse_xprop_outputs() {
        let id = "_NET_ACTIVE_WINDOW(WINDOW): window id # 0x3a00004";
        assert_eq!(parse_xprop_window_id(id).as_deref(), Some("0x3a00004"));
        assert_eq!(
            parse_xprop_window_id("_NET_ACTIVE_WINDOW(WINDOW): window id # 0x0"),
            None
        );

        let cls = r#"WM_CLASS(STRING) = "keepassxc", "KeePassXC""#;
        assert_eq!(parse_xprop_wm_class(cls).as_deref(), Some("KeePassXC"));
    }
}

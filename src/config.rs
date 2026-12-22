use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub type SharedConfig = Arc<RwLock<Config>>;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    #[serde(default = "default_max_entries")]
    pub max_entries: usize,

    #[serde(default = "default_poll_interval")]
    pub poll_interval_ms: u64,

    #[serde(default = "default_excluded_apps")]
    pub excluded_apps: Vec<String>,

    #[serde(default = "default_ignore_password_managers")]
    pub ignore_password_managers: bool,

    #[serde(default = "default_shortcut")]
    pub shortcut: String,

    #[serde(default)]
    pub ui: UiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UiConfig {
    #[serde(default = "default_ui_width")]
    pub width: i32,

    #[serde(default = "default_ui_height")]
    pub height: i32,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            width: default_ui_width(),
            height: default_ui_height(),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_entries: default_max_entries(),
            poll_interval_ms: default_poll_interval(),
            excluded_apps: default_excluded_apps(),
            ignore_password_managers: default_ignore_password_managers(),
            shortcut: default_shortcut(),
            ui: UiConfig::default(),
        }
    }
}

fn default_max_entries() -> usize {
    1000
}
fn default_poll_interval() -> u64 {
    500
}
fn default_excluded_apps() -> Vec<String> {
    vec![
        "KeePassXC".to_string(),
        "Bitwarden".to_string(),
        "1Password".to_string(),
    ]
}
fn default_ignore_password_managers() -> bool {
    true
}
fn default_shortcut() -> String {
    "<Super><Shift>v".to_string()
}
fn default_ui_width() -> i32 {
    420
}
fn default_ui_height() -> i32 {
    600
}

pub const AUTOSTART_DESKTOP_FILENAME: &str = "superclipy.desktop";

impl Config {
    pub fn config_dir() -> Result<PathBuf> {
        let dir = dirs::config_dir()
            .context("Could not determine config directory")?
            .join("superclipy");
        fs::create_dir_all(&dir).context("Failed to create config directory")?;
        Ok(dir)
    }

    pub fn config_path() -> Result<PathBuf> {
        Ok(Self::config_dir()?.join("config.toml"))
    }

    pub fn load() -> Result<Self> {
        let path = Self::config_path()?;
        Self::load_from(&path)
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        if path.exists() {
            let content = fs::read_to_string(path).context("Failed to read config file")?;
            let mut config: Config =
                toml::from_str(&content).context("Failed to parse config file")?;
            config.validate();
            Ok(config)
        } else {
            let config = Config::default();
            config.save_to(path)?;
            Ok(config)
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path()?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).context("Failed to create config directory")?;
        }
        let mut normalized = self.clone();
        normalized.validate();
        let content = toml::to_string_pretty(&normalized).context("Failed to serialize config")?;
        fs::write(path, content).context("Failed to write config file")?;
        Ok(())
    }

    /// Clamp numeric settings to sane bounds and deduplicate exclusion patterns.
    pub fn validate(&mut self) {
        self.max_entries = self.max_entries.clamp(10, 50_000);
        self.poll_interval_ms = self.poll_interval_ms.clamp(100, 10_000);
        self.ui.width = self.ui.width.clamp(280, 1920);
        self.ui.height = self.ui.height.clamp(300, 1440);
        if self.shortcut.trim().is_empty() {
            self.shortcut = default_shortcut();
        } else {
            self.shortcut = self.shortcut.trim().to_string();
        }

        let mut seen = Vec::<String>::new();
        let mut deduped = Vec::<String>::new();
        for pattern in self.excluded_apps.drain(..) {
            let trimmed = pattern.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_lowercase();
            if !seen.contains(&lower) {
                seen.push(lower);
                deduped.push(trimmed.to_string());
            }
        }
        self.excluded_apps = deduped;
    }

    pub fn is_excluded(&self, app_name: &str) -> bool {
        let app_lower = app_name.to_lowercase();
        self.excluded_apps.iter().any(|pattern| {
            let trimmed = pattern.trim();
            !trimmed.is_empty() && app_lower.contains(&trimmed.to_lowercase())
        })
    }

    pub fn autostart_path() -> Result<PathBuf> {
        let dir = dirs::config_dir()
            .context("Could not determine config directory")?
            .join("autostart");
        Ok(dir.join(AUTOSTART_DESKTOP_FILENAME))
    }

    pub fn is_autostart_enabled() -> bool {
        Self::autostart_path().map(|p| p.exists()).unwrap_or(false)
    }

    pub fn set_autostart_enabled(enabled: bool) -> Result<()> {
        let path = Self::autostart_path()?;
        if enabled {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).context("Failed to create autostart directory")?;
            }
            let exec = std::env::current_exe()
                .ok()
                .and_then(|p| p.to_str().map(|s| s.to_string()))
                .filter(|s| !s.contains("target/debug") && !s.contains("target/release"))
                .unwrap_or_else(|| "superclipy".to_string());
            let desktop_content = format!(
                "[Desktop Entry]\n\
                 Type=Application\n\
                 Name=SuperClipy\n\
                 Comment=Gestionnaire d'historique de presse-papiers\n\
                 Exec={exec}\n\
                 Icon=edit-paste\n\
                 Terminal=false\n\
                 Categories=Utility;GTK;\n\
                 StartupNotify=false\n\
                 X-GNOME-Autostart-enabled=true\n"
            );
            fs::write(&path, desktop_content).context("Failed to write autostart entry")?;
        } else if path.exists() {
            fs::remove_file(&path).context("Failed to remove autostart entry")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_has_no_duplicate_exclusions() {
        let cfg = Config::default();
        assert_eq!(cfg.max_entries, 1000);
        assert_eq!(cfg.poll_interval_ms, 500);
        assert!(cfg.ignore_password_managers);
        assert_eq!(cfg.ui.width, 420);
        assert_eq!(cfg.ui.height, 600);
        assert_eq!(
            cfg.excluded_apps,
            vec!["KeePassXC", "Bitwarden", "1Password"]
        );
    }

    #[test]
    fn is_excluded_is_case_insensitive_and_ignores_blank_patterns() {
        let cfg = Config {
            excluded_apps: vec!["KeePassXC".into(), "  ".into(), "bitwarden".into()],
            ..Config::default()
        };
        assert!(cfg.is_excluded("org.keepassxc.KeePassXC"));
        assert!(cfg.is_excluded("keepassxc"));
        assert!(cfg.is_excluded("Bitwarden Desktop"));
        assert!(!cfg.is_excluded("Firefox"));
    }

    #[test]
    fn validate_clamps_values_and_deduplicates_patterns() {
        let mut cfg = Config {
            max_entries: 0,
            poll_interval_ms: 5,
            excluded_apps: vec![
                "KeePassXC".into(),
                "keepassxc".into(),
                "".into(),
                "  Bitwarden  ".into(),
            ],
            shortcut: "   ".into(),
            ui: UiConfig {
                width: 100,
                height: 5000,
            },
            ..Config::default()
        };
        cfg.validate();
        assert_eq!(cfg.max_entries, 10);
        assert_eq!(cfg.poll_interval_ms, 100);
        assert_eq!(cfg.excluded_apps, vec!["KeePassXC", "Bitwarden"]);
        assert_eq!(cfg.shortcut, "<Super><Shift>v");
        assert_eq!(cfg.ui.width, 280);
        assert_eq!(cfg.ui.height, 1440);
    }

    #[test]
    fn toml_roundtrip_and_backward_compatibility() {
        let tmp = std::env::temp_dir().join(format!(
            "superclipy-config-test-{}.toml",
            std::process::id()
        ));
        let legacy = "max_entries = 250\npoll_interval_ms = 750\nexcluded_apps = [\"1Password\"]\n";
        fs::write(&tmp, legacy).unwrap();

        let loaded = Config::load_from(&tmp).unwrap();
        assert_eq!(loaded.max_entries, 250);
        assert_eq!(loaded.poll_interval_ms, 750);
        assert!(loaded.ignore_password_managers);
        assert_eq!(loaded.ui.width, 420);
        assert_eq!(loaded.ui.height, 600);

        loaded.save_to(&tmp).unwrap();
        let reloaded = Config::load_from(&tmp).unwrap();
        assert_eq!(loaded, reloaded);
        let _ = fs::remove_file(&tmp);
    }
}

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default = "default_max_entries")]
    pub max_entries: usize,

    #[serde(default = "default_poll_interval")]
    pub poll_interval_ms: u64,

    #[serde(default)]
    pub excluded_apps: Vec<String>,

    #[serde(default)]
    pub ui: UiConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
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
            excluded_apps: vec![
                "KeePassXC".to_string(),
                "Bitwarden".to_string(),
                "1Password".to_string(),
                "keepassxc".to_string(),
            ],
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
fn default_ui_width() -> i32 {
    420
}
fn default_ui_height() -> i32 {
    600
}

#[allow(dead_code)]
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
        if path.exists() {
            let content = fs::read_to_string(&path)
                .context("Failed to read config file")?;
            let config: Config = toml::from_str(&content)
                .context("Failed to parse config file")?;
            Ok(config)
        } else {
            let config = Config::default();
            config.save()?;
            Ok(config)
        }
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::config_path()?;
        let content = toml::to_string_pretty(self)
            .context("Failed to serialize config")?;
        fs::write(&path, content)
            .context("Failed to write config file")?;
        Ok(())
    }

    pub fn is_excluded(&self, app_name: &str) -> bool {
        let app_lower = app_name.to_lowercase();
        self.excluded_apps
            .iter()
            .any(|pattern| app_lower.contains(&pattern.to_lowercase()))
    }
}

//! App preferences in ~/.config/lin-mods/config.json.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Config {
    /// "default" or "wallust".
    #[serde(default)]
    pub theme: String,
    /// AppID of the last game opened.
    #[serde(default)]
    pub last_game: Option<u32>,
    /// Interface language: "auto" (empty), or a code of `i18n::LANGS`.
    #[serde(default)]
    pub lang: String,
    /// How big the interface is, in percent (0: the app chooses).
    #[serde(default)]
    pub size: u32,
    /// The app doesn't update itself.
    #[serde(default)]
    pub no_updates: bool,
    /// When it last looked for a new version (seconds since 1970).
    #[serde(default)]
    pub update_checked: u64,
    /// Folder of the downloads, when the user chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downloads: Option<PathBuf>,
    /// Delete each download once it is installed.
    #[serde(default)]
    pub discard_downloads: bool,
    /// Download pages of the Nexus open in the browser, not in a window of the app.
    #[serde(default)]
    pub use_browser: bool,
    /// Pages of the mods the user doesn't want to see in "Browse".
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub hidden: std::collections::BTreeSet<String>,
    /// The help of the first time was shown.
    #[serde(default)]
    pub welcomed: bool,
}

pub fn dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| crate::steam::home().join(".config"))
        .join("lin-mods")
}

fn path() -> PathBuf {
    dir().join("config.json")
}

pub fn load() -> Config {
    fs::read_to_string(path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save(c: &Config) {
    let p = path();
    let _ = fs::create_dir_all(p.parent().unwrap());
    if let Ok(s) = serde_json::to_string_pretty(c) {
        let _ = fs::write(p, s);
    }
}

//! Réglages partagés du navigateur de bureau : ceux qui voyagent entre
//! appareils (thème, recherche, confidentialité…), lus et écrits dans
//! `settings.json`. Les autres (GPU, moteur, dossiers…) restent ici.

use std::path::PathBuf;

use anyhow::{Context, Result};
use titanfox_core::sync::data::SharedSettings;

use crate::settings::SettingsFile;

/// Réglages partagés entre appareils.
pub const SHARED_SETTINGS: &[&str] = &[
    "theme_mode",
    "color",
    "style",
    "contrast",
    "tab_layout",
    "tabs_in_toolbar",
    "tabs_side",
    "tabs_share",
    "after_close",
    "search_engine",
    "custom_search",
    "adblock_enabled",
    "filter_lists",
    "adblock_exceptions",
    "addons",
    "popup_level",
    "popup_sites",
    "restore_session",
    "hibernate_after_minutes",
    "density",
    "bookmarks_bar",
    "bookmarks_bar_folder",
    "bookmarks_bar_labels",
    "search_suggestions",
    "inline_autocomplete",
    "svg_color_fix",
    "default_zoom",
    "zoom_per_site",
    "address_bar_width",
    "home",
    "tab_theme_color",
    "privacy",
    "dark_mode",
    "clear_cache_on_exit",
    "history_retention_days",
    "reader",
    "translate",
];

/// Les réglages du profil de bureau.
pub struct DesktopSettings {
    profile_dir: PathBuf,
}

impl DesktopSettings {
    pub fn new(profile_dir: PathBuf) -> Self {
        Self { profile_dir }
    }
}

impl SharedSettings for DesktopSettings {
    fn read(&self) -> Result<serde_json::Value> {
        let file = SettingsFile::load(&self.profile_dir);
        let all = serde_json::to_value(&file.settings)?;
        let mut shared = serde_json::Map::new();
        for key in SHARED_SETTINGS {
            if let Some(value) = all.get(*key) {
                shared.insert((*key).to_owned(), value.clone());
            }
        }
        Ok(serde_json::Value::Object(shared))
    }

    fn write(&self, shared: &serde_json::Value) -> Result<()> {
        let mut file = SettingsFile::load(&self.profile_dir);
        let mut all = serde_json::to_value(&file.settings)?;
        if let (Some(all), Some(shared)) = (all.as_object_mut(), shared.as_object()) {
            for (key, value) in shared {
                if SHARED_SETTINGS.contains(&key.as_str()) {
                    all.insert(key.clone(), value.clone());
                }
            }
        }
        file.settings = serde_json::from_value(all).context("réglages reçus illisibles")?;
        file.save();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_shared_settings_travel() {
        let profile = std::env::temp_dir().join(format!("titanfox-sync-settings-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let mut file = SettingsFile::load(&profile);
        file.settings.default_zoom = 1.5;
        file.settings.cache_size_mb = 999;
        file.save();
        let bridge = DesktopSettings::new(profile.clone());
        let shared = bridge.read().unwrap();
        assert_eq!(shared["default_zoom"], 1.5);
        assert!(shared.get("cache_size_mb").is_none(), "réglage propre à l'appareil");

        let mut incoming = shared.clone();
        incoming["default_zoom"] = serde_json::json!(0.9);
        incoming["cache_size_mb"] = serde_json::json!(1);
        bridge.write(&incoming).unwrap();
        let after = SettingsFile::load(&profile).settings;
        assert_eq!(after.default_zoom, 0.9);
        assert_eq!(after.cache_size_mb, 999, "jamais écrasé par un autre appareil");
        let _ = std::fs::remove_dir_all(&profile);
    }
}

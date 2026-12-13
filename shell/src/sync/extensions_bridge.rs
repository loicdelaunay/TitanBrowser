//! Extensions synchronisées (collection `extensions`) : celles du Chrome Web
//! Store installées dans le profil, avec leurs réglages synchronisés
//! (`chrome.storage.sync`), lus et écrits par le moteur dans une page de
//! l'extension. Les extensions installées depuis un dossier ne voyagent pas.
//!
//! Réglages : `<profil>/extension-settings/<id>.json` (dernier état lu dans
//! le moteur) et `<id>.pending.json` (reçu d'un autre appareil, à écrire).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Result, ensure};
use serde_json::Value;
use titanfox_core::sync::data::{ExtensionHost, ExtensionItem};

use crate::extensions;

/// Réglages trop gros pour voyager (le Chrome Web Store limite `storage.sync` à 100 Ko).
const MAX_SETTINGS_BYTES: usize = 512 * 1024;

fn dir(profile_dir: &Path) -> PathBuf {
    profile_dir.join("extension-settings")
}

fn read(path: &Path) -> Option<Value> {
    let text = fs::read_to_string(path).ok()?;
    (text.len() <= MAX_SETTINGS_BYTES).then(|| serde_json::from_str(&text).ok()).flatten()
}

fn write(path: &Path, value: &Value) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap_or(path))?;
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec(value)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

/// Derniers réglages connus d'une extension.
pub fn settings(profile_dir: &Path, id: &str) -> Option<Value> {
    read(&dir(profile_dir).join(format!("{id}.json")))
}

/// Réglages lus dans le moteur ; vrai s'ils ont changé.
pub fn store_settings(profile_dir: &Path, id: &str, value: &Value) -> bool {
    if settings(profile_dir, id).as_ref() == Some(value) {
        return false;
    }
    write(&dir(profile_dir).join(format!("{id}.json")), value).is_ok()
}

/// Réglages reçus, à écrire dans l'extension.
pub fn pending(profile_dir: &Path, id: &str) -> Option<Value> {
    read(&dir(profile_dir).join(format!("{id}.pending.json")))
}

pub fn clear_pending(profile_dir: &Path, id: &str) {
    let _ = fs::remove_file(dir(profile_dir).join(format!("{id}.pending.json")));
}

/// Les extensions de ce profil, pour la synchronisation.
pub struct DesktopExtensions {
    profile_dir: PathBuf,
}

impl DesktopExtensions {
    pub fn new(profile_dir: PathBuf) -> Self {
        Self { profile_dir }
    }
}

impl ExtensionHost for DesktopExtensions {
    fn list(&self) -> Result<Vec<ExtensionItem>> {
        Ok(extensions::list(&self.profile_dir)
            .into_iter()
            .filter(|e| extensions::is_store_id(&e.id))
            .map(|e| ExtensionItem { settings: settings(&self.profile_dir, &e.id), id: e.id, name: e.name, enabled: e.enabled })
            .collect())
    }

    fn apply(&self, item: &ExtensionItem) -> Result<ExtensionItem> {
        ensure!(extensions::is_store_id(&item.id), "identifiant d'extension invalide : {}", item.id);
        let installed = match extensions::list(&self.profile_dir).into_iter().find(|e| e.id == item.id) {
            Some(found) => found,
            None => extensions::install_from_store(&self.profile_dir, &item.id)?,
        };
        if installed.enabled != item.enabled {
            extensions::set_enabled(&self.profile_dir, &item.id, item.enabled)?;
        }
        if let Some(value) = &item.settings
            && settings(&self.profile_dir, &item.id).as_ref() != Some(value)
        {
            // Écrits dans l'extension par le moteur dès qu'elle est chargée.
            write(&dir(&self.profile_dir).join(format!("{}.pending.json", item.id)), value)?;
            write(&dir(&self.profile_dir).join(format!("{}.json", item.id)), value)?;
        }
        Ok(ExtensionItem {
            id: item.id.clone(),
            name: installed.name,
            enabled: item.enabled,
            settings: settings(&self.profile_dir, &item.id),
        })
    }

    fn remove(&self, id: &str) -> Result<()> {
        if extensions::list(&self.profile_dir).iter().any(|e| e.id == id) {
            extensions::remove(&self.profile_dir, id)?;
        }
        let _ = fs::remove_file(dir(&self.profile_dir).join(format!("{id}.json")));
        clear_pending(&self.profile_dir, id);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_files_round_trip() {
        let profile = std::env::temp_dir().join(format!("titanfox-ext-settings-{}", std::process::id()));
        let id = "a".repeat(32);
        let value = serde_json::json!({ "theme": "dark", "sites": ["a.fr"] });
        assert!(settings(&profile, &id).is_none());
        assert!(store_settings(&profile, &id, &value));
        assert!(!store_settings(&profile, &id, &value));
        assert_eq!(settings(&profile, &id), Some(value.clone()));
        write(&dir(&profile).join(format!("{id}.pending.json")), &value).unwrap();
        assert_eq!(pending(&profile, &id), Some(value));
        clear_pending(&profile, &id);
        assert!(pending(&profile, &id).is_none());
        // Pas d'extension installée : rien à lister, retrait sans erreur.
        let host = DesktopExtensions::new(profile.clone());
        assert!(host.list().unwrap().is_empty());
        host.remove(&id).unwrap();
        let _ = fs::remove_dir_all(profile);
    }
}

//! Gestionnaire de mots de passe de TitanFox (Windows et macOS).
//!
//! - [`vault`] : le coffre, chiffré enregistrement par enregistrement ;
//! - [`key`] : sa clé, protégée par le système (DPAPI, Trousseau) ;
//! - [`site`] : à quel site va un identifiant ;
//! - [`offer`] : que proposer après l'envoi d'un formulaire ;
//! - [`strength`] : mots de passe forts, faibles, réutilisés ;
//! - [`csv`] : import et export ;
//! - [`consent`], [`clipboard`] : confirmation du système, presse-papiers ;
//! - [`vault::wallet`] : adresses et cartes bancaires, dans le même coffre
//!   (interface dans `browser/forms_ui.rs` et `browser/forms_page.rs`, script
//!   des pages dans `titanfox_pages::forms`) ;
//! - [`managers`] : extensions de mots de passe, à qui laisser la place.
//!
//! L'interface est dans `browser/passwords_ui.rs` et
//! `browser/passwords_page.rs`, le script des pages dans
//! `titanfox_pages::passwords`. Le serveur MCP et les addons n'ont accès à
//! rien d'ici : un test le vérifie.

/// Synchronisation possible ? Pas encore sur macOS : la clé du compte y est
/// dans un simple fichier (`sync/vault.rs`), pas dans le Trousseau.
pub const CAN_SYNC: bool = !cfg!(target_os = "macos");

pub mod clipboard;
pub mod consent;
pub mod csv;
mod key;
pub mod managers;
pub mod offer;
pub mod site;
pub mod strength;
pub mod vault;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use serde::{Deserialize, Serialize};

pub use titanfox_ipc::Secret;
pub use vault::{Login, Vault};

/// Réglages du gestionnaire, propres à cet appareil. Le coffre n'y est pas :
/// ni sites, ni identifiants.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct PasswordSettings {
    /// Interrupteur général : proposer d'enregistrer et de remplir.
    pub enabled: bool,
    /// Proposer d'enregistrer les identifiants envoyés.
    pub offer_save: bool,
    /// Proposer un mot de passe fort dans les inscriptions.
    pub suggest: bool,
    /// Rester actif même si une extension de mots de passe l'est aussi.
    pub beside_extension: bool,
}

impl Default for PasswordSettings {
    fn default() -> Self {
        Self { enabled: true, offer_save: true, suggest: true, beside_extension: false }
    }
}

/// Remplissage des adresses et des cartes, propre à cet appareil. Une
/// extension de mots de passe active met TitanFox en retrait, comme pour les
/// mots de passe ([`PasswordSettings::beside_extension`]).
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct FormSettings {
    pub addresses: bool,
    pub cards: bool,
}

impl Default for FormSettings {
    fn default() -> Self {
        Self { addresses: true, cards: true }
    }
}

/// Coffre du profil, ouvert une fois pour toutes les fenêtres. `create` :
/// le créer s'il n'existe pas encore ; sinon `None`.
fn open(profile_dir: &Path, create: bool) -> Result<Option<Arc<Vault>>> {
    static OPEN: Mutex<Option<HashMap<PathBuf, Arc<Vault>>>> = Mutex::new(None);
    let mut open = OPEN.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = open.get_or_insert_default();
    if let Some(vault) = known.get(profile_dir) {
        return Ok(Some(vault.clone()));
    }
    if !create && !Vault::exists(profile_dir) {
        return Ok(None);
    }
    let vault = Arc::new(Vault::open(profile_dir)?);
    known.insert(profile_dir.to_path_buf(), vault.clone());
    Ok(Some(vault))
}

/// Coffre du profil s'il existe déjà.
pub fn existing(profile_dir: &Path) -> Result<Option<Arc<Vault>>> {
    open(profile_dir, false)
}

/// Coffre du profil, créé au besoin.
pub fn vault(profile_dir: &Path) -> Result<Arc<Vault>> {
    Ok(open(profile_dir, true)?.expect("coffre créé"))
}

/// Date en millisecondes.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_default_to_on_and_step_aside() {
        let settings: PasswordSettings = serde_json::from_str("{}").unwrap();
        assert_eq!(settings, PasswordSettings::default());
        assert!(settings.enabled && settings.offer_save && !settings.beside_extension);
        let forms: FormSettings = serde_json::from_str(r#"{"cards":false}"#).unwrap();
        assert!(forms.addresses && !forms.cards);
    }

    /// Le pilotage du navigateur et les addons ne touchent pas au coffre.
    #[test]
    fn mcp_and_addons_have_no_way_in() {
        for (name, source) in [
            ("mcp.rs", include_str!("../mcp.rs")),
            ("browser/tools.rs", include_str!("../browser/tools.rs")),
            ("browser/addons.rs", include_str!("../browser/addons.rs")),
            ("shared/addons/host.rs", include_str!("../../../shared/addons/src/host.rs")),
            ("shared/addons/runtime.js", include_str!("../../../shared/addons/assets/runtime.js")),
        ] {
            let source = source.to_lowercase();
            for word in ["password", "vault", "wallet", "__tf_pw:", "__tf_form:", "coffre", "secret::"] {
                assert!(!source.contains(word), "{name} parle de « {word} »");
            }
        }
    }
}

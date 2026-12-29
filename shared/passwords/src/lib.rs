//! Gestionnaire de mots de passe, commun à l'ordinateur et à Android.
//!
//! - [`vault`] : le coffre, chiffré enregistrement par enregistrement ;
//! - [`vault::wallet`] : adresses et cartes bancaires, dans le même coffre
//!   (ordinateur seulement pour l'instant) ;
//! - [`key`] : sa clé, que chaque système protège à sa façon ([`Protector`]) ;
//! - [`site`] : à quel site va un identifiant ;
//! - [`offer`] : que proposer après l'envoi d'un formulaire ;
//! - [`strength`] : mots de passe forts, faibles, réutilisés ;
//! - [`csv`] : import et export.
//!
//! Le script des pages est dans `titanfox_pages::passwords`, la
//! synchronisation dans `titanfox_core::sync` (collection « passwords »).

pub mod csv;
pub mod key;
pub mod offer;
pub mod site;
pub mod strength;
pub mod vault;

pub use key::{Key, Protector};
pub use titanfox_ipc::Secret;
pub use vault::{Login, Vault};

/// Date en millisecondes.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

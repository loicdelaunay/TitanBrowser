//! Synchronisation avec un serveur TitanFox Sync auto-hébergé (server/) :
//! comptes, chiffrement de bout en bout, temps réel et données synchronisées.
//! Le service qui déclenche les cycles et la conservation du compte sur
//! l'appareil (DPAPI, Keystore Android) restent propres à chaque application.

pub mod account;
pub mod api;
pub mod crypto;
pub mod data;
pub mod engine;
pub mod live;
mod settings;

pub use settings::{SyncSettings, TabsSync};

#[cfg(test)]
mod server_tests;

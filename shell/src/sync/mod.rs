//! Synchronisation avec un serveur TitanFox Sync auto-hébergé (server/) :
//! comptes, chiffrement de bout en bout, temps réel et données synchronisées.

pub mod account;
pub mod api;
pub mod crypto;
pub mod data;
pub mod engine;
pub mod hub;
pub mod live;

#[cfg(test)]
mod server_tests;

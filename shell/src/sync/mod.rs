//! Synchronisation avec un serveur TitanFox Sync auto-hébergé (server/) : le
//! cœur partagé (`titanfox-core`) fait le travail ; ici, le service GPUI, la
//! conservation du compte (DPAPI) et les réglages partagés du bureau.

pub use titanfox_core::sync::{api, crypto, data, engine, live};

/// Comptes : fonctions du cœur et conservation sur cet appareil.
pub mod account {
    pub use super::vault::{forget, load, save};
    pub use titanfox_core::sync::account::*;
}

pub mod extensions_bridge;
pub mod hub;
mod settings_bridge;
mod vault;

pub use settings_bridge::DesktopSettings;

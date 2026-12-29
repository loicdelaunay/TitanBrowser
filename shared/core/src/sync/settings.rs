//! Ce que cet appareil synchronise : réglages propres à chaque appareil,
//! jamais synchronisés eux-mêmes.

use serde::{Deserialize, Serialize};

/// Synchronisation des onglets entre appareils.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TabsSync {
    /// Les onglets de cet appareil restent ici.
    Off,
    /// Comme Chrome et Firefox : les onglets des autres appareils sont visibles
    /// et ouvrables d'ici, et ceux d'ici de là-bas.
    #[default]
    Devices,
    /// Les mêmes onglets sur tous les appareils en miroir.
    Mirror,
}

/// Réglages de synchronisation de cet appareil. Le compte (serveur,
/// identifiant, clés) est conservé à part, chiffré par le système.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct SyncSettings {
    /// Dernier serveur utilisé (prérempli à la connexion).
    pub server: String,
    /// Nom de cet appareil chez les autres.
    pub device_name: String,
    pub tabs: TabsSync,
    pub history: bool,
    /// Ancienneté maximale de l'historique synchronisé, en jours (0 : tout).
    pub history_days: u32,
    pub bookmarks: bool,
    /// Réglages partagés (thème, recherche, confidentialité…), hors réglages propres à l'appareil.
    pub settings: bool,
    /// Zoom et autorisations mémorisés par site.
    pub sites: bool,
    /// Applications web installées.
    pub apps: bool,
    /// Instantanés automatiques des onglets.
    pub snapshots: bool,
    pub snapshot_minutes: u32,
    /// Instantanés gardés par appareil.
    pub snapshot_keep: u32,
    /// Sessions d'onglets enregistrées sous un nom.
    pub sessions: bool,
    /// Extensions installées depuis le Chrome Web Store (ordinateur).
    pub extensions: bool,
    /// … et leurs réglages synchronisés (`chrome.storage.sync`).
    pub extension_settings: bool,
    /// Mots de passe du gestionnaire de TitanFox (ordinateur) : seulement si
    /// l'utilisateur le demande.
    pub passwords: bool,
}

impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            server: String::new(),
            device_name: String::new(),
            tabs: TabsSync::default(),
            history: true,
            history_days: 90,
            bookmarks: true,
            settings: true,
            sites: true,
            apps: true,
            snapshots: true,
            snapshot_minutes: 60,
            snapshot_keep: 10,
            sessions: true,
            extensions: true,
            extension_settings: true,
            passwords: false,
        }
    }
}

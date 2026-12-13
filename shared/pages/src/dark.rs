//! Réglages du mode sombre des pages (style Dark Reader) et de la
//! protection anti-flashs blancs, tels qu'enregistrés et synchronisés
//! (clé `dark_mode` des réglages), puis traduits pour le script des pages.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use titanfox_ipc::{DarkModeConfig, DarkModeMode, SiteDarkRule};

fn default_true() -> bool {
    true
}

fn default_100() -> u8 {
    100
}

fn default_schedule_start() -> u16 {
    20 * 60
}

fn default_schedule_end() -> u16 {
    7 * 60
}

/// Configuration persistée du module Mode sombre automatique et protection anti-flashs blancs.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct DarkModeSettings {
    /// Activation manuelle globale du mode sombre sur les sites clairs.
    #[serde(default)]
    pub enabled: bool,
    /// N'applique pas de transformation sur les sites déjà sombres.
    #[serde(default = "default_true")]
    pub auto_detect_dark: bool,
    /// Empêche les flashs blancs au chargement et atténue les pages trop blanches.
    #[serde(default)]
    pub anti_white_flash: bool,
    /// Algorithme par défaut appliqué aux sites clairs.
    #[serde(default)]
    pub mode: DarkModeMode,
    #[serde(default = "default_100")]
    pub brightness: u8,
    #[serde(default = "default_100")]
    pub contrast: u8,
    #[serde(default)]
    pub sepia: u8,
    #[serde(default)]
    pub grayscale: u8,
    /// Active automatiquement le mode sombre pendant la plage horaire choisie.
    #[serde(default)]
    pub schedule_enabled: bool,
    /// Début de la plage horaire en minutes depuis minuit (ex. 20:00 = 1200).
    #[serde(default = "default_schedule_start")]
    pub schedule_start_minutes: u16,
    /// Fin de la plage horaire en minutes depuis minuit (ex. 07:00 = 420).
    #[serde(default = "default_schedule_end")]
    pub schedule_end_minutes: u16,
    /// Préférences mémorisées par nom d'hôte (mode choisi, forcé ou exclu).
    #[serde(default)]
    pub sites: BTreeMap<String, SiteDarkRule>,
}

impl Default for DarkModeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_detect_dark: true,
            anti_white_flash: false,
            mode: DarkModeMode::Dynamic,
            brightness: 100,
            contrast: 100,
            sepia: 0,
            grayscale: 0,
            schedule_enabled: false,
            schedule_start_minutes: default_schedule_start(),
            schedule_end_minutes: default_schedule_end(),
            sites: BTreeMap::new(),
        }
    }
}

impl DarkModeSettings {
    /// Vrai si `now_minutes` (0..1440) se trouve dans la plage `[start, end)`.
    /// Gère les plages à cheval sur minuit (ex. 20:00 → 07:00).
    pub fn is_in_schedule(&self, now_minutes: u16) -> bool {
        let now = now_minutes % 1440;
        let start = self.schedule_start_minutes % 1440;
        let end = self.schedule_end_minutes % 1440;
        if start == end {
            return true;
        }
        if start < end {
            now >= start && now < end
        } else {
            now >= start || now < end
        }
    }

    /// Vrai si le mode sombre global est actif à cet instant (manuel ou planifié).
    pub fn is_active_at(&self, now_minutes: u16) -> bool {
        self.enabled || (self.schedule_enabled && self.is_in_schedule(now_minutes))
    }

    /// Formate des minutes depuis minuit en « HH:MM ».
    pub fn format_time(minutes: u16) -> String {
        let m = minutes % 1440;
        format!("{:02}:{:02}", m / 60, m % 60)
    }

    /// Construit la charge utile IPC envoyée au moteur.
    pub fn to_ipc(&self, now_minutes: u16) -> DarkModeConfig {
        DarkModeConfig {
            active_now: self.is_active_at(now_minutes),
            auto_detect_dark: self.auto_detect_dark,
            anti_white_flash: self.anti_white_flash,
            mode: self.mode,
            brightness: self.brightness.clamp(50, 150),
            contrast: self.contrast.clamp(50, 150),
            sepia: self.sepia.min(100),
            grayscale: self.grayscale.min(100),
            sites: self.sites.clone(),
        }
    }
}

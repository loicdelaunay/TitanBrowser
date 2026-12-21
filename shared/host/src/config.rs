//! Configuration transmise par le shell au lancement d'un moteur, par
//! variables d'environnement.

use std::path::PathBuf;

use titanfox_ipc::{
    ENV_ADBLOCK_NATIVE, ENV_CACHE_SIZE_MB, ENV_DATABASE, ENV_DEVTOOLS_PORT, ENV_ENGINE_FLAGS, ENV_EXTENSIONS, ENV_GPU,
    ENV_WEBVIEW_FOLDER,
    ENV_PARENT_WINDOW, ENV_PORT, ENV_PRIVATE, ENV_PROFILE_DIR, ENV_TOKEN,
};

#[derive(Clone, Debug)]
pub struct Config {
    pub port: u16,
    pub token: String,
    /// Identifiant natif de la fenêtre du shell (HWND sous Windows).
    pub parent_window: isize,
    /// Données du moteur (stockage des sites).
    pub profile_dir: PathBuf,
    /// Base partagée avec le shell (listes du bloqueur, cache HTTP de Servo).
    pub database: Option<PathBuf>,
    pub cache_size_mb: u64,
    /// Port du serveur de débogage distant, s'il est demandé (Servo).
    pub devtools_port: Option<u16>,
    /// GPU demandé : « auto », « power_saving » ou « high_performance ».
    pub gpu: String,
    /// Charger les extensions du profil (WebView du système).
    pub extensions: bool,
    /// Navigation privée : rien n'est écrit sur le disque.
    pub private: bool,
    /// Options de démarrage (accélération GPU, rasterisation, limitation arrière-plan, WebRTC).
    pub engine_flags: String,
    /// Bloqueur appliqué par le moteur lui-même (WebView du système, hors navigation privée).
    pub adblock_native: bool,
    /// Dossier des données de WebView2 choisi par le shell (absent : ancien
    /// nom tiré du GPU et du défilement, navigation privée en mémoire).
    pub webview_folder: Option<String>,
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let var = |name: &str| std::env::var(name).map_err(|_| format!("variable {name} absente"));
        Ok(Self {
            port: var(ENV_PORT)?.parse().map_err(|_| format!("{ENV_PORT} invalide"))?,
            token: var(ENV_TOKEN)?,
            parent_window: var(ENV_PARENT_WINDOW)?
                .parse()
                .map_err(|_| format!("{ENV_PARENT_WINDOW} invalide"))?,
            profile_dir: PathBuf::from(var(ENV_PROFILE_DIR)?),
            database: std::env::var_os(ENV_DATABASE).filter(|v| !v.is_empty()).map(PathBuf::from),
            cache_size_mb: std::env::var(ENV_CACHE_SIZE_MB)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(100),
            devtools_port: std::env::var(ENV_DEVTOOLS_PORT).ok().and_then(|v| v.parse().ok()),
            gpu: std::env::var(ENV_GPU).unwrap_or_else(|_| "auto".into()),
            extensions: std::env::var(ENV_EXTENSIONS).is_ok_and(|v| v == "1"),
            private: std::env::var(ENV_PRIVATE).is_ok_and(|v| v == "1"),
            engine_flags: std::env::var(ENV_ENGINE_FLAGS).unwrap_or_default(),
            adblock_native: std::env::var(ENV_ADBLOCK_NATIVE).is_ok_and(|v| v == "1"),
            webview_folder: std::env::var(ENV_WEBVIEW_FOLDER).ok().filter(|name| {
                // Un simple nom de dossier, jamais un chemin.
                !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "." && name != ".."
            }),
        })
    }
}

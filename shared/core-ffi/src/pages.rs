//! Contenu des pages pour Android, avec le code de l'ordinateur
//! (`titanfox-pages`) : bloqueur de publicités (adblock-rust et les mêmes
//! listes) et script injecté dans les pages (mode sombre, anti-flashs
//! blancs, confidentialité, couleur de thème).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::UNIX_EPOCH;

use titanfox_ipc::{PerformanceConfig, PrivacyConfig};
use titanfox_pages::blocker::{self, Blocker, ListStore};
use titanfox_pages::catalog::FILTER_CATALOG;
use titanfox_pages::dark::DarkModeSettings;
use titanfox_pages::scripts;

/// Liste de filtres du catalogue (les mêmes que sur ordinateur).
#[derive(uniffi::Record)]
pub struct FilterList {
    pub name: String,
    pub description: String,
    pub url: String,
    /// Activée sur un profil neuf.
    pub default_enabled: bool,
}

#[uniffi::export]
pub fn filter_catalog() -> Vec<FilterList> {
    FILTER_CATALOG
        .iter()
        .map(|l| FilterList { name: l.name.into(), description: l.description.into(), url: l.url.into(), default_enabled: l.default })
        .collect()
}

/// Listes téléchargées, gardées dans des fichiers (un par adresse).
struct FileLists {
    dir: PathBuf,
}

impl FileLists {
    fn path(&self, url: &str) -> PathBuf {
        let mut hasher = DefaultHasher::new();
        url.hash(&mut hasher);
        self.dir.join(format!("{:016x}.txt", hasher.finish()))
    }
}

impl ListStore for FileLists {
    fn get(&self, url: &str) -> Option<(String, i64)> {
        let path = self.path(url);
        let body = std::fs::read_to_string(&path).ok()?;
        let fetched = std::fs::metadata(&path).ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
        Some((body, fetched))
    }

    fn put(&self, url: &str, body: &str, _fetched_at: i64) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let path = self.path(url);
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &path).map_err(|e| e.to_string())
    }
}

/// Bloqueur de publicités : appelé par la WebView pour chaque requête, depuis
/// ses fils réseau (lecture concurrente).
#[derive(uniffi::Object)]
pub struct AdBlocker {
    blocker: Arc<RwLock<Blocker>>,
    rules: Arc<AtomicU32>,
    dir: PathBuf,
    /// Listes du moteur en place (pour ne pas le reconstruire pour rien).
    /// Listes et filtres de l'utilisateur chargés (`None` : bloqueur coupé).
    lists: Mutex<Option<(Vec<String>, String)>>,
}

#[uniffi::export]
impl AdBlocker {
    /// `cache_dir` : dossier des listes téléchargées.
    #[uniffi::constructor]
    pub fn new(cache_dir: String) -> Arc<Self> {
        Arc::new(Self {
            blocker: Arc::new(RwLock::new(Blocker::default())),
            rules: Arc::new(AtomicU32::new(0)),
            dir: PathBuf::from(cache_dir),
            lists: Mutex::new(None),
        })
    }

    /// Applique les réglages : listes (re)chargées en arrière-plan si besoin,
    /// les listes en cache d'abord, puis celles à mettre à jour.
    /// `user_filters` : « Mes filtres » et sites bloqués, une règle par ligne.
    pub fn configure(&self, enabled: bool, lists: Vec<String>, exceptions: Vec<String>, user_filters: String) {
        let mut current = self.lists.lock().unwrap_or_else(|p| p.into_inner());
        let wanted = (lists, user_filters);
        {
            let mut blocker = self.blocker.write().unwrap_or_else(|p| p.into_inner());
            blocker.set_exceptions(exceptions);
            if blocker.enabled() == enabled && (!enabled || current.as_ref() == Some(&wanted)) {
                return;
            }
        }
        self.load(enabled, wanted.0.clone(), wanted.1.clone());
        *current = enabled.then_some(wanted);
    }

    /// Fenêtre demandée par la page `opener` vers `url` : à refuser avant de
    /// l'ouvrir (domaine publicitaire ou site bloqué) ?
    pub fn should_block_popup(&self, url: String, opener: String) -> bool {
        self.blocker.read().unwrap_or_else(|p| p.into_inner()).should_block_popup(&url, &opener)
    }

    /// Page à remplacer par celle de TitanFox (site bloqué) ?
    pub fn should_block_document(&self, url: String) -> bool {
        self.blocker.read().unwrap_or_else(|p| p.into_inner()).should_block_document(&url)
    }

    /// Télécharge à nouveau toutes les listes.
    pub fn refresh(&self) {
        let _ = std::fs::remove_dir_all(&self.dir);
        let lists = self.lists.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some((lists, user_filters)) = lists {
            self.load(true, lists, user_filters);
        }
    }

    /// Faut-il bloquer `url`, demandée par la page `page` ? `kind` : voir [`request_kind`].
    pub fn should_block(&self, url: String, page: String, kind: String) -> bool {
        let blocker = self.blocker.read().unwrap_or_else(|p| p.into_inner());
        blocker.enabled() && !blocker.is_excepted(&page) && blocker.should_block(&url, &page, &kind, "GET")
    }

    /// Nombre de règles réseau chargées.
    pub fn rules(&self) -> u32 {
        self.rules.load(Ordering::Relaxed)
    }
}

impl AdBlocker {
    fn load(&self, enabled: bool, lists: Vec<String>, user_filters: String) {
        let generation = self.blocker.write().unwrap_or_else(|p| p.into_inner()).configure(enabled);
        if !enabled {
            self.rules.store(0, Ordering::Relaxed);
            return;
        }
        let state = self.blocker.clone();
        let rules = self.rules.clone();
        let dir = self.dir.clone();
        blocker::spawn_loader(
            move || Some(FileLists { dir }),
            lists,
            user_filters,
            move |engine, count| {
                if state.write().unwrap_or_else(|p| p.into_inner()).install(engine, generation) {
                    rules.store(count, Ordering::Relaxed);
                }
            },
        );
    }
}

/// Type de ressource au sens des listes de filtres, d'après l'en-tête
/// `Sec-Fetch-Dest` s'il est connu, sinon `Accept` et l'extension.
#[uniffi::export]
pub fn request_kind(url: String, accept: String, dest: String) -> String {
    let kind = match dest.as_str() {
        "script" | "worker" | "sharedworker" | "serviceworker" => "script",
        "style" => "stylesheet",
        "image" => "image",
        "font" => "font",
        "iframe" | "frame" | "embed" | "object" => "subdocument",
        "audio" | "video" | "track" => "media",
        "empty" => "xmlhttprequest",
        _ => {
            let path = url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
            let accept = accept.to_ascii_lowercase();
            let ext = path.rsplit('/').next().and_then(|name| name.rsplit_once('.')).map(|(_, e)| e).unwrap_or("");
            match ext {
                "js" | "mjs" => "script",
                "css" => "stylesheet",
                "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" | "ico" | "bmp" => "image",
                "woff" | "woff2" | "ttf" | "otf" | "eot" => "font",
                "mp4" | "webm" | "m3u8" | "mpd" | "mp3" | "ogg" | "m4a" | "ts" => "media",
                _ if accept.starts_with("text/css") => "stylesheet",
                _ if accept.starts_with("image/") => "image",
                _ if accept.starts_with("text/html") => "subdocument",
                _ if accept.contains("application/json") => "xmlhttprequest",
                _ => "other",
            }
        },
    };
    kind.into()
}

fn privacy(json: &str) -> PrivacyConfig {
    serde_json::from_str(json).unwrap_or_default()
}

fn dark(json: &str) -> DarkModeSettings {
    serde_json::from_str(json).unwrap_or_default()
}

/// Script de chaque document, avant son premier rendu (le même que sur
/// ordinateur). `privacy_json` et `dark_json` : réglages `privacy` et
/// `dark_mode` de l'ordinateur ; `now_minutes` : minutes depuis minuit (plage horaire).
#[uniffi::export]
pub fn page_script(privacy_json: String, dark_json: String, now_minutes: u16) -> String {
    scripts::build_document_script(&privacy(&privacy_json), &PerformanceConfig::default(), &dark(&dark_json).to_ipc(now_minutes))
}

/// Mise à jour d'une page déjà chargée, sans la recharger.
#[uniffi::export]
pub fn page_live_script(privacy_json: String, dark_json: String, now_minutes: u16) -> String {
    scripts::build_live_update_script(&privacy(&privacy_json), &PerformanceConfig::default(), &dark(&dark_json).to_ipc(now_minutes))
}

/// Le mode sombre global est-il actif maintenant (manuel ou plage horaire) ?
#[uniffi::export]
pub fn dark_active(dark_json: String, now_minutes: u16) -> bool {
    dark(&dark_json).is_active_at(now_minutes)
}

/// Adresse sans paramètres de pistage (utm_…, fbclid…), si elle en avait.
#[uniffi::export]
pub fn clean_url(url: String) -> Option<String> {
    scripts::strip_tracking_params(&url)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_from_headers_and_extensions() {
        assert_eq!(request_kind("https://a/x.js?v=1".into(), String::new(), String::new()), "script");
        assert_eq!(request_kind("https://a/x".into(), "image/webp,*/*".into(), String::new()), "image");
        assert_eq!(request_kind("https://a/x".into(), String::new(), "iframe".into()), "subdocument");
        assert_eq!(request_kind("https://a/api".into(), "*/*".into(), String::new()), "other");
    }

    #[test]
    fn blocker_uses_builtin_rules_and_exceptions() {
        let dir = std::env::temp_dir().join(format!("titanfox-lists-{}", std::process::id()));
        let blocker = AdBlocker::new(dir.to_string_lossy().into_owned());
        blocker.configure(true, vec![], vec!["exemple.fr".into()], "||bloque.example^$document\n||popunder.example^\n".into());
        // Le moteur est construit dans un fil à part.
        for _ in 0..100 {
            if blocker.rules() > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let ad = "https://securepubads.g.doubleclick.net/tag/js/gpt.js".to_owned();
        assert!(blocker.should_block(ad.clone(), "https://news.example/".into(), "script".into()));
        assert!(!blocker.should_block(ad, "https://www.exemple.fr/a".into(), "script".into()));
        // Filtres de l'utilisateur : site bloqué et fenêtres publicitaires.
        assert!(blocker.should_block_document("https://bloque.example/".into()));
        assert!(blocker.should_block_popup("https://popunder.example/go".into(), "https://news.example/".into()));
        assert!(!blocker.should_block_popup("https://accounts.google.com/".into(), "https://news.example/".into()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn page_script_carries_the_dark_settings() {
        let script = page_script("{}".into(), r#"{"enabled":true,"mode":"filter"}"#.into(), 600);
        assert!(script.contains("\"active_now\":true"));
        assert!(script.contains("\"mode\":\"filter\""));
        assert!(dark_active(r#"{"schedule_enabled":true}"#.into(), 21 * 60));
        assert!(!dark_active("{}".into(), 21 * 60));
        assert_eq!(clean_url("https://a.fr/?utm_source=x&id=2".into()).as_deref(), Some("https://a.fr/?id=2"));
    }
}

/// Marque des indices client (`Sec-CH-UA`).
#[derive(uniffi::Record)]
pub struct UserAgentBrand {
    pub brand: String,
    pub major_version: String,
    pub full_version: String,
}

/// Agent utilisateur à annoncer, avec ses indices client.
#[derive(uniffi::Record)]
pub struct UserAgentRecord {
    pub user_agent: String,
    /// Vide : navigateur sans indices client (Firefox, Safari, texte personnalisé).
    pub brands: Vec<UserAgentBrand>,
    pub full_version: String,
    pub platform: String,
    pub platform_version: String,
    pub mobile: bool,
}

/// Agent utilisateur pour le préréglage `preset` (« chrome », « edge »,
/// « firefox », « safari », « engine » ou « custom ») ; `engine` : celui de
/// la WebView ; `desktop` : version pour ordinateur. `None` : garder celui
/// du moteur.
#[uniffi::export]
pub fn user_agent(preset: String, custom: String, engine: String, desktop: bool) -> Option<UserAgentRecord> {
    use titanfox_ipc::{UserAgentConfig, UserAgentPreset};
    use titanfox_pages::user_agent::{UaPlatform, compose, today};
    let preset = serde_json::from_value::<UserAgentPreset>(serde_json::Value::String(preset)).unwrap_or_default();
    let platform = if desktop { UaPlatform::Linux } else { UaPlatform::Android };
    let agent = compose(&UserAgentConfig { preset, custom }, &engine, platform, today())?;
    let brands = agent
        .brands
        .iter()
        .flatten()
        .map(|(brand, major)| UserAgentBrand {
            brand: brand.clone(),
            major_version: major.clone(),
            full_version: if brand.starts_with("Not") { major.clone() } else { agent.full_version.clone() },
        })
        .collect();
    Some(UserAgentRecord {
        user_agent: agent.string,
        brands,
        full_version: agent.full_version,
        platform: agent.platform.client_hint_name().to_owned(),
        platform_version: agent.platform.client_hint_version().to_owned(),
        mobile: agent.mobile,
    })
}

/// Page affichée à la place d'un site bloqué (« Bloquer ce site », listes de sites dangereux).
#[uniffi::export]
pub fn blocked_page_html(url: String) -> String {
    blocker::blocked_page_html(&url)
}

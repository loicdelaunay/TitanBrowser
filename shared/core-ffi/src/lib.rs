//! Pont entre le cœur partagé (`titanfox-core`) et l'application Android.
//!
//! Les liaisons Kotlin sont générées par UniFFI. Les fonctions sont
//! bloquantes (base, réseau, dérivation de clé) : Kotlin les appelle hors du
//! fil principal. Les structures riches (onglets, effets d'un cycle, état du
//! miroir) voyagent en JSON, lu côté Kotlin avec kotlinx.serialization.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use futures::StreamExt;
use serde::{Deserialize, Serialize};
use titanfox_core::store::{SessionGroup, SessionTab, Store};
use titanfox_core::sync::account::{self, Credentials};
use titanfox_core::sync::api::{self, Api};
use titanfox_core::sync::data::{self, MirrorTab, SharedSettings, TabSet};
use titanfox_core::sync::engine::{self, Effect, LocalTab, MirrorState, Outgoing};
use titanfox_core::sync::live::{Live, LiveEvent};
use titanfox_core::sync::SyncSettings;

uniffi::setup_scaffolding!();

mod addons;
mod downloads;
mod notifications;
mod optimize;
mod pages;
mod passwords;
mod theme;
pub use addons::*;
pub use downloads::*;
pub use notifications::*;
pub use optimize::*;
pub use pages::*;
pub use passwords::*;
pub use theme::{Palette, palette};

// --- Erreurs -------------------------------------------------------------------

/// Erreur rendue à Kotlin : code stable (« unauthorized », « invite_required »…)
/// et explication en français, prête à afficher (`detail` : `message` est
/// réservé par les exceptions Kotlin).
#[derive(Debug, uniffi::Error)]
pub enum CoreError {
    Failed { code: String, detail: String },
}

impl std::fmt::Display for CoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failed { detail, .. } => f.write_str(detail),
        }
    }
}

impl From<anyhow::Error> for CoreError {
    fn from(error: anyhow::Error) -> Self {
        let code = api::error_code(&error).unwrap_or("error").to_owned();
        let text = format!("{error:#}");
        let mut chars = text.chars();
        let detail = match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect::<String>() + ".",
            None => "Erreur inconnue.".into(),
        };
        Self::Failed { code, detail }
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(error: serde_json::Error) -> Self {
        Self::Failed { code: "invalid".into(), detail: format!("Données illisibles : {error}.") }
    }
}

type Result<T> = std::result::Result<T, CoreError>;

// --- Base locale ---------------------------------------------------------------

#[derive(uniffi::Record)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    /// Secondes depuis l'époque Unix.
    pub last_visit: i64,
    pub visit_count: i64,
}

#[derive(uniffi::Record)]
pub struct Bookmark {
    pub id: i64,
    pub url: String,
    pub title: String,
    pub folder: String,
    pub created: i64,
    pub position: i64,
}

#[derive(uniffi::Record)]
pub struct SessionTabRecord {
    pub url: String,
    pub title: String,
    pub active: bool,
    pub group_id: Option<u64>,
}

#[derive(uniffi::Record)]
pub struct SessionGroupRecord {
    pub id: u64,
    pub title: String,
    pub color: String,
    pub collapsed: bool,
}

/// Onglets enregistrés ailleurs : un autre appareil, un instantané, une session.
#[derive(uniffi::Record)]
pub struct SavedTabs {
    /// « tabs », « snapshots » ou « sessions ».
    pub collection: String,
    pub id: String,
    pub device_id: String,
    pub modified: i64,
    /// [`TabSet`] en JSON.
    pub json: String,
}

/// Base locale de l'application (même schéma que sur Windows).
#[derive(uniffi::Object)]
pub struct Core {
    store: Mutex<Store>,
    database: PathBuf,
    shared_settings: Arc<FileSettings>,
}

#[uniffi::export]
impl Core {
    /// Ouvre (ou crée) la base dans le dossier de l'application.
    #[uniffi::constructor]
    pub fn new(data_dir: String) -> Result<Arc<Self>> {
        let dir = PathBuf::from(data_dir);
        std::fs::create_dir_all(&dir).map_err(anyhow::Error::from)?;
        let database = dir.join("titanfox.db");
        Ok(Arc::new(Self {
            store: Mutex::new(Store::open(&database)?),
            database,
            shared_settings: Arc::new(FileSettings { path: dir.join("shared-settings.json") }),
        }))
    }

    pub fn record_visit(&self, url: String, title: String, now_seconds: i64) -> Result<()> {
        Ok(self.store().record_visit(&url, &title, now_seconds)?)
    }

    pub fn set_history_title(&self, url: String, title: String) -> Result<()> {
        Ok(self.store().set_history_title(&url, &title)?)
    }

    pub fn history(&self, query: String, limit: u32) -> Result<Vec<HistoryEntry>> {
        Ok(self.store().history(&query, limit as usize)?.into_iter().map(history_entry).collect())
    }

    /// Icône d'un site (PNG), enregistrée quand une de ses pages l'a donnée.
    pub fn set_favicon(&self, host: String, png: Vec<u8>) -> Result<()> {
        Ok(self.store().set_favicon(&host, &png, now())?)
    }

    pub fn favicon(&self, host: String) -> Result<Option<Vec<u8>>> {
        Ok(self.store().favicon(&host)?)
    }

    /// Décision mémorisée pour un site (`origin` : « https://exemple.fr ») et un
    /// type (« camera », « microphone », « geolocation »…), comme sur ordinateur.
    pub fn permission(&self, origin: String, kind: String) -> Result<Option<bool>> {
        Ok(self.store().permission(&origin, &kind)?)
    }

    pub fn set_permission(&self, origin: String, kind: String, allow: bool) -> Result<()> {
        Ok(self.store().set_permission(&origin, &kind, allow, now())?)
    }

    pub fn remove_permission(&self, origin: String, kind: String) -> Result<()> {
        Ok(self.store().remove_permission(&origin, &kind)?)
    }

    /// Toutes les décisions mémorisées, par site.
    pub fn permissions(&self) -> Result<Vec<SitePermissionRecord>> {
        Ok(self
            .store()
            .permissions()?
            .into_iter()
            .map(|p| SitePermissionRecord { origin: p.origin, kind: p.kind, allow: p.allow })
            .collect())
    }

    pub fn top_sites(&self, limit: u32) -> Result<Vec<HistoryEntry>> {
        Ok(self.store().top_sites(limit as usize)?.into_iter().map(history_entry).collect())
    }

    pub fn delete_history_entry(&self, id: i64) -> Result<()> {
        Ok(self.store().delete_history_entry(id)?)
    }

    pub fn clear_history(&self) -> Result<()> {
        Ok(self.store().clear_history()?)
    }

    pub fn bookmarks(&self, query: String, limit: u32) -> Result<Vec<Bookmark>> {
        Ok(self
            .store()
            .bookmarks(&query, limit as usize)?
            .into_iter()
            .map(|b| Bookmark { id: b.id, url: b.url, title: b.title, folder: b.folder, created: b.created, position: b.position })
            .collect())
    }

    pub fn add_bookmark(&self, url: String, title: String, folder: String, now_seconds: i64) -> Result<()> {
        Ok(self.store().add_bookmark(&url, &title, &folder, now_seconds)?)
    }

    pub fn remove_bookmark(&self, url: String) -> Result<()> {
        Ok(self.store().remove_bookmark(&url)?)
    }

    pub fn is_bookmarked(&self, url: String) -> Result<bool> {
        Ok(self.store().is_bookmarked(&url)?)
    }

    pub fn save_session(&self, tabs: Vec<SessionTabRecord>, groups: Vec<SessionGroupRecord>) -> Result<()> {
        let tabs: Vec<SessionTab> = tabs
            .into_iter()
            .map(|t| SessionTab {
                url: t.url,
                title: t.title,
                active: t.active,
                hibernated: !t.active,
                zoom: 1.0,
                keep_awake: false,
                group_id: t.group_id,
            })
            .collect();
        let groups: Vec<SessionGroup> = groups
            .into_iter()
            .map(|g| SessionGroup { id: g.id, title: g.title, color: g.color, collapsed: g.collapsed })
            .collect();
        Ok(self.store().save_session(&tabs, &groups)?)
    }

    /// Groupes d'onglets de la session enregistrée.
    pub fn load_session_groups(&self) -> Result<Vec<SessionGroupRecord>> {
        Ok(self
            .store()
            .load_session_groups()?
            .into_iter()
            .map(|g| SessionGroupRecord { id: g.id, title: g.title, color: g.color, collapsed: g.collapsed })
            .collect())
    }

    pub fn load_session(&self) -> Result<Vec<SessionTabRecord>> {
        Ok(self
            .store()
            .load_session()?
            .into_iter()
            .map(|t| SessionTabRecord { url: t.url, title: t.title, active: t.active, group_id: t.group_id })
            .collect())
    }

    pub fn get_value(&self, key: String) -> Result<Option<String>> {
        Ok(self.store().get_value(&key)?)
    }

    pub fn set_value(&self, key: String, value: String) -> Result<()> {
        Ok(self.store().set_value(&key, &value)?)
    }

    /// Onglets des autres appareils, instantanés et sessions (copies locales).
    pub fn saved_tabs(&self, own_device: Option<String>) -> Result<Vec<SavedTabs>> {
        let store = self.store();
        let mut all = Vec::new();
        for collection in [data::TABS, data::SESSIONS, data::SNAPSHOTS] {
            for (id, device_id, modified, json) in store.sync_remotes(collection)? {
                if collection == data::TABS && Some(&id) == own_device.as_ref() {
                    continue;
                }
                all.push(SavedTabs { collection: collection.into(), id, device_id, modified, json });
            }
        }
        Ok(all)
    }

    /// Garde une copie locale d'une session nommée qu'on vient d'enregistrer.
    pub fn keep_saved_tabs(&self, collection: String, id: String, device_id: String, modified: i64, json: String) -> Result<()> {
        Ok(self.store().set_sync_remote(&collection, &id, &device_id, modified, &json)?)
    }

    pub fn forget_saved_tabs(&self, collection: String, id: String) -> Result<()> {
        Ok(self.store().remove_sync_remote(&collection, &id)?)
    }

    /// Oublie l'état de la synchronisation (déconnexion, autre compte).
    pub fn clear_sync(&self) -> Result<()> {
        Ok(self.store().clear_sync()?)
    }

    /// Réglages partagés reçus des autres appareils (objet JSON).
    pub fn shared_settings(&self) -> Result<String> {
        Ok(self.shared_settings.read()?.to_string())
    }

    /// Change des réglages partagés (objet JSON partiel) ; ils partiront au prochain cycle.
    pub fn update_shared_settings(&self, json: String) -> Result<()> {
        let value: serde_json::Value = serde_json::from_str(&json)?;
        Ok(self.shared_settings.write(&value)?)
    }

    /// Un cycle de synchronisation (voir [`CycleRequest`]) ; renvoie un [`CycleResponse`] en JSON.
    /// `passwords` : le coffre, ouvert seulement si l'utilisateur synchronise ses mots de passe.
    pub fn sync_cycle(&self, request_json: String, passwords: Option<Arc<Passwords>>) -> Result<String> {
        let request: CycleRequest = serde_json::from_str(&request_json)?;
        let credentials: Credentials = serde_json::from_str(&request.credentials)?;
        let mut mirror = MirrorState { revision: request.mirror.revision, base: request.mirror.base, ..MirrorState::default() };
        mirror.keys = request.mirror.keys;
        let output = engine::run(engine::Input {
            database: self.database.clone(),
            shared_settings: self.shared_settings.clone(),
            // Pas d'extensions sur Android.
            extensions: None,
            passwords: passwords.filter(|_| request.settings.passwords).and_then(|p| p.sync_host()),
            credentials,
            settings: request.settings,
            device_name: request.device_name,
            tabs: request.tabs,
            mirror_tabs: request.mirror_tabs.map(|tabs| {
                tabs.into_iter().map(|t| LocalTab { tab_id: t.tab_id, url: t.url, title: t.title }).collect()
            }),
            mirror,
            pending: request
                .pending
                .into_iter()
                .map(|p| Outgoing { collection: p.collection, id: p.id, natural: String::new(), json: p.json })
                .collect(),
            full: request.full,
            now: request.now,
        })?;
        let response = CycleResponse {
            effects: output.effects.into_iter().map(EffectDto::from).collect(),
            mirror: MirrorDto { revision: output.mirror.revision, base: output.mirror.base, keys: output.mirror.keys },
            again: output.again,
            pulled: output.pulled as u64,
            pushed: output.pushed as u64,
        };
        Ok(serde_json::to_string(&response)?)
    }
}

impl Core {
    fn store(&self) -> std::sync::MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// Décision d'autorisation mémorisée pour un site.
#[derive(uniffi::Record)]
pub struct SitePermissionRecord {
    pub origin: String,
    pub kind: String,
    pub allow: bool,
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn history_entry(e: titanfox_core::store::HistoryEntry) -> HistoryEntry {
    HistoryEntry { id: e.id, url: e.url, title: e.title, last_visit: e.last_visit, visit_count: e.visit_count }
}

/// Réglages partagés d'Android : un fichier JSON. Les clés reçues que
/// l'application ne connaît pas sont gardées telles quelles (elles
/// reviennent intactes aux autres appareils).
struct FileSettings {
    path: PathBuf,
}

impl SharedSettings for FileSettings {
    fn read(&self) -> anyhow::Result<serde_json::Value> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => Ok(serde_json::from_str(&text).unwrap_or_else(|_| serde_json::json!({}))),
            Err(_) => Ok(serde_json::json!({})),
        }
    }

    fn write(&self, shared: &serde_json::Value) -> anyhow::Result<()> {
        let mut current = self.read()?;
        if let (Some(current), Some(incoming)) = (current.as_object_mut(), shared.as_object()) {
            for (key, value) in incoming {
                current.insert(key.clone(), value.clone());
            }
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&current)?)?;
        std::fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}

// --- Cycle de synchronisation (JSON) ---------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CycleRequest {
    /// [`Credentials`] en JSON (conservé chiffré par le Keystore côté Kotlin).
    credentials: String,
    settings: SyncSettings,
    device_name: String,
    tabs: Option<TabSet>,
    mirror_tabs: Option<Vec<MirrorLocalTab>>,
    #[serde(default)]
    mirror: MirrorDto,
    #[serde(default)]
    pending: Vec<PendingDto>,
    #[serde(default)]
    full: bool,
    now: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct MirrorLocalTab {
    tab_id: u64,
    url: String,
    title: String,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct MirrorDto {
    revision: i64,
    base: Vec<MirrorTab>,
    keys: HashMap<String, u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingDto {
    collection: String,
    id: String,
    /// Contenu en clair ; absent : suppression.
    json: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CycleResponse {
    effects: Vec<EffectDto>,
    mirror: MirrorDto,
    again: bool,
    pulled: u64,
    pushed: u64,
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum EffectDto {
    DataChanged,
    SettingsChanged,
    AppsChanged,
    PasswordsChanged,
    Open { url: String },
    Close { url: String },
    #[serde(rename_all = "camelCase")]
    MirrorOpen { key: String, url: String },
    #[serde(rename_all = "camelCase")]
    MirrorClose { tab_id: u64 },
    #[serde(rename_all = "camelCase")]
    MirrorNavigate { tab_id: u64, url: String },
}

impl From<Effect> for EffectDto {
    fn from(effect: Effect) -> Self {
        match effect {
            Effect::DataChanged => Self::DataChanged,
            Effect::SettingsChanged => Self::SettingsChanged,
            Effect::AppsChanged => Self::AppsChanged,
            // Pas d'extensions sur Android : sans effet.
            Effect::ExtensionsChanged => Self::DataChanged,
            Effect::PasswordsChanged => Self::PasswordsChanged,
            Effect::Open(url) => Self::Open { url },
            Effect::Close(url) => Self::Close { url },
            Effect::MirrorOpen { key, url } => Self::MirrorOpen { key, url },
            Effect::MirrorClose(tab_id) => Self::MirrorClose { tab_id },
            Effect::MirrorNavigate { tab_id, url } => Self::MirrorNavigate { tab_id, url },
        }
    }
}

// --- Comptes ---------------------------------------------------------------------

/// Connexion obtenue : à conserver (chiffrée par le Keystore), et la clé de
/// secours à montrer une seule fois (création, réinitialisation).
#[derive(uniffi::Record)]
pub struct AccountSession {
    pub credentials: String,
    pub recovery_key: Option<String>,
}

fn session(credentials: Credentials, recovery: Option<String>) -> Result<AccountSession> {
    Ok(AccountSession { credentials: serde_json::to_string(&credentials)?, recovery_key: recovery })
}

fn credentials(json: &str) -> Result<Credentials> {
    Ok(serde_json::from_str(json)?)
}

#[uniffi::export]
pub fn account_register(server: String, login: String, password: String, invite: String, device: String) -> Result<AccountSession> {
    let (credentials, recovery) = account::register(&server, &login, &password, Some(&invite), &device)?;
    session(credentials, Some(recovery.display()))
}

#[uniffi::export]
pub fn account_login(server: String, login: String, password: String, device: String) -> Result<AccountSession> {
    session(account::login(&server, &login, &password, &device, None)?, None)
}

#[uniffi::export]
pub fn account_recover(server: String, login: String, recovery_key: String, password: String, device: String) -> Result<AccountSession> {
    session(account::recover(&server, &login, &recovery_key, &password, &device)?, None)
}

#[uniffi::export]
pub fn account_reset(server: String, login: String, code: String, password: String, device: String) -> Result<AccountSession> {
    let (credentials, recovery) = account::reset(&server, &login, &code, &password, &device)?;
    session(credentials, Some(recovery.display()))
}

#[uniffi::export]
pub fn account_change_password(credentials_json: String, current: String, new_password: String) -> Result<()> {
    Ok(account::change_password(&credentials(&credentials_json)?, &current, &new_password)?)
}

#[uniffi::export]
pub fn account_new_recovery_key(credentials_json: String, password: String) -> Result<String> {
    Ok(account::new_recovery_key(&credentials(&credentials_json)?, &password)?.display())
}

#[uniffi::export]
pub fn account_delete(credentials_json: String, password: String) -> Result<()> {
    Ok(account::delete_account(&credentials(&credentials_json)?, &password)?)
}

/// Se déconnecter : les autres appareils cessent de voir nos onglets.
#[uniffi::export]
pub fn account_logout(credentials_json: String) -> Result<()> {
    let credentials = credentials(&credentials_json)?;
    let api = credentials.api()?;
    let _ = api.write(&[api::RecordWrite {
        collection: data::TABS.into(),
        id: credentials.device_id.clone(),
        payload: None,
        if_revision: None,
    }]);
    Ok(api.logout()?)
}

#[derive(uniffi::Record)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    /// « open », « invite » ou « closed ».
    pub registration: String,
}

#[uniffi::export]
pub fn server_info(server: String) -> Result<ServerInfo> {
    let info = Api::new(&server, None)?.info()?;
    Ok(ServerInfo { name: info.name, version: info.version, registration: info.registration })
}

#[derive(uniffi::Record)]
pub struct AccountUsage {
    pub bytes: u64,
    pub records: u64,
    pub quota_bytes: u64,
}

#[uniffi::export]
pub fn account_usage(credentials_json: String) -> Result<AccountUsage> {
    let usage = credentials(&credentials_json)?.api()?.account()?.usage;
    Ok(AccountUsage { bytes: usage.bytes, records: usage.records, quota_bytes: usage.quota_bytes })
}

#[derive(uniffi::Record)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub platform: String,
    pub last_seen: i64,
    pub current: bool,
}

#[uniffi::export]
pub fn account_devices(credentials_json: String) -> Result<Vec<Device>> {
    Ok(credentials(&credentials_json)?
        .api()?
        .devices()?
        .into_iter()
        .map(|d| Device { id: d.id, name: d.name, platform: d.platform, last_seen: d.last_seen, current: d.current })
        .collect())
}

#[uniffi::export]
pub fn account_rename_device(credentials_json: String, id: String, name: String) -> Result<()> {
    Ok(credentials(&credentials_json)?.api()?.rename_device(&id, &name)?)
}

#[uniffi::export]
pub fn account_remove_device(credentials_json: String, id: String) -> Result<()> {
    Ok(credentials(&credentials_json)?.api()?.delete_device(&id)?)
}

// --- Temps réel ----------------------------------------------------------------------

/// Reçoit les signaux du serveur (sur un fil d'arrière-plan).
#[uniffi::export(callback_interface)]
pub trait LiveListener: Send + Sync {
    /// `kind` : « connected », « changed », « signedOut » ou « disconnected ».
    fn on_event(&self, kind: String, revision: i64, device: Option<String>);
}

/// Connexion temps réel ; [`LiveConnection::stop`] la ferme.
#[derive(uniffi::Object)]
pub struct LiveConnection {
    live: Mutex<Option<Live>>,
}

#[uniffi::export]
impl LiveConnection {
    #[uniffi::constructor]
    pub fn start(credentials_json: String, listener: Box<dyn LiveListener>) -> Result<Arc<Self>> {
        let credentials = credentials(&credentials_json)?;
        let api = credentials.api()?;
        let (sender, mut receiver) = futures::channel::mpsc::unbounded();
        let live = Live::start(api.live_url(), credentials.token.clone(), sender);
        std::thread::Builder::new()
            .name("titanfox-live-relay".into())
            .spawn(move || {
                futures::executor::block_on(async move {
                    while let Some(event) = receiver.next().await {
                        let (kind, revision, device) = match event {
                            LiveEvent::Connected(revision) => ("connected", revision, None),
                            LiveEvent::Changed { revision, device } => ("changed", revision, device),
                            LiveEvent::SignedOut => ("signedOut", 0, None),
                            LiveEvent::Disconnected(_) => ("disconnected", 0, None),
                        };
                        listener.on_event(kind.into(), revision, device);
                    }
                });
            })
            .map_err(anyhow::Error::from)?;
        Ok(Arc::new(Self { live: Mutex::new(Some(live)) }))
    }

    pub fn stop(&self) {
        if let Ok(mut live) = self.live.lock() {
            live.take();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_data_round_trips_through_the_bridge() {
        let dir = std::env::temp_dir().join(format!("titanfox-ffi-{}", std::process::id()));
        let core = Core::new(dir.to_string_lossy().into_owned()).unwrap();
        core.record_visit("https://exemple.fr/".into(), "Exemple".into(), 100).unwrap();
        assert_eq!(core.history(String::new(), 10).unwrap()[0].title, "Exemple");
        core.add_bookmark("https://exemple.fr/".into(), "Exemple".into(), String::new(), 1).unwrap();
        assert!(core.is_bookmarked("https://exemple.fr/".into()).unwrap());
        core.save_session(
            vec![SessionTabRecord { url: "https://exemple.fr/".into(), title: "E".into(), active: true, group_id: None }],
            vec![],
        )
        .unwrap();
        assert_eq!(core.load_session().unwrap().len(), 1);

        // Réglages partagés : les clés inconnues sont gardées.
        core.update_shared_settings(r#"{"theme_mode":"dark","privacy":{"x":1}}"#.into()).unwrap();
        core.update_shared_settings(r#"{"theme_mode":"light"}"#.into()).unwrap();
        let shared: serde_json::Value = serde_json::from_str(&core.shared_settings().unwrap()).unwrap();
        assert_eq!(shared["theme_mode"], "light");
        assert_eq!(shared["privacy"]["x"], 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn effects_are_tagged_for_kotlin() {
        let json = serde_json::to_string(&EffectDto::from(Effect::MirrorNavigate { tab_id: 3, url: "https://a/".into() })).unwrap();
        assert_eq!(json, r#"{"type":"mirrorNavigate","tabId":3,"url":"https://a/"}"#);
        let errors = CoreError::from(anyhow::anyhow!("serveur injoignable"));
        assert_eq!(errors.to_string(), "Serveur injoignable.");
    }
}

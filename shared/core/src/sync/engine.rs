//! Un cycle de synchronisation : relire ce qui a changé sur le serveur,
//! l'appliquer ici, puis envoyer ce qui a changé ici. Bloquant (réseau et
//! base) : lancé en arrière-plan, avec sa propre connexion à la base.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use zeroize::{Zeroize, Zeroizing};
use serde::{Deserialize, Serialize};

use super::account::Credentials;
use super::api::{self, Api, Record, RecordWrite};
use super::crypto::RecordKeys;
use super::data::{self, Command, HistoryItem, LocalItem, Mirror, MirrorTab, SharedSettings, TabSet};
use super::{SyncSettings, TabsSync};
use crate::store::Store;

/// Taille d'une page de lecture et d'un lot d'écriture.
const PAGE: u32 = 500;
const BATCH_RECORDS: usize = 200;
const BATCH_BYTES: usize = 4 * 1024 * 1024;

const KV_REVISION: &str = "sync.revision";
const KV_HISTORY: &str = "sync.history_watermark";
const KV_SNAPSHOT_AT: &str = "sync.snapshot_at";
const KV_SNAPSHOT_HASH: &str = "sync.snapshot_hash";
const KV_MIRROR: &str = "sync.mirror";
const KV_VAULT: &str = "sync.passwords_vault";

/// Écriture demandée explicitement (session nommée, action à distance…).
#[derive(Clone, PartialEq)]
pub struct Outgoing {
    pub collection: String,
    pub id: String,
    pub natural: String,
    /// Contenu en clair ; `None` : suppression.
    pub json: Option<String>,
}

/// Sans le contenu : il peut porter un mot de passe.
impl std::fmt::Debug for Outgoing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Outgoing({}/{}, {})", self.collection, self.id, if self.json.is_some() { "écriture" } else { "suppression" })
    }
}

impl Drop for Outgoing {
    fn drop(&mut self) {
        if self.collection == data::PASSWORDS {
            self.json.zeroize();
        }
    }
}

/// Onglet de la fenêtre principale, pour le mode miroir.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalTab {
    pub tab_id: u64,
    pub url: String,
    pub title: String,
}

/// État du mode miroir : dernière liste connue et correspondance entre ses
/// clés et les onglets d'ici. Conservé entre deux lancements (sans les
/// numéros d'onglets, qui changent : ils sont retrouvés par adresse).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct MirrorState {
    pub revision: i64,
    pub base: Vec<MirrorTab>,
    #[serde(skip)]
    pub keys: HashMap<String, u64>,
}

impl MirrorState {
    /// Rattache aux clés reçues les onglets d'ici de même adresse (activation
    /// du miroir, redémarrage) : ils ne sont pas rouverts en double.
    fn bind(&mut self, local: &[LocalTab], incoming: &[MirrorTab]) {
        for entry in incoming {
            if self.keys.contains_key(&entry.key) {
                continue;
            }
            let bound: HashSet<u64> = self.keys.values().copied().collect();
            if let Some(tab) = local.iter().find(|t| t.url == entry.url && !bound.contains(&t.tab_id)) {
                self.keys.insert(entry.key.clone(), tab.tab_id);
            }
        }
    }

    /// Liste miroir des onglets d'ici : les onglets déjà suivis gardent leur
    /// clé, les autres reprennent une clé libre de même adresse ou en reçoivent une.
    fn local_list(&mut self, device: &str, tabs: &[LocalTab]) -> Vec<MirrorTab> {
        let bound: HashSet<u64> = self.keys.values().copied().collect();
        for tab in tabs.iter().filter(|t| !bound.contains(&t.tab_id)) {
            let free = self
                .base
                .iter()
                .find(|entry| entry.url == tab.url && !self.keys.contains_key(&entry.key))
                .map(|entry| entry.key.clone());
            let key = free.unwrap_or_else(|| format!("{device}-{}", tab.tab_id));
            self.keys.insert(key, tab.tab_id);
        }
        let open: HashSet<u64> = tabs.iter().map(|t| t.tab_id).collect();
        self.keys.retain(|_, id| open.contains(id));
        tabs.iter()
            .filter(|tab| data::is_syncable_url(&tab.url))
            .filter_map(|tab| {
                let key = self.keys.iter().find(|(_, id)| **id == tab.tab_id)?.0.clone();
                Some(MirrorTab { key, url: tab.url.clone(), title: tab.title.clone() })
            })
            .collect()
    }
}

/// Ce que le cycle demande à l'interface.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// L'historique, les favoris, le zoom ou les autorisations ont changé.
    DataChanged,
    /// Les réglages partagés ont changé : à relire.
    SettingsChanged,
    /// Les applications installées ont changé.
    AppsChanged,
    /// Des extensions ont été installées, retirées ou réglées : le moteur doit les recharger.
    ExtensionsChanged,
    /// Des mots de passe ont été ajoutés, changés ou supprimés.
    PasswordsChanged,
    /// Ouvrir un onglet (envoyé depuis un autre appareil).
    Open(String),
    /// Fermer l'onglet ouvert sur cette adresse (demandé à distance).
    Close(String),
    /// Mode miroir : ouvrir, fermer ou naviguer.
    MirrorOpen { key: String, url: String },
    MirrorClose(u64),
    MirrorNavigate { tab_id: u64, url: String },
}

pub struct Input {
    pub database: PathBuf,
    /// Réglages partagés de l'application (lus et écrits par la collection `settings`).
    pub shared_settings: Arc<dyn SharedSettings>,
    /// Extensions du navigateur (absentes sur Android).
    pub extensions: Option<Arc<dyn data::ExtensionHost>>,
    /// Coffre des mots de passe (absent sur Android).
    pub passwords: Option<Arc<dyn data::PasswordHost>>,
    pub credentials: Credentials,
    pub settings: SyncSettings,
    pub device_name: String,
    /// Onglets de la fenêtre principale, s'ils sont connus.
    pub tabs: Option<TabSet>,
    pub mirror_tabs: Option<Vec<LocalTab>>,
    pub mirror: MirrorState,
    pub pending: Vec<Outgoing>,
    /// Tout relire depuis le début (collection activée, réinitialisation…).
    pub full: bool,
    /// Heure actuelle (ms).
    pub now: i64,
}

#[derive(Default)]
pub struct Output {
    pub effects: Vec<Effect>,
    pub mirror: MirrorState,
    /// Un autre appareil a écrit le miroir en même temps : refaire un cycle.
    pub again: bool,
    pub pulled: usize,
    pub pushed: usize,
    /// Le miroir a changé ailleurs pendant ce cycle : la liste d'ici sera
    /// renvoyée une fois les onglets reçus ouverts.
    mirror_changed: bool,
}

/// Effectue un cycle complet.
pub fn run(mut input: Input) -> Result<Output> {
    // Coffre en partie illisible : laissé de côté pour ce cycle, sinon ce qui
    // manque passerait pour supprimé, partout.
    if let Some(host) = input.passwords.as_ref().filter(|_| input.settings.passwords)
        && let Err(error) = host.list()
    {
        log::error!("mots de passe non synchronisés : {error:#}");
        input.passwords = None;
    }
    let store = Store::open(&input.database)?;
    let api = input.credentials.api()?;
    let keys = RecordKeys::new(&input.credentials.master_key()?);
    let device = input.credentials.device_id.clone();
    let mut output = Output { mirror: input.mirror.clone(), ..Output::default() };
    if output.mirror.base.is_empty()
        && let Some(saved) = store.get_value(KV_MIRROR)?.and_then(|json| serde_json::from_str::<MirrorState>(&json).ok())
    {
        output.mirror.base = saved.base;
        output.mirror.revision = saved.revision;
    }

    // 1. Relire.
    let vault = input.passwords.as_ref().filter(|_| input.settings.passwords).map(|host| host.name()).unwrap_or_default();
    let new_vault = is_new_vault(&store, &vault)?;
    let since = if input.full || new_vault { 0 } else { kv_i64(&store, KV_REVISION) };
    let (records, revision) = match pull(&api, since) {
        Err(error) if api::error_code(&error) == Some("resync_required") => pull(&api, 0)?,
        other => other?,
    };
    output.pulled = records.len();
    let mut pending = input.pending.clone();
    for record in &records {
        // Nos propres écritures reviennent : déjà appliquées ici.
        if record.device.as_deref() == Some(device.as_str()) {
            continue;
        }
        if let Err(error) = apply(&store, &input, &keys, record, &mut output, &mut pending) {
            log::warn!("synchronisation : {}/{} ignoré : {error:#}", record.collection, record.id);
        }
    }

    // 2. Envoyer.
    let mut writes = collect(&store, &input, &keys, &mut output)?;
    writes.extend(pending);
    let wipe_history = take_history_wipe(&store, &input)?;
    if wipe_history {
        api.delete_collection(data::HISTORY)?;
        store.clear_sync_collection(data::HISTORY)?;
    }
    output.pushed = push(&store, &api, &keys, &writes, &mut output)?;
    if input.settings.history {
        store.clear_sync_deleted(data::HISTORY)?;
    }

    // On ne retient que la révision relue : les écritures d'autres appareils
    // faites pendant notre envoi seront relues la prochaine fois.
    store.set_value(KV_REVISION, &revision.to_string())?;
    store.set_value(KV_VAULT, &vault)?;
    store.set_value(KV_MIRROR, &serde_json::to_string(&output.mirror)?)?;
    Ok(output)
}

fn kv_i64(store: &Store, key: &str) -> i64 {
    store.get_value(key).ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0)
}

fn pull(api: &Api, mut since: i64) -> Result<(Vec<Record>, i64)> {
    let mut records = Vec::new();
    loop {
        let page = api.records(since, PAGE)?;
        records.extend(page.records);
        since = page.revision;
        if !page.more {
            return Ok((records, since));
        }
    }
}

fn enabled(settings: &SyncSettings, collection: &str) -> bool {
    match collection {
        data::HISTORY => settings.history,
        data::BOOKMARKS => settings.bookmarks,
        data::SETTINGS => settings.settings,
        data::SITE_ZOOM | data::SITE_PERMISSIONS => settings.sites,
        data::APPS => settings.apps,
        _ => true,
    }
}

/// Applique un enregistrement venu d'un autre appareil.
fn apply(
    store: &Store,
    input: &Input,
    keys: &RecordKeys,
    record: &Record,
    output: &mut Output,
    pending: &mut Vec<Outgoing>,
) -> Result<()> {
    let collection = record.collection.as_str();
    let plain = match (&record.payload, record.deleted) {
        (Some(payload), false) => Some(String::from_utf8(keys.open(collection, &record.id, payload)?)?),
        _ => None,
    };
    let device = record.device.clone().unwrap_or_default();
    match collection {
        data::TABS | data::SNAPSHOTS | data::SESSIONS => match plain {
            Some(json) => {
                serde_json::from_str::<TabSet>(&json).context("onglets illisibles")?;
                store.set_sync_remote(collection, &record.id, &device, record.modified, &json)?;
            },
            None => store.remove_sync_remote(collection, &record.id)?,
        },
        data::MIRROR => {
            output.mirror.revision = record.revision;
            if input.settings.tabs != TabsSync::Mirror {
                return Ok(());
            }
            let incoming: Mirror = plain.map(|json| serde_json::from_str(&json)).transpose()?.unwrap_or_default();
            if let Some(local) = &input.mirror_tabs {
                output.mirror.bind(local, &incoming.tabs);
            }
            apply_mirror(&mut output.mirror, &incoming.tabs, &mut output.effects);
            output.mirror_changed = true;
        },
        data::COMMANDS => {
            let Some(json) = plain else { return Ok(()) };
            let command: Command = serde_json::from_str(&json)?;
            if command.target != input.credentials.device_id {
                return Ok(());
            }
            if data::is_syncable_url(&command.url) {
                output.effects.push(match command.action.as_str() {
                    "close" => Effect::Close(command.url),
                    _ => Effect::Open(command.url),
                });
            }
            // Exécutée : retirée du serveur.
            pending.push(Outgoing { collection: data::COMMANDS.into(), id: record.id.clone(), natural: String::new(), json: None });
        },
        data::HISTORY if input.settings.history => {
            match plain {
                Some(json) => {
                    let item: HistoryItem = serde_json::from_str(&json)?;
                    anyhow::ensure!(data::is_syncable_url(&item.url), "adresse d'historique invalide");
                    store.merge_history(&item.url, &item.title, item.visits, item.last_visit)?;
                    let local = HistoryItem::local(store, &item.url)?.unwrap_or(item);
                    store.set_sync_state(collection, &record.id, &local.url, &data::hash(&serde_json::to_string(&local)?))?;
                },
                None => {
                    if let Some((url, _)) = store.sync_state(collection, &record.id)? {
                        store.forget_history_url(&url)?;
                        store.remove_sync_state(collection, &record.id)?;
                    }
                },
            }
            push_once(&mut output.effects, Effect::DataChanged);
        },
        _ if data::STATEFUL.contains(&collection) && enabled(&input.settings, collection) => {
            let natural = store.sync_state(collection, &record.id)?.map(|(natural, _)| natural);
            match data::apply(store, input.shared_settings.as_ref(), collection, natural.as_deref(), plain.as_deref())? {
                Some(LocalItem { natural, json }) => store.set_sync_state(collection, &record.id, &natural, &data::hash(&json))?,
                None => store.remove_sync_state(collection, &record.id)?,
            }
            push_once(
                &mut output.effects,
                match collection {
                    data::SETTINGS => Effect::SettingsChanged,
                    data::APPS => Effect::AppsChanged,
                    _ => Effect::DataChanged,
                },
            );
        },
        data::EXTENSIONS => {
            let Some(host) = input.extensions.as_ref().filter(|_| input.settings.extensions) else { return Ok(()) };
            match plain {
                Some(json) => {
                    let mut item: data::ExtensionItem = serde_json::from_str(&json)?;
                    if !input.settings.extension_settings {
                        item.settings = None;
                    }
                    let local = extension_for_push(host.apply(&item)?, &input.settings);
                    store.set_sync_state(collection, &record.id, &local.id, &data::hash(&serde_json::to_string(&local)?))?;
                },
                None => {
                    if let Some((id, _)) = store.sync_state(collection, &record.id)? {
                        host.remove(&id)?;
                        store.remove_sync_state(collection, &record.id)?;
                    }
                },
            }
            push_once(&mut output.effects, Effect::ExtensionsChanged);
        },
        data::PASSWORDS => {
            let Some(host) = input.passwords.as_ref().filter(|_| input.settings.passwords) else { return Ok(()) };
            apply_password(store, host.as_ref(), keys, record, plain.map(Zeroizing::new))?;
            push_once(&mut output.effects, Effect::PasswordsChanged);
        },
        // Collection désactivée ici, ou inconnue de cette version.
        _ => {},
    }
    Ok(())
}

/// Mots de passe tout juste activés, ou coffre `vault` (vide : désactivés)
/// différent de celui du dernier cycle : ce qu'on savait du serveur est
/// oublié, et tout est à relire.
fn is_new_vault(store: &Store, vault: &str) -> Result<bool> {
    if vault.is_empty() || store.get_value(KV_VAULT)?.as_deref() == Some(vault) {
        return Ok(false);
    }
    store.clear_sync_collection(data::PASSWORDS)?;
    Ok(true)
}

/// Empreinte d'un identifiant, gardée dans la base (en clair) pour savoir s'il
/// a changé : calculée avec une clé du compte, car celle de [`data::hash`]
/// permettrait à qui lit la base d'essayer des mots de passe.
fn password_fingerprint(keys: &RecordKeys, json: &str) -> String {
    keys.record_id("passwords-state", json)
}

fn password_json(item: &data::PasswordItem) -> Result<Zeroizing<String>> {
    // L'erreur de `serde` pourrait citer la valeur : elle n'est pas rapportée.
    serde_json::to_string(item).map(Zeroizing::new).map_err(|_| anyhow::anyhow!("identifiant illisible"))
}

/// Identifiant reçu : la version la plus récente gagne, suppressions comprises.
/// L'état retenu est toujours celui du serveur : si la version d'ici reste,
/// elle en diffère et repart au même cycle. La clé naturelle (site et nom)
/// n'est jamais écrite dans la base.
fn apply_password(
    store: &Store,
    host: &dyn data::PasswordHost,
    keys: &RecordKeys,
    record: &Record,
    json: Option<Zeroizing<String>>,
) -> Result<()> {
    let state = |json: &str| store.set_sync_state(data::PASSWORDS, &record.id, "", &password_fingerprint(keys, json));
    match json {
        Some(json) => {
            let item: data::PasswordItem = serde_json::from_str(&json).map_err(|_| anyhow::anyhow!("identifiant illisible"))?;
            anyhow::ensure!(keys.record_id(data::PASSWORDS, &item.natural()) == record.id, "identifiant rangé à la mauvaise place");
            host.apply(&item)?;
            state(&password_json(&item)?)
        },
        None => {
            let known = store.sync_state(data::PASSWORDS, &record.id)?;
            for local in host.list()? {
                if keys.record_id(data::PASSWORDS, &local.natural()) != record.id {
                    continue;
                }
                let unchanged = known.as_ref().is_some_and(|(_, hash)| {
                    password_json(&local).is_ok_and(|json| password_fingerprint(keys, &json) == *hash)
                });
                // Changé ici après la suppression : gardé, et renvoyé.
                if unchanged || local.modified <= record.modified {
                    host.remove(&local)?;
                }
            }
            store.remove_sync_state(data::PASSWORDS, &record.id)
        },
    }
}

/// Mots de passe ajoutés, changés ou supprimés ici depuis le dernier envoi.
fn collect_passwords(store: &Store, host: &dyn data::PasswordHost, keys: &RecordKeys) -> Result<Vec<Outgoing>> {
    let mut writes = Vec::new();
    let states = store.sync_states(data::PASSWORDS)?;
    let mut present = HashSet::new();
    for item in host.list()? {
        let id = keys.record_id(data::PASSWORDS, &item.natural());
        let mut json = password_json(&item)?;
        if states.get(&id).is_none_or(|(_, known)| *known != password_fingerprint(keys, &json)) {
            writes.push(Outgoing {
                collection: data::PASSWORDS.into(),
                id: id.clone(),
                natural: String::new(),
                json: Some(std::mem::take(&mut *json)),
            });
        }
        present.insert(id);
    }
    for id in states.into_keys().filter(|id| !present.contains(id)) {
        writes.push(Outgoing { collection: data::PASSWORDS.into(), id, natural: String::new(), json: None });
    }
    Ok(writes)
}

/// Extension telle qu'envoyée : sans ses réglages s'ils ne sont pas synchronisés.
fn extension_for_push(mut item: data::ExtensionItem, settings: &SyncSettings) -> data::ExtensionItem {
    if !settings.extension_settings {
        item.settings = None;
    }
    item
}

fn push_once(effects: &mut Vec<Effect>, effect: Effect) {
    if !effects.contains(&effect) {
        effects.push(effect);
    }
}

/// Liste miroir reçue : ouvre, ferme ou fait naviguer les onglets d'ici.
fn apply_mirror(state: &mut MirrorState, incoming: &[MirrorTab], effects: &mut Vec<Effect>) {
    let before: HashMap<&str, &MirrorTab> = state.base.iter().map(|t| (t.key.as_str(), t)).collect();
    let after: HashMap<&str, &MirrorTab> = incoming.iter().map(|t| (t.key.as_str(), t)).collect();
    for tab in incoming {
        match (before.get(tab.key.as_str()), state.keys.get(&tab.key)) {
            (Some(old), Some(&tab_id)) if old.url != tab.url => {
                effects.push(Effect::MirrorNavigate { tab_id, url: tab.url.clone() })
            },
            (_, None) if data::is_syncable_url(&tab.url) => {
                effects.push(Effect::MirrorOpen { key: tab.key.clone(), url: tab.url.clone() })
            },
            _ => {},
        }
    }
    for old in &state.base {
        if !after.contains_key(old.key.as_str())
            && let Some(tab_id) = state.keys.remove(&old.key)
        {
            effects.push(Effect::MirrorClose(tab_id));
        }
    }
    state.base = incoming.to_vec();
}

/// Ce qui a changé ici depuis le dernier envoi.
fn collect(store: &Store, input: &Input, keys: &RecordKeys, output: &mut Output) -> Result<Vec<Outgoing>> {
    let mut writes = Vec::new();
    let settings = &input.settings;
    let device = input.credentials.device_id.as_str();

    for &collection in data::STATEFUL {
        if !enabled(settings, collection) {
            continue;
        }
        let states = store.sync_states(collection)?;
        let mut present = HashSet::new();
        for item in data::local_items(store, input.shared_settings.as_ref(), collection)? {
            let id = record_id(keys, collection, &item.natural);
            let hash = data::hash(&item.json);
            if states.get(&id).is_none_or(|(_, known)| *known != hash) {
                writes.push(Outgoing { collection: collection.into(), id: id.clone(), natural: item.natural, json: Some(item.json) });
            }
            present.insert(id);
        }
        for (id, (natural, _)) in states {
            if !present.contains(&id) {
                writes.push(Outgoing { collection: collection.into(), id, natural, json: None });
            }
        }
    }

    // Extensions : installées, désinstallées, activées, réglées ici.
    if settings.extensions
        && let Some(host) = &input.extensions
    {
        let states = store.sync_states(data::EXTENSIONS)?;
        let mut present = HashSet::new();
        for item in host.list()? {
            let item = extension_for_push(item, settings);
            let id = record_id(keys, data::EXTENSIONS, &item.id);
            let json = serde_json::to_string(&item)?;
            if states.get(&id).is_none_or(|(_, known)| *known != data::hash(&json)) {
                writes.push(Outgoing { collection: data::EXTENSIONS.into(), id: id.clone(), natural: item.id.clone(), json: Some(json) });
            }
            present.insert(id);
        }
        for (id, (natural, _)) in states {
            if !present.contains(&id) {
                writes.push(Outgoing { collection: data::EXTENSIONS.into(), id, natural, json: None });
            }
        }
    }

    if settings.passwords
        && let Some(host) = &input.passwords
    {
        writes.extend(collect_passwords(store, host.as_ref(), keys)?);
    }

    if settings.history {
        let horizon = if settings.history_days == 0 { 0 } else { input.now / 1000 - i64::from(settings.history_days) * 86_400 };
        let since = kv_i64(store, KV_HISTORY).saturating_sub(1).max(horizon);
        let states = store.sync_states(data::HISTORY)?;
        for entry in store.history_since(since)? {
            if !data::is_syncable_url(&entry.url) {
                continue;
            }
            let item = HistoryItem { url: entry.url, title: entry.title, visits: entry.visit_count, last_visit: entry.last_visit };
            let json = serde_json::to_string(&item)?;
            let id = keys.record_id(data::HISTORY, &item.url);
            if states.get(&id).is_none_or(|(_, known)| *known != data::hash(&json)) {
                writes.push(Outgoing { collection: data::HISTORY.into(), id, natural: item.url, json: Some(json) });
            }
        }
        for url in store.sync_deleted(data::HISTORY)? {
            let id = keys.record_id(data::HISTORY, &url);
            if url != "*" && states.contains_key(&id) {
                writes.push(Outgoing { collection: data::HISTORY.into(), id, natural: url, json: None });
            }
        }
    }

    // Onglets de cet appareil, vus par les autres.
    let own_tabs = store.sync_state(data::TABS, device)?;
    match (&settings.tabs, &input.tabs) {
        (TabsSync::Devices, Some(tabs)) => {
            let set = TabSet {
                device_id: device.into(),
                device: input.device_name.clone(),
                platform: std::env::consts::OS.into(),
                updated: 0,
                ..tabs.clone()
            };
            let hash = data::hash(&serde_json::to_string(&set)?);
            if own_tabs.as_ref().is_none_or(|(_, known)| *known != hash) {
                let json = serde_json::to_string(&TabSet { updated: input.now, ..set })?;
                writes.push(Outgoing { collection: data::TABS.into(), id: device.into(), natural: hash, json: Some(json) });
            }
        },
        (TabsSync::Devices, None) => {},
        _ => {
            if own_tabs.is_some() {
                writes.push(Outgoing { collection: data::TABS.into(), id: device.into(), natural: String::new(), json: None });
            }
        },
    }

    // Mode miroir : liste partagée, écrite seulement si elle a changé ici.
    if settings.tabs == TabsSync::Mirror
        && !output.mirror_changed
        && let Some(local) = &input.mirror_tabs
    {
        let list = output.mirror.local_list(device, local);
        if list != output.mirror.base {
            let mirror = Mirror { updated: input.now, device: device.into(), tabs: list };
            writes.push(Outgoing { collection: data::MIRROR.into(), id: "main".into(), natural: String::new(), json: Some(serde_json::to_string(&mirror)?) });
        }
    }

    // Instantané automatique, si l'heure est venue et que les onglets ont changé.
    if settings.snapshots
        && let Some(tabs) = &input.tabs
        && !tabs.tabs.is_empty()
    {
        let hash = data::hash(&serde_json::to_string(tabs)?);
        let due = input.now - kv_i64(store, KV_SNAPSHOT_AT) >= i64::from(settings.snapshot_minutes.max(5)) * 60_000;
        if due && store.get_value(KV_SNAPSHOT_HASH)?.as_deref() != Some(hash.as_str()) {
            let id = format!("{device}-{}", input.now);
            let json = serde_json::to_string(&TabSet {
                device_id: device.into(),
                device: input.device_name.clone(),
                updated: input.now,
                ..tabs.clone()
            })?;
            store.set_sync_remote(data::SNAPSHOTS, &id, device, input.now, &json)?;
            writes.push(Outgoing { collection: data::SNAPSHOTS.into(), id, natural: String::new(), json: Some(json) });
            store.set_value(KV_SNAPSHOT_AT, &input.now.to_string())?;
            store.set_value(KV_SNAPSHOT_HASH, &hash)?;
        }
        // Les plus anciens de cet appareil au-delà du nombre gardé.
        let mine: Vec<String> = store
            .sync_remotes(data::SNAPSHOTS)?
            .into_iter()
            .filter(|(_, owner, _, _)| owner == device)
            .map(|(id, ..)| id)
            .collect();
        for id in mine.into_iter().skip(settings.snapshot_keep.max(1) as usize) {
            store.remove_sync_remote(data::SNAPSHOTS, &id)?;
            writes.push(Outgoing { collection: data::SNAPSHOTS.into(), id, natural: String::new(), json: None });
        }
    }
    Ok(writes)
}

fn record_id(keys: &RecordKeys, collection: &str, natural: &str) -> String {
    if collection == data::SETTINGS { data::SETTINGS.into() } else { keys.record_id(collection, natural) }
}

/// « Effacer l'historique » ici : effacé partout.
fn take_history_wipe(store: &Store, input: &Input) -> Result<bool> {
    Ok(input.settings.history && store.sync_deleted(data::HISTORY)?.iter().any(|url| url == "*"))
}

/// Envoie par lots ; met à jour ce qui est connu du serveur.
fn push(store: &Store, api: &Api, keys: &RecordKeys, writes: &[Outgoing], output: &mut Output) -> Result<usize> {
    let mut sent = 0;
    let mut index = 0;
    let mut newest_visit = 0;
    while index < writes.len() {
        let mut batch = Vec::new();
        let mut bytes = 0;
        while index < writes.len() && batch.len() < BATCH_RECORDS && (bytes < BATCH_BYTES || batch.is_empty()) {
            let write = &writes[index];
            let payload = write.json.as_ref().map(|json| keys.seal(&write.collection, &write.id, json.as_bytes()));
            bytes += payload.as_ref().map_or(0, Vec::len);
            let if_revision = (write.collection == data::MIRROR).then_some(output.mirror.revision);
            batch.push((write, RecordWrite { collection: write.collection.clone(), id: write.id.clone(), payload, if_revision }));
            index += 1;
        }
        let records: Vec<RecordWrite> = batch.iter().map(|(_, record)| record.clone()).collect();
        let response = api.write(&records)?;
        for ((write, _), result) in batch.iter().zip(&response.results) {
            if result.status != "ok" {
                output.again = true;
                continue;
            }
            sent += 1;
            match (&write.json, write.collection.as_str()) {
                // Copies locales tenues par l'interface, ou rien à retenir.
                (_, data::COMMANDS | data::SESSIONS | data::SNAPSHOTS) => {},
                (Some(json), data::MIRROR) => {
                    output.mirror.revision = result.revision;
                    output.mirror.base = serde_json::from_str::<Mirror>(json)?.tabs;
                },
                // Pour les onglets, `natural` porte l'empreinte sans la date.
                (Some(_), data::TABS) => store.set_sync_state(data::TABS, &write.id, "", &write.natural)?,
                (Some(json), data::PASSWORDS) => {
                    store.set_sync_state(data::PASSWORDS, &write.id, "", &password_fingerprint(keys, json))?
                },
                (Some(json), collection) => store.set_sync_state(collection, &write.id, &write.natural, &data::hash(json))?,
                (None, collection) => store.remove_sync_state(collection, &write.id)?,
            }
            if write.collection == data::HISTORY
                && let Some(json) = &write.json
                && let Ok(item) = serde_json::from_str::<HistoryItem>(json)
            {
                newest_visit = newest_visit.max(item.last_visit);
            }
        }
    }
    if newest_visit > kv_i64(store, KV_HISTORY) {
        store.set_value(KV_HISTORY, &newest_visit.to_string())?;
    }
    Ok(sent)
}

#[cfg(test)]
#[path = "password_tests.rs"]
mod password_tests;

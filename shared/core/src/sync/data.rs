//! Données synchronisées (server/PROTOCOLE.md § 6) : leur forme dans les
//! enregistrements chiffrés, et le passage entre ces enregistrements et la
//! base locale ou les réglages.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::store::{InstalledApp, SessionGroup, SessionTab, Store};

pub const TABS: &str = "tabs";
pub const MIRROR: &str = "mirror";
pub const COMMANDS: &str = "commands";
pub const HISTORY: &str = "history";
pub const BOOKMARKS: &str = "bookmarks";
pub const SETTINGS: &str = "settings";
pub const SITE_ZOOM: &str = "site-zoom";
pub const SITE_PERMISSIONS: &str = "site-permissions";
pub const APPS: &str = "apps";
pub const SNAPSHOTS: &str = "snapshots";
pub const SESSIONS: &str = "sessions";
pub const EXTENSIONS: &str = "extensions";
pub const PASSWORDS: &str = "passwords";

/// Réglages partagés entre appareils (thème, recherche, confidentialité…),
/// sous forme d'objet JSON. Chaque application décide lesquels : ceux
/// propres à l'appareil (GPU, dossiers…) ne voyagent pas.
pub trait SharedSettings: Send + Sync {
    /// Réglages partagés de cet appareil (clés dans un ordre stable).
    fn read(&self) -> Result<serde_json::Value>;
    /// Reprend les réglages partagés reçus d'un autre appareil.
    fn write(&self, shared: &serde_json::Value) -> Result<()>;
}

/// Empreinte d'un contenu, pour savoir s'il a changé depuis le dernier envoi.
pub fn hash(json: &str) -> String {
    Sha256::digest(json.as_bytes())[..16].iter().map(|b| format!("{b:02x}")).collect()
}

// --- Onglets ---------------------------------------------------------------

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TabEntry {
    pub url: String,
    pub title: String,
    /// Indice dans `groups`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub active: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct GroupEntry {
    pub title: String,
    pub color: String,
    pub collapsed: bool,
}

/// Onglets ouverts d'un appareil (collection `tabs`), instantané
/// (`snapshots`) ou session nommée (`sessions`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct TabSet {
    /// Nom de la session (sessions nommées).
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Appareil d'origine : id et nom.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub device_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub device: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub platform: String,
    /// Date (ms).
    pub updated: i64,
    pub tabs: Vec<TabEntry>,
    pub groups: Vec<GroupEntry>,
}

impl TabSet {
    /// Depuis la session de la fenêtre principale ; les pages internes
    /// (nouvel onglet, réglages…) ne voyagent pas.
    pub fn from_session(tabs: &[SessionTab], groups: &[SessionGroup]) -> Self {
        let group_entries: Vec<GroupEntry> = groups
            .iter()
            .map(|g| GroupEntry { title: g.title.clone(), color: g.color.clone(), collapsed: g.collapsed })
            .collect();
        let tabs = tabs
            .iter()
            .filter(|tab| is_syncable_url(&tab.url))
            .map(|tab| TabEntry {
                url: tab.url.clone(),
                title: tab.title.clone(),
                group: tab.group_id.and_then(|id| groups.iter().position(|g| g.id == id)),
                active: tab.active,
            })
            .collect();
        Self { tabs, groups: group_entries, ..Self::default() }
    }

}

/// Adresse qui a un sens sur un autre appareil.
pub fn is_syncable_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

/// Onglet du mode miroir : `key` le suit d'un appareil à l'autre.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct MirrorTab {
    pub key: String,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Mirror {
    pub updated: i64,
    pub device: String,
    pub tabs: Vec<MirrorTab>,
}

/// Action à distance (collection `commands`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Command {
    pub target: String,
    /// « open » ou « close ».
    pub action: String,
    pub url: String,
    pub from: String,
    pub created: i64,
}

// --- Historique ---------------------------------------------------------------

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct HistoryItem {
    pub url: String,
    pub title: String,
    pub visits: i64,
    /// Secondes depuis l'époque Unix (comme la base locale).
    pub last_visit: i64,
}

impl HistoryItem {
    pub fn local(store: &Store, url: &str) -> Result<Option<Self>> {
        Ok(store.history_entry(url)?.map(|entry| Self {
            url: entry.url,
            title: entry.title,
            visits: entry.visit_count,
            last_visit: entry.last_visit,
        }))
    }
}

// --- Collections « à état » ----------------------------------------------------

/// Élément local d'une collection : sa clé naturelle et son contenu.
#[derive(Clone, Debug, PartialEq)]
pub struct LocalItem {
    pub natural: String,
    pub json: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct BookmarkItem {
    url: String,
    title: String,
    folder: String,
    position: i64,
    created: i64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct ZoomItem {
    host: String,
    zoom: f32,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct PermissionItem {
    origin: String,
    kind: String,
    allow: bool,
    updated: i64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
struct AppItem {
    name: String,
    start_url: String,
    #[serde(with = "super::api::b64")]
    icon: Vec<u8>,
    theme_color: Option<u32>,
    gpu: String,
    created: i64,
}

fn json<T: Serialize>(value: &T) -> String {
    serde_json::to_string(value).expect("sérialisation JSON")
}

/// Extension du navigateur synchronisée : installée depuis le Chrome Web
/// Store, avec ses réglages synchronisés (`chrome.storage.sync`) s'ils sont connus.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ExtensionItem {
    /// Identifiant du Chrome Web Store (32 lettres a-p).
    pub id: String,
    pub name: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<serde_json::Value>,
}

/// Extensions du navigateur, pour la synchronisation (ordinateur ; absent
/// là où il n'y a pas d'extensions, comme Android). Appelé hors du fil
/// principal : les installations peuvent télécharger.
pub trait ExtensionHost: Send + Sync {
    /// Extensions du Chrome Web Store installées ici.
    fn list(&self) -> Result<Vec<ExtensionItem>>;
    /// Installe, active ou règle une extension reçue ; renvoie son état ici.
    fn apply(&self, item: &ExtensionItem) -> Result<ExtensionItem>;
    /// Désinstalle une extension supprimée sur un autre appareil.
    fn remove(&self, id: &str) -> Result<()>;
}

/// Identifiant enregistré par le gestionnaire de mots de passe (ordinateur).
/// `Debug` ne montre ni le mot de passe ni la note.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PasswordItem {
    /// Origine du site (« https://exemple.fr »).
    pub origin: String,
    pub username: String,
    pub password: titanfox_ipc::Secret,
    #[serde(skip_serializing_if = "titanfox_ipc::Secret::is_empty")]
    pub note: titanfox_ipc::Secret,
    /// Dates (ms) ; `modified` départage deux versions.
    pub created: i64,
    pub modified: i64,
}

impl PasswordItem {
    /// Clé naturelle : un identifiant par site et par nom.
    pub fn natural(&self) -> String {
        format!("{}\n{}", self.origin, self.username)
    }
}

/// Faut-il reprendre l'identifiant reçu (modifié à `incoming`, en ms) ? Le
/// plus récent gagne, entre la version d'ici (`local`) et sa suppression ici
/// (`deleted`) ; à égalité, celui du serveur, pour que tous s'accordent.
pub fn takes_incoming(incoming: i64, local: Option<i64>, deleted: Option<i64>) -> bool {
    incoming >= local.or(deleted).unwrap_or(i64::MIN)
}

/// Coffre des mots de passe, pour la synchronisation (ordinateur ; absent
/// sur Android). Appelé hors du fil principal.
pub trait PasswordHost: Send + Sync {
    /// Identifiant du coffre. Un autre coffre (recréé, vidé, fichier supprimé)
    /// repart de ce qu'a le serveur : son vide n'est pas une suppression.
    fn name(&self) -> String;
    /// Tous les identifiants d'ici ; une erreur si l'un d'eux est illisible.
    fn list(&self) -> Result<Vec<PasswordItem>>;
    /// Reprend un identifiant reçu, si [`takes_incoming`] le dit.
    fn apply(&self, item: &PasswordItem) -> Result<()>;
    /// Supprime un identifiant supprimé sur un autre appareil.
    fn remove(&self, item: &PasswordItem) -> Result<()>;
}

/// Les collections à état que gère [`local_items`] et [`apply`].
pub const STATEFUL: &[&str] = &[BOOKMARKS, SETTINGS, SITE_ZOOM, SITE_PERMISSIONS, APPS];

/// Contenu local d'une collection à état.
pub fn local_items(store: &Store, settings: &dyn SharedSettings, collection: &str) -> Result<Vec<LocalItem>> {
    Ok(match collection {
        BOOKMARKS => store
            .all_bookmarks()?
            .into_iter()
            .filter(|b| is_syncable_url(&b.url))
            .map(|b| LocalItem {
                natural: b.url.clone(),
                json: json(&BookmarkItem { url: b.url, title: b.title, folder: b.folder, position: b.position, created: b.created }),
            })
            .collect(),
        SETTINGS => vec![LocalItem { natural: SETTINGS.into(), json: settings.read()?.to_string() }],
        SITE_ZOOM => store
            .site_zooms()?
            .into_iter()
            .map(|(host, zoom)| LocalItem { natural: host.clone(), json: json(&ZoomItem { host, zoom }) })
            .collect(),
        SITE_PERMISSIONS => store
            .permissions()?
            .into_iter()
            .map(|p| LocalItem {
                natural: format!("{} {}", p.origin, p.kind),
                json: json(&PermissionItem { origin: p.origin, kind: p.kind, allow: p.allow, updated: p.updated }),
            })
            .collect(),
        APPS => store.apps()?.into_iter().map(|app| LocalItem { natural: app.start_url.clone(), json: json(&app_item(&app)) }).collect(),
        other => anyhow::bail!("collection sans état : {other}"),
    })
}

fn app_item(app: &InstalledApp) -> AppItem {
    AppItem {
        name: app.name.clone(),
        start_url: app.start_url.clone(),
        icon: app.icon_png.clone(),
        theme_color: app.theme_color,
        gpu: serde_json::to_value(app.gpu).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default(),
        created: app.created,
    }
}

/// Applique localement un élément reçu (`json`) ou sa suppression (`None`,
/// clé naturelle connue). Renvoie l'élément tel qu'il est maintenant ici.
pub fn apply(
    store: &Store,
    settings: &dyn SharedSettings,
    collection: &str,
    natural: Option<&str>,
    json_text: Option<&str>,
) -> Result<Option<LocalItem>> {
    let Some(text) = json_text else {
        let natural = natural.context("suppression sans clé connue")?;
        match collection {
            BOOKMARKS => store.remove_bookmark(natural)?,
            SITE_ZOOM => store.set_site_zoom(natural, None)?,
            SITE_PERMISSIONS => {
                if let Some((origin, kind)) = natural.rsplit_once(' ') {
                    store.remove_permission(origin, kind)?;
                }
            },
            APPS => {
                if let Some(app) = store.app_by_start_url(natural)? {
                    store.remove_app(app.id)?;
                }
            },
            // Les réglages ne se suppriment pas.
            _ => {},
        }
        return Ok(None);
    };
    let item = match collection {
        BOOKMARKS => {
            let b: BookmarkItem = serde_json::from_str(text)?;
            anyhow::ensure!(is_syncable_url(&b.url), "adresse de favori invalide");
            store.put_bookmark(&b.url, &b.title, &b.folder, b.position, b.created)?;
            LocalItem { natural: b.url.clone(), json: json(&b) }
        },
        SETTINGS => {
            let shared: serde_json::Value = serde_json::from_str(text)?;
            settings.write(&shared).context("réglages reçus illisibles")?;
            LocalItem { natural: SETTINGS.into(), json: settings.read()?.to_string() }
        },
        SITE_ZOOM => {
            let z: ZoomItem = serde_json::from_str(text)?;
            store.set_site_zoom(&z.host, Some(z.zoom.clamp(0.25, 5.0)))?;
            LocalItem { natural: z.host.clone(), json: json(&z) }
        },
        SITE_PERMISSIONS => {
            let p: PermissionItem = serde_json::from_str(text)?;
            store.set_permission(&p.origin, &p.kind, p.allow, p.updated)?;
            LocalItem { natural: format!("{} {}", p.origin, p.kind), json: json(&p) }
        },
        APPS => {
            let a: AppItem = serde_json::from_str(text)?;
            anyhow::ensure!(is_syncable_url(&a.start_url), "adresse d'application invalide");
            let gpu = serde_json::from_value(serde_json::Value::String(a.gpu.clone())).unwrap_or_default();
            let app = InstalledApp {
                id: 0,
                name: a.name.clone(),
                start_url: a.start_url.clone(),
                icon_png: a.icon.clone(),
                theme_color: a.theme_color,
                gpu,
                created: a.created,
            };
            store.save_app(&app)?;
            let saved = store.app_by_start_url(&a.start_url)?.unwrap_or(app);
            LocalItem { natural: a.start_url.clone(), json: json(&app_item(&saved)) }
        },
        other => anyhow::bail!("collection sans état : {other}"),
    };
    Ok(Some(item))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Réglages partagés en mémoire, pour les essais.
    #[derive(Default)]
    pub(crate) struct MemorySettings(pub(crate) std::sync::Mutex<serde_json::Value>);

    impl SharedSettings for MemorySettings {
        fn read(&self) -> Result<serde_json::Value> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn write(&self, shared: &serde_json::Value) -> Result<()> {
            *self.0.lock().unwrap() = shared.clone();
            Ok(())
        }
    }

    fn session_tab(url: &str, active: bool, group_id: Option<u64>) -> SessionTab {
        SessionTab {
            url: url.into(),
            title: format!("Titre de {url}"),
            active,
            hibernated: false,
            zoom: 1.0,
            keep_awake: false,
            group_id,
        }
    }

    #[test]
    fn tab_sets_skip_internal_pages_and_keep_groups() {
        let groups = vec![SessionGroup { id: 7, title: "Travail".into(), color: "blue".into(), collapsed: false }];
        let set = TabSet::from_session(
            &[
                session_tab("titanfox://nouvel-onglet", false, None),
                session_tab("https://exemple.fr/", true, Some(7)),
                session_tab("http://local.lan/", false, None),
            ],
            &groups,
        );
        assert_eq!(set.tabs.len(), 2);
        assert_eq!(set.tabs[0].group, Some(0));
        assert!(set.tabs[0].active);
        assert_eq!(set.groups[0].title, "Travail");
        let json = serde_json::to_string(&set).unwrap();
        assert!(!json.contains("name"), "champs vides omis : {json}");
        assert_eq!(serde_json::from_str::<TabSet>(&json).unwrap(), set);
    }

    #[test]
    fn stateful_collections_round_trip_through_the_store() {
        let store = Store::in_memory().unwrap();
        let profile = MemorySettings::default();

        store.add_bookmark("https://exemple.fr/", "Exemple", "Barre de favoris", 10).unwrap();
        store.set_site_zoom("exemple.fr", Some(1.25)).unwrap();
        store.set_permission("https://exemple.fr", "camera", true, 5).unwrap();
        let items: Vec<_> = [BOOKMARKS, SITE_ZOOM, SITE_PERMISSIONS]
            .iter()
            .map(|c| (c, local_items(&store, &profile, c).unwrap().remove(0)))
            .collect();

        let other = Store::in_memory().unwrap();
        for (collection, item) in &items {
            let applied = apply(&other, &profile, collection, None, Some(&item.json)).unwrap().unwrap();
            assert_eq!(&applied, item, "{collection} identique une fois appliqué");
        }
        assert_eq!(other.site_zoom("exemple.fr").unwrap(), Some(1.25));
        assert_eq!(other.permission("https://exemple.fr", "camera").unwrap(), Some(true));
        assert_eq!(other.all_bookmarks().unwrap()[0].folder, "Barre de favoris");

        apply(&other, &profile, BOOKMARKS, Some("https://exemple.fr/"), None).unwrap();
        apply(&other, &profile, SITE_PERMISSIONS, Some("https://exemple.fr camera"), None).unwrap();
        assert!(other.all_bookmarks().unwrap().is_empty());
        assert_eq!(other.permission("https://exemple.fr", "camera").unwrap(), None);
    }
}

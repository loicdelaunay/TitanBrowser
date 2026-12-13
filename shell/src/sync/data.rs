//! Données synchronisées (server/PROTOCOLE.md § 6) : leur forme dans les
//! enregistrements chiffrés, et le passage entre ces enregistrements et la
//! base locale ou les réglages.

use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::settings::SettingsFile;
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

/// Réglages partagés entre appareils. Les autres (GPU, moteur, dossier de
/// téléchargement, mises à jour, panneaux latéraux liés aux applications
/// locales…) restent propres à chaque appareil.
pub const SHARED_SETTINGS: &[&str] = &[
    "theme_mode",
    "color",
    "style",
    "contrast",
    "tab_layout",
    "search_engine",
    "adblock_enabled",
    "filter_lists",
    "adblock_exceptions",
    "restore_session",
    "hibernate_after_minutes",
    "density",
    "bookmarks_bar",
    "bookmarks_bar_folder",
    "bookmarks_bar_labels",
    "search_suggestions",
    "inline_autocomplete",
    "svg_color_fix",
    "default_zoom",
    "zoom_per_site",
    "address_bar_width",
    "home",
    "tab_theme_color",
    "privacy",
    "dark_mode",
    "clear_cache_on_exit",
];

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

    /// Même contenu (à la date près) : rien à renvoyer.
    pub fn same_tabs(&self, other: &Self) -> bool {
        self.tabs == other.tabs && self.groups == other.groups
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

/// Les collections à état que gère [`local_items`] et [`apply`].
pub const STATEFUL: &[&str] = &[BOOKMARKS, SETTINGS, SITE_ZOOM, SITE_PERMISSIONS, APPS];

/// Contenu local d'une collection à état.
pub fn local_items(store: &Store, profile_dir: &Path, collection: &str) -> Result<Vec<LocalItem>> {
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
        SETTINGS => vec![LocalItem { natural: SETTINGS.into(), json: shared_settings(profile_dir)?.to_string() }],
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
pub fn apply(store: &Store, profile_dir: &Path, collection: &str, natural: Option<&str>, json_text: Option<&str>) -> Result<Option<LocalItem>> {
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
            apply_shared_settings(profile_dir, &shared)?;
            LocalItem { natural: SETTINGS.into(), json: shared_settings(profile_dir)?.to_string() }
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

/// Réglages partagés de cet appareil (clés triées : empreinte stable).
fn shared_settings(profile_dir: &Path) -> Result<serde_json::Value> {
    let file = SettingsFile::load(profile_dir);
    let all = serde_json::to_value(&file.settings)?;
    let mut shared = serde_json::Map::new();
    for key in SHARED_SETTINGS {
        if let Some(value) = all.get(*key) {
            shared.insert((*key).to_owned(), value.clone());
        }
    }
    Ok(serde_json::Value::Object(shared))
}

/// Reprend les réglages partagés reçus ; les autres restent ceux de l'appareil.
fn apply_shared_settings(profile_dir: &Path, shared: &serde_json::Value) -> Result<()> {
    let mut file = SettingsFile::load(profile_dir);
    let mut all = serde_json::to_value(&file.settings)?;
    if let (Some(all), Some(shared)) = (all.as_object_mut(), shared.as_object()) {
        for (key, value) in shared {
            if SHARED_SETTINGS.contains(&key.as_str()) {
                all.insert(key.clone(), value.clone());
            }
        }
    }
    file.settings = serde_json::from_value(all).context("réglages reçus illisibles")?;
    file.save();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let profile = std::env::temp_dir().join(format!("titanfox-sync-data-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();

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
        let _ = std::fs::remove_dir_all(&profile);
    }

    #[test]
    fn only_shared_settings_travel() {
        let profile = std::env::temp_dir().join(format!("titanfox-sync-settings-{}", std::process::id()));
        std::fs::create_dir_all(&profile).unwrap();
        let mut file = SettingsFile::load(&profile);
        file.settings.default_zoom = 1.5;
        file.settings.cache_size_mb = 999;
        file.save();
        let shared = shared_settings(&profile).unwrap();
        assert_eq!(shared["default_zoom"], 1.5);
        assert!(shared.get("cache_size_mb").is_none(), "réglage propre à l'appareil");

        let mut incoming = shared.clone();
        incoming["default_zoom"] = serde_json::json!(0.9);
        incoming["cache_size_mb"] = serde_json::json!(1);
        apply_shared_settings(&profile, &incoming).unwrap();
        let after = SettingsFile::load(&profile).settings;
        assert_eq!(after.default_zoom, 0.9);
        assert_eq!(after.cache_size_mb, 999, "jamais écrasé par un autre appareil");
        let _ = std::fs::remove_dir_all(&profile);
    }
}

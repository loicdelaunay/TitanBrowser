//! Base SQLite de TitanFox (`titanfox.db`, à côté de l'exécutable en mode
//! portable) : marque-pages, historique, session et onglets en veille,
//! applications installées.
//!
//! Le moteur écrit dans la même base : son cache HTTP (table `disk_cache`,
//! gérée par Servo) et les listes de filtres du bloqueur (`filter_lists`).
//! Le shell ne lit ces tables que pour en afficher la taille.

use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

mod reading_list;
pub use reading_list::ReadingItem;

/// GPU demandé pour TitanFox. Le système applique ce choix au lancement des
/// processus : il prend effet au prochain démarrage du navigateur.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GpuPreference {
    /// Laisser le système choisir.
    #[default]
    Auto,
    /// GPU économe (en général le circuit intégré).
    PowerSaving,
    /// GPU le plus puissant (en général la carte dédiée).
    HighPerformance,
}

/// Version du schéma, dans `PRAGMA user_version`.
const SCHEMA_VERSION: i32 = 10;

/// Index de recherche de l'historique (schéma 9) : table FTS5 à trigrammes
/// sur l'adresse et le titre, tenue à jour par des déclencheurs. Les
/// trigrammes servent les recherches « contient » (`LIKE '%texte%'`) dès 3
/// caractères, sans parcourir toute la table ; `detail=none` garde l'index
/// petit, le texte est revérifié sur la table `history` elle-même.
const HISTORY_FTS: &str = "
    CREATE VIRTUAL TABLE history_fts USING fts5(
        url, title, content='history', content_rowid='id', tokenize='trigram', detail='none'
    );
    CREATE TRIGGER history_fts_insert AFTER INSERT ON history BEGIN
        INSERT INTO history_fts (rowid, url, title) VALUES (new.id, new.url, new.title);
    END;
    CREATE TRIGGER history_fts_delete AFTER DELETE ON history BEGIN
        INSERT INTO history_fts (history_fts, rowid, url, title) VALUES ('delete', old.id, old.url, old.title);
    END;
    CREATE TRIGGER history_fts_update AFTER UPDATE OF url, title ON history
    WHEN old.url IS NOT new.url OR old.title IS NOT new.title BEGIN
        INSERT INTO history_fts (history_fts, rowid, url, title) VALUES ('delete', old.id, old.url, old.title);
        INSERT INTO history_fts (rowid, url, title) VALUES (new.id, new.url, new.title);
    END;
    INSERT INTO history_fts (history_fts) VALUES ('rebuild');";

/// Supprime l'index de recherche (vidage complet de l'historique : plus
/// rapide de le reconstruire vide que d'y retirer chaque ligne).
const DROP_HISTORY_FTS: &str = "
    DROP TRIGGER history_fts_insert;
    DROP TRIGGER history_fts_delete;
    DROP TRIGGER history_fts_update;
    DROP TABLE history_fts;";

/// Recherche dans l'historique : nombre d'entrées, les plus visitées ou les
/// plus récentes, parcourues d'abord. Une saisie courante (« htt », « goo »)
/// y trouve déjà ses résultats ; sinon l'index de recherche prend le relais.
const HISTORY_SCAN_FIRST: i64 = 1000;

/// Conservation de l'historique par défaut, en jours (réglable ; 0 : sans limite).
pub const DEFAULT_HISTORY_RETENTION_DAYS: u32 = 365;

/// Date (secondes Unix) avant laquelle l'historique est purgé, pour une
/// conservation de `retention_days` jours ; `None` : sans limite.
pub fn history_cutoff(now: i64, retention_days: u32) -> Option<i64> {
    (retention_days > 0).then(|| now - i64::from(retention_days) * 86_400)
}

/// Ordre des résultats d'une recherche dans l'historique.
#[derive(Clone, Copy)]
enum HistoryOrder {
    /// Les plus récentes d'abord (page Historique).
    Recent,
    /// Les plus visitées d'abord (barre d'adresse).
    Frequent,
}

impl HistoryOrder {
    fn sql(self) -> &'static str {
        match self {
            Self::Recent => "last_visit DESC, id DESC",
            Self::Frequent => "visit_count DESC, last_visit DESC",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct HistoryEntry {
    pub id: i64,
    pub url: String,
    pub title: String,
    /// Dernière visite, en secondes depuis l'époque Unix.
    pub last_visit: i64,
    pub visit_count: i64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bookmark {
    pub id: i64,
    pub url: String,
    pub title: String,
    /// Dossier d'origine (« Barre de favoris/Dev »), vide pour la racine.
    pub folder: String,
    pub created: i64,
    /// Place dans son dossier (glisser-déposer).
    pub position: i64,
}

/// Autorisation donnée ou refusée à un site.
#[derive(Clone, Debug, PartialEq)]
pub struct SitePermission {
    /// Origine : « https://exemple.fr ».
    pub origin: String,
    /// « camera », « microphone », « geolocation », « notifications »…
    pub kind: String,
    pub allow: bool,
    pub updated: i64,
}

/// Marque-page à importer d'un autre navigateur.
#[derive(Clone, Debug, PartialEq)]
pub struct NewBookmark {
    pub url: String,
    pub title: String,
    pub folder: String,
    pub created: i64,
}

/// Onglet de la session, conservé entre deux lancements.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct SessionTab {
    pub url: String,
    pub title: String,
    pub active: bool,
    /// En veille : la page n'est pas chargée dans le moteur.
    pub hibernated: bool,
    pub zoom: f32,
    /// Jamais mis en veille (choisi dans le menu de l'onglet).
    pub keep_awake: bool,
    /// Groupe d'onglets auquel il appartient, le cas échéant.
    pub group_id: Option<u64>,
}

/// Groupe d'onglets de la session, conservé entre deux lancements.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct SessionGroup {
    pub id: u64,
    pub title: String,
    pub color: String,
    pub collapsed: bool,
}

/// Onglets d'une fenêtre du navigateur, gardés entre deux lancements (une
/// fenêtre fermée parmi d'autres reste quelque temps, pour être rouverte).
#[derive(Clone, Debug, PartialEq)]
pub struct WindowSession {
    pub key: String,
    /// Ordre d'ouverture des fenêtres.
    pub position: i64,
    /// Ouverte (ou ouverte à la sortie de TitanFox).
    pub open: bool,
    /// Fermée à cette date (secondes Unix), parmi d'autres fenêtres encore ouvertes.
    pub closed_at: Option<i64>,
    pub tabs: Vec<SessionTab>,
    pub groups: Vec<SessionGroup>,
    /// Taille, position et état agrandi de la fenêtre à sa dernière sauvegarde.
    pub geometry: Option<WindowGeometry>,
}

/// Place d'une fenêtre à l'écran, en pixels logiques.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WindowGeometry {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

/// Fenêtres fermées gardées pour être rouvertes.
pub const MAX_CLOSED_WINDOWS: usize = 20;

/// Fenêtres fermées juste avant la sortie (« tout fermer », une à une) : rouvertes au lancement suivant.
pub const CLOSE_ALL_WINDOW_SECS: i64 = 10 * 60;

/// Fenêtres à rouvrir au lancement : celles ouvertes à la sortie, et celles
/// fermées une à une juste avant (`exit_at` : sortie, secondes Unix).
pub fn windows_to_restore(sessions: &[WindowSession], exit_at: Option<i64>) -> Vec<WindowSession> {
    let mut list: Vec<WindowSession> = sessions
        .iter()
        .filter(|w| !w.tabs.is_empty())
        .filter(|w| {
            w.open || matches!((w.closed_at, exit_at), (Some(closed), Some(exit)) if exit - closed <= CLOSE_ALL_WINDOW_SECS && closed <= exit)
        })
        .cloned()
        .collect();
    list.sort_by_key(|w| w.position);
    list
}

/// Dernière fenêtre fermée parmi d'autres, à rouvrir.
pub fn last_closed_window(sessions: &[WindowSession]) -> Option<WindowSession> {
    sessions.iter().filter(|w| !w.open && !w.tabs.is_empty()).max_by_key(|w| w.closed_at.unwrap_or(0)).cloned()
}

/// Application web installée (PWA).
#[derive(Clone, Debug, PartialEq)]
pub struct InstalledApp {
    pub id: i64,
    pub name: String,
    pub start_url: String,
    /// Icône carrée en PNG.
    pub icon_png: Vec<u8>,
    pub theme_color: Option<u32>,
    pub gpu: GpuPreference,
    pub created: i64,
}

/// Espace occupé par les données du moteur dans la base.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CacheUsage {
    pub http_cache_bytes: u64,
    pub filter_lists_bytes: u64,
}

pub struct Store {
    conn: Connection,
}

impl Store {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        // WAL : les lectures ne bloquent pas les écritures, et une coupure ne
        // corrompt pas la base. Le moteur écrit dans la même base : on
        // patiente plutôt que d'échouer quand il tient le verrou.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.busy_timeout(Duration::from_secs(5))?;
        Self::with_connection(conn)
    }

    #[cfg(test)]
    pub fn in_memory() -> Result<Self> {
        Self::with_connection(Connection::open_in_memory()?)
    }

    fn with_connection(mut conn: Connection) -> Result<Self> {
        let version: i32 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version > SCHEMA_VERSION {
            anyhow::bail!(
                "la base a été créée par une version plus récente de TitanFox (schéma {version})"
            );
        }
        if version < 1 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE history (
                     id INTEGER PRIMARY KEY,
                     url TEXT NOT NULL UNIQUE,
                     title TEXT NOT NULL DEFAULT '',
                     visit_count INTEGER NOT NULL DEFAULT 0,
                     last_visit INTEGER NOT NULL
                 );
                 CREATE INDEX history_last_visit ON history(last_visit DESC);
                 CREATE TABLE bookmarks (
                     id INTEGER PRIMARY KEY,
                     url TEXT NOT NULL UNIQUE,
                     title TEXT NOT NULL DEFAULT '',
                     created INTEGER NOT NULL
                 );
                 PRAGMA user_version = 1;
                 COMMIT;",
            )?;
        }
        if version < 2 {
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE bookmarks ADD COLUMN folder TEXT NOT NULL DEFAULT '';
                 CREATE TABLE session_tabs (
                     position INTEGER PRIMARY KEY,
                     url TEXT NOT NULL,
                     title TEXT NOT NULL DEFAULT '',
                     active INTEGER NOT NULL DEFAULT 0,
                     hibernated INTEGER NOT NULL DEFAULT 0,
                     zoom REAL NOT NULL DEFAULT 1.0
                 );
                 CREATE TABLE apps (
                     id INTEGER PRIMARY KEY,
                     name TEXT NOT NULL,
                     start_url TEXT NOT NULL UNIQUE,
                     icon_png BLOB NOT NULL,
                     theme_color INTEGER,
                     gpu TEXT NOT NULL DEFAULT 'auto',
                     created INTEGER NOT NULL
                 );
                 CREATE TABLE kv (
                     key TEXT PRIMARY KEY,
                     value TEXT NOT NULL
                 );
                 PRAGMA user_version = 2;
                 COMMIT;",
            )?;
        }
        if version < 3 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE favicons (
                     host TEXT PRIMARY KEY,
                     png BLOB NOT NULL,
                     updated INTEGER NOT NULL
                 );
                 PRAGMA user_version = 3;
                 COMMIT;",
            )?;
        }
        if version < 4 {
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE bookmarks ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
                 UPDATE bookmarks SET position = id;
                 ALTER TABLE session_tabs ADD COLUMN keep_awake INTEGER NOT NULL DEFAULT 0;
                 CREATE TABLE site_permissions (
                     origin TEXT NOT NULL,
                     kind TEXT NOT NULL,
                     allow INTEGER NOT NULL,
                     updated INTEGER NOT NULL,
                     PRIMARY KEY (origin, kind)
                 );
                 CREATE TABLE site_zoom (
                     host TEXT PRIMARY KEY,
                     zoom REAL NOT NULL
                 );
                 PRAGMA user_version = 4;
                 COMMIT;",
            )?;
        }
        if version < 5 {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE session_groups (
                     id INTEGER PRIMARY KEY,
                     title TEXT NOT NULL DEFAULT '',
                     color TEXT NOT NULL DEFAULT 'blue',
                     collapsed INTEGER NOT NULL DEFAULT 0
                 );
                 ALTER TABLE session_tabs ADD COLUMN group_id INTEGER;
                 PRAGMA user_version = 5;
                 COMMIT;",
            )?;
        }
        if version < 6 {
            // Synchronisation (sync/) : ce qui est déjà sur le serveur
            // (empreinte par enregistrement), copie des onglets, instantanés
            // et sessions des autres appareils, suppressions à envoyer.
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE sync_state (
                     collection TEXT NOT NULL,
                     id TEXT NOT NULL,
                     natural TEXT NOT NULL,
                     hash TEXT NOT NULL,
                     PRIMARY KEY (collection, id)
                 ) WITHOUT ROWID;
                 CREATE TABLE sync_remote (
                     collection TEXT NOT NULL,
                     id TEXT NOT NULL,
                     device TEXT NOT NULL DEFAULT '',
                     modified INTEGER NOT NULL,
                     json TEXT NOT NULL,
                     PRIMARY KEY (collection, id)
                 ) WITHOUT ROWID;
                 CREATE TABLE sync_deleted (
                     collection TEXT NOT NULL,
                     natural TEXT NOT NULL,
                     PRIMARY KEY (collection, natural)
                 ) WITHOUT ROWID;
                 PRAGMA user_version = 6;
                 COMMIT;",
            )?;
        }
        if version < 7 {
            // Sessions par fenêtre (comme Firefox) ; l'ancienne session unique
            // devient la première fenêtre.
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE session_windows (
                     key TEXT PRIMARY KEY,
                     position INTEGER NOT NULL,
                     open INTEGER NOT NULL,
                     closed_at INTEGER,
                     tabs TEXT NOT NULL,
                     groups TEXT NOT NULL
                 ) WITHOUT ROWID;
                 PRAGMA user_version = 7;
                 COMMIT;",
            )?;
            let mut store = Self { conn };
            let (tabs, groups) = (store.load_session()?, store.load_session_groups()?);
            if !tabs.is_empty() {
                store.save_window_session("main", 0, &tabs, &groups)?;
            }
            conn = store.conn;
        }
        if version < 8 {
            // Taille, position et état agrandi de chaque fenêtre (JSON).
            conn.execute_batch(
                "BEGIN;
                 ALTER TABLE session_windows ADD COLUMN geometry TEXT;
                 PRAGMA user_version = 8;
                 COMMIT;",
            )?;
        }
        if version < 9 {
            // Recherche de la barre d'adresse sans parcourir tout l'historique :
            // index des plus visitées (sites fréquents, autocomplétion) et
            // index de recherche à trigrammes (voir `HISTORY_FTS`).
            conn.execute_batch(&format!(
                "BEGIN;
                 CREATE INDEX history_frequent ON history(visit_count DESC, last_visit DESC);
                 {HISTORY_FTS}
                 PRAGMA user_version = 9;
                 COMMIT;"
            ))?;
        }
        if version < 10 {
            conn.execute_batch(&format!("BEGIN; {} PRAGMA user_version = 10; COMMIT;", reading_list::TABLE))?;
        }
        Ok(Self { conn })
    }

    // --- Sessions par fenêtre ------------------------------------------------

    /// Enregistre les onglets d'une fenêtre ouverte.
    pub fn save_window_session(&mut self, key: &str, position: i64, tabs: &[SessionTab], groups: &[SessionGroup]) -> Result<()> {
        self.conn.execute(
            "INSERT INTO session_windows (key, position, open, closed_at, tabs, groups) VALUES (?1, ?2, 1, NULL, ?3, ?4)
             ON CONFLICT(key) DO UPDATE SET position = ?2, open = 1, closed_at = NULL, tabs = ?3, groups = ?4",
            params![key, position, serde_json::to_string(tabs)?, serde_json::to_string(groups)?],
        )?;
        Ok(())
    }

    /// Taille, position et état agrandi d'une fenêtre (sans effet si elle
    /// n'a pas encore de session enregistrée).
    pub fn save_window_geometry(&mut self, key: &str, geometry: &WindowGeometry) -> Result<()> {
        self.conn.execute(
            "UPDATE session_windows SET geometry = ?2 WHERE key = ?1",
            params![key, serde_json::to_string(geometry)?],
        )?;
        Ok(())
    }

    /// Fenêtre fermée parmi d'autres : gardée pour être rouverte (les plus anciennes sont oubliées).
    pub fn close_window_session(&mut self, key: &str, now: i64) -> Result<()> {
        self.conn.execute("UPDATE session_windows SET open = 0, closed_at = ?2 WHERE key = ?1", params![key, now])?;
        self.conn.execute(
            "DELETE FROM session_windows WHERE open = 0 AND key NOT IN
                 (SELECT key FROM session_windows WHERE open = 0 ORDER BY closed_at DESC LIMIT ?1)",
            params![MAX_CLOSED_WINDOWS as i64],
        )?;
        Ok(())
    }

    /// Fenêtre dont les onglets sont partis ailleurs (fusion) : rien à garder.
    pub fn forget_window_session(&mut self, key: &str) -> Result<()> {
        self.conn.execute("DELETE FROM session_windows WHERE key = ?1", params![key])?;
        Ok(())
    }

    pub fn window_sessions(&self) -> Result<Vec<WindowSession>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT key, position, open, closed_at, tabs, groups, geometry FROM session_windows ORDER BY position")?;
        let rows = statement.query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, bool>(2)?,
                row.get::<_, Option<i64>>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, Option<String>>(6)?,
            ))
        })?;
        let mut sessions = Vec::new();
        for row in rows {
            let (key, position, open, closed_at, tabs, groups, geometry) = row?;
            sessions.push(WindowSession {
                key,
                position,
                open,
                closed_at,
                tabs: serde_json::from_str(&tabs).unwrap_or_default(),
                groups: serde_json::from_str(&groups).unwrap_or_default(),
                geometry: geometry.and_then(|json| serde_json::from_str(&json).ok()),
            });
        }
        Ok(sessions)
    }

    // --- Session ---------------------------------------------------------

    /// Remplace la session enregistrée (onglets et groupes).
    pub fn save_session(&mut self, tabs: &[SessionTab], groups: &[SessionGroup]) -> Result<()> {
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM session_tabs", [])?;
        tx.execute("DELETE FROM session_groups", [])?;
        {
            let mut insert_group = tx.prepare_cached(
                "INSERT INTO session_groups (id, title, color, collapsed) VALUES (?1, ?2, ?3, ?4)",
            )?;
            for group in groups {
                insert_group.execute(params![group.id as i64, group.title, group.color, group.collapsed])?;
            }
            let mut insert = tx.prepare_cached(
                "INSERT INTO session_tabs (position, url, title, active, hibernated, zoom, keep_awake, group_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for (position, tab) in tabs.iter().enumerate() {
                insert.execute(params![
                    position as i64,
                    tab.url,
                    tab.title,
                    tab.active,
                    tab.hibernated,
                    tab.zoom as f64,
                    tab.keep_awake,
                    tab.group_id.map(|id| id as i64),
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn load_session(&self) -> Result<Vec<SessionTab>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT url, title, active, hibernated, zoom, keep_awake, group_id FROM session_tabs ORDER BY position",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(SessionTab {
                url: row.get(0)?,
                title: row.get(1)?,
                active: row.get(2)?,
                hibernated: row.get(3)?,
                zoom: row.get::<_, f64>(4)? as f32,
                keep_awake: row.get(5)?,
                group_id: row.get::<_, Option<i64>>(6)?.and_then(|v| u64::try_from(v).ok()),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn load_session_groups(&self) -> Result<Vec<SessionGroup>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, title, color, collapsed FROM session_groups ORDER BY id",
        )?;
        let rows = statement.query_map([], |row| {
            Ok(SessionGroup {
                id: u64::try_from(row.get::<_, i64>(0)?).unwrap_or(0),
                title: row.get(1)?,
                color: row.get(2)?,
                collapsed: row.get(3)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // --- Icônes des sites -----------------------------------------------

    pub fn set_favicon(&self, host: &str, png: &[u8], now: i64) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO favicons (host, png, updated) VALUES (?1, ?2, ?3)
                 ON CONFLICT(host) DO UPDATE SET png = excluded.png, updated = excluded.updated",
            )?
            .execute(params![host, png, now])?;
        Ok(())
    }

    pub fn favicon(&self, host: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .conn
            .prepare_cached("SELECT png FROM favicons WHERE host = ?1")?
            .query_row(params![host], |row| row.get(0))
            .optional()?)
    }

    // --- Valeurs diverses ------------------------------------------------

    pub fn get_value(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .prepare_cached("SELECT value FROM kv WHERE key = ?1")?
            .query_row(params![key], |row| row.get(0))
            .optional()?)
    }

    pub fn set_value(&self, key: &str, value: &str) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO kv (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )?
            .execute(params![key, value])?;
        Ok(())
    }

    // --- Cache -----------------------------------------------------------

    /// Taille des données du moteur. Les tables n'existent qu'une fois que
    /// le moteur les a créées : absentes, elles comptent pour zéro.
    pub fn cache_usage(&self) -> CacheUsage {
        let sum = |sql: &str| -> u64 {
            self.conn.query_row(sql, [], |row| row.get::<_, Option<i64>>(0)).ok().flatten().unwrap_or(0).max(0) as u64
        };
        CacheUsage {
            http_cache_bytes: sum("SELECT SUM(size) FROM disk_cache"),
            filter_lists_bytes: sum("SELECT SUM(LENGTH(body)) FROM filter_lists"),
        }
    }

    // --- Applications ----------------------------------------------------

    /// Enregistre une application ; la réinstaller remplace l'ancienne.
    pub fn save_app(&self, app: &InstalledApp) -> Result<i64> {
        let id = self.conn.query_row(
            "INSERT INTO apps (name, start_url, icon_png, theme_color, gpu, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(start_url) DO UPDATE SET
                 name = excluded.name, icon_png = excluded.icon_png,
                 theme_color = excluded.theme_color, gpu = excluded.gpu
             RETURNING id",
            params![
                app.name,
                app.start_url,
                app.icon_png,
                app.theme_color.map(i64::from),
                gpu_to_str(app.gpu),
                app.created
            ],
            |row| row.get(0),
        )?;
        Ok(id)
    }

    pub fn apps(&self) -> Result<Vec<InstalledApp>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, name, start_url, icon_png, theme_color, gpu, created FROM apps ORDER BY name COLLATE NOCASE",
        )?;
        let rows = statement.query_map([], app_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn app(&self, id: i64) -> Result<Option<InstalledApp>> {
        Ok(self
            .conn
            .prepare_cached(
                "SELECT id, name, start_url, icon_png, theme_color, gpu, created FROM apps WHERE id = ?1",
            )?
            .query_row(params![id], app_row)
            .optional()?)
    }

    pub fn remove_app(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM apps WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Enregistre une visite : une ligne par adresse, avec un compteur.
    pub fn record_visit(&self, url: &str, title: &str, now: i64) -> Result<()> {
        self.conn.prepare_cached(
            "INSERT INTO history (url, title, visit_count, last_visit) VALUES (?1, ?2, 1, ?3)
             ON CONFLICT(url) DO UPDATE SET
                 visit_count = visit_count + 1,
                 last_visit = excluded.last_visit,
                 title = CASE WHEN excluded.title = '' THEN title ELSE excluded.title END",
        )?
        .execute(params![url, title, now])?;
        Ok(())
    }

    /// Le titre arrive après l'adresse, une fois la page analysée.
    pub fn set_history_title(&self, url: &str, title: &str) -> Result<()> {
        self.conn
            .prepare_cached("UPDATE history SET title = ?2 WHERE url = ?1")?
            .execute(params![url, title])?;
        Ok(())
    }

    /// Entrées les plus récentes d'abord ; `query` filtre sur le titre et l'adresse.
    pub fn history(&self, query: &str, limit: usize) -> Result<Vec<HistoryEntry>> {
        if query.trim().is_empty() {
            let mut statement = self.conn.prepare_cached(
                "SELECT id, url, title, last_visit, visit_count FROM history ORDER BY last_visit DESC, id DESC LIMIT ?1",
            )?;
            let rows = statement.query_map(params![limit as i64], history_row)?;
            return Ok(rows.collect::<rusqlite::Result<_>>()?);
        }
        self.search_history(query, limit, HistoryOrder::Recent)
    }

    /// Entrées dont l'adresse ou le titre contient `query` (tel quel, sans
    /// tenir compte de la casse ASCII, comme `LIKE`), dans l'ordre `order`.
    ///
    /// 1. Les `HISTORY_SCAN_FIRST` premières entrées dans cet ordre (lues par
    ///    leur index) : une saisie courante y trouve ses `limit` résultats, qui
    ///    sont alors forcément les premiers de toute la table.
    /// 2. Sinon, dès 3 caractères sans joker : les candidates de l'index de
    ///    recherche (`history_fts`), revérifiées et triées.
    /// 3. Sinon (1 ou 2 caractères, « % » ou « _ » saisis) : toute la table.
    fn search_history(&self, query: &str, limit: usize, order: HistoryOrder) -> Result<Vec<HistoryEntry>> {
        let query = query.trim();
        let pattern = like_pattern(query);
        let order_by = order.sql();
        let mut found: Vec<HistoryEntry> = {
            let mut statement = self.conn.prepare_cached(&format!(
                "SELECT id, url, title, last_visit, visit_count FROM
                     (SELECT * FROM history ORDER BY {order_by} LIMIT ?3)
                 WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
                 ORDER BY {order_by} LIMIT ?2"
            ))?;
            let rows = statement.query_map(params![pattern, limit as i64, HISTORY_SCAN_FIRST], history_row)?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        if found.len() >= limit {
            return Ok(found);
        }
        let indexed = query.chars().count() >= 3 && !query.contains(['%', '_']);
        let mut statement = if indexed {
            // Sans ESCAPE : FTS5 n'utilise pas son index avec. La saisie n'a
            // pas de joker, `\` y est un caractère comme un autre.
            self.conn.prepare_cached(&format!(
                "SELECT id, url, title, last_visit, visit_count FROM history WHERE id IN (
                     SELECT rowid FROM history_fts WHERE url LIKE ?1
                     UNION SELECT rowid FROM history_fts WHERE title LIKE ?1)
                 ORDER BY {order_by} LIMIT ?2"
            ))?
        } else {
            self.conn.prepare_cached(&format!(
                "SELECT id, url, title, last_visit, visit_count FROM history NOT INDEXED
                 WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
                 ORDER BY {order_by} LIMIT ?2"
            ))?
        };
        let argument = if indexed { format!("%{query}%") } else { pattern };
        let rows = statement.query_map(params![argument, limit as i64], history_row)?;
        found = rows.collect::<rusqlite::Result<_>>()?;
        Ok(found)
    }

    /// Sites les plus visités, pour la page « Nouvel onglet ».
    pub fn top_sites(&self, limit: usize) -> Result<Vec<HistoryEntry>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, url, title, last_visit, visit_count FROM history
             ORDER BY visit_count DESC, last_visit DESC LIMIT ?1",
        )?;
        let rows = statement.query_map(params![limit as i64], history_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Supprime une entrée ; la synchronisation l'effacera aussi des autres appareils.
    pub fn delete_history_entry(&self, id: i64) -> Result<()> {
        self.conn.execute(
            "INSERT OR IGNORE INTO sync_deleted (collection, natural) SELECT 'history', url FROM history WHERE id = ?1",
            params![id],
        )?;
        self.conn.execute("DELETE FROM history WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Efface tout l'historique ; synchronisé, il l'est partout (marque « * »).
    /// L'index de recherche est recréé vide plutôt que vidé ligne à ligne.
    pub fn clear_history(&self) -> Result<()> {
        self.conn.execute_batch(&format!(
            "BEGIN;
             INSERT OR IGNORE INTO sync_deleted (collection, natural) VALUES ('history', '*');
             {DROP_HISTORY_FTS}
             DELETE FROM history;
             {HISTORY_FTS}
             COMMIT;"
        ))?;
        Ok(())
    }

    /// Oublie les pages dont la dernière visite précède `before` (secondes
    /// Unix) et renvoie leur nombre. Celles déjà envoyées au serveur de
    /// synchronisation y sont aussi effacées (`sync_deleted`), comme une
    /// suppression à la main : elles ne reviennent pas à la synchronisation
    /// suivante. Les autres ne laissent pas de trace.
    pub fn purge_history(&mut self, before: i64) -> Result<usize> {
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO sync_deleted (collection, natural)
             SELECT 'history', url FROM history WHERE last_visit < ?1
                 AND url IN (SELECT natural FROM sync_state WHERE collection = 'history')",
            params![before],
        )?;
        let purged = tx.execute("DELETE FROM history WHERE last_visit < ?1", params![before])?;
        tx.commit()?;
        Ok(purged)
    }

    /// Entrées visitées depuis `since` (secondes), les plus anciennes d'abord.
    pub fn history_since(&self, since: i64) -> Result<Vec<HistoryEntry>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, url, title, last_visit, visit_count FROM history WHERE last_visit >= ?1 ORDER BY last_visit, id",
        )?;
        let rows = statement.query_map(params![since], history_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn history_entry(&self, url: &str) -> Result<Option<HistoryEntry>> {
        Ok(self
            .conn
            .prepare_cached("SELECT id, url, title, last_visit, visit_count FROM history WHERE url = ?1")?
            .query_row(params![url], history_row)
            .optional()?)
    }

    /// Entrée venue d'un autre appareil : la visite la plus récente et le plus
    /// grand nombre de visites l'emportent.
    pub fn merge_history(&self, url: &str, title: &str, visits: i64, last_visit: i64) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO history (url, title, visit_count, last_visit) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(url) DO UPDATE SET
                     visit_count = MAX(visit_count, excluded.visit_count),
                     title = CASE WHEN excluded.last_visit >= last_visit AND excluded.title <> '' THEN excluded.title ELSE title END,
                     last_visit = MAX(last_visit, excluded.last_visit)",
            )?
            .execute(params![url, title, visits.max(1), last_visit])?;
        Ok(())
    }

    /// Suppression venue d'un autre appareil (pas renvoyée au serveur).
    pub fn forget_history_url(&self, url: &str) -> Result<()> {
        self.conn.execute("DELETE FROM history WHERE url = ?1", params![url])?;
        Ok(())
    }


    /// Ajoute un marque-page dans `folder`, ou met à jour son titre s'il
    /// existe déjà (il garde alors son dossier).
    pub fn add_bookmark(&self, url: &str, title: &str, folder: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO bookmarks (url, title, folder, created, position)
             VALUES (?1, ?2, ?3, ?4, (SELECT COALESCE(MAX(position), 0) + 1 FROM bookmarks))
             ON CONFLICT(url) DO UPDATE SET title = excluded.title",
            params![url, title, folder, now],
        )?;
        Ok(())
    }

    pub fn remove_bookmark_id(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM bookmarks WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Renomme un marque-page par son identifiant.
    pub fn rename_bookmark(&self, id: i64, title: &str) -> Result<()> {
        self.conn.execute("UPDATE bookmarks SET title = ?1 WHERE id = ?2", params![title, id])?;
        Ok(())
    }

    /// Tous les marque-pages dans leur ordre (celui de l'ajout, qui est aussi
    /// celui des navigateurs dont ils ont été importés, puis du glisser-déposer).
    pub fn all_bookmarks(&self) -> Result<Vec<Bookmark>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT id, url, title, folder, created, position FROM bookmarks ORDER BY position, id")?;
        let rows = statement.query_map([], bookmark_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Pages de l'historique qui correspondent à la saisie, les plus visitées
    /// d'abord (candidates de l'autocomplétion).
    pub fn history_matches(&self, query: &str, limit: usize) -> Result<Vec<HistoryEntry>> {
        if query.trim().is_empty() {
            return Ok(Vec::new());
        }
        self.search_history(query, limit, HistoryOrder::Frequent)
    }

    pub fn remove_bookmark(&self, url: &str) -> Result<()> {
        self.conn.execute("DELETE FROM bookmarks WHERE url = ?1", params![url])?;
        Ok(())
    }

    pub fn is_bookmarked(&self, url: &str) -> Result<bool> {
        let found = self
            .conn
            .prepare_cached("SELECT 1 FROM bookmarks WHERE url = ?1")?
            .query_row(params![url], |_| Ok(()))
            .optional()?;
        Ok(found.is_some())
    }

    /// Marque-pages groupés par dossier (la racine d'abord), dans leur ordre
    /// à l'intérieur de chaque dossier.
    pub fn bookmarks(&self, query: &str, limit: usize) -> Result<Vec<Bookmark>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, url, title, folder, created, position FROM bookmarks
             WHERE ?1 = '' OR url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
                OR folder LIKE ?1 ESCAPE '\\'
             ORDER BY folder <> '', folder COLLATE NOCASE, position, id LIMIT ?2",
        )?;
        let rows = statement.query_map(params![like_pattern(query), limit as i64], bookmark_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Importe des marque-pages ; une adresse déjà présente est ignorée.
    /// Renvoie le nombre de marque-pages ajoutés.
    pub fn import_bookmarks(&mut self, bookmarks: &[NewBookmark]) -> Result<usize> {
        let tx = self.conn.transaction()?;
        let mut added = 0;
        {
            let mut insert = tx.prepare_cached(
                "INSERT OR IGNORE INTO bookmarks (url, title, folder, created, position)
                 VALUES (?1, ?2, ?3, ?4, (SELECT COALESCE(MAX(position), 0) + 1 FROM bookmarks))",
            )?;
            for bookmark in bookmarks {
                added += insert.execute(params![
                    bookmark.url,
                    bookmark.title,
                    bookmark.folder,
                    bookmark.created
                ])?;
            }
        }
        tx.commit()?;
        Ok(added)
    }

    /// Déplace un marque-page dans `folder`, juste avant `before` (n'importe
    /// quel autre marque-page) ou, sans `before`, après le dernier de ce
    /// dossier et de ses sous-dossiers. L'ordre est global : les dossiers de la barre, placés selon
    /// leur premier marque-page, gardent leur place.
    pub fn move_bookmark(&mut self, id: i64, folder: &str, before: Option<i64>) -> Result<()> {
        self.move_block(|other, _| other == id, |_| folder.to_owned(), folder, before)
    }

    /// Déplace un dossier, avec tout son contenu, dans le dossier `into`
    /// (vide : la racine), juste avant `before` ou à la fin. Un dossier du même
    /// nom qui s'y trouve déjà reçoit son contenu. Sans effet vers lui-même.
    pub fn move_bookmark_folder(&mut self, path: &str, into: &str, before: Option<i64>) -> Result<()> {
        if path.is_empty() || is_inside(into, path) {
            return Ok(());
        }
        let name = path.rsplit('/').next().unwrap_or(path);
        let new = if into.is_empty() { name.to_owned() } else { format!("{into}/{name}") };
        self.move_block(|_, folder| is_inside(folder, path), |folder| format!("{new}{}", &folder[path.len()..]), into, before)
    }

    /// Déplace ensemble les marque-pages choisis par `moved`, qui gardent leur
    /// ordre ; `rename` donne leur nouveau dossier.
    fn move_block(
        &mut self,
        moved: impl Fn(i64, &str) -> bool,
        rename: impl Fn(&str) -> String,
        into: &str,
        before: Option<i64>,
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        let all: Vec<(i64, String)> = {
            let mut statement = tx.prepare_cached("SELECT id, folder FROM bookmarks ORDER BY position, id")?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let (block, mut order): (Vec<_>, Vec<_>) = all.into_iter().partition(|(id, folder)| moved(*id, folder));
        let at = before
            .and_then(|before| order.iter().position(|(other, _)| *other == before))
            .or_else(|| order.iter().rposition(|(_, folder)| is_inside(folder, into)).map(|last| last + 1))
            .unwrap_or(order.len());
        for (id, folder) in &block {
            tx.execute("UPDATE bookmarks SET folder = ?1 WHERE id = ?2 AND folder <> ?1", params![rename(folder), id])?;
        }
        order.splice(at..at, block);
        {
            // Seules les places qui changent sont écrites : la synchronisation
            // n'envoie que celles-là.
            let mut update = tx.prepare_cached("UPDATE bookmarks SET position = ?1 WHERE id = ?2 AND position <> ?1")?;
            for (position, (id, _)) in order.iter().enumerate() {
                update.execute(params![position as i64 + 1, id])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    // --- Autorisations des sites -------------------------------------------

    /// Décision enregistrée pour un site, s'il y en a une.
    pub fn permission(&self, origin: &str, kind: &str) -> Result<Option<bool>> {
        Ok(self
            .conn
            .prepare_cached("SELECT allow FROM site_permissions WHERE origin = ?1 AND kind = ?2")?
            .query_row(params![origin, kind], |row| row.get(0))
            .optional()?)
    }

    pub fn set_permission(&self, origin: &str, kind: &str, allow: bool, now: i64) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO site_permissions (origin, kind, allow, updated) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(origin, kind) DO UPDATE SET allow = excluded.allow, updated = excluded.updated",
            )?
            .execute(params![origin, kind, allow, now])?;
        Ok(())
    }

    pub fn remove_permission(&self, origin: &str, kind: &str) -> Result<()> {
        self.conn.execute("DELETE FROM site_permissions WHERE origin = ?1 AND kind = ?2", params![origin, kind])?;
        Ok(())
    }

    /// Toutes les décisions, par site.
    pub fn permissions(&self) -> Result<Vec<SitePermission>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT origin, kind, allow, updated FROM site_permissions ORDER BY origin, kind")?;
        let rows = statement.query_map([], |row| {
            Ok(SitePermission { origin: row.get(0)?, kind: row.get(1)?, allow: row.get(2)?, updated: row.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    // --- Zoom par site -------------------------------------------------------

    pub fn site_zoom(&self, host: &str) -> Result<Option<f32>> {
        Ok(self
            .conn
            .prepare_cached("SELECT zoom FROM site_zoom WHERE host = ?1")?
            .query_row(params![host], |row| row.get::<_, f64>(0))
            .optional()?
            .map(|zoom| zoom as f32))
    }

    /// `None` : le site revient au zoom par défaut.
    pub fn set_site_zoom(&self, host: &str, zoom: Option<f32>) -> Result<()> {
        match zoom {
            Some(zoom) => self
                .conn
                .prepare_cached(
                    "INSERT INTO site_zoom (host, zoom) VALUES (?1, ?2)
                     ON CONFLICT(host) DO UPDATE SET zoom = excluded.zoom",
                )?
                .execute(params![host, zoom as f64])?,
            None => self.conn.execute("DELETE FROM site_zoom WHERE host = ?1", params![host])?,
        };
        Ok(())
    }

    pub fn clear_site_zooms(&self) -> Result<()> {
        self.conn.execute("DELETE FROM site_zoom", [])?;
        Ok(())
    }

    pub fn site_zooms(&self) -> Result<Vec<(String, f32)>> {
        let mut statement = self.conn.prepare_cached("SELECT host, zoom FROM site_zoom ORDER BY host")?;
        let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, f64>(1)? as f32)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn site_zoom_count(&self) -> usize {
        self.conn.query_row("SELECT COUNT(*) FROM site_zoom", [], |row| row.get::<_, i64>(0)).unwrap_or(0) as usize
    }
}

impl Store {
    // --- Synchronisation -----------------------------------------------------

    /// Ce qui est sur le serveur pour une collection : id → (clé naturelle, empreinte).
    pub fn sync_states(&self, collection: &str) -> Result<std::collections::HashMap<String, (String, String)>> {
        let mut statement = self.conn.prepare_cached("SELECT id, natural, hash FROM sync_state WHERE collection = ?1")?;
        let rows = statement.query_map(params![collection], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn sync_state(&self, collection: &str, id: &str) -> Result<Option<(String, String)>> {
        Ok(self
            .conn
            .prepare_cached("SELECT natural, hash FROM sync_state WHERE collection = ?1 AND id = ?2")?
            .query_row(params![collection, id], |row| Ok((row.get(0)?, row.get(1)?)))
            .optional()?)
    }

    pub fn set_sync_state(&self, collection: &str, id: &str, natural: &str, hash: &str) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO sync_state (collection, id, natural, hash) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(collection, id) DO UPDATE SET natural = excluded.natural, hash = excluded.hash",
            )?
            .execute(params![collection, id, natural, hash])?;
        Ok(())
    }

    pub fn remove_sync_state(&self, collection: &str, id: &str) -> Result<()> {
        self.conn
            .prepare_cached("DELETE FROM sync_state WHERE collection = ?1 AND id = ?2")?
            .execute(params![collection, id])?;
        Ok(())
    }

    pub fn clear_sync_collection(&self, collection: &str) -> Result<()> {
        self.conn.execute("DELETE FROM sync_state WHERE collection = ?1", params![collection])?;
        self.conn.execute("DELETE FROM sync_remote WHERE collection = ?1", params![collection])?;
        Ok(())
    }

    /// Oublie tout de la synchronisation (déconnexion, autre compte).
    pub fn clear_sync(&self) -> Result<()> {
        self.conn.execute_batch(
            "DELETE FROM sync_state; DELETE FROM sync_remote; DELETE FROM sync_deleted;
             DELETE FROM kv WHERE key LIKE 'sync.%';",
        )?;
        Ok(())
    }

    /// Copie d'un enregistrement d'un autre appareil (onglets, instantanés, sessions…).
    pub fn set_sync_remote(&self, collection: &str, id: &str, device: &str, modified: i64, json: &str) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO sync_remote (collection, id, device, modified, json) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(collection, id) DO UPDATE SET device = excluded.device, modified = excluded.modified, json = excluded.json",
            )?
            .execute(params![collection, id, device, modified, json])?;
        Ok(())
    }

    pub fn remove_sync_remote(&self, collection: &str, id: &str) -> Result<()> {
        self.conn
            .prepare_cached("DELETE FROM sync_remote WHERE collection = ?1 AND id = ?2")?
            .execute(params![collection, id])?;
        Ok(())
    }

    /// (id, appareil, date, JSON) d'une collection, les plus récents d'abord.
    pub fn sync_remotes(&self, collection: &str) -> Result<Vec<(String, String, i64, String)>> {
        let mut statement = self
            .conn
            .prepare_cached("SELECT id, device, modified, json FROM sync_remote WHERE collection = ?1 ORDER BY modified DESC")?;
        let rows = statement.query_map(params![collection], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Suppressions locales en attente d'envoi.
    pub fn sync_deleted(&self, collection: &str) -> Result<Vec<String>> {
        let mut statement = self.conn.prepare_cached("SELECT natural FROM sync_deleted WHERE collection = ?1")?;
        let rows = statement.query_map(params![collection], |row| row.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn clear_sync_deleted(&self, collection: &str) -> Result<()> {
        self.conn.execute("DELETE FROM sync_deleted WHERE collection = ?1", params![collection])?;
        Ok(())
    }

    /// Application installée depuis un autre appareil, ou retirée.
    pub fn app_by_start_url(&self, start_url: &str) -> Result<Option<InstalledApp>> {
        Ok(self
            .conn
            .prepare_cached("SELECT id, name, start_url, icon_png, theme_color, gpu, created FROM apps WHERE start_url = ?1")?
            .query_row(params![start_url], app_row)
            .optional()?)
    }

    /// Marque-page venu d'un autre appareil : tout est repris (dossier, place).
    pub fn put_bookmark(&self, url: &str, title: &str, folder: &str, position: i64, created: i64) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO bookmarks (url, title, folder, created, position) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(url) DO UPDATE SET title = excluded.title, folder = excluded.folder, position = excluded.position",
            )?
            .execute(params![url, title, folder, created, position])?;
        Ok(())
    }
}

fn bookmark_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Bookmark> {
    Ok(Bookmark {
        id: row.get(0)?,
        url: row.get(1)?,
        title: row.get(2)?,
        folder: row.get(3)?,
        created: row.get(4)?,
        position: row.get(5)?,
    })
}

fn gpu_to_str(gpu: GpuPreference) -> &'static str {
    match gpu {
        GpuPreference::Auto => "auto",
        GpuPreference::PowerSaving => "power_saving",
        GpuPreference::HighPerformance => "high_performance",
    }
}

fn gpu_from_str(text: &str) -> GpuPreference {
    match text {
        "power_saving" => GpuPreference::PowerSaving,
        "high_performance" => GpuPreference::HighPerformance,
        _ => GpuPreference::Auto,
    }
}

fn app_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<InstalledApp> {
    Ok(InstalledApp {
        id: row.get(0)?,
        name: row.get(1)?,
        start_url: row.get(2)?,
        icon_png: row.get(3)?,
        theme_color: row.get::<_, Option<i64>>(4)?.map(|color| color as u32),
        gpu: gpu_from_str(&row.get::<_, String>(5)?),
        created: row.get(6)?,
    })
}

fn history_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<HistoryEntry> {
    Ok(HistoryEntry {
        id: row.get(0)?,
        url: row.get(1)?,
        title: row.get(2)?,
        last_visit: row.get(3)?,
        visit_count: row.get(4)?,
    })
}

/// Motif `LIKE` qui cherche `query` tel quel : `%` et `_` saisis par
/// l'utilisateur ne sont pas des jokers. Vide si la requête est vide.
fn like_pattern(query: &str) -> String {
    let query = query.trim();
    if query.is_empty() {
        return String::new();
    }
    let mut pattern = String::with_capacity(query.len() + 2);
    pattern.push('%');
    for c in query.chars() {
        if matches!(c, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(c);
    }
    pattern.push('%');
    pattern
}

/// Le dossier `folder` est-il `parent` ou un de ses sous-dossiers ?
fn is_inside(folder: &str, parent: &str) -> bool {
    parent.is_empty() || folder.strip_prefix(parent).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store() -> Store {
        Store::in_memory().unwrap()
    }

    #[test]
    fn bookmarks_can_be_moved_between_and_within_folders() {
        let mut s = store();
        for (i, name) in ["a", "b", "c"].iter().enumerate() {
            s.add_bookmark(&format!("https://{name}.test/"), name, "Barre", i as i64).unwrap();
        }
        s.add_bookmark("https://d.test/", "d", "Autre", 9).unwrap();
        let id = |s: &Store, title: &str| s.all_bookmarks().unwrap().into_iter().find(|b| b.title == title).unwrap().id;
        let titles = |s: &Store, folder: &str| -> Vec<String> {
            s.all_bookmarks().unwrap().into_iter().filter(|b| b.folder == folder).map(|b| b.title).collect()
        };
        // c avant a, puis d (autre dossier) entre a et b, puis b à la fin.
        let (a, b, c, d) = (id(&s, "a"), id(&s, "b"), id(&s, "c"), id(&s, "d"));
        s.move_bookmark(c, "Barre", Some(a)).unwrap();
        assert_eq!(titles(&s, "Barre"), ["c", "a", "b"]);
        s.move_bookmark(d, "Barre", Some(b)).unwrap();
        assert_eq!(titles(&s, "Barre"), ["c", "a", "d", "b"]);
        assert!(titles(&s, "Autre").is_empty());
        s.move_bookmark(c, "Barre", None).unwrap();
        assert_eq!(titles(&s, "Barre"), ["a", "d", "b", "c"]);
        // Un nouveau marque-page va à la fin.
        s.add_bookmark("https://e.test/", "e", "Barre", 10).unwrap();
        assert_eq!(titles(&s, "Barre").last().map(String::as_str), Some("e"));
    }

    #[test]
    fn whole_bookmark_folders_can_be_moved() {
        let mut s = store();
        for (i, (title, folder)) in
            [("a", "Barre"), ("n1", "Barre/NAS"), ("n2", "Barre/NAS/Films"), ("t", "Barre/True"), ("x", "Autre")].iter().enumerate()
        {
            s.add_bookmark(&format!("https://{title}.test/"), title, folder, i as i64).unwrap();
        }
        let id = |s: &Store, title: &str| s.all_bookmarks().unwrap().into_iter().find(|b| b.title == title).unwrap().id;
        let all = |s: &Store| -> Vec<String> {
            s.all_bookmarks().unwrap().into_iter().map(|b| format!("{}:{}", b.folder, b.title)).collect()
        };
        // Sans voisin, un favori va après les sous-dossiers, pas avant.
        let (a, t) = (id(&s, "a"), id(&s, "t"));
        s.move_bookmark(a, "Barre", None).unwrap();
        assert_eq!(all(&s), ["Barre/NAS:n1", "Barre/NAS/Films:n2", "Barre/True:t", "Barre:a", "Autre:x"]);
        // Un dossier change de place avec son contenu…
        s.move_bookmark_folder("Barre/True", "Barre", Some(id(&s, "n1"))).unwrap();
        assert_eq!(all(&s), ["Barre/True:t", "Barre/NAS:n1", "Barre/NAS/Films:n2", "Barre:a", "Autre:x"]);
        // … ou de dossier.
        s.move_bookmark_folder("Barre/NAS", "Barre/True", None).unwrap();
        assert_eq!(all(&s), ["Barre/True:t", "Barre/True/NAS:n1", "Barre/True/NAS/Films:n2", "Barre:a", "Autre:x"]);
        s.move_bookmark_folder("Barre/True/NAS", "", Some(t)).unwrap();
        assert_eq!(all(&s)[..3], ["NAS:n1", "NAS/Films:n2", "Barre/True:t"]);
        // Dans lui-même : rien ne bouge.
        let before = all(&s);
        s.move_bookmark_folder("NAS", "NAS/Films", None).unwrap();
        assert_eq!(all(&s), before);
    }

    #[test]
    fn permissions_and_site_zoom_are_remembered() {
        let s = store();
        assert_eq!(s.permission("https://a.test", "camera").unwrap(), None);
        s.set_permission("https://a.test", "camera", true, 1).unwrap();
        s.set_permission("https://a.test", "camera", false, 2).unwrap();
        s.set_permission("https://b.test", "geolocation", true, 3).unwrap();
        assert_eq!(s.permission("https://a.test", "camera").unwrap(), Some(false));
        assert_eq!(s.permissions().unwrap().len(), 2);
        s.remove_permission("https://a.test", "camera").unwrap();
        assert_eq!(s.permission("https://a.test", "camera").unwrap(), None);

        s.set_site_zoom("a.test", Some(1.25)).unwrap();
        assert_eq!(s.site_zoom("a.test").unwrap(), Some(1.25));
        assert_eq!(s.site_zoom_count(), 1);
        s.set_site_zoom("a.test", None).unwrap();
        assert_eq!(s.site_zoom("a.test").unwrap(), None);
    }

    #[test]
    fn visits_are_counted_per_url_and_sorted_by_recency() {
        let s = store();
        s.record_visit("https://a.test/", "A", 100).unwrap();
        s.record_visit("https://b.test/", "B", 200).unwrap();
        s.record_visit("https://a.test/", "", 300).unwrap();

        let history = s.history("", 10).unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].url, "https://a.test/");
        assert_eq!(history[0].visit_count, 2);
        assert_eq!(history[0].last_visit, 300);
        // Une visite sans titre ne doit pas effacer le titre connu.
        assert_eq!(history[0].title, "A");
        assert_eq!(history[1].url, "https://b.test/");
    }

    #[test]
    fn title_can_arrive_later() {
        let s = store();
        s.record_visit("https://a.test/", "", 1).unwrap();
        s.set_history_title("https://a.test/", "Accueil").unwrap();
        assert_eq!(s.history("", 10).unwrap()[0].title, "Accueil");
    }

    #[test]
    fn search_matches_title_or_url_literally() {
        let s = store();
        s.record_visit("https://rust-lang.org/", "Rust", 1).unwrap();
        s.record_visit("https://example.org/100%_done", "Progress", 2).unwrap();
        s.record_visit("https://example.org/other", "Other", 3).unwrap();

        assert_eq!(s.history("rust", 10).unwrap().len(), 1);
        assert_eq!(s.history("PROGRESS", 10).unwrap().len(), 1);
        assert_eq!(s.history("example.org", 10).unwrap().len(), 2);
        // « % » et « _ » sont cherchés tels quels.
        assert_eq!(s.history("%", 10).unwrap().len(), 1);
        assert_eq!(s.history("0%_d", 10).unwrap().len(), 1);
        assert_eq!(s.history("zzz", 10).unwrap().len(), 0);
    }

    #[test]
    fn limit_and_deletion() {
        let s = store();
        for i in 0..5 {
            s.record_visit(&format!("https://site{i}.test/"), "", i).unwrap();
        }
        assert_eq!(s.history("", 3).unwrap().len(), 3);
        let first = s.history("", 1).unwrap()[0].clone();
        s.delete_history_entry(first.id).unwrap();
        assert!(s.history("", 10).unwrap().iter().all(|e| e.id != first.id));
        s.clear_history().unwrap();
        assert!(s.history("", 10).unwrap().is_empty());
    }

    #[test]
    fn top_sites_are_ordered_by_visits() {
        let s = store();
        s.record_visit("https://rare.test/", "", 50).unwrap();
        for t in 0..3 {
            s.record_visit("https://often.test/", "", t).unwrap();
        }
        let top = s.top_sites(1).unwrap();
        assert_eq!(top[0].url, "https://often.test/");
    }

    #[test]
    fn bookmarks_add_update_remove() {
        let s = store();
        assert!(!s.is_bookmarked("https://a.test/").unwrap());
        s.add_bookmark("https://a.test/", "A", "", 10).unwrap();
        s.add_bookmark("https://b.test/", "B", "", 20).unwrap();
        s.add_bookmark("https://a.test/", "A renommé", "Ailleurs", 30).unwrap();
        assert!(s.is_bookmarked("https://a.test/").unwrap());

        let all = s.bookmarks("", 10).unwrap();
        assert_eq!(all.len(), 2);
        // Ordre d'ajout ; la mise à jour garde la place et la date.
        assert_eq!(all[1].url, "https://b.test/");
        assert_eq!(all[0].title, "A renommé");
        assert_eq!(all[0].created, 10);
        assert_eq!(s.bookmarks("renom", 10).unwrap().len(), 1);

        s.remove_bookmark("https://a.test/").unwrap();
        assert!(!s.is_bookmarked("https://a.test/").unwrap());
    }

    #[test]
    fn bookmarks_are_grouped_by_folder_and_imports_skip_duplicates() {
        let mut s = store();
        s.add_bookmark("https://root.test/", "Racine", "", 5).unwrap();
        let imported = vec![
            NewBookmark { url: "https://root.test/".into(), title: "Doublon".into(), folder: "Barre".into(), created: 1 },
            NewBookmark { url: "https://b.test/".into(), title: "B".into(), folder: "Barre/Dev".into(), created: 2 },
            NewBookmark { url: "https://a.test/".into(), title: "A".into(), folder: "Barre".into(), created: 3 },
        ];
        assert_eq!(s.import_bookmarks(&imported).unwrap(), 2);
        assert_eq!(s.import_bookmarks(&imported).unwrap(), 0);

        let all = s.bookmarks("", 10).unwrap();
        let order: Vec<_> = all.iter().map(|b| (b.folder.as_str(), b.title.as_str())).collect();
        assert_eq!(order, [("", "Racine"), ("Barre", "A"), ("Barre/Dev", "B")]);
        assert_eq!(s.bookmarks("dev", 10).unwrap().len(), 1);
    }

    #[test]
    fn bookmarks_keep_insertion_order_and_folder_on_update() {
        let s = store();
        s.add_bookmark("https://b.test/", "B", "Barre de favoris", 20).unwrap();
        s.add_bookmark("https://a.test/", "A", "Barre de favoris", 10).unwrap();
        s.add_bookmark("https://b.test/", "B2", "", 30).unwrap();
        let all = s.all_bookmarks().unwrap();
        let order: Vec<_> = all.iter().map(|b| (b.title.as_str(), b.folder.as_str())).collect();
        assert_eq!(order, [("B2", "Barre de favoris"), ("A", "Barre de favoris")]);
        s.rename_bookmark(all[0].id, "B renommé").unwrap();
        assert_eq!(s.all_bookmarks().unwrap()[0].title, "B renommé");
        s.remove_bookmark_id(all[0].id).unwrap();
        assert_eq!(s.all_bookmarks().unwrap().len(), 1);
    }

    #[test]
    fn history_matches_rank_by_visits() {
        let s = store();
        s.record_visit("https://youtube.com/", "YouTube", 1).unwrap();
        for t in 0..3 {
            s.record_visit("https://www.youtube.com/watch", "Vidéo", t).unwrap();
        }
        s.record_visit("https://example.org/", "Exemple", 5).unwrap();
        let found = s.history_matches("you", 10).unwrap();
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].url, "https://www.youtube.com/watch");
    }

    /// Même résultat que l'ancienne requête (`LIKE` sur toute la table), quel
    /// que soit le chemin pris : premières entrées, index de recherche ou
    /// parcours complet.
    #[test]
    fn history_search_matches_a_full_scan() {
        let s = store();
        let words = ["alpha", "beta", "gamma", "delta", "youtube", "wiki", "rust", "été", "100%", "a_b", "x\\y"];
        for i in 0..1500_i64 {
            let word = words[(i as usize * 7) % words.len()];
            let other = words[(i as usize * 3) % words.len()];
            let url = format!("https://{word}{}.test/{other}/{i}", i % 13);
            s.record_visit(&url, &format!("{other} {word} n°{i}"), 1_000 + i).unwrap();
            for _ in 0..(i % 5) {
                s.record_visit(&url, "", 2_000 + i).unwrap();
            }
        }
        let full = |query: &str, order: &str, limit: usize| -> Vec<i64> {
            let mut statement = s
                .conn
                .prepare(&format!(
                    "SELECT id FROM history NOT INDEXED WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
                     ORDER BY {order}, id DESC LIMIT ?2"
                ))
                .unwrap();
            let rows = statement.query_map(params![like_pattern(query), limit as i64], |row| row.get(0)).unwrap();
            rows.collect::<rusqlite::Result<_>>().unwrap()
        };
        // Égalités départagées par l'identifiant, pour comparer des listes.
        let ids = |mut entries: Vec<HistoryEntry>, recent: bool| -> Vec<i64> {
            if recent {
                entries.sort_by_key(|e| std::cmp::Reverse((e.last_visit, e.id)));
            } else {
                entries.sort_by_key(|e| std::cmp::Reverse((e.visit_count, e.last_visit, e.id)));
            }
            entries.into_iter().map(|e| e.id).collect()
        };
        for query in ["a", "et", "alp", "youtube", "WIKI", "été", "%", "0%", "a_b", "x\\y", "n°14", "zzz", "beta7.test/gamma", " rust "] {
            for limit in [5, 40, 300] {
                let frequent = ids(s.history_matches(query, limit).unwrap(), false);
                let mut expected = full(query, "visit_count DESC, last_visit DESC", 100_000);
                // Les égalités au-delà de la limite peuvent tomber d'un côté ou de l'autre.
                expected.truncate(frequent.len());
                assert_eq!(frequent.len(), full(query, "visit_count DESC, last_visit DESC", limit).len(), "{query} {limit}");
                let counts = |list: &[i64]| -> Vec<(i64, i64)> {
                    list.iter()
                        .map(|id| s.conn.query_row("SELECT visit_count, last_visit FROM history WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).unwrap())
                        .collect()
                };
                assert_eq!(counts(&frequent), counts(&expected), "plus visitées : {query} {limit}");
                let recent = ids(s.history(query, limit).unwrap(), true);
                assert_eq!(recent, full(query, "last_visit DESC", limit), "plus récentes : {query} {limit}");
            }
        }
        assert!(s.history_matches("  ", 10).unwrap().is_empty());
    }

    #[test]
    fn search_index_follows_changes_and_clearing() {
        let s = store();
        s.record_visit("https://exemple.fr/", "", 1).unwrap();
        assert!(s.history_matches("Accueil", 10).unwrap().is_empty());
        s.set_history_title("https://exemple.fr/", "Accueil du site").unwrap();
        assert_eq!(s.history_matches("accueil", 10).unwrap().len(), 1);
        s.merge_history("https://autre.fr/page", "Autre accueil", 3, 5).unwrap();
        assert_eq!(s.history_matches("accueil", 10).unwrap()[0].url, "https://autre.fr/page");
        s.delete_history_entry(s.history_matches("autre", 1).unwrap()[0].id).unwrap();
        assert_eq!(s.history_matches("accueil", 10).unwrap().len(), 1);
        s.clear_history().unwrap();
        assert!(s.history_matches("accueil", 10).unwrap().is_empty());
        assert_eq!(s.sync_deleted("history").unwrap(), ["*", "https://autre.fr/page"]);
        // L'index recréé suit les nouvelles visites.
        s.record_visit("https://nouveau.fr/", "Nouvel accueil", 9).unwrap();
        assert_eq!(s.history_matches("accueil", 10).unwrap().len(), 1);
        s.conn.execute("INSERT INTO history_fts (history_fts) VALUES ('integrity-check')", []).unwrap();
    }

    #[test]
    fn history_is_purged_after_retention() {
        let mut s = store();
        let day = 86_400;
        let now = 1_000 * day;
        assert_eq!(history_cutoff(now, 0), None);
        assert_eq!(history_cutoff(now, 365), Some(now - 365 * day));
        s.record_visit("https://ancien.test/", "Ancien", now - 400 * day).unwrap();
        s.record_visit("https://ancien-synchro.test/", "Ancien synchronisé", now - 380 * day).unwrap();
        s.record_visit("https://recent.test/", "Récent", now - 10 * day).unwrap();
        // Seule l'adresse déjà envoyée au serveur y sera effacée.
        s.set_sync_state("history", "id-1", "https://ancien-synchro.test/", "h").unwrap();
        s.set_sync_state("history", "id-2", "https://recent.test/", "h").unwrap();
        let cutoff = history_cutoff(now, DEFAULT_HISTORY_RETENTION_DAYS).unwrap();
        assert_eq!(s.purge_history(cutoff).unwrap(), 2);
        let left: Vec<String> = s.history("", 10).unwrap().into_iter().map(|e| e.url).collect();
        assert_eq!(left, ["https://recent.test/"]);
        assert_eq!(s.sync_deleted("history").unwrap(), ["https://ancien-synchro.test/"]);
        assert!(s.history_matches("ancien", 10).unwrap().is_empty());
        assert_eq!(s.purge_history(cutoff).unwrap(), 0);
        s.conn.execute("INSERT INTO history_fts (history_fts) VALUES ('integrity-check')", []).unwrap();
    }

    #[test]
    fn older_history_is_indexed_by_the_migration() {
        // Historique d'avant l'index de recherche (schéma 1, migré jusqu'au dernier).
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE history (id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE, title TEXT NOT NULL DEFAULT '', visit_count INTEGER NOT NULL DEFAULT 0, last_visit INTEGER NOT NULL);
             CREATE TABLE bookmarks (id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE, title TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL);
             INSERT INTO history (url, title, visit_count, last_visit) VALUES ('https://avant.test/', 'Page d''avant', 2, 1);
             PRAGMA user_version = 1;",
        ).unwrap();
        let s = Store::with_connection(conn).unwrap();
        assert_eq!(s.history_matches("avant", 10).unwrap().len(), 1);
        assert_eq!(s.history_matches("d'avant", 10).unwrap().len(), 1);
        assert_eq!(s.top_sites(1).unwrap()[0].url, "https://avant.test/");
        let version: i32 = s.conn.query_row("PRAGMA user_version", [], |row| row.get(0)).unwrap();
        assert_eq!(version, SCHEMA_VERSION);
    }

    #[test]
    fn favicons_are_stored_per_host() {
        let s = store();
        assert_eq!(s.favicon("a.test").unwrap(), None);
        s.set_favicon("a.test", &[1, 2], 1).unwrap();
        s.set_favicon("a.test", &[3], 2).unwrap();
        assert_eq!(s.favicon("a.test").unwrap(), Some(vec![3]));
    }

    #[test]
    fn session_round_trips_in_order() {
        let mut s = store();
        let groups = vec![SessionGroup { id: 1, title: "Travail".into(), color: "blue".into(), collapsed: false }];
        let tabs = vec![
            SessionTab { url: "titanfox://settings".into(), title: "Réglages".into(), active: false, hibernated: false, zoom: 1.0, keep_awake: false, group_id: None },
            SessionTab { url: "https://a.test/".into(), title: "A".into(), active: true, hibernated: false, zoom: 1.25, keep_awake: true, group_id: Some(1) },
            SessionTab { url: "https://b.test/".into(), title: "B".into(), active: false, hibernated: true, zoom: 1.0, keep_awake: false, group_id: Some(1) },
        ];
        s.save_session(&tabs, &groups).unwrap();
        assert_eq!(s.load_session().unwrap(), tabs);
        // Sessions par fenêtre.
        s.save_window_session("a", 1, &tabs, &groups).unwrap();
        s.save_window_session("b", 2, &tabs[..1], &[]).unwrap();
        s.close_window_session("b", 1_000).unwrap();
        let windows = s.window_sessions().unwrap();
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[0].tabs, tabs);
        assert_eq!(windows[0].groups, groups);
        assert!(!windows[1].open);
        assert_eq!(last_closed_window(&windows).unwrap().key, "b");
        // « Tout fermer » : b fermée 2 minutes avant la sortie revient ; 1 heure avant, non.
        assert_eq!(windows_to_restore(&windows, Some(1_120)).len(), 2);
        assert_eq!(windows_to_restore(&windows, Some(4_600)).len(), 1);
        s.save_window_session("b", 2, &tabs[..1], &[]).unwrap();
        assert!(s.window_sessions().unwrap().iter().all(|w| w.open));
        // Taille et position de la fenêtre, gardées avec sa session.
        let geometry = WindowGeometry { x: 40., y: 30., width: 1600., height: 900., maximized: true };
        s.save_window_geometry("b", &geometry).unwrap();
        s.save_window_session("b", 2, &tabs[..1], &[]).unwrap();
        let b = s.window_sessions().unwrap().into_iter().find(|w| w.key == "b").unwrap();
        assert_eq!(b.geometry, Some(geometry));
        s.forget_window_session("b").unwrap();
        assert_eq!(s.window_sessions().unwrap().len(), 1);
        assert_eq!(s.load_session_groups().unwrap(), groups);
        s.save_session(&tabs[..1], &[]).unwrap();
        assert_eq!(s.load_session().unwrap().len(), 1);
        assert!(s.load_session_groups().unwrap().is_empty());
        assert!(s.reading_list("").unwrap().is_empty());
    }

    #[test]
    fn apps_are_saved_replaced_and_removed() {
        let s = store();
        let mut app = InstalledApp {
            id: 0,
            name: "Notes".into(),
            start_url: "https://notes.test/".into(),
            icon_png: vec![1, 2, 3],
            theme_color: Some(0x123456),
            gpu: GpuPreference::HighPerformance,
            created: 10,
        };
        let id = s.save_app(&app).unwrap();
        app.name = "Mes notes".into();
        assert_eq!(s.save_app(&app).unwrap(), id);
        let saved = s.app(id).unwrap().unwrap();
        assert_eq!((saved.name.as_str(), saved.gpu, saved.theme_color), ("Mes notes", GpuPreference::HighPerformance, Some(0x123456)));
        assert_eq!(s.apps().unwrap().len(), 1);
        s.remove_app(id).unwrap();
        assert!(s.app(id).unwrap().is_none());
    }

    #[test]
    fn values_and_cache_usage() {
        let s = store();
        assert_eq!(s.get_value("x").unwrap(), None);
        s.set_value("x", "1").unwrap();
        s.set_value("x", "2").unwrap();
        assert_eq!(s.get_value("x").unwrap().as_deref(), Some("2"));

        // Tables du moteur absentes : zéro.
        assert_eq!(s.cache_usage(), CacheUsage::default());
        s.conn.execute_batch(
            "CREATE TABLE disk_cache (key TEXT PRIMARY KEY, data BLOB, size INTEGER, insertion_timestamp INTEGER);
             INSERT INTO disk_cache VALUES ('a', x'00', 1500, 0), ('b', x'00', 500, 0);
             CREATE TABLE filter_lists (url TEXT PRIMARY KEY, fetched_at INTEGER, body TEXT);
             INSERT INTO filter_lists VALUES ('u', 0, 'abcd');",
        ).unwrap();
        assert_eq!(s.cache_usage(), CacheUsage { http_cache_bytes: 2000, filter_lists_bytes: 4 });
    }

    #[test]
    fn version_1_databases_are_migrated() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE history (id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE, title TEXT NOT NULL DEFAULT '', visit_count INTEGER NOT NULL DEFAULT 0, last_visit INTEGER NOT NULL);
             CREATE TABLE bookmarks (id INTEGER PRIMARY KEY, url TEXT NOT NULL UNIQUE, title TEXT NOT NULL DEFAULT '', created INTEGER NOT NULL);
             INSERT INTO bookmarks (url, title, created) VALUES ('https://old.test/', 'Ancien', 1);
             PRAGMA user_version = 1;",
        ).unwrap();
        let s = Store::with_connection(conn).unwrap();
        let bookmarks = s.bookmarks("", 10).unwrap();
        assert_eq!(bookmarks[0].folder, "");
        assert!(s.load_session().unwrap().is_empty());
        assert!(s.load_session_groups().unwrap().is_empty());
    }

    #[test]
    fn database_persists_and_refuses_newer_schema() {
        let dir = std::env::temp_dir().join(format!("titanfox-test-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("titanfox.db");
        {
            let s = Store::open(&path).unwrap();
            s.add_bookmark("https://a.test/", "A", "", 1).unwrap();
        }
        {
            let s = Store::open(&path).unwrap();
            assert!(s.is_bookmarked("https://a.test/").unwrap());
            s.conn.pragma_update(None, "user_version", 99).unwrap();
        }
        assert!(Store::open(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

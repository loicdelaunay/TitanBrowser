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

/// Version du schéma, dans `PRAGMA user_version`.
const SCHEMA_VERSION: i32 = 5;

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
#[derive(Clone, Debug, PartialEq)]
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
#[derive(Clone, Debug, PartialEq)]
pub struct SessionGroup {
    pub id: u64,
    pub title: String,
    pub color: String,
    pub collapsed: bool,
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
    pub gpu: crate::platform::GpuPreference,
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

    fn with_connection(conn: Connection) -> Result<Self> {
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
        Ok(Self { conn })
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
        let mut statement = self.conn.prepare_cached(
            "SELECT id, url, title, last_visit, visit_count FROM history
             WHERE ?1 = '' OR url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
             ORDER BY last_visit DESC, id DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![like_pattern(query), limit as i64], history_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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

    pub fn delete_history_entry(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM history WHERE id = ?1", params![id])?;
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        self.conn.execute("DELETE FROM history", [])?;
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
        let mut statement = self.conn.prepare_cached(
            "SELECT id, url, title, last_visit, visit_count FROM history
             WHERE url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
             ORDER BY visit_count DESC, last_visit DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![like_pattern(query), limit as i64], history_row)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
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
    /// dossier. L'ordre est global : les dossiers de la barre, placés selon
    /// leur premier marque-page, gardent leur place.
    pub fn move_bookmark(&mut self, id: i64, folder: &str, before: Option<i64>) -> Result<()> {
        let tx = self.conn.transaction()?;
        let all: Vec<(i64, String)> = {
            let mut statement = tx.prepare_cached("SELECT id, folder FROM bookmarks ORDER BY position, id")?;
            let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let mut order: Vec<i64> = all.iter().map(|(other, _)| *other).filter(|other| *other != id).collect();
        let at = match before.and_then(|before| order.iter().position(|other| *other == before)) {
            Some(at) => at,
            None => all
                .iter()
                .filter(|(other, other_folder)| *other != id && other_folder == folder)
                .filter_map(|(other, _)| order.iter().position(|o| o == other))
                .max()
                .map_or(order.len(), |last| last + 1),
        };
        order.insert(at, id);
        tx.execute("UPDATE bookmarks SET folder = ?1 WHERE id = ?2", params![folder, id])?;
        {
            let mut update = tx.prepare_cached("UPDATE bookmarks SET position = ?1 WHERE id = ?2")?;
            for (position, id) in order.iter().enumerate() {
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

    pub fn site_zoom_count(&self) -> usize {
        self.conn.query_row("SELECT COUNT(*) FROM site_zoom", [], |row| row.get::<_, i64>(0)).unwrap_or(0) as usize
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

fn gpu_to_str(gpu: crate::platform::GpuPreference) -> &'static str {
    use crate::platform::GpuPreference;
    match gpu {
        GpuPreference::Auto => "auto",
        GpuPreference::PowerSaving => "power_saving",
        GpuPreference::HighPerformance => "high_performance",
    }
}

fn gpu_from_str(text: &str) -> crate::platform::GpuPreference {
    use crate::platform::GpuPreference;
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
        assert_eq!(s.load_session_groups().unwrap(), groups);
        s.save_session(&tabs[..1], &[]).unwrap();
        assert_eq!(s.load_session().unwrap().len(), 1);
        assert!(s.load_session_groups().unwrap().is_empty());
    }

    #[test]
    fn apps_are_saved_replaced_and_removed() {
        use crate::platform::GpuPreference;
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

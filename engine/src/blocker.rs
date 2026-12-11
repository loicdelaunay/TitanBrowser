//! Côté Servo du bloqueur : type des requêtes et cache des listes dans la
//! base de TitanFox (avec la version de SQLite qu'impose Servo). Le reste est
//! dans `titanfox_host::blocker`.

use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use titanfox_host::blocker::ListStore;

/// Traduit la destination Fetch d'une requête Servo en type de ressource des
/// listes de filtres.
///
/// Servo expose la destination (`content_security_policy::Destination`) sans
/// réexporter son type : on passe par son nom (`{:?}`), qui suit la
/// spécification Fetch. Une destination inconnue devient « other ».
pub fn request_type(destination: &str) -> &'static str {
    match destination {
        "Document" => "document",
        "Frame" | "IFrame" => "subdocument",
        "Script" | "Worker" | "SharedWorker" | "ServiceWorker" | "AudioWorklet"
        | "PaintWorklet" => "script",
        "Style" | "Xslt" => "stylesheet",
        "Image" => "image",
        "Font" => "font",
        "Audio" | "Video" | "Track" => "media",
        "Object" | "Embed" => "object",
        "Report" => "csp_report",
        // Fetch et XMLHttpRequest ont une destination vide.
        "None" | "Json" => "xmlhttprequest",
        _ => "other",
    }
}

/// Listes de filtres conservées dans la base.
pub struct ListCache {
    conn: Connection,
}

impl ListCache {
    pub fn open(path: &std::path::Path) -> rusqlite::Result<Self> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        Self::with_connection(conn)
    }

    fn with_connection(conn: Connection) -> rusqlite::Result<Self> {
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS filter_lists (
                 url TEXT PRIMARY KEY,
                 fetched_at INTEGER NOT NULL,
                 body TEXT NOT NULL
             )",
        )?;
        Ok(Self { conn })
    }

    /// Texte de la liste et date du téléchargement.
    pub fn get(&self, url: &str) -> Option<(String, i64)> {
        self.conn
            .query_row(
                "SELECT body, fetched_at FROM filter_lists WHERE url = ?1",
                params![url],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn put(&self, url: &str, body: &str, fetched_at: i64) -> rusqlite::Result<()> {
        self.conn.execute(
            "INSERT INTO filter_lists (url, fetched_at, body) VALUES (?1, ?2, ?3)
             ON CONFLICT(url) DO UPDATE SET fetched_at = excluded.fetched_at, body = excluded.body",
            params![url, fetched_at, body],
        )?;
        Ok(())
    }
}

impl ListStore for ListCache {
    fn get(&self, url: &str) -> Option<(String, i64)> {
        ListCache::get(self, url)
    }

    fn put(&self, url: &str, body: &str, fetched_at: i64) -> Result<(), String> {
        ListCache::put(self, url, body, fetched_at).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_map_to_filter_types() {
        assert_eq!(request_type("Script"), "script");
        assert_eq!(request_type("IFrame"), "subdocument");
        assert_eq!(request_type("None"), "xmlhttprequest");
        assert_eq!(request_type("SomethingNew"), "other");
    }

    #[test]
    fn lists_are_cached_in_the_database() {
        let cache = ListCache::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        assert_eq!(cache.get("https://lists.test/a.txt"), None);
        cache.put("https://lists.test/a.txt", "||a.test^", 100).unwrap();
        cache.put("https://lists.test/a.txt", "||b.test^", 200).unwrap();
        assert_eq!(cache.get("https://lists.test/a.txt"), Some(("||b.test^".into(), 200)));
        // La table peut déjà exister (créée par un lancement précédent).
        ListCache::with_connection(cache.conn).unwrap();
    }
}

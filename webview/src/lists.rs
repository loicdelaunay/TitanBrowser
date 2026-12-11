//! Cache des listes du bloqueur dans la base de TitanFox (table
//! `filter_lists`, partagée avec le moteur Servo).

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OptionalExtension, params};
use titanfox_host::blocker::ListStore;

pub struct ListCache {
    conn: Connection,
}

impl ListCache {
    pub fn open(path: &Path) -> rusqlite::Result<Self> {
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
}

impl ListStore for ListCache {
    fn get(&self, url: &str) -> Option<(String, i64)> {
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

    fn put(&self, url: &str, body: &str, fetched_at: i64) -> Result<(), String> {
        self.conn
            .execute(
                "INSERT INTO filter_lists (url, fetched_at, body) VALUES (?1, ?2, ?3)
                 ON CONFLICT(url) DO UPDATE SET fetched_at = excluded.fetched_at, body = excluded.body",
                params![url, fetched_at, body],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_round_trip() {
        let cache = ListCache::with_connection(Connection::open_in_memory().unwrap()).unwrap();
        assert_eq!(cache.get("https://l.test/a"), None);
        cache.put("https://l.test/a", "||a.test^", 1).unwrap();
        cache.put("https://l.test/a", "||b.test^", 2).unwrap();
        assert_eq!(cache.get("https://l.test/a"), Some(("||b.test^".into(), 2)));
    }
}

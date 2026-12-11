//! Marque-pages et historique, dans une base SQLite du profil.

use std::path::Path;

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

/// Version du schéma, dans `PRAGMA user_version`.
const SCHEMA_VERSION: i32 = 1;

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
    pub created: i64,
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
        // WAL : les écritures ne bloquent pas, et une coupure ne corrompt pas la base.
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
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
        Ok(Self { conn })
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

    /// Ajoute un marque-page, ou met à jour son titre s'il existe déjà.
    pub fn add_bookmark(&self, url: &str, title: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO bookmarks (url, title, created) VALUES (?1, ?2, ?3)
             ON CONFLICT(url) DO UPDATE SET title = excluded.title",
            params![url, title, now],
        )?;
        Ok(())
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

    /// Marque-pages les plus récents d'abord.
    pub fn bookmarks(&self, query: &str, limit: usize) -> Result<Vec<Bookmark>> {
        let mut statement = self.conn.prepare_cached(
            "SELECT id, url, title, created FROM bookmarks
             WHERE ?1 = '' OR url LIKE ?1 ESCAPE '\\' OR title LIKE ?1 ESCAPE '\\'
             ORDER BY created DESC, id DESC LIMIT ?2",
        )?;
        let rows = statement.query_map(params![like_pattern(query), limit as i64], |row| {
            Ok(Bookmark { id: row.get(0)?, url: row.get(1)?, title: row.get(2)?, created: row.get(3)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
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
        s.add_bookmark("https://a.test/", "A", 10).unwrap();
        s.add_bookmark("https://b.test/", "B", 20).unwrap();
        s.add_bookmark("https://a.test/", "A renommé", 30).unwrap();
        assert!(s.is_bookmarked("https://a.test/").unwrap());

        let all = s.bookmarks("", 10).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].url, "https://b.test/");
        assert_eq!(all[1].title, "A renommé");
        assert_eq!(all[1].created, 10);
        assert_eq!(s.bookmarks("renom", 10).unwrap().len(), 1);

        s.remove_bookmark("https://a.test/").unwrap();
        assert!(!s.is_bookmarked("https://a.test/").unwrap());
    }

    #[test]
    fn database_persists_and_refuses_newer_schema() {
        let dir = std::env::temp_dir().join(format!("titanfox-test-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("titanfox.db");
        {
            let s = Store::open(&path).unwrap();
            s.add_bookmark("https://a.test/", "A", 1).unwrap();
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

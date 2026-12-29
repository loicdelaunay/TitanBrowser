//! Liste de lecture : pages gardées pour plus tard.
//!
//! Pas encore synchronisée, mais prête à l'être : `uid` ne change jamais,
//! `modified` départage deux appareils, et une adresse n'y est qu'une fois.

use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::{Store, like_pattern};

/// Schéma 10.
pub(super) const TABLE: &str = "
    CREATE TABLE reading_list (
        id INTEGER PRIMARY KEY,
        uid TEXT NOT NULL UNIQUE,
        url TEXT NOT NULL UNIQUE,
        title TEXT NOT NULL DEFAULT '',
        added INTEGER NOT NULL,
        read_at INTEGER,
        modified INTEGER NOT NULL
    );";

#[derive(Clone, Debug, PartialEq)]
pub struct ReadingItem {
    pub id: i64,
    pub uid: String,
    pub url: String,
    pub title: String,
    /// Secondes Unix.
    pub added: i64,
    /// Date de lecture ; `None` : à lire.
    pub read_at: Option<i64>,
    pub modified: i64,
}

impl Store {
    /// Garde une page pour plus tard. Déjà dans la liste, elle repasse en tête
    /// des pages à lire.
    pub fn add_to_reading_list(&self, url: &str, title: &str, now: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO reading_list (uid, url, title, added, modified) VALUES (lower(hex(randomblob(16))), ?1, ?2, ?3, ?3)
             ON CONFLICT(url) DO UPDATE SET title = CASE WHEN ?2 = '' THEN title ELSE ?2 END, added = ?3, read_at = NULL, modified = ?3",
            params![url, title.trim(), now],
        )?;
        Ok(())
    }

    /// Pages à lire, les dernières ajoutées d'abord, puis pages lues. Un lien
    /// ajouté sans titre prend celui de l'historique, une fois la page vue.
    pub fn reading_list(&self, query: &str) -> Result<Vec<ReadingItem>> {
        let mut statement = self.conn.prepare(
            "SELECT * FROM (
                 SELECT r.id, r.uid, r.url, CASE WHEN r.title = '' THEN coalesce(h.title, '') ELSE r.title END AS title, r.added, r.read_at, r.modified
                 FROM reading_list r LEFT JOIN history h ON h.url = r.url
             ) WHERE ?1 = '' OR title LIKE ?2 ESCAPE '\\' OR url LIKE ?2 ESCAPE '\\'
             ORDER BY read_at IS NOT NULL, coalesce(read_at, added) DESC, id DESC",
        )?;
        let query = query.trim();
        let items = statement.query_map(params![query, like_pattern(query)], |row| {
            Ok(ReadingItem {
                id: row.get(0)?,
                uid: row.get(1)?,
                url: row.get(2)?,
                title: row.get(3)?,
                added: row.get(4)?,
                read_at: row.get(5)?,
                modified: row.get(6)?,
            })
        })?;
        Ok(items.collect::<rusqlite::Result<_>>()?)
    }

    /// La page est-elle dans la liste, encore à lire ?
    pub fn is_to_read(&self, url: &str) -> Result<bool> {
        let found = self.conn.query_row("SELECT 1 FROM reading_list WHERE url = ?1 AND read_at IS NULL", [url], |_| Ok(())).optional()?;
        Ok(found.is_some())
    }

    pub fn set_read(&self, id: i64, read: bool, now: i64) -> Result<()> {
        self.conn.execute("UPDATE reading_list SET read_at = ?2, modified = ?3 WHERE id = ?1", params![id, read.then_some(now), now])?;
        Ok(())
    }

    pub fn remove_from_reading_list(&self, id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM reading_list WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Retire toutes les pages lues.
    pub fn clear_read_pages(&self) -> Result<()> {
        self.conn.execute("DELETE FROM reading_list WHERE read_at IS NOT NULL", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(store: &Store, query: &str) -> Vec<String> {
        store.reading_list(query).unwrap().into_iter().map(|item| item.url).collect()
    }

    #[test]
    fn unread_pages_come_first() {
        let store = Store::in_memory().unwrap();
        for (url, title, now) in [("https://a.test/", "Un", 1), ("https://b.test/", "Deux", 2), ("https://c.test/", "Trois", 3)] {
            store.add_to_reading_list(url, title, now).unwrap();
        }
        let second = store.reading_list("").unwrap()[1].clone();
        store.set_read(second.id, true, 10).unwrap();
        assert_eq!(urls(&store, ""), ["https://c.test/", "https://a.test/", "https://b.test/"]);
        assert!(!store.is_to_read("https://b.test/").unwrap() && store.is_to_read("https://a.test/").unwrap());

        // Ajoutée de nouveau : à lire, en tête, avec le même identifiant.
        store.add_to_reading_list("https://b.test/", "", 11).unwrap();
        let first = &store.reading_list("").unwrap()[0];
        assert_eq!((&first.uid, first.title.as_str(), first.read_at, first.modified), (&second.uid, "Deux", None, 11));

        store.set_read(first.id, true, 12).unwrap();
        store.clear_read_pages().unwrap();
        assert_eq!(urls(&store, ""), ["https://c.test/", "https://a.test/"]);
        store.remove_from_reading_list(store.reading_list("").unwrap()[0].id).unwrap();
        assert_eq!(urls(&store, ""), ["https://a.test/"]);
    }

    #[test]
    fn the_list_is_searched_by_title_and_address() {
        let store = Store::in_memory().unwrap();
        store.add_to_reading_list("https://a.test/100%25", "Les marées", 1).unwrap();
        store.add_to_reading_list("https://b.test/", "", 2).unwrap();
        // Titre inconnu à l'ajout, puis vu dans l'historique.
        store.record_visit("https://b.test/", "Le phare", 3).unwrap();
        assert_eq!(urls(&store, "phare"), ["https://b.test/"]);
        assert_eq!(urls(&store, "a.test"), ["https://a.test/100%25"]);
        assert_eq!(urls(&store, "100%"), ["https://a.test/100%25"]);
        assert!(urls(&store, "_").is_empty(), "les jokers de SQL sont des caractères comme les autres");
    }
}

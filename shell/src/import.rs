//! Import des marque-pages d'autres navigateurs : Chrome et ses dérivés
//! (Edge, Brave, Vivaldi, Opera, Chromium) et Firefox.
//!
//! Les navigateurs Chromium rangent leurs favoris dans un fichier JSON
//! `Bookmarks` par profil ; Firefox dans la base SQLite `places.sqlite`, que
//! l'on copie avant de la lire pour ne pas gêner un Firefox ouvert.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::store::NewBookmark;

/// Écart entre l'époque de Chrome (1601) et l'époque Unix, en secondes.
const CHROME_EPOCH_OFFSET: i64 = 11_644_473_600;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceKind {
    Chromium,
    Firefox,
}

/// Un profil de navigateur dont on peut importer les marque-pages.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    /// « Chrome — Default », « Firefox — default-release »…
    pub label: String,
    pub kind: SourceKind,
    /// Fichier `Bookmarks` ou `places.sqlite`.
    pub path: PathBuf,
}

/// Navigateurs connus : nom affiché et dossier « User Data » sous
/// `%LOCALAPPDATA%` (Opera est sous `%APPDATA%`).
const CHROMIUM_BROWSERS: &[(&str, &str, bool)] = &[
    ("Chrome", r"Google\Chrome\User Data", false),
    ("Edge", r"Microsoft\Edge\User Data", false),
    ("Brave", r"BraveSoftware\Brave-Browser\User Data", false),
    ("Vivaldi", r"Vivaldi\User Data", false),
    ("Chromium", r"Chromium\User Data", false),
    ("Opera", r"Opera Software\Opera Stable", true),
];

/// Profils présents sur cette machine.
pub fn detect_sources() -> Vec<Source> {
    let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    let roaming = std::env::var_os("APPDATA").map(PathBuf::from);
    let mut sources = Vec::new();
    for (name, dir, in_roaming) in CHROMIUM_BROWSERS {
        let base = if *in_roaming { &roaming } else { &local };
        if let Some(base) = base {
            sources.extend(chromium_profiles(name, &base.join(dir)));
        }
    }
    if let Some(roaming) = &roaming {
        sources.extend(firefox_profiles(&roaming.join(r"Mozilla\Firefox\Profiles")));
    }
    sources
}

/// Profils d'un navigateur Chromium : le dossier lui-même (Opera) ou ses
/// sous-dossiers « Default », « Profile 1 »…
fn chromium_profiles(name: &str, user_data: &Path) -> Vec<Source> {
    let mut sources = Vec::new();
    if user_data.join("Bookmarks").is_file() {
        sources.push(Source {
            label: name.to_owned(),
            kind: SourceKind::Chromium,
            path: user_data.join("Bookmarks"),
        });
    }
    let Ok(entries) = fs::read_dir(user_data) else { return sources };
    let mut profiles: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("Bookmarks").is_file())
        .collect();
    profiles.sort();
    for profile in profiles {
        let folder = profile.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        sources.push(Source {
            label: format!("{name} — {folder}"),
            kind: SourceKind::Chromium,
            path: profile.join("Bookmarks"),
        });
    }
    sources
}

fn firefox_profiles(profiles_dir: &Path) -> Vec<Source> {
    let Ok(entries) = fs::read_dir(profiles_dir) else { return Vec::new() };
    let mut sources: Vec<Source> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("places.sqlite").is_file())
        .map(|path| {
            // « abcd1234.default-release » : on garde la partie lisible.
            let folder = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let readable = folder.split_once('.').map_or(folder.as_str(), |(_, name)| name).to_owned();
            Source {
                label: format!("Firefox — {readable}"),
                kind: SourceKind::Firefox,
                path: path.join("places.sqlite"),
            }
        })
        .collect();
    sources.sort_by(|a, b| a.label.cmp(&b.label));
    sources
}

pub fn read_source(source: &Source) -> Result<Vec<NewBookmark>> {
    match source.kind {
        SourceKind::Chromium => {
            let text = fs::read_to_string(&source.path)
                .with_context(|| format!("lecture de {}", source.path.display()))?;
            parse_chromium(&text)
        },
        SourceKind::Firefox => read_firefox(&source.path),
    }
}

/// Seules les pages web sont importées (pas de `javascript:` ni de `chrome://`).
fn importable(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

pub fn parse_chromium(json: &str) -> Result<Vec<NewBookmark>> {
    let root: Value = serde_json::from_str(json).context("fichier de favoris illisible")?;
    let roots = root.get("roots").context("fichier de favoris sans racine")?;
    let mut bookmarks = Vec::new();
    for (key, label) in
        [("bookmark_bar", "Barre de favoris"), ("other", "Autres favoris"), ("synced", "Favoris sur mobile")]
    {
        if let Some(node) = roots.get(key) {
            walk_chromium(node, label, &mut bookmarks);
        }
    }
    Ok(bookmarks)
}

fn walk_chromium(node: &Value, folder: &str, out: &mut Vec<NewBookmark>) {
    let Some(children) = node.get("children").and_then(Value::as_array) else { return };
    for child in children {
        let name = child.get("name").and_then(Value::as_str).unwrap_or_default();
        match child.get("type").and_then(Value::as_str) {
            Some("url") => {
                let url = child.get("url").and_then(Value::as_str).unwrap_or_default();
                if importable(url) {
                    // Microsecondes depuis 1601, en chaîne.
                    let created = child
                        .get("date_added")
                        .and_then(Value::as_str)
                        .and_then(|d| d.parse::<i64>().ok())
                        .map_or(0, |micros| (micros / 1_000_000 - CHROME_EPOCH_OFFSET).max(0));
                    out.push(NewBookmark {
                        url: url.to_owned(),
                        title: name.to_owned(),
                        folder: folder.to_owned(),
                        created,
                    });
                }
            },
            Some("folder") => walk_chromium(child, &format!("{folder}/{name}"), out),
            _ => {},
        }
    }
}

/// Lit une copie de `places.sqlite` (avec son journal WAL, qui contient les
/// derniers changements tant que Firefox est ouvert).
fn read_firefox(places: &Path) -> Result<Vec<NewBookmark>> {
    let temp = std::env::temp_dir().join(format!("titanfox-import-{}", std::process::id()));
    fs::create_dir_all(&temp)?;
    let copy = temp.join("places.sqlite");
    fs::copy(places, &copy).with_context(|| format!("copie de {}", places.display()))?;
    let wal = places.with_extension("sqlite-wal");
    if wal.is_file() {
        let _ = fs::copy(&wal, temp.join("places.sqlite-wal"));
    }
    let result = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_WRITE)
        .context("ouverture de places.sqlite")
        .and_then(|conn| parse_firefox(&conn));
    let _ = fs::remove_dir_all(&temp);
    result
}

pub fn parse_firefox(conn: &Connection) -> Result<Vec<NewBookmark>> {
    // Dossiers : identifiant → (parent, titre). Les racines sont reconnues
    // à leur guid, leurs titres internes (« menu », « toolbar ») n'étant pas
    // faits pour être affichés.
    let mut folders = std::collections::HashMap::new();
    {
        let mut statement =
            conn.prepare("SELECT id, parent, COALESCE(title, ''), guid FROM moz_bookmarks WHERE type = 2")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?, row.get::<_, String>(3)?))
        })?;
        for row in rows {
            let (id, parent, title, guid) = row?;
            let title = match guid.as_str() {
                "root________" => String::new(),
                "menu________" => "Menu des marque-pages".into(),
                "toolbar_____" => "Barre personnelle".into(),
                "unfiled_____" => "Autres marque-pages".into(),
                "mobile______" => "Marque-pages mobiles".into(),
                _ => title,
            };
            folders.insert(id, (parent, title));
        }
    }
    let folder_path = |mut id: i64| -> String {
        let mut parts = Vec::new();
        // Garde-fou contre une base incohérente (cycle).
        for _ in 0..64 {
            let Some((parent, title)) = folders.get(&id) else { break };
            if !title.is_empty() {
                parts.push(title.clone());
            }
            if *parent == id || *parent == 0 {
                break;
            }
            id = *parent;
        }
        parts.reverse();
        parts.join("/")
    };

    let mut statement = conn.prepare(
        "SELECT p.url, COALESCE(b.title, p.title, ''), b.parent, COALESCE(b.dateAdded, 0)
         FROM moz_bookmarks b JOIN moz_places p ON p.id = b.fk
         WHERE b.type = 1 ORDER BY b.parent, b.position",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?, row.get::<_, i64>(3)?))
    })?;
    let mut bookmarks = Vec::new();
    for row in rows {
        let (url, title, parent, added) = row?;
        if importable(&url) {
            bookmarks.push(NewBookmark {
                url,
                title,
                folder: folder_path(parent),
                // Microsecondes depuis l'époque Unix.
                created: added / 1_000_000,
            });
        }
    }
    Ok(bookmarks)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHROME_SAMPLE: &str = r#"{
      "checksum": "x", "version": 1,
      "roots": {
        "bookmark_bar": { "type": "folder", "name": "Bookmarks bar", "children": [
          { "type": "url", "name": "Rust", "url": "https://www.rust-lang.org/", "date_added": "13300000000000000" },
          { "type": "folder", "name": "Dev", "children": [
            { "type": "url", "name": "Servo", "url": "https://servo.org/" },
            { "type": "url", "name": "Script", "url": "javascript:alert(1)" }
          ]}
        ]},
        "other": { "type": "folder", "children": [
          { "type": "url", "name": "Réglages", "url": "chrome://settings" },
          { "type": "url", "name": "Exemple", "url": "http://example.org/" }
        ]},
        "synced": { "type": "folder", "children": [] }
      }
    }"#;

    #[test]
    fn chromium_bookmarks_keep_their_folders() {
        let bookmarks = parse_chromium(CHROME_SAMPLE).unwrap();
        let summary: Vec<_> =
            bookmarks.iter().map(|b| (b.title.as_str(), b.folder.as_str())).collect();
        assert_eq!(
            summary,
            [("Rust", "Barre de favoris"), ("Servo", "Barre de favoris/Dev"), ("Exemple", "Autres favoris")]
        );
        // 13 300 000 000 s depuis 1601 → 2022.
        assert_eq!(bookmarks[0].created, 13_300_000_000 - CHROME_EPOCH_OFFSET);
        assert_eq!(bookmarks[1].created, 0);
    }

    #[test]
    fn invalid_chromium_files_are_errors() {
        assert!(parse_chromium("pas du json").is_err());
        assert!(parse_chromium("{}").is_err());
    }

    fn firefox_sample() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT, title TEXT);
             CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, type INTEGER, fk INTEGER, parent INTEGER,
                 position INTEGER, title TEXT, dateAdded INTEGER, guid TEXT);
             INSERT INTO moz_bookmarks VALUES
                 (1, 2, NULL, 0, 0, '', 0, 'root________'),
                 (2, 2, NULL, 1, 0, 'menu', 0, 'menu________'),
                 (3, 2, NULL, 1, 1, 'toolbar', 0, 'toolbar_____'),
                 (10, 2, NULL, 3, 0, 'Lecture', 0, 'abcdefghijkl'),
                 (20, 1, 100, 3, 1, 'MDN', 1700000000000000, 'b1'),
                 (21, 1, 101, 10, 0, NULL, 0, 'b2'),
                 (22, 1, 102, 2, 0, 'Requête', 0, 'b3');
             INSERT INTO moz_places VALUES
                 (100, 'https://developer.mozilla.org/', 'MDN Web Docs'),
                 (101, 'https://lwn.net/', 'LWN.net'),
                 (102, 'place:sort=8&maxResults=10', 'Requête');",
        )
        .unwrap();
        conn
    }

    #[test]
    fn firefox_bookmarks_keep_their_folders() {
        let bookmarks = parse_firefox(&firefox_sample()).unwrap();
        let summary: Vec<_> =
            bookmarks.iter().map(|b| (b.title.as_str(), b.folder.as_str(), b.created)).collect();
        assert_eq!(
            summary,
            [("MDN", "Barre personnelle", 1_700_000_000), ("LWN.net", "Barre personnelle/Lecture", 0)]
        );
    }

    #[test]
    fn firefox_copy_is_read_and_cleaned_up() {
        let dir = std::env::temp_dir().join(format!("titanfox-test-ff-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let places = dir.join("places.sqlite");
        firefox_sample().execute("VACUUM INTO ?1", [places.to_string_lossy()]).unwrap();
        let source = Source { label: "Firefox — test".into(), kind: SourceKind::Firefox, path: places };
        assert_eq!(read_source(&source).unwrap().len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn profiles_are_detected_in_a_user_data_folder() {
        let dir = std::env::temp_dir().join(format!("titanfox-test-profiles-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        for profile in ["Default", "Profile 1"] {
            fs::create_dir_all(dir.join(profile)).unwrap();
            fs::write(dir.join(profile).join("Bookmarks"), CHROME_SAMPLE).unwrap();
        }
        fs::create_dir_all(dir.join("System Profile")).unwrap();
        let labels: Vec<_> = chromium_profiles("Chrome", &dir).into_iter().map(|s| s.label).collect();
        assert_eq!(labels, ["Chrome — Default", "Chrome — Profile 1"]);

        fs::create_dir_all(dir.join("ff/abcd.default-release")).unwrap();
        fs::write(dir.join("ff/abcd.default-release/places.sqlite"), b"").unwrap();
        let firefox = firefox_profiles(&dir.join("ff"));
        assert_eq!(firefox[0].label, "Firefox — default-release");
        fs::remove_dir_all(dir).unwrap();
    }
}

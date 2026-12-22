//! Persistance de l'état des téléchargements (`downloads.json`).
//!
//! L'écriture est atomique : fichier temporaire puis renommage.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::{Kind, State};

/// Nom du fichier d'état dans `state_dir`.
pub(crate) const STATE_FILE: &str = "downloads.json";

/// Un segment d'un téléchargement HTTP : `[start, end)` et octets déjà reçus.
///
/// `end == u64::MAX` signifie « taille inconnue » (flux unique sans Content-Length).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Segment {
    pub start: u64,
    pub end: u64,
    pub received: u64,
}

impl Segment {
    /// Le segment est-il entièrement reçu ?
    pub fn is_done(&self) -> bool {
        self.end != u64::MAX && self.start + self.received >= self.end
    }
}

/// Source d'un torrent, sous une forme sérialisable.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SavedSource {
    Magnet(String),
    Url(String),
    File(PathBuf),
}

/// Un téléchargement tel qu'enregistré sur disque.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SavedDownload {
    pub id: u64,
    pub kind: Kind,
    pub url: String,
    pub name: String,
    pub path: PathBuf,
    pub total: Option<u64>,
    pub state: State,
    #[serde(default)]
    pub segments: Vec<Segment>,
    pub created_at: i64,
    #[serde(default)]
    pub resumable: bool,
    // Requête HTTP d'origine (nécessaire pour reprendre).
    #[serde(default)]
    pub referrer: Option<String>,
    #[serde(default)]
    pub cookies: Option<String>,
    #[serde(default)]
    pub user_agent: Option<String>,
    #[serde(default)]
    pub filename: Option<String>,
    #[serde(default)]
    pub dir: Option<PathBuf>,
    // Torrents.
    #[serde(default)]
    pub torrent_source: Option<SavedSource>,
    /// Vidéo ou musique à convertir.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<crate::MediaRequest>,
    #[serde(default)]
    pub received: u64,
    #[serde(default)]
    pub uploaded: Option<u64>,
}

/// Contenu complet de `downloads.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct SavedFile {
    pub version: u32,
    pub next_id: u64,
    pub downloads: Vec<SavedDownload>,
}

/// Charge l'état ; `None` si le fichier est absent ou illisible.
pub(crate) fn load(state_dir: &Path) -> Option<SavedFile> {
    let text = fs::read_to_string(state_dir.join(STATE_FILE)).ok()?;
    match serde_json::from_str(&text) {
        Ok(file) => Some(file),
        Err(err) => {
            log::warn!("downloads.json illisible, état ignoré : {err}");
            None
        }
    }
}

/// Enregistre l'état (fichier temporaire puis renommage).
pub(crate) fn save(state_dir: &Path, file: &SavedFile) -> io::Result<()> {
    fs::create_dir_all(state_dir)?;
    let json = serde_json::to_vec_pretty(file).map_err(io::Error::other)?;
    let tmp = state_dir.join(format!("{STATE_FILE}.tmp"));
    fs::write(&tmp, json)?;
    fs::rename(&tmp, state_dir.join(STATE_FILE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aller_retour_json() {
        let dir = std::env::temp_dir().join(format!("tf-dl-state-{}", std::process::id()));
        let file = SavedFile {
            version: 1,
            next_id: 7,
            downloads: vec![
                SavedDownload {
                    id: 3,
                    kind: Kind::Http,
                    url: "https://exemple.fr/a.zip".into(),
                    name: "a.zip".into(),
                    path: PathBuf::from("C:/dl/a.zip"),
                    total: Some(100),
                    state: State::Failed("Échec « réseau »".into()),
                    segments: vec![Segment { start: 0, end: 50, received: 10 }, Segment { start: 50, end: 100, received: 0 }],
                    created_at: 1_700_000_000,
                    resumable: true,
                    referrer: Some("https://exemple.fr/".into()),
                    cookies: Some("a=b".into()),
                    user_agent: None,
                    filename: None,
                    dir: None,
                    torrent_source: None,
                    media: None,
                    received: 10,
                    uploaded: None,
                },
                SavedDownload {
                    id: 6,
                    kind: Kind::Torrent,
                    url: "magnet:?xt=urn:btih:abc".into(),
                    name: "t".into(),
                    path: PathBuf::from("C:/dl/t"),
                    total: None,
                    state: State::Seeding,
                    segments: vec![],
                    created_at: 1_700_000_001,
                    resumable: true,
                    referrer: None,
                    cookies: None,
                    user_agent: None,
                    filename: None,
                    dir: Some(PathBuf::from("C:/dl")),
                    torrent_source: Some(SavedSource::Magnet("magnet:?xt=urn:btih:abc".into())),
                    media: None,
                    received: 5,
                    uploaded: Some(9),
                },
            ],
        };
        save(&dir, &file).unwrap();
        let back = load(&dir).unwrap();
        assert_eq!(back, file);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fichier_absent_ou_corrompu() {
        let dir = std::env::temp_dir().join(format!("tf-dl-state-bad-{}", std::process::id()));
        assert!(load(&dir).is_none());
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(STATE_FILE), "{pas du json").unwrap();
        assert!(load(&dir).is_none());
        let _ = fs::remove_dir_all(&dir);
    }
}

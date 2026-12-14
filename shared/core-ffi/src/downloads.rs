//! Gestionnaire de téléchargements pour Android : le même que l'ordinateur
//! (`titanfox-downloads` : HTTP en segments parallèles avec reprise, torrents
//! avec librqbit), vu de Kotlin.

use std::path::PathBuf;
use std::sync::Arc;

use titanfox_downloads::{HttpRequest, Kind, Manager, State, TorrentSource};

/// État d'un téléchargement, pour l'interface.
#[derive(uniffi::Enum)]
pub enum DownloadStatus {
    Queued,
    Running,
    Paused,
    Completed,
    Seeding,
    Failed { reason: String },
}

/// Un téléchargement, tel que l'interface l'affiche.
#[derive(uniffi::Record)]
pub struct DownloadRecord {
    pub id: u64,
    pub torrent: bool,
    pub url: String,
    pub name: String,
    /// Chemin du fichier (ou du dossier, pour un torrent à plusieurs fichiers).
    pub path: String,
    pub total: Option<u64>,
    pub received: u64,
    /// Octets par seconde.
    pub speed: u64,
    pub status: DownloadStatus,
    /// Segments téléchargés en parallèle (HTTP).
    pub segments: u32,
    pub peers: Option<u32>,
    pub uploaded: Option<u64>,
    pub created_at: i64,
    pub resumable: bool,
}

/// Gestionnaire de téléchargements (un par application).
#[derive(uniffi::Object)]
pub struct Downloads {
    manager: Manager,
}

#[uniffi::export]
impl Downloads {
    /// `state_dir` : où l'état est enregistré ; `default_dir` : dossier des fichiers.
    #[uniffi::constructor]
    pub fn new(state_dir: String, default_dir: String) -> Arc<Self> {
        Arc::new(Self { manager: Manager::new(PathBuf::from(state_dir), PathBuf::from(default_dir)) })
    }

    pub fn set_default_dir(&self, dir: String) {
        self.manager.set_default_dir(PathBuf::from(dir));
    }

    /// Segments téléchargés en parallèle par fichier (1 à 16).
    pub fn set_max_segments(&self, segments: u8) {
        self.manager.set_max_segments(segments.clamp(1, 16));
    }

    /// Téléchargements menés en même temps (les autres attendent).
    pub fn set_max_concurrent(&self, count: u32) {
        self.manager.set_max_concurrent(count.clamp(1, 10) as usize);
    }

    /// Téléchargement HTTP, avec les en-têtes de la page (cookies, référent…) ;
    /// `dir` : dossier choisi pour ce fichier (sinon le dossier par défaut).
    pub fn add_http(
        &self,
        url: String,
        referrer: Option<String>,
        cookies: Option<String>,
        user_agent: Option<String>,
        filename: Option<String>,
        dir: Option<String>,
    ) -> u64 {
        self.manager.add_http(HttpRequest { url, referrer, cookies, user_agent, filename, dir: dir.map(PathBuf::from) })
    }

    /// Torrent : lien magnet, adresse d'un fichier .torrent, ou chemin local.
    pub fn add_torrent(&self, source: String) -> u64 {
        let source = if source.starts_with("magnet:") {
            TorrentSource::Magnet(source)
        } else if source.starts_with("http://") || source.starts_with("https://") {
            TorrentSource::Url(source)
        } else {
            TorrentSource::File(PathBuf::from(source))
        };
        self.manager.add_torrent(source, None)
    }

    pub fn pause(&self, id: u64) {
        self.manager.pause(id);
    }

    pub fn resume(&self, id: u64) {
        self.manager.resume(id);
    }

    pub fn retry(&self, id: u64) {
        self.manager.retry(id);
    }

    /// Annule et retire de la liste ; `delete_files` : supprime aussi les fichiers.
    pub fn cancel(&self, id: u64, delete_files: bool) {
        self.manager.cancel(id, delete_files);
    }

    /// Retire de la liste les téléchargements terminés (les fichiers restent).
    pub fn clear_finished(&self) {
        self.manager.clear_finished();
    }

    pub fn list(&self) -> Vec<DownloadRecord> {
        self.manager
            .list()
            .into_iter()
            .map(|d| DownloadRecord {
                id: d.id,
                torrent: d.kind == Kind::Torrent,
                url: d.url,
                name: d.name,
                path: d.path.to_string_lossy().into_owned(),
                total: d.total,
                received: d.received,
                speed: d.speed,
                status: match d.state {
                    State::Queued => DownloadStatus::Queued,
                    State::Running => DownloadStatus::Running,
                    State::Paused => DownloadStatus::Paused,
                    State::Completed => DownloadStatus::Completed,
                    State::Seeding => DownloadStatus::Seeding,
                    State::Failed(reason) => DownloadStatus::Failed { reason },
                },
                segments: d.segments.len() as u32,
                peers: d.peers,
                uploaded: d.uploaded,
                created_at: d.created_at,
                resumable: d.resumable,
            })
            .collect()
    }

    /// Téléchargements en cours ou en attente.
    pub fn active_count(&self) -> u32 {
        self.manager.active_count() as u32
    }

    /// Arrête proprement (état enregistré, reprise au prochain lancement).
    pub fn shutdown(&self) {
        self.manager.shutdown();
    }
}

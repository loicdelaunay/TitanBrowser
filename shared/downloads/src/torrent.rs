//! Torrents via librqbit, sur un runtime tokio dédié créé à la demande.
//!
//! La persistance propre à librqbit n'est pas utilisée : `downloads.json` garde la
//! source (magnet, URL, fichier) et le dossier ; au redémarrage le torrent est
//! ré-ajouté avec `overwrite = true`, ce qui revérifie et reprend les fichiers existants.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use librqbit::{
    AddTorrent, AddTorrentOptions, DhtSessionConfig, ListenerOptions, ManagedTorrent, Session, SessionOptions,
    TorrentStatsState,
};
use tokio::sync::OnceCell;

use crate::names;
use crate::state::SavedSource;
use crate::{Job, State, lock};

/// Données propres à un torrent.
pub(crate) struct TorrentData {
    pub source: SavedSource,
    pub dir: PathBuf,
    pub handle: Option<Arc<ManagedTorrent>>,
    pub delete_files: bool,
    /// Incrémenté à chaque ajout, pour ignorer les ajouts devenus obsolètes.
    generation: u64,
}

impl TorrentData {
    pub fn new(source: SavedSource, dir: PathBuf) -> Self {
        Self { source, dir, handle: None, delete_files: false, generation: 0 }
    }
}

/// Nom provisoire tant que les métadonnées ne sont pas connues.
pub(crate) fn guess_name(source: &SavedSource) -> String {
    let name = match source {
        SavedSource::Magnet(m) => m
            .split_once('?')
            .map(|(_, q)| q)
            .unwrap_or("")
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .find(|(k, _)| k.eq_ignore_ascii_case("dn"))
            .map(|(_, v)| String::from_utf8_lossy(&names::percent_decode(&v.replace('+', " "))).into_owned()),
        SavedSource::Url(u) => names::name_from_url(u),
        SavedSource::File(p) => p.file_stem().map(|s| s.to_string_lossy().into_owned()),
    };
    names::sanitize(&name.unwrap_or_else(|| "Torrent".to_string()))
}

/// Moteur torrent : runtime tokio + session librqbit (créée au premier ajout).
pub(crate) struct Engine {
    rt: Option<tokio::runtime::Runtime>,
    session: Arc<OnceCell<Arc<Session>>>,
}

async fn get_session(cell: &OnceCell<Arc<Session>>, default_dir: PathBuf) -> Result<Arc<Session>, String> {
    cell.get_or_try_init(|| async move {
        let opts = SessionOptions {
            fastresume: false,
            persistence: None,
            // DHT sans fichier de persistance (profil portable : rien hors du dossier d'état).
            dht: Some(DhtSessionConfig { persistence: None, ..Default::default() }),
            listen: Some(ListenerOptions::default()),
            ..Default::default()
        };
        Session::new_with_opts(default_dir, opts)
            .await
            .map_err(|e| format!("Impossible de démarrer le moteur torrent : {e:#}"))
    })
    .await
    .cloned()
}

impl Engine {
    pub fn new(_state_dir: PathBuf) -> Result<Self, String> {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .worker_threads(2)
            .thread_name("tf-torrent")
            .build()
            .map_err(|e| format!("Impossible de créer le runtime torrent : {e}"))?;
        Ok(Self { rt: Some(rt), session: Arc::new(OnceCell::new()) })
    }

    fn spawn<F: std::future::Future<Output = ()> + Send + 'static>(&self, fut: F) {
        if let Some(rt) = &self.rt {
            rt.spawn(fut);
        }
    }

    /// Ajoute le torrent du job à la session (asynchrone).
    pub fn start(&self, job: Arc<Job>, dirty: Arc<AtomicBool>) {
        let (source, dir, generation) = {
            let mut d = lock(&job.data);
            let Some(t) = d.torrent.as_mut() else { return };
            t.generation += 1;
            t.handle = None;
            (t.source.clone(), t.dir.clone(), t.generation)
        };
        let cell = self.session.clone();
        self.spawn(async move {
            let result: Result<(Arc<Session>, Arc<ManagedTorrent>), String> = async {
                let _ = std::fs::create_dir_all(&dir);
                let session = get_session(&cell, dir.clone()).await?;
                let add = match &source {
                    SavedSource::Magnet(s) | SavedSource::Url(s) => AddTorrent::from_url(s.clone()),
                    SavedSource::File(p) => AddTorrent::from_local_filename(&p.to_string_lossy())
                        .map_err(|e| format!("Impossible de lire le fichier torrent : {e:#}"))?,
                };
                let opts = AddTorrentOptions {
                    output_folder: Some(dir.to_string_lossy().into_owned()),
                    overwrite: true,
                    ..Default::default()
                };
                let resp = session
                    .add_torrent(add, Some(opts))
                    .await
                    .map_err(|e| format!("Impossible d'ajouter le torrent : {e:#}"))?;
                let handle = resp.into_handle().ok_or_else(|| "Le torrent n'a pas pu être ajouté".to_string())?;
                Ok((session, handle))
            }
            .await;

            match result {
                Ok((session, handle)) => {
                    let (removed, delete_files, paused) = {
                        let mut d = lock(&job.data);
                        let current = d.torrent.as_ref().is_some_and(|t| t.generation == generation);
                        if current {
                            if let Some(t) = d.torrent.as_mut() {
                                t.handle = Some(handle.clone());
                            }
                            if let Some(name) = handle.name() {
                                d.name = names::sanitize(&name);
                                d.path = dir.join(&d.name);
                            }
                        }
                        let delete = d.torrent.as_ref().is_some_and(|t| t.delete_files);
                        let paused = matches!(d.state, State::Paused | State::Completed);
                        if current && !d.removed && !paused {
                            d.state = State::Running;
                        }
                        (d.removed || !current, delete, paused)
                    };
                    if removed {
                        let _ = session.delete(handle.id().into(), delete_files).await;
                    } else if paused {
                        let _ = session.pause(&handle).await;
                    } else if handle.is_paused() {
                        let _ = session.unpause(&handle).await;
                    }
                }
                Err(msg) => {
                    let mut d = lock(&job.data);
                    let current = d.torrent.as_ref().is_some_and(|t| t.generation == generation);
                    if current && !d.removed {
                        log::warn!("torrent {} : {msg}", job.id);
                        d.state = State::Failed(msg);
                    }
                }
            }
            dirty.store(true, Ordering::SeqCst);
        });
    }

    fn handle_of(job: &Job) -> Option<Arc<ManagedTorrent>> {
        lock(&job.data).torrent.as_ref().and_then(|t| t.handle.clone())
    }

    pub fn pause(&self, job: &Job) {
        let (Some(handle), Some(session)) = (Self::handle_of(job), self.session.get().cloned()) else { return };
        self.spawn(async move {
            if let Err(e) = session.pause(&handle).await {
                log::debug!("pause du torrent : {e:#}");
            }
        });
    }

    pub fn unpause(&self, job: &Job) {
        let (Some(handle), Some(session)) = (Self::handle_of(job), self.session.get().cloned()) else { return };
        self.spawn(async move {
            if let Err(e) = session.unpause(&handle).await {
                log::debug!("reprise du torrent : {e:#}");
            }
        });
    }

    pub fn remove(&self, job: &Job, delete_files: bool) {
        let (Some(handle), Some(session)) = (Self::handle_of(job), self.session.get().cloned()) else { return };
        self.spawn(async move {
            if let Err(e) = session.delete(handle.id().into(), delete_files).await {
                log::debug!("suppression du torrent : {e:#}");
            }
        });
    }

    /// Arrête la session et le runtime sur un thread dédié, en temps borné.
    pub fn shutdown(mut self, timeout: Duration) {
        let Some(rt) = self.rt.take() else { return };
        let cell = self.session.clone();
        let (tx, rx) = mpsc::channel();
        let spawned = thread::Builder::new().name("tf-torrent-stop".into()).spawn(move || {
            rt.block_on(async {
                if let Some(session) = cell.get() {
                    let _ = tokio::time::timeout(timeout, session.stop()).await;
                }
            });
            rt.shutdown_timeout(Duration::from_millis(300));
            let _ = tx.send(());
        });
        if spawned.is_ok() {
            let _ = rx.recv_timeout(timeout + Duration::from_millis(500));
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown_background();
        }
    }
}

/// Met à jour le job à partir des statistiques librqbit ; `true` si l'état a changé.
pub(crate) fn refresh(job: &Job) -> bool {
    let mut d = lock(&job.data);
    let Some((handle, dir)) = d.torrent.as_ref().and_then(|t| t.handle.clone().map(|h| (h, t.dir.clone()))) else {
        return false;
    };
    let s = handle.stats();
    let before = (d.state.clone(), d.received);
    d.received = s.progress_bytes;
    d.total = (s.total_bytes > 0).then_some(s.total_bytes);
    d.uploaded = Some(s.uploaded_bytes);
    match &s.live {
        Some(live) => {
            d.peers = Some(live.snapshot.peer_stats.live);
            d.speed = live.download_speed.as_bytes();
        }
        None => {
            d.peers = None;
            d.speed = 0;
        }
    }
    if let Some(name) = handle.name() {
        let name = names::sanitize(&name);
        if name != d.name {
            d.path = dir.join(&name);
            d.name = name;
        }
    }
    let active = matches!(d.state, State::Running | State::Queued | State::Seeding);
    let new_state = match (&s.state, &s.error) {
        (TorrentStatsState::Error, err) | (_, err @ Some(_)) => {
            Some(State::Failed(err.clone().unwrap_or_else(|| "Erreur du torrent".to_string())))
        }
        (TorrentStatsState::Live, None) if d.state == State::Paused => None,
        (TorrentStatsState::Live, None) => Some(if s.finished { State::Seeding } else { State::Running }),
        (TorrentStatsState::Paused, None) if active => None,
        (TorrentStatsState::Paused, None) => Some(if s.finished { State::Completed } else { State::Paused }),
        (TorrentStatsState::Initializing { .. }, None) => None,
    };
    if let Some(st) = new_state {
        d.state = st;
    }
    before != (d.state.clone(), d.received)
}

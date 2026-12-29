//! Gestionnaire de téléchargements de TitanFox.
//!
//! - HTTP : segments parallèles (plages HTTP), reprise après pause ou redémarrage,
//!   nouvelles tentatives, file d'attente bornée (`max_concurrent`).
//! - Torrents : librqbit, sur un runtime tokio créé à la demande.
//! - Vidéos et musiques des sites (ordinateur) : yt-dlp et ffmpeg, voir `media.rs`.
//!
//! L'état est enregistré dans `state_dir/downloads.json`.

mod http;
#[cfg(not(target_os = "android"))]
mod media;
mod names;
#[cfg(not(target_os = "android"))]
mod session;
mod state;
#[cfg(not(target_os = "android"))]
mod tools;
mod torrent;

use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub use crate::names::sanitize as safe_file_name;
#[cfg(not(target_os = "android"))]
pub use crate::media::{Compression, MediaRequest, Output, wants_account};
#[cfg(not(target_os = "android"))]
pub use crate::session::{Cookie, Session};
/// Sans objet sur Android.
#[cfg(target_os = "android")]
pub type MediaRequest = serde_json::Value;

use crate::state::{SavedDownload, SavedFile, SavedSource, Segment};

/// Identifiant d'un téléchargement.
pub type DownloadId = u64;

/// Type de téléchargement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Http,
    Torrent,
    /// Vidéo ou musique d'un site, convertie.
    Media,
    /// Écrit par le moteur web lui-même (téléchargement classique).
    Browser,
}

/// Étape sans octets à compter (installation, conversion).
#[derive(Clone, Debug, PartialEq)]
pub struct Stage {
    pub label: String,
    /// De 0 à 1.
    pub fraction: f32,
}

/// Un fichier fabriqué par une page ne se retélécharge pas de l'extérieur.
pub const PAGE_FILE: &str = "Ce fichier est fabriqué par la page : relancez le téléchargement depuis le site.";
const INTERRUPTED: &str = "Interrompu à la fermeture de la page ou de TitanFox : relancez-le depuis le site.";

/// État d'un téléchargement.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum State {
    Queued,
    Running,
    Paused,
    Completed,
    Seeding,
    Failed(String),
}

/// Requête de téléchargement HTTP (en-têtes repris du navigateur).
#[derive(Clone, Debug, Default)]
pub struct HttpRequest {
    pub url: String,
    pub referrer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    /// Nom imposé (prioritaire sur Content-Disposition et l'URL).
    pub filename: Option<String>,
    /// Dossier de destination (sinon le dossier par défaut).
    pub dir: Option<PathBuf>,
}

/// Source d'un torrent.
#[derive(Clone, Debug)]
pub enum TorrentSource {
    Magnet(String),
    Url(String),
    File(PathBuf),
}

/// Vue d'un téléchargement pour l'interface.
#[derive(Clone, Debug)]
pub struct DownloadInfo {
    pub id: DownloadId,
    pub kind: Kind,
    pub url: String,
    pub name: String,
    pub path: PathBuf,
    pub total: Option<u64>,
    pub received: u64,
    /// Octets/s, moyenne glissante sur ~2 s.
    pub speed: u64,
    pub state: State,
    /// (début, fin exclusive, octets reçus du segment).
    pub segments: Vec<(u64, u64, u64)>,
    /// Étape en cours, quand ce n'est pas la réception du fichier.
    pub stage: Option<Stage>,
    pub peers: Option<u32>,
    pub uploaded: Option<u64>,
    /// Horodatage Unix (secondes).
    pub created_at: i64,
    pub resumable: bool,
}

/// Verrouille un mutex en ignorant l'empoisonnement.
pub(crate) fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn now_unix() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Un téléchargement suivi par le gestionnaire.
pub(crate) struct Job {
    pub id: DownloadId,
    pub kind: Kind,
    pub data: Mutex<JobData>,
}

/// Données mutables d'un téléchargement.
pub(crate) struct JobData {
    pub url: String,
    pub name: String,
    /// Chemin final réservé (vide tant que le nom n'est pas connu).
    pub path: PathBuf,
    pub total: Option<u64>,
    pub state: State,
    pub segments: Vec<Segment>,
    pub resumable: bool,
    pub created_at: i64,
    pub request: HttpRequest,
    pub media: Option<MediaRequest>,
    /// Session prêtée par l'utilisateur : en mémoire seulement, jamais enregistrée.
    #[cfg(not(target_os = "android"))]
    pub session: Option<Session>,
    pub stage: Option<Stage>,
    pub torrent: Option<torrent::TorrentData>,
    /// Octets reçus (torrents ; pour HTTP on additionne les segments).
    pub received: u64,
    pub uploaded: Option<u64>,
    pub peers: Option<u32>,
    pub speed: u64,
    samples: VecDeque<(Instant, u64)>,
    /// Drapeau d'arrêt de l'exécution HTTP en cours.
    pub run: Option<Arc<AtomicBool>>,
    /// Threads coordinateurs encore vivants.
    pub workers: u32,
    /// Retiré de la liste (annulé).
    pub removed: bool,
}

impl JobData {
    fn new(url: String, name: String, state: State) -> Self {
        Self {
            url,
            name,
            path: PathBuf::new(),
            total: None,
            state,
            segments: Vec::new(),
            resumable: false,
            created_at: now_unix(),
            request: HttpRequest::default(),
            media: None,
            #[cfg(not(target_os = "android"))]
            session: None,
            stage: None,
            torrent: None,
            received: 0,
            uploaded: None,
            peers: None,
            speed: 0,
            samples: VecDeque::new(),
            run: None,
            workers: 0,
            removed: false,
        }
    }

    pub(crate) fn received_total(&self, kind: Kind) -> u64 {
        match kind {
            Kind::Http => self.segments.iter().map(|s| s.received).sum(),
            Kind::Torrent | Kind::Media | Kind::Browser => self.received,
        }
    }

    fn stop_run(&mut self) {
        if let Some(r) = self.run.take() {
            r.store(true, Ordering::SeqCst);
        }
    }
}

struct Config {
    default_dir: PathBuf,
    max_segments: u8,
    max_concurrent: usize,
}

/// État partagé du gestionnaire.
pub(crate) struct Inner {
    state_dir: PathBuf,
    config: Mutex<Config>,
    jobs: Mutex<Vec<Arc<Job>>>,
    next_id: AtomicU64,
    dirty: Arc<AtomicBool>,
    stopping: AtomicBool,
    sched_lock: Mutex<()>,
    names_lock: Mutex<()>,
    save_lock: Mutex<()>,
    ticker: Mutex<Option<JoinHandle<()>>>,
    engine: Mutex<Option<torrent::Engine>>,
    #[cfg(not(target_os = "android"))]
    tools: tools::Installer,
    #[cfg(not(target_os = "android"))]
    analyses: media::Analyses,
}

/// Gestionnaire de téléchargements (clonable, partageable entre threads).
#[derive(Clone)]
pub struct Manager {
    inner: Arc<Inner>,
}

impl Manager {
    /// Crée le gestionnaire, recharge `state_dir/downloads.json` et relance
    /// les téléchargements qui étaient en cours ou en attente.
    pub fn new(state_dir: PathBuf, default_dir: PathBuf) -> Self {
        let saved = state::load(&state_dir).unwrap_or_default();
        #[cfg(not(target_os = "android"))]
        session::clean(&state_dir);
        let mut jobs = Vec::new();
        let mut max_id = 0;
        for s in saved.downloads {
            max_id = max_id.max(s.id);
            jobs.push(Arc::new(job_from_saved(s)));
        }
        let inner = Arc::new(Inner {
            #[cfg(not(target_os = "android"))]
            tools: tools::Installer::new(&state_dir),
            #[cfg(not(target_os = "android"))]
            analyses: media::Analyses::default(),
            state_dir,
            config: Mutex::new(Config { default_dir, max_segments: 8, max_concurrent: 3 }),
            jobs: Mutex::new(jobs),
            next_id: AtomicU64::new(saved.next_id.max(max_id + 1).max(1)),
            dirty: Arc::new(AtomicBool::new(false)),
            stopping: AtomicBool::new(false),
            sched_lock: Mutex::new(()),
            names_lock: Mutex::new(()),
            save_lock: Mutex::new(()),
            ticker: Mutex::new(None),
            engine: Mutex::new(None),
        });

        // Torrents à reprendre.
        let to_restart: Vec<Arc<Job>> = lock(&inner.jobs)
            .iter()
            .filter(|j| j.kind == Kind::Torrent)
            .filter(|j| matches!(lock(&j.data).state, State::Running | State::Queued | State::Seeding))
            .cloned()
            .collect();
        for job in to_restart {
            inner.start_torrent(&job);
        }

        let weak = Arc::downgrade(&inner);
        let ticker = thread::Builder::new().name("tf-dl-ticker".into()).spawn(move || ticker_loop(weak));
        match ticker {
            Ok(h) => *lock(&inner.ticker) = Some(h),
            Err(e) => log::error!("Impossible de démarrer le thread de suivi des téléchargements : {e}"),
        }
        inner.schedule();
        Manager { inner }
    }

    /// Dossier utilisé quand la requête n'en précise pas.
    pub fn set_default_dir(&self, dir: PathBuf) {
        lock(&self.inner.config).default_dir = dir;
    }

    /// Nombre maximal de segments par téléchargement (borné à 1..=16, défaut 8).
    pub fn set_max_segments(&self, n: u8) {
        lock(&self.inner.config).max_segments = n.clamp(1, 16);
    }

    /// Nombre maximal de téléchargements HTTP simultanés (défaut 3, au moins 1).
    pub fn set_max_concurrent(&self, n: usize) {
        lock(&self.inner.config).max_concurrent = n.max(1);
        self.inner.schedule();
    }

    /// Ajoute un téléchargement HTTP (mis en file d'attente).
    pub fn add_http(&self, request: HttpRequest) -> DownloadId {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let name = request
            .filename
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| names::name_from_url(&request.url))
            .map(|n| names::sanitize(&n))
            .unwrap_or_else(|| names::DEFAULT_NAME.to_string());
        let mut data = JobData::new(request.url.clone(), name, State::Queued);
        data.request = request;
        let job = Arc::new(Job { id, kind: Kind::Http, data: Mutex::new(data) });
        lock(&self.inner.jobs).push(job);
        self.inner.dirty.store(true, Ordering::SeqCst);
        self.inner.schedule();
        id
    }

    /// Téléchargement classique : le moteur web écrit lui-même le fichier au
    /// chemin rendu (réservé ici, ou `target` choisi par l'utilisateur).
    /// Suivi ensuite par [`Self::browser_progress`] et [`Self::browser_ended`].
    pub fn add_browser(&self, url: &str, name: &str, total: Option<u64>, target: Option<PathBuf>) -> std::io::Result<(DownloadId, PathBuf)> {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let name = names::sanitize(name);
        let mut data = JobData::new(url.to_owned(), name.clone(), State::Running);
        data.total = total;
        let job = Arc::new(Job { id, kind: Kind::Browser, data: Mutex::new(data) });
        let path = match target {
            Some(path) => {
                // Remplacement accepté dans la boîte « Enregistrer sous ».
                if path.is_file() {
                    fs::remove_file(&path)?;
                }
                let mut data = lock(&job.data);
                data.name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or(name);
                data.path = path.clone();
                path
            }
            None => {
                let dir = lock(&self.inner.config).default_dir.clone();
                fs::create_dir_all(&dir)?;
                self.inner.reserve_path(&job, &dir, &name)
            }
        };
        lock(&self.inner.jobs).push(job);
        self.inner.save_now();
        Ok((id, path))
    }

    /// Octets reçus par le moteur ; `false` : retiré de la liste, à annuler.
    pub fn browser_progress(&self, id: DownloadId, received: u64, total: Option<u64>) -> bool {
        let Some(job) = self.inner.find(id) else { return false };
        let mut data = lock(&job.data);
        data.received = received;
        data.total = total.or(data.total);
        true
    }

    /// Le moteur a fini, ou renoncé (`error`) : le reste est effacé.
    pub fn browser_ended(&self, id: DownloadId, error: Option<String>) {
        let Some(job) = self.inner.find(id) else { return };
        {
            let mut data = lock(&job.data);
            if data.state != State::Running {
                return;
            }
            match (error, fs::metadata(&data.path)) {
                (None, Ok(file)) => {
                    data.received = file.len();
                    data.total = Some(file.len());
                    data.state = State::Completed;
                }
                (error, _) => {
                    let _ = fs::remove_file(std::mem::take(&mut data.path));
                    data.state = State::Failed(error.unwrap_or_else(|| "Le fichier n'a pas été écrit.".into()));
                }
            }
        }
        self.inner.save_now();
    }

    /// Le moteur (ou sa fenêtre) s'est arrêté pendant le téléchargement.
    pub fn browser_interrupted(&self, id: DownloadId) {
        self.browser_ended(id, Some(INTERRUPTED.into()));
    }

    /// Échec avant même le début, visible dans la liste.
    pub fn add_failed(&self, url: &str, name: &str, reason: &str) -> DownloadId {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let data = JobData::new(url.to_owned(), names::sanitize(name), State::Failed(reason.to_owned()));
        lock(&self.inner.jobs).push(Arc::new(Job { id, kind: Kind::Browser, data: Mutex::new(data) }));
        self.inner.save_now();
        id
    }

    /// Ajoute un torrent (magnet, URL de .torrent ou fichier local).
    pub fn add_torrent(&self, source: TorrentSource, dir: Option<PathBuf>) -> DownloadId {
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let dir = dir.unwrap_or_else(|| lock(&self.inner.config).default_dir.clone());
        let (url, saved) = match source {
            TorrentSource::Magnet(m) => (m.clone(), SavedSource::Magnet(m)),
            TorrentSource::Url(u) => (u.clone(), SavedSource::Url(u)),
            TorrentSource::File(p) => (p.to_string_lossy().into_owned(), SavedSource::File(p)),
        };
        let name = torrent::guess_name(&saved);
        let mut data = JobData::new(url, name, State::Queued);
        data.path = dir.join(&data.name);
        data.resumable = true;
        data.torrent = Some(torrent::TorrentData::new(saved, dir));
        let job = Arc::new(Job { id, kind: Kind::Torrent, data: Mutex::new(data) });
        lock(&self.inner.jobs).push(job.clone());
        self.inner.dirty.store(true, Ordering::SeqCst);
        self.inner.start_torrent(&job);
        id
    }

    /// Les vidéos des sites se téléchargent-elles sur ce système ?
    pub fn media_supported() -> bool {
        #[cfg(not(target_os = "android"))]
        return tools::Installer::supported();
        #[cfg(target_os = "android")]
        false
    }

    /// Outils des vidéos : prêts, octets reçus et attendus de leur installation.
    #[cfg(not(target_os = "android"))]
    pub fn media_status(&self) -> (bool, u64, u64) {
        let (received, total) = self.inner.tools.progress();
        (self.inner.tools.is_ready(), received, total)
    }

    /// Qualités proposées pour une vidéo. Bloquant ; installe les outils la première fois.
    /// `session` : demandées au nom du compte de l'utilisateur, avec son accord.
    /// Un refus qu'un compte peut lever est reconnu par [`wants_account`].
    #[cfg(not(target_os = "android"))]
    pub fn media_info(&self, url: &str, session: Option<&Session>) -> Result<serde_json::Value, String> {
        if !url::Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "http" | "https")) {
            return Err("adresse de vidéo refusée".into());
        }
        media::analyse(&self.inner, url, session)
    }

    /// Ajoute une vidéo ou une musique à convertir. `session` : nécessaire si
    /// la demande la prévoit ([`MediaRequest::session`]), ignorée sinon.
    #[cfg(not(target_os = "android"))]
    pub fn add_media(&self, request: MediaRequest, session: Option<Session>) -> Result<DownloadId, String> {
        request.check()?;
        if request.session && session.is_none() {
            return Err(media::NO_SESSION.into());
        }
        let id = self.inner.next_id.fetch_add(1, Ordering::SeqCst);
        let mut data = JobData::new(request.url.clone(), request.file_name(&request.title), State::Queued);
        data.resumable = true;
        data.session = session.filter(|_| request.session);
        data.media = Some(request);
        lock(&self.inner.jobs).push(Arc::new(Job { id, kind: Kind::Media, data: Mutex::new(data) }));
        self.inner.dirty.store(true, Ordering::SeqCst);
        self.inner.schedule();
        Ok(id)
    }

    /// Met en pause (la progression est conservée).
    pub fn pause(&self, id: DownloadId) {
        let Some(job) = self.inner.find(id).filter(|job| job.kind != Kind::Browser) else { return };
        let mut d = lock(&job.data);
        match (job.kind, &d.state) {
            (_, State::Running | State::Queued) => d.state = State::Paused,
            (Kind::Torrent, State::Seeding) => d.state = State::Completed,
            _ => return,
        }
        d.stop_run();
        drop(d);
        if job.kind == Kind::Torrent
            && let Some(engine) = lock(&self.inner.engine).as_ref() {
                engine.pause(&job);
            }
        self.inner.save_now();
        self.inner.schedule();
    }

    /// Reprend un téléchargement en pause (ou en échec).
    pub fn resume(&self, id: DownloadId) {
        let Some(job) = self.inner.find(id) else { return };
        match job.kind {
            // Seul le site peut le redonner.
            Kind::Browser => {},
            Kind::Http | Kind::Media => {
                let mut d = lock(&job.data);
                if !matches!(d.state, State::Paused | State::Failed(_)) {
                    return;
                }
                d.state = State::Queued;
                drop(d);
                self.inner.dirty.store(true, Ordering::SeqCst);
                self.inner.schedule();
            }
            Kind::Torrent => {
                let d = lock(&job.data);
                if !matches!(d.state, State::Paused | State::Failed(_) | State::Completed) {
                    return;
                }
                let has_handle = d.torrent.as_ref().is_some_and(|t| t.handle.is_some());
                let failed = matches!(d.state, State::Failed(_));
                drop(d);
                if has_handle && !failed {
                    lock(&job.data).state = State::Running;
                    if let Some(engine) = lock(&self.inner.engine).as_ref() {
                        engine.unpause(&job);
                    }
                } else {
                    self.inner.start_torrent(&job);
                }
                self.inner.dirty.store(true, Ordering::SeqCst);
            }
        }
    }

    /// Relance un téléchargement en échec (la progression HTTP est conservée si possible).
    pub fn retry(&self, id: DownloadId) {
        self.resume(id);
    }

    /// Arrête et retire de la liste. Le fichier partiel HTTP est toujours supprimé ;
    /// `delete_files` supprime aussi le fichier terminé (HTTP) ou les données (torrent).
    pub fn cancel(&self, id: DownloadId, delete_files: bool) {
        let job = {
            let mut jobs = lock(&self.inner.jobs);
            let Some(pos) = jobs.iter().position(|j| j.id == id) else { return };
            jobs.remove(pos)
        };
        let mut d = lock(&job.data);
        d.removed = true;
        d.stop_run();
        match job.kind {
            Kind::Http => {
                if !d.path.as_os_str().is_empty() {
                    if d.state == State::Completed {
                        if delete_files {
                            let _ = fs::remove_file(&d.path);
                        }
                    } else if d.workers == 0 {
                        let _ = fs::remove_file(names::part_path(&d.path));
                    }
                }
                drop(d);
            }
            Kind::Browser => {
                // `path` est vide après un échec : rien à effacer.
                if (d.state != State::Completed || delete_files) && !d.path.as_os_str().is_empty() {
                    let _ = fs::remove_file(&d.path);
                }
                drop(d);
            }
            Kind::Media => {
                #[cfg(not(target_os = "android"))]
                {
                    d.session = None;
                }
                if d.state == State::Completed {
                    if delete_files {
                        let _ = fs::remove_file(&d.path);
                    }
                } else if d.workers == 0 {
                    let _ = fs::remove_dir_all(self.inner.state_dir.join("media").join(id.to_string()));
                }
                drop(d);
            }
            Kind::Torrent => {
                if let Some(t) = d.torrent.as_mut() {
                    t.delete_files = delete_files;
                }
                drop(d);
                if let Some(engine) = lock(&self.inner.engine).as_ref() {
                    engine.remove(&job, delete_files);
                }
            }
        }
        self.inner.save_now();
        self.inner.schedule();
    }

    /// Retire de la liste les téléchargements terminés (fichiers conservés).
    pub fn clear_finished(&self) {
        let removed: Vec<Arc<Job>> = {
            let mut jobs = lock(&self.inner.jobs);
            let (done, keep): (Vec<_>, Vec<_>) =
                jobs.drain(..).partition(|j| lock(&j.data).state == State::Completed);
            *jobs = keep;
            done
        };
        if removed.is_empty() {
            return;
        }
        for job in &removed {
            lock(&job.data).removed = true;
            if job.kind == Kind::Torrent
                && let Some(engine) = lock(&self.inner.engine).as_ref() {
                    engine.remove(job, false);
                }
        }
        self.inner.save_now();
    }

    /// Liste des téléchargements, le plus récent d'abord.
    pub fn list(&self) -> Vec<DownloadInfo> {
        let jobs = self.inner.snapshot();
        let mut out: Vec<DownloadInfo> = jobs.iter().map(|j| info(j)).collect();
        out.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));
        out
    }

    /// Nombre de téléchargements en cours ou en attente.
    pub fn active_count(&self) -> usize {
        self.inner
            .snapshot()
            .iter()
            .filter(|j| matches!(lock(&j.data).state, State::Running | State::Queued))
            .count()
    }

    /// Enregistre l'état et arrête tout proprement (bloquant, moins de 3 s).
    /// Les téléchargements en cours reprendront au prochain `new`.
    pub fn shutdown(&self) {
        let inner = &self.inner;
        if inner.stopping.swap(true, Ordering::SeqCst) {
            return;
        }
        let jobs = inner.snapshot();
        for job in &jobs {
            lock(&job.data).stop_run();
        }
        let deadline = Instant::now() + Duration::from_millis(1500);
        let busy = || {
            #[cfg(not(target_os = "android"))]
            if inner.analyses.running() {
                return true;
            }
            jobs.iter().any(|j| lock(&j.data).workers > 0)
        };
        while Instant::now() < deadline && busy() {
            thread::sleep(Duration::from_millis(20));
        }
        let engine = lock(&inner.engine).take();
        if let Some(engine) = engine {
            // Dernière lecture des statistiques avant l'arrêt.
            for job in jobs.iter().filter(|j| j.kind == Kind::Torrent) {
                torrent::refresh(job);
            }
            engine.shutdown(Duration::from_millis(1000));
        }
        inner.save_now();
        if let Some(h) = lock(&inner.ticker).take() {
            let _ = h.join();
        }
    }
}

/// Construit la vue publique d'un téléchargement.
fn info(job: &Job) -> DownloadInfo {
    let d = lock(&job.data);
    let received = d.received_total(job.kind);
    let segments = match job.kind {
        Kind::Http => d
            .segments
            .iter()
            .map(|s| {
                let end = if s.end == u64::MAX { s.start + s.received } else { s.end };
                (s.start, end, s.received)
            })
            .collect(),
        Kind::Torrent | Kind::Media | Kind::Browser => d.total.map(|t| vec![(0, t, received.min(t))]).unwrap_or_default(),
    };
    let speed = if matches!(d.state, State::Running | State::Seeding) { d.speed } else { 0 };
    DownloadInfo {
        id: job.id,
        kind: job.kind,
        url: d.url.clone(),
        name: d.name.clone(),
        path: d.path.clone(),
        total: d.total,
        received,
        speed,
        state: d.state.clone(),
        segments,
        stage: d.stage.clone(),
        peers: d.peers,
        uploaded: d.uploaded,
        created_at: d.created_at,
        resumable: d.resumable,
    }
}

fn job_from_saved(s: SavedDownload) -> Job {
    let mut data = JobData::new(s.url.clone(), s.name, s.state);
    data.path = s.path;
    data.total = s.total;
    data.segments = s.segments;
    data.resumable = s.resumable;
    data.created_at = s.created_at;
    data.received = s.received;
    data.uploaded = s.uploaded;
    data.request = HttpRequest {
        url: s.url,
        referrer: s.referrer,
        cookies: s.cookies,
        user_agent: s.user_agent,
        filename: s.filename,
        dir: s.dir.clone(),
    };
    data.media = s.media;
    if s.kind == Kind::Browser && !matches!(data.state, State::Completed | State::Failed(_)) {
        // Le moteur qui l'écrivait n'est plus là.
        let _ = fs::remove_file(std::mem::take(&mut data.path));
        data.state = State::Failed(INTERRUPTED.into());
    }
    if s.kind != Kind::Torrent && data.state == State::Running {
        data.state = State::Queued;
    }
    if let (Kind::Torrent, Some(src)) = (s.kind, s.torrent_source) {
        let dir = s.dir.unwrap_or_else(|| data.path.parent().map(Path::to_path_buf).unwrap_or_default());
        data.torrent = Some(torrent::TorrentData::new(src, dir));
    }
    Job { id: s.id, kind: s.kind, data: Mutex::new(data) }
}

fn saved_from_job(job: &Job) -> SavedDownload {
    let d = lock(&job.data);
    let (torrent_source, dir) = match &d.torrent {
        Some(t) => (Some(t.source.clone()), Some(t.dir.clone())),
        None => (None, d.request.dir.clone()),
    };
    SavedDownload {
        id: job.id,
        kind: job.kind,
        url: d.url.clone(),
        name: d.name.clone(),
        path: d.path.clone(),
        total: d.total,
        state: d.state.clone(),
        segments: d.segments.clone(),
        created_at: d.created_at,
        resumable: d.resumable,
        referrer: d.request.referrer.clone(),
        cookies: d.request.cookies.clone(),
        user_agent: d.request.user_agent.clone(),
        filename: d.request.filename.clone(),
        dir,
        torrent_source,
        media: d.media.clone(),
        received: d.received,
        uploaded: d.uploaded,
    }
}

/// Boucle de suivi : vitesses, statistiques torrent, file d'attente, sauvegarde.
fn ticker_loop(weak: Weak<Inner>) {
    let mut last_save = Instant::now();
    loop {
        thread::sleep(Duration::from_millis(250));
        let Some(inner) = weak.upgrade() else { break };
        if inner.stopping.load(Ordering::SeqCst) {
            break;
        }
        inner.tick();
        if last_save.elapsed() >= Duration::from_secs(2) && inner.dirty.load(Ordering::SeqCst) {
            inner.save_now();
            last_save = Instant::now();
        }
    }
}

impl Inner {
    fn snapshot(&self) -> Vec<Arc<Job>> {
        lock(&self.jobs).clone()
    }

    fn find(&self, id: DownloadId) -> Option<Arc<Job>> {
        lock(&self.jobs).iter().find(|j| j.id == id).cloned()
    }

    fn tick(self: &Arc<Self>) {
        let now = Instant::now();
        for job in self.snapshot() {
            if job.kind == Kind::Torrent {
                if torrent::refresh(&job) {
                    self.dirty.store(true, Ordering::SeqCst);
                }
                continue;
            }
            let mut d = lock(&job.data);
            if d.state != State::Running {
                d.samples.clear();
                d.speed = 0;
                continue;
            }
            let received = d.received_total(job.kind);
            d.samples.push_back((now, received));
            while d.samples.len() > 2 && now.duration_since(d.samples[0].0) > Duration::from_millis(2000) {
                d.samples.pop_front();
            }
            let (t0, r0) = d.samples[0];
            let dt = now.duration_since(t0).as_secs_f64();
            d.speed = if dt >= 0.2 { (received.saturating_sub(r0) as f64 / dt) as u64 } else { 0 };
        }
        self.schedule();
    }

    /// Démarre les téléchargements HTTP en attente, dans la limite de `max_concurrent`.
    pub(crate) fn schedule(self: &Arc<Self>) {
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        let _guard = lock(&self.sched_lock);
        let (max, max_segments, default_dir) = {
            let c = lock(&self.config);
            (c.max_concurrent, c.max_segments, c.default_dir.clone())
        };
        let jobs: Vec<Arc<Job>> = self.snapshot().into_iter().filter(|j| matches!(j.kind, Kind::Http | Kind::Media)).collect();
        let mut running = jobs.iter().filter(|j| lock(&j.data).state == State::Running).count();
        for job in jobs {
            if running >= max {
                break;
            }
            let stop = Arc::new(AtomicBool::new(false));
            {
                let mut d = lock(&job.data);
                if d.state != State::Queued {
                    continue;
                }
                d.state = State::Running;
                d.run = Some(stop.clone());
                d.workers += 1;
                d.samples.clear();
            }
            running += 1;
            #[cfg(not(target_os = "android"))]
            if job.kind == Kind::Media {
                let ctx = media::Ctx {
                    job: job.clone(),
                    stop,
                    inner: Arc::downgrade(self),
                    default_dir: default_dir.clone(),
                    state_dir: self.state_dir.clone(),
                };
                let spawned = thread::Builder::new().name(format!("tf-media-{}", job.id)).spawn(move || media::run(ctx));
                self.check_spawned(&job, spawned, &mut running);
                continue;
            }
            let ctx = http::Ctx {
                job: job.clone(),
                stop,
                inner: Arc::downgrade(self),
                dirty: self.dirty.clone(),
                max_segments,
                default_dir: default_dir.clone(),
            };
            let spawned = thread::Builder::new().name(format!("tf-dl-{}", job.id)).spawn(move || http::run(ctx));
            self.check_spawned(&job, spawned, &mut running);
        }
    }

    fn check_spawned(&self, job: &Job, spawned: std::io::Result<JoinHandle<()>>, running: &mut usize) {
        if let Err(e) = spawned {
            let mut d = lock(&job.data);
            d.workers = d.workers.saturating_sub(1);
            d.run = None;
            d.state = State::Failed(format!("Impossible de démarrer le téléchargement : {e}"));
            *running -= 1;
        }
        self.dirty.store(true, Ordering::SeqCst);
    }

    /// Réserve un chemin final libre (disque et autres téléchargements) et l'attribue au job.
    pub(crate) fn reserve_path(&self, job: &Job, dir: &Path, name: &str) -> PathBuf {
        let _guard = lock(&self.names_lock);
        let taken: Vec<String> = self
            .snapshot()
            .iter()
            .filter(|j| j.id != job.id)
            .filter_map(|j| {
                let d = lock(&j.data);
                (!d.path.as_os_str().is_empty()).then(|| names::path_key(&d.path))
            })
            .collect();
        let path = names::unique_path(dir, name, &|p| taken.contains(&names::path_key(p)));
        let mut d = lock(&job.data);
        d.name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| name.to_string());
        d.path = path.clone();
        path
    }

    /// Ajoute (ou ré-ajoute) un torrent à la session, en créant le moteur si besoin.
    fn start_torrent(&self, job: &Arc<Job>) {
        let mut engine = lock(&self.engine);
        if engine.is_none() {
            match torrent::Engine::new(self.state_dir.join("torrents")) {
                Ok(e) => *engine = Some(e),
                Err(msg) => {
                    lock(&job.data).state = State::Failed(msg);
                    return;
                }
            }
        }
        lock(&job.data).state = State::Queued;
        if let Some(e) = engine.as_ref() {
            e.start(job.clone(), self.dirty.clone());
        }
    }

    /// Enregistre immédiatement l'état.
    fn save_now(&self) {
        let _guard = lock(&self.save_lock);
        self.dirty.store(false, Ordering::SeqCst);
        let file = SavedFile {
            version: 1,
            next_id: self.next_id.load(Ordering::SeqCst),
            downloads: self.snapshot().iter().map(|j| saved_from_job(j)).collect(),
        };
        if let Err(e) = state::save(&self.state_dir, &file) {
            log::warn!("Impossible d'enregistrer l'état des téléchargements : {e}");
            self.dirty.store(true, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn manager_send_sync_clone() {
        fn check<T: Send + Sync + Clone + 'static>() {}
        check::<super::Manager>();
    }
}

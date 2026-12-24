//! Optimisation réseau : demande au serveur de synchronisation des images et
//! des pages réduites (server/PROTOCOLE.md, § 7).
//!
//! Tout échec se traduit par `None` : le moteur charge alors la ressource en
//! direct. Un serveur en panne est laissé tranquille une minute, et un site
//! qui ne s'y prête pas n'est plus demandé, pour ne pas payer deux attentes.

mod cache;

use std::collections::HashMap;
use std::io::Read;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, Serialize};

pub use cache::Cache;

const CONTENT_TYPE: &str = "application/vnd.titanfox.optimized";
/// Taille d'une réponse, reçue comme décompressée.
const MAX_BYTES: u64 = 64 * 1024 * 1024;
const WORKERS: usize = 10;
/// Demandes en attente au-delà desquelles le direct est plus rapide.
const MAX_QUEUE: usize = 200;
const SERVER_PAUSE: Duration = Duration::from_secs(60);
const SITE_PAUSE: Duration = Duration::from_secs(3600);

/// Serveur et niveau de réduction.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Adresse du serveur, sans barre finale.
    pub server: String,
    pub token: String,
    /// Qualité des images, de 10 à 90.
    pub quality: u8,
    /// Largeur au-delà de laquelle une image est réduite (0 : jamais).
    pub max_width: u32,
    /// Demander aussi les pages (sites sans cookie).
    pub documents: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Image,
    Document,
}

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub url: String,
    pub user_agent: String,
    pub accept_language: String,
    pub referer: Option<String>,
    pub origin: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// Adresse à suivre, pour une page redirigée.
    pub location: Option<String>,
    pub body: Vec<u8>,
}

/// Octets que les sites auraient envoyés, et octets reçus.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Savings {
    pub original: u64,
    pub received: u64,
}

/// Pourquoi l'optimisation est à l'arrêt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    /// Le serveur ne répond pas : nouvel essai dans une minute.
    Unreachable,
    /// Serveur trop ancien.
    Unsupported,
    /// Fonction coupée par l'administrateur.
    Disabled,
    /// Volume du jour atteint.
    Quota,
    /// Compte déconnecté.
    SignedOut,
}

impl Trouble {
    /// Nom stable, compris par les interfaces.
    pub fn name(self) -> &'static str {
        match self {
            Trouble::Unreachable => "unreachable",
            Trouble::Unsupported => "unsupported",
            Trouble::Disabled => "disabled",
            Trouble::Quota => "quota",
            Trouble::SignedOut => "signed_out",
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Body<'a> {
    url: &'a str,
    kind: Kind,
    user_agent: &'a str,
    accept_language: &'a str,
    referer: Option<&'a str>,
    origin: Option<&'a str>,
    quality: u8,
    max_width: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Head {
    status: u16,
    headers: Vec<(String, String)>,
    original_size: u64,
    location: Option<String>,
}

/// Un site qui renvoie au direct : combien de fois de suite, et depuis quand.
struct Refusal {
    count: u32,
    last: Instant,
}

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Queue {
    jobs: Mutex<(Vec<Job>, usize)>,
    ready: Condvar,
}

pub struct Optimizer {
    agent: ureq::Agent,
    cache: Option<Cache>,
    config: RwLock<Option<Arc<Config>>>,
    paused: Mutex<Option<(Instant, Trouble)>>,
    failures: AtomicU64,
    refusals: Mutex<HashMap<(String, Kind), Refusal>>,
    original: AtomicU64,
    received: AtomicU64,
    queue: Arc<Queue>,
}

impl Optimizer {
    /// `cache` : dossier des images déjà reçues. Le moteur ne met pas en cache
    /// ce qu'on lui fournit ; sans lui, chaque visite retéléchargerait tout.
    pub fn new(cache: Option<PathBuf>) -> Arc<Self> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(40)))
            .max_idle_connections_per_host(WORKERS)
            .max_idle_connections(WORKERS)
            .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
            .http_status_as_error(false)
            .build()
            .into();
        Arc::new(Self {
            agent,
            cache: cache.map(Cache::new),
            config: RwLock::default(),
            paused: Mutex::default(),
            failures: AtomicU64::new(0),
            refusals: Mutex::default(),
            original: AtomicU64::new(0),
            received: AtomicU64::new(0),
            queue: Arc::default(),
        })
    }

    /// Active l'optimisation, la change ou la coupe (`None`).
    pub fn configure(&self, config: Option<Config>) {
        let config = config.map(Arc::new);
        let mut current = self.config.write().unwrap();
        if *current != config {
            *current = config;
            *self.paused.lock().unwrap() = None;
            self.failures.store(0, Ordering::Relaxed);
            self.refusals.lock().unwrap().clear();
        }
    }

    pub fn enabled(&self) -> bool {
        self.config.read().unwrap().is_some()
    }

    pub fn trouble(&self) -> Option<Trouble> {
        self.paused.lock().unwrap().filter(|(until, _)| *until > Instant::now()).map(|(_, trouble)| trouble)
    }

    /// Économies depuis le dernier appel.
    pub fn take_savings(&self) -> Savings {
        Savings { original: self.original.swap(0, Ordering::Relaxed), received: self.received.swap(0, Ordering::Relaxed) }
    }

    /// Oublie les images gardées (« Effacer les données de navigation »).
    pub fn clear_cache(&self) {
        if let Some(cache) = &self.cache {
            cache.clear();
        }
    }

    /// Cette ressource vaut-elle d'être demandée au serveur, ou l'a-t-on déjà
    /// gardée ? Réponse immédiate, à poser avant de retenir la requête du moteur.
    pub fn wants(&self, url: &str, kind: Kind) -> bool {
        let Some(config) = self.config.read().unwrap().clone() else { return false };
        self.asks(&config, url, kind) || (kind == Kind::Image && self.kept(&config, url))
    }

    /// Image gardée : utilisable même quand le serveur ne répond plus.
    fn kept(&self, config: &Config, url: &str) -> bool {
        self.cache.as_ref().is_some_and(|cache| cache.contains(&Cache::key(url, config.quality, config.max_width)))
    }

    fn asks(&self, config: &Config, url: &str, kind: Kind) -> bool {
        if (kind == Kind::Document && !config.documents) || self.trouble().is_some() {
            return false;
        }
        let Some(host) = public_host(url) else { return false };
        // Le serveur lui-même, et ses voisins sous le même nom.
        if url::Url::parse(&config.server).ok().and_then(|server| server.host_str().map(str::to_owned)).as_deref() == Some(&host) {
            return false;
        }
        let limit = if kind == Kind::Document { 1 } else { 4 };
        let refusals = self.refusals.lock().unwrap();
        !refusals.get(&(host, kind)).is_some_and(|refusal| refusal.count >= limit && refusal.last.elapsed() < SITE_PAUSE)
    }

    /// Demande au serveur, hors du fil appelant ; `done` reçoit `None` quand
    /// il faut charger en direct.
    pub fn submit(self: &Arc<Self>, kind: Kind, request: Request, done: impl FnOnce(Option<Reply>) + Send + 'static) {
        let this = self.clone();
        let mut done = Some(done);
        let mut state = self.queue.jobs.lock().unwrap();
        if state.0.len() >= MAX_QUEUE {
            drop(state);
            if let Some(done) = done.take() {
                done(None);
            }
            return;
        }
        let Some(done) = done.take() else { return };
        state.0.push(Box::new(move || done(this.fetch(kind, &request))));
        if state.1 < WORKERS {
            state.1 += 1;
            let queue = self.queue.clone();
            std::thread::Builder::new().name("optimisation".into()).spawn(move || work(&queue)).ok();
        }
        drop(state);
        self.queue.ready.notify_one();
    }

    /// Demande au serveur et attend sa réponse.
    pub fn fetch(&self, kind: Kind, request: &Request) -> Option<Reply> {
        let config = self.config.read().unwrap().clone()?;
        let key = (kind == Kind::Image).then(|| Cache::key(&request.url, config.quality, config.max_width));
        if let Some((cache, key)) = self.cache.as_ref().zip(key.as_ref())
            && let Some(reply) = cache.get(key).and_then(|frame| parse(&frame).ok()).map(|(reply, _)| reply)
        {
            return Some(reply);
        }
        if !self.asks(&config, &request.url, kind) {
            return None;
        }
        let frame = match self.ask(&config, kind, request) {
            Ok(Answer::Frame(frame)) => frame,
            Ok(Answer::Direct) => {
                self.refused(&request.url, kind);
                return None;
            }
            Ok(Answer::Stop(trouble)) => {
                let pause = if trouble == Trouble::Quota { SITE_PAUSE } else { SERVER_PAUSE * 10 };
                log::warn!("optimisation réseau suspendue : {trouble:?}");
                *self.paused.lock().unwrap() = Some((Instant::now() + pause, trouble));
                return None;
            }
            Err(error) => {
                log::debug!("optimisation réseau : {error:#}");
                // Une coupure isolée ne condamne pas le serveur.
                if self.failures.fetch_add(1, Ordering::Relaxed) >= 2 {
                    *self.paused.lock().unwrap() = Some((Instant::now() + SERVER_PAUSE, Trouble::Unreachable));
                    self.failures.store(0, Ordering::Relaxed);
                }
                return None;
            }
        };
        self.failures.store(0, Ordering::Relaxed);
        let (reply, original) = parse(&frame).inspect_err(|error| log::warn!("réponse optimisée illisible : {error:#}")).ok()?;
        self.original.fetch_add(original, Ordering::Relaxed);
        self.received.fetch_add(frame.len() as u64, Ordering::Relaxed);
        if let Some(host) = public_host(&request.url) {
            self.refusals.lock().unwrap().remove(&(host, kind));
        }
        if let Some((cache, key)) = self.cache.as_ref().zip(key) {
            cache.put(&key, &frame, &reply.headers);
        }
        Some(reply)
    }

    fn refused(&self, url: &str, kind: Kind) {
        let Some(host) = public_host(url) else { return };
        let mut refusals = self.refusals.lock().unwrap();
        if refusals.len() > 2000 {
            refusals.clear();
        }
        let refusal = refusals.entry((host, kind)).or_insert(Refusal { count: 0, last: Instant::now() });
        refusal.count += 1;
        refusal.last = Instant::now();
    }

    fn ask(&self, config: &Config, kind: Kind, request: &Request) -> Result<Answer> {
        let mut response = self
            .agent
            .post(format!("{}/api/v1/optimize", config.server))
            .header("Authorization", format!("Bearer {}", config.token))
            .send_json(Body {
                url: &request.url,
                kind,
                user_agent: &request.user_agent,
                accept_language: &request.accept_language,
                referer: request.referer.as_deref(),
                origin: request.origin.as_deref(),
                quality: config.quality,
                max_width: config.max_width,
            })?;
        Ok(match response.status().as_u16() {
            200 => {
                let typed = response.headers().get("content-type").is_some_and(|value| value.as_bytes().starts_with(CONTENT_TYPE.as_bytes()));
                // Portail d'un hôtel ou d'un train : il répond à la place du serveur.
                ensure!(typed, "réponse inattendue, sans doute d'un portail de connexion");
                Answer::Frame(response.body_mut().with_config().limit(MAX_BYTES).read_to_vec()?)
            }
            204 | 400 => Answer::Direct,
            401 => Answer::Stop(Trouble::SignedOut),
            403 => Answer::Stop(Trouble::Disabled),
            404 | 405 => Answer::Stop(Trouble::Unsupported),
            429 => Answer::Stop(Trouble::Quota),
            status => anyhow::bail!("erreur {status} du serveur"),
        })
    }
}

enum Answer {
    Frame(Vec<u8>),
    Direct,
    Stop(Trouble),
}

/// Fil de travail : s'arrête après trente secondes sans rien à faire.
/// La demande la plus récente passe d'abord : c'est celle de la page affichée.
fn work(queue: &Queue) {
    let mut state = queue.jobs.lock().unwrap();
    loop {
        if let Some(job) = state.0.pop() {
            drop(state);
            job();
            state = queue.jobs.lock().unwrap();
            continue;
        }
        let (next, timeout) = queue.ready.wait_timeout(state, Duration::from_secs(30)).unwrap();
        state = next;
        if timeout.timed_out() && state.0.is_empty() {
            state.1 -= 1;
            return;
        }
    }
}

/// Lit une réponse du serveur ; rend aussi la taille d'origine.
fn parse(wire: &[u8]) -> Result<(Reply, u64)> {
    let (flag, rest) = wire.split_first().context("réponse vide")?;
    let mut frame = Vec::new();
    match flag {
        0 => frame.extend_from_slice(rest),
        1 => {
            brotli_decompressor::Decompressor::new(rest, 64 * 1024).take(MAX_BYTES + 1).read_to_end(&mut frame)?;
            ensure!(frame.len() as u64 <= MAX_BYTES, "réponse trop grosse");
        }
        _ => anyhow::bail!("format inconnu"),
    }
    let (length, rest) = frame.split_first_chunk::<4>().context("réponse tronquée")?;
    let length = u32::from_be_bytes(*length) as usize;
    ensure!(length <= rest.len(), "réponse tronquée");
    let (head, body) = rest.split_at(length);
    let head: Head = serde_json::from_slice(head)?;
    ensure!(head.status == 200 || (300..400).contains(&head.status) && head.location.is_some(), "état inattendu");
    // Un retour à la ligne dans un en-tête en ajouterait un autre.
    let headers = head.headers.into_iter().filter(|(name, value)| !name.is_empty() && !format!("{name}{value}").contains(['\r', '\n', '\0'])).collect();
    Ok((Reply { status: head.status, headers, location: head.location, body: body.to_vec() }, head.original_size))
}

/// Hôte d'une adresse web publique. Rien du réseau local n'est demandé au
/// serveur : il n'y a pas accès, et n'a pas à en connaître les adresses.
fn public_host(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let public = match url.host()? {
        url::Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            name.contains('.') && ![".local", ".lan", ".home", ".internal", ".localhost", ".home.arpa"].iter().any(|suffix| name.ends_with(suffix))
        }
        url::Host::Ipv4(ip) => is_public(IpAddr::V4(ip)),
        url::Host::Ipv6(ip) => is_public(ip.to_ipv4_mapped().map_or(IpAddr::V6(ip), IpAddr::V4)),
    };
    public.then(|| url.host_str().unwrap_or_default().to_owned())
}

fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            !(ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified() || a >= 224 || (a == 100 && (64..128).contains(&b)))
        }
        IpAddr::V6(ip) => ip.segments()[0] & 0xE000 == 0x2000,
    }
}

#[cfg(test)]
mod tests;

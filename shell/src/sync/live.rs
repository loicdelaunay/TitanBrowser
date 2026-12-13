//! Connexion temps réel au serveur (WebSocket, server/PROTOCOLE.md § 5) : un
//! fil dédié la garde ouverte, se reconnecte après une coupure et transmet
//! les signaux du serveur à l'interface.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use futures::channel::mpsc::UnboundedSender;
use serde::Deserialize;
use tungstenite::client::IntoClientRequest;
use tungstenite::{Message, WebSocket};

/// Ce que le serveur signale.
#[derive(Clone, Debug, PartialEq)]
pub enum LiveEvent {
    /// Connecté : révision actuelle du compte.
    Connected(i64),
    /// Un appareil (peut-être celui-ci) a écrit : de quoi relire.
    Changed { revision: i64, device: Option<String> },
    /// Cet appareil a été déconnecté (depuis un autre appareil ou par l'administrateur).
    SignedOut,
    /// Connexion perdue ; nouvelle tentative prévue.
    Disconnected(String),
}

#[derive(Deserialize)]
struct Wire {
    #[serde(rename = "type")]
    kind: String,
    revision: Option<i64>,
    device: Option<String>,
}

/// Fil de la connexion temps réel ; arrêté quand il est lâché.
pub struct Live {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Live {
    pub fn start(url: String, token: String, events: UnboundedSender<LiveEvent>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("titanfox-sync-live".into())
            .spawn(move || run(&url, &token, &events, &flag))
            .ok();
        Self { stop, thread }
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Le fil vérifie le drapeau chaque seconde ; inutile de l'attendre.
        drop(self.thread.take());
    }
}

/// Attentes successives entre deux tentatives de connexion.
const BACKOFF: [u64; 6] = [1, 3, 10, 30, 60, 120];

fn run(url: &str, token: &str, events: &UnboundedSender<LiveEvent>, stop: &AtomicBool) {
    let mut failures = 0usize;
    while !stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        let reason = match connect(url, token) {
            Ok(mut socket) => match listen(&mut socket, events, stop) {
                Ok(Ending::SignedOut) => {
                    let _ = events.unbounded_send(LiveEvent::SignedOut);
                    return;
                },
                Ok(Ending::Stopped) => return,
                Err(error) => error.to_string(),
            },
            Err(error) => format!("{error:#}"),
        };
        if stop.load(Ordering::Relaxed) || events.unbounded_send(LiveEvent::Disconnected(reason)).is_err() {
            return;
        }
        // Une connexion restée ouverte un moment repart du premier délai.
        failures = if started.elapsed() > Duration::from_secs(60) { 0 } else { failures + 1 };
        let wait = Duration::from_secs(BACKOFF[failures.min(BACKOFF.len() - 1)]);
        let until = Instant::now() + wait;
        while Instant::now() < until {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

enum Ending {
    SignedOut,
    Stopped,
}

fn listen(socket: &mut WebSocket<Stream>, events: &UnboundedSender<LiveEvent>, stop: &AtomicBool) -> Result<Ending> {
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = socket.close(None);
            let _ = socket.flush();
            return Ok(Ending::Stopped);
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                let Ok(message) = serde_json::from_str::<Wire>(text.as_str()) else { continue };
                let event = match message.kind.as_str() {
                    "hello" => LiveEvent::Connected(message.revision.unwrap_or(0)),
                    "changed" => LiveEvent::Changed { revision: message.revision.unwrap_or(0), device: message.device },
                    "signedOut" => return Ok(Ending::SignedOut),
                    _ => continue,
                };
                if events.unbounded_send(event).is_err() {
                    return Ok(Ending::Stopped);
                }
            },
            Ok(Message::Close(_)) => return Err(anyhow!("connexion fermée par le serveur")),
            Ok(_) => {},
            // Délai de lecture écoulé : l'occasion de vérifier l'arrêt et
            // d'envoyer les réponses aux pings en attente.
            Err(tungstenite::Error::Io(error)) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                let _ = socket.flush();
            },
            Err(error) => return Err(error.into()),
        }
    }
}

fn connect(url: &str, token: &str) -> Result<WebSocket<Stream>> {
    let parsed = url::Url::parse(url)?;
    let host = parsed.host_str().context("adresse sans hôte")?.to_owned();
    let secure = parsed.scheme() == "wss";
    let port = parsed.port().unwrap_or(if secure { 443 } else { 80 });
    let address = (host.as_str(), port)
        .to_socket_addrs()?
        .next()
        .with_context(|| format!("{host} introuvable"))?;
    let tcp = TcpStream::connect_timeout(&address, Duration::from_secs(10))?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
    let stream = if secure {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let provider = Arc::new(rustls::crypto::aws_lc_rs::default_provider());
        let config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let name = rustls::pki_types::ServerName::try_from(host.clone()).context("nom de serveur invalide")?;
        let connection = rustls::ClientConnection::new(Arc::new(config), name)?;
        Stream::Tls(Box::new(rustls::StreamOwned::new(connection, tcp)))
    } else {
        Stream::Plain(tcp)
    };
    let mut request = url.into_client_request()?;
    request.headers_mut().insert("Authorization", format!("Bearer {token}").parse()?);
    let (socket, _) = tungstenite::client::client(request, stream).map_err(|error| match error {
        tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response)) if response.status() == 401 => {
            anyhow!("connexion refusée par le serveur (appareil déconnecté ?)")
        },
        other => anyhow!("connexion temps réel impossible : {other}"),
    })?;
    // Lecture courte : le fil reste à l'écoute de son arrêt.
    socket.get_ref().tcp().set_read_timeout(Some(Duration::from_secs(1)))?;
    Ok(socket)
}

/// Flux TCP, chiffré ou non.
enum Stream {
    Plain(TcpStream),
    Tls(Box<rustls::StreamOwned<rustls::ClientConnection, TcpStream>>),
}

impl Stream {
    fn tcp(&self) -> &TcpStream {
        match self {
            Self::Plain(tcp) => tcp,
            Self::Tls(tls) => tls.get_ref(),
        }
    }
}

impl Read for Stream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.read(buf),
            Self::Tls(tls) => tls.read(buf),
        }
    }
}

impl Write for Stream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(tcp) => tcp.write(buf),
            Self::Tls(tls) => tls.write(buf),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(tcp) => tcp.flush(),
            Self::Tls(tls) => tls.flush(),
        }
    }
}

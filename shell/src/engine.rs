//! Lancement du processus moteur et échange de messages avec lui.

use std::fs::{self, File};
use std::hash::{BuildHasher, Hasher};
use std::io::{BufReader, BufWriter};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use titanfox_ipc::{
    ENV_CACHE_SIZE_MB, ENV_DATABASE, ENV_DEVTOOLS_PORT, ENV_PARENT_WINDOW, ENV_PORT,
    ENV_PROFILE_DIR, ENV_TOKEN, EngineMsg, ShellMsg, read_msg, write_msg,
};

use crate::profile::Profile;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(60);
/// Le moteur écrit son cache HTTP dans la base avant de s'arrêter.
const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

/// Ce que le moteur signale au shell.
#[derive(Debug)]
pub enum EngineEvent {
    Msg(EngineMsg),
    /// Le moteur s'est arrêté ou n'a pas pu démarrer.
    Exited(String),
}

/// Le moteur des pages : un processus à part (Servo, WebView2), ou WebKit
/// dans la fenêtre même (macOS). Le détruire arrête le moteur.
pub struct Engine {
    inner: Inner,
}

enum Inner {
    Process { child: Arc<Mutex<Child>>, outgoing: Sender<ShellMsg> },
    #[cfg(target_os = "macos")]
    WebKit(crate::webkit::WebKitEngine),
}

impl Engine {
    /// Lance le moteur ; `parent_window` est l'identifiant natif de la fenêtre
    /// dans laquelle il affichera les pages.
    pub fn spawn(
        parent_window: isize,
        executable: &Path,
        profile: &Profile,
        cache_size_mb: u64,
        // Un journal par fenêtre : chaque application web a son moteur.
        log_name: &str,
        // Port du serveur de débogage distant (outils de Firefox), s'il est demandé.
        devtools_port: Option<u16>,
        // Variables propres au moteur choisi (GPU, extensions).
        extra_env: Vec<(&'static str, String)>,
    ) -> Result<(Self, UnboundedReceiver<EngineEvent>)> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).context("ouverture du port local")?;
        let port = listener.local_addr()?.port();
        let token = random_token();

        let log_dir = profile.logs_dir();
        fs::create_dir_all(&log_dir).ok();
        let stderr = File::create(log_dir.join(log_name))
            .map(Stdio::from)
            .unwrap_or_else(|_| Stdio::null());

        let mut command = Command::new(executable);
        command
            .env(ENV_PORT, port.to_string())
            .env(ENV_TOKEN, &token)
            .env(ENV_PARENT_WINDOW, parent_window.to_string())
            .env(ENV_PROFILE_DIR, &profile.data_dir)
            .env(ENV_DATABASE, &profile.database)
            .env(ENV_CACHE_SIZE_MB, cache_size_mb.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(stderr);
        match devtools_port {
            Some(port) => command.env(ENV_DEVTOOLS_PORT, port.to_string()),
            None => command.env_remove(ENV_DEVTOOLS_PORT),
        };
        command.envs(extra_env);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // CREATE_NO_WINDOW : pas de console pour le moteur.
            command.creation_flags(0x0800_0000);
        }
        let child = command
            .spawn()
            .with_context(|| format!("lancement de {}", executable.display()))?;
        let child = Arc::new(Mutex::new(child));

        let (events_tx, events_rx) = unbounded();
        let (outgoing_tx, outgoing_rx) = mpsc::channel();
        {
            let child = child.clone();
            thread::Builder::new().name("titanfox-engine-ipc".into()).spawn(move || {
                let exited = || {
                    let status = child.lock().ok()?.try_wait().ok()??;
                    Some(status.to_string())
                };
                let reason = match connect(&listener, &token, exited) {
                    Ok(reader) => serve(reader, outgoing_rx, &events_tx),
                    Err(error) => format!("{error:#}"),
                };
                let _ = events_tx.unbounded_send(EngineEvent::Exited(reason));
            })?;
        }

        Ok((Self { inner: Inner::Process { child, outgoing: outgoing_tx } }, events_rx))
    }

    /// Moteur WebKit (macOS), dans la fenêtre `window` de TitanFox ; les
    /// listes du bloqueur sont gardées dans la base du profil, les
    /// extensions (`extensions`) lues dans son dossier.
    #[cfg(target_os = "macos")]
    pub fn webkit(
        window: &gpui::Window,
        private: bool,
        profile: &Profile,
        extensions: bool,
        relay: Option<u16>,
    ) -> Result<(Self, UnboundedReceiver<EngineEvent>)> {
        use raw_window_handle::HasWindowHandle;
        let handle = HasWindowHandle::window_handle(window)
            .map_err(|error| anyhow::anyhow!("fenêtre native indisponible : {error}"))?
            .as_raw();
        let (events_tx, events_rx) = unbounded();
        let emit: crate::webkit::Emit = std::sync::Arc::new(move |msg| {
            let _ = events_tx.unbounded_send(EngineEvent::Msg(msg));
        });
        let engine = crate::webkit::WebKitEngine::new(
            handle,
            private,
            Some(profile.database.clone()),
            extensions.then(|| profile.data_dir.clone()),
            relay,
            emit,
        )?;
        Ok((Self { inner: Inner::WebKit(engine) }, events_rx))
    }

    /// Pages WebKit créées depuis le dernier appel, confiées à GPUI pour que
    /// le shell les affiche (macOS ; aucune avec les autres moteurs).
    #[cfg(target_os = "macos")]
    pub fn adopt_native_pages(
        &self,
        window: &mut gpui::Window,
        cx: &mut gpui::App,
    ) -> Vec<(titanfox_ipc::TabId, gpui::NativeView)> {
        match &self.inner {
            Inner::WebKit(engine) => engine.adopt_pages(window, cx),
            Inner::Process { .. } => Vec::new(),
        }
    }

    /// Les messages envoyés avant la connexion du moteur sont mis en attente.
    pub fn send(&self, msg: ShellMsg) {
        match &self.inner {
            Inner::Process { outgoing, .. } => {
                let _ = outgoing.send(msg);
            },
            #[cfg(target_os = "macos")]
            Inner::WebKit(engine) => engine.handle(msg),
        }
    }
}

impl Drop for Engine {
    /// Le moteur reçoit l'ordre de s'arrêter ; l'attente (et l'arrêt forcé
    /// s'il traîne) se fait hors de l'interface, qui ne se fige pas pendant
    /// qu'il range son cache.
    fn drop(&mut self) {
        #[allow(irrefutable_let_patterns)]
        let Inner::Process { child, .. } = &self.inner else { return };
        let child = child.clone();
        self.send(ShellMsg::Shutdown);
        let _ = thread::Builder::new().name("titanfox-engine-stop".into()).spawn(move || {
            let Ok(mut child) = child.lock() else { return };
            let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
            loop {
                match child.try_wait() {
                    Ok(Some(_)) | Err(_) => return,
                    Ok(None) if Instant::now() >= deadline => break,
                    Ok(None) => thread::sleep(Duration::from_millis(20)),
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        });
    }
}

/// Le moteur Servo est installé à côté du shell.
pub fn engine_executable() -> Result<PathBuf> {
    sibling_executable("titanfox-engine")
}

/// Le moteur basé sur le WebView du système, installé à côté du shell.
pub fn webview_executable() -> Result<PathBuf> {
    sibling_executable("titanfox-webview")
}

fn sibling_executable(stem: &str) -> Result<PathBuf> {
    let name = format!("{stem}{}", std::env::consts::EXE_SUFFIX);
    let directory = std::env::current_exe()?
        .parent()
        .map(Path::to_path_buf)
        .context("dossier de l'exécutable introuvable")?;
    let path = directory.join(&name);
    if !path.is_file() {
        bail!("{name} est introuvable dans {}", directory.display());
    }
    Ok(path)
}

/// Jeton imprévisible, tiré des clés aléatoires que la bibliothèque standard
/// demande au système pour ses tables de hachage.
pub(crate) fn random_token() -> String {
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

/// Attend la connexion du moteur et vérifie son jeton. Une connexion qui ne
/// présente pas le bon jeton est fermée et l'attente continue.
/// `exited` renvoie le code de sortie du moteur s'il s'est déjà arrêté.
///
/// Renvoie le lecteur qui a lu le message de bienvenue : son tampon peut
/// déjà contenir les messages suivants.
fn connect(listener: &TcpListener, token: &str, exited: impl Fn() -> Option<String>) -> Result<BufReader<TcpStream>> {
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + CONNECT_TIMEOUT;
    loop {
        match listener.accept() {
            Ok((stream, peer)) if peer.ip().is_loopback() => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(Duration::from_secs(5)))?;
                let mut reader = BufReader::new(stream);
                let hello = read_msg::<_, EngineMsg>(&mut reader);
                if matches!(&hello, Ok(Some(EngineMsg::Hello { token: t, .. })) if t == token) {
                    reader.get_ref().set_read_timeout(None)?;
                    reader.get_ref().set_nodelay(true).ok();
                    return Ok(reader);
                }
                log::warn!("connexion locale refusée : jeton absent ou incorrect");
            },
            Ok(_) => {},
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {},
            Err(error) => return Err(error).context("attente du moteur"),
        }
        if let Some(status) = exited() {
            bail!("le moteur s'est arrêté au démarrage ({status})");
        }
        if Instant::now() >= deadline {
            bail!("le moteur ne s'est pas connecté");
        }
        thread::sleep(Duration::from_millis(15));
    }
}

/// Relaie les messages dans les deux sens jusqu'à la fermeture de la
/// connexion. Renvoie la raison de l'arrêt.
fn serve(
    mut reader: BufReader<TcpStream>,
    outgoing: Receiver<ShellMsg>,
    events: &UnboundedSender<EngineEvent>,
) -> String {
    match reader.get_ref().try_clone() {
        Ok(write_half) => {
            let spawned = thread::Builder::new().name("titanfox-engine-out".into()).spawn(move || {
                let mut writer = BufWriter::new(write_half);
                for msg in outgoing {
                    let last = matches!(msg, ShellMsg::Shutdown);
                    match write_msg(&mut writer, &msg) {
                        // Un message mal formé est perdu, pas tous les suivants.
                        Err(error) if error.kind() == std::io::ErrorKind::InvalidInput => log::error!("message au moteur : {error}"),
                        Err(_) => break,
                        Ok(()) if last => break,
                        Ok(()) => {},
                    }
                }
            });
            if let Err(error) = spawned {
                return format!("thread d'envoi : {error}");
            }
        },
        Err(error) => return format!("connexion au moteur : {error}"),
    }

    loop {
        match read_msg::<_, EngineMsg>(&mut reader) {
            Ok(Some(msg)) => {
                if events.unbounded_send(EngineEvent::Msg(msg)).is_err() {
                    return "shell fermé".into();
                }
            },
            Ok(None) => return "le moteur a fermé la connexion".into(),
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                log::warn!("message du moteur illisible, ignoré : {error}");
            },
            Err(error) => return format!("connexion au moteur perdue : {error}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le moteur annonce souvent qu'il est prêt dans le même paquet que son
    /// message de bienvenue : perdu, l'interface l'attendait indéfiniment.
    #[test]
    fn messages_sent_with_the_greeting_are_not_lost() {
        use std::io::Write;
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let mut packet = Vec::new();
        write_msg(&mut packet, &EngineMsg::Hello { token: "jeton".into(), pid: 1 }).unwrap();
        write_msg(&mut packet, &EngineMsg::Ready { gpu: String::new(), engine: "essai".into(), native_ui: true }).unwrap();
        let mut client = TcpStream::connect(address).unwrap();
        client.write_all(&packet).unwrap();
        drop(client);

        let connection = connect(&listener, "jeton", || None).unwrap();
        let (events, mut received) = unbounded();
        let (_outgoing, orders) = mpsc::channel();
        serve(connection, orders, &events);
        assert!(matches!(received.try_recv(), Ok(EngineEvent::Msg(EngineMsg::Ready { .. }))));
    }

    #[test]
    fn tokens_are_long_and_differ() {
        let (a, b) = (random_token(), random_token());
        assert_eq!(a.len(), 32);
        assert_ne!(a, b);
    }

    /// Un faux moteur : se connecte, se présente, puis répond à un message.
    #[test]
    fn handshake_then_messages_both_ways() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();

        let fake_engine = thread::spawn(move || {
            // Première connexion avec un mauvais jeton : elle doit être refusée.
            let mut bad = TcpStream::connect(("127.0.0.1", port)).unwrap();
            write_msg(&mut bad, &EngineMsg::Hello { token: "faux".into(), pid: 1 }).unwrap();

            let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let mut writer = stream.try_clone().unwrap();
            write_msg(&mut writer, &EngineMsg::Hello { token: "secret".into(), pid: 2 }).unwrap();
            let mut reader = BufReader::new(stream);
            let msg: ShellMsg = read_msg(&mut reader).unwrap().unwrap();
            assert_eq!(msg, ShellMsg::FocusContent);
            write_msg(&mut writer, &EngineMsg::ContentFocused).unwrap();
        });

        // Aucun processus réel : un processus enfant lancé pendant que d'autres
        // tests acceptent des connexions pourrait hériter de leurs sockets.
        let stream = connect(&listener, "secret", || None).unwrap();
        let (events_tx, mut events_rx) = unbounded();
        let (outgoing_tx, outgoing_rx) = mpsc::channel();
        outgoing_tx.send(ShellMsg::FocusContent).unwrap();
        let reason = serve(stream, outgoing_rx, &events_tx);
        fake_engine.join().unwrap();

        assert!(matches!(
            events_rx.try_recv(),
            Ok(EngineEvent::Msg(EngineMsg::ContentFocused))
        ));
        assert!(reason.contains("fermé") || reason.contains("perdue"), "{reason}");
    }

    #[test]
    fn a_dead_engine_stops_the_wait() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let error = connect(&listener, "secret", || Some("code 1".into())).unwrap_err();
        assert!(format!("{error:#}").contains("code 1"));
    }
}

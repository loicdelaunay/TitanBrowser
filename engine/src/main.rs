//! Processus moteur de TitanFox.
//!
//! Lancé par le shell (`titanfox.exe`), il héberge Servo dans une fenêtre
//! enfant de la fenêtre du shell et obéit aux messages décrits dans
//! `titanfox-ipc`. Il vit dans un processus séparé parce que Servo et GPUI ne
//! peuvent pas être liés dans le même exécutable (versions d'ICU4X
//! incompatibles) ; au passage, un plantage du moteur ne ferme pas la fenêtre.

mod app;
mod blocker;
mod input;
mod ipc;
mod platform;

use std::net::TcpStream;
use std::path::PathBuf;
use std::process::ExitCode;

use titanfox_ipc::{
    ENV_CACHE_SIZE_MB, ENV_DATABASE, ENV_PARENT_WINDOW, ENV_PORT, ENV_PROFILE_DIR, ENV_TOKEN,
    EngineMsg, ShellMsg,
};
use winit::event_loop::EventLoop;

/// Événements postés dans la boucle winit depuis d'autres threads.
pub enum UserEvent {
    /// Servo a du travail : il faut appeler `spin_event_loop`.
    Wake,
    Shell(ShellMsg),
    /// La connexion avec le shell est fermée.
    ShellGone,
    AdblockReady { engine: Box<adblock::Engine>, rules: u32, generation: u64 },
}

impl std::fmt::Debug for UserEvent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Wake => f.write_str("Wake"),
            Self::Shell(msg) => write!(f, "Shell({msg:?})"),
            Self::ShellGone => f.write_str("ShellGone"),
            Self::AdblockReady { rules, generation, .. } => {
                write!(f, "AdblockReady {{ rules: {rules}, generation: {generation} }}")
            },
        }
    }
}

pub struct Config {
    port: u16,
    token: String,
    /// Identifiant natif de la fenêtre du shell (HWND sous Windows).
    parent_window: isize,
    profile_dir: PathBuf,
    /// Base partagée avec le shell ; absente, le cache HTTP reste en mémoire.
    database: Option<PathBuf>,
    cache_size_mb: u64,
}

impl Config {
    fn from_env() -> Result<Self, String> {
        let var = |name: &str| std::env::var(name).map_err(|_| format!("variable {name} absente"));
        Ok(Self {
            port: var(ENV_PORT)?.parse().map_err(|_| format!("{ENV_PORT} invalide"))?,
            token: var(ENV_TOKEN)?,
            parent_window: var(ENV_PARENT_WINDOW)?
                .parse()
                .map_err(|_| format!("{ENV_PARENT_WINDOW} invalide"))?,
            profile_dir: PathBuf::from(var(ENV_PROFILE_DIR)?),
            database: std::env::var_os(ENV_DATABASE).filter(|v| !v.is_empty()).map(PathBuf::from),
            cache_size_mb: std::env::var(ENV_CACHE_SIZE_MB)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(100),
        })
    }
}

fn run() -> Result<(), String> {
    let config = Config::from_env()
        .map_err(|e| format!("{e}. Ce programme est lancé par titanfox, pas directement."))?;

    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .map_err(|_| "fournisseur TLS déjà installé".to_string())?;

    let stream = TcpStream::connect(("127.0.0.1", config.port))
        .map_err(|e| format!("connexion au shell impossible : {e}"))?;
    let _ = stream.set_nodelay(true);
    let outbox = ipc::Outbox::new(stream.try_clone().map_err(|e| e.to_string())?);
    outbox.send(&EngineMsg::Hello { token: config.token.clone(), pid: std::process::id() });

    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .map_err(|e| format!("boucle d'événements : {e}"))?;
    ipc::spawn_reader(stream, event_loop.create_proxy()).map_err(|e| e.to_string())?;

    let mut app = app::App::new(config, event_loop.create_proxy(), outbox);
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    app.into_result()
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("titanfox-engine : {error}");
            ExitCode::FAILURE
        },
    }
}

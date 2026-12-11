//! Côté moteur de la connexion avec le shell.

use std::cell::RefCell;
use std::io::{self, BufReader, BufWriter};
use std::net::TcpStream;
use std::thread;

use titanfox_ipc::{EngineMsg, ShellMsg, read_msg, write_msg};
use winit::event_loop::EventLoopProxy;

use crate::UserEvent;

/// Envoi des messages vers le shell, depuis le thread principal.
pub struct Outbox {
    writer: RefCell<BufWriter<TcpStream>>,
}

impl Outbox {
    pub fn new(stream: TcpStream) -> Self {
        Self { writer: RefCell::new(BufWriter::new(stream)) }
    }

    /// Une erreur d'écriture signifie que le shell est parti : le thread de
    /// lecture le détecte aussi et arrête le moteur, donc on se contente de
    /// la consigner.
    pub fn send(&self, msg: &EngineMsg) {
        if let Err(error) = write_msg(&mut *self.writer.borrow_mut(), msg) {
            log::debug!("envoi au shell impossible : {error}");
        }
    }
}

/// Lit les messages du shell et les poste dans la boucle d'événements.
pub fn spawn_reader(stream: TcpStream, proxy: EventLoopProxy<UserEvent>) -> io::Result<()> {
    thread::Builder::new().name("titanfox-ipc".into()).spawn(move || {
        let mut reader = BufReader::new(stream);
        loop {
            match read_msg::<_, ShellMsg>(&mut reader) {
                Ok(Some(msg)) => {
                    if proxy.send_event(UserEvent::Shell(msg)).is_err() {
                        return;
                    }
                },
                Ok(None) => break,
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                    // Message inconnu (versions différentes) : on l'ignore.
                    eprintln!("titanfox-engine : message illisible ignoré : {error}");
                },
                Err(_) => break,
            }
        }
        let _ = proxy.send_event(UserEvent::ShellGone);
    })?;
    Ok(())
}

//! Côté moteur de la connexion avec le shell.

use std::cell::RefCell;
use std::io::{self, BufReader, BufWriter};
use std::net::TcpStream;
use std::thread;

use titanfox_ipc::{EngineMsg, ShellMsg, read_msg, write_msg};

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

/// Se connecte au shell et se présente avec le jeton reçu.
pub fn connect(port: u16, token: &str) -> io::Result<(TcpStream, Outbox)> {
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    let _ = stream.set_nodelay(true);
    let outbox = Outbox::new(stream.try_clone()?);
    outbox.send(&EngineMsg::Hello { token: token.to_owned(), pid: std::process::id() });
    Ok((stream, outbox))
}

/// Lit les messages du shell dans un thread et les confie à `deliver`
/// (`None` : la connexion est fermée). `deliver` renvoie `false` pour arrêter.
pub fn spawn_reader(
    stream: TcpStream,
    deliver: impl Fn(Option<ShellMsg>) -> bool + Send + 'static,
) -> io::Result<()> {
    thread::Builder::new().name("titanfox-ipc".into()).spawn(move || {
        let mut reader = BufReader::new(stream);
        loop {
            match read_msg::<_, ShellMsg>(&mut reader) {
                Ok(Some(msg)) => {
                    if !deliver(Some(msg)) {
                        return;
                    }
                },
                Ok(None) => break,
                Err(error) if error.kind() == io::ErrorKind::InvalidData => {
                    // Message inconnu (versions différentes) : on l'ignore.
                    eprintln!("titanfox : message illisible ignoré : {error}");
                },
                Err(_) => break,
            }
        }
        deliver(None);
    })?;
    Ok(())
}

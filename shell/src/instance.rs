//! Instance unique par dossier de données, et démarrage en arrière-plan.
//!
//! La première instance écoute sur un port local et note ce port, avec un
//! jeton, dans `data/instance.json`. Un lancement suivant lui transmet sa
//! demande (afficher la fenêtre, ouvrir des adresses ou une application) et
//! s'arrête aussitôt : quand TitanFox tourne déjà en arrière-plan, la fenêtre
//! apparaît instantanément.

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use futures::channel::mpsc::{UnboundedReceiver, unbounded};
use serde::{Deserialize, Serialize};

/// Ce qu'une instance demande à la première.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
pub struct Request {
    /// Adresses ou recherches à ouvrir.
    pub urls: Vec<String>,
    /// Application web à ouvrir.
    pub app: Option<i64>,
    /// Démarrage avec le système : rester caché.
    pub background: bool,
}

impl Request {
    /// Lit la ligne de commande : `--background`, `--app=<id>`, puis des
    /// adresses. Les options inconnues sont ignorées.
    pub fn from_args(args: impl IntoIterator<Item = String>) -> Self {
        let mut request = Self::default();
        for arg in args {
            if arg == "--background" {
                request.background = true;
            } else if let Some(id) = arg.strip_prefix("--app=") {
                request.app = id.parse().ok();
            } else if !arg.starts_with("--") && !arg.trim().is_empty() {
                let path = Path::new(&arg);
                if path.is_file()
                    && let Ok(abs) = path.canonicalize().or_else(|_| Ok::<_, std::io::Error>(path.to_path_buf()))
                    && let Ok(url) = url::Url::from_file_path(&abs)
                {
                    request.urls.push(url.into());
                } else {
                    request.urls.push(arg);
                }
            }
        }
        request
    }
}

#[derive(Deserialize, Serialize)]
struct Endpoint {
    port: u16,
    token: String,
}

#[derive(Deserialize, Serialize)]
struct Message {
    token: String,
    request: Request,
}

fn endpoint_file(data_dir: &Path) -> PathBuf {
    data_dir.join("instance.json")
}

/// Transmet la demande à l'instance déjà lancée. `true` : elle l'a prise en
/// charge, ce processus peut s'arrêter.
pub fn forward(data_dir: &Path, request: &Request) -> bool {
    let Ok(text) = fs::read_to_string(endpoint_file(data_dir)) else { return false };
    let Ok(endpoint) = serde_json::from_str::<Endpoint>(&text) else { return false };
    let address = SocketAddr::from(([127, 0, 0, 1], endpoint.port));
    let Ok(mut stream) = TcpStream::connect_timeout(&address, Duration::from_millis(400)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
    let message = Message { token: endpoint.token, request: request.clone() };
    let Ok(mut line) = serde_json::to_vec(&message) else { return false };
    line.push(b'\n');
    if stream.write_all(&line).is_err() {
        return false;
    }
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).is_ok() && reply.trim() == "ok"
}

/// Devient l'instance principale : les demandes des lancements suivants
/// arrivent par le canal renvoyé.
pub fn listen(data_dir: &Path) -> std::io::Result<UnboundedReceiver<Request>> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let token = crate::engine::random_token();
    let endpoint = Endpoint { port: listener.local_addr()?.port(), token: token.clone() };
    fs::create_dir_all(data_dir)?;
    fs::write(endpoint_file(data_dir), serde_json::to_string(&endpoint)?)?;

    let (sender, receiver) = unbounded();
    thread::Builder::new().name("titanfox-instance".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            let Ok(message) = serde_json::from_str::<Message>(&line) else { continue };
            if message.token != token {
                continue;
            }
            let accepted = sender.unbounded_send(message.request).is_ok();
            let _ = (&stream).write_all(if accepted { b"ok\n" } else { b"no\n" });
        }
    })?;
    Ok(receiver)
}

/// À la fermeture : la prochaine instance ne doit pas chercher celle-ci.
pub fn release(data_dir: &Path) {
    let _ = fs::remove_file(endpoint_file(data_dir));
}

#[cfg(test)]
mod tests {
    use futures::StreamExt;

    use super::*;

    #[test]
    fn arguments_are_parsed() {
        let args = ["--background", "--app=12", "example.org", "--inconnue", "rust gpui"];
        let request = Request::from_args(args.map(String::from));
        assert!(request.background);
        assert_eq!(request.app, Some(12));
        assert_eq!(request.urls, ["example.org", "rust gpui"]);
        assert_eq!(Request::from_args(["--app=x".to_owned()]).app, None);
    }

    #[test]
    fn local_file_arguments_become_file_urls() {
        let path = std::env::temp_dir().join(format!("titanfox-test-{}.html", std::process::id()));
        fs::write(&path, "<h1>ok</h1>").unwrap();
        let request = Request::from_args([path.to_string_lossy().into_owned()]);
        let _ = fs::remove_file(&path);
        assert_eq!(request.urls.len(), 1);
        assert!(request.urls[0].starts_with("file:///"), "url obtenue : {}", request.urls[0]);
        assert!(request.urls[0].ends_with(".html"));
    }

    #[test]
    fn requests_reach_the_first_instance() {
        let dir = std::env::temp_dir().join(format!("titanfox-test-instance-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let request = Request { urls: vec!["https://a.test/".into()], app: None, background: false };

        assert!(!forward(&dir, &request), "aucune instance");
        let mut requests = listen(&dir).unwrap();
        assert!(forward(&dir, &request));
        assert_eq!(futures::executor::block_on(requests.next()), Some(request.clone()));

        // Un jeton faux est ignoré.
        let mut endpoint: Endpoint = serde_json::from_str(&fs::read_to_string(endpoint_file(&dir)).unwrap()).unwrap();
        endpoint.token = "faux".into();
        fs::write(endpoint_file(&dir), serde_json::to_string(&endpoint).unwrap()).unwrap();
        assert!(!forward(&dir, &request));

        release(&dir);
        assert!(!forward(&dir, &request));
        fs::remove_dir_all(dir).unwrap();
    }
}

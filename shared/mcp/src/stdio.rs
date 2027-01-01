//! Pont stdio : beaucoup d'assistants lancent une commande et lui parlent par
//! son entrée et sa sortie standard, un message JSON par ligne. Le pont
//! transmet chaque message au serveur HTTP de TitanFox avec la clé de ce PC,
//! et ouvre le navigateur s'il est fermé.

use std::io::{self, BufRead, Write};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::ctx::lock;
use crate::http;

/// Le plus long appel d'outil (audit, trace, attente demandée par le client).
const CALL_TIMEOUT: Duration = Duration::from_secs(300);
const START_TIMEOUT: Duration = Duration::from_secs(30);

fn is_up(address: SocketAddr) -> bool {
    std::net::TcpStream::connect_timeout(&address, Duration::from_millis(400)).is_ok()
}

/// Relaie `input` vers `output` jusqu'à la fin de l'entrée. `port` : port du
/// serveur ; `launch` ouvre TitanFox s'il ne répond pas, et dit s'il l'a fait.
pub fn run(
    dir: &Path,
    port: u16,
    input: impl BufRead,
    output: impl Write + Send,
    launch: impl FnOnce() -> bool,
) -> io::Result<()> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut launch = Some(launch);
    let output = Mutex::new(output);
    let write = |message: &str| {
        let mut output = lock(&output);
        // Le client est parti si l'écriture échoue : l'entrée se fermera aussi.
        let _ = writeln!(output, "{message}").and_then(|()| output.flush());
    };
    thread::scope(|scope| {
        for line in input.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            if !is_up(address)
                && let Some(launch) = launch.take()
                && launch()
            {
                let limit = Instant::now() + START_TIMEOUT;
                while !is_up(address) && Instant::now() < limit {
                    thread::sleep(Duration::from_millis(250));
                }
            }
            // La clé est relue à chaque message : elle peut avoir été renouvelée.
            let secret = std::fs::read_to_string(dir.join("mcp-token")).unwrap_or_default().trim().to_owned();
            let write = &write;
            // Un thread par message : handle_dialog doit passer pendant un clic.
            scope.spawn(move || match http::post(address, &secret, &line, CALL_TIMEOUT) {
                Ok((200, reply)) => write(&reply),
                Ok((202, _)) => {},
                Ok((status, reply)) => fail(&line, &format!("TitanFox a répondu {status} : {reply}"), write),
                Err(error) => fail(
                    &line,
                    &format!(
                        "TitanFox ne répond pas sur le port {port} ({error}). Activez Réglages › TitanFox › Développeurs › Autoriser le contrôle par un assistant."
                    ),
                    write,
                ),
            });
        }
        Ok(())
    })
}

/// Répond une erreur à la demande contenue dans `line`, si c'en est une.
fn fail(line: &str, reason: &str, write: &(impl Fn(&str) + Sync)) {
    let message = serde_json::from_str::<Value>(line).unwrap_or_default();
    if let Some(id) = message.get("id") {
        write(&json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32000, "message": reason } }).to_string());
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::net::TcpListener;

    use super::*;

    #[test]
    fn requests_get_an_explanation_when_titanfox_is_off() {
        // Port libre, puis refermé : personne n'y répond.
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let input = Cursor::new("{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n\n{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"ping\"}\n");
        let mut output = Vec::new();
        run(&std::env::temp_dir(), port, input, &mut output, || false).unwrap();
        let output = String::from_utf8(output).unwrap();
        assert_eq!(output.lines().count(), 1, "seule la demande reçoit une réponse : {output}");
        let reply: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(reply["id"], 3);
        assert!(reply["error"]["message"].as_str().unwrap().contains("Autoriser le contrôle"));
    }
}

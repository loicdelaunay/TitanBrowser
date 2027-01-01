//! Transport HTTP : un message JSON-RPC par requête `POST /mcp`.
//!
//! Par défaut, le serveur n'écoute que sur ce PC. Ouvert au réseau local, il
//! n'accepte que des adresses privées, avec une clé qui a ce droit. Dans tous
//! les cas une clé est exigée (`Authorization: Bearer …`) et les pages web
//! sont refusées (en-têtes `Origin` et `Host`).

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::keys::KeyStore;
use crate::protocol::Server;

const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
const MAX_LINE_BYTES: u64 = 64 * 1024;
const MAX_CONNECTIONS: usize = 32;

/// Serveur en marche ; il s'arrête quand on le jette.
pub struct Running {
    pub address: SocketAddr,
    pub lan: bool,
    stop: Arc<AtomicBool>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Réveille `accept`, qui voit alors l'arrêt et libère le port.
        let _ = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, self.address.port())), Duration::from_millis(300));
    }
}

/// Démarre le serveur (`port` 0 : port libre quelconque).
pub fn start(server: Arc<Server>, keys: Arc<KeyStore>, port: u16, lan: bool) -> io::Result<Running> {
    let listener = TcpListener::bind((if lan { Ipv4Addr::UNSPECIFIED } else { Ipv4Addr::LOCALHOST }, port))?;
    let address = listener.local_addr()?;
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let open = Arc::new(AtomicUsize::new(0));
    thread::Builder::new().name("titanfox-mcp".into()).spawn(move || {
        for stream in listener.incoming() {
            if stopped.load(Ordering::SeqCst) {
                return;
            }
            let Ok(stream) = stream else { continue };
            if open.load(Ordering::SeqCst) >= MAX_CONNECTIONS {
                continue;
            }
            open.fetch_add(1, Ordering::SeqCst);
            let (server, keys, done) = (server.clone(), keys.clone(), open.clone());
            let spawned = thread::Builder::new().name("titanfox-mcp-conn".into()).spawn(move || {
                if let Err(error) = serve(stream, &server, &keys, lan) {
                    log::debug!("connexion MCP : {error}");
                }
                done.fetch_sub(1, Ordering::SeqCst);
            });
            if spawned.is_err() {
                open.fetch_sub(1, Ordering::SeqCst);
            }
        }
    })?;
    Ok(Running { address, lan, stop })
}

/// Adresses de ce PC sur le réseau local, à donner aux autres appareils.
pub fn lan_address() -> Option<IpAddr> {
    // Aucun paquet n'est envoyé : la connexion UDP choisit seulement la route.
    let socket = std::net::UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 168, 255, 254), 9)).ok()?;
    socket.local_addr().ok().map(|address| address.ip()).filter(|ip| is_private(*ip) && !ip.is_loopback())
}

fn is_private(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            // 100.64.0.0/10 : réseaux privés virtuels du genre Tailscale.
            let shared = ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]);
            ip.is_loopback() || ip.is_private() || ip.is_link_local() || shared
        },
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    }
}

fn respond(stream: &mut TcpStream, status: &str, extra: &str, body: &str) -> io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{extra}Connection: close\r\n\r\n{body}",
        body.len()
    )?;
    stream.flush()
}

/// Nom de machine d'un en-tête `Host` ou d'une origine, sans le port.
fn host_name(host: &str) -> &str {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split(']').next().unwrap_or_default();
    }
    host.split(':').next().unwrap_or_default()
}

/// Une page web malveillante peut viser un port local : toute requête qui
/// annonce une origine autre que la machine elle-même est refusée.
fn origin_is_local(origin: &str) -> bool {
    let host = origin.split("://").nth(1).unwrap_or_default().split('/').next().unwrap_or_default();
    matches!(host_name(host), "localhost" | "127.0.0.1" | "::1")
}

/// Un nom de domaine public qui mène ici est une ruse (« DNS rebinding ») :
/// seules une adresse IP ou un nom de machine du réseau local sont attendus.
fn host_is_expected(host: &str) -> bool {
    let name = host_name(host).to_ascii_lowercase();
    name.parse::<IpAddr>().is_ok_and(is_private)
        || [".local", ".lan", ".home", ".home.arpa", ".internal"].iter().any(|suffix| name.ends_with(suffix))
        || (!name.is_empty() && !name.contains('.'))
}

fn read_line(reader: &mut impl BufRead) -> io::Result<String> {
    let mut line = String::new();
    reader.take(MAX_LINE_BYTES).read_line(&mut line)?;
    Ok(line)
}

fn serve(mut stream: TcpStream, server: &Server, keys: &KeyStore, lan: bool) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let peer = stream.peer_addr()?.ip().to_canonical();
    if !peer.is_loopback() && !(lan && is_private(peer)) {
        return Ok(());
    }
    let remote = (!peer.is_loopback()).then(|| peer.to_string());
    let mut reader = BufReader::new(stream.try_clone()?);

    let request_line = read_line(&mut reader)?;
    let mut parts = request_line.split_whitespace();
    let (method, path) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    let path = path.split('?').next().unwrap_or_default().trim_end_matches('/');

    let (mut secret, mut local, mut length, mut expects) = (String::new(), true, 0usize, false);
    for _ in 0..200 {
        let line = read_line(&mut reader)?;
        if line.trim().is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else { continue };
        let value = value.trim();
        match name.trim().to_ascii_lowercase().as_str() {
            "authorization" => {
                if let Some((scheme, token)) = value.split_once(' ')
                    && scheme.eq_ignore_ascii_case("bearer")
                {
                    secret = token.trim().to_owned();
                }
            },
            "origin" => local &= origin_is_local(value),
            "host" => local &= host_is_expected(value),
            "content-length" => length = value.parse().unwrap_or(usize::MAX),
            "expect" => expects = value.eq_ignore_ascii_case("100-continue"),
            _ => {},
        }
    }

    let key = keys.check(&secret, remote.as_deref());
    if length > MAX_BODY_BYTES || (key.is_none() && length > 1024 * 1024) {
        return respond(&mut stream, "413 Payload Too Large", "", r#"{"error":"requête trop grande"}"#);
    }
    if expects {
        stream.write_all(b"HTTP/1.1 100 Continue\r\n\r\n")?;
    }
    // Le corps est lu avant toute réponse : fermer la connexion avec des
    // données non lues ferait perdre la réponse au client (RST sous Windows).
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    if !local {
        return respond(&mut stream, "403 Forbidden", "", r#"{"error":"origine refusée"}"#);
    }
    if path != "/mcp" {
        // Entre autres la découverte OAuth (/.well-known/…) : il n'y en a pas.
        return respond(&mut stream, "404 Not Found", "", r#"{"error":"adresse attendue : /mcp"}"#);
    }
    let Some((_, access)) = key else {
        if remote.is_some() {
            // Ralentit les essais au hasard depuis le réseau.
            thread::sleep(Duration::from_millis(400));
        }
        let hint = "clé absente, inconnue ou sans le droit « réseau local » : TitanFox › Réglages › TitanFox › Développeurs › Pilotage par MCP";
        return respond(&mut stream, "401 Unauthorized", "WWW-Authenticate: Bearer\r\n", &json!({ "error": hint }).to_string());
    };
    if method != "POST" {
        return respond(&mut stream, "405 Method Not Allowed", "Allow: POST\r\n", r#"{"error":"POST /mcp attendu"}"#);
    }
    let Ok(message) = serde_json::from_slice::<Value>(&body) else {
        let error = json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "JSON invalide" } });
        return respond(&mut stream, "400 Bad Request", "", &error.to_string());
    };
    match server.handle(&message, access) {
        Some(reply) => respond(&mut stream, "200 OK", "", &reply.to_string()),
        None => respond(&mut stream, "202 Accepted", "", ""),
    }
}

/// Envoie un message au serveur de cette adresse (pont stdio, essais).
/// Renvoie le code HTTP et le corps.
pub fn post(address: SocketAddr, secret: &str, body: &str, timeout: Duration) -> io::Result<(u16, String)> {
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(2))?;
    stream.set_read_timeout(Some(timeout))?;
    write!(
        stream,
        "POST /mcp HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {secret}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply)?;
    let reply = String::from_utf8_lossy(&reply);
    let status = reply.split(' ').nth(1).and_then(|code| code.parse().ok()).ok_or_else(|| io::Error::other("réponse HTTP illisible"))?;
    Ok((status, reply.split_once("\r\n\r\n").map(|(_, body)| body.to_owned()).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ctx::{Backend, PageId};
    use crate::keys::Access;

    struct Nothing;

    impl Backend for Nothing {
        fn browser(&self, _: &str, _: Value, _: Duration) -> Result<Value, String> {
            Err("rien".into())
        }
        fn cdp(&self, _: PageId, _: Option<&str>, _: &str, _: Value, _: Duration) -> Result<Value, String> {
            Err("rien".into())
        }
        fn watch(&self, _: PageId, _: &[&str]) -> Result<(), String> {
            Ok(())
        }
        fn has_cdp(&self) -> bool {
            true
        }
    }

    const PING: &str = r#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;

    fn raw(address: SocketAddr, request: &str) -> String {
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(request.as_bytes()).unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        reply
    }

    #[test]
    fn a_key_is_required_and_the_port_is_freed() {
        let dir = std::env::temp_dir().join(format!("titanfox-mcp-http-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let keys = Arc::new(KeyStore::open(&dir).unwrap());
        let server = Arc::new(Server { backend: Arc::new(Nothing), sessions: Arc::default() });
        let running = start(server.clone(), keys.clone(), 0, false).unwrap();
        let address = running.address;
        let wait = Duration::from_secs(5);

        let (status, body) = post(address, &keys.local(), PING, wait).unwrap();
        // L'ordre des champs dépend des options de serde_json dans le projet.
        assert_eq!((status, serde_json::from_str::<Value>(&body).unwrap()), (200, json!({ "jsonrpc": "2.0", "id": 1, "result": {} })));
        assert_eq!(post(address, "faux", PING, wait).unwrap().0, 401);
        let (key, secret) = keys.create("essai", Access::default()).unwrap();
        assert_eq!(post(address, &secret, PING, wait).unwrap().0, 200);
        keys.revoke(&key.id).unwrap();
        assert_eq!(post(address, &secret, PING, wait).unwrap().0, 401, "clé retirée encore acceptée");

        let head = format!("Authorization: Bearer {}\r\nContent-Length: {}\r\n", keys.local(), PING.len());
        for (line, extra, expected) in [
            ("POST /mcp", "Host: 127.0.0.1\r\nOrigin: https://evil.example\r\n", "403"),
            ("POST /mcp", "Host: evil.example\r\n", "403"),
            ("GET /mcp", "Host: localhost\r\n", "405"),
            ("POST /.well-known/oauth-protected-resource", "Host: localhost\r\n", "404"),
            ("POST /mcp/", "Host: localhost:47800\r\nOrigin: http://localhost:3000\r\n", "200"),
        ] {
            let reply = raw(address, &format!("{line} HTTP/1.1\r\n{extra}{head}\r\n{PING}"));
            assert!(reply.starts_with(&format!("HTTP/1.1 {expected}")), "{line} {extra} : {reply}");
        }

        drop(running);
        // Le port se libère aussitôt : le réglage agit sans redémarrage.
        let again = (0..40).find_map(|_| {
            thread::sleep(Duration::from_millis(50));
            start(server.clone(), keys.clone(), address.port(), false).ok()
        });
        assert!(again.is_some(), "port encore pris");
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Par l'adresse du réseau local : seule une clé qui a ce droit passe.
    /// Sans réseau privé (certaines machines d'essai), rien à vérifier.
    #[test]
    fn the_local_network_needs_a_key_with_that_right() {
        let Some(ip) = lan_address() else { return };
        let dir = std::env::temp_dir().join(format!("titanfox-mcp-lan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let keys = Arc::new(KeyStore::open(&dir).unwrap());
        let server = Arc::new(Server { backend: Arc::new(Nothing), sessions: Arc::default() });
        let status = |port: u16, key: &str| post(SocketAddr::from((ip, port)), key, PING, Duration::from_secs(5)).map(|(status, _)| status);
        let (_, here) = keys.create("ce PC", Access::default()).unwrap();
        let (_, away) = keys.create("ailleurs", Access { lan: true, ..Access::default() }).unwrap();

        let closed = start(server.clone(), keys.clone(), 0, false).unwrap();
        assert!(status(closed.address.port(), &away).is_err(), "réseau local fermé, mais joignable");
        let open = start(server, keys.clone(), 0, true).unwrap();
        let port = open.address.port();
        assert_eq!(status(port, &away).unwrap(), 200);
        assert_eq!(status(port, &here).unwrap(), 401);
        assert_eq!(status(port, &keys.local()).unwrap(), 401);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_private_addresses_and_names_are_expected() {
        for ip in ["127.0.0.1", "192.168.1.4", "10.0.0.2", "172.20.1.1", "169.254.3.3", "100.100.1.2", "::1", "fd00::1", "fe80::1", "::ffff:192.168.1.4"] {
            assert!(is_private(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "172.40.1.1", "100.10.1.2", "2001:4860:4860::8888", "::ffff:8.8.8.8"] {
            assert!(!is_private(ip.parse().unwrap()), "{ip}");
        }
        for host in ["localhost:47800", "192.168.1.4:47800", "[::1]:47800", "mon-pc:47800", "mon-pc.local"] {
            assert!(host_is_expected(host), "{host}");
        }
        for host in ["evil.example", "8.8.8.8", "192.168.1.4.evil.example:47800", ""] {
            assert!(!host_is_expected(host), "{host}");
        }
        assert!(origin_is_local("http://localhost:3000"));
        assert!(origin_is_local("http://127.0.0.1"));
        assert!(!origin_is_local("https://evil.example"));
        assert!(!origin_is_local("http://localhost.evil.example"));
        assert!(!origin_is_local("null"));
    }
}

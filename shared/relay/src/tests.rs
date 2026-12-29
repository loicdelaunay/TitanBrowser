use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener as Listener, TcpStream as Stream};
use std::thread;

use super::*;

/// Serveur qui rend la première ligne reçue et les en-têtes utiles.
fn echo() -> u16 {
    let listener = Listener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut seen = String::new();
                while reader.read_line(&mut seen).is_ok_and(|size| size > 2) {}
                let body = seen.replace("\r\n", "|");
                let _ = write!(&stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            });
        }
    });
    port
}

fn ask(port: u16, request: &str) -> String {
    let mut stream = Stream::connect(("127.0.0.1", port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    stream.write_all(request.as_bytes()).unwrap();
    let mut reply = String::new();
    let _ = stream.read_to_string(&mut reply);
    reply
}

/// Le site `exemple.fr` n'existe que pour ce DNS.
fn relay(config: Config) -> Relay {
    Relay::with_lookup(config, Box::new(|_, name| match name {
        "exemple.fr" => Ok(dns::Answer { addresses: vec!["127.0.0.1".parse().unwrap()], ttl: 60, missing: false }),
        "panne.invalid" => Err(io::Error::other("panne")),
        _ => Ok(dns::Answer { missing: true, ..Default::default() }),
    }))
    .unwrap()
}

#[test]
fn sites_are_reached_by_the_encrypted_dns() {
    let site = echo();
    let relay = relay(Config { dns: DnsMode::Strict, ..Default::default() });
    let reply = ask(relay.port(), &format!("CONNECT exemple.fr:{site} HTTP/1.1\r\nHost: x\r\n\r\nGET /dedans HTTP/1.1\r\n\r\n"));
    assert!(reply.starts_with("HTTP/1.1 200 Connection established\r\n\r\n") && reply.contains("GET /dedans HTTP/1.1"), "{reply}");
    let reply = ask(relay.port(), &format!("GET http://exemple.fr:{site}/a?b=1 HTTP/1.1\r\nHost: exemple.fr\r\nProxy-Connection: keep-alive\r\nX-Essai: oui\r\n\r\n"));
    assert!(reply.ends_with("GET /a?b=1 HTTP/1.1|Host: exemple.fr|X-Essai: oui|Connection: close||"), "{reply}");
    // Nom inconnu, service en panne, demande qui n'est pas celle d'un proxy.
    for (request, status) in [
        ("CONNECT inconnu.invalid:80 HTTP/1.1\r\n\r\n", "502"),
        ("CONNECT panne.invalid:80 HTTP/1.1\r\n\r\n", "502"),
        ("GET / HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n", "400"),
    ] {
        assert!(ask(relay.port(), request).starts_with(&format!("HTTP/1.1 {status}")), "{request}");
    }
}

#[test]
fn an_http_proxy_gets_the_name_and_the_password() {
    // Proxy à mot de passe, qui répond lui-même à la place du site.
    let listener = Listener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut seen = String::new();
            while reader.read_line(&mut seen).is_ok_and(|size| size > 2) {}
            let _ = if seen.contains("Proxy-Authorization: Basic cmVuYXJk") {
                write!(&stream, "HTTP/1.1 200 OK\r\n\r\npar le proxy : {}", seen.lines().next().unwrap())
            } else {
                write!(&stream, "HTTP/1.1 407 Non\r\nProxy-Authenticate: Basic realm=\"Terrier\"\r\nContent-Length: 0\r\n\r\n")
            };
        }
    });
    let upstream = Some(Upstream { kind: UpstreamKind::Http, host: "127.0.0.1".into(), port });
    let relay = relay(Config { dns: DnsMode::Strict, upstream, bypass: vec!["*.exemple.fr".into()], ..Default::default() });
    let reply = ask(relay.port(), "CONNECT ailleurs.test:443 HTTP/1.1\r\n\r\n");
    assert!(reply.starts_with("HTTP/1.1 407") && reply.contains("Basic realm=\"Terrier\""), "{reply}");
    let reply = ask(relay.port(), "CONNECT ailleurs.test:443 HTTP/1.1\r\nProxy-Authorization: Basic cmVuYXJk\r\n\r\n");
    assert!(reply.ends_with("par le proxy : CONNECT ailleurs.test:443 HTTP/1.1"), "{reply}");
    // Retenu pour les demandes de TitanFox lui-même.
    assert!(ask(relay.port(), "CONNECT autre.test:443 HTTP/1.1\r\n\r\n").contains("par le proxy"));
    // Exception de l'utilisateur, et réseau local : en direct.
    let site = echo();
    for host in ["exemple.fr", "127.0.0.1"] {
        let reply = ask(relay.port(), &format!("CONNECT {host}:{site} HTTP/1.1\r\n\r\nGET / HTTP/1.1\r\n\r\n"));
        assert!(reply.contains("GET / HTTP/1.1") && !reply.contains("par le proxy"), "{reply}");
    }
}

#[test]
fn a_socks_proxy_gets_the_name() {
    let listener = Listener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut hello = [0; 3];
            stream.read_exact(&mut hello).unwrap();
            stream.write_all(&[5, 0]).unwrap();
            let mut head = [0; 5];
            stream.read_exact(&mut head).unwrap();
            let mut name = vec![0; head[4] as usize + 2];
            stream.read_exact(&mut name).unwrap();
            stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap();
            let _ = write!(stream, "socks {}", String::from_utf8_lossy(&name[..name.len() - 2]));
        }
    });
    let upstream = Some(Upstream { kind: UpstreamKind::Socks5, host: "127.0.0.1".into(), port });
    let relay = relay(Config { upstream, ..Default::default() });
    assert!(ask(relay.port(), "CONNECT ailleurs.test:443 HTTP/1.1\r\n\r\n").ends_with("socks ailleurs.test"));
}

#[test]
fn settings_change_without_restarting() {
    let site = echo();
    let relay = relay(Config { dns: DnsMode::Off, ..Default::default() });
    let request = format!("CONNECT exemple.fr:{site} HTTP/1.1\r\n\r\nGET / HTTP/1.1\r\n\r\n");
    relay.configure(Config { dns: DnsMode::Strict, ..Default::default() });
    assert!(ask(relay.port(), &request).contains("GET / HTTP/1.1"));
}

#[test]
fn local_names_are_recognised() {
    for host in ["localhost", "nas", "box.home", "imprimante.local", "192.168.1.1", "10.0.0.2", "::1", "fe80::1", "100.100.1.1"] {
        assert!(is_local(host), "{host}");
    }
    for host in ["exemple.fr", "8.8.8.8", "local.exemple.fr", "2606:4700::1111", "100.200.1.1"] {
        assert!(!is_local(host), "{host}");
    }
    assert!(bypasses(&["exemple.fr".into()], "www.Exemple.fr") && !bypasses(&["exemple.fr".into(), " ".into()], "autre-exemple.fr"));
}

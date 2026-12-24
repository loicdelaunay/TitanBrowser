use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::mpsc;

use super::*;

/// Serveur d'essai : rend tour à tour les réponses données, et ce qu'il a reçu.
fn server(replies: Vec<(u16, &'static str, Vec<u8>)>) -> (String, mpsc::Receiver<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (seen, received) = mpsc::channel();
    std::thread::spawn(move || {
        for (status, kind, body) in replies {
            let Ok((mut stream, _)) = listener.accept() else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let (mut text, mut length) = (String::new(), 0);
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap();
                }
                text += &line;
                if line == "\r\n" {
                    break;
                }
            }
            let mut content = vec![0; length];
            reader.read_exact(&mut content).unwrap();
            seen.send(text + &String::from_utf8(content).unwrap()).unwrap();
            write!(stream, "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    (address, received)
}

fn frame(head: &str, body: &[u8]) -> Vec<u8> {
    [&[0][..], &(head.len() as u32).to_be_bytes(), head.as_bytes(), body].concat()
}

fn image() -> Vec<u8> {
    frame(r#"{"status":200,"headers":[["Content-Type","image/webp"],["Cache-Control","max-age=60"]],"originalSize":5000,"location":null}"#, b"WEBP")
}

fn optimizer(server: &str, cache: Option<PathBuf>) -> Arc<Optimizer> {
    let optimizer = Optimizer::new(cache);
    optimizer.configure(Some(Config { server: server.into(), token: "jeton".into(), quality: 50, max_width: 0, documents: true }));
    optimizer
}

fn request(url: &str) -> Request {
    Request { url: url.into(), user_agent: "Essai".into(), accept_language: "fr".into(), ..Request::default() }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("titanfox-optimize-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn an_image_is_asked_once_then_cached() {
    let (address, seen) = server(vec![(200, CONTENT_TYPE, image())]);
    let dir = temp("cache");
    let optimizer = optimizer(&address, Some(dir.clone()));
    let reply = optimizer.fetch(Kind::Image, &request("https://exemple.fr/a.jpg")).unwrap();
    assert_eq!((reply.status, reply.body.as_slice()), (200, &b"WEBP"[..]));
    assert_eq!(reply.headers[0], ("Content-Type".into(), "image/webp".into()));
    let asked = seen.recv().unwrap().replace("\": ", "\":");
    assert!(asked.contains("Bearer jeton") && asked.contains(r#""kind":"image""#) && asked.contains(r#""userAgent":"Essai""#), "{asked}");
    let savings = optimizer.take_savings();
    assert_eq!((savings.original, savings.received), (5000, image().len() as u64));
    // Le serveur n'a qu'une réponse à donner : celle-ci vient du disque.
    assert_eq!(optimizer.fetch(Kind::Image, &request("https://exemple.fr/a.jpg")).unwrap(), reply);
    assert_eq!(optimizer.take_savings(), Savings::default());
    // Serveur disparu : l'image gardée sert encore, les autres se chargent en direct.
    for _ in 0..3 {
        assert!(optimizer.fetch(Kind::Image, &request("https://exemple.fr/b.jpg")).is_none());
    }
    assert_eq!(optimizer.trouble(), Some(Trouble::Unreachable));
    assert!(!optimizer.wants("https://exemple.fr/b.jpg", Kind::Image));
    assert!(optimizer.wants("https://exemple.fr/a.jpg", Kind::Image));
    assert_eq!(optimizer.fetch(Kind::Image, &request("https://exemple.fr/a.jpg")).unwrap(), reply);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_site_that_needs_direct_loading_is_left_alone() {
    let (address, _seen) = server(vec![(204, "x", vec![]), (200, CONTENT_TYPE, image())]);
    let optimizer = optimizer(&address, None);
    assert!(optimizer.wants("https://banque.fr/", Kind::Document));
    assert!(optimizer.fetch(Kind::Document, &request("https://banque.fr/")).is_none());
    assert!(!optimizer.wants("https://banque.fr/compte", Kind::Document), "pas deux attentes pour chaque page");
    assert!(optimizer.wants("https://banque.fr/logo.png", Kind::Image), "ses images restent réduites");
    assert!(optimizer.fetch(Kind::Image, &request("https://banque.fr/logo.png")).is_some());
}

#[test]
fn a_silent_or_refusing_server_is_paused() {
    let optimizer = optimizer("http://127.0.0.1:1", None);
    for _ in 0..3 {
        assert_eq!(optimizer.trouble(), None);
        assert!(optimizer.fetch(Kind::Image, &request("https://exemple.fr/a.jpg")).is_none());
    }
    assert_eq!(optimizer.trouble(), Some(Trouble::Unreachable));
    assert!(!optimizer.wants("https://exemple.fr/a.jpg", Kind::Image));
    for (status, trouble) in [(401, Trouble::SignedOut), (403, Trouble::Disabled), (404, Trouble::Unsupported), (429, Trouble::Quota)] {
        let (address, _seen) = server(vec![(status, "application/json", b"{}".to_vec())]);
        optimizer.configure(Some(Config { server: address, token: String::new(), quality: 50, max_width: 0, documents: false }));
        assert_eq!(optimizer.trouble(), None, "une nouvelle configuration repart de zéro");
        assert!(optimizer.fetch(Kind::Image, &request("https://exemple.fr/a.jpg")).is_none());
        assert_eq!(optimizer.trouble(), Some(trouble));
    }
}

#[test]
fn a_captive_portal_is_not_mistaken_for_the_server() {
    let (address, _seen) = server(vec![(200, "text/html", b"<h1>Wifi du train</h1>".to_vec())]);
    let optimizer = optimizer(&address, None);
    assert!(optimizer.fetch(Kind::Image, &request("https://exemple.fr/a.jpg")).is_none());
}

#[test]
fn local_and_private_addresses_never_leave() {
    let optimizer = optimizer("https://sync.exemple.fr", None);
    for url in [
        "http://192.168.1.215:81/a.png", "http://localhost/a.png", "http://nas/a.png", "http://nas.local/a.png", "http://10.0.0.1/", "http://100.64.1.1/",
        "http://[::1]/", "http://[fd00::1]/", "http://[::ffff:192.168.1.1]/", "https://moi:secret@exemple.org/a.png", "data:image/png;base64,AA", "file:///a.png",
        "https://sync.exemple.fr/a.png",
    ] {
        assert!(!optimizer.wants(url, Kind::Image), "{url}");
    }
    assert!(optimizer.wants("https://exemple.org/a.png", Kind::Image));
    assert!(optimizer.wants("http://8.8.8.8/a.png", Kind::Image));
    optimizer.configure(None);
    assert!(!optimizer.wants("https://exemple.org/a.png", Kind::Image));
}

#[test]
fn malformed_replies_are_rejected() {
    for wire in [&b""[..], b"\0", b"\0\0\0\0\xff{}", b"\x01pas du brotli", b"\x02\0\0\0\0", &frame("{", b""), &frame(r#"{"status":302,"headers":[],"originalSize":0}"#, b"")] {
        assert!(parse(wire).is_err());
    }
    let (reply, _) = parse(&frame(r#"{"status":200,"headers":[["A","b\r\nSet-Cookie: x"],["C","d"]],"originalSize":0,"location":null}"#, b"")).unwrap();
    assert_eq!(reply.headers, [("C".to_owned(), "d".to_owned())]);
}

#[test]
fn the_cache_follows_the_site_and_its_size_limit() {
    use super::cache::lifetime_of;
    assert_eq!(lifetime_of("public, max-age=600"), Some(600));
    assert_eq!(lifetime_of("public"), Some(3600));
    for control in ["no-store", "no-cache, max-age=9", "max-age=0"] {
        assert_eq!(lifetime_of(control), None, "{control}");
    }
    let dir = temp("limite");
    let cache = Cache::with_limit(dir.clone(), 2500);
    // Chaque écriture passe le seuil du ménage.
    for name in ["a", "b", "c"] {
        Cache::with_limit(dir.clone(), 2500).put(name, &[7; 1000], &[]);
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(cache.get("a").is_none() && cache.get("b").is_some() && cache.get("c").is_some());
    cache.clear();
    assert!(cache.get("c").is_none());
}

#[test]
fn submitted_requests_all_get_an_answer() {
    let optimizer = optimizer("http://127.0.0.1:1", None);
    let (sender, receiver) = mpsc::channel();
    for index in 0..50 {
        let sender = sender.clone();
        optimizer.submit(Kind::Image, request(&format!("https://exemple.fr/{index}.jpg")), move |reply| sender.send(reply).unwrap());
    }
    for _ in 0..50 {
        assert_eq!(receiver.recv_timeout(Duration::from_secs(10)).unwrap(), None);
    }
}

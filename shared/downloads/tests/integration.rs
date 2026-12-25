//! Tests d'intégration : petit serveur HTTP local (plages, débit ralenti).

use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use titanfox_downloads::{DownloadInfo, HttpRequest, Kind, Manager, State, TorrentSource};

const SIZE: usize = 3 * 1024 * 1024;

/// Contenu pseudo-aléatoire reproductible.
fn data() -> Arc<Vec<u8>> {
    let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut v = Vec::with_capacity(SIZE);
    while v.len() < SIZE {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.extend_from_slice(&x.to_le_bytes());
    }
    v.truncate(SIZE);
    Arc::new(v)
}

struct Server {
    url: String,
    served: Arc<AtomicU64>,
}

/// Serveur HTTP minimal : 206 pour les requêtes Range, 200 sinon ; 8 Kio toutes les `delay_ms`.
fn serve(data: Arc<Vec<u8>>, delay_ms: u64) -> Server {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let served = Arc::new(AtomicU64::new(0));
    let served2 = served.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (data, served) = (data.clone(), served2.clone());
            thread::spawn(move || handle(stream, &data, delay_ms, &served));
        }
    });
    Server { url: format!("http://127.0.0.1:{port}/chemin/fichier.bin"), served }
}

fn handle(mut stream: TcpStream, data: &[u8], delay_ms: u64, served: &AtomicU64) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut range: Option<(usize, Option<usize>)> = None;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("range") {
                let spec = v.trim().trim_start_matches("bytes=");
                let (a, b) = spec.split_once('-').unwrap();
                range = Some((a.parse().unwrap(), b.parse().ok()));
            }
    }
    let len = data.len();
    let (start, end, head) = match range {
        Some((a, b)) => {
            let e = b.map(|b| (b + 1).min(len)).unwrap_or(len);
            (a, e, format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {a}-{}/{len}\r\n", e - 1))
        }
        None => (0, len, "HTTP/1.1 200 OK\r\n".to_string()),
    };
    let head = format!(
        "{head}Content-Length: {}\r\nAccept-Ranges: bytes\r\nContent-Type: application/octet-stream\r\n\
         Content-Disposition: attachment; filename=\"ignore.bin\"; filename*=UTF-8''donn%C3%A9es.bin\r\n\
         Connection: close\r\n\r\n",
        end - start
    );
    if stream.write_all(head.as_bytes()).is_err() {
        return;
    }
    let mut pos = start;
    while pos < end {
        let n = (end - pos).min(8 * 1024);
        if stream.write_all(&data[pos..pos + n]).is_err() {
            return;
        }
        served.fetch_add(n as u64, Ordering::SeqCst);
        pos += n;
        thread::sleep(Duration::from_millis(delay_ms));
    }
}

fn temp(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("tf-dl-it-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&p);
    std::fs::create_dir_all(&p).unwrap();
    p
}

fn get(m: &Manager, id: u64) -> DownloadInfo {
    m.list().into_iter().find(|d| d.id == id).expect("téléchargement absent")
}

fn wait_for(m: &Manager, id: u64, secs: u64, mut pred: impl FnMut(&DownloadInfo) -> bool) -> DownloadInfo {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        let info = get(m, id);
        if pred(&info) {
            return info;
        }
        assert!(Instant::now() < deadline, "délai dépassé : {info:?}");
        thread::sleep(Duration::from_millis(30));
    }
}

fn request(url: &str, dir: &std::path::Path) -> HttpRequest {
    HttpRequest {
        url: url.to_string(),
        referrer: Some("http://127.0.0.1/".into()),
        cookies: Some("session=abc".into()),
        dir: Some(dir.to_path_buf()),
        ..Default::default()
    }
}

#[test]
fn telechargement_segmente_complet() {
    let content = data();
    let server = serve(content.clone(), 20);
    let (state, dl) = (temp("complet-state"), temp("complet-dl"));
    let m = Manager::new(state.clone(), dl.clone());
    m.set_max_concurrent(1);
    let a = m.add_http(request(&server.url, &dl));
    let b = m.add_http(request(&server.url, &dl));
    // Un seul à la fois : le second attend.
    assert_eq!(m.active_count(), 2);
    assert_eq!(get(&m, b).state, State::Queued);
    let mut saw_speed = false;
    let info_a = wait_for(&m, a, 60, |i| {
        saw_speed |= i.speed > 0;
        i.state == State::Completed || matches!(i.state, State::Failed(_))
    });
    assert_eq!(info_a.state, State::Completed);
    let info_b = wait_for(&m, b, 60, |i| i.state == State::Completed || matches!(i.state, State::Failed(_)));
    assert_eq!(info_b.state, State::Completed);
    assert!(saw_speed, "vitesse jamais calculée");

    assert_eq!(info_a.kind, Kind::Http);
    assert_eq!(info_a.name, "données.bin");
    assert_eq!(info_b.name, "données (1).bin");
    assert_eq!(info_a.segments.len(), 8);
    assert!(info_a.resumable);
    assert_eq!(info_a.total, Some(SIZE as u64));
    assert_eq!(info_a.received, SIZE as u64);
    for (s, e, r) in &info_a.segments {
        assert_eq!(e - s, *r);
    }
    for info in [&info_a, &info_b] {
        let bytes = std::fs::read(&info.path).unwrap();
        assert!(bytes == *content, "contenu différent");
    }
    let parts: Vec<_> = std::fs::read_dir(&dl).unwrap().flatten().filter(|e| e.path().to_string_lossy().ends_with(".tfpart")).collect();
    assert!(parts.is_empty(), "fichiers partiels restants");
    // Plus récent d'abord.
    assert_eq!(m.list()[0].id, b);

    m.clear_finished();
    assert!(m.list().is_empty());
    m.shutdown();
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_dir_all(&dl);
}

#[test]
fn pause_arret_puis_reprise() {
    let content = data();
    let server = serve(content.clone(), 25);
    let (state, dl) = (temp("pause-state"), temp("pause-dl"));
    let m = Manager::new(state.clone(), dl.clone());
    let id = m.add_http(request(&server.url, &dl));
    wait_for(&m, id, 60, |i| i.received >= SIZE as u64 / 3);
    m.pause(id);
    assert_eq!(get(&m, id).state, State::Paused);
    thread::sleep(Duration::from_millis(300));
    let paused = get(&m, id);
    assert!(paused.received < SIZE as u64);
    let t = Instant::now();
    m.shutdown();
    assert!(t.elapsed() < Duration::from_secs(3), "arrêt trop long");
    assert!(state.join("downloads.json").exists());

    let m2 = Manager::new(state.clone(), dl.clone());
    let reloaded = get(&m2, id);
    assert_eq!(reloaded.state, State::Paused);
    assert_eq!(reloaded.received, paused.received);
    assert_eq!(reloaded.segments, paused.segments);
    m2.resume(id);
    let done = wait_for(&m2, id, 60, |i| i.state == State::Completed || matches!(i.state, State::Failed(_)));
    assert_eq!(done.state, State::Completed);
    assert!(std::fs::read(&done.path).unwrap() == *content, "contenu différent après reprise");
    // La reprise n'a pas tout retéléchargé.
    assert!(server.served.load(Ordering::SeqCst) < 2 * SIZE as u64);

    // Annulation avec suppression du fichier terminé.
    m2.cancel(id, true);
    assert!(!done.path.exists());
    assert!(m2.list().is_empty());
    m2.shutdown();
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_dir_all(&dl);
}

#[test]
fn arret_en_cours_reprise_automatique() {
    let content = data();
    let server = serve(content.clone(), 25);
    let (state, dl) = (temp("auto-state"), temp("auto-dl"));
    let m = Manager::new(state.clone(), dl.clone());
    m.set_max_segments(4);
    let id = m.add_http(request(&server.url, &dl));
    wait_for(&m, id, 60, |i| i.received >= SIZE as u64 / 4);
    m.shutdown();
    let m2 = Manager::new(state.clone(), dl.clone());
    let done = wait_for(&m2, id, 60, |i| i.state == State::Completed || matches!(i.state, State::Failed(_)));
    assert_eq!(done.state, State::Completed);
    assert_eq!(done.segments.len(), 4);
    assert!(std::fs::read(&done.path).unwrap() == *content);
    m2.shutdown();
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_dir_all(&dl);
}

#[test]
fn annulation_supprime_le_partiel() {
    let content = data();
    let server = serve(content, 25);
    let (state, dl) = (temp("cancel-state"), temp("cancel-dl"));
    let m = Manager::new(state.clone(), dl.clone());
    let id = m.add_http(request(&server.url, &dl));
    let info = wait_for(&m, id, 60, |i| i.received > 0);
    m.cancel(id, false);
    assert!(m.list().is_empty());
    let part = PathBuf::from(format!("{}.tfpart", info.path.display()));
    let deadline = Instant::now() + Duration::from_secs(5);
    while part.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    assert!(!part.exists(), "fichier partiel non supprimé");
    m.shutdown();
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_dir_all(&dl);
}

#[test]
fn erreur_404_echoue_sans_reessayer() {
    let (state, dl) = (temp("404-state"), temp("404-dl"));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            while r.read_line(&mut line).unwrap_or(0) > 2 {
                line.clear();
            }
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    });
    let m = Manager::new(state.clone(), dl.clone());
    let id = m.add_http(request(&format!("http://127.0.0.1:{port}/absent.zip"), &dl));
    let info = wait_for(&m, id, 10, |i| matches!(i.state, State::Failed(_)));
    assert!(matches!(info.state, State::Failed(ref msg) if msg.contains("404")));
    m.shutdown();
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_dir_all(&dl);
}

#[test]
fn torrent_magnet_invalide_sans_panique() {
    let (state, dl) = (temp("torrent-state"), temp("torrent-dl"));
    let m = Manager::new(state.clone(), dl.clone());
    let id = m.add_torrent(TorrentSource::Magnet("magnet:?xt=urn:btih:invalide&dn=Essai".into()), None);
    let info = get(&m, id);
    assert_eq!(info.kind, Kind::Torrent);
    assert_eq!(info.name, "Essai");
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut last = info.state;
    while Instant::now() < deadline && !matches!(last, State::Failed(_)) {
        thread::sleep(Duration::from_millis(100));
        last = get(&m, id).state;
    }
    assert!(matches!(last, State::Failed(_) | State::Queued | State::Running), "état inattendu : {last:?}");
    let t = Instant::now();
    m.shutdown();
    assert!(t.elapsed() < Duration::from_secs(3), "arrêt trop long");
    let _ = std::fs::remove_dir_all(&state);
    let _ = std::fs::remove_dir_all(&dl);
}

/// Téléchargement classique : le moteur écrit, le gestionnaire range et suit.
#[test]
fn a_file_written_by_the_engine_is_followed() {
    let root = temp("moteur");
    let (state, target) = (root.join("etat"), root.join("Téléchargements"));
    std::fs::create_dir_all(&state).unwrap();
    let manager = Manager::new(state.clone(), target.clone());
    let blob = "blob:https://shell.cloud.google.com";
    let (first, path) = manager.add_browser(blob, "cle.json", Some(8), None).unwrap();
    assert_eq!(path, target.join("cle.json"));
    // Même nom demandé avant que le premier soit écrit.
    let (second, other) = manager.add_browser(blob, "cle.json", None, None).unwrap();
    assert_eq!(other, target.join("cle (1).json"));
    assert_eq!(manager.active_count(), 2);
    assert!(manager.browser_progress(first, 3, None));
    assert_eq!((get(&manager, first).received, get(&manager, first).total), (3, Some(8)));
    std::fs::write(&path, "contenu!").unwrap();
    manager.browser_ended(first, None);
    assert_eq!((get(&manager, first).state, get(&manager, first).received), (State::Completed, 8));
    // Ni pause ni reprise : seul le site peut le redonner.
    manager.pause(second);
    assert_eq!(get(&manager, second).state, State::Running);
    // Interrompu : le morceau est effacé, et un voisin du même nom reste.
    std::fs::write(&other, "mor").unwrap();
    manager.browser_ended(second, Some("réseau coupé".into()));
    assert_eq!(get(&manager, second).state, State::Failed("réseau coupé".into()));
    assert!(!other.exists());
    std::fs::write(&other, "autre logiciel").unwrap();
    manager.cancel(second, true);
    assert!(other.exists());
    assert!(!manager.browser_progress(second, 5, None));
    // Endroit choisi, puis annulé : le morceau part aussi.
    let chosen = root.join("choisi.json");
    std::fs::write(&chosen, "ancien").unwrap();
    let (third, path) = manager.add_browser("data:", "cle.json", None, Some(chosen.clone())).unwrap();
    assert!(path == chosen && !chosen.exists());
    std::fs::write(&chosen, "mor").unwrap();
    manager.cancel(third, true);
    assert!(!chosen.exists());
    // TitanFox fermé pendant un téléchargement.
    let (fourth, path) = manager.add_browser(blob, "gros.zip", None, None).unwrap();
    std::fs::write(&path, "mor").unwrap();
    manager.shutdown();
    let manager = Manager::new(state, target);
    assert!(matches!(get(&manager, fourth).state, State::Failed(_)));
    assert!(!path.exists());
    assert_eq!(get(&manager, first).state, State::Completed);
    manager.shutdown();
    std::fs::remove_dir_all(root).unwrap();
}

//! Vidéos et musiques, de bout en bout : un flux à deux qualités fabriqué ici,
//! servi en local, puis téléchargé et converti.
//!
//! Installe les vrais outils (≈ 100 Mo), donc seulement sur demande :
//!   cargo test -p titanfox-downloads --test media -- --ignored
//! `TITANFOX_MEDIA_TOOLS=<dossier>` : outils déjà installés (yt-dlp, ffmpeg, deno).
#![cfg(not(target_os = "android"))]

use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use titanfox_downloads::{DownloadInfo, Manager, MediaRequest, State};

/// Sert `dir`, assez lentement pour qu'une pause tombe pendant le téléchargement.
fn serve(dir: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let dir = dir.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut header = String::new();
                while reader.read_line(&mut header).is_ok_and(|n| n > 2) {
                    header.clear();
                }
                let path = first.split(' ').nth(1).unwrap_or("/").trim_start_matches('/').to_owned();
                let mut stream = stream;
                match fs::read(dir.join(&path)) {
                    Ok(body) => {
                        let kind = if path.ends_with(".mpd") { "application/dash+xml" } else { "video/mp4" };
                        thread::sleep(Duration::from_millis(120));
                        let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        if !first.starts_with("HEAD") {
                            let _ = stream.write_all(&body);
                        }
                    },
                    Err(_) => {
                        let _ = write!(stream, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    },
                }
            });
        }
    });
    address
}

fn find_tool(dir: &Path, name: &str) -> PathBuf {
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    if let Some(tools) = std::env::var_os("TITANFOX_MEDIA_TOOLS") {
        return PathBuf::from(tools).join(file);
    }
    fs::read_dir(dir.join("etat/outils")).unwrap().flatten().map(|e| e.path().join(&file)).find(|p| p.exists()).expect("outil installé")
}

fn wait(manager: &Manager, id: u64, until: impl Fn(&DownloadInfo) -> bool) -> DownloadInfo {
    let start = Instant::now();
    loop {
        let info = manager.list().into_iter().find(|d| d.id == id).expect("téléchargement");
        if let State::Failed(reason) = &info.state {
            panic!("échec : {reason}");
        }
        if until(&info) {
            return info;
        }
        assert!(start.elapsed() < Duration::from_secs(120), "trop long : {info:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

/// Ce que ffmpeg dit d'un fichier.
fn describe(ffmpeg: &Path, file: &Path) -> String {
    String::from_utf8_lossy(&Command::new(ffmpeg).args(["-hide_banner", "-i"]).arg(file).output().unwrap().stderr).into_owned()
}

#[test]
#[ignore = "installe les vrais outils"]
fn video_and_music() {
    let dir = std::env::temp_dir().join(format!("tf media é {}", std::process::id()));
    let (site, saved) = (dir.join("site"), dir.join("téléchargements"));
    fs::create_dir_all(&site).unwrap();
    let manager = Manager::new(dir.join("etat"), saved.clone());

    // Installation, sans rien demander à un site.
    let refused = manager.media_info("http://127.0.0.1:9/rien", None).unwrap_err();
    assert!(refused.contains("impossible"), "{refused}");
    assert!(manager.media_status().0, "outils prêts");
    let ffmpeg = find_tool(&dir, "ffmpeg");

    let made = Command::new(&ffmpeg)
        .args(["-v", "error", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=10", "-f", "lavfi", "-i", "sine=f=440:d=10"])
        .args(["-map", "0:v", "-map", "0:v", "-map", "1:a", "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p"])
        .args(["-s:v:0", "1280x720", "-b:v:0", "2500k", "-s:v:1", "640x360", "-b:v:1", "500k", "-c:a", "aac", "-b:a", "128k"])
        .args(["-g", "30", "-seg_duration", "1", "-f", "dash", "-adaptation_sets", "id=0,streams=v id=1,streams=a", "clip.mpd"])
        .current_dir(&site)
        .status()
        .unwrap();
    assert!(made.success());
    let url = format!("{}/clip.mpd", serve(site));

    let info = manager.media_info(&url, None).unwrap();
    let labels: Vec<&str> = info["video"].as_array().unwrap().iter().filter_map(|v| v["label"].as_str()).collect();
    assert_eq!(labels, ["720p", "360p"], "{info}");

    let add = |output: Value| manager.add_media(serde_json::from_value::<MediaRequest>(json!({ "url": url, "title": "clip", "output": output })).unwrap(), None).unwrap();
    let done = |id| wait(&manager, id, |d| d.state == State::Completed);

    // Pause pendant la réception, puis reprise.
    let original = add(json!({ "format": "mp4", "height": 720 }));
    wait(&manager, original, |d| d.received > 50_000);
    manager.pause(original);
    let paused = wait(&manager, original, |d| d.state == State::Paused);
    assert!(!paused.path.exists());
    manager.resume(original);

    let squeezed = add(json!({ "format": "mp4", "height": 360, "compression": { "codec": "h265", "crf": 31 }, "audio_kbps": 96 }));
    let sized = add(json!({ "format": "mp4", "height": 720, "compression": { "codec": "size", "mb": 1.0 }, "audio_kbps": 64 }));
    let music = add(json!({ "format": "mp3", "kbps": 192 }));
    let small = add(json!({ "format": "mp3", "kbps": 64, "mono": true }));
    // Annulé en route : rien ne doit rester.
    let dropped = add(json!({ "format": "mp3", "kbps": 320 }));
    manager.cancel(dropped, true);

    let check = |id: u64, name: &str, parts: &[&str]| {
        let info = done(id);
        assert_eq!(info.name, name);
        let text = describe(&ffmpeg, &info.path);
        for part in parts {
            assert!(text.contains(part), "{name} : {part:?} absent de\n{text}");
        }
        assert_eq!(info.total, Some(fs::metadata(&info.path).unwrap().len()));
        info.total.unwrap()
    };
    let kept = check(original, "clip (720p).mp4", &["Video: h264", "1280x720", "Audio: aac", "Duration: 00:00:10"]);
    let less = check(squeezed, "clip (360p).mp4", &["Video: hevc", "hvc1", "640x360", "Audio: aac"]);
    assert!(less < kept);
    let size = check(sized, "clip (720p) (1).mp4", &["Video: h264", "1280x720"]);
    assert!((600_000..=1_060_000).contains(&size), "taille visée 1 Mo : {size}");
    check(music, "clip.mp3", &["Audio: mp3", "192 kb/s", "title           : clip"]);
    check(small, "clip (1).mp3", &["Audio: mp3", "64 kb/s", "mono"]);

    let start = Instant::now();
    while fs::read_dir(dir.join("etat/media")).unwrap().count() > 0 {
        assert!(start.elapsed() < Duration::from_secs(5), "fichiers de travail restés");
        thread::sleep(Duration::from_millis(50));
    }
    manager.shutdown();
    let _ = fs::remove_dir_all(dir);
}

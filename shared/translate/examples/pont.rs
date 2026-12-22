//! Côté Rust de l'essai dans un vrai navigateur (`tests/essai.mjs`) : sert la
//! page du traducteur comme le moteur de TitanFox, installe les modèles et
//! rend les scripts et décisions du shell.
//!
//!   pont <profil> <liste des modèles> <adresse des fichiers>

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;

use serde_json::{Value, json};
use titanfox_translate::{self as translate, PageMessage, Served, Store, TranslatorReply};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [profile, records, files] = args.as_slice() else { panic!("pont <profil> <liste> <fichiers>") };
    let store = Arc::new(Store::with_source(profile.as_ref(), records, files));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    println!("{}", listener.local_addr().unwrap().port());
    for stream in listener.incoming().flatten() {
        let store = store.clone();
        std::thread::spawn(move || answer(stream, &store));
    }
}

fn answer(mut stream: TcpStream, store: &Store) {
    let mut reader = BufReader::new(stream.try_clone().unwrap());
    let mut line = String::new();
    let _ = reader.read_line(&mut line);
    let path = line.split(' ').nth(1).unwrap_or_default().to_owned();
    let mut length = 0;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).unwrap_or(0) <= 2 {
            break;
        }
        if let Some(value) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            length = value.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length];
    let _ = reader.read_exact(&mut body);
    let served = match path.strip_prefix("/__shell/") {
        Some(command) => {
            let value = shell(command, serde_json::from_slice(&body).unwrap_or_default(), store);
            Some(Served { content_type: "application/json", bytes: value.to_string().into_bytes().into() })
        },
        None => translate::serve(store.dir(), &path),
    };
    let (status, content_type, bytes) = match served {
        Some(served) => ("200 OK", served.content_type, served.bytes),
        None => ("404 Not Found", "text/plain", Vec::new().into()),
    };
    let _ = write!(stream, "HTTP/1.1 {status}\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", bytes.len());
    let _ = stream.write_all(&bytes);
}

fn shell(command: &str, body: Value, store: &Store) -> Value {
    let text = |key: &str| body[key].as_str().unwrap_or_default().to_owned();
    match command {
        "installer" => match store.install(&text("de"), &text("vers")) {
            Ok(()) => json!({ "modeles": store.ready(&text("de"), &text("vers")), "installes": store.installed().len() }),
            Err(error) => json!({ "erreur": error }),
        },
        "annoncer" => json!({ "octets": store.missing_bytes(&text("de"), &text("vers")) }),
        "detecter" => json!({ "script": translate::DETECT_SCRIPT }),
        "commencer" => json!({ "script": translate::start_script(body["page"].as_u64().unwrap_or(1), &text("de"), &text("vers")) }),
        "original" => json!({ "script": translate::ORIGINAL_SCRIPT }),
        "message" => match text("corps").strip_prefix(translate::PAGE_PREFIX).and_then(PageMessage::parse) {
            Some(PageMessage::Langue { annonce, extrait, refus }) => {
                json!({ "langue": translate::page_language(&annonce, &extrait), "refus": refus, "lettres": extrait.len() })
            },
            Some(PageMessage::Lot { page, lot, textes }) => {
                json!({ "travail": translate::Job { onglet: 1, page, lot, modeles: Vec::new(), textes } })
            },
            Some(PageMessage::Etat { faites, reste, .. }) => json!({ "faites": faites, "reste": reste }),
            Some(PageMessage::Erreur { .. }) => json!({ "erreur": true }),
            None => json!({ "refuse": true }),
        },
        "resultat" => match serde_json::from_value::<TranslatorReply>(body) {
            Ok(reply) if reply.pret => json!({ "pret": true }),
            Ok(reply) => json!({ "script": translate::result_script(&reply), "erreur": reply.erreur }),
            Err(error) => json!({ "erreur": error.to_string() }),
        },
        _ => Value::Null,
    }
}

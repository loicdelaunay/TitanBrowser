//! Pont pour essayer les notifications des sites hors de TitanFox, dans un
//! Chromium piloté (voir `tests/essai-notifications.mjs`), avec la vraie
//! lecture des messages.
//!
//!   cargo run -p titanfox-pages --example pont_notifications
//!
//! Première ligne écrite : `{"script", "private"}` (site « autorise.test »
//! déjà autorisé, « refuse.test » déjà refusé). Ensuite, une ligne lue
//! `{"body"}` donne le message compris, `{"permission"}` et `{"event", "id"}`
//! le script à lancer dans la page.

use std::io::{BufRead, Write};

use serde_json::{Value, json};
use titanfox_pages::notifications::{self as notify, Event, PageMessage, Permission};

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    let script = notify::document_script([("https://autorise.test", true), ("https://refuse.test", false)]);
    writeln!(out, "{}", json!({ "script": script, "private": notify::private_script() }))?;
    for line in std::io::stdin().lock().lines() {
        let ask: Value = serde_json::from_str(&line?).unwrap_or_default();
        let answer = if let Some(name) = ask["permission"].as_str() {
            json!({ "script": notify::permission_script(match name {
                "granted" => Permission::Granted,
                "denied" => Permission::Denied,
                _ => Permission::Default,
            }) })
        } else if let Some(event) = ask["event"].as_str().and_then(Event::from_name) {
            json!({ "script": notify::event_script(ask["id"].as_u64().unwrap_or(0), event) })
        } else {
            json!({ "message": ask["body"].as_str().and_then(|body| body.strip_prefix(notify::MESSAGE_PREFIX)).and_then(notify::parse).map(show) })
        };
        writeln!(out, "{answer}")?;
        out.flush()?;
    }
    Ok(())
}

fn show(message: PageMessage) -> Value {
    match message {
        PageMessage::Ask => json!({ "kind": "ask" }),
        PageMessage::Close(id) => json!({ "kind": "close", "id": id }),
        PageMessage::Show(n) => json!({
            "kind": "show", "id": n.id, "title": n.title, "body": n.body, "tag": n.tag, "icon": n.icon,
            "silent": n.silent, "renotify": n.renotify, "sticky": n.sticky,
        }),
    }
}

//! Pont pour essayer le script des mots de passe hors de TitanFox, dans un
//! Chromium piloté (voir `tests/essai-mots-de-passe.mjs`), avec la vraie
//! lecture des messages et le vrai script de remplissage.
//!
//!   cargo run -p titanfox-pages --example pont_passwords
//!
//! Première ligne écrite : `{"script", "private", "stop"}`. Ensuite, une ligne
//! lue `{"body"}` donne le message compris (`{"message"}`, `null` s'il est
//! refusé) et une ligne `{"fill": {"origin", "field", "username",
//! "password"}}` donne `{"script"}`. Les mots de passe sont fictifs.

use std::io::{BufRead, Write};

use serde_json::{Value, json};
use titanfox_ipc::Secret;
use titanfox_pages::passwords::{self, PageMessage};

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "{}",
        json!({ "script": passwords::document_script(true), "private": passwords::document_script(false), "stop": passwords::STOP_SCRIPT })
    )?;
    for line in std::io::stdin().lock().lines() {
        let ask: Value = serde_json::from_str(&line?).unwrap_or_default();
        let answer = if let Some(fill) = ask.get("fill") {
            let text = |key: &str| fill.get(key).and_then(Value::as_str);
            let password = text("password").map(Secret::from);
            let field = fill["field"].as_u64().unwrap_or(0) as u32;
            json!({ "script": passwords::fill_script(text("origin").unwrap_or(""), field, text("username"), password.as_ref()).expose() })
        } else {
            json!({ "message": ask["body"].as_str().and_then(|body| body.strip_prefix(passwords::MESSAGE_PREFIX)).and_then(passwords::parse).map(show) })
        };
        writeln!(out, "{answer}")?;
        out.flush()?;
    }
    Ok(())
}

fn show(message: PageMessage) -> Value {
    match message {
        PageMessage::Focus(f) => json!({
            "kind": "focus", "field": f.field, "role": format!("{:?}", f.kind), "password": f.password, "username": f.username,
            "rect": [f.rect.x, f.rect.y, f.rect.width, f.rect.height],
        }),
        PageMessage::Blur => json!({ "kind": "blur" }),
        PageMessage::Username(name) => json!({ "kind": "user", "username": name }),
        PageMessage::Submit(s) => json!({
            "kind": "submit", "username": s.username, "password": s.password.expose(),
            "previous": s.previous.as_ref().map(Secret::expose), "new": s.new, "sure": s.sure,
        }),
        PageMessage::Gone => json!({ "kind": "gone" }),
        PageMessage::LoginShown => json!({ "kind": "login" }),
    }
}

//! Pont pour essayer un addon hors de TitanFox, dans n'importe quel
//! navigateur piloté (voir `tests/essai.mjs`).
//!
//!   cargo run -p titanfox-addons --example pont -- <données> [dossier d'addon, ou script .user.js]
//!
//! Première ligne écrite : `{"scripts": […]}`, à exécuter au début de chaque
//! document. Ensuite, une ligne lue `{"page": …, "body": …}` par message de
//! la page donne une ligne écrite `{"action": …, "script": …}`.

use std::io::{BufRead, Write};
use std::path::Path;

use serde_json::{Value, json};
use titanfox_addons::{Action, Addon, Context, MESSAGE_PREFIX, MediaAsk, Registry, States, Storage};

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let data = args.next().unwrap_or_else(|| "addons-essai".into());
    let data = Path::new(&data);
    let addons = match args.next() {
        Some(script) if script.ends_with(".user.js") => {
            vec![titanfox_addons::userscript::prepare(&std::fs::read_to_string(script)?, "")?.install(data)?]
        },
        Some(folder) => vec![Addon::read(Path::new(&folder))?],
        None => titanfox_addons::load(data).0,
    };
    let app = std::env::var_os("TITANFOX_APP").is_some();
    let mut states = match std::env::var("TITANFOX_TEST_STATES") {
        Ok(json) => serde_json::from_str::<States>(&json)?,
        Err(_) => States::new(),
    };
    let context = || Context { platform: "windows".into(), app, private: false };
    let mut registry = Registry::new(&addons, &states, context(), None);
    let storage = Storage::new(data);
    let mut out = std::io::stdout().lock();
    let mut workers = registry.workers();
    if let Ok(data) = std::env::var("TITANFOX_TEST_FOLLOW") {
        let value: Value = serde_json::from_str(&data)?;
        let url = value["url"].as_str().unwrap();
        let card = titanfox_addons::live::parse(value["card"].clone(), url)?.unwrap();
        workers.extend(registry.follow(addons[0].id(), url, &card));
    }
    writeln!(out, "{}", json!({ "scripts": registry.scripts(), "workers":workers }))?;
    for line in std::io::stdin().lock().lines() {
        let message: Value = serde_json::from_str(&line?)?;
        let body = message["body"].as_str().unwrap_or_default();
        let Some(body) = body.strip_prefix(MESSAGE_PREFIX) else { continue };
        let reply = match registry.handle(message["page"].as_str().unwrap_or_default(), body, &storage) {
            Action::Reply(script) => json!({ "action": "reply", "script": script }),
            Action::Fetch(request) => json!({ "action": "fetch", "script": request.run() }),
            Action::SaveSetting { addon, key, value } => {
                states.entry(addon).or_default().settings.insert(key.clone(), value.clone());
                registry = Registry::new(&addons, &states, context(), Some(&registry));
                json!({ "action": "setting", "key": key, "value": value, "script": registry.live_script() })
            },
            Action::OpenTab(url) => json!({ "action": "tab", "url": url }),
            Action::Toast(text) => json!({ "action": "toast", "text": text }),
            Action::Live { addon, card } => json!({ "action":"live", "addon":addon, "card":card, "text":card.as_ref().map(|c|&c.label) }),
            Action::Status { addon, text, step } => json!({ "action": "status", "addon": addon, "text": text, "step": step }),
            // Fausses réponses : les vraies viennent de titanfox-downloads.
            Action::Media { ask, reply, .. } => {
                // Refus joué par l'essai : `{ sans | avec : [raison, code] }`, sans ou avec la session.
                let key = match &ask {
                    MediaAsk::Info { session, .. } => if *session { "avec" } else { "sans" },
                    _ => "",
                };
                if let (Some(reason), Some(code)) = (message["refus"][key][0].as_str(), message["refus"][key][1].as_str()) {
                    writeln!(out, "{}", json!({ "action": "media", "session": key == "avec", "script": reply.refusal(reason, code) }))?;
                    out.flush()?;
                    continue;
                }
                let session = key == "avec";
                let answer = match &ask {
                    MediaAsk::Status => json!({ "ready": true, "received": 0, "total": 0 }),
                    MediaAsk::Info { .. } => message["info"].clone(),
                    MediaAsk::Download { .. } => json!(1),
                };
                let asked = match ask {
                    MediaAsk::Download { url, value } => json!({ "url": url, "value": value }),
                    _ => Value::Null,
                };
                json!({ "action": "media", "asked": asked, "session": session, "script": reply.script(Ok(answer)) })
            },
            Action::Ignore => json!({ "action": "ignore" }),
        };
        writeln!(out, "{reply}")?;
        out.flush()?;
    }
    Ok(())
}

//! Cartes natives, sans HTML ni ressources distantes. Chaque tâche garde
//! son propre document dans le moteur, sans accès au pont des onglets.
use crate::{Registry, enclose, js};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::Url;

#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Card {
    pub label: String,
    pub account: String,
    pub title: String,
    pub subtitle: String,
    pub body: String,
    pub badge: String,
    pub url: String,
    pub alert: bool,
    pub step: Option<u8>,
    pub follow: Option<Value>,
    /// Rectangles arrondis dans un carré de 100 unités, puis sur une bande de 300 × 48.
    pub icon: Vec<Shape>,
    pub graph: Vec<Shape>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Shape(pub u16, pub u16, pub u16, pub u16, pub u16, pub String);

fn clean(text: &mut String, max: usize) {
    *text =
        text.chars().filter(|c| !c.is_control() && !matches!(*c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')).take(max).collect();
}

pub fn parse(value: Value, source: &str) -> Result<Option<Box<Card>>> {
    if value.is_null() {
        return Ok(None);
    }
    let mut card: Card = serde_json::from_value(value)?;
    ensure!(card.step.is_none_or(|step| step <= 4));
    ensure!(card.follow.as_ref().is_none_or(|v| v.is_object() && js(v).len() <= 8192));
    clean(&mut card.label, 64);
    clean(&mut card.account, 120);
    clean(&mut card.title, 120);
    clean(&mut card.subtitle, 160);
    clean(&mut card.body, 240);
    clean(&mut card.badge, 4);
    ensure!(!card.label.trim().is_empty() && card.icon.len() + card.graph.len() <= 96);
    for (shapes, w, h) in [(&card.icon, 100, 100), (&card.graph, 300, 48)] {
        for Shape(x, y, width, height, r, color) in shapes {
            ensure!(*width > 0 && *height > 0 && x.saturating_add(*width) <= w && y.saturating_add(*height) <= h && *r <= 50);
            ensure!(color.len() == 6 && color.bytes().all(|c| c.is_ascii_hexdigit()));
        }
    }
    if !card.url.is_empty() {
        let target = Url::parse(&card.url)?;
        ensure!(
            target.scheme() == "https"
                && target.username().is_empty()
                && target.password().is_none()
                && target.origin() == Url::parse(source)?.origin()
                && card.url.len() <= 2048
        );
        card.url = target.into();
    }
    Ok(Some(Box::new(card)))
}

#[derive(Clone, Serialize)]
pub struct Worker {
    pub id: String,
    pub addon: String,
    pub url: String,
    pub script: String,
    pub pinned: bool,
}

impl Registry {
    pub fn workers(&self) -> Vec<Worker> {
        if self.context.private || self.context.app || !matches!(self.context.platform.as_str(), "windows" | "macos") {
            return vec![];
        }
        let mut jobs = vec![];
        for active in &self.active {
            if active.token.is_empty() {
                continue;
            }
            for job in &active.addon.manifest.background {
                if active.values.get(&job.when) != Some(&Value::Bool(true)) {
                    continue;
                }
                jobs.push(make_worker(active, &job.url, &job.js, None));
            }
        }
        jobs
    }

    pub fn can_follow(&self, addon: &str, address: &str) -> bool {
        !self.context.private
            && !self.context.app
            && matches!(self.context.platform.as_str(), "windows" | "macos")
            && self.find(addon).is_some_and(|active| {
                !active.token.is_empty() && active.addon.manifest.follow.is_some() && active.addon.manifest.runs_on(address)
            })
            && address.len() <= 4096
            && Url::parse(address).is_ok_and(|url| url.scheme() == "https" && url.username().is_empty() && url.password().is_none())
    }

    pub fn follow(&self, addon: &str, address: &str, card: &Card) -> Option<Worker> {
        if card.follow.is_none() || !self.can_follow(addon, address) {
            return None;
        }
        let active = self.find(addon)?;
        Some(make_worker(active, address, active.addon.manifest.follow.as_ref()?, Some(card)))
    }
}

fn make_worker(active: &crate::Active, url: &str, script_name: &str, initial: Option<&Card>) -> Worker {
    let code = enclose(&active.label, &active.addon.files[script_name]);
    let origin = Url::parse(url).unwrap().origin().ascii_serialization();
    let helper = include_str!("../assets/island.js");
    let script = format!(
        r#"(() => {{
        if (window !== top || location.origin !== {} || !window.ipc) return;
        const post = window.ipc.postMessage.bind(window.ipc);
        const stringify = JSON.stringify;
        const live = (card = null) => post('__TF_WORKER_ID__:' + stringify(card));
        {helper}
        const initial = {};
        const titan = Object.freeze({{ browser: Object.freeze({{live}}), settings: Object.freeze({}),
            initial, tools:island(live,initial), url: {}, fetch: window.fetch.bind(window) }});
        window.addEventListener('DOMContentLoaded', () => ({})(titan), {{once:true}});
    }})();"#,
        js(&origin),
        js(&initial),
        js(&active.values),
        js(&url),
        code
    );
    let id = crate::catalogue::digest(script.as_bytes());
    let script = script.replacen("__TF_WORKER_ID__", &id, 1);
    Worker { id, addon: active.addon.id().into(), url: url.to_owned(), script, pinned: initial.is_some() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn cards_are_local_bounded_and_plain() {
        let url = "https://mail.google.com/mail/u/0/";
        let card = json!({"label":"Nouveau\u{202e}", "url":url,"icon":[[0,0,100,100,50,"108afb"]]});
        assert_eq!(parse(card.clone(), url).unwrap().unwrap().label, "Nouveau");
        assert!(parse(card, "https://other.example/").is_err());
        assert!(parse(json!({"label":"test","url":"javascript:alert()"}), url).is_err());
        assert!(parse(json!({"label":"test","graph":[[0,0,301,1,1,"ffffff"]]}), url).is_err());
        assert!(parse(Value::Null, url).unwrap().is_none());
    }
    #[test]
    fn pins_require_an_enabled_addon_https_and_explicit_follow_data() {
        use crate::{Addon, Context, States};
        let addon = Addon::read(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/uber-eats")).unwrap();
        let addr = "https://www.ubereats.com/fr/orders/1";
        let card = Card { label: "Test".into(), follow: Some(json!({})), ..Default::default() };
        for private in [true, false] {
            let registry = Registry::new(
                std::slice::from_ref(&addon),
                &States::new(),
                Context { private, app: false, platform: "windows".into() },
                None,
            );
            assert_eq!(registry.follow(addon.id(), addr, &card).is_some(), !private);
            assert!(registry.follow(addon.id(), addr, &Card::default()).is_none());
            for url in ["https://other.example/", "http://www.ubereats.com/", "https://user@www.ubereats.com/"] {
                assert!(registry.follow(addon.id(), url, &card).is_none());
            }
        }
    }
    #[test]
    fn workers_need_native_consent_and_normal_windows() {
        use crate::{Addon, Context, States};
        let addon = Addon::read(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../addons/gmail-plus")).unwrap();
        let mut states = States::new();
        for (on, private, app, count) in
            [(false, false, false, 0), (true, true, false, 0), (true, false, true, 0), (true, false, false, 1)]
        {
            states.entry("gmail-plus".into()).or_default().settings.insert("account0".into(), json!(on));
            let registry =
                Registry::new(std::slice::from_ref(&addon), &states, Context { private, app, platform: "windows".into() }, None);
            assert_eq!(registry.workers().len(), count);
        }
    }
}

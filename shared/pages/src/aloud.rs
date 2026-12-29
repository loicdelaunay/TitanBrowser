//! Lecture à voix haute sur ordinateur : scripts exécutés dans la page par le
//! shell (`assets/aloud.js`), et ce que la page répond.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::reader::{LIBRARY, js};

const ALOUD: &str = include_str!("../assets/aloud.js");

/// Vitesses proposées.
pub const RATES: [f32; 8] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 2.5];

/// Réglages (clé `read_aloud`), propres à l'appareil : ses voix lui sont propres.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct AloudSettings {
    pub rate: f32,
    /// Voix choisie pour chaque langue (« fr »), par son identifiant.
    pub voices: BTreeMap<String, String>,
}

impl Default for AloudSettings {
    fn default() -> Self {
        Self { rate: 1.0, voices: BTreeMap::new() }
    }
}

/// Ce que rapporte la page. Texte d'une page : à n'afficher que tel quel.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum AloudMessage {
    Progress { at: usize, count: usize, playing: bool },
    /// Voix de la langue de la page ; `used` : celle qui lit.
    Voices { lang: String, voices: Vec<Voice>, used: String },
    Ended(bool),
    /// Rien n'a commencé : « texte » (rien à lire) ou « voix » (aucune sur
    /// l'ordinateur).
    Refused(String),
    /// Le moteur n'a pas pu lire (raison du moteur, en anglais).
    Failed(String),
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Voice {
    pub id: String,
    pub name: String,
    pub lang: String,
}

/// Lit un message de la page s'il porte le jeton de cette lecture.
pub fn parse_message(body: &str, token: &str) -> Option<AloudMessage> {
    let (given, json) = body.split_once(':')?;
    (!token.is_empty() && given == token).then(|| serde_json::from_str(json).ok())?
}

/// Commence la lecture ; la suite arrive par [`AloudMessage`]. Les moteurs ne
/// laissent parler qu'une page où l'utilisateur est intervenu : à lancer avec
/// un geste (`userGesture`) si le moteur le permet.
pub fn start_script(token: &str, settings: &AloudSettings) -> String {
    #[derive(Serialize)]
    struct Options<'a> {
        token: &'a str,
        rate: f32,
        voices: &'a BTreeMap<String, String>,
    }
    let options = Options { token, rate: settings.rate.clamp(0.5, 3.0), voices: &settings.voices };
    format!(
        "(() => {{ if (window.__tfAloud) window.__tfAloud.stop();\n\
         if (!window.__tfReader || !window.__tfReader.article) window.__tfReader = (() => {{ {}\nreturn tfReader; }})();\n\
         {ALOUD}\nwindow.__tfAloud = tfAloud; tfAloud.start({}); }})()",
        *LIBRARY,
        js(&options)
    )
}

/// Commande de la barre.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Toggle,
    Previous,
    Next,
    Rate(f32),
    Voice(String),
    Stop,
}

/// Réponse : vrai si une lecture est en cours dans la page.
pub fn command_script(command: &Command) -> String {
    let call = match command {
        Command::Toggle => "toggle()".to_owned(),
        Command::Previous => "move(-1)".to_owned(),
        Command::Next => "move(1)".to_owned(),
        Command::Rate(rate) => format!("rate({})", js(rate)),
        Command::Voice(id) => format!("voice({})", js(id)),
        Command::Stop => "stop()".to_owned(),
    };
    format!("(() => {{ const aloud = window.__tfAloud; if (!aloud || !aloud.active()) return false; aloud.{call}; return true; }})()")
}

/// La lecture tourne-t-elle encore dans cette page ?
pub const ACTIVE_SCRIPT: &str = "!!(window.__tfAloud && window.__tfAloud.active())";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_need_the_token() {
        let body = r#"abc:{"progress":{"at":2,"count":9,"playing":true}}"#;
        assert_eq!(parse_message(body, "abc"), Some(AloudMessage::Progress { at: 2, count: 9, playing: true }));
        assert_eq!(parse_message(body, "autre"), None);
        assert_eq!(parse_message(r#":{"ended":true}"#, ""), None);
        assert_eq!(parse_message(r#"abc:{"ended":true}"#, "abc"), Some(AloudMessage::Ended(true)));
        let voices = r#"abc:{"voices":{"lang":"fr","voices":[{"id":"v1","name":"Paul","lang":"fr-FR"}],"used":"v1"}}"#;
        assert!(matches!(parse_message(voices, "abc"), Some(AloudMessage::Voices { voices, .. }) if voices[0].name == "Paul"));
    }

    #[test]
    fn commands_are_quoted() {
        assert!(command_script(&Command::Voice("a\"b".into())).contains(r#"voice("a\"b")"#));
        assert!(command_script(&Command::Rate(1.25)).contains("rate(1.25)"));
        let script = start_script("t", &AloudSettings { rate: 9.0, ..Default::default() });
        assert!(script.contains(r#""token":"t","rate":3.0"#));
    }
}

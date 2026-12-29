//! Notifications des sites, pour les moteurs dont les pages n'ont pas l'API
//! `Notification` : la WebView d'Android et WebKit dans une application.
//!
//! Le script (`assets/notifications.js`) la fournit et parle au navigateur par
//! des messages `__tf_notify:` ; leur format est en tête du fichier. La page
//! peut les écrire elle-même : [`parse`] les borne, et c'est au navigateur de
//! vérifier, avec l'origine donnée par le moteur, que le site est autorisé
//! (autorisation `notifications`, comme sous Windows).
//!
//! Le navigateur ajoute [`document_script`] au début de chaque document, avec
//! les décisions déjà prises : la page lit `Notification.permission` sans
//! attendre. Il l'enregistre donc de nouveau quand une décision change.
//!
//! Seulement tant que la page est ouverte : pas de « push ».

use serde::Deserialize;
use serde_json::json;

/// Début des messages du script parmi ceux des pages.
pub const MESSAGE_PREFIX: &str = "__tf_notify:";
/// Un message plus long est ignoré sans être lu (icône en `data:` comprise).
pub const MAX_MESSAGE: usize = 128 * 1024;
/// Nom de l'autorisation dans la base (`permissions`), le même partout.
pub const PERMISSION: &str = "notifications";

const MAX_TITLE: usize = 300;
const MAX_BODY: usize = 2_000;
const MAX_ICON: usize = 32 * 1024;

const SCRIPT: &str = include_str!("../assets/notifications.js");

/// Réponse à une demande d'autorisation, telle que la page la lit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Permission {
    Granted,
    Denied,
    /// Pas encore demandée, ou question fermée sans réponse.
    Default,
}

impl Permission {
    /// Décision mémorisée pour un site.
    pub fn from_decision(allow: Option<bool>) -> Self {
        match allow {
            Some(true) => Self::Granted,
            Some(false) => Self::Denied,
            None => Self::Default,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::Denied => "denied",
            Self::Default => "default",
        }
    }
}

/// Ce qui arrive à une notification affichée.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Shown,
    /// Touchée : elle disparaît, et l'onglet revient au premier plan.
    Clicked,
    Closed,
    Failed,
}

impl Event {
    /// Nom de l'événement dans la page ; `None` : inconnu.
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "show" => Self::Shown,
            "click" => Self::Clicked,
            "close" => Self::Closed,
            "error" => Self::Failed,
            _ => return None,
        })
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Shown => "show",
            Self::Clicked => "click",
            Self::Closed => "close",
            Self::Failed => "error",
        }
    }
}

/// Script de chaque document. `decisions` : sites déjà autorisés ou refusés
/// (« https://exemple.fr », comme dans la base). La liste reste dans un
/// argument que les pages ne peuvent pas relire. En navigation privée,
/// utiliser [`private_script`].
pub fn document_script<'a>(decisions: impl IntoIterator<Item = (&'a str, bool)>) -> String {
    let known: serde_json::Map<_, _> = decisions
        .into_iter()
        .map(|(origin, allow)| (origin.to_owned(), json!(Permission::from_decision(Some(allow)).as_str())))
        .collect();
    let known = serde_json::Value::Object(known);
    format!("{SCRIPT}(((d) => (Object.hasOwn(d, location.origin) ? d[location.origin] : 'default'))({known}));")
}

/// Script des onglets privés : tout y est refusé, sans rien demander.
pub fn private_script() -> String {
    format!("{SCRIPT}('denied');")
}

/// Répond à la page, ou lui dit qu'une décision a changé dans les réglages.
pub fn permission_script(permission: Permission) -> String {
    format!("try {{ window.__tfNotifications && window.__tfNotifications.permission('{}'); }} catch (_) {{}}", permission.as_str())
}

/// Rapporte à la page ce qui arrive à sa notification `id`.
pub fn event_script(id: u64, event: Event) -> String {
    format!("try {{ window.__tfNotifications && window.__tfNotifications.event({id}, '{}'); }} catch (_) {{}}", event.as_str())
}

/// Notification à montrer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Notice {
    /// Numéro à rendre à la page ([`event_script`]).
    pub id: u64,
    pub title: String,
    pub body: String,
    /// Remplace la précédente du même site avec la même étiquette ; vide : aucune.
    pub tag: String,
    /// Adresse http(s) ou `data:` ; vide si absente.
    pub icon: String,
    pub silent: bool,
    /// Une notification qui en remplace une autre se signale de nouveau.
    pub renotify: bool,
    /// Reste affichée jusqu'à ce qu'on y touche.
    pub sticky: bool,
}

/// Message du script des pages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PageMessage {
    /// La page demande l'autorisation : répondre par [`permission_script`].
    Ask,
    Show(Notice),
    Close(u64),
}

#[derive(Deserialize)]
struct Raw {
    k: String,
    #[serde(default)]
    i: u64,
    #[serde(default)]
    t: String,
    #[serde(default)]
    b: String,
    #[serde(default)]
    g: String,
    #[serde(default)]
    c: String,
    #[serde(default)]
    s: bool,
    #[serde(default)]
    r: bool,
    #[serde(default)]
    q: bool,
}

/// Lit un message (sans son préfixe) ; `None` s'il est mal formé ou démesuré.
pub fn parse(body: &str) -> Option<PageMessage> {
    if body.len() > MAX_MESSAGE {
        return None;
    }
    let raw: Raw = serde_json::from_str(body).ok()?;
    Some(match raw.k.as_str() {
        "ask" => PageMessage::Ask,
        "close" => PageMessage::Close(raw.i),
        "show" => PageMessage::Show(Notice {
            id: raw.i,
            title: clean(&raw.t, MAX_TITLE, false),
            body: clean(&raw.b, MAX_BODY, true),
            tag: raw.g.chars().take(MAX_TITLE).collect(),
            icon: Some(raw.c).filter(|c| c.len() <= MAX_ICON && is_image_address(c)).unwrap_or_default(),
            silent: raw.s,
            renotify: raw.r,
            sticky: raw.q,
        }),
        _ => return None,
    })
}

fn is_image_address(text: &str) -> bool {
    ["https://", "http://", "data:image/"].iter().any(|start| text.starts_with(start))
}

/// Texte affichable : borné, sans caractère de contrôle ni marque de direction
/// (qui ferait passer le nom d'un site pour celui d'un autre).
fn clean(text: &str, max: usize, lines: bool) -> String {
    text.chars()
        .map(|c| if c == '\n' || c == '\r' || c == '\t' { if lines && c == '\n' { '\n' } else { ' ' } } else { c })
        .filter(|&c| c == '\n' || !(c.is_control() || matches!(c, '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')))
        .take(max)
        .collect::<String>()
        .trim()
        .to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_read_and_bounded() {
        assert_eq!(parse(r#"{"k":"ask"}"#), Some(PageMessage::Ask));
        assert_eq!(parse(r#"{"k":"close","i":7}"#), Some(PageMessage::Close(7)));
        let show = r#"{"k":"show","i":12,"t":" Nouveau\nmessage ","b":"Ligne 1\nLigne 2","g":"a","c":"https://a.fr/i.png","s":false,"r":true,"q":false}"#;
        let Some(PageMessage::Show(notice)) = parse(show) else { panic!("illisible") };
        assert_eq!((notice.id, notice.title.as_str(), notice.body.as_str()), (12, "Nouveau message", "Ligne 1\nLigne 2"));
        assert!(notice.renotify && !notice.silent && !notice.sticky);
        assert_eq!(notice.icon, "https://a.fr/i.png");

        // Démesuré, déguisé, icône d'ailleurs.
        let hostile = json!({ "k": "show", "i": 1, "t": "x".repeat(5_000), "b": "a\u{202E}b\u{0}", "c": "file:///etc/passwd" }).to_string();
        let Some(PageMessage::Show(notice)) = parse(&hostile) else { panic!("illisible") };
        assert_eq!(notice.title.len(), MAX_TITLE);
        assert_eq!(notice.body, "ab");
        assert_eq!(notice.icon, "");
        assert!(parse(&" ".repeat(MAX_MESSAGE + 1)).is_none());
        for body in ["", "null", "[]", "{}", r#"{"k":1}"#, r#"{"k":"push"}"#, r#"{"k":"show","i":-1}"#, r#"{"k":"show","t":["x"]}"#] {
            assert_eq!(parse(body), None, "{body}");
        }
    }

    #[test]
    fn scripts_quote_the_decisions() {
        let script = document_script([("https://a.fr", true), ("https://b.fr'\"</script>", false)]);
        assert!(script.contains(r#""https://a.fr":"granted""#));
        assert!(script.contains(r#""https://b.fr'\"</script>":"denied""#));
        assert!(private_script().ends_with("('denied');"));
        assert!(SCRIPT.contains(MESSAGE_PREFIX));
        assert!(event_script(3, Event::Clicked).contains("event(3, 'click')"));
        assert!(permission_script(Permission::from_decision(None)).contains("permission('default')"));
        assert_eq!(Event::from_name("close"), Some(Event::Closed));
        assert_eq!(Event::from_name("'); alert(1"), None);
    }
}

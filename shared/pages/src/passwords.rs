//! Gestionnaire de mots de passe, côté pages : le script qui surveille les
//! formulaires de connexion (`assets/passwords.js`), la lecture de ses
//! messages et le script qui remplit un formulaire.
//!
//! Le script tourne dans la page : elle peut écrire ces messages elle-même.
//! [`parse`] les traite comme hostiles (taille bornée, champs vérifiés), et
//! l'origine d'une page vient toujours du moteur, jamais d'un message.

use serde::Deserialize;
use serde_json::json;
use titanfox_ipc::Secret;

/// Début des messages du script parmi ceux des pages.
pub const MESSAGE_PREFIX: &str = "__tf_pw:";
/// Un message plus long est ignoré sans être lu.
pub const MAX_MESSAGE: usize = 16 * 1024;
/// Longueur maximale d'un identifiant et d'un mot de passe, en octets.
pub const MAX_USERNAME: usize = 512;
pub const MAX_PASSWORD: usize = 4096;

const SCRIPT: &str = include_str!("../assets/passwords.js");

/// Script des pages ; `capture` : il rapporte aussi les identifiants envoyés
/// (jamais en navigation privée). Relancé dans une page où il tourne déjà, il
/// ne fait que changer ce réglage.
pub fn document_script(capture: bool) -> String {
    format!("{SCRIPT}({capture});")
}

/// Arrête le script des pages ouvertes (gestionnaire désactivé).
pub const STOP_SCRIPT: &str = "try { if (window.__tfPasswords) window.__tfPasswords.stop(); } catch (_) {}";

/// Origine (« https://exemple.fr:8443 ») d'une adresse web ; `None` pour toute
/// autre adresse. Même écriture que `location.origin` dans les pages.
pub fn web_origin(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host().is_some()).then(|| url.origin().ascii_serialization())
}

/// Script de remplissage. Il s'exécute un peu après la demande : la page a pu
/// changer entre-temps. Il vérifie donc d'abord que le document est toujours
/// de l'origine `origin`, avec des propriétés que la page ne peut pas
/// redéfinir (`window.top`, `location`), avant de toucher au mot de passe.
pub fn fill_script(origin: &str, field: u32, username: Option<&str>, password: Option<&Secret>) -> Secret {
    let data = json!({ "u": username, "p": password.map(Secret::expose) });
    let script = format!(
        "((o, f, d) => {{ if (window.top !== window || location.origin !== o) return; \
         const p = window.__tfPasswords; if (p) p.fill(f, d); }})({}, {field}, {data});",
        json!(origin)
    );
    if let serde_json::Value::Object(mut fields) = data
        && let Some(serde_json::Value::String(text)) = fields.remove("p")
    {
        // Efface la copie du mot de passe.
        drop(Secret::new(text));
    }
    script.into()
}

/// Rôle du champ qui a le focus.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    /// L'identifiant d'une connexion.
    User,
    /// Le mot de passe d'une connexion.
    Current,
    /// Le nouveau mot de passe d'une inscription ou d'un changement.
    New,
}

/// Place d'un champ dans la page, en pixels CSS.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Champ de connexion qui a le focus.
#[derive(Clone, Debug, PartialEq)]
pub struct Focus {
    /// Numéro du champ, à rendre à la page pour le remplir.
    pub field: u32,
    pub kind: FieldKind,
    /// Le formulaire a aussi un champ de mot de passe à remplir.
    pub password: bool,
    /// Longueur maximale que le champ accepte (0 : sans limite).
    pub max_length: u32,
    /// Identifiant déjà saisi (inscription).
    pub username: String,
    pub rect: FieldRect,
}

/// Identifiants envoyés par un formulaire.
#[derive(Clone, Debug, PartialEq)]
pub struct Submission {
    pub username: String,
    pub password: Secret,
    /// Mot de passe actuel, quand le formulaire le change.
    pub previous: Option<Secret>,
    /// Inscription ou changement de mot de passe.
    pub new: bool,
    /// Formulaire vraiment envoyé, et non un simple clic sur un bouton.
    pub sure: bool,
}

/// Message du script des pages.
#[derive(Clone, Debug, PartialEq)]
pub enum PageMessage {
    Focus(Focus),
    Blur,
    /// Première étape d'une connexion : l'identifiant seul.
    Username(String),
    Submit(Submission),
    /// Le formulaire envoyé a disparu sans changement de page.
    Gone,
    /// La page qui vient de s'ouvrir demande un mot de passe.
    LoginShown,
}

#[derive(Deserialize)]
struct RawFocus {
    f: u32,
    t: FieldKind,
    p: bool,
    #[serde(default)]
    m: f64,
    #[serde(default)]
    u: String,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Deserialize)]
struct RawSubmit {
    u: String,
    p: Secret,
    #[serde(default)]
    o: Secret,
    n: bool,
    s: bool,
}

#[derive(Deserialize)]
struct Kind<'a> {
    #[serde(borrow)]
    k: std::borrow::Cow<'a, str>,
}

#[derive(Deserialize)]
struct RawUser {
    u: String,
}

/// Lit un message (sans son préfixe) ; `None` s'il est mal formé, démesuré ou
/// incohérent. L'erreur n'est pas rapportée : elle pourrait citer son contenu.
pub fn parse(body: &str) -> Option<PageMessage> {
    if body.len() > MAX_MESSAGE {
        return None;
    }
    let kind: Kind = serde_json::from_str(body).ok()?;
    Some(match kind.k.as_ref() {
        "blur" => PageMessage::Blur,
        "gone" => PageMessage::Gone,
        "login" => PageMessage::LoginShown,
        "focus" => {
            let raw: RawFocus = serde_json::from_str(body).ok()?;
            PageMessage::Focus(Focus {
                field: raw.f,
                kind: raw.t,
                password: raw.p,
                max_length: if raw.m.is_finite() { raw.m.clamp(0., 100_000.) as u32 } else { 0 },
                // Facultatif : un identifiant illisible est seulement oublié.
                username: clean_username(&raw.u).unwrap_or_default(),
                rect: FieldRect {
                    x: coordinate(raw.x)?,
                    y: coordinate(raw.y)?,
                    width: size(raw.w)?,
                    height: size(raw.h)?,
                },
            })
        },
        "user" => {
            let raw: RawUser = serde_json::from_str(body).ok()?;
            PageMessage::Username(clean_username(&raw.u).filter(|name| !name.is_empty())?)
        },
        "submit" => {
            let raw: RawSubmit = serde_json::from_str(body).ok()?;
            PageMessage::Submit(Submission {
                username: clean_username(&raw.u)?,
                password: Some(raw.p).filter(valid_password)?,
                previous: Some(raw.o).filter(valid_password),
                new: raw.n,
                sure: raw.s,
            })
        },
        _ => return None,
    })
}

/// Identifiant acceptable : court, sur une ligne, sans caractère de contrôle
/// ni marque de direction (qui en déguiserait l'affichage).
pub fn clean_username(text: &str) -> Option<String> {
    let text = text.trim();
    let hidden = |c: char| {
        c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
    };
    (text.len() <= MAX_USERNAME && !text.contains(hidden)).then(|| text.to_owned())
}

/// Mot de passe acceptable : ni vide, ni démesuré, sur une seule ligne.
pub fn valid_password(password: &Secret) -> bool {
    let text = password.expose();
    !text.is_empty() && text.len() <= MAX_PASSWORD && !text.contains(['\0', '\n', '\r'])
}

fn coordinate(value: f64) -> Option<f32> {
    (value.is_finite() && value.abs() <= 100_000.).then_some(value as f32)
}

fn size(value: f64) -> Option<f32> {
    (value.is_finite() && (1. ..=20_000.).contains(&value)).then_some(value as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn well_formed_messages_are_read() {
        let focus = r#"{"k":"focus","f":3,"t":"current","p":true,"m":0,"u":"","x":10,"y":20.5,"w":200,"h":32}"#;
        assert_eq!(
            parse(focus),
            Some(PageMessage::Focus(Focus {
                field: 3,
                kind: FieldKind::Current,
                password: true,
                max_length: 0,
                username: String::new(),
                rect: FieldRect { x: 10., y: 20.5, width: 200., height: 32. },
            }))
        );
        let submit = r#"{"k":"submit","u":" camille@exemple.fr ","p":"s3cret é","o":"","n":false,"s":true}"#;
        let Some(PageMessage::Submit(submission)) = parse(submit) else { panic!("envoi illisible") };
        assert_eq!(submission.username, "camille@exemple.fr");
        assert_eq!(submission.password.expose(), "s3cret é");
        assert_eq!(submission.previous, None);
        assert_eq!(parse(r#"{"k":"user","u":"camille"}"#), Some(PageMessage::Username("camille".into())));
        assert_eq!(parse(r#"{"k":"blur"}"#), Some(PageMessage::Blur));
        assert_eq!(parse(r#"{"k":"gone"}"#), Some(PageMessage::Gone));
        assert_eq!(parse(r#"{"k":"login"}"#), Some(PageMessage::LoginShown));
    }

    #[test]
    fn hostile_messages_are_refused() {
        let submit = |user: &str, password: &str| {
            parse(&json!({ "k": "submit", "u": user, "p": password, "o": "", "n": false, "s": true }).to_string())
        };
        assert!(submit("a", "b").is_some());
        // Vides, démesurés, sur plusieurs lignes, déguisés.
        assert!(submit("a", "").is_none());
        assert!(submit("a", &"x".repeat(MAX_PASSWORD + 1)).is_none());
        assert!(submit(&"x".repeat(MAX_USERNAME + 1), "b").is_none());
        assert!(submit("a\nb", "c").is_none());
        assert!(submit("a", "b\nc").is_none());
        assert!(submit("a\0", "c").is_none());
        assert!(submit("camille\u{202E}rf.elpmexe", "c").is_none());
        assert!(parse(&" ".repeat(MAX_MESSAGE + 1)).is_none());
        // Mal formés, d'un autre type, inconnus.
        for body in [
            "", "null", "[]", "42", "{", "{}", r#"{"k":1}"#, r#"{"k":"fill","p":"x"}"#, r#"{"k":"focus"}"#,
            r#"{"k":"submit","u":"a","p":["x"],"n":true,"s":true}"#,
            r#"{"k":"focus","f":-1,"t":"current","p":true,"x":0,"y":0,"w":10,"h":10}"#,
            r#"{"k":"focus","f":1,"t":"admin","p":true,"x":0,"y":0,"w":10,"h":10}"#,
            r#"{"k":"focus","f":1,"t":"user","p":true,"x":1e300,"y":0,"w":10,"h":10}"#,
            r#"{"k":"focus","f":1,"t":"user","p":true,"x":0,"y":0,"w":0,"h":10}"#,
            r#"{"k":"focus","f":1,"t":"user","p":true,"x":0,"y":0,"w":1e9,"h":10}"#,
            r#"{"k":"user","u":"  "}"#,
        ] {
            assert_eq!(parse(body), None, "{body}");
        }
    }

    #[test]
    fn debug_hides_what_a_page_sent() {
        let message = parse(r#"{"k":"submit","u":"a","p":"tres-secret","o":"ancien-secret","n":true,"s":true}"#).unwrap();
        let text = format!("{message:?}");
        assert!(!text.contains("secret\"") && !text.contains("tres-secret") && !text.contains("ancien-secret"), "{text}");
    }

    #[test]
    fn origins_come_from_web_addresses_only() {
        assert_eq!(web_origin("https://exemple.fr/connexion?x=1#y").as_deref(), Some("https://exemple.fr"));
        assert_eq!(web_origin("https://EXEMPLE.fr:443/").as_deref(), Some("https://exemple.fr"));
        assert_eq!(web_origin("http://localhost:3000/").as_deref(), Some("http://localhost:3000"));
        assert_eq!(web_origin("https://moi:secret@exemple.fr/").as_deref(), Some("https://exemple.fr"));
        // Mêmes noms que ceux des pages : punycode.
        assert_eq!(web_origin("https://bücher.example/").as_deref(), Some("https://xn--bcher-kva.example"));
        for url in ["about:blank", "data:text/html,x", "file:///c:/x.html", "chrome-extension://abc/x", "titanfox://settings", "", "exemple.fr"] {
            assert_eq!(web_origin(url), None, "{url}");
        }
    }

    #[test]
    fn the_fill_script_quotes_its_values() {
        let script = fill_script("https://exemple.fr", 7, Some("a\"b"), Some(&Secret::new("p');alert('x\\\u{2028}")));
        let text = script.expose();
        assert!(text.contains(r#""https://exemple.fr", 7,"#), "{text}");
        assert!(text.contains(r#""a\"b""#));
        assert!(text.contains(r#""p');alert('x\\"#));
        // L'origine est vérifiée avant tout le reste.
        assert!(text.find("location.origin !== o").unwrap() < text.find("__tfPasswords").unwrap());
        assert!(fill_script("https://a.fr", 1, Some("x"), None).expose().contains(r#""p":null"#));
    }

    #[test]
    fn the_page_script_never_asks_what_is_known() {
        // Seuls sens : page → navigateur, et le remplissage demandé.
        assert!(document_script(true).ends_with("(true);"));
        assert!(document_script(false).ends_with("(false);"));
        assert!(SCRIPT.contains(MESSAGE_PREFIX));
        assert!(!SCRIPT.contains("addEventListener('message'"));
    }
}

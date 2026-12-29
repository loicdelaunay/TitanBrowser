//! Adresses et cartes bancaires, côté pages : le script qui reconnaît les
//! champs (`assets/forms.js`), la lecture de ses messages, le script qui
//! remplit un formulaire, et ce qu'on garde d'une adresse ([`address`]) ou
//! d'une carte ([`card`]).
//!
//! Le script tourne dans la page : elle peut écrire ces messages elle-même.
//! [`parse`] les traite comme hostiles (taille bornée, champs vérifiés).
//! L'origine de la page et celle du cadre viennent toujours du moteur, jamais
//! d'un message.

pub mod address;
pub mod card;
pub mod countries;

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::json;
use titanfox_ipc::{FramePlace, Secret};

pub use self::address::Address;
pub use self::card::{Card, CardDraft};
use crate::passwords::FieldRect;

/// Début des messages du script parmi ceux des pages.
pub const MESSAGE_PREFIX: &str = "__tf_form:";
/// Un message plus long est ignoré sans être lu.
pub const MAX_MESSAGE: usize = 16 * 1024;

const SCRIPT: &str = include_str!("../assets/forms.js");

/// Script des pages et de leurs cadres. `capture` : il rapporte aussi ce que
/// les formulaires envoient (jamais en navigation privée). Relancé dans une
/// page où il tourne déjà, il ne fait que changer ces réglages.
pub fn document_script(addresses: bool, cards: bool, capture: bool) -> String {
    format!("{SCRIPT}({});", json!({ "addresses": addresses, "cards": cards, "capture": capture }))
}

/// Arrête le script des pages ouvertes (tout est désactivé).
pub const STOP_SCRIPT: &str = "try { if (window.__tfForms) window.__tfForms.stop(); } catch (_) {}";

/// Demande à la page principale la place du cadre d'un autre site qui a le
/// focus ; réponse à lire avec [`frame_place`].
pub const FRAME_PLACE_SCRIPT: &str = "(() => { try { return window.__tfForms.framePlace(); } catch (_) { return null; } })()";

/// Réponse à [`FRAME_PLACE_SCRIPT`], en JSON (WebView2) ou telle quelle
/// (WebKit) ; `None` : cadre introuvable ou invisible.
pub fn frame_place(answer: &str) -> Option<FramePlace> {
    let text = serde_json::from_str::<String>(answer).unwrap_or_else(|_| answer.to_owned());
    let [x, y, width, height, scale]: [f64; 5] = serde_json::from_str(&text).ok()?;
    let place = FramePlace { x: coordinate(x)?, y: coordinate(y)?, width: size(width)?, height: size(height)?, scale: scale as f32 };
    (0.05..=20.).contains(&scale).then_some(place)
}

/// Script de remplissage. La page a pu changer depuis la demande : il vérifie
/// d'abord que le document où il s'exécute (page principale ou cadre) est
/// toujours de l'origine `origin`, avec des propriétés que la page ne peut pas
/// redéfinir. `values` : le JSON d'[`Address::values`] ou de [`Card::values`].
pub fn fill_script(origin: &str, frame: bool, field: u32, values: &Secret) -> Secret {
    // JSON relu, jamais recopié tel quel dans un script.
    let values = if serde_json::from_str::<serde::de::IgnoredAny>(values.expose()).is_ok() { values.expose() } else { "{}" };
    format!(
        "((o, f, d) => {{ if ((window.top !== window) !== {frame} || location.origin !== o) return; \
         const p = window.__tfForms; if (p) p.fill(f, d); }})({}, {field}, {values});",
        json!(origin)
    )
    .into()
}

/// Site assez sûr pour une carte : https, ou cet ordinateur.
pub fn is_secure(origin: &str) -> bool {
    let Ok(url) = url::Url::parse(origin) else { return false };
    match url.scheme() {
        "https" => true,
        "http" => match url.host() {
            Some(url::Host::Domain(name)) => name == "localhost" || name.ends_with(".localhost"),
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            None => false,
        },
        _ => false,
    }
}

/// Nature d'un champ, écrite comme l'attribut `autocomplete`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "kebab-case")]
pub enum Token {
    Name,
    GivenName,
    FamilyName,
    Organization,
    StreetAddress,
    #[serde(rename = "address-line1")]
    AddressLine1,
    #[serde(rename = "address-line2")]
    AddressLine2,
    PostalCode,
    #[serde(rename = "address-level2")]
    City,
    #[serde(rename = "address-level1")]
    Region,
    Country,
    #[serde(rename = "tel")]
    Phone,
    Email,
    #[serde(rename = "cc-name")]
    CardName,
    #[serde(rename = "cc-number")]
    CardNumber,
    #[serde(rename = "cc-exp")]
    CardExpiry,
    #[serde(rename = "cc-exp-month")]
    CardMonth,
    #[serde(rename = "cc-exp-year")]
    CardYear,
    #[serde(rename = "cc-type")]
    CardType,
}

impl Token {
    pub fn name(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::GivenName => "given-name",
            Self::FamilyName => "family-name",
            Self::Organization => "organization",
            Self::StreetAddress => "street-address",
            Self::AddressLine1 => "address-line1",
            Self::AddressLine2 => "address-line2",
            Self::PostalCode => "postal-code",
            Self::City => "address-level2",
            Self::Region => "address-level1",
            Self::Country => "country",
            Self::Phone => "tel",
            Self::Email => "email",
            Self::CardName => "cc-name",
            Self::CardNumber => "cc-number",
            Self::CardExpiry => "cc-exp",
            Self::CardMonth => "cc-exp-month",
            Self::CardYear => "cc-exp-year",
            Self::CardType => "cc-type",
        }
    }

    /// Ce que l'utilisateur lit : « Remplira : nom, rue, ville ».
    fn label(self) -> &'static str {
        match self {
            Self::Name | Self::GivenName | Self::FamilyName => "nom",
            Self::Organization => "société",
            Self::StreetAddress | Self::AddressLine1 | Self::AddressLine2 => "rue",
            Self::PostalCode => "code postal",
            Self::City => "ville",
            Self::Region => "région",
            Self::Country => "pays",
            Self::Phone => "téléphone",
            Self::Email => "e-mail",
            Self::CardName => "titulaire",
            Self::CardNumber => "numéro",
            Self::CardExpiry | Self::CardMonth | Self::CardYear => "date d'expiration",
            Self::CardType => "type de carte",
        }
    }

    pub fn is_card(self) -> bool {
        self >= Self::CardName
    }
}

/// Noms des champs que recevra la page, sans doublon, dans l'ordre.
pub fn labels(tokens: &[Token]) -> String {
    let mut names: Vec<&str> = Vec::new();
    for token in tokens {
        if !names.contains(&token.label()) {
            names.push(token.label());
        }
    }
    names.join(", ")
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Address,
    Card,
}

/// Champ d'adresse ou de carte qui a le focus.
#[derive(Clone, Debug, PartialEq)]
pub struct Focus {
    /// Numéro du champ, à rendre à la page pour le remplir.
    pub field: u32,
    pub kind: Kind,
    /// Champs visibles que le remplissage toucherait.
    pub tokens: Vec<Token>,
    /// Place du champ dans sa page, ou dans son cadre s'il est d'un autre site.
    pub rect: FieldRect,
}

/// Formulaire envoyé. Rien à garder des deux : des cadres d'un autre site ont
/// pu annoncer une carte avant ([`PageMessage::Draft`]).
#[derive(Clone, Debug, PartialEq)]
pub struct Submission {
    pub address: Option<Address>,
    pub card: Option<CardDraft>,
    /// Formulaire vraiment envoyé, et non un simple clic sur un bouton.
    pub sure: bool,
}

/// Message du script des pages. (Lu et consommé un par un : la place que prend
/// un envoi n'importe pas.)
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum PageMessage {
    Focus(Focus),
    /// Le champ annoncé sous ce numéro n'a plus le focus.
    Blur(u32),
    /// La page a défilé sous un cadre d'un autre site qui a le focus.
    Moved,
    /// Carte saisie dans un cadre d'un autre site, qui ne voit pas l'envoi.
    Draft(CardDraft),
    Submit(Submission),
    /// Le formulaire envoyé a disparu sans changement de page.
    Gone,
}

/// Que proposer après un envoi.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Offer<T> {
    Save(T),
    /// Enregistrement connu, complété.
    Update(String, T),
}

/// Valeurs envoyées, par champ : texte, ou texte et valeur d'une liste. Un
/// numéro de carte peut y être : tout est effacé après usage.
#[derive(Default, Deserialize)]
struct Sent(BTreeMap<Token, Vec<Secret>>);

impl Sent {
    fn all(&self, token: Token) -> Vec<&str> {
        self.0.get(&token).into_iter().flatten().map(Secret::expose).collect()
    }

    fn first(&self, token: Token) -> Option<String> {
        self.all(token).first().map(|text| (*text).to_owned())
    }
}

#[derive(Deserialize)]
struct MessageKind<'a> {
    #[serde(borrow)]
    k: std::borrow::Cow<'a, str>,
}

#[derive(Deserialize)]
struct RawFocus {
    f: u32,
    c: Kind,
    t: Token,
    v: Vec<Token>,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Deserialize)]
struct RawBlur {
    f: u32,
}

#[derive(Deserialize)]
struct RawSubmit {
    s: bool,
    a: Option<Sent>,
    c: Option<Sent>,
}

#[derive(Deserialize)]
struct RawDraft {
    c: Sent,
}

/// Lit un message (sans son préfixe) ; `None` s'il est mal formé, démesuré ou
/// incohérent. L'erreur n'est pas rapportée : elle pourrait citer son contenu.
pub fn parse(body: &str) -> Option<PageMessage> {
    if body.len() > MAX_MESSAGE {
        return None;
    }
    let kind: MessageKind = serde_json::from_str(body).ok()?;
    Some(match kind.k.as_ref() {
        "blur" => {
            let raw: RawBlur = serde_json::from_str(body).ok()?;
            PageMessage::Blur(raw.f)
        },
        "moved" => PageMessage::Moved,
        "gone" => PageMessage::Gone,
        "focus" => {
            let raw: RawFocus = serde_json::from_str(body).ok()?;
            let mut tokens: Vec<Token> = Vec::new();
            for token in raw.v {
                if token.is_card() == (raw.c == Kind::Card) && !tokens.contains(&token) {
                    tokens.push(token);
                }
            }
            tokens.contains(&raw.t).then_some(())?;
            PageMessage::Focus(Focus {
                field: raw.f,
                kind: raw.c,
                tokens,
                rect: FieldRect { x: coordinate(raw.x)?, y: coordinate(raw.y)?, width: size(raw.w)?, height: size(raw.h)? },
            })
        },
        "draft" => {
            let raw: RawDraft = serde_json::from_str(body).ok()?;
            PageMessage::Draft(CardDraft::from_sent(&raw.c)?)
        },
        "submit" => {
            let raw: RawSubmit = serde_json::from_str(body).ok()?;
            PageMessage::Submit(Submission {
                address: raw.a.as_ref().and_then(Address::from_sent),
                card: raw.c.as_ref().and_then(CardDraft::from_sent),
                sure: raw.s,
            })
        },
        _ => return None,
    })
}

/// Texte d'un champ, sur une ligne : court, sans caractère de contrôle ni
/// marque de direction (qui en déguiserait l'affichage).
fn clean(text: &str, max: usize) -> Option<String> {
    crate::passwords::clean_username(text).filter(|text| text.len() <= max)
}

/// Texte comparable : sans accents, majuscules ni ponctuation. Suffit au
/// français et à ses voisins ; les autres lettres restent telles quelles.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        let plain = match c {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => "a",
            'ç' => "c",
            'è' | 'é' | 'ê' | 'ë' => "e",
            'ì' | 'í' | 'î' | 'ï' => "i",
            'ñ' => "n",
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => "o",
            'ù' | 'ú' | 'û' | 'ü' => "u",
            'ý' | 'ÿ' => "y",
            'œ' => "oe",
            'æ' => "ae",
            'ß' => "ss",
            // Accents séparés de leur lettre.
            '\u{300}'..='\u{36f}' => continue,
            c if c.is_alphanumeric() => {
                out.push(c);
                continue;
            },
            _ => {
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                continue;
            },
        };
        out.push_str(plain);
    }
    out.truncate(out.trim_end().len());
    out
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
        let focus = r#"{"k":"focus","f":3,"c":"address","t":"postal-code","v":["name","postal-code","address-level2","postal-code","cc-number"],"x":10,"y":20.5,"w":200,"h":32}"#;
        assert_eq!(
            parse(focus),
            Some(PageMessage::Focus(Focus {
                field: 3,
                kind: Kind::Address,
                // Ni doublon, ni champ de carte dans une adresse.
                tokens: vec![Token::Name, Token::PostalCode, Token::City],
                rect: FieldRect { x: 10., y: 20.5, width: 200., height: 32. },
            }))
        );
        let submit = json!({ "k": "submit", "s": true, "c": null, "a": {
            "name": ["Camille de la Tour"], "street-address": ["12 rue des Lilas\nBâtiment B"], "postal-code": ["75011"],
            "address-level2": ["Paris"], "country": ["Choisissez… France", "FR"], "email": ["camille@exemple.fr"],
        }});
        let Some(PageMessage::Submit(Submission { address: Some(address), card: None, sure: true })) = parse(&submit.to_string()) else { panic!() };
        assert_eq!((address.given_name.as_str(), address.family_name.as_str()), ("Camille", "de la Tour"));
        assert_eq!((address.line1.as_str(), address.line2.as_str(), address.country.as_str()), ("12 rue des Lilas", "Bâtiment B", "FR"));
        let card = json!({ "k": "submit", "s": false, "a": null, "c": {
            "cc-number": ["4242 4242 4242 4242"], "cc-exp-month": ["avril", "3"], "cc-exp-year": ["2030", "2030"], "cc-name": ["C ESSAI"],
        }});
        let Some(PageMessage::Submit(Submission { address: None, card: Some(draft), .. })) = parse(&card.to_string()) else { panic!() };
        let card = draft.complete().unwrap();
        assert_eq!((card.last4(), card.month, card.year, card.holder.expose()), ("4242", 4, 2030, "C ESSAI"));
        let draft = parse(r#"{"k":"draft","c":{"cc-exp":["04 / 30"]}}"#);
        assert_eq!(draft, Some(PageMessage::Draft(CardDraft { month: Some(4), year: Some(2030), ..CardDraft::default() })));
        assert_eq!(parse(r#"{"k":"blur","f":7}"#), Some(PageMessage::Blur(7)));
        for (body, message) in [("moved", PageMessage::Moved), ("gone", PageMessage::Gone)] {
            assert_eq!(parse(&json!({ "k": body }).to_string()), Some(message));
        }
    }

    #[test]
    fn hostile_messages_are_refused() {
        assert_eq!(parse(&" ".repeat(MAX_MESSAGE + 1)), None);
        for body in [
            "", "null", "[]", "42", "{", "{}", r#"{"k":1}"#, r#"{"k":"fill"}"#, r#"{"k":"focus"}"#,
            r#"{"k":"focus","f":-1,"c":"card","t":"cc-number","v":["cc-number"],"x":0,"y":0,"w":10,"h":10}"#,
            r#"{"k":"focus","f":1,"c":"card","t":"cc-csc","v":["cc-csc"],"x":0,"y":0,"w":10,"h":10}"#,
            r#"{"k":"focus","f":1,"c":"address","t":"cc-number","v":["cc-number","name"],"x":0,"y":0,"w":10,"h":10}"#,
            r#"{"k":"focus","f":1,"c":"card","t":"cc-number","v":["cc-number"],"x":1e300,"y":0,"w":10,"h":10}"#,
            r#"{"k":"focus","f":1,"c":"card","t":"cc-number","v":["cc-number"],"x":0,"y":0,"w":0,"h":10}"#,
            r#"{"k":"draft","c":{"cc-csc":["123"]}}"#,
            r#"{"k":"draft","c":{"cc-number":["1234"]}}"#,
            r#"{"k":"draft","c":{"cc-number":"4242424242424242"}}"#,
        ] {
            assert_eq!(parse(body), None, "{body}");
        }
        // Champ démesuré ou déguisé : l'adresse entière est refusée.
        for bad in ["x".repeat(500), "Paris\u{202E}".into()] {
            let body = json!({ "k": "submit", "s": true, "c": null, "a": { "name": ["A B"], "address-level2": [bad] } });
            assert_eq!(parse(&body.to_string()), Some(PageMessage::Submit(Submission { address: None, card: None, sure: true })));
        }
    }

    #[test]
    fn nothing_personal_is_printed() {
        let message = parse(r#"{"k":"submit","s":true,"a":{"name":["Camille Essai"]},"c":{"cc-number":["4242424242424242"],"cc-name":["Camille Essai"]}}"#).unwrap();
        let text = format!("{message:?}");
        assert!(!text.contains("4242") && !text.contains("Camille"), "{text}");
    }

    #[test]
    fn the_fill_script_checks_where_it_runs() {
        let values = Secret::new(json!({ "name": ["a\"b');alert(1)"] }).to_string());
        let page = fill_script("https://exemple.fr", false, 7, &values);
        assert!(page.expose().contains("!== false") && page.expose().contains(r#""https://exemple.fr", 7,"#), "{}", page.expose());
        assert!(page.expose().contains(r#""a\"b');alert(1)""#));
        assert!(page.expose().find("location.origin !== o").unwrap() < page.expose().find("__tfForms").unwrap());
        assert!(fill_script("https://js.stripe.com", true, 7, &values).expose().contains("!== true"));
        // Seul du JSON entre dans le script.
        assert!(fill_script("https://exemple.fr", false, 7, &"});alert(1)".into()).expose().ends_with("7, {});"));
    }

    #[test]
    fn frame_places_come_in_two_writings() {
        let expected = Some(FramePlace { x: 10., y: -20.5, width: 300., height: 40., scale: 1. });
        assert_eq!(frame_place("[10,-20.5,300,40,1]"), expected);
        assert_eq!(frame_place("\"[10,-20.5,300,40,1]\""), expected);
        for bad in ["null", "", "[]", "[1,2,3]", "[0,0,0,0,1]", "[0,0,10,10,0]", "[0,0,1e9,10,1]"] {
            assert_eq!(frame_place(bad), None, "{bad}");
        }
    }

    #[test]
    fn cards_need_a_secure_site() {
        for origin in ["https://exemple.fr", "http://localhost:3000", "http://boutique.localhost", "http://127.0.0.1:8080", "http://[::1]"] {
            assert!(is_secure(origin), "{origin}");
        }
        for origin in ["http://exemple.fr", "http://192.168.1.10", "http://localhost.exemple.fr", "", "file:///c"] {
            assert!(!is_secure(origin), "{origin}");
        }
    }

    #[test]
    fn the_page_script_never_reads_a_security_code() {
        let script = document_script(true, false, true);
        let config = script.trim_end_matches(");").rsplit_once('(').unwrap().1;
        assert_eq!(serde_json::from_str::<serde_json::Value>(config).unwrap(), json!({ "addresses": true, "cards": false, "capture": true }));
        assert!(SCRIPT.contains(MESSAGE_PREFIX) && !SCRIPT.contains("addEventListener('message'"));
        // Reconnu pour être écarté, absent de ce qui se lit ou s'écrit.
        assert!(!SCRIPT[SCRIPT.find("const CARD = ").unwrap()..].lines().next().unwrap().contains("csc"));
        assert!(serde_json::from_str::<Token>("\"cc-csc\"").is_err());
    }

    #[test]
    fn token_names_match_the_page_script() {
        for name in ["name", "given-name", "family-name", "organization", "street-address", "address-line1", "address-line2", "postal-code",
            "address-level2", "address-level1", "country", "tel", "email", "cc-name", "cc-number", "cc-exp", "cc-exp-month", "cc-exp-year", "cc-type"]
        {
            let token: Token = serde_json::from_str(&format!("\"{name}\"")).unwrap();
            assert_eq!(token.name(), name);
            assert_eq!(token.is_card(), name.starts_with("cc-"));
            assert!(SCRIPT.contains(&format!("'{name}'")));
        }
        assert_eq!(labels(&[Token::GivenName, Token::FamilyName, Token::AddressLine1, Token::City]), "nom, rue, ville");
        assert_eq!(fold("  L'Été, à Œuvres-sur-Mer "), "l ete a oeuvres sur mer");
    }
}

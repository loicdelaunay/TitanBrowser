//! Traduction des pages **sur l'ordinateur** : le texte des pages ne le quitte
//! jamais. Moteur et modèles sont ceux de Firefox (Bergamot, MPL-2.0),
//! téléchargés chez Mozilla à la première utilisation, après accord.
//!
//! Qui fait quoi :
//! - `assets/detecte.js`, dans la page : langue annoncée et extrait du texte ;
//!   [`page_language`] tranche ;
//! - `assets/page.js`, dans la page : ramasse les textes, pose les traductions,
//!   revient à l'original ;
//! - `assets/moteur.*` et `ouvrier.js` : page invisible du traducteur, ouverte
//!   par le moteur de rendu (WebView2 ou WebKit) à l'adresse de [`SCHEME`] et
//!   servie par [`serve()`] ;
//! - le shell (`shell/src/browser/translate.rs`) relie les deux et décide ;
//! - [`Store`] : modèles installés dans le profil.

mod detect;
mod languages;
mod models;
mod serve;

use serde::{Deserialize, Serialize};

pub use detect::{page_language, reads_as};
pub use languages::{LANGUAGES, Language, capitalized, download_bytes, language, name, route};
pub use models::{Installed, Model, Store};
pub use serve::{Served, serve};

/// Début des messages des scripts de traduction d'une page.
pub const PAGE_PREFIX: &str = "__tf_translate:";
/// Protocole de la page invisible du traducteur (`titanfox-traduction://localhost/`).
pub const SCHEME: &str = "titanfox-traduction";

/// Script qui relève la langue de la page ; il répond par [`PageMessage::Langue`].
pub const DETECT_SCRIPT: &str = include_str!("../assets/detecte.js");
const PAGE_SCRIPT: &str = include_str!("../assets/page.js");

/// Script qui traduit la page de l'onglet. `page` : numéro de cette
/// traduction, repris dans ses messages.
pub fn start_script(page: u64, from: &str, to: &str) -> String {
    let options = serde_json::json!({ "page": page, "de": from, "vers": to });
    format!("{PAGE_SCRIPT};\nwindow.__tfTraduction.traduire({options});")
}

/// Script qui remet la page d'origine.
pub const ORIGINAL_SCRIPT: &str = "window.__tfTraduction && window.__tfTraduction.original();";

/// Script qui rend un lot à la page.
pub fn result_script(reply: &TranslatorReply) -> String {
    let result = serde_json::json!({ "page": reply.page, "lot": reply.lot, "textes": reply.textes, "erreur": reply.erreur });
    format!("window.__tfTraduction && window.__tfTraduction.resultat({result});")
}

/// Message d'un script de traduction, depuis la page.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PageMessage {
    /// Langue annoncée, extrait du texte ; `refus` : la page demande à ne pas être traduite.
    Langue { annonce: String, extrait: String, refus: bool },
    /// Textes à traduire (HTML réduit à des `span`, `img` et `br` numérotés).
    Lot { page: u64, lot: u64, textes: Vec<String> },
    /// Avancement : textes traduits, textes demandés qui restent.
    Etat { page: u64, faites: u32, reste: u32 },
    /// Un lot a échoué.
    Erreur { page: u64 },
}

/// Bornes d'un lot : la page est du contenu inconnu.
const MAX_TEXTS: usize = 64;
const MAX_BATCH_BYTES: usize = 200_000;

impl PageMessage {
    /// Message valable, ou rien.
    pub fn parse(body: &str) -> Option<Self> {
        let message = serde_json::from_str(body).ok()?;
        if let Self::Lot { textes, .. } = &message
            && (textes.len() > MAX_TEXTS || textes.iter().map(String::len).sum::<usize>() > MAX_BATCH_BYTES)
        {
            return None;
        }
        Some(message)
    }
}

/// Travail confié à la page du traducteur.
#[derive(Clone, Debug, Serialize)]
pub struct Job {
    pub onglet: u64,
    pub page: u64,
    pub lot: u64,
    /// Un modèle, ou deux quand on passe par l'anglais.
    pub modeles: Vec<Model>,
    pub textes: Vec<String>,
}

/// Réponse de la page du traducteur.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct TranslatorReply {
    /// La page est chargée : elle accepte des travaux.
    pub pret: bool,
    pub onglet: u64,
    pub page: u64,
    pub lot: u64,
    pub textes: Vec<String>,
    pub erreur: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_messages_are_checked() {
        assert_eq!(
            PageMessage::parse(r#"{"type":"etat","page":2,"faites":3,"reste":1,"repos":false}"#),
            Some(PageMessage::Etat { page: 2, faites: 3, reste: 1 })
        );
        let big = serde_json::json!({ "type": "lot", "page": 1, "lot": 1, "textes": vec!["a"; 65] });
        assert_eq!(PageMessage::parse(&big.to_string()), None);
        assert_eq!(PageMessage::parse("n'importe quoi"), None);
    }

    #[test]
    fn scripts_carry_json_only() {
        let reply = TranslatorReply { page: 1, lot: 2, textes: vec!["</script>\"'`".into()], ..Default::default() };
        assert!(result_script(&reply).contains(r#"["</script>\"'`"]"#));
        let start = start_script(7, "en", "fr");
        let options = start.rsplit_once("traduire(").and_then(|(_, call)| call.strip_suffix(");")).unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(options).unwrap(), serde_json::json!({ "page": 7, "de": "en", "vers": "fr" }));
    }
}

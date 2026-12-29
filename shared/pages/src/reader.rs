//! Mode lecture sur ordinateur : réglages (clé `reader`), et scripts exécutés
//! dans la page par le shell. Readability est celui de l'application Android
//! (`android/app/src/main/assets/reader`), en un seul exemplaire.

use std::sync::LazyLock;

use serde::{Deserialize, Serialize};
use url::Url;

/// Message de la vue de lecture vers TitanFox : `__tf_reader:jeton:{json}`.
pub const MESSAGE_PREFIX: &str = "__tf_reader:";

const READABILITY: &str = include_str!("../../../android/app/src/main/assets/reader/Readability.js");
const READERABLE: &str = include_str!("../../../android/app/src/main/assets/reader/Readability-readerable.js");
const VIEW: &str = include_str!("../assets/reader.js");

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReaderTheme {
    /// Clair ou sombre, comme TitanFox.
    #[default]
    Auto,
    Light,
    Sepia,
    Dark,
}

/// Présentation de l'article.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReaderLook {
    pub theme: ReaderTheme,
    /// Taille du texte, en pixels CSS.
    pub font_size: u8,
    /// Police avec empattements.
    pub serif: bool,
    /// Largeur du texte, en cadratins.
    pub width: u8,
    /// Interligne, en pour cent de la taille du texte.
    pub line_height: u8,
}

/// Mêmes valeurs que sur Android (19 px, empattements, 40 em, 1,65).
impl Default for ReaderLook {
    fn default() -> Self {
        Self { theme: ReaderTheme::Auto, font_size: 19, serif: true, width: 40, line_height: 165 }
    }
}

impl ReaderLook {
    /// Valeurs dans les limites de la vue (`LIMITS` de `reader.js`).
    pub fn clamped(self) -> Self {
        Self {
            font_size: self.font_size.clamp(12, 32),
            width: self.width.clamp(28, 72),
            line_height: self.line_height.clamp(120, 240),
            ..self
        }
    }
}

/// Réglages du mode lecture (groupe `reader`).
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct ReaderSettings {
    #[serde(flatten)]
    pub look: ReaderLook,
    /// Sites toujours ouverts en mode lecture (noms d'hôte).
    pub sites: Vec<String>,
}

/// Ce que demande la vue de lecture.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ReaderMessage {
    Look(ReaderLook),
    /// « Toujours ouvrir ce site en mode lecture ».
    Always(bool),
    Closed(bool),
    Print(bool),
    /// « Lire à voix haute » (voir `aloud`).
    Speak(bool),
}

/// Lit un message (sans son préfixe) s'il porte le bon jeton : la page peut
/// en écrire aussi, mais ne connaît pas le jeton remis à la vue.
pub fn parse_message(body: &str, token: &str) -> Option<ReaderMessage> {
    let (given, json) = body.split_once(':')?;
    if token.is_empty() || given != token {
        return None;
    }
    serde_json::from_str(json).ok()
}

/// État de la page, renvoyé par [`check_script`].
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq)]
#[serde(default)]
pub struct PageCheck {
    /// La page ressemble à un article.
    pub readerable: bool,
    /// La vue de lecture est affichée.
    pub open: bool,
    /// L'utilisateur a quitté la lecture sur cette page.
    pub left: bool,
}

/// Résultat d'un script : du JSON, éventuellement encodé une seconde fois en
/// chaîne par le moteur.
pub fn parse_result<T: serde::de::DeserializeOwned>(text: &str) -> Option<T> {
    serde_json::from_str::<String>(text).ok().and_then(|inner| serde_json::from_str(&inner).ok()).or_else(|| serde_json::from_str(text).ok())
}

/// Page qui peut contenir un article : pas la page d'accueil d'un site.
pub fn may_be_article(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| match url.scheme() {
        "http" | "https" => url.path() != "/" || url.query().is_some(),
        "file" => true,
        _ => false,
    })
}

/// La page ressemble-t-elle à un article ? Script léger, sans effet sur elle.
/// Réponse : [`PageCheck`].
pub fn check_script() -> String {
    format!(
        "(() => {{ const module = undefined;\n{READERABLE}\n\
         const view = window.__tfReader; let readerable = false;\n\
         try {{ readerable = document.readyState !== 'loading' && isProbablyReaderable(document); }} catch (_) {{}}\n\
         return JSON.stringify({{ readerable, open: !!(view && view.root && view.root()), left: !!(view && view.left && view.left()) }}); }})()"
    )
}

/// Ce que la vue doit savoir pour s'ouvrir.
#[derive(Clone, Debug, Serialize)]
pub struct EnterOptions<'a> {
    pub token: &'a str,
    /// Nom du site, affiché en haut de la vue.
    pub site: &'a str,
    /// Site toujours ouvert en lecture ; `None` : choix non proposé.
    pub always: Option<bool>,
    /// Demandé par l'utilisateur : un échec lui est signalé dans la page.
    pub manual: bool,
    pub look: ReaderLook,
}

/// Readability sans écriture de HTML, que des sites interdisent (Trusted
/// Types) : ce qu'il garde ou recopie passe par des nœuds plutôt que du texte.
pub(crate) static LIBRARY: LazyLock<String> = LazyLock::new(|| {
    let readability = READABILITY
        .replace("var pageCacheHtml = page.innerHTML;", "var pageCacheHtml = page.cloneNode(true);")
        .replace("page.innerHTML = pageCacheHtml;", "page.replaceChildren(...pageCacheHtml.cloneNode(true).childNodes);")
        .replace("tmp.innerHTML = noscript.innerHTML;", "tmp.append(...noscript.cloneNode(true).childNodes);");
    format!("const module = undefined;\n{readability}\n{VIEW}")
});

/// Affiche l'article ; réponse : vrai s'il y en avait un.
pub fn enter_script(options: &EnterOptions) -> String {
    let options = EnterOptions { look: options.look.clamped(), ..options.clone() };
    // Vue déjà ouverte : elle reste, avec son nouveau jeton.
    format!(
        "(() => {{ const known = window.__tfReader; if (known && known.renew && known.renew({})) return true;\n{}\n\
         window.__tfReader = tfReader; return tfReader.enter({}); }})()",
        js(&options.token),
        *LIBRARY,
        js(&options)
    )
}

/// Quitte le mode lecture : la page redevient ce qu'elle était.
pub fn exit_script() -> String {
    "(() => { const view = window.__tfReader; if (view && view.exit) view.exit(); })()".into()
}

/// Réglages changés ailleurs : la vue ouverte suit.
pub fn look_script(look: ReaderLook, always: Option<bool>) -> String {
    format!("(() => {{ const view = window.__tfReader; if (view && view.look) view.look({}, {}); }})()", js(&look.clamped()), js(&always))
}

/// Texte JSON sans risque dans un script.
pub(crate) fn js(value: &impl Serialize) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "null".into()).replace('\u{2028}', "\\u2028").replace('\u{2029}', "\\u2029")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_have_defaults_and_flat_keys() {
        let settings: ReaderSettings = serde_json::from_str(r#"{"theme":"sepia","sites":["exemple.fr"]}"#).unwrap();
        assert_eq!(settings.look, ReaderLook { theme: ReaderTheme::Sepia, ..ReaderLook::default() });
        assert_eq!(serde_json::from_str::<ReaderSettings>("{}").unwrap(), ReaderSettings::default());
        let json = serde_json::to_value(&settings).unwrap();
        assert_eq!(json["font_size"], 19);
        assert_eq!(serde_json::from_value::<ReaderSettings>(json).unwrap(), settings);
    }

    #[test]
    fn messages_need_the_token() {
        assert_eq!(parse_message(r#"abc:{"always":true}"#, "abc"), Some(ReaderMessage::Always(true)));
        assert_eq!(parse_message(r#"abd:{"always":true}"#, "abc"), None);
        assert_eq!(parse_message(r#":{"always":true}"#, ""), None);
        assert_eq!(parse_message(r#"abc:{"autre":true}"#, "abc"), None);
        let look = parse_message(r#"abc:{"look":{"theme":"dark","font_size":22,"serif":false,"width":44,"line_height":180}}"#, "abc");
        assert_eq!(look, Some(ReaderMessage::Look(ReaderLook { theme: ReaderTheme::Dark, font_size: 22, serif: false, width: 44, line_height: 180 })));
    }

    #[test]
    fn results_are_read_even_when_encoded_twice() {
        let page = PageCheck { readerable: true, open: false, left: true };
        assert_eq!(parse_result(r#"{"readerable":true,"open":false,"left":true}"#), Some(page));
        assert_eq!(parse_result(r#""{\"readerable\":true,\"open\":false,\"left\":true}""#), Some(page));
        assert_eq!(parse_result::<PageCheck>("null"), None);
        assert_eq!(parse_result("true"), Some(true));
    }

    #[test]
    fn home_pages_are_not_articles() {
        assert!(!may_be_article("https://exemple.fr/"));
        assert!(!may_be_article("titanfox://settings"));
        assert!(may_be_article("https://exemple.fr/2026/article"));
        assert!(may_be_article("https://exemple.fr/?p=12"));
    }

    /// Une nouvelle version de Readability doit garder les trois lignes remplacées.
    #[test]
    fn readability_never_writes_html() {
        assert!(!LIBRARY.lines().any(|line| line.contains(".innerHTML =")));
        for replaced in ["= page.cloneNode(true)", "page.replaceChildren(", "tmp.append(...noscript"] {
            assert_eq!(LIBRARY.matches(replaced).count(), 1, "{replaced}");
        }
    }

    #[test]
    fn options_cannot_break_the_script() {
        let options = EnterOptions { token: "t", site: "a\"\u{2028}</script>", always: None, manual: true, look: ReaderLook { font_size: 200, ..ReaderLook::default() } };
        let script = enter_script(&options);
        assert!(script.contains(r#""site":"a\"\u2028</script>","always":null,"manual":true"#));
        assert!(script.contains(r#""font_size":32"#));
    }
}

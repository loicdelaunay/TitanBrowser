//! Langues prises en charge et chemin d'une traduction. Tous les modèles ont
//! l'anglais d'un côté : de l'allemand vers le français, on passe par lui.

/// Langue des modèles de Firefox.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Language {
    /// Code des modèles (`fr`, `zh-Hans`).
    pub code: &'static str,
    pub name: &'static str,
    /// Téléchargement vers l'anglais, en centaines de Ko.
    to_english: u32,
    /// Téléchargement depuis l'anglais.
    from_english: u32,
}

const fn lang(code: &'static str, name: &'static str, to_english: u32, from_english: u32) -> Language {
    Language { code, name, to_english, from_english }
}

/// Par ordre alphabétique. Tailles relevées en décembre 2026 : une estimation
/// affichée avant tout contact avec le serveur de Mozilla.
pub const LANGUAGES: &[Language] = &[
    lang("af", "afrikaans", 250, 248),
    lang("sq", "albanais", 143, 148),
    lang("de", "allemand", 239, 245),
    lang("en", "anglais", 0, 0),
    lang("ar", "arabe", 247, 238),
    lang("az", "azéri", 246, 241),
    lang("eu", "basque", 245, 242),
    lang("bn", "bengali", 144, 142),
    lang("be", "biélorusse", 240, 236),
    lang("bs", "bosnien", 246, 240),
    lang("bg", "bulgare", 236, 245),
    lang("ca", "catalan", 242, 246),
    lang("zh-Hans", "chinois simplifié", 476, 361),
    lang("zh-Hant", "chinois traditionnel", 364, 352),
    lang("ko", "coréen", 457, 482),
    lang("hr", "croate", 246, 238),
    lang("da", "danois", 142, 140),
    lang("es", "espagnol", 251, 241),
    lang("et", "estonien", 242, 241),
    lang("fi", "finnois", 246, 236),
    lang("fr", "français", 250, 246),
    lang("gl", "galicien", 246, 246),
    lang("el", "grec", 142, 140),
    lang("gu", "gujarati", 146, 139),
    lang("he", "hébreu", 148, 144),
    lang("hi", "hindi", 146, 142),
    lang("hu", "hongrois", 241, 240),
    lang("id", "indonésien", 145, 139),
    lang("is", "islandais", 247, 237),
    lang("it", "italien", 251, 256),
    lang("ja", "japonais", 459, 349),
    lang("kn", "kannada", 149, 143),
    lang("lv", "letton", 144, 250),
    lang("lt", "lituanien", 144, 239),
    lang("ms", "malais", 142, 148),
    lang("ml", "malayalam", 146, 136),
    lang("mr", "marathi", 235, 238),
    lang("nl", "néerlandais", 243, 250),
    lang("nb", "norvégien", 152, 145),
    lang("ug", "ouïghour", 248, 250),
    lang("ur", "ourdou", 240, 235),
    lang("fa", "persan", 147, 146),
    lang("pl", "polonais", 242, 236),
    lang("pt", "portugais", 242, 248),
    lang("ro", "roumain", 144, 135),
    lang("ru", "russe", 241, 311),
    lang("sr", "serbe", 246, 238),
    lang("sk", "slovaque", 147, 239),
    lang("sl", "slovène", 253, 236),
    lang("sv", "suédois", 146, 143),
    lang("tl", "tagalog", 248, 245),
    lang("ta", "tamoul", 252, 242),
    lang("cs", "tchèque", 245, 245),
    lang("te", "télougou", 151, 138),
    lang("th", "thaï", 244, 240),
    lang("tr", "turc", 141, 145),
    lang("uk", "ukrainien", 141, 238),
    lang("vi", "vietnamien", 145, 261),
];

/// Moteur WebAssembly, téléchargé une fois.
pub(crate) const ENGINE_BYTES: u64 = 5_188_872;

/// Langue d'un code BCP 47 (`en-US`, `pt_BR`, `zh-TW`), si elle est prise en charge.
pub fn language(code: &str) -> Option<&'static Language> {
    let lower = code.trim().to_ascii_lowercase().replace('_', "-");
    let mut parts = lower.split('-');
    let base = match parts.next()? {
        // Anciens codes, et variantes proches dont le modèle existe.
        "iw" => "he",
        "in" => "id",
        "no" | "nn" => "nb",
        "fil" => "tl",
        "zh" | "yue" => {
            let traditional = lower.starts_with("yue") || parts.any(|part| matches!(part, "hant" | "tw" | "hk" | "mo"));
            if traditional { "zh-Hant" } else { "zh-Hans" }
        },
        base => base,
    };
    LANGUAGES.iter().find(|language| language.code == base)
}

/// Nom français d'une langue, ou son code.
pub fn name(code: &str) -> &str {
    language(code).map_or(code, |language| language.name)
}

/// Nom en début de phrase ou seul sur un bouton.
pub fn capitalized(code: &str) -> String {
    let name = name(code);
    let mut letters = name.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Modèles nécessaires de `from` vers `to` : un, ou deux en passant par l'anglais.
pub fn route(from: &str, to: &str) -> Vec<(&'static str, &'static str)> {
    let (Some(from), Some(to)) = (language(from), language(to)) else { return Vec::new() };
    match (from.code, to.code) {
        (a, b) if a == b => Vec::new(),
        ("en", _) | (_, "en") => vec![(from.code, to.code)],
        _ => vec![(from.code, "en"), ("en", to.code)],
    }
}

/// Taille approchée du téléchargement d'un modèle.
pub fn download_bytes(from: &str, to: &str) -> u64 {
    let units = if to == "en" { language(from).map(|l| l.to_english) } else { language(to).map(|l| l.from_english) };
    u64::from(units.unwrap_or(0)) * 100_000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_understood() {
        let code = |text| language(text).map(|l| l.code);
        assert_eq!(code("en-US"), Some("en"));
        assert_eq!(code("pt_BR"), Some("pt"));
        assert_eq!(code("zh"), Some("zh-Hans"));
        assert_eq!(code("zh-TW"), Some("zh-Hant"));
        assert_eq!(code("zh-Hant"), Some("zh-Hant"));
        assert_eq!(code("no"), Some("nb"));
        assert_eq!(code("cy"), None);
        assert_eq!(code(""), None);
        assert_eq!(capitalized("et"), "Estonien");
    }

    #[test]
    fn english_is_the_hub() {
        assert_eq!(route("en", "fr"), [("en", "fr")]);
        assert_eq!(route("de-AT", "fr"), [("de", "en"), ("en", "fr")]);
        assert!(route("fr", "fr").is_empty());
        assert!(route("cy", "fr").is_empty());
        assert!(download_bytes("en", "fr") > 20_000_000 && download_bytes("ja", "en") > 40_000_000);
    }

    #[test]
    fn every_language_has_a_size() {
        for language in LANGUAGES.iter().filter(|l| l.code != "en") {
            assert!(language.to_english > 100 && language.from_english > 100, "{}", language.code);
        }
    }
}

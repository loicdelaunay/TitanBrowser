//! Langue d'une page : celle qu'elle annonce et celle de son texte. L'annonce
//! est souvent celle du gabarit du site, pas de l'article : le texte
//! l'emporte quand il est assez long et sans équivoque.

use whatlang::Lang;

use crate::languages::language;

/// Lettres au-delà desquelles le texte peut contredire l'annonce.
const ENOUGH: usize = 200;
/// … et au-delà desquelles il suffit quand rien n'est annoncé.
const SOME: usize = 60;

/// Code des modèles pour la langue de la page ; `None` : inconnue ou pas prise en charge.
pub fn page_language(declared: &str, sample: &str) -> Option<&'static str> {
    let letters = sample.chars().filter(|c| c.is_alphabetic()).count();
    let found = whatlang::detect(sample).filter(|info| info.is_reliable()).and_then(|info| code_of(info.lang(), sample));
    let declared = declared.split(',').next().unwrap_or_default().trim();
    if declared.is_empty() || declared.eq_ignore_ascii_case("und") {
        return found.filter(|_| letters >= SOME);
    }
    let Some(announced) = language(declared).map(|l| l.code) else {
        // Langue annoncée que nous ne traduisons pas (gallois…) : ne pas la prendre pour une autre.
        return None;
    };
    match found {
        Some(found) if letters >= ENOUGH && found != announced && known(announced) && !close(found, announced) => Some(found),
        _ => Some(announced),
    }
}

/// Le texte se lit-il déjà dans cette langue ? Beaucoup de sites annoncent
/// l'anglais de leur gabarit : rien n'y est traduit sans demander.
pub fn reads_as(sample: &str, code: &str) -> bool {
    sample.chars().filter(|c| c.is_alphabetic()).count() >= SOME
        && whatlang::detect(sample).filter(|info| info.is_reliable()).and_then(|info| code_of(info.lang(), sample)) == Some(code)
}

/// Langues que `whatlang` confond facilement : l'annonce garde raison.
fn close(a: &str, b: &str) -> bool {
    const FAMILIES: [&[&str]; 8] = [
        &["da", "nb", "sv"],
        &["bs", "hr", "sr", "sl", "bg"],
        &["cs", "sk"],
        &["ru", "uk", "be", "bg"],
        &["es", "ca", "gl", "pt"],
        &["nl", "af"],
        &["zh-Hans", "zh-Hant", "ja"],
        &["ar", "fa", "ur", "ug"],
    ];
    FAMILIES.iter().any(|family| family.contains(&a) && family.contains(&b))
}

/// Langues que `whatlang` sait reconnaître : pour les autres, sa réponse est forcément fausse.
fn known(code: &str) -> bool {
    !matches!(code, "sq" | "eu" | "bs" | "gl" | "is" | "ms" | "ug")
}

fn code_of(lang: Lang, sample: &str) -> Option<&'static str> {
    let code = match lang {
        Lang::Cmn => {
            let count = |set: &str| sample.chars().filter(|c| set.contains(*c)).count();
            let traditional = count("們這說國時為學對會個來發還經與") > count("们这说国时为学对会个来发还经与");
            return Some(if traditional { "zh-Hant" } else { "zh-Hans" });
        },
        Lang::Afr => "af",
        Lang::Ara => "ar",
        Lang::Aze => "az",
        Lang::Bel => "be",
        Lang::Ben => "bn",
        Lang::Bul => "bg",
        Lang::Cat => "ca",
        Lang::Ces => "cs",
        Lang::Dan => "da",
        Lang::Deu => "de",
        Lang::Ell => "el",
        Lang::Eng => "en",
        Lang::Est => "et",
        Lang::Fin => "fi",
        Lang::Fra => "fr",
        Lang::Guj => "gu",
        Lang::Heb => "he",
        Lang::Hin => "hi",
        Lang::Hrv => "hr",
        Lang::Hun => "hu",
        Lang::Ind => "id",
        Lang::Ita => "it",
        Lang::Jpn => "ja",
        Lang::Kan => "kn",
        Lang::Kor => "ko",
        Lang::Lav => "lv",
        Lang::Lit => "lt",
        Lang::Mal => "ml",
        Lang::Mar => "mr",
        Lang::Nld => "nl",
        Lang::Nob => "nb",
        Lang::Pes => "fa",
        Lang::Pol => "pl",
        Lang::Por => "pt",
        Lang::Ron => "ro",
        Lang::Rus => "ru",
        Lang::Slk => "sk",
        Lang::Slv => "sl",
        Lang::Spa => "es",
        Lang::Srp => "sr",
        Lang::Swe => "sv",
        Lang::Tam => "ta",
        Lang::Tel => "te",
        Lang::Tgl => "tl",
        Lang::Tha => "th",
        Lang::Tur => "tr",
        Lang::Ukr => "uk",
        Lang::Urd => "ur",
        Lang::Vie => "vi",
        _ => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGLISH: &str = "The committee said on Tuesday that it would publish the report before the end of the month, after several weeks of delay. Critics were not convinced by the announcement, and asked for an independent review of the numbers that the ministry had used to justify its decision in the spring.";
    const GERMAN: &str = "Die Bundesregierung will bis Ende des Jahres einen neuen Entwurf vorlegen, der die Kosten deutlich senken soll.";

    #[test]
    fn announced_language_is_trusted_unless_the_text_says_otherwise() {
        assert_eq!(page_language("en-GB", ENGLISH), Some("en"));
        // Gabarit français, article anglais.
        assert_eq!(page_language("fr", ENGLISH), Some("en"));
        // Trop peu de texte pour contredire l'annonce.
        assert_eq!(page_language("fr", "Sign in to continue"), Some("fr"));
        assert_eq!(page_language("", GERMAN), Some("de"));
        assert_eq!(page_language("", "OK"), None);
        assert_eq!(page_language("cy", ENGLISH), None);
        // Basque : `whatlang` ne le connaît pas.
        assert_eq!(page_language("eu", ENGLISH), Some("eu"));
    }

    #[test]
    fn short_text_in_the_readers_language_is_noticed() {
        let french = "Bienvenue sur votre espace personnel. Retrouvez ici vos factures, vos contrats et toutes vos demandes en cours.";
        assert_eq!(page_language("en", french), Some("en"));
        assert!(reads_as(french, "fr") && !reads_as(ENGLISH, "fr") && !reads_as("Bonjour", "fr"));
    }

    #[test]
    fn chinese_scripts_are_told_apart() {
        let simplified = "北京市政府星期二宣布了一项新计划。该计划将于明年开始实施，他们说这会对学生有很大的帮助，这个国家的发展还需要时间，我们都知道这一点并且为此努力工作。";
        assert_eq!(page_language("", simplified), Some("zh-Hans"));
        assert_eq!(page_language("zh-TW", simplified), Some("zh-Hant"));
    }
}

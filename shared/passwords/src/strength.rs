//! Mots de passe forts, faibles et réutilisés. Tout est calculé ici : aucun
//! mot de passe, ni même une empreinte, n'est envoyé à un service.

use std::collections::HashMap;

use titanfox_core::sync::crypto;
use zeroize::Zeroizing;

use super::{Login, Secret};

const LOWER: &[u8] = b"abcdefghijkmnopqrstuvwxyz";
const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
const DIGITS: &[u8] = b"23456789";
/// Acceptés à peu près partout.
const SYMBOLS: &[u8] = b"-_.!*@#";

const LENGTH: usize = 20;
const MIN_LENGTH: usize = 8;

/// Nombre aléatoire de 0 à `bound` exclu, sans biais.
fn below(bound: usize) -> usize {
    debug_assert!((1..=256).contains(&bound));
    let limit = 256 - 256 % bound;
    loop {
        let [byte] = crypto::random::<1>();
        if usize::from(byte) < limit {
            return usize::from(byte) % bound;
        }
    }
}

/// Mot de passe aléatoire (environ 120 bits), sans caractères qui se
/// confondent (l, I, 1, O, 0). `max` : longueur maximale du champ (0 : sans).
pub fn generate(max: u32) -> Secret {
    let length = if max == 0 { LENGTH } else { (max as usize).clamp(MIN_LENGTH, LENGTH) };
    let all = [LOWER, UPPER, DIGITS, SYMBOLS].concat();
    let mut chars = Zeroizing::new(Vec::with_capacity(length));
    // Au moins un caractère de chaque famille, puis un mélange.
    for family in [LOWER, UPPER, DIGITS, SYMBOLS] {
        chars.push(family[below(family.len())]);
    }
    while chars.len() < length {
        chars.push(all[below(all.len())]);
    }
    for i in (1..chars.len()).rev() {
        chars.swap(i, below(i + 1));
    }
    Secret::new(std::str::from_utf8(&chars).expect("caractères ASCII"))
}

/// Mots de passe parmi les plus courants, sans chiffres ni signes à la fin.
const COMMON: [&str; 56] = [
    "password", "motdepasse", "azerty", "azertyuiop", "qwerty", "qwertyuiop", "qwertz", "admin", "administrateur", "welcome",
    "bienvenue", "bonjour", "soleil", "doudou", "loulou", "chouchou", "marseille", "football", "nicolas", "jetaime", "secret",
    "letmein", "iloveyou", "monkey", "dragon", "princess", "princesse", "sunshine", "master", "shadow", "superman", "batman",
    "pokemon", "starwars", "baseball", "michael", "jordan", "hunter", "trustno", "passw", "pass", "test", "root", "user", "guest",
    "abc", "abcdef", "changeme", "changezmoi", "default", "login", "coucou", "chocolat", "licorne", "naruto", "titanfox",
];

/// Mot de passe facile à deviner ?
pub fn is_weak(password: &str, username: &str) -> bool {
    let length = password.chars().count();
    if length < 8 {
        return true;
    }
    let lower = Zeroizing::new(password.to_lowercase());
    let base = Zeroizing::new(lower.trim_end_matches(|c: char| !c.is_alphabetic()).to_owned());
    // « P@ssw0rd! » vaut « password ».
    let plain = Zeroizing::new(
        base.chars()
            .map(|c| match c {
                '0' => 'o',
                '1' | '!' => 'i',
                '3' => 'e',
                '4' | '@' => 'a',
                '5' | '$' => 's',
                other => other,
            })
            .collect::<String>(),
    );
    if COMMON.contains(&base.as_str()) || COMMON.contains(&plain.as_str()) {
        return true;
    }
    // Suites et répétitions (« aaaa », « 1234 ») : elles n'ajoutent rien.
    let mut useful = 0;
    let mut previous: Option<u32> = None;
    for c in password.chars() {
        let code = c as u32;
        if previous.is_none_or(|p| code.abs_diff(p) > 1) {
            useful += 1;
        }
        previous = Some(code);
    }
    let name = username.split('@').next().unwrap_or_default().to_lowercase();
    if name.chars().count() >= 4 && lower.contains(&name) {
        useful = useful.min(length - name.chars().count());
    }
    let has = |test: fn(char) -> bool| password.chars().any(test);
    let mut pool = 0;
    for (present, size) in [
        (has(|c| c.is_lowercase()), 26),
        (has(|c| c.is_uppercase()), 26),
        (has(|c| c.is_ascii_digit()), 10),
        (has(|c| !c.is_alphanumeric()), 20),
    ] {
        pool += if present { size } else { 0 };
    }
    f64::from(useful as u32) * f64::from(pool.max(1)).log2() < 45.
}

/// Reproches faits à un identifiant enregistré.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Issue {
    pub weak: bool,
    /// Autres sites qui ont le même mot de passe.
    pub reused: usize,
}

/// Reproches par identifiant (seuls ceux qui en ont).
pub fn audit(logins: &[Login]) -> HashMap<String, Issue> {
    let mut sites: HashMap<&str, Vec<&str>> = HashMap::new();
    for login in logins {
        let known = sites.entry(login.password.expose()).or_default();
        if !known.contains(&login.origin.as_str()) {
            known.push(&login.origin);
        }
    }
    logins
        .iter()
        .filter_map(|login| {
            let issue = Issue {
                weak: is_weak(login.password.expose(), &login.username),
                reused: sites.get(login.password.expose()).map_or(0, |sites| sites.len() - 1),
            };
            (issue != Issue::default()).then(|| (login.id.clone(), issue))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generated_passwords_are_strong_and_differ() {
        for max in [0, 8, 12, 64] {
            let password = generate(max);
            let text = password.expose();
            assert_eq!(text.len(), if max == 0 || max > 20 { 20 } else { max as usize });
            for family in [LOWER, UPPER, DIGITS, SYMBOLS] {
                assert!(text.bytes().any(|b| family.contains(&b)), "famille absente");
            }
            assert_ne!(generate(max), password);
        }
        assert_eq!(generate(3).expose().len(), 8, "un champ minuscule ne rend pas le mot de passe trivial");
        assert!((0..50).all(|_| !is_weak(generate(0).expose(), "")));
    }

    #[test]
    fn random_numbers_cover_their_range() {
        let mut seen = [0; 7];
        for _ in 0..2000 {
            seen[below(7)] += 1;
        }
        assert!(seen.iter().all(|count| *count > 150), "{seen:?}");
    }

    #[test]
    fn weak_passwords_are_told_apart() {
        for weak in ["azerty", "motdepasse1", "P@ssw0rd!", "123456789", "aaaaaaaaaaaa", "Bonjour2024", "camille1990!", "abcdefghij"] {
            assert!(is_weak(weak, "camille@exemple.fr"), "{weak}");
        }
        for strong in ["cheval-agrafe-pile-correct", "xK4-pQz9!mWv2", "J'aime 3 chats roux"] {
            assert!(!is_weak(strong, "camille@exemple.fr"), "{strong}");
        }
    }

    #[test]
    fn reuse_counts_other_sites() {
        let login = |id: &str, site: &str, password: &str| Login {
            id: id.into(),
            origin: format!("https://{site}"),
            username: id.into(),
            password: password.into(),
            note: "".into(),
            created: 0,
            modified: 0,
            used: 0,
        };
        let issues = audit(&[
            login("1", "a.fr", "xK4-pQz9!mWv2"),
            login("2", "b.fr", "xK4-pQz9!mWv2"),
            login("3", "b.fr", "xK4-pQz9!mWv2"),
            login("4", "c.fr", "autre-Phrase-longue-7"),
        ]);
        assert_eq!(issues["1"], Issue { weak: false, reused: 1 });
        assert_eq!(issues["3"].reused, 1);
        assert!(!issues.contains_key("4"));
    }
}

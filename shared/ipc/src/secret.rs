//! Texte confidentiel (mot de passe) : effacé de la mémoire quand il n'est
//! plus utilisé, et jamais montré par `Debug` (journaux, messages d'erreur).

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use zeroize::Zeroize;

/// Mot de passe ou texte qui en contient un. Il se lit avec
/// [`Secret::expose`], pour que chaque lecture se voie dans le code.
#[derive(Clone, Default, Eq, PartialEq)]
pub struct Secret(String);

impl Secret {
    pub fn new(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// Le texte en clair : à ne jamais journaliser ni enregistrer tel quel.
    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl From<String> for Secret {
    fn from(text: String) -> Self {
        Self(text)
    }
}

impl From<&str> for Secret {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}

impl Drop for Secret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Même la longueur renseigne : elle n'est pas donnée.
        f.write_str(if self.0.is_empty() { "Secret(vide)" } else { "Secret(…)" })
    }
}

impl Serialize for Secret {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        // Sans le type attendu ni la valeur : l'erreur de `serde` pourrait la citer.
        String::deserialize(deserializer).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_the_text() {
        let secret = Secret::new("hunter2");
        assert_eq!(format!("{secret:?}"), "Secret(…)");
        assert_eq!(format!("{:?}", Some(&secret)), "Some(Secret(…))");
        assert_eq!(format!("{:?}", Secret::default()), "Secret(vide)");
        let json = serde_json::to_string(&secret).unwrap();
        assert_eq!(json, "\"hunter2\"");
        assert_eq!(serde_json::from_str::<Secret>(&json).unwrap(), secret);
    }

    #[test]
    fn messages_with_passwords_are_masked() {
        let fill = crate::ShellMsg::FillPassword {
            id: 1,
            origin: "https://exemple.fr".into(),
            field: 3,
            username: Some("camille".into()),
            password: Some("motdepasse-tres-secret".into()),
        };
        assert!(!format!("{fill:?}").contains("tres-secret"));
        let page = crate::EngineMsg::PasswordMessage {
            id: 1,
            source: "https://exemple.fr/".into(),
            body: "{\"p\":\"motdepasse-tres-secret\"}".into(),
        };
        assert!(!format!("{page:?}").contains("tres-secret"));
        let form = crate::ShellMsg::FillForm {
            id: 1,
            page: "https://exemple.fr".into(),
            origin: "https://exemple.fr".into(),
            frame: None,
            field: 1,
            values: "{\"cc-number\":[\"4242424242424242\"]}".into(),
        };
        assert!(!format!("{form:?}").contains("4242"));
    }
}

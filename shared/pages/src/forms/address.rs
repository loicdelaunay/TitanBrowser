//! Une adresse : ce qu'on en garde, ce qu'un formulaire en reçoit, et ce
//! qu'il faut proposer quand un formulaire en envoie une.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{Offer, Sent, Token, clean, countries, fold};

/// Longueur maximale d'un champ, en octets.
const MAX_FIELD: usize = 200;

/// Adresse enregistrée. `Debug` n'en montre rien : elle ne va pas aux journaux.
#[derive(Clone, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Address {
    pub given_name: String,
    pub family_name: String,
    pub organization: String,
    pub line1: String,
    pub line2: String,
    pub postal_code: String,
    pub city: String,
    pub region: String,
    /// Code ISO à deux lettres (« FR »), ou vide.
    pub country: String,
    pub phone: String,
    pub email: String,
}

impl fmt::Debug for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Address(…)")
    }
}

impl Address {
    fn fields(&self) -> [&String; 11] {
        [
            &self.given_name, &self.family_name, &self.organization, &self.line1, &self.line2, &self.postal_code, &self.city, &self.region,
            &self.country, &self.phone, &self.email,
        ]
    }

    fn fields_mut(&mut self) -> [&mut String; 11] {
        [
            &mut self.given_name, &mut self.family_name, &mut self.organization, &mut self.line1, &mut self.line2, &mut self.postal_code,
            &mut self.city, &mut self.region, &mut self.country, &mut self.phone, &mut self.email,
        ]
    }

    /// Champs nettoyés ; `None` si l'un d'eux est démesuré ou douteux, ou si
    /// le pays est inconnu. D'où qu'elle vienne, une adresse passe par ici.
    pub fn cleaned(mut self) -> Option<Self> {
        for field in self.fields_mut() {
            *field = clean(field, MAX_FIELD)?;
        }
        if !self.country.is_empty() {
            self.country = countries::code_of(&self.country)?.to_owned();
        }
        Some(self)
    }

    pub fn is_empty(&self) -> bool {
        self.fields().iter().all(|field| field.is_empty())
    }

    /// Assez complète pour être proposée à l'enregistrement.
    pub fn is_complete(&self) -> bool {
        !self.full_name().is_empty() && !self.line1.is_empty() && !self.city.is_empty() && !self.postal_code.is_empty()
    }

    pub fn full_name(&self) -> String {
        join(&[&self.given_name, &self.family_name], " ")
    }

    /// Nom, ou à défaut société, pour une liste.
    pub fn title(&self) -> String {
        [self.full_name(), self.organization.clone(), self.email.clone(), self.phone.clone()]
            .into_iter()
            .find(|text| !text.is_empty())
            .unwrap_or_else(|| "Sans nom".into())
    }

    /// Rue, code postal et ville sur une ligne.
    pub fn summary(&self) -> String {
        let city = join(&[&self.postal_code, &self.city], " ");
        let country = countries::names(&self.country).map_or("", |(french, _)| french);
        join(&[&self.line1, &self.line2, &city, country], ", ")
    }

    /// Ce que reçoit la page : seulement les champs qu'elle a annoncés,
    /// chacun avec les écritures possibles, de la meilleure à la moins bonne.
    pub fn values(&self, tokens: &[Token]) -> Value {
        let has = |token| tokens.contains(&token);
        let street = [join(&[&self.line1, &self.line2], "\n"), join(&[&self.line1, &self.line2], ", ")];
        let mut values = Map::new();
        for &token in tokens {
            let choices: Vec<String> = match token {
                Token::Name => vec![self.full_name()],
                Token::GivenName => vec![self.given_name.clone()],
                Token::FamilyName => vec![self.family_name.clone()],
                Token::Organization => vec![self.organization.clone()],
                Token::StreetAddress => street.to_vec(),
                // Pas de champ pour le complément : il suit la rue.
                Token::AddressLine1 if !has(Token::AddressLine2) => vec![street[1].clone(), self.line1.clone()],
                Token::AddressLine1 => vec![self.line1.clone()],
                Token::AddressLine2 => vec![self.line2.clone()],
                Token::PostalCode => vec![self.postal_code.clone(), self.postal_code.replace(' ', "")],
                Token::City => vec![self.city.clone()],
                Token::Region => vec![self.region.clone()],
                Token::Country => countries::names(&self.country)
                    .map(|(french, english)| vec![self.country.clone(), french.into(), english.into()])
                    .unwrap_or_default(),
                Token::Phone => vec![self.phone.clone(), self.phone.chars().filter(char::is_ascii_digit).collect()],
                Token::Email => vec![self.email.clone()],
                _ => continue,
            };
            // Absent plutôt que vide : la page efface alors ce que TitanFox y
            // avait écrit, sans toucher à une saisie.
            if choices.first().is_some_and(|text| !text.is_empty()) {
                values.insert(token.name().to_owned(), json!(choices));
            }
        }
        Value::Object(values)
    }

    /// Adresse envoyée par un formulaire ; `None` si rien n'y est utilisable.
    pub(super) fn from_sent(sent: &Sent) -> Option<Self> {
        let first = |token| sent.first(token).unwrap_or_default();
        let (mut given_name, mut family_name) = (first(Token::GivenName), first(Token::FamilyName));
        let name = first(Token::Name);
        if given_name.is_empty() && family_name.is_empty() {
            // « Camille de la Tour » : prénom, puis le reste. Se corrige dans la page de gestion.
            (given_name, family_name) = match name.trim().split_once(char::is_whitespace) {
                Some((given, family)) => (given.to_owned(), family.trim().to_owned()),
                None => (String::new(), name),
            };
        }
        let (mut line1, mut line2) = (first(Token::AddressLine1), first(Token::AddressLine2));
        if line1.is_empty() {
            let street = first(Token::StreetAddress);
            let mut lines = street.lines().map(str::trim).filter(|line| !line.is_empty());
            line1 = lines.next().unwrap_or_default().to_owned();
            if line2.is_empty() {
                line2 = lines.collect::<Vec<_>>().join(", ");
            }
        }
        // Pays illisible (texte d'invite, liste d'un site) : oublié, l'adresse reste bonne.
        let country = sent.all(Token::Country).iter().find_map(|text| countries::code_of(text)).unwrap_or_default().to_owned();
        let address = Self {
            given_name,
            family_name,
            organization: first(Token::Organization),
            line1,
            line2,
            postal_code: first(Token::PostalCode),
            city: first(Token::City),
            region: first(Token::Region),
            country,
            phone: first(Token::Phone),
            email: first(Token::Email),
        };
        address.cleaned().filter(|address| !address.is_empty())
    }

    /// Même personne au même endroit.
    fn same_place(&self, other: &Self) -> bool {
        let same = |a: &str, b: &str| fold(a) == fold(b);
        let (a, b) = (self.full_name(), other.full_name());
        let street = |address: &Self| fold(&join(&[&address.line1, &address.line2], " "));
        (same(&self.line1, &other.line1) || street(self) == street(other))
            && same(&self.city, &other.city)
            && fold(&self.postal_code).replace(' ', "") == fold(&other.postal_code).replace(' ', "")
            && (a.is_empty() || b.is_empty() || same(&a, &b))
    }
}

/// Que proposer après l'envoi de `sent`, d'après les adresses connues ?
/// `None` : rien de neuf. Une adresse connue est seulement complétée : un autre
/// téléphone ou courriel ne mérite pas une question à chaque commande.
pub fn decide(known: &[(String, Address)], sent: &Address) -> Option<Offer<Address>> {
    if !sent.is_complete() {
        return None;
    }
    let mut places = known.iter().filter(|(_, address)| address.same_place(sent)).peekable();
    if places.peek().is_none() {
        return Some(Offer::Save(sent.clone()));
    }
    let mut best = None;
    for (id, address) in places {
        let mut merged = address.clone();
        // La rue et son complément vont ensemble : écrits dans un seul champ
        // ou dans deux, ils ne disent rien de neuf.
        for (index, (field, new)) in merged.fields_mut().into_iter().zip(sent.fields()).enumerate() {
            if field.is_empty() && index != 4 {
                field.clone_from(new);
            }
        }
        if merged == *address {
            return None;
        }
        best.get_or_insert(Offer::Update(id.clone(), merged));
    }
    best
}

fn join(parts: &[&str], separator: &str) -> String {
    parts.iter().filter(|part| !part.is_empty()).copied().collect::<Vec<_>>().join(separator)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camille() -> Address {
        Address {
            given_name: "Camille".into(),
            family_name: "Essai".into(),
            line1: "12 rue des Lilas".into(),
            line2: "Bâtiment B".into(),
            postal_code: "75011".into(),
            city: "Paris".into(),
            country: "FR".into(),
            phone: "+33 6 00 00 00 00".into(),
            ..Address::default()
        }
    }

    #[test]
    fn a_page_only_gets_the_fields_it_shows() {
        let values = camille().values(&[Token::Name, Token::AddressLine1, Token::City, Token::Country, Token::Email]);
        assert_eq!(
            values,
            json!({
                "name": ["Camille Essai"], "address-line1": ["12 rue des Lilas, Bâtiment B", "12 rue des Lilas"],
                "address-level2": ["Paris"], "country": ["FR", "France", "France"],
            })
        );
        let values = camille().values(&[Token::AddressLine1, Token::AddressLine2, Token::StreetAddress, Token::CardNumber]);
        assert_eq!(values["address-line1"], json!(["12 rue des Lilas"]));
        assert_eq!(values["street-address"], json!(["12 rue des Lilas\nBâtiment B", "12 rue des Lilas, Bâtiment B"]));
        assert!(values.get("cc-number").is_none());
    }

    #[test]
    fn addresses_are_cleaned_and_checked() {
        let mut address = camille();
        address.city = " Paris ".into();
        address.country = "france".into();
        let address = address.cleaned().unwrap();
        assert_eq!((address.city.as_str(), address.country.as_str()), ("Paris", "FR"));
        for bad in ["a\nb", "x\u{202E}y", &"x".repeat(MAX_FIELD + 1)] {
            assert!(Address { line1: bad.into(), ..camille() }.cleaned().is_none());
        }
        assert!(Address { country: "Atlantide".into(), ..camille() }.cleaned().is_none());
        assert!(!format!("{:?}", camille()).contains("Lilas"));
    }

    #[test]
    fn only_news_is_offered() {
        let known = [("1".to_owned(), camille())];
        assert_eq!(decide(&known, &camille()), None);
        // Autre écriture, rue et complément ensemble, autre téléphone : rien de neuf.
        let mut same = Address { line1: "12, RUE DES LILAS, batiment B".into(), line2: String::new(), phone: "0600000000".into(), ..camille() };
        assert_eq!(decide(&known, &same), None);
        // Un courriel qui manquait complète l'adresse, sans rien changer d'autre.
        same.email = "camille@exemple.fr".into();
        let Some(Offer::Update(id, merged)) = decide(&known, &same) else { panic!("rien proposé") };
        assert_eq!((id.as_str(), &merged), ("1", &Address { email: "camille@exemple.fr".into(), ..camille() }));
        // Une autre personne, un autre endroit : une autre adresse.
        assert!(matches!(decide(&known, &Address { given_name: "Alix".into(), ..camille() }), Some(Offer::Save(_))));
        assert!(matches!(decide(&known, &Address { postal_code: "69001".into(), city: "Lyon".into(), ..camille() }), Some(Offer::Save(_))));
        // Incomplète : jamais proposée.
        assert_eq!(decide(&[], &Address { city: String::new(), ..camille() }), None);
        assert_eq!(decide(&[], &Address { given_name: String::new(), family_name: String::new(), ..camille() }), None);
    }

    #[test]
    fn lists_show_a_name_and_a_place() {
        assert_eq!(camille().title(), "Camille Essai");
        assert_eq!(camille().summary(), "12 rue des Lilas, Bâtiment B, 75011 Paris, France");
        assert_eq!(Address::default().title(), "Sans nom");
    }
}

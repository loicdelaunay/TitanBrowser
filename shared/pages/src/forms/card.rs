//! Une carte bancaire : numéro vérifié, réseau reconnu, échéance. Le
//! cryptogramme n'a de place nulle part ici : il n'est ni lu, ni gardé.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use titanfox_ipc::Secret;

use super::{Offer, Sent, Token, clean, fold};

const MAX_HOLDER: usize = 100;

/// Carte enregistrée.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Card {
    /// Nom du titulaire ; confidentiel lui aussi pour les journaux.
    pub holder: Secret,
    /// Chiffres seuls.
    pub number: Secret,
    pub month: u8,
    pub year: u16,
}

/// Réseau d'une carte, d'après ses premiers chiffres.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Network {
    Visa,
    Mastercard,
    Amex,
    Discover,
    Diners,
    Jcb,
    UnionPay,
    Maestro,
    Unknown,
}

impl Network {
    pub fn of(number: &str) -> Self {
        let start = |digits: usize| number.get(..digits).and_then(|text| text.parse::<u32>().ok()).unwrap_or(0);
        let (two, three, four, six) = (start(2), start(3), start(4), start(6));
        match number.len() {
            13 | 16 | 19 if number.starts_with('4') => Self::Visa,
            16 if (51..=55).contains(&two) || (2221..=2720).contains(&four) => Self::Mastercard,
            15 if two == 34 || two == 37 => Self::Amex,
            14..=19 if (300..=305).contains(&three) || matches!(two, 36 | 38 | 39) => Self::Diners,
            16..=19 if (3528..=3589).contains(&four) => Self::Jcb,
            16..=19 if four == 6011 || (644..=649).contains(&three) || two == 65 || (622_126..=622_925).contains(&six) => Self::Discover,
            16..=19 if two == 62 => Self::UnionPay,
            12..=19 if two == 50 || (56..=69).contains(&two) => Self::Maestro,
            _ => Self::Unknown,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Visa => "Visa",
            Self::Mastercard => "Mastercard",
            Self::Amex => "American Express",
            Self::Discover => "Discover",
            Self::Diners => "Diners Club",
            Self::Jcb => "JCB",
            Self::UnionPay => "UnionPay",
            Self::Maestro => "Maestro",
            Self::Unknown => "Carte",
        }
    }
}

/// Chiffres d'un numéro saisi avec des espaces ou des tirets ; `None` s'il
/// contient autre chose, n'a pas la longueur d'une carte ou échoue au contrôle
/// de Luhn (faute de frappe, carte masquée).
pub fn digits(text: &str) -> Option<Secret> {
    if text.len() > 40 || !text.chars().all(|c| c.is_ascii_digit() || matches!(c, ' ' | '-' | '\u{a0}' | '\u{202f}')) {
        return None;
    }
    let digits: Secret = text.chars().filter(char::is_ascii_digit).collect::<String>().into();
    let number = digits.expose();
    ((12..=19).contains(&number.len()) && luhn(number) && number.bytes().any(|b| b != b'0')).then_some(digits)
}

/// Contrôle de Luhn d'une suite de chiffres.
fn luhn(number: &str) -> bool {
    let sum: u32 = number
        .bytes()
        .rev()
        .enumerate()
        .map(|(index, byte)| {
            let digit = u32::from(byte - b'0');
            if index % 2 == 0 { digit } else { digit * 2 / 10 + digit * 2 % 10 }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// Mois d'une échéance : « 04 », « 4 », « 04 - avril », « avril », « Apr ».
fn month_of(text: &str) -> Option<u8> {
    const MONTHS: [[&str; 2]; 12] = [
        ["janv", "jan"], ["fevr", "feb"], ["mars", "mar"], ["avr", "apr"], ["mai", "may"], ["juin", "jun"], ["juil", "jul"], ["aou", "aug"],
        ["sept", "sep"], ["oct", "oct"], ["nov", "nov"], ["dec", "dec"],
    ];
    let text = fold(text);
    let leading: String = text.chars().take_while(char::is_ascii_digit).collect();
    if !leading.is_empty() {
        return leading.parse().ok().filter(|month| (1..=12).contains(month));
    }
    let position = |test: &dyn Fn(&[&str; 2]) -> bool| MONTHS.iter().position(|names| test(names)).map(|index| index as u8 + 1);
    text.split(' ').find_map(|word| position(&|names: &[&str; 2]| names.iter().any(|name| word.starts_with(name))))
}

/// Année sur deux ou quatre chiffres.
pub fn year_of(text: &str) -> Option<u16> {
    let text = text.trim();
    let year: u16 = text.parse().ok()?;
    match text.len() {
        2 => Some(2000 + year),
        4 => (2000..2100).contains(&year).then_some(year),
        _ => None,
    }
}

/// Échéance d'un seul champ : « 04/27 », « 04 / 2027 », « 0427 », « 2027-04 ».
pub fn expiry_of(text: &str) -> Option<(u8, u16)> {
    let parts: Vec<&str> = text.split(|c: char| !c.is_ascii_digit()).filter(|part| !part.is_empty()).collect();
    match parts[..] {
        [year, month] if year.len() == 4 => Some((month_of(month)?, year_of(year)?)),
        [month, year] => Some((month_of(month)?, year_of(year)?)),
        [all] if all.len() == 4 || all.len() == 6 => Some((month_of(&all[..2])?, year_of(&all[2..])?)),
        _ => None,
    }
}

impl Card {
    /// Carte vérifiée ; l'erreur dit quoi corriger.
    pub fn checked(holder: &str, number: &str, month: u8, year: u16) -> Result<Self, &'static str> {
        Ok(Self {
            holder: clean(holder, MAX_HOLDER).ok_or("nom du titulaire trop long")?.into(),
            number: digits(number).ok_or("numéro de carte incorrect : vérifiez ses chiffres")?,
            month: (1..=12).contains(&month).then_some(month).ok_or("mois d'expiration incorrect (1 à 12)")?,
            year: (2000..2100).contains(&year).then_some(year).ok_or("année d'expiration incorrecte")?,
        })
    }

    pub fn network(&self) -> Network {
        Network::of(self.number.expose())
    }

    /// Les 4 derniers chiffres : tout ce qu'on montre sans confirmation.
    pub fn last4(&self) -> &str {
        let number = self.number.expose();
        &number[number.len().saturating_sub(4)..]
    }

    /// « Visa •••• 4242 ».
    pub fn title(&self) -> String {
        format!("{} •••• {}", self.network().name(), self.last4())
    }

    /// « 04/27 ».
    pub fn expiry(&self) -> String {
        format!("{:02}/{:02}", self.month, self.year % 100)
    }

    /// Une carte vaut jusqu'à la fin de son mois d'échéance.
    pub fn expired(&self, (year, month): (u16, u8)) -> bool {
        (self.year, self.month) < (year, month)
    }

    /// Ce que reçoit la page : seulement les champs qu'elle a annoncés.
    pub fn values(&self, tokens: &[Token]) -> Secret {
        let (month, year) = (format!("{:02}", self.month), self.year.to_string());
        let mut values = Map::new();
        for &token in tokens {
            let choices = match token {
                Token::CardName if !self.holder.is_empty() => json!([self.holder.expose()]),
                Token::CardNumber => json!([self.number.expose()]),
                Token::CardMonth => json!([month]),
                Token::CardYear => json!([year]),
                Token::CardExpiry => json!([month, year]),
                Token::CardType => match self.network() {
                    Network::Unknown => continue,
                    Network::Amex => json!(["American Express", "Amex"]),
                    network => json!([network.name()]),
                },
                _ => continue,
            };
            values.insert(token.name().to_owned(), choices);
        }
        let text = Value::Object(values);
        let secret = Secret::new(text.to_string());
        // Efface les copies du numéro.
        if let Value::Object(fields) = text {
            for value in fields.into_iter().flat_map(|(_, value)| if let Value::Array(list) = value { list } else { Vec::new() }) {
                if let Value::String(text) = value {
                    drop(Secret::new(text));
                }
            }
        }
        secret
    }
}

/// Carte envoyée par un formulaire, peut-être en plusieurs morceaux : chez
/// certains prestataires, chaque case est un cadre à part.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardDraft {
    pub holder: Secret,
    pub number: Option<Secret>,
    pub month: Option<u8>,
    pub year: Option<u16>,
}

impl CardDraft {
    pub(super) fn from_sent(sent: &Sent) -> Option<Self> {
        let (mut month, mut year) = (
            sent.all(Token::CardMonth).iter().find_map(|text| month_of(text)),
            sent.all(Token::CardYear).iter().find_map(|text| year_of(text)),
        );
        if let Some((m, y)) = sent.all(Token::CardExpiry).iter().find_map(|text| expiry_of(text)) {
            (month, year) = (Some(m), Some(y));
        }
        let draft = Self {
            holder: sent.first(Token::CardName).and_then(|name| clean(&name, MAX_HOLDER)).unwrap_or_default().into(),
            number: sent.all(Token::CardNumber).iter().find_map(|text| digits(text)),
            month,
            year,
        };
        (draft != Self::default()).then_some(draft)
    }

    /// Complète avec un autre morceau, plus récent.
    pub fn merge(&mut self, newer: Self) {
        if !newer.holder.is_empty() {
            self.holder = newer.holder;
        }
        self.number = newer.number.or(self.number.take());
        self.month = newer.month.or(self.month);
        self.year = newer.year.or(self.year);
    }

    pub fn complete(&self) -> Option<Card> {
        Card::checked(self.holder.expose(), self.number.as_ref()?.expose(), self.month?, self.year?).ok()
    }
}

/// Que proposer après l'envoi de `sent` ? `today` : année et mois en cours ;
/// une carte périmée n'est jamais proposée.
pub fn decide(known: &[(String, Card)], sent: &Card, today: (u16, u8)) -> Option<Offer<Card>> {
    if sent.expired(today) {
        return None;
    }
    let Some((id, card)) = known.iter().find(|(_, card)| card.number == sent.number) else { return Some(Offer::Save(sent.clone())) };
    let renewed = (sent.year, sent.month) > (card.year, card.month);
    let named = card.holder.is_empty() && !sent.holder.is_empty();
    if !renewed && !named {
        return None;
    }
    let mut merged = card.clone();
    if renewed {
        (merged.month, merged.year) = (sent.month, sent.year);
    }
    if named {
        merged.holder = sent.holder.clone();
    }
    Some(Offer::Update(id.clone(), merged))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Numéros d'essai publics, sans compte derrière.
    const VISA: &str = "4242 4242 4242 4242";

    fn visa() -> Card {
        Card::checked("Camille Essai", VISA, 4, 2030).unwrap()
    }

    #[test]
    fn numbers_are_checked_with_luhn() {
        for (number, network) in [
            (VISA, Network::Visa),
            ("5555-5555-5555-4444", Network::Mastercard),
            ("2223003122003222", Network::Mastercard),
            ("378282246310005", Network::Amex),
            ("6011111111111117", Network::Discover),
            ("3056930009020004", Network::Diners),
            ("36227206271667", Network::Diners),
            ("3566002020360505", Network::Jcb),
            ("6205500000000000004", Network::UnionPay),
            ("6759649826438453", Network::Maestro),
        ] {
            let digits = digits(number).unwrap_or_else(|| panic!("{number} refusé"));
            assert_eq!(Network::of(digits.expose()), network, "{number}");
        }
        for bad in ["4242424242424241", "4242", "0000000000000000", "", "4242 4242 4242 424a", "**** **** **** 4242", &"4".repeat(60)] {
            assert!(digits(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn expiries_are_read_however_they_are_written() {
        for text in ["04/27", "04 / 27", "4/2027", "0427", "042027", "2027-04", "04-27"] {
            assert_eq!(expiry_of(text), Some((4, 2027)), "{text}");
        }
        for bad in ["13/27", "00/27", "27", "", "04/27/12", "04/1999"] {
            assert_eq!(expiry_of(bad), None, "{bad}");
        }
        for (text, month) in [("04", 4), ("4", 4), ("04 - avril", 4), ("Avril", 4), ("Août", 8), ("Dec", 12), ("Février", 2), ("May", 5), ("Mars", 3), ("juil.", 7), ("June", 6)] {
            assert_eq!(month_of(text), Some(month), "{text}");
        }
        assert_eq!(month_of("Mois"), None);
        assert_eq!(year_of("27"), Some(2027));
    }

    #[test]
    fn a_page_only_gets_the_fields_it_shows_and_never_a_code() {
        let values: Value = serde_json::from_str(visa().values(&[Token::CardNumber, Token::CardExpiry, Token::City]).expose()).unwrap();
        assert_eq!(values, json!({ "cc-number": ["4242424242424242"], "cc-exp": ["04", "2030"] }));
        assert!(!format!("{:?}", visa()).contains("4242"));
        assert_eq!((visa().title().as_str(), visa().expiry().as_str()), ("Visa •••• 4242", "04/30"));
    }

    #[test]
    fn only_a_new_or_renewed_card_is_offered() {
        let known = [("1".to_owned(), visa())];
        let today = (2026, 12);
        assert_eq!(decide(&known, &visa(), today), None);
        assert!(matches!(decide(&[], &visa(), today), Some(Offer::Save(_))));
        let renewed = Card { year: 2033, holder: Secret::default(), ..visa() };
        assert_eq!(decide(&known, &renewed, today), Some(Offer::Update("1".into(), Card { year: 2033, ..visa() })));
        assert_eq!(decide(&known, &Card { year: 2028, ..visa() }, today), None, "échéance plus ancienne");
        assert_eq!(decide(&[], &Card { year: 2026, month: 11, ..visa() }, today), None, "carte périmée");
        assert!(!Card { year: 2026, month: 12, ..visa() }.expired(today), "valable jusqu'à la fin du mois");
    }

    #[test]
    fn a_card_in_several_frames_is_put_together() {
        let mut draft = CardDraft { number: digits(VISA), ..CardDraft::default() };
        assert!(draft.complete().is_none());
        draft.merge(CardDraft { month: Some(4), year: Some(2030), ..CardDraft::default() });
        draft.merge(CardDraft { holder: "Camille Essai".into(), ..CardDraft::default() });
        assert_eq!(draft.complete(), Some(visa()));
    }
}

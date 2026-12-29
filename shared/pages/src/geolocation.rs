//! Position donnée aux pages par le navigateur, pour WebKit sous macOS (voir
//! `assets/geolocation.js`, qui décrit les messages). La page peut écrire ces
//! messages elle-même : c'est au navigateur de vérifier l'autorisation
//! `geolocation` avec l'origine donnée par le moteur.

use serde::{Deserialize, Serialize};
use serde_json::json;

pub const MESSAGE_PREFIX: &str = "__tf_geo:";
/// Nom de l'autorisation dans la base (`permissions`), le même partout.
pub const PERMISSION: &str = "geolocation";
pub const SCRIPT: &str = include_str!("../assets/geolocation.js");

/// Codes de `GeolocationPositionError`.
pub const DENIED: u8 = 1;
pub const UNAVAILABLE: u8 = 2;

const MAX_MESSAGE: usize = 200;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PageMessage {
    /// `watch` : la suivre, au lieu de la donner une fois.
    Ask { id: u64, watch: bool, precise: bool },
    Stop { id: u64 },
}

/// Lit un message (sans son préfixe) ; `None` s'il est mal formé.
pub fn parse(body: &str) -> Option<PageMessage> {
    #[derive(Deserialize)]
    struct Raw {
        k: String,
        i: u64,
        #[serde(default)]
        h: bool,
    }
    let raw: Raw = (body.len() <= MAX_MESSAGE).then(|| serde_json::from_str(body).ok())??;
    match raw.k.as_str() {
        "get" => Some(PageMessage::Ask { id: raw.i, watch: false, precise: raw.h }),
        "watch" => Some(PageMessage::Ask { id: raw.i, watch: true, precise: raw.h }),
        "stop" => Some(PageMessage::Stop { id: raw.i }),
        _ => None,
    }
}

/// Position mesurée ; `None` : inconnue.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Coordinates {
    pub latitude: f64,
    pub longitude: f64,
    pub accuracy: f64,
    pub altitude: Option<f64>,
    pub altitude_accuracy: Option<f64>,
    pub heading: Option<f64>,
    pub speed: Option<f64>,
}

/// `time` : date de la mesure, en millisecondes depuis 1970.
pub fn position_script(ids: &[u64], time: f64, coordinates: &Coordinates) -> String {
    format!("window.__tfGeolocation && __tfGeolocation.position({});", json!({ "i": ids, "t": time, "c": coordinates }))
}

pub fn error_script(ids: &[u64], code: u8) -> String {
    format!("window.__tfGeolocation && __tfGeolocation.error({}, {code});", json!(ids))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_read_and_bounded() {
        assert_eq!(parse(r#"{"k":"watch","i":3,"h":true}"#), Some(PageMessage::Ask { id: 3, watch: true, precise: true }));
        assert_eq!(parse(r#"{"k":"get","i":1}"#), Some(PageMessage::Ask { id: 1, watch: false, precise: false }));
        assert_eq!(parse(r#"{"k":"stop","i":3}"#), Some(PageMessage::Stop { id: 3 }));
        for bad in ["", "{}", r#"{"k":"autre","i":1}"#, r#"{"k":"get","i":-1}"#, &" ".repeat(300)] {
            assert_eq!(parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn answers_name_what_is_unknown() {
        let place = Coordinates { latitude: 48.85, longitude: 2.35, accuracy: 20., altitude: None, altitude_accuracy: None, heading: None, speed: None };
        let script = position_script(&[1, 2], 1000., &place);
        assert!(script.contains(r#""i":[1,2]"#) && script.contains(r#""altitudeAccuracy":null"#) && script.contains("48.85"), "{script}");
        assert_eq!(error_script(&[4], DENIED), "window.__tfGeolocation && __tfGeolocation.error([4], 1);");
    }
}

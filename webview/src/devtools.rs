//! Protocole DevTools : ce qui se calcule sans WebView (essayé partout).
#![cfg_attr(not(windows), allow(dead_code))]

use serde_json::{Value, json};

/// Une émulation de média est-elle demandée ? Des valeurs vides rendent la
/// main au navigateur.
pub fn emulates_media(params: &Value) -> bool {
    let filled = |value: &Value| value.as_str().is_some_and(|text| !text.is_empty());
    filled(&params["media"]) || params["features"].as_array().is_some_and(|list| list.iter().any(|f| filled(&f["value"])))
}

/// Paramètres de `Emulation.setEmulatedMedia`. Chaque appel remplace le
/// précédent : l'émulation demandée par un assistant garde donc la réduction
/// des animations choisie par l'utilisateur, sauf s'il la règle lui-même.
pub fn media_params(emulated: Option<&Value>, reduced_motion: bool) -> Value {
    const MOTION: &str = "prefers-reduced-motion";
    let mut params = emulated.cloned().unwrap_or_else(|| json!({}));
    let mut features = params["features"].as_array().cloned().unwrap_or_default();
    let chosen = features.iter().any(|f| f["name"] == MOTION && f["value"].as_str().is_some_and(|value| !value.is_empty()));
    if reduced_motion && !chosen {
        features.retain(|feature| feature["name"] != MOTION);
        features.push(json!({ "name": MOTION, "value": "reduce" }));
    }
    params["features"] = Value::Array(features);
    params
}

/// Message d'une commande refusée. WebView2 rend un code d'erreur peu
/// parlant, et souvent la réponse de Chromium à côté.
pub fn error_message(method: &str, reply: &str, code: &str) -> String {
    let reply: Value = serde_json::from_str(reply).unwrap_or(Value::Null);
    let error = if reply["error"].is_object() { &reply["error"] } else { &reply };
    match error["message"].as_str() {
        Some(message) => match error["data"].as_str() {
            Some(data) => format!("{message} ({data})"),
            None => message.to_owned(),
        },
        None => format!("{method} : {code}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reduced_motion_survives_the_emulation_of_an_assistant() {
        assert_eq!(media_params(None, false), json!({ "features": [] }));
        let reduce = json!({ "name": "prefers-reduced-motion", "value": "reduce" });
        assert_eq!(media_params(None, true), json!({ "features": [reduce] }));

        let dark = json!({ "name": "prefers-color-scheme", "value": "dark" });
        let asked = json!({ "media": "print", "features": [dark, { "name": "prefers-reduced-motion", "value": "" }] });
        assert!(emulates_media(&asked));
        assert_eq!(media_params(Some(&asked), true), json!({ "media": "print", "features": [dark, reduce] }));

        let chosen = json!({ "features": [{ "name": "prefers-reduced-motion", "value": "no-preference" }] });
        assert_eq!(media_params(Some(&chosen), true), chosen);
        assert!(!emulates_media(&json!({ "media": "", "features": [{ "name": "prefers-color-scheme", "value": "" }] })));
    }

    #[test]
    fn errors_say_what_chromium_said() {
        assert_eq!(error_message("A.b", r#"{"code":-32000,"message":"No dialog is showing"}"#, "0x80070057"), "No dialog is showing");
        assert_eq!(error_message("A.b", r#"{"error":{"message":"Invalid","data":"champ x"}}"#, ""), "Invalid (champ x)");
        assert_eq!(error_message("A.b", "", "0x80070057"), "A.b : 0x80070057");
    }
}

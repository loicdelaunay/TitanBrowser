//! Pont pour essayer le script des adresses et des cartes hors de TitanFox,
//! dans un Chromium piloté (voir `tests/essai-formulaires.mjs`), avec la vraie
//! lecture des messages et les vrais scripts de remplissage.
//!
//!   cargo run -p titanfox-pages --example pont_forms
//!
//! Première ligne écrite : les scripts. Ensuite, une ligne lue `{"body"}` donne
//! le message compris (`{"message"}`, `null` s'il est refusé), `{"place"}` la
//! place d'un cadre, et `{"fill": {"origin", "frame", "field", "tokens"}}` le
//! script qui remplit. L'adresse est fictive, la carte un numéro d'essai public.

use std::io::{BufRead, Write};

use serde_json::{Value, json};
use titanfox_ipc::Secret;
use titanfox_pages::forms::{self, Address, Card, CardDraft, PageMessage};

fn main() -> std::io::Result<()> {
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "{}",
        json!({
            "script": forms::document_script(true, true, true), "private": forms::document_script(true, true, false),
            "addresses": forms::document_script(true, false, true), "stop": forms::STOP_SCRIPT, "place": forms::FRAME_PLACE_SCRIPT,
        })
    )?;
    let address = Address {
        given_name: "Camille".into(),
        family_name: "Essai".into(),
        organization: "TitanFox".into(),
        line1: "12 rue des Lilas".into(),
        line2: "Bâtiment B".into(),
        postal_code: "75011".into(),
        city: "Paris".into(),
        region: "Île-de-France".into(),
        country: "FR".into(),
        phone: "+33 6 00 00 00 00".into(),
        email: "camille@exemple.fr".into(),
    };
    let card = Card::checked("Camille Essai", "4242 4242 4242 4242", 4, 2030).expect("carte d'essai");
    for line in std::io::stdin().lock().lines() {
        let ask: Value = serde_json::from_str(&line?).unwrap_or_default();
        let answer = if let Some(fill) = ask.get("fill") {
            let tokens: Vec<forms::Token> = serde_json::from_value(fill["tokens"].clone()).unwrap_or_default();
            let values = if tokens.iter().any(|token| token.is_card()) {
                card.values(&tokens)
            } else {
                // `other` : une seconde adresse, sans complément.
                let address = if fill["other"] == json!(true) {
                    Address { line1: "3 place du Marché".into(), line2: String::new(), postal_code: "1000".into(), city: "Bruxelles".into(), country: "BE".into(), ..address.clone() }
                } else {
                    address.clone()
                };
                Secret::new(address.values(&tokens).to_string())
            };
            let field = fill["field"].as_u64().unwrap_or(0) as u32;
            json!({ "script": forms::fill_script(fill["origin"].as_str().unwrap_or(""), fill["frame"] == json!(true), field, &values).expose() })
        } else if let Some(place) = ask.get("place") {
            json!({ "place": place.as_str().and_then(forms::frame_place) })
        } else {
            json!({ "message": ask["body"].as_str().and_then(|body| body.strip_prefix(forms::MESSAGE_PREFIX)).and_then(forms::parse).map(show) })
        };
        writeln!(out, "{answer}")?;
        out.flush()?;
    }
    Ok(())
}

fn show(message: PageMessage) -> Value {
    let card = |draft: &CardDraft| {
        json!({ "number": draft.number.as_ref().map(Secret::expose), "month": draft.month, "year": draft.year, "holder": draft.holder.expose() })
    };
    match message {
        PageMessage::Focus(f) => json!({
            "kind": "focus", "field": f.field, "what": format!("{:?}", f.kind), "tokens": f.tokens.iter().map(|t| t.name()).collect::<Vec<_>>(),
            "rect": [f.rect.x, f.rect.y, f.rect.width, f.rect.height],
        }),
        PageMessage::Blur(field) => json!({ "kind": "blur", "field": field }),
        PageMessage::Moved => json!({ "kind": "moved" }),
        PageMessage::Gone => json!({ "kind": "gone" }),
        PageMessage::Draft(draft) => json!({ "kind": "draft", "card": card(&draft) }),
        PageMessage::Submit(s) => json!({ "kind": "submit", "sure": s.sure, "address": s.address, "card": s.card.as_ref().map(card) }),
    }
}

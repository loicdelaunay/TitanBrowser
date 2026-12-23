//! Mêmes outils quand le moteur ne connaît pas le protocole DevTools (WebKit
//! sur Mac, Servo) : ils passent par du JavaScript exécuté dans la page.

use serde_json::Value;

use crate::ctx::{Ctx, Output};

/// Outils disponibles sans protocole DevTools.
pub fn supports(_name: &str) -> bool {
    false
}

pub fn run(_ctx: &Ctx, name: &str, _args: &Value) -> Result<Output, String> {
    Err(format!("« {name} » n'existe pas avec ce moteur"))
}

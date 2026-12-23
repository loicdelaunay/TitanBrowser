//! Mêmes outils quand le moteur ne connaît pas le protocole DevTools (WebKit
//! sur Mac, Servo) : ils passent par du JavaScript exécuté dans la page
//! (`assets/lite.js`). Les noms, paramètres et réponses restent ceux de Chrome.
//!
//! Limites : la souris et le clavier sont simulés (`isTrusted` est faux, pas
//! de `:hover`), les cadres d'un autre site sont invisibles, et la console et
//! le réseau ne sont suivis que depuis la première commande sur la page.

mod actions;
mod navigation;
mod observe;
mod page;
mod screenshot;

use serde_json::Value;

use crate::ctx::{Ctx, Output};

type Run = fn(&Ctx, &Value) -> Result<Output, String>;

const TOOLS: &[(&str, Run)] = &[
    ("list_pages", navigation::list_pages),
    ("new_page", navigation::new_page),
    ("close_page", navigation::close_page),
    ("select_page", navigation::select_page),
    ("navigate_page", navigation::navigate_page),
    ("resize_page", navigation::resize_page),
    ("open_devtools", navigation::open_devtools),
    ("wait_for", observe::wait_for),
    ("take_snapshot", observe::take_snapshot),
    ("get_page_text", observe::get_page_text),
    ("list_console_messages", observe::list_console_messages),
    ("get_console_message", observe::get_console_message),
    ("list_network_requests", observe::list_network_requests),
    ("take_screenshot", screenshot::take_screenshot),
    ("click", actions::click),
    ("hover", actions::hover),
    ("fill", actions::fill),
    ("fill_form", actions::fill_form),
    ("type_text", actions::type_text),
    ("press_key", actions::press_key),
    ("evaluate_script", actions::evaluate_script),
];

/// Outils disponibles sans protocole DevTools.
pub fn supports(name: &str) -> bool {
    TOOLS.iter().any(|tool| tool.0 == name)
}

pub fn run(ctx: &Ctx, name: &str, args: &Value) -> Result<Output, String> {
    let (_, run) = TOOLS.iter().find(|tool| tool.0 == name).ok_or_else(|| format!("« {name} » n'existe pas avec ce moteur"))?;
    run(ctx, args)
}

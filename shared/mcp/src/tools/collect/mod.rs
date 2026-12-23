//! Observer la page : console, requêtes réseau, styles CSS, points de journalisation.

use serde_json::Value;

use super::Tool;
use crate::ctx::PageState;

pub const TOOLS: &[Tool] = &[];

/// État gardé pour une page.
#[derive(Default)]
pub struct State {}

/// Événement DevTools d'une page suivie ; ne doit pas appeler le navigateur.
pub fn on_event(_page: &PageState, _session: Option<&str>, _method: &str, _params: &Value) {}

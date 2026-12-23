//! Observer la page : console, requêtes réseau, styles CSS, points de journalisation.
//!
//! La collecte commence quand la page est suivie ([`follow`]) : ses domaines
//! DevTools sont activés et ses événements rangés dans [`State`], où les outils
//! les relisent. Trois navigations sont gardées, dans des limites de nombre et
//! de taille.

mod console;
mod css;
mod css_names;
mod issues;
mod logpoints;
mod network;
mod nodes;
mod preview;

use std::ops::Range;
use std::time::Duration;

use serde_json::{Value, json};

use super::Tool;
use crate::ctx::{Ctx, Output, PageId, PageState, lock, number};

pub const TOOLS: &[Tool] =
    &[console::LIST, console::GET, network::LIST, network::GET, css::GET, logpoints::SET];

/// Navigations gardées : la page affichée et les deux précédentes.
const NAVIGATIONS: u32 = 3;

/// Cadres et workers en attente d'être suivis.
const MAX_ARRIVED: usize = 100;

/// Attente de chaque commande d'activation : une page bloquée (dialogue
/// ouvert, boucle sans fin) ne doit pas retenir l'outil longtemps.
const ENABLE_TIMEOUT: Duration = Duration::from_secs(5);

const EVENTS: &[&str] = &[
    "Page.frameNavigated",
    "Runtime.consoleAPICalled",
    "Runtime.exceptionThrown",
    "Log.entryAdded",
    "Audits.issueAdded",
    "Network.requestWillBeSent",
    "Network.requestWillBeSentExtraInfo",
    "Network.responseReceived",
    "Network.responseReceivedExtraInfo",
    "Network.loadingFinished",
    "Network.loadingFailed",
    "Target.attachedToTarget",
    "CSS.styleSheetAdded",
    "Debugger.scriptParsed",
];

/// État gardé pour une page.
#[derive(Default)]
pub struct State {
    followed: bool,
    /// Le suivi a commencé après le chargement du document affiché : ce qui
    /// s'est passé avant manque.
    partial: bool,
    navigation: u32,
    /// Cadres et workers attachés (session, type), dont les domaines restent à
    /// activer : impossible depuis `on_event`.
    arrived: Vec<(String, String)>,
    pub console: console::Store,
    network: network::Store,
    sheets: css::Sheets,
    logpoints: logpoints::State,
}

/// Événement DevTools d'une page suivie ; ne doit pas appeler le navigateur.
pub fn on_event(page: &PageState, session: Option<&str>, method: &str, params: &Value) {
    let mut state = lock(&page.collect);
    let state = &mut *state;
    let navigation = state.navigation;
    match method {
        "Page.frameNavigated" if session.is_none() && params["frame"].get("parentId").is_none() => {
            state.navigation += 1;
            state.partial = false;
            state.console.navigated(state.navigation);
            state.network.navigated(state.navigation, params["frame"]["loaderId"].as_str().unwrap_or_default());
            state.sheets.clear();
            state.logpoints.scripts.clear();
        },
        "Runtime.consoleAPICalled" => state.console.logged(navigation, session, params),
        "Runtime.exceptionThrown" => state.console.thrown(navigation, session, &params["exceptionDetails"]),
        "Log.entryAdded" => state.console.entry(navigation, session, &params["entry"]),
        "Audits.issueAdded" => state.console.issue(navigation, session, &params["issue"]),
        "CSS.styleSheetAdded" => state.sheets.add(&params["header"]),
        "Debugger.scriptParsed" if session.is_none() => state.logpoints.parsed(params),
        "Target.attachedToTarget" => {
            let kind = params["targetInfo"]["type"].as_str().unwrap_or_default();
            if let Some(child) = params["sessionId"].as_str()
                && matches!(kind, "iframe" | "worker")
            {
                // Sans appel d'outil depuis longtemps : les plus anciens ont sans doute disparu.
                if state.arrived.len() >= MAX_ARRIVED {
                    state.arrived.remove(0);
                }
                state.arrived.push((child.to_owned(), kind.to_owned()));
            }
        },
        _ => {
            if let Some(event) = method.strip_prefix("Network.") {
                state.network.on_event(navigation, session, event, params);
            }
        },
    }
}

/// Commence à suivre une page, si ce n'est déjà fait : ses messages et ses
/// requêtes sont gardés à partir de là. Peu coûteux une fois la page suivie.
///
/// Appelé avant chaque outil qui vise une page. Si le moteur est relancé,
/// l'état est neuf (`Sessions::forget`) et le suivi repart. Les cadres d'autres
/// sites et les workers sont pris en compte à l'appel qui suit leur arrivée.
pub fn follow(ctx: &Ctx, page: PageId) -> Result<(), String> {
    if !ctx.backend.has_cdp() {
        return Ok(());
    }
    let state = ctx.sessions.page(page);
    if !lock(&state.collect).followed {
        ctx.backend.watch(page, EVENTS)?;
        let call = |method: &str, params: Value| ctx.cdp_in(page, None, method, params, ENABLE_TIMEOUT);
        let tree = call("Page.getFrameTree", json!({}))?;
        call("Page.enable", json!({}))?;
        enable(ctx, page, None)?;
        let mut state = lock(&state.collect);
        state.followed = true;
        state.partial = state.navigation == 0 && tree["frameTree"]["frame"]["url"] != "about:blank";
    }
    // Un cadre attaché peut lui-même en faire apparaître d'autres.
    for _ in 0..4 {
        let arrived = std::mem::take(&mut lock(&state.collect).arrived);
        if arrived.is_empty() {
            break;
        }
        for (session, kind) in arrived {
            // Le cadre a pu disparaître entre-temps : sans conséquence.
            if let Err(error) = enable(ctx, page, Some(&session)) {
                log::debug!("MCP : {kind} de la page {page} non suivi : {error}");
            }
        }
    }
    Ok(())
}

fn enable(ctx: &Ctx, page: PageId, session: Option<&str>) -> Result<(), String> {
    let call = |method: &str, params: Value| ctx.cdp_in(page, session, method, params, ENABLE_TIMEOUT);
    call("Network.enable", json!({ "maxPostDataSize": network::INLINE_POST_DATA }))?;
    // Runtime, Log et Audits rejouent ce que le moteur a gardé depuis le chargement.
    call("Runtime.enable", json!({}))?;
    for (method, params) in [
        ("Log.enable", json!({})),
        ("Audits.enable", json!({})),
        ("Target.setAutoAttach", json!({ "autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true })),
    ] {
        // Absents de certaines cibles (workers).
        if let Err(error) = call(method, params) {
            log::debug!("MCP : {method} : {error}");
        }
    }
    Ok(())
}

/// Page visée par un outil de cette famille, réveillée et suivie.
fn target(ctx: &Ctx, args: &Value) -> Result<PageId, String> {
    let page = ctx.web_page(args)?.id;
    follow(ctx, page)?;
    Ok(page)
}

/// Avertit que le début du chargement a échappé à la collecte.
fn warn_partial(out: &mut Output, partial: bool, what: &str) {
    if partial {
        out.push(format!(
            "Note : cette page était déjà chargée quand TitanFox a commencé à la suivre ; {what}. \
             Pour tout avoir, rechargez-la (navigate_page, type \"reload\") puis rappelez cet outil."
        ));
    }
}

/// Paramètres communs aux listes paginées.
fn pagination(what: &str) -> [(&'static str, Value); 2] {
    [
        (
            "pageSize",
            json!({ "type": "integer", "minimum": 1, "description": format!("Nombre maximal de {what} à renvoyer. Sans lui, tout est renvoyé.") }),
        ),
        (
            "pageIdx",
            json!({ "type": "integer", "minimum": 0, "description": "Numéro de la page de résultats, à partir de 0. Sans effet sans pageSize." }),
        ),
    ]
}

/// Éléments à montrer parmi `total`, et l'annonce de la page (`Showing…`).
fn paginate(out: &mut Output, total: usize, args: &Value, default_size: Option<usize>) -> Result<Range<usize>, String> {
    let argument = |name: &str| match args.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => number(value).map(|n| Some(n as usize)).ok_or_else(|| format!("« {name} » doit être un nombre entier")),
    };
    let size = argument("pageSize")?.or(default_size);
    if size == Some(0) {
        return Err("« pageSize » doit être supérieur à 0".into());
    }
    let (size, wanted) = match size {
        Some(size) => (size, argument("pageIdx")?.unwrap_or(0)),
        None => (total.max(1), 0),
    };
    let pages = total.div_ceil(size).max(1);
    let index = if wanted < pages { wanted } else { 0 };
    if index != wanted {
        out.push("Invalid page number provided. Showing first page.");
    }
    let start = index * size;
    let end = (start + size).min(total);
    out.push(format!("Showing {}-{end} of {total} (Page {} of {pages}).", if total == 0 { 0 } else { start + 1 }, index + 1));
    if index + 1 < pages {
        out.push(format!("Next page: {}", index + 1));
    }
    if index > 0 {
        out.push(format!("Previous page: {}", index - 1));
    }
    Ok(start..end)
}

/// Liste de textes facultative ; vide si elle manque.
fn texts(args: &Value, name: &str) -> Result<Vec<String>, String> {
    let wrong = || format!("« {name} » doit être une liste de textes");
    match args.get(name) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(list)) => list.iter().map(|item| item.as_str().map(str::to_owned).ok_or_else(wrong)).collect(),
        Some(_) => Err(wrong()),
    }
}

/// Comme [`texts`], parmi des valeurs connues.
fn choices(args: &Value, name: &str, known: &[&str]) -> Result<Vec<String>, String> {
    let list = texts(args, name)?;
    match list.iter().find(|item| !known.contains(&item.as_str())) {
        Some(item) => Err(format!("« {name} » : « {item} » inconnu, choisir parmi {}", known.join(", "))),
        None => Ok(list),
    }
}

const TRUNCATED: &str = "... <truncated>";

/// Coupe un texte à `max` caractères environ, sans couper un caractère.
fn truncate(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    format!("{}{TRUNCATED}", &text[..text.floor_char_boundary(max)])
}

/// Coupe tous les textes trop longs d'une valeur.
fn shorten(value: &mut Value, max: usize) {
    match value {
        Value::String(text) if text.len() > max => *text = truncate(text, max),
        Value::Array(list) => list.iter_mut().for_each(|item| shorten(item, max)),
        Value::Object(map) => map.values_mut().for_each(|item| shorten(item, max)),
        _ => {},
    }
}

/// Place approximative d'une valeur en mémoire.
fn weight(value: &Value) -> usize {
    32 + match value {
        Value::String(text) => text.len(),
        Value::Array(list) => list.iter().map(weight).sum(),
        Value::Object(map) => map.iter().map(|(name, item)| name.len() + 32 + weight(item)).sum(),
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_of_results() {
        let show = |total, args| {
            let mut out = Output::default();
            paginate(&mut out, total, &args, None).map(|range| (range, out.text))
        };
        assert_eq!(show(3, json!({})).unwrap(), (0..3, "Showing 1-3 of 3 (Page 1 of 1).".into()));
        assert_eq!(
            show(5, json!({ "pageSize": 2, "pageIdx": 1 })).unwrap(),
            (2..4, "Showing 3-4 of 5 (Page 2 of 3).\nNext page: 2\nPrevious page: 0".into())
        );
        let (range, text) = show(5, json!({ "pageSize": 2, "pageIdx": 9 })).unwrap();
        assert_eq!(range, 0..2);
        assert!(text.starts_with("Invalid page number"), "{text}");
        assert!(show(5, json!({ "pageSize": 0 })).is_err());
    }

    #[test]
    fn long_texts_are_cut_between_characters() {
        assert_eq!(truncate("été", 4), "ét... <truncated>");
        assert_eq!(truncate("ete", 3), "ete");
    }
}

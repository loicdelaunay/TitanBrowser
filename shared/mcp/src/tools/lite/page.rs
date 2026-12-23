//! Échanges avec le script posé dans la page (`assets/lite.js`).

use std::thread::sleep;
use std::time::{Duration, Instant};

use serde::Deserialize;
use serde_json::{Value, json};

use crate::ctx::{CDP_TIMEOUT, Ctx, Output, PageId, PageInfo, flag};

const SCRIPT: &str = include_str!("../../../assets/lite.js");

/// Attente d'une réponse du moteur pendant un geste : au-delà, la page est
/// bloquée, le plus souvent par un dialogue.
const POLL_TIMEOUT: Duration = Duration::from_secs(5);
const STEP: Duration = Duration::from_millis(50);

/// Où en est la page.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct State {
    /// Propre à chaque document.
    pub token: String,
    pub url: String,
    /// `document.readyState`.
    pub ready: String,
    /// La page est en train d'être quittée.
    leaving: bool,
    /// Temps depuis le dernier changement de la page, en millisecondes.
    quiet: u64,
    /// Dernier message de la console.
    console: u64,
}

/// Exécute une expression dans la page et rend sa valeur.
pub fn eval(ctx: &Ctx, page: PageId, script: &str, timeout: Duration) -> Result<Value, String> {
    ctx.backend.browser("eval", json!({ "id": page, "script": script }), timeout)
}

/// Évalue `expression` (qui rend une chaîne JSON), après avoir posé le script
/// si ce document ne l'a pas encore.
fn ask(ctx: &Ctx, page: PageId, expression: &str, timeout: Duration) -> Result<Value, String> {
    let guarded = format!("window.__tfMcp ? {expression} : null");
    let mut reply = eval(ctx, page, &guarded, timeout)?;
    if reply.is_null() {
        eval(ctx, page, &format!("{SCRIPT}\ntrue"), timeout)?;
        reply = eval(ctx, page, &guarded, timeout)?;
    }
    let text = reply.as_str().ok_or("la page n'a pas répondu")?;
    serde_json::from_str(text).map_err(|error| error.to_string())
}

fn answer(mut reply: Value) -> Result<Value, String> {
    match reply["error"].as_str() {
        Some(error) => Err(error.to_owned()),
        None => Ok(reply["ok"].take()),
    }
}

/// Appelle une fonction immédiate du script de la page.
pub fn call(ctx: &Ctx, page: PageId, name: &str, args: Value) -> Result<Value, String> {
    answer(ask(ctx, page, &format!("__tfMcp.call({}, {args})", json!(name)), CDP_TIMEOUT)?)
}

/// Lance un geste et attend sa fin. `None` : la page a changé entre-temps.
pub fn act(ctx: &Ctx, page: PageId, name: &str, args: Value) -> Result<Option<Value>, String> {
    let started = ask(ctx, page, &format!("__tfMcp.call({}, {args})", json!(name)), CDP_TIMEOUT)?;
    finish(ctx, page, started, Duration::from_secs(30))
}

/// Attend la fin d'un travail commencé dans la page.
pub fn finish(ctx: &Ctx, page: PageId, mut reply: Value, timeout: Duration) -> Result<Option<Value>, String> {
    let limit = Instant::now() + timeout;
    while !reply["job"].is_null() {
        if Instant::now() > limit {
            return Err(format!("Timed out after waiting {}ms.", timeout.as_millis()));
        }
        sleep(STEP / 2);
        let poll = format!("__tfMcp.poll({}, {})", reply["job"], reply["token"]);
        reply = match ask(ctx, page, &poll, POLL_TIMEOUT) {
            Ok(reply) => reply,
            Err(error) if Instant::now() > limit => return Err(error),
            Err(_) => match state(ctx, page) {
                Ok(_) => continue, // Le document changeait.
                Err(_) => return Err("la page ne répond plus : un dialogue attend sans doute la réponse de l'utilisateur, dans la fenêtre du navigateur".into()),
            },
        };
        if reply["gone"] == true {
            return Ok(None);
        }
    }
    answer(reply).map(Some)
}

pub fn state(ctx: &Ctx, page: PageId) -> Result<State, String> {
    let state = answer(ask(ctx, page, "__tfMcp.call('state')", POLL_TIMEOUT)?)?;
    serde_json::from_value(state).map_err(|error| error.to_string())
}

/// Attend que la page corresponde à `done` ; rend son dernier état connu.
pub fn wait_until(ctx: &Ctx, page: PageId, timeout: Duration, done: impl Fn(&State) -> bool) -> Result<State, Option<State>> {
    let limit = Instant::now() + timeout;
    let mut last = None;
    loop {
        // Une erreur : le document est en train de changer.
        if let Ok(state) = state(ctx, page) {
            if done(&state) {
                return Ok(state);
            }
            last = Some(state);
        }
        if Instant::now() > limit {
            return Err(last);
        }
        sleep(STEP);
    }
}

/// Outil qui agit dans la page : ce qu'on savait avant, pour dire ensuite ce
/// qui a changé (navigation, onglets ouverts, erreurs de la console).
pub struct Watch {
    pub page: PageInfo,
    before: State,
    pages: Vec<PageId>,
}

impl Watch {
    pub fn start(ctx: &Ctx, args: &Value) -> Result<Self, String> {
        let page = ctx.web_page(args)?;
        let before = state(ctx, page.id)?;
        let pages = ctx.pages()?.iter().map(|page| page.id).collect();
        Ok(Self { page, before, pages })
    }

    /// Attend que la page se calme, puis complète la réponse. `settle` : faux
    /// si l'action ne fait que lire.
    pub fn finish(self, ctx: &Ctx, args: &Value, settle: bool, mut output: Output) -> Result<Output, String> {
        let id = self.page.id;
        let after = if settle { self.settle(ctx) } else { state(ctx, id).ok() };
        // La page a pu se fermer elle-même.
        let Some(after) = after else { return Ok(output) };
        let moved = after.token != self.before.token;
        if moved {
            output.push(format!("Page navigated to {}.", after.url));
        } else if after.url != self.before.url {
            output.push(format!("Page navigated to {} within the same document.", after.url));
        }
        let opened: Vec<PageInfo> = ctx.pages()?.into_iter().filter(|page| !self.pages.contains(&page.id)).collect();
        if !opened.is_empty() {
            output.push("## Opened pages");
            opened.iter().for_each(|page| output.push(describe(page)));
        }
        let since = if moved { 0 } else { self.before.console };
        if after.console > since {
            super::observe::push_errors(ctx, id, since, &mut output)?;
        }
        if flag(args, "includeSnapshot") == Some(true) {
            super::observe::push_snapshot(ctx, id, false, &mut output)?;
        }
        Ok(output)
    }

    /// Laisse à la page le temps de réagir : chargement fini, ou plus rien ne
    /// bouge.
    fn settle(&self, ctx: &Ctx) -> Option<State> {
        sleep(Duration::from_millis(100));
        let calm = |state: &State| !state.leaving && state.ready == "complete" && state.quiet >= 100;
        let started = Instant::now();
        loop {
            match wait_until(ctx, self.page.id, Duration::from_millis(500), calm) {
                Ok(state) => return Some(state),
                Err(last) => {
                    let limit = match &last {
                        Some(state) if state.token != self.before.token => 10,
                        Some(state) if state.leaving => 5,
                        Some(_) => 3,
                        None => 2,
                    };
                    if started.elapsed().as_secs() >= limit {
                        return last;
                    }
                },
            }
        }
    }
}

/// Ligne d'une page : `3: Titre (adresse)`.
pub fn describe(page: &PageInfo) -> String {
    let title: String = match page.title.chars().count() {
        0 => return format!("{}: {}", page.id, page.url),
        51.. => page.title.chars().take(47).chain("...".chars()).collect(),
        _ => page.title.clone(),
    };
    format!("{}: {title} ({})", page.id, page.url)
}

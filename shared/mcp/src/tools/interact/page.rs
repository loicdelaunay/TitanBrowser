//! La page pilotée : commandes DevTools qu'un dialogue peut interrompre,
//! cadres d'autres sites, et attente de la navigation et du document après
//! une action.

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::element::Node;
use super::emulate::Emulation;
use super::snapshot;
use crate::ctx::{CDP_TIMEOUT, Ctx, Output, PageId, PageInfo, PageState, flag, lock};

/// Une navigation provoquée par une action commence dans ce délai.
const NAVIGATION_STARTS: Duration = Duration::from_millis(100);
/// Attente maximale de la navigation provoquée par une action.
const NAVIGATION_ENDS: Duration = Duration::from_secs(3);
/// Le document est stable quand rien n'y a changé pendant ce temps…
const QUIET_MS: u32 = 100;
/// … et on ne l'attend pas plus longtemps que cela.
const STABLE_MS: u32 = 3000;
/// Délai par défaut d'une navigation demandée.
const NAVIGATION: Duration = Duration::from_secs(10);
/// Délai par défaut pour qu'un élément ou un texte se présente.
const PATIENCE: Duration = Duration::from_secs(5);

const EVENTS: &[&str] = &[
    "Page.javascriptDialogOpening",
    "Page.javascriptDialogClosed",
    "Page.frameStartedNavigating",
    "Page.frameRequestedNavigation",
    "Page.frameNavigated",
    "Page.navigatedWithinDocument",
    "Page.frameStoppedLoading",
    "Page.loadEventFired",
    "Page.fileChooserOpened",
    "Target.attachedToTarget",
    "Target.detachedFromTarget",
];

/// Dialogue JavaScript ouvert par la page.
#[derive(Clone, Default)]
pub struct Dialog {
    kind: String,
    message: String,
    default: String,
    pub session: Option<String>,
}

impl Dialog {
    pub fn describe(&self) -> String {
        let default = if self.kind == "prompt" { format!(" (default value: \"{}\")", self.default) } else { String::new() };
        format!("# Open dialog\n{}: {}{default}.\nCall handle_dialog to handle it before continuing.", self.kind, self.message)
    }
}

/// Cadre d'un autre site, dans son propre processus : il a sa session DevTools.
struct Attached {
    session: String,
    /// Identifiant du cadre.
    frame: String,
    parent: Option<String>,
    /// Ses propres cadres sont suivis et l'émulation y est appliquée.
    ready: bool,
}

/// Sélecteur de fichiers intercepté.
#[derive(Clone)]
pub struct Chooser {
    pub session: Option<String>,
    pub backend: i64,
    pub multiple: bool,
}

/// Ce que la page a fait depuis qu'on la suit.
#[derive(Clone, Copy, Default)]
pub struct Moves {
    started: u32,
    documents: u32,
    within: u32,
    stopped: u32,
}

/// État gardé pour une page.
#[derive(Default)]
pub struct State {
    /// Réveille les attentes à chaque événement.
    changed: Arc<Condvar>,
    pub dialog: Option<Dialog>,
    pub chooser: Option<Chooser>,
    attached: Vec<Attached>,
    /// Cadre principal, son document et son adresse.
    main: String,
    pub loader: String,
    pub url: String,
    moves: Moves,
    loaded: bool,
    pub emulation: Emulation,
    /// Nœud (document, numéro) → uid donné par un instantané précédent.
    pub uids: HashMap<(String, i64), String>,
    /// uid → élément, d'après le dernier instantané.
    pub nodes: HashMap<String, Node>,
}

impl State {
    /// Numéro du nœud d'un uid, et session de son cadre.
    pub fn node(&self, uid: &str) -> Option<(u64, Option<String>)> {
        let node = self.nodes.get(uid)?;
        let session = match &node.frame {
            Some(frame) => Some(self.attached.iter().find(|other| other.frame == *frame)?.session.clone()),
            None => None,
        };
        Some((node.backend.try_into().ok()?, session))
    }

    /// uid d'un nœud du dernier instantané.
    pub fn uid_of(&self, node: u64, session: Option<&str>) -> Option<String> {
        let frame = self.attached.iter().find(|frame| Some(frame.session.as_str()) == session).map(|frame| &frame.frame);
        self.nodes.iter().find(|(_, other)| u64::try_from(other.backend) == Ok(node) && other.frame.as_ref() == frame).map(|(uid, _)| uid.clone())
    }
}

/// Événement DevTools d'une page suivie ; ne doit pas appeler le navigateur.
pub fn on_event(page: &PageState, session: Option<&str>, method: &str, params: &Value) {
    let mut state = lock(&page.interact);
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let main = session.is_none() && params["frameId"].as_str() == Some(state.main.as_str());
    match method {
        "Page.javascriptDialogOpening" => {
            state.dialog = Some(Dialog {
                kind: text(&params["type"]),
                message: text(&params["message"]),
                default: text(&params["defaultPrompt"]),
                session: session.map(str::to_owned),
            });
        },
        "Page.javascriptDialogClosed" => state.dialog = None,
        "Page.frameStartedNavigating" if main => {
            if !matches!(params["navigationType"].as_str(), Some("sameDocument" | "historySameDocument")) {
                state.moves.started += 1;
            }
        },
        "Page.frameRequestedNavigation" if main => state.moves.started += 1,
        "Page.frameNavigated" if session.is_none() && params["frame"]["parentId"].is_null() => {
            let frame = &params["frame"];
            state.moves.documents += 1;
            state.main = text(&frame["id"]);
            state.loader = text(&frame["loaderId"]);
            state.url = text(&frame["url"]) + frame["urlFragment"].as_str().unwrap_or_default();
            // Une page rendue par le cache de l'historique est déjà chargée.
            state.loaded = params["type"] == "BackForwardCacheRestore";
            state.dialog = None;
            state.nodes.clear();
        },
        "Page.navigatedWithinDocument" if main => {
            state.moves.within += 1;
            state.url = text(&params["url"]);
        },
        "Page.frameStoppedLoading" if main => state.moves.stopped += 1,
        "Page.loadEventFired" if session.is_none() => state.loaded = true,
        "Page.fileChooserOpened" => {
            state.chooser = params["backendNodeId"].as_i64().map(|backend| Chooser {
                session: session.map(str::to_owned),
                backend,
                multiple: params["mode"] == "selectMultiple",
            });
        },
        "Target.attachedToTarget" if params["targetInfo"]["type"] == "iframe" => {
            let attached = Attached {
                session: text(&params["sessionId"]),
                frame: text(&params["targetInfo"]["targetId"]),
                parent: session.map(str::to_owned),
                ready: false,
            };
            state.attached.retain(|other| other.frame != attached.frame);
            state.attached.push(attached);
        },
        "Target.detachedFromTarget" => state.attached.retain(|other| params["sessionId"] != other.session.as_str()),
        _ => return,
    }
    state.changed.notify_all();
}

/// Ce qui empêche une commande d'aboutir.
#[derive(Debug)]
pub enum Stop {
    /// La page a ouvert un dialogue, qui la bloque.
    Dialog,
    Failed(String),
}

impl From<String> for Stop {
    fn from(error: String) -> Self {
        Self::Failed(error)
    }
}

impl From<&str> for Stop {
    fn from(error: &str) -> Self {
        Self::Failed(error.into())
    }
}

/// La commande a-t-elle échoué faute de réponse à temps ?
pub fn unanswered(error: &str) -> bool {
    error.contains("pas de réponse") || error.contains("pas répondu")
}

/// Que faire d'un dialogue qui s'ouvre pendant un outil ?
#[derive(Clone, Default)]
pub enum Answers {
    /// Rendre la main à l'assistant, qui appellera handle_dialog.
    #[default]
    Report,
    /// Accepter ou refuser de quitter la page ; rendre la main pour le reste.
    Leave(bool),
    /// « accept », « dismiss » ou le texte à saisir.
    All(String),
}

impl Answers {
    /// Accepter ? et avec quel texte ? `None` : rendre la main.
    fn to(&self, dialog: &Dialog) -> Option<(bool, Option<&str>)> {
        match self {
            Self::Leave(accept) if dialog.kind == "beforeunload" => Some((*accept, None)),
            Self::All(answer) => Some(match answer.as_str() {
                "accept" => (true, None),
                "dismiss" => (false, None),
                text => (true, Some(text)),
            }),
            _ => None,
        }
    }
}

/// Effets d'une action sur la page.
#[derive(Default)]
pub struct Moved {
    /// Nouvelle adresse ; vrai : dans le même document.
    url: Option<(String, bool)>,
    opened: Vec<PageInfo>,
}

/// Cadre de la page, et session qui le pilote.
#[derive(Clone)]
pub struct Frame {
    pub id: String,
    pub session: Option<String>,
    pub loader: String,
}

/// Une page web, prête à être pilotée le temps d'un outil.
pub struct Page<'a> {
    pub ctx: &'a Ctx<'a>,
    pub id: PageId,
    pub state: Arc<PageState>,
    pub answers: Answers,
    /// Un dialogue a reçu sa réponse pendant cet outil.
    pub answered: Cell<bool>,
    /// Dernier message de la console avant l'outil.
    last_message: u64,
}

impl<'a> Page<'a> {
    /// Page visée par l'outil. Refuse si un dialogue la bloque.
    pub fn open(ctx: &'a Ctx<'a>, args: &Value) -> Result<Self, String> {
        let info = ctx.web_page(args)?;
        Self::attach(ctx, info.id)
    }

    pub fn attach(ctx: &'a Ctx<'a>, id: PageId) -> Result<Self, String> {
        let state = ctx.sessions.page(id);
        let last_message = lock(&state.collect).console.last_id();
        let page = Self { ctx, id, state, answers: Answers::Report, answered: Cell::new(false), last_message };
        page.prepare().map_err(|stop| page.explain(stop))?;
        Ok(page)
    }

    /// Active ce dont les outils ont besoin. Sans effet la seconde fois, mais
    /// refait à chaque outil : la page a pu changer de moteur entre-temps.
    fn prepare(&self) -> Result<(), Stop> {
        self.ctx.backend.watch(self.id, EVENTS)?;
        self.cdp(None, "Page.enable", json!({})).map_err(|stop| match stop {
            Stop::Failed(error) if unanswered(&error) => {
                "la page ne répond pas : elle calcule sans s'arrêter, ou un dialogue y est ouvert (essaie handle_dialog)".into()
            },
            stop => stop,
        })?;
        let tree = self.cdp(None, "Page.getFrameTree", json!({}))?;
        {
            let frame = &tree["frameTree"]["frame"];
            let mut state = lock(&self.state.interact);
            state.main = frame["id"].as_str().unwrap_or_default().to_owned();
            state.loader = frame["loaderId"].as_str().unwrap_or_default().to_owned();
            state.url = frame["url"].as_str().unwrap_or_default().to_owned() + frame["urlFragment"].as_str().unwrap_or_default();
        }
        // Comme dans Chrome : une page en arrière-plan se croit affichée,
        // sinon elle ne se dessine pas et ses minuteries ralentissent.
        self.cdp(None, "Emulation.setFocusEmulationEnabled", json!({ "enabled": true }))?;
        self.follow_frames()
    }

    /// Suit les cadres d'autres sites, et les leurs.
    fn follow_frames(&self) -> Result<(), Stop> {
        let follow = json!({ "autoAttach": true, "waitForDebuggerOnStart": false, "flatten": true });
        self.cdp(None, "Target.setAutoAttach", follow.clone())?;
        loop {
            let session = lock(&self.state.interact).attached.iter().find(|frame| !frame.ready).map(|frame| frame.session.clone());
            let Some(session) = session else { return Ok(()) };
            let done = self.cdp(Some(&session), "Target.setAutoAttach", follow.clone()).map(|_| ());
            match done.and_then(|()| super::emulate::apply_to_frame(self, &session)) {
                Err(Stop::Dialog) => return Err(Stop::Dialog),
                // Cadre disparu entre-temps.
                Err(Stop::Failed(_)) => lock(&self.state.interact).attached.retain(|frame| frame.session != session),
                Ok(()) => {
                    lock(&self.state.interact).attached.iter_mut().filter(|frame| frame.session == session).for_each(|frame| frame.ready = true)
                },
            }
        }
    }

    /// Commande DevTools que l'ouverture d'un dialogue interrompt.
    pub fn cdp(&self, session: Option<&str>, method: &str, params: Value) -> Result<Value, Stop> {
        self.cdp_for(session, method, params, CDP_TIMEOUT)
    }

    pub fn cdp_for(&self, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, Stop> {
        let answer = Arc::new(Mutex::new(None));
        // La commande a son thread : si un dialogue la bloque, elle y reste
        // jusqu'à ce qu'on y réponde, sans retenir l'outil.
        thread::spawn({
            let (backend, state, answer) = (self.ctx.backend.clone(), self.state.clone(), answer.clone());
            let (page, session, method) = (self.id, session.map(str::to_owned), method.to_owned());
            move || {
                let result = backend.cdp(page, session.as_deref(), &method, params, timeout);
                *lock(&answer) = Some(result);
                lock(&state.interact).changed.notify_all();
            }
        });
        let limit = Instant::now() + timeout + Duration::from_secs(1);
        self.wait(limit, |_| lock(&answer).take())?.unwrap_or_else(|| Err(format!("{method} : pas de réponse"))).map_err(Stop::Failed)
    }

    /// Attend que `ready` rende une valeur ; `None` : délai dépassé. Un
    /// dialogue reçoit la réponse prévue ([`Answers`]) ou arrête l'attente.
    pub fn wait<T>(&self, limit: Instant, mut ready: impl FnMut(&State) -> Option<T>) -> Result<Option<T>, Stop> {
        let mut state = lock(&self.state.interact);
        loop {
            if let Some(value) = ready(&state) {
                return Ok(Some(value));
            }
            if let Some(dialog) = state.dialog.clone() {
                let (accept, text) = self.answers.to(&dialog).ok_or(Stop::Dialog)?;
                state.dialog = None;
                drop(state);
                self.answer(&dialog, accept, text)?;
                state = lock(&self.state.interact);
                continue;
            }
            let left = limit.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            let changed = state.changed.clone();
            state = changed.wait_timeout(state, left).unwrap_or_else(|poisoned| poisoned.into_inner()).0;
        }
    }

    fn answer(&self, dialog: &Dialog, accept: bool, text: Option<&str>) -> Result<(), String> {
        let mut params = json!({ "accept": accept });
        if let Some(text) = text {
            params["promptText"] = json!(text);
        }
        self.answered.set(true);
        self.ctx.cdp_in(self.id, dialog.session.as_deref(), "Page.handleJavaScriptDialog", params, CDP_TIMEOUT).map(|_| ())
    }

    /// Évalue une expression dans le document principal.
    pub fn evaluate(&self, expression: &str, timeout: Duration) -> Result<Value, Stop> {
        let params = json!({ "expression": expression, "returnByValue": true, "awaitPromise": true });
        value_of(self.cdp_for(None, "Runtime.evaluate", params, timeout)?)
    }

    pub fn sleep(&self, time: Duration) -> Result<(), Stop> {
        self.wait(Instant::now() + time, |_| None::<()>).map(|_| ())
    }

    /// Cadres de la page, avec ceux des autres sites.
    pub fn frames(&self) -> Result<Vec<Frame>, Stop> {
        fn walk(tree: &Value, session: &Option<String>, frames: &mut Vec<Frame>) {
            let text = |name: &str| tree["frame"][name].as_str().unwrap_or_default().to_owned();
            frames.push(Frame { id: text("id"), session: session.clone(), loader: text("loaderId") });
            for child in tree["childFrames"].as_array().into_iter().flatten() {
                walk(child, session, frames);
            }
        }
        let mut frames = Vec::new();
        for session in std::iter::once(None).chain(self.sessions().into_iter().map(Some)) {
            match self.cdp(session.as_deref(), "Page.getFrameTree", json!({})) {
                Ok(tree) => walk(&tree["frameTree"], &session, &mut frames),
                // Cadre d'un autre site disparu entre-temps.
                Err(Stop::Failed(_)) if session.is_some() => {},
                Err(stop) => return Err(stop),
            }
        }
        Ok(frames)
    }

    /// Sessions des cadres d'autres sites.
    pub fn sessions(&self) -> Vec<String> {
        lock(&self.state.interact).attached.iter().map(|frame| frame.session.clone()).collect()
    }

    /// Session qui pilote le cadre `frame`, s'il est d'un autre site.
    pub fn session_of(&self, frame: &str) -> Option<String> {
        lock(&self.state.interact).attached.iter().find(|other| other.frame == frame).map(|other| other.session.clone())
    }

    /// Cadre piloté par cette session, et session de son parent.
    pub fn frame_of(&self, session: &str) -> Option<(String, Option<String>)> {
        lock(&self.state.interact).attached.iter().find(|other| other.session == session).map(|other| (other.frame.clone(), other.parent.clone()))
    }

    /// Délai pour qu'un élément se présente, allongé si le processeur est bridé.
    pub fn patience(&self) -> Duration {
        PATIENCE.mul_f64(lock(&self.state.interact).emulation.cpu_factor())
    }

    /// Délai d'une navigation, allongé si le réseau ou le processeur est bridé.
    pub fn navigation_timeout(&self) -> Duration {
        let state = lock(&self.state.interact);
        NAVIGATION.mul_f64(state.emulation.network_factor() * state.emulation.cpu_factor())
    }

    pub fn moves(&self) -> Moves {
        lock(&self.state.interact).moves
    }

    /// Attend qu'un nouveau document soit chargé depuis `before` ; faux :
    /// délai dépassé. Dans l'historique, un déplacement dans le même document
    /// suffit (`within`).
    pub fn wait_loaded(&self, before: Moves, within: bool, timeout: Duration) -> Result<bool, Stop> {
        let limit = Instant::now() + timeout;
        let loaded = self.wait(limit, |state| {
            let document = state.moves.documents > before.documents && state.loaded;
            (document || within && state.moves.within > before.within).then_some(())
        })?;
        Ok(loaded.is_some())
    }

    /// Exécute une action, puis attend la navigation qu'elle provoque et que
    /// le document se stabilise. `None` : l'action a ouvert un dialogue.
    pub fn act<T>(&self, stable: bool, action: impl FnOnce() -> Result<T, Stop>) -> Result<(Option<T>, Moved), String> {
        let (before, url) = {
            let state = lock(&self.state.interact);
            (state.moves, state.url.clone())
        };
        let pages: Vec<_> = self.ctx.pages()?.into_iter().map(|page| page.id).collect();
        let result = match action() {
            Ok(value) => Some(value),
            Err(Stop::Failed(error)) if lock(&self.state.interact).dialog.is_none() => return Err(error),
            Err(_) => None,
        };
        if result.is_some() {
            // Un dialogue ouvert pendant l'attente l'abrège : la réponse le dira.
            let _ = self.settle(before, stable && !self.answered.get());
        }
        let opened = self.ctx.pages()?.into_iter().filter(|page| !pages.contains(&page.id)).collect();
        let state = lock(&self.state.interact);
        let document = state.moves.documents > before.documents;
        let url = (document || state.url != url).then(|| (state.url.clone(), !document));
        Ok((result, Moved { url, opened }))
    }

    fn settle(&self, before: Moves, stable: bool) -> Result<(), Stop> {
        let (cpu, network) = {
            let emulation = &lock(&self.state.interact).emulation;
            (emulation.cpu_factor(), emulation.network_factor())
        };
        let started = self.wait(Instant::now() + NAVIGATION_STARTS.mul_f64(cpu), |state| {
            (state.moves.started > before.started || state.moves.documents > before.documents).then_some(())
        })?;
        if started.is_some() {
            self.wait(Instant::now() + NAVIGATION_ENDS.mul_f64(network), |state| {
                let document = state.moves.documents > before.documents;
                // Arrêt sans nouveau document : téléchargement, ou réponse vide.
                (if document { state.loaded } else { state.moves.stopped > before.stopped }).then_some(())
            })?;
        }
        if !stable {
            return Ok(());
        }
        let quiet = f64::from(QUIET_MS) * cpu;
        let longest = f64::from(STABLE_MS) * cpu;
        let script = format!(
            "new Promise(done => {{
                if (!document.body) return done();
                let timer;
                const finish = () => {{ observer.disconnect(); done(); }};
                const restart = () => {{ clearTimeout(timer); timer = setTimeout(finish, {quiet}); }};
                const observer = new MutationObserver(restart);
                observer.observe(document.body, {{ childList: true, subtree: true, attributes: true }});
                restart();
                setTimeout(finish, {longest});
            }})"
        );
        self.evaluate(&script, Duration::from_millis(longest as u64 + 500)).map(|_| ())
    }

    /// Message d'une erreur, dialogue ouvert compris.
    pub fn explain(&self, stop: Stop) -> String {
        match (stop, &lock(&self.state.interact).dialog) {
            (Stop::Dialog, Some(dialog)) => format!("A dialog is open ({}: {}).\n{}", dialog.kind, dialog.message, dialog.describe()),
            (Stop::Dialog, None) => "un dialogue a bloqué la page".into(),
            (Stop::Failed(error), _) => error,
        }
    }

    pub fn reply(&self, line: impl Into<String>) -> Reply<'_> {
        Reply { page: self, output: Output::text(line), moved: Moved::default(), pages: false, snapshot: false, content: None }
    }
}

/// Valeur rendue par `Runtime.evaluate` ou `Runtime.callFunctionOn`.
pub fn value_of(reply: Value) -> Result<Value, Stop> {
    match reply.get("exceptionDetails") {
        Some(details) => Err(Stop::Failed(exception(details))),
        None => Ok(reply["result"].get("value").cloned().unwrap_or(Value::Null)),
    }
}

/// Message d'une exception JavaScript, sans la pile des appels.
fn exception(details: &Value) -> String {
    let thrown = &details["exception"];
    match thrown["description"].as_str() {
        Some(text) => text.split("\n    at ").next().unwrap_or(text).to_owned(),
        None if thrown.get("value").is_some() => match &thrown["value"] {
            Value::String(text) => text.clone(),
            value => value.to_string(),
        },
        None => details["text"].as_str().unwrap_or("erreur JavaScript").to_owned(),
    }
}

/// Réponse d'un outil : sa phrase, puis ce qui est arrivé à la page, dans
/// l'ordre de Chrome.
pub struct Reply<'a> {
    page: &'a Page<'a>,
    pub output: Output,
    moved: Moved,
    pages: bool,
    snapshot: bool,
    content: Option<String>,
}

impl Reply<'_> {
    pub fn moved(mut self, moved: Moved) -> Self {
        self.moved = moved;
        self
    }

    pub fn pages(mut self) -> Self {
        self.pages = true;
        self
    }

    /// Joint un instantané si l'assistant le demande (`includeSnapshot`).
    pub fn snapshot_if_asked(mut self, args: &Value) -> Self {
        self.snapshot = flag(args, "includeSnapshot") == Some(true);
        self
    }

    pub fn snapshot(mut self) -> Self {
        self.snapshot = true;
        self
    }

    /// Contenu demandé, écrit après l'état de la page.
    pub fn content(mut self, text: String) -> Self {
        self.content = Some(text);
        self
    }

    pub fn done(self) -> Result<Output, String> {
        let mut output = self.output;
        if let Some((url, within)) = self.moved.url {
            output.push(format!("Page navigated to {url}{}.", if within { " within the same document" } else { "" }));
        }
        if !self.moved.opened.is_empty() {
            output.push("## Opened pages");
            self.moved.opened.iter().for_each(|page| output.push(describe(page)));
        }
        let page = self.page;
        let timeout = page.navigation_timeout();
        let dialog = {
            let state = lock(&page.state.interact);
            state.emulation.describe(timeout).iter().for_each(|line| output.push(line));
            state.dialog.clone()
        };
        if let Some(dialog) = &dialog {
            output.push(dialog.describe());
        }
        if self.pages {
            output.push(list(&page.ctx.pages()?));
        }
        if self.snapshot && dialog.is_none() {
            let text = snapshot::take(page, false).map_err(|stop| page.explain(stop))?;
            output.push(format!("## Latest page snapshot\n{text}"));
        }
        if let Some(content) = self.content {
            output.push(content);
        }
        if let Some(errors) = lock(&page.state.collect).console.errors_after(page.last_message) {
            output.push(errors);
        }
        // Rend les objets retenus par `Page::element`.
        if dialog.is_none() {
            let _ = page.cdp(None, "Runtime.releaseObjectGroup", json!({ "objectGroup": super::element::GROUP }));
        }
        Ok(output)
    }
}

/// Page sur une ligne : numéro, titre raccourci et adresse.
fn describe(page: &PageInfo) -> String {
    if page.title.is_empty() || page.title == page.url {
        return format!("{}: {}", page.id, page.url);
    }
    let title = match page.title.chars().count() {
        0..=50 => page.title.clone(),
        _ => page.title.chars().take(47).collect::<String>() + "...",
    };
    format!("{}: {title} ({})", page.id, page.url)
}

pub fn list(pages: &[PageInfo]) -> String {
    let lines = pages.iter().map(|page| format!("\n{}{}", describe(page), if page.selected { " [selected]" } else { "" }));
    std::iter::once("## Pages".to_owned()).chain(lines).collect()
}

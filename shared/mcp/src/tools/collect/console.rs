//! Messages de la console, exceptions non rattrapées et problèmes de la page.

use std::collections::VecDeque;

use serde_json::{Value, json};

use super::issues::{self, Issue};
use super::preview::{describe, frames, is_error, is_json, join_frames};
use super::{NAVIGATIONS, choices, nodes, paginate, pagination, shorten, target, truncate, warn_partial, weight};
use crate::ctx::{CDP_TIMEOUT, Ctx, Output, PageId, flag, lock, number};
use crate::tools::{Tool, page_id};

const MAX_MESSAGES: usize = 5000;
const MAX_BYTES: usize = 16 << 20;
/// Taille gardée d'un texte de la page.
const MAX_TEXT: usize = 20_000;
const MAX_CAUSES: usize = 5;

const TYPES: &[&str] = &[
    "log",
    "debug",
    "info",
    "error",
    "warn",
    "dir",
    "dirxml",
    "table",
    "trace",
    "clear",
    "startGroup",
    "startGroupCollapsed",
    "endGroup",
    "assert",
    "profile",
    "profileEnd",
    "count",
    "timeEnd",
    "verbose",
    "issue",
];

struct Message {
    id: u64,
    navigation: u32,
    /// Cadre ou worker d'origine : ses objets n'existent que là.
    session: Option<String>,
    kind: String,
    text: String,
    args: Vec<Value>,
    stack: Vec<String>,
    /// Objet lancé, pour une exception.
    thrown: Option<Value>,
    issue: Option<Issue>,
    weight: usize,
}

#[derive(Default)]
pub struct Store {
    messages: VecDeque<Message>,
    last_id: u64,
    bytes: usize,
}

/// Nom d'un niveau dans la liste des types.
fn kind(name: &str) -> String {
    if name == "warning" { "warn".into() } else { name.to_owned() }
}

impl Store {
    fn add(&mut self, mut message: Message) {
        self.last_id += 1;
        message.id = self.last_id;
        message.weight = 200 + message.text.len() + message.args.iter().map(weight).sum::<usize>() + message.stack.iter().map(String::len).sum::<usize>();
        self.bytes += message.weight;
        self.messages.push_back(message);
        while self.messages.len() > MAX_MESSAGES || self.bytes > MAX_BYTES {
            let Some(old) = self.messages.pop_front() else { break };
            self.bytes -= old.weight;
        }
    }

    pub fn navigated(&mut self, navigation: u32) {
        self.messages.retain(|message| message.navigation + NAVIGATIONS > navigation);
        self.bytes = self.messages.iter().map(|message| message.weight).sum();
    }

    pub fn logged(&mut self, navigation: u32, session: Option<&str>, params: &Value) {
        let mut args = params["args"].as_array().cloned().unwrap_or_default();
        args.iter_mut().for_each(|arg| shorten(arg, MAX_TEXT));
        self.add(Message {
            text: truncate(&args.iter().map(describe).collect::<Vec<_>>().join(" "), MAX_TEXT),
            args,
            stack: frames(&params["stackTrace"]),
            ..message(navigation, session, kind(params["type"].as_str().unwrap_or("log")))
        });
    }

    pub fn thrown(&mut self, navigation: u32, session: Option<&str>, details: &Value) {
        let mut stack = frames(&details["stackTrace"]);
        // Erreur de syntaxe : pas de pile, mais un emplacement.
        if stack.is_empty() && details["url"].is_string() {
            stack = frames(&json!({ "callFrames": [details] }));
        }
        self.add(Message {
            text: truncate(&error_text(details), MAX_TEXT),
            stack,
            thrown: details.get("exception").cloned().map(|mut thrown| {
                shorten(&mut thrown, MAX_TEXT);
                thrown
            }),
            ..message(navigation, session, "error".into())
        });
    }

    /// Message du moteur lui-même (chargement échoué, intervention…).
    pub fn entry(&mut self, navigation: u32, session: Option<&str>, entry: &Value) {
        // Déjà reçus par la console du worker.
        if entry["source"] == "worker" {
            return;
        }
        let mut stack = frames(&entry["stackTrace"]);
        if let Some(url) = entry["url"].as_str().filter(|url| stack.is_empty() && !url.is_empty()) {
            let line = entry["lineNumber"].as_u64().map(|line| format!(":{}", line + 1)).unwrap_or_default();
            stack.push(format!("at {}{line}", truncate(url, MAX_TEXT)));
        }
        self.add(Message {
            text: truncate(entry["text"].as_str().unwrap_or_default(), MAX_TEXT),
            stack,
            ..message(navigation, session, kind(entry["level"].as_str().unwrap_or("info")))
        });
    }

    pub fn issue(&mut self, navigation: u32, session: Option<&str>, issue: &Value) {
        let mut issue = Issue::new(issue);
        issue.details.iter_mut().for_each(|details| shorten(details, MAX_TEXT));
        let known = self
            .messages
            .iter_mut()
            .filter(|message| message.navigation == navigation)
            .filter_map(|message| message.issue.as_mut())
            .find(|known| known.key == issue.key);
        match known {
            Some(known) => known.merge(issue),
            None => self.add(Message { issue: Some(issue), ..message(navigation, session, "issue".into()) }),
        }
    }
}

/// Erreurs montrées avec la réponse d'un outil.
const MAX_ERRORS: usize = 10;

impl Store {
    pub fn last_id(&self) -> u64 {
        self.last_id
    }

    /// Erreurs arrivées après le message `id`, telles qu'un outil les signale.
    pub fn errors_after(&self, id: u64) -> Option<String> {
        let errors: Vec<_> = self.messages.iter().filter(|message| message.id > id && message.kind == "error").collect();
        let groups: Vec<_> = errors.chunk_by(|a, b| a.repeats(b)).collect();
        if groups.is_empty() {
            return None;
        }
        let mut lines = vec!["## Console errors during this call".to_owned()];
        lines.extend(groups.iter().take(MAX_ERRORS).map(|group| group[0].line(group.len(), false)));
        if groups.len() > MAX_ERRORS {
            lines.push(format!("{} more not shown. Call list_console_messages to list them.", groups.len() - MAX_ERRORS));
        }
        Some(lines.join("\n"))
    }
}

fn message(navigation: u32, session: Option<&str>, kind: String) -> Message {
    Message {
        id: 0,
        navigation,
        session: session.map(str::to_owned),
        kind,
        text: String::new(),
        args: Vec::new(),
        stack: Vec::new(),
        thrown: None,
        issue: None,
        weight: 0,
    }
}

/// Texte d'un `Runtime.ExceptionDetails`, sans sa pile.
fn error_text(details: &Value) -> String {
    let text = details["text"].as_str().unwrap_or_default();
    match details.get("exception") {
        Some(thrown) if matches!(text, "Uncaught" | "Uncaught (in promise)") => {
            let thrown = thrown["description"].as_str().map_or_else(|| describe(thrown), str::to_owned);
            format!("{text} {}", thrown.split("\n    at ").next().unwrap_or_default())
        },
        _ => text.to_owned(),
    }
}

impl Message {
    fn line(&self, count: usize, stacks: bool) -> String {
        if let Some(issue) = &self.issue {
            return format!("msgid={} [issue] {} (count: {})", self.id, issue.title(), issue.count);
        }
        let mut line = format!("msgid={} [{}] {} ({} args)", self.id, self.kind, self.text, self.args.len());
        if count > 1 {
            line.push_str(&format!(" [{count} times]"));
        }
        if stacks && !self.stack.is_empty() {
            for frame in join_frames(self.stack.clone()).lines() {
                line.push_str("\n  ");
                line.push_str(frame);
            }
        }
        line
    }

    /// Même message que le précédent : la liste les regroupe. Un objet a une
    /// identité, un message qui en montre un reste seul.
    fn repeats(&self, other: &Self) -> bool {
        self.issue.is_none()
            && other.issue.is_none()
            && self.kind == other.kind
            && self.text == other.text
            && self.args.len() == other.args.len()
            && self.args.iter().zip(&other.args).all(|(a, b)| {
                a["type"] == b["type"] && (a["type"] != "object" || is_error(a) && is_error(b) || a["subtype"] == "null" && b["subtype"] == "null")
            })
    }
}

pub const LIST: Tool = Tool {
    name: "list_console_messages",
    description: "Liste les messages de la console depuis la dernière navigation de la page : console.*, erreurs non rattrapées, \
                  messages du navigateur et problèmes relevés (« issue »). get_console_message en donne le détail.",
    read_only: true,
    concurrent: false,
    params: || {
        let mut params = vec![page_id()];
        params.extend(pagination("messages"));
        params.extend([
            (
                "types",
                json!({ "type": "array", "items": { "type": "string", "enum": TYPES }, "description": "Ne garder que ces types de messages. Vide ou absent : tous." }),
            ),
            (
                "includePreservedMessages",
                json!({ "type": "boolean", "default": false, "description": "Joindre les messages gardés des 3 dernières navigations." }),
            ),
            (
                "includeStackTraces",
                json!({ "type": "boolean", "default": false, "description": "Joindre la pile d'appels de chaque message quand elle existe ; allonge la réponse." }),
            ),
        ]);
        params
    },
    run: list,
};

fn list(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let types = choices(args, "types", TYPES)?;
    let preserved = flag(args, "includePreservedMessages").unwrap_or(false);
    let stacks = flag(args, "includeStackTraces").unwrap_or(false);
    let page = target(ctx, args)?;
    let state = ctx.sessions.page(page);
    let state = lock(&state.collect);

    let mut groups: Vec<(&Message, usize)> = Vec::new();
    for message in &state.console.messages {
        if !preserved && message.navigation != state.navigation || !types.is_empty() && !types.contains(&message.kind) {
            continue;
        }
        match groups.last_mut() {
            Some((first, count)) if first.repeats(message) => *count += 1,
            _ => groups.push((message, 1)),
        }
    }
    let mut out = Output::default();
    warn_partial(&mut out, state.partial, "des messages plus anciens peuvent manquer");
    out.push("## Console messages");
    if groups.is_empty() {
        out.push("<no console messages found>");
        return Ok(out);
    }
    let shown = paginate(&mut out, groups.len(), args, None)?;
    let groups = &groups[shown];
    for (message, count) in groups {
        out.push(message.line(*count, stacks));
    }
    if stacks && groups.iter().any(|(message, _)| !message.stack.is_empty()) {
        out.push("Note: stack trace line and column numbers use 1-based indexing");
    }
    Ok(out)
}

pub const GET: Tool = Tool {
    name: "get_console_message",
    description: "Donne le détail d'un message de la console : arguments en JSON, pile d'appels, causes d'une erreur, éléments \
                  touchés par un problème. Les numéros viennent de list_console_messages.",
    read_only: true,
    concurrent: false,
    params: || vec![page_id(), ("msgid*", json!({ "type": "number", "description": "Numéro du message (msgid) dans list_console_messages." }))],
    run: get,
};

/// Ce qu'il faut d'un message pour questionner la page, verrou rendu.
struct Found {
    session: Option<String>,
    args: Vec<Value>,
    thrown: Option<Value>,
    stack: Vec<String>,
}

fn get(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let id = args.get("msgid").and_then(number).ok_or("« msgid » doit être un nombre")?;
    let page = target(ctx, args)?;
    let mut out = Output::text(format!("ID: {id}"));
    let found = {
        let state = ctx.sessions.page(page);
        let state = lock(&state.collect);
        let message = state
            .console
            .messages
            .iter()
            .find(|message| message.id == id)
            .ok_or_else(|| format!("message {id} introuvable : voir list_console_messages"))?;
        if let Some(issue) = &message.issue {
            out.push(format!("Message: issue> {}\nCode: {}\n### Affected resources", issue.title(), issue.key.replace("::", ", ")));
            for details in &issue.details {
                out.push(issues::affected(
                    details,
                    ctx.access.control,
                    |request| state.network.id_of(request),
                    |node| nodes::uid_of(ctx, page, node, message.session.as_deref()),
                ));
            }
            return Ok(out);
        }
        out.push(format!("Message: {}> {}", message.kind, message.text));
        Found { session: message.session.clone(), args: message.args.clone(), thrown: message.thrown.clone(), stack: message.stack.clone() }
    };

    let session = found.session.as_deref();
    if !found.args.is_empty() {
        out.push("### Arguments");
        for (index, arg) in found.args.iter().enumerate() {
            out.push(format!("Arg #{index}: {}", detail(ctx, page, session, arg)));
        }
    }
    let mut stack = found.stack;
    if let Some(thrown) = &found.thrown {
        stack.extend(causes(ctx, page, session, thrown));
    }
    if !stack.is_empty() {
        out.push("### Stack trace");
        out.push(join_frames(stack));
        out.push("Note: line and column numbers use 1-based indexing");
    }
    Ok(out)
}

/// Valeur entière d'un argument, ou à défaut son aperçu.
fn detail(ctx: &Ctx, page: PageId, session: Option<&str>, arg: &Value) -> String {
    if is_error(arg) {
        let mut lines = vec![arg["description"].as_str().unwrap_or_default().split("\n    at ").next().unwrap_or_default().to_owned()];
        lines.extend(error_frames(ctx, page, session, arg));
        lines.extend(causes(ctx, page, session, arg));
        return join_frames(lines);
    }
    if is_json(arg) && let Some(object) = arg["objectId"].as_str() {
        let params = json!({ "objectId": object, "functionDeclaration": "function () { return this }", "returnByValue": true });
        if let Ok(reply) = ctx.cdp_in(page, session, "Runtime.callFunctionOn", params, CDP_TIMEOUT)
            && reply.get("exceptionDetails").is_none()
            && let Some(value) = reply["result"].get("value")
        {
            return truncate(&value.to_string(), MAX_TEXT);
        }
    }
    describe(arg)
}

/// Pile d'une erreur, telle que le moteur l'a relevée à sa création.
fn error_frames(ctx: &Ctx, page: PageId, session: Option<&str>, error: &Value) -> Vec<String> {
    let Some(object) = error["objectId"].as_str() else { return Vec::new() };
    ctx.cdp_in(page, session, "Runtime.getExceptionDetails", json!({ "errorObjectId": object }), CDP_TIMEOUT)
        .map(|reply| frames(&reply["exceptionDetails"]["stackTrace"]))
        .unwrap_or_default()
}

/// Chaîne des `cause` d'une erreur, avec leurs piles.
fn causes(ctx: &Ctx, page: PageId, session: Option<&str>, error: &Value) -> Vec<String> {
    let mut lines = Vec::new();
    let mut error = error.clone();
    for _ in 0..MAX_CAUSES {
        let Some(object) = error["objectId"].as_str().filter(|_| is_error(&error)) else { break };
        let params = json!({ "objectId": object, "ownProperties": true, "generatePreview": true });
        let Ok(reply) = ctx.cdp_in(page, session, "Runtime.getProperties", params, CDP_TIMEOUT) else { break };
        let cause = reply["result"].as_array().and_then(|list| list.iter().find(|property| property["name"] == "cause"));
        let Some(cause) = cause.map(|property| property["value"].clone()).filter(Value::is_object) else { break };
        let text = if is_error(&cause) { cause["description"].as_str().unwrap_or_default().to_owned() } else { describe(&cause) };
        lines.push(format!("Caused by: {}", text.split("\n    at ").next().unwrap_or_default()));
        lines.extend(error_frames(ctx, page, session, &cause));
        error = cause;
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log(store: &mut Store, navigation: u32, text: &str) {
        store.logged(navigation, None, &json!({ "type": "log", "args": [{ "type": "string", "value": text }] }));
    }

    #[test]
    fn three_navigations_are_kept() {
        let mut store = Store::default();
        for navigation in 0..5 {
            store.navigated(navigation);
            log(&mut store, navigation, "a");
        }
        assert_eq!(store.messages.iter().map(|message| message.navigation).collect::<Vec<_>>(), [2, 3, 4]);
        assert_eq!(store.bytes, store.messages.iter().map(|message| message.weight).sum::<usize>());
    }

    #[test]
    fn memory_is_bounded() {
        let mut store = Store::default();
        let long = "x".repeat(MAX_TEXT * 2);
        for _ in 0..MAX_MESSAGES + 10 {
            log(&mut store, 0, &long);
        }
        assert!(store.bytes <= MAX_BYTES && store.messages.len() < MAX_MESSAGES);
        assert!(store.messages[0].text.ends_with("<truncated>"));
    }

    #[test]
    fn uncaught_errors_lose_their_stack_in_the_text() {
        let thrown = json!({ "text": "Uncaught", "exception": { "type": "object", "subtype": "error", "description": "Error: boum\n    at f (a.js:1:2)" } });
        assert_eq!(error_text(&thrown), "Uncaught Error: boum");
        let rejected = json!({ "text": "Uncaught (in promise)", "exception": { "type": "string", "value": "non" } });
        assert_eq!(error_text(&rejected), "Uncaught (in promise) non");
    }
}

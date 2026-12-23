//! Requêtes réseau de la page.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Map, Value, json};

use super::{NAVIGATIONS, TRUNCATED, choices, paginate, pagination, shorten, target, truncate, warn_partial, weight};
use crate::ctx::{Ctx, Output, PageId, flag, lock, number};
use crate::tools::{Tool, page_id};

const MAX_REQUESTS: usize = 3000;
const MAX_BYTES: usize = 32 << 20;
const MAX_ORPHANS: usize = 500;
/// Taille gardée d'une adresse (`data:`…) ou d'un en-tête.
const MAX_TEXT: usize = 20_000;
/// Adresse montrée dans la liste.
const LISTED_URL: usize = 255;
/// Corps montré dans la réponse.
const MAX_BODY: usize = 10_000;
/// Corps envoyé joint par le moteur à l'annonce de la requête ; plus long, il
/// est redemandé.
pub const INLINE_POST_DATA: usize = 65_536;
/// Attente de la fin d'une réponse dont on demande le corps.
const BODY_TIMEOUT: Duration = Duration::from_secs(5);

pub const MASKED: &str = "<masqué : clé en lecture seule>";
/// En-têtes qui portent la session de l'utilisateur.
const PRIVATE_HEADERS: [&str; 4] = ["cookie", "set-cookie", "authorization", "proxy-authorization"];

const TYPES: &[&str] = &[
    "document",
    "stylesheet",
    "image",
    "media",
    "font",
    "script",
    "texttrack",
    "xhr",
    "fetch",
    "prefetch",
    "eventsource",
    "manifest",
    "signedexchange",
    "ping",
    "cspviolationreport",
    "preflight",
    "fedcm",
    "other",
];

/// Une requête, ou une étape d'une suite de redirections (même `request_id`).
#[derive(Clone, Default)]
struct Request {
    id: u64,
    navigation: u32,
    request_id: String,
    /// Dernier cadre à en avoir parlé : c'est lui qui en garde le corps.
    session: Option<String>,
    url: String,
    method: String,
    kind: String,
    headers: Value,
    /// En-têtes réellement échangés, cookies compris (`*ExtraInfo`) ; `Null` :
    /// le moteur n'en donnera pas.
    sent: Option<Value>,
    received: Option<Value>,
    has_body: bool,
    body: Option<Vec<u8>>,
    status: Option<u64>,
    response_headers: Value,
    finished: bool,
    failure: Option<String>,
    blocked: Option<String>,
    /// Une autre étape suit : la réponse n'a pas de corps.
    redirected: bool,
    redirected_from: Option<u64>,
    weight: usize,
}

#[derive(Default)]
pub struct Store {
    requests: VecDeque<Request>,
    last_id: u64,
    bytes: usize,
    /// `*ExtraInfo` arrivés avant leur requête : (reçu ou envoyé, valeur).
    orphans: HashMap<String, Vec<(bool, Value)>>,
}

fn text(value: &Value, name: &str) -> String {
    truncate(value[name].as_str().unwrap_or_default(), MAX_TEXT)
}

impl Store {
    /// Numéro de la requête nommée ainsi par le moteur (sa dernière étape).
    pub fn id_of(&self, request_id: &str) -> Option<u64> {
        self.requests.iter().rev().find(|request| request.request_id == request_id).map(|request| request.id)
    }

    fn last(&mut self, request_id: &str) -> Option<&mut Request> {
        self.requests.iter_mut().rev().find(|request| request.request_id == request_id)
    }

    fn add(&mut self, mut request: Request) {
        self.last_id += 1;
        request.id = self.last_id;
        request.weight =
            500 + request.url.len() + weight(&request.headers) + request.body.as_ref().map_or(0, Vec::len);
        self.bytes += request.weight;
        let orphans = self.orphans.remove(&request.request_id).unwrap_or_default();
        let request_id = request.request_id.clone();
        self.requests.push_back(request);
        for (received, extra) in orphans {
            self.extra(&request_id, received, extra);
        }
        while self.requests.len() > MAX_REQUESTS || self.bytes > MAX_BYTES {
            let Some(old) = self.requests.pop_front() else { break };
            self.bytes -= old.weight;
        }
    }

    /// La page a changé de document : ses requêtes commencent à celle du
    /// document lui-même, partie avant l'annonce de la navigation.
    pub fn navigated(&mut self, navigation: u32, loader: &str) {
        if !loader.is_empty()
            && let Some(start) = self.requests.iter().position(|request| request.request_id == loader)
        {
            self.requests.iter_mut().skip(start).for_each(|request| request.navigation = navigation);
        }
        self.requests.retain(|request| request.navigation + NAVIGATIONS > navigation);
        self.bytes = self.requests.iter().map(|request| request.weight).sum();
    }

    pub fn on_event(&mut self, navigation: u32, session: Option<&str>, event: &str, params: &Value) {
        let Some(request_id) = params["requestId"].as_str() else { return };
        match event {
            "requestWillBeSent" => self.sent(navigation, session, request_id, params),
            "requestWillBeSentExtraInfo" => self.extra(request_id, false, params["headers"].clone()),
            "responseReceivedExtraInfo" => {
                self.extra(request_id, true, json!({ "status": params["statusCode"], "headers": params["headers"] }));
            },
            _ => {
                let Some(request) = self.last(request_id) else { return };
                request.session = session.map(str::to_owned);
                match event {
                    "responseReceived" => {
                        request.kind = params["type"].as_str().unwrap_or("other").to_ascii_lowercase();
                        request.respond(&params["response"], params["hasExtraInfo"] == true);
                    },
                    "loadingFinished" => request.finished = true,
                    "loadingFailed" => {
                        let error = params["errorText"].as_str().filter(|error| !error.is_empty()).unwrap_or("net::ERR_ABORTED");
                        request.failure = Some(error.to_owned());
                        let reason = params["corsErrorStatus"]["corsError"].as_str().or(params["blockedReason"].as_str());
                        request.blocked = reason.map(str::to_owned);
                        request.finished = true;
                    },
                    _ => {},
                }
            },
        }
    }

    fn sent(&mut self, navigation: u32, session: Option<&str>, request_id: &str, params: &Value) {
        let redirect = params.get("redirectResponse").filter(|response| response.is_object());
        let mut redirected_from = None;
        if let Some(previous) = self.last(request_id) {
            let Some(response) = redirect else {
                // Même requête, annoncée aussi par la session du cadre qu'elle charge.
                previous.session = session.map(str::to_owned);
                return;
            };
            previous.respond(response, params["redirectHasExtraInfo"] == true);
            previous.finished = true;
            previous.redirected = true;
            redirected_from = Some(previous.id);
        }
        let sent = &params["request"];
        let body = sent["postDataEntries"]
            .as_array()
            .map(|entries| {
                entries.iter().filter_map(|entry| STANDARD.decode(entry["bytes"].as_str()?).ok()).flatten().collect::<Vec<u8>>()
            })
            .filter(|body| !body.is_empty())
            .or_else(|| sent["postData"].as_str().map(|body| body.as_bytes().to_vec()))
            .filter(|body| body.len() <= INLINE_POST_DATA);
        let mut headers = sent["headers"].clone();
        shorten(&mut headers, MAX_TEXT);
        self.add(Request {
            navigation,
            request_id: request_id.to_owned(),
            session: session.map(str::to_owned),
            url: text(sent, "url") + sent["urlFragment"].as_str().unwrap_or_default(),
            method: text(sent, "method"),
            kind: params["type"].as_str().unwrap_or("other").to_ascii_lowercase(),
            headers,
            has_body: body.is_some() || sent["hasPostData"] == true,
            body,
            redirected_from,
            ..Request::default()
        });
    }

    /// Range des en-têtes échangés : ils arrivent dans l'ordre des étapes,
    /// parfois avant la requête elle-même.
    fn extra(&mut self, request_id: &str, received: bool, mut extra: Value) {
        shorten(&mut extra, MAX_TEXT);
        let waiting = self
            .requests
            .iter_mut()
            .find(|request| request.request_id == request_id && if received { request.received.is_none() } else { request.sent.is_none() });
        match waiting {
            Some(request) => {
                let weight = weight(&extra);
                request.weight += weight;
                *(if received { &mut request.received } else { &mut request.sent }) = Some(extra);
                self.bytes += weight;
            },
            None => {
                if self.orphans.len() >= MAX_ORPHANS {
                    self.orphans.clear();
                }
                let list = self.orphans.entry(request_id.to_owned()).or_default();
                if list.len() < 50 {
                    list.push((received, extra));
                }
            },
        }
    }
}

impl Request {
    fn respond(&mut self, response: &Value, extra: bool) {
        self.status = response["status"].as_u64();
        self.response_headers = response["headers"].clone();
        shorten(&mut self.response_headers, MAX_TEXT);
        if !extra {
            self.received.get_or_insert(Value::Null);
            self.sent.get_or_insert(Value::Null);
        }
    }

    fn status(&self) -> String {
        let extra = self.received.as_ref().and_then(|extra| extra["status"].as_u64()).filter(|_| self.status.is_some());
        match (extra.or(self.status), &self.failure) {
            (Some(status), _) => status.to_string(),
            (None, Some(failure)) => failure.clone(),
            (None, None) => "pending".into(),
        }
    }

    /// Chrome range sous « other » les vérifications CORS et les préchargements.
    fn kind(&self) -> &str {
        let headers = self.request_headers();
        let header = |name: &str| headers.iter().find(|(header, _)| header == name).map(|(_, value)| value.as_str());
        match self.kind.as_str() {
            "other" if self.method == "OPTIONS" && header("access-control-request-method").is_some() => "preflight",
            "other" if header("sec-purpose").is_some_and(|value| value.starts_with("prefetch")) => "prefetch",
            kind => kind,
        }
    }

    fn line(&self) -> String {
        format!("reqid={} {} {} [{}]", self.id, self.method, listed_url(&self.url), self.status())
    }

    fn request_headers(&self) -> Vec<(String, String)> {
        let mut headers = Map::new();
        for source in [Some(&self.headers), self.sent.as_ref()].into_iter().flatten().filter_map(Value::as_object) {
            headers.extend(source.iter().map(|(name, value)| (name.to_ascii_lowercase(), value.clone())));
        }
        flatten(&headers)
    }

    fn response_headers(&self) -> Vec<(String, String)> {
        let received = self.received.as_ref().and_then(|extra| extra["headers"].as_object());
        received.or(self.response_headers.as_object()).map(flatten).unwrap_or_default()
    }
}

/// Une ligne par valeur : le moteur joint les en-têtes répétés (`Set-Cookie`).
fn flatten(headers: &Map<String, Value>) -> Vec<(String, String)> {
    headers
        .iter()
        .flat_map(|(name, value)| {
            let name = name.to_ascii_lowercase();
            value.as_str().unwrap_or_default().split('\n').map(move |value| (name.clone(), value.to_owned())).collect::<Vec<_>>()
        })
        .collect()
}

/// Adresse raccourcie, sans couper un caractère écrit `%XX`.
fn listed_url(url: &str) -> String {
    if url.len() <= LISTED_URL {
        return url.to_owned();
    }
    let mut end = url.floor_char_boundary(LISTED_URL);
    if let Some(escape) = url[..end].rfind('%').filter(|at| at + 3 > end) {
        end = escape;
    }
    format!("{}{TRUNCATED}", &url[..end])
}

pub const LIST: Tool = Tool {
    name: "list_network_requests",
    description: "Liste les requêtes de la page depuis sa dernière navigation, avec leur numéro (reqid), leur méthode, leur \
                  adresse et leur état. get_network_request en donne le détail.",
    read_only: true,
    concurrent: false,
    params: || {
        let mut params = vec![page_id()];
        params.extend(pagination("requêtes"));
        params.extend([
            (
                "resourceTypes",
                json!({ "type": "array", "items": { "type": "string", "enum": TYPES }, "description": "Ne garder que ces types de ressources. Vide ou absent : tous." }),
            ),
            (
                "includePreservedRequests",
                json!({ "type": "boolean", "default": false, "description": "Joindre les requêtes gardées des 3 dernières navigations." }),
            ),
        ]);
        params
    },
    run: list,
};

fn list(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let kinds = choices(args, "resourceTypes", TYPES)?;
    let preserved = flag(args, "includePreservedRequests").unwrap_or(false);
    let page = target(ctx, args)?;
    let state = ctx.sessions.page(page);
    let state = lock(&state.collect);
    let requests: Vec<&Request> = state
        .network
        .requests
        .iter()
        .filter(|request| preserved || request.navigation == state.navigation)
        .filter(|request| kinds.is_empty() || kinds.iter().any(|kind| kind == request.kind()))
        .collect();
    let mut out = Output::default();
    warn_partial(&mut out, state.partial, "ses requêtes précédentes manquent");
    out.push("## Network requests");
    if requests.is_empty() {
        out.push("No requests found.");
        return Ok(out);
    }
    for request in &requests[paginate(&mut out, requests.len(), args, None)?] {
        out.push(request.line());
    }
    Ok(out)
}

pub const GET: Tool = Tool {
    name: "get_network_request",
    description: "Donne le détail d'une requête : en-têtes envoyés et reçus (« Cookie » et « Set-Cookie » compris, masqués pour une \
                  clé en lecture seule), corps, erreur, redirections. Les numéros viennent de list_network_requests.",
    read_only: true,
    concurrent: false,
    params: || {
        vec![
            page_id(),
            ("reqid*", json!({ "type": "number", "description": "Numéro de la requête (reqid) dans list_network_requests." })),
            (
                "requestFilePath",
                json!({ "type": "string", "description": "Chemin absolu d'un fichier .network-request où enregistrer le corps envoyé. Sans lui, le corps est dans la réponse." }),
            ),
            (
                "responseFilePath",
                json!({ "type": "string", "description": "Chemin absolu d'un fichier .network-response où enregistrer le corps reçu. Sans lui, le corps est dans la réponse." }),
            ),
        ]
    },
    run: get,
};

fn get(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let id = args.get("reqid").and_then(number).ok_or("« reqid » manquant : prendre un numéro donné par list_network_requests")?;
    let request_file = output_file(ctx, args, "requestFilePath", "network-request")?;
    let response_file = output_file(ctx, args, "responseFilePath", "network-response")?;
    let page = target(ctx, args)?;
    wait_for_body(ctx, page, id);
    let (request, chain) = find(ctx, page, id)?;

    let mut out = Output::text(format!("## Request {}", request.url));
    out.push(format!("Status: {}", request.status()));
    out.push("### Request Headers");
    push_headers(&mut out, request.request_headers(), ctx.access.control);
    if request.has_body {
        out.push("### Request Body");
        // Un formulaire de connexion envoyé s'y lirait en clair.
        if ctx.access.control {
            let body = request.body.clone().or_else(|| fetch_request_body(ctx, page, &request));
            push_body(&mut out, body.ok_or("<Request body not available anymore>".into()), request_file)?;
        } else {
            out.push(MASKED);
        }
    }
    if request.status.is_some() {
        out.push("### Response Headers");
        push_headers(&mut out, request.response_headers(), ctx.access.control);
        out.push("### Response Body");
        push_body(&mut out, fetch_response_body(ctx, page, &request), response_file)?;
    }
    if let Some(failure) = &request.failure {
        out.push("### Request failed with");
        out.push(match &request.blocked {
            Some(reason) => format!("{failure} (blocked: {reason})"),
            None => failure.clone(),
        });
    }
    if !chain.is_empty() {
        out.push("### Redirect chain");
        for (depth, line) in chain.iter().enumerate() {
            out.push(format!("{}{line}", "  ".repeat(depth)));
        }
    }
    Ok(out)
}

/// La requête, et les étapes qui y ont mené, de la plus récente à la première.
fn find(ctx: &Ctx, page: PageId, id: u64) -> Result<(Request, Vec<String>), String> {
    let state = ctx.sessions.page(page);
    let state = lock(&state.collect);
    let by_id = |id: u64| state.network.requests.iter().find(|request| request.id == id);
    let request = by_id(id).cloned().ok_or_else(|| format!("requête {id} introuvable : voir list_network_requests"))?;
    let chain = std::iter::successors(request.redirected_from.and_then(by_id), |hop| hop.redirected_from.and_then(by_id)).map(Request::line).collect();
    Ok((request, chain))
}

/// Fichier où écrire un corps ; comme avec Chrome, l'extension est imposée.
fn output_file(ctx: &Ctx, args: &Value, name: &str, extension: &str) -> Result<Option<PathBuf>, String> {
    match args.get(name).and_then(Value::as_str) {
        Some(path) => Ok(Some(ctx.file(path)?.with_extension(extension))),
        None => Ok(None),
    }
}

fn push_headers(out: &mut Output, headers: Vec<(String, String)>, control: bool) {
    for (name, value) in headers {
        let value = if !control && PRIVATE_HEADERS.contains(&name.as_str()) { MASKED } else { &value };
        out.push(format!("- {name}:{value}"));
    }
}

/// Ajoute un corps, ou l'écrit dans `file`. L'erreur en tient lieu dans la réponse.
fn push_body(out: &mut Output, body: Result<Vec<u8>, String>, file: Option<PathBuf>) -> Result<(), String> {
    match (body, file) {
        (Err(missing), _) => out.push(missing),
        (Ok(body), Some(file)) => {
            std::fs::write(&file, body).map_err(|error| format!("{} : {error}", file.display()))?;
            out.push(format!("Saved to {}.", file.display()));
        },
        (Ok(body), None) if body.is_empty() => out.push("<empty response>"),
        (Ok(body), None) => out.push(match std::str::from_utf8(&body) {
            Ok(text) => truncate(text, MAX_BODY),
            Err(_) => "<binary data>".into(),
        }),
    }
    Ok(())
}

fn decode(body: &Value, encoded: &Value) -> Option<Vec<u8>> {
    let body = body.as_str()?;
    if encoded == true { STANDARD.decode(body).ok() } else { Some(body.as_bytes().to_vec()) }
}

fn fetch_request_body(ctx: &Ctx, page: PageId, request: &Request) -> Option<Vec<u8>> {
    let params = json!({ "requestId": request.request_id });
    let reply = ctx.cdp_in(page, request.session.as_deref(), "Network.getRequestPostData", params, BODY_TIMEOUT).ok()?;
    decode(&reply["postData"], &reply["base64Encoded"])
}

/// Laisse à une réponse commencée le temps de finir.
fn wait_for_body(ctx: &Ctx, page: PageId, id: u64) {
    let state = ctx.sessions.page(page);
    let limit = Instant::now() + BODY_TIMEOUT;
    let loading = || lock(&state.collect).network.requests.iter().any(|request| request.id == id && request.status.is_some() && !request.finished);
    while loading() && Instant::now() < limit {
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn fetch_response_body(ctx: &Ctx, page: PageId, request: &Request) -> Result<Vec<u8>, String> {
    if !request.finished {
        return Err(format!("<Response body not available: the response did not finish loading within {} ms>", BODY_TIMEOUT.as_millis()));
    }
    let missing = || "<not available anymore>".to_owned();
    // Sous ce nom, le moteur donnerait le corps de la dernière étape.
    if request.redirected {
        return Err(missing());
    }
    ctx.cdp_in(page, request.session.as_deref(), "Network.getResponseBody", json!({ "requestId": request.request_id }), BODY_TIMEOUT)
        .ok()
        .and_then(|reply| decode(&reply["body"], &reply["base64Encoded"]))
        .ok_or_else(missing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(store: &mut Store, event: &str, params: Value) {
        store.on_event(0, None, event, &params);
    }

    fn sent(url: &str, extra: Value) -> Value {
        let mut params = json!({ "requestId": "1", "type": "Document", "request": { "url": url, "method": "GET", "headers": { "Accept": "*/*" } } });
        params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        params
    }

    #[test]
    fn exchanged_headers_follow_the_redirects() {
        let mut store = Store::default();
        // Les en-têtes échangés peuvent précéder la requête.
        send(&mut store, "requestWillBeSentExtraInfo", json!({ "requestId": "1", "headers": { "Cookie": "a=1" } }));
        send(&mut store, "requestWillBeSent", sent("http://a/1", json!({})));
        send(&mut store, "responseReceivedExtraInfo", json!({ "requestId": "1", "statusCode": 302, "headers": { "Set-Cookie": "b=2\nc=3" } }));
        let redirect = json!({ "redirectHasExtraInfo": true, "redirectResponse": { "status": 302, "headers": {} } });
        send(&mut store, "requestWillBeSentExtraInfo", json!({ "requestId": "1", "headers": { "Cookie": "b=2" } }));
        send(&mut store, "requestWillBeSent", sent("http://a/2", redirect));
        send(&mut store, "responseReceivedExtraInfo", json!({ "requestId": "1", "statusCode": 200, "headers": { "X": "y" } }));
        send(&mut store, "responseReceived", json!({ "requestId": "1", "type": "Document", "hasExtraInfo": true, "response": { "status": 200, "headers": {} } }));

        let hops: Vec<&Request> = store.requests.iter().collect();
        assert_eq!(hops.len(), 2);
        assert_eq!((hops[0].status(), hops[1].status()), ("302".into(), "200".into()));
        assert!(hops[0].request_headers().contains(&("cookie".into(), "a=1".into())));
        assert!(hops[1].request_headers().contains(&("cookie".into(), "b=2".into())));
        assert_eq!(hops[0].response_headers(), [("set-cookie".into(), "b=2".into()), ("set-cookie".into(), "c=3".into())]);
        assert_eq!(hops[1].redirected_from, Some(hops[0].id));
        assert!(hops[0].redirected && !hops[1].redirected);
        assert!(store.orphans.is_empty());
    }

    #[test]
    fn a_navigation_starts_with_its_document() {
        let mut store = Store::default();
        for id in ["old", "loader", "script"] {
            send(&mut store, "requestWillBeSent", json!({ "requestId": id, "request": { "url": "http://a/" } }));
        }
        store.navigated(1, "loader");
        assert_eq!(store.requests.iter().map(|request| request.navigation).collect::<Vec<_>>(), [0, 1, 1]);
        store.navigated(3, "");
        assert_eq!(store.requests.len(), 2);
    }

    #[test]
    fn long_addresses_are_cut_between_escapes() {
        let url = format!("http://a/{}%C3%A9", "x".repeat(LISTED_URL - 11));
        assert!(listed_url(&url).ends_with("x... <truncated>"), "{}", listed_url(&url));
        assert_eq!(listed_url("http://a/"), "http://a/");
    }

    #[test]
    fn session_headers_are_hidden_from_read_only_keys() {
        let headers = || vec![("cookie".to_owned(), "a=1".to_owned()), ("accept".to_owned(), "x".to_owned())];
        let mut out = Output::default();
        push_headers(&mut out, headers(), false);
        assert_eq!(out.text, format!("- cookie:{MASKED}\n- accept:x"));
        let mut out = Output::default();
        push_headers(&mut out, headers(), true);
        assert_eq!(out.text, "- cookie:a=1\n- accept:x");
    }
}

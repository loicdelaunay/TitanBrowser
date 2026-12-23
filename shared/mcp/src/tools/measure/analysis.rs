//! Analyse directe d'une trace : navigations, requêtes, métriques et tâches
//! longues. Chrome la fait avec le moteur des DevTools ; ici, seuls les
//! événements nécessaires sont lus. Les temps sont en microsecondes.

use std::collections::HashMap;

use serde_json::Value;

use super::events::{Event, Events};
use super::tracks::{self, Track};

/// Tâche qui bloque la page assez longtemps pour se remarquer.
const LONG_TASK: f64 = 50_000.;

pub struct Trace {
    pub url: String,
    pub bounds: (f64, f64),
    pub sets: Vec<Set>,
    pub tracks: Vec<Track>,
}

/// Partie de la trace entre deux navigations, avec ses mesures.
pub struct Set {
    pub id: String,
    pub url: String,
    pub bounds: (f64, f64),
    pub requests: Vec<Request>,
    pub fcp: Option<f64>,
    pub lcp: Option<Lcp>,
    /// Groupes de décalages de mise en page, le pire en premier.
    pub shifts: Vec<Cluster>,
    /// Interactions, la plus lente en premier.
    pub interactions: Vec<Interaction>,
    pub tasks: Vec<Task>,
    /// Scripts exécutés hors de tout autre script : adresse et durée.
    pub scripts: Vec<(String, f64)>,
}

#[derive(Default, Clone)]
pub struct Request {
    pub id: String,
    pub url: String,
    pub kind: String,
    /// Mise en file, envoi, premier octet reçu, fin du téléchargement, et fin
    /// du traitement par la page.
    pub queued: f64,
    pub sent: f64,
    pub first_byte: f64,
    pub finished: f64,
    pub processed: f64,
    /// Durée d'ouverture de la connexion (0 si elle a resservi).
    pub connect: f64,
    pub status: u64,
    pub mime: String,
    pub protocol: String,
    pub priority: String,
    pub fetch_priority: String,
    pub blocking: bool,
    pub preload: bool,
    pub cached: bool,
    pub failed: bool,
    pub initiator: String,
    pub headers: Vec<(String, String)>,
    pub transferred: u64,
    pub decoded: u64,
    /// Adresses qui ont redirigé vers celle-ci, et temps perdu.
    pub redirects: Vec<String>,
    pub redirect_time: f64,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(other, _)| other.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }

    /// Attente de la réponse du serveur, une fois la demande envoyée.
    pub fn server_time(&self) -> f64 {
        (self.first_byte - self.sent).max(0.)
    }
}

pub struct Lcp {
    pub ts: f64,
    pub node: u64,
    pub name: String,
    pub lazy: bool,
    /// Adresse de l'image ; aucune pour du texte.
    pub image: Option<String>,
    /// Position de sa requête dans [`Set::requests`].
    pub request: Option<usize>,
}

pub struct Shift {
    pub ts: f64,
    pub score: f64,
    pub nodes: Vec<String>,
    pub causes: Vec<String>,
}

#[derive(Default)]
pub struct Cluster {
    pub score: f64,
    pub shifts: Vec<Shift>,
}

pub struct Interaction {
    pub ts: f64,
    pub kind: String,
    pub duration: f64,
    pub input_delay: f64,
    pub processing: f64,
    pub presentation: f64,
}

pub struct Task {
    pub ts: f64,
    pub duration: f64,
    /// Ce qui l'occupe, du plus long au plus court.
    pub work: Vec<(String, f64)>,
}

impl Set {
    pub fn document(&self) -> Option<&Request> {
        self.requests.iter().find(|request| request.kind == "Document" && request.url == self.url)
    }

    pub fn ttfb(&self) -> Option<f64> {
        self.document().map(|document| document.first_byte - self.bounds.0)
    }

    pub fn lcp_request(&self) -> Option<&Request> {
        self.requests.get(self.lcp.as_ref()?.request?)
    }

    pub fn cls(&self) -> f64 {
        self.shifts.first().map_or(0., |cluster| cluster.score)
    }

    /// INP : l'interaction la plus lente, en écartant une valeur extrême
    /// toutes les cinquante interactions.
    pub fn inp(&self) -> Option<&Interaction> {
        self.interactions.get((self.interactions.len() / 50).min(self.interactions.len().saturating_sub(1)))
    }

    /// Temps de blocage : ce qui dépasse 50 ms dans chaque tâche, après la
    /// première apparition de contenu.
    pub fn blocking_time(&self) -> f64 {
        let from = self.fcp.unwrap_or(self.bounds.0);
        self.tasks.iter().filter(|task| task.ts + task.duration > from).fold(0., |total, task| total + task.duration - LONG_TASK)
    }
}

/// Cadre de la page : processus et adresse.
struct Frames {
    main: String,
    urls: HashMap<String, (i64, String)>,
}

pub fn analyze(events: &Events) -> Trace {
    let list = &events.list;
    let frames = frames(list);
    let requests = requests(list, &frames);
    let navigations: Vec<&Event> = list
        .iter()
        .filter(|event| {
            let data = event.data();
            event.name == "navigationStart" && event.frame() == frames.main && data["documentLoaderURL"].as_str().is_some_and(|url| !url.is_empty() && url != "about:blank")
        })
        .collect();
    let (main_pid, main_url) = frames.urls.get(&frames.main).cloned().unwrap_or_default();

    let mut sets = Vec::new();
    let first = navigations.first().map_or(events.bounds.1, |navigation| navigation.ts);
    let before = Set::new("NO_NAVIGATION".into(), &main_url, (events.bounds.0, first), None, main_pid, list, &frames, &requests);
    // Avant un rechargement, il ne se passe en général rien d'intéressant.
    if navigations.is_empty() || !before.interactions.is_empty() || !before.shifts.is_empty() {
        sets.push(before);
    }
    for (n, navigation) in navigations.iter().enumerate() {
        let end = navigations.get(n + 1).map_or(events.bounds.1, |next| next.ts);
        let url = navigation.data()["documentLoaderURL"].as_str().unwrap_or_default();
        sets.push(Set::new(format!("NAVIGATION_{n}"), url, (navigation.ts, end), Some(navigation), navigation.pid, list, &frames, &requests));
    }
    Trace { url: sets.last().map_or(main_url, |set| set.url.clone()), bounds: events.bounds, sets, tracks: tracks::read(list) }
}

fn frames(list: &[Event]) -> Frames {
    let mut frames = Frames { main: String::new(), urls: HashMap::new() };
    let mut add = |frame: &Value| {
        let Some(id) = frame["frame"].as_str() else { return };
        if frame["isOutermostMainFrame"] == true || (frames.main.is_empty() && frame.get("parent").is_none()) {
            frames.main = id.to_owned();
        }
        let url = frame["url"].as_str().unwrap_or_default().to_owned();
        frames.urls.insert(id.to_owned(), (frame["processId"].as_i64().unwrap_or_default(), url));
    };
    for event in list {
        match event.name.as_str() {
            "TracingStartedInBrowser" => event.data()["frames"].as_array().into_iter().flatten().for_each(&mut add),
            "FrameCommittedInBrowser" => add(event.data()),
            _ => {},
        }
    }
    frames
}

fn string(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn requests(list: &[Event], frames: &Frames) -> Vec<Request> {
    let mut found: Vec<Request> = Vec::new();
    let mut positions: HashMap<String, usize> = HashMap::new();
    // La requête du document est annoncée par le navigateur avant que la page
    // ne la connaisse.
    let mut announced: HashMap<String, f64> = HashMap::new();
    for event in list {
        let data = event.data();
        let Some(id) = data["requestId"].as_str() else { continue };
        if event.name == "ResourceWillSendRequest" {
            announced.entry(id.to_owned()).or_insert(event.ts);
            continue;
        }
        if event.name == "ResourceSendRequest" {
            if !frames.urls.contains_key(event.frame()) {
                continue;
            }
            let url = string(&data["url"]);
            // Même identifiant : la requête précédente a été redirigée.
            if let Some(&position) = positions.get(id) {
                let request = &mut found[position];
                let previous = std::mem::replace(&mut request.url, url);
                request.redirects.push(previous);
                request.redirect_time = event.ts - request.queued;
                continue;
            }
            let queued = announced.get(id).copied().unwrap_or(event.ts);
            positions.insert(id.to_owned(), found.len());
            found.push(Request {
                id: id.to_owned(),
                url,
                kind: string(&data["resourceType"]),
                queued,
                sent: queued,
                first_byte: queued,
                finished: queued,
                processed: queued,
                priority: string(&data["priority"]),
                fetch_priority: string(&data["fetchPriorityHint"]),
                // Un script de fin de page ne bloque que s'il passe en priorité.
                blocking: match data["renderBlocking"].as_str() {
                    Some("blocking") => true,
                    Some("in_body_parser_blocking") => matches!(data["priority"].as_str(), Some("High" | "VeryHigh")),
                    _ => false,
                },
                preload: data["isLinkPreload"] == true,
                initiator: string(&data["initiator"]["url"]),
                ..Default::default()
            });
            continue;
        }
        let Some(&position) = positions.get(id) else { continue };
        let request = &mut found[position];
        match event.name.as_str() {
            "ResourceChangePriority" => request.priority = string(&data["priority"]),
            "ResourceReceiveResponse" => {
                request.status = data["statusCode"].as_u64().unwrap_or_default();
                request.mime = string(&data["mimeType"]);
                request.protocol = string(&data["protocol"]);
                request.cached = data["fromCache"] == true;
                request.headers = data["headers"].as_array().into_iter().flatten().map(|header| (string(&header["name"]), string(&header["value"]))).collect();
                request.first_byte = event.ts;
                // `requestTime` est en secondes, le reste en millisecondes après lui.
                if let Some(start) = data["timing"]["requestTime"].as_f64().filter(|start| *start > 0.) {
                    let at = |name: &str| data["timing"][name].as_f64().filter(|offset| *offset >= 0.).map(|offset| start * 1e6 + offset * 1e3);
                    request.sent = at("sendStart").unwrap_or(request.sent);
                    request.first_byte = at("receiveHeadersStart").or(at("receiveHeadersEnd")).unwrap_or(event.ts);
                    request.connect = at("connectEnd").zip(at("connectStart")).map_or(0., |(end, start)| end - start);
                }
            },
            "ResourceReceivedData" => request.transferred += data["encodedDataLength"].as_u64().unwrap_or_default(),
            "ResourceFinish" => {
                request.finished = data["finishTime"].as_f64().filter(|time| *time > 0.).map_or(event.ts, |time| time * 1e6);
                request.processed = event.ts;
                request.failed = data["didFail"] == true;
                // Le total compte d'ordinaire les en-têtes ; il lui arrive de ne
                // compter qu'eux.
                request.transferred = request.transferred.max(data["encodedDataLength"].as_u64().unwrap_or_default());
                request.decoded = data["decodedBodyLength"].as_u64().unwrap_or_default();
            },
            _ => {},
        }
    }
    found
}

impl Set {
    #[allow(clippy::too_many_arguments)]
    fn new(id: String, url: &str, bounds: (f64, f64), navigation: Option<&Event>, pid: i64, list: &[Event], frames: &Frames, requests: &[Request]) -> Self {
        let inside: Vec<&Event> = list.iter().filter(|event| event.ts >= bounds.0 && event.ts < bounds.1).collect();
        // `queued` peut précéder de peu la navigation : la requête du document
        // en porte l'identifiant.
        let navigation_id = navigation.and_then(|event| event.data()["navigationId"].as_str());
        let requests: Vec<Request> =
            requests.iter().filter(|request| Some(request.id.as_str()) == navigation_id || (request.queued >= bounds.0 && request.queued < bounds.1)).cloned().collect();
        let of_navigation = |event: &&&Event| navigation_id.is_some() && event.data()["navigationId"].as_str() == navigation_id;
        let thread = navigation.map(|event| event.tid).or_else(|| main_thread(list, pid)).unwrap_or(pid);
        let on_thread: Vec<&Event> = inside.iter().copied().filter(|event| event.pid == pid && event.tid == thread && event.ph == "X").collect();
        Self {
            fcp: inside.iter().filter(of_navigation).find(|event| event.name == "firstContentfulPaint").map(|event| event.ts),
            lcp: lcp(&inside, navigation_id, &requests),
            shifts: shifts(&inside, frames, &requests),
            interactions: interactions(&inside, frames),
            tasks: long_tasks(&on_thread),
            scripts: scripts(&inside, frames),
            id,
            url: url.to_owned(),
            bounds,
            requests,
        }
    }
}

fn main_thread(list: &[Event], pid: i64) -> Option<i64> {
    list.iter().find(|event| event.name == "thread_name" && event.pid == pid && event.args["name"] == "CrRendererMain").map(|event| event.tid)
}

/// Le dernier candidat est le bon : chacun remplace le précédent.
fn lcp(inside: &[&Event], navigation: Option<&str>, requests: &[Request]) -> Option<Lcp> {
    navigation?;
    let event = inside.iter().rfind(|event| event.name == "largestContentfulPaint::Candidate" && event.data()["navigationId"].as_str() == navigation)?;
    let data = event.data();
    let node = data["nodeId"].as_u64().unwrap_or_default();
    let image = (data["type"] == "image")
        .then(|| inside.iter().rfind(|other| other.name == "LargestImagePaint::Candidate" && other.data()["DOMNodeId"].as_u64() == Some(node)))
        .flatten()
        .and_then(|other| other.data()["imageUrl"].as_str())
        .map(str::to_owned);
    let request = image.as_ref().and_then(|image| requests.iter().rposition(|request| request.url == *image && request.queued <= event.ts));
    Some(Lcp { ts: event.ts, node, name: string(&data["nodeName"]), lazy: data["loadingAttr"] == "lazy", image, request })
}

fn shifts(inside: &[&Event], frames: &Frames, requests: &[Request]) -> Vec<Cluster> {
    let mut clusters: Vec<Cluster> = Vec::new();
    for event in inside.iter().filter(|event| event.name == "LayoutShift" && frames.urls.contains_key(event.frame())) {
        let data = event.data();
        if data["had_recent_input"] == true {
            continue;
        }
        let score = data["weighted_score_delta"].as_f64().or(data["score"].as_f64()).unwrap_or_default();
        let nodes = data["impacted_nodes"].as_array().into_iter().flatten().map(|node| string(&node["debug_name"])).filter(|name| !name.is_empty()).collect();
        let shift = Shift { ts: event.ts, score, nodes, causes: causes(event.ts, inside, requests) };
        // Un groupe : moins d'une seconde entre deux décalages, cinq en tout.
        let same = clusters.last().and_then(|cluster| Some((cluster.shifts.first()?.ts, cluster.shifts.last()?.ts)));
        if !same.is_some_and(|(first, last)| event.ts - last < 1e6 && event.ts - first < 5e6) {
            clusters.push(Cluster::default());
        }
        if let Some(cluster) = clusters.last_mut() {
            cluster.score += score;
            cluster.shifts.push(shift);
        }
    }
    clusters.sort_by(|a, b| b.score.total_cmp(&a.score));
    clusters
}

/// Ce qui s'est passé dans la demi-seconde avant un décalage et l'explique
/// souvent : image sans taille, police, cadre ajouté.
fn causes(ts: f64, inside: &[&Event], requests: &[Request]) -> Vec<String> {
    let recent = |time: f64| time <= ts && time > ts - 500_000.;
    let mut causes = Vec::new();
    for unsized_image in inside.iter().filter(|event| event.name == "LayoutImageUnsized" && event.ts <= ts) {
        let node = &unsized_image.data()["nodeId"];
        let Some(paint) = inside.iter().find(|event| event.name == "PaintImage" && event.data()["nodeId"] == *node) else { continue };
        let url = paint.data()["url"].as_str().unwrap_or_default();
        // L'image doit être arrivée après la mise en page faite sans elle.
        if requests.iter().any(|request| request.url == url && request.finished > unsized_image.ts && recent(request.finished)) {
            causes.push(format!("image sans largeur ni hauteur ({}) : {url}", string(&paint.data()["nodeName"])));
        }
    }
    causes.extend(requests.iter().filter(|request| request.kind == "Font" && recent(request.finished)).map(|request| format!("police chargée : {}", request.url)));
    let added = inside.iter().filter(|event| event.name == "FrameCommittedInBrowser" && event.data()["parent"].is_string() && recent(event.ts));
    causes.extend(added.map(|event| format!("cadre chargé : {}", string(&event.data()["url"]))));
    causes.sort();
    causes.dedup();
    causes
}

fn interactions(inside: &[&Event], frames: &Frames) -> Vec<Interaction> {
    // Un clic produit plusieurs événements (pointerdown, pointerup, click) qui
    // partagent un identifiant et souvent la même image à l'écran.
    let mut groups: HashMap<u64, Vec<&Event>> = HashMap::new();
    for event in inside.iter().filter(|event| event.name == "EventTiming" && frames.urls.contains_key(event.frame())) {
        if let Some(id) = event.data()["interactionId"].as_u64().filter(|id| *id > 0) {
            groups.entry(id).or_default().push(event);
        }
    }
    let time = |event: &Event, name: &str| event.data()[name].as_f64().unwrap_or_default() * 1e3;
    let mut list: Vec<Interaction> = groups
        .into_values()
        .filter_map(|events| {
            // Le plus long compte pour tous ; le traitement va du début du
            // premier à la fin du dernier, avant son affichage.
            let longest = events.iter().copied().max_by(|a, b| time(a, "duration").total_cmp(&time(b, "duration")))?;
            let (start, duration) = (time(longest, "timeStamp"), time(longest, "duration"));
            let shown = start + duration;
            let together = || events.iter().filter(|event| time(event, "timeStamp") >= start && time(event, "processingStart") <= shown);
            let first = together().map(|event| time(event, "processingStart")).fold(shown, f64::min).max(start);
            let last = together().map(|event| time(event, "processingEnd")).fold(first, f64::max).min(shown);
            Some(Interaction {
                ts: longest.ts,
                kind: string(&longest.data()["type"]),
                duration,
                input_delay: first - start,
                processing: last - first,
                presentation: shown - last,
            })
        })
        .collect();
    list.sort_by(|a, b| b.duration.total_cmp(&a.duration));
    list
}

fn is_script(event: &Event) -> bool {
    matches!(event.name.as_str(), "EvaluateScript" | "FunctionCall" | "v8.evaluateModule")
}

/// Garde les événements qui ne sont pas contenus dans un précédent.
/// La liste est dans l'ordre du temps.
fn outermost<'a>(events: impl Iterator<Item = &'a Event>) -> Vec<&'a Event> {
    let mut kept: Vec<&Event> = Vec::new();
    for event in events {
        if kept.last().is_none_or(|last| event.ts >= last.end()) {
            kept.push(event);
        }
    }
    kept
}

fn long_tasks(on_thread: &[&Event]) -> Vec<Task> {
    let tasks = outermost(on_thread.iter().copied().filter(|event| event.name == "RunTask" && event.dur >= LONG_TASK));
    tasks
        .into_iter()
        .map(|task| {
            let nested = || on_thread.iter().copied().filter(|event| event.ts >= task.ts && event.end() <= task.end());
            let mut work: Vec<(String, f64)> = Vec::new();
            let mut add = |label: String, duration: f64| match work.iter_mut().find(|(other, _)| *other == label) {
                Some((_, total)) => *total += duration,
                None => work.push((label, duration)),
            };
            for script in outermost(nested().filter(|event| is_script(event))) {
                add(script_label(script), script.dur);
            }
            for (name, label) in [("Layout", "mise en page"), ("UpdateLayoutTree", "calcul des styles")] {
                for event in nested().filter(|event| event.name == name) {
                    add(label.into(), event.dur);
                }
            }
            work.retain(|(_, duration)| *duration >= 1_000.);
            work.sort_by(|a, b| b.1.total_cmp(&a.1));
            Task { ts: task.ts, duration: task.dur, work }
        })
        .collect()
}

fn script_label(event: &Event) -> String {
    let data = event.data();
    let line = data["lineNumber"].as_i64().map(|line| format!(":{line}")).unwrap_or_default();
    match data["functionName"].as_str().filter(|name| !name.is_empty()) {
        Some(name) => format!("{name} ({}{line})", string(&data["url"])),
        None => format!("script {}{line}", string(&data["url"])),
    }
}

fn scripts(inside: &[&Event], frames: &Frames) -> Vec<(String, f64)> {
    let mut threads: HashMap<(i64, i64), Vec<&Event>> = HashMap::new();
    for event in inside.iter().filter(|event| is_script(event) && frames.urls.contains_key(event.frame())) {
        threads.entry((event.pid, event.tid)).or_default().push(event);
    }
    threads.into_values().flat_map(|events| outermost(events.into_iter())).map(|event| (string(&event.data()["url"]), event.dur)).collect()
}

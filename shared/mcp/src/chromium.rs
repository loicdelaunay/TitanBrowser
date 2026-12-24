//! Navigateur d'essai : un Chromium sans fenêtre, piloté par son protocole
//! DevTools, à la place de TitanFox. WebView2 parle le même protocole : ce
//! qui marche ici marche, à ses limites près, sous Windows.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::protocol::Role;
use tungstenite::{Message, WebSocket};

use crate::ctx::{Backend, CDP_TIMEOUT, PageId, PageInfo, Sessions, lock, number, text};

#[derive(Default)]
struct Shared {
    waiting: Mutex<HashMap<u64, Sender<Result<Value, String>>>>,
    /// Session DevTools → page (les cadres attachés pointent vers la leur).
    sessions: Mutex<HashMap<String, PageId>>,
    pages: Mutex<Vec<Page>>,
    watched: Mutex<HashMap<PageId, HashSet<String>>>,
    next: Mutex<u64>,
}

#[derive(Clone)]
struct Page {
    id: PageId,
    target: String,
    session: String,
}

pub struct Chromium {
    child: Mutex<Child>,
    profile: PathBuf,
    socket: Mutex<WebSocket<TcpStream>>,
    shared: Arc<Shared>,
    selected: Mutex<PageId>,
    /// Faux : se comporte comme un moteur sans protocole DevTools (seuls
    /// `eval` et `screenshot` restent), pour essayer le repli.
    pub devtools: bool,
}

impl Chromium {
    /// Lance Chromium. `sessions` reçoit les événements des pages.
    pub fn launch(sessions: Arc<Sessions>, devtools: bool) -> Result<Arc<Self>, String> {
        let program = std::env::var("CHROMIUM").unwrap_or_else(|_| "/opt/pw-browsers/chromium".into());
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let n = COUNT.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let profile = std::env::temp_dir().join(format!("titanfox-mcp-chromium-{}-{n}", std::process::id()));
        let mut child = Command::new(&program)
            .args(["--headless=new", "--no-sandbox", "--remote-debugging-port=0", "--no-first-run", "--window-size=1280,820", "--site-per-process"])
            .arg(format!("--user-data-dir={}", profile.display()))
            .arg("about:blank")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("{program} : {error}"))?;
        let mut lines = BufReader::new(child.stderr.take().ok_or("pas de sortie d'erreur")?).lines();
        let url = lines
            .by_ref()
            .map_while(Result::ok)
            .find_map(|line| line.strip_prefix("DevTools listening on ").map(str::to_owned))
            .ok_or("Chromium n'a pas ouvert son port DevTools")?;
        // La sortie d'erreur continue d'être vidée, sinon Chromium se bloque.
        thread::spawn(move || lines.map_while(Result::ok).for_each(drop));

        let host = url.trim_start_matches("ws://").split('/').next().unwrap_or_default().to_owned();
        let stream = TcpStream::connect(&host).map_err(|error| error.to_string())?;
        let reader = stream.try_clone().map_err(|error| error.to_string())?;
        let (socket, _) = tungstenite::client(url.as_str(), stream).map_err(|error| error.to_string())?;
        // Aucune trame n'arrive avant la première commande : lire sur une
        // autre poignée du même socket est sûr.
        let mut incoming = WebSocket::from_raw_socket(reader, Role::Client, None);
        incoming.set_config(|config| {
            config.max_message_size = None;
            config.max_frame_size = None;
        });

        let shared = Arc::new(Shared::default());
        let browser = Arc::new(Self {
            child: Mutex::new(child),
            profile,
            socket: Mutex::new(socket),
            shared: shared.clone(),
            selected: Mutex::new(1),
            devtools,
        });
        thread::spawn(move || {
            while let Ok(message) = incoming.read() {
                let Message::Text(text) = message else { continue };
                let Ok(message) = serde_json::from_str::<Value>(text.as_str()) else { continue };
                receive(&shared, &sessions, message);
            }
            lock(&shared.waiting).clear();
        });
        let targets = browser.send(None, "Target.getTargets", json!({}), CDP_TIMEOUT)?;
        let first = targets["targetInfos"]
            .as_array()
            .and_then(|list| list.iter().find(|target| target["type"] == "page"))
            .and_then(|target| target["targetId"].as_str())
            .ok_or("aucune page")?
            .to_owned();
        browser.attach(first)?;
        Ok(browser)
    }

    fn send(&self, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let id = {
            let mut next = lock(&self.shared.next);
            *next += 1;
            *next
        };
        let (sender, receiver) = channel();
        lock(&self.shared.waiting).insert(id, sender);
        let mut message = json!({ "id": id, "method": method, "params": params });
        if let Some(session) = session {
            message["sessionId"] = json!(session);
        }
        lock(&self.socket).send(Message::text(message.to_string())).map_err(|error| error.to_string())?;
        let result = receiver.recv_timeout(timeout).map_err(|_| format!("{method} : pas de réponse"));
        lock(&self.shared.waiting).remove(&id);
        result?
    }

    fn attach(&self, target: String) -> Result<PageId, String> {
        let attached = self.send(None, "Target.attachToTarget", json!({ "targetId": target, "flatten": true }), CDP_TIMEOUT)?;
        let session = attached["sessionId"].as_str().ok_or("session absente")?.to_owned();
        let mut pages = lock(&self.shared.pages);
        // Déjà suivie : un autre appel l'a vue s'ouvrir en même temps.
        if let Some(page) = pages.iter().find(|page| page.target == target) {
            return Ok(page.id);
        }
        let id = pages.iter().map(|page| page.id).max().unwrap_or(0) + 1;
        lock(&self.shared.sessions).insert(session.clone(), id);
        pages.push(Page { id, target, session });
        Ok(id)
    }

    fn session(&self, page: PageId) -> Result<Page, String> {
        lock(&self.shared.pages).iter().find(|other| other.id == page).cloned().ok_or_else(|| format!("page {page} introuvable"))
    }

    fn evaluate(&self, page: PageId, script: &str) -> Result<Value, String> {
        let session = self.session(page)?.session;
        let params = json!({ "expression": script, "returnByValue": true, "userGesture": true });
        let reply = self.send(Some(&session), "Runtime.evaluate", params, CDP_TIMEOUT)?;
        Ok(reply["result"].get("value").cloned().unwrap_or(Value::Null))
    }

    fn infos(&self) -> Result<Vec<PageInfo>, String> {
        let targets = self.send(None, "Target.getTargets", json!({}), CDP_TIMEOUT)?;
        let targets = targets["targetInfos"].as_array().cloned().unwrap_or_default();
        // Pages ouvertes par les pages elles-mêmes.
        for target in targets.iter().filter(|target| target["type"] == "page") {
            let target = target["targetId"].as_str().unwrap_or_default();
            if !lock(&self.shared.pages).iter().any(|page| page.target == target) {
                self.attach(target.to_owned())?;
            }
        }
        let selected = *lock(&self.selected);
        let find = |page: &Page| targets.iter().find(|target| target["targetId"] == page.target.as_str()).cloned();
        let mut pages = lock(&self.shared.pages);
        pages.retain(|page| find(page).is_some());
        Ok(pages
            .iter()
            .filter_map(|page| {
                let target = find(page)?;
                Some(PageInfo {
                    id: page.id,
                    url: target["url"].as_str()?.to_owned(),
                    title: target["title"].as_str()?.to_owned(),
                    selected: page.id == selected,
                    loading: false,
                    web: true,
                })
            })
            .collect())
    }
}

fn receive(shared: &Shared, sessions: &Sessions, message: Value) {
    if let Some(id) = message["id"].as_u64() {
        let Some(waiting) = lock(&shared.waiting).remove(&id) else { return };
        let result = match message.get("error") {
            Some(error) => Err(error["message"].as_str().unwrap_or("erreur").to_owned()),
            None => Ok(message["result"].clone()),
        };
        let _ = waiting.send(result);
        return;
    }
    let (Some(method), Some(session)) = (message["method"].as_str(), message["sessionId"].as_str()) else { return };
    let Some(page) = lock(&shared.sessions).get(session).copied() else { return };
    let params = &message["params"];
    if method == "Target.attachedToTarget"
        && let Some(child) = params["sessionId"].as_str()
    {
        lock(&shared.sessions).insert(child.to_owned(), page);
    }
    if !lock(&shared.watched).get(&page).is_some_and(|events| events.contains(method)) {
        return;
    }
    let main = lock(&shared.pages).iter().any(|other| other.session == session);
    sessions.on_event(page, (!main).then_some(session), method, params);
}

impl Backend for Chromium {
    fn browser(&self, command: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        let id = || args.get("id").and_then(number).ok_or("« id » manquant");
        match command {
            "pages" => serde_json::to_value(self.infos()?).map_err(|error| error.to_string()),
            "new_page" => {
                let created = self.send(None, "Target.createTarget", json!({ "url": "about:blank" }), timeout)?;
                let page = self.attach(created["targetId"].as_str().ok_or("page non créée")?.to_owned())?;
                if !args["background"].as_bool().unwrap_or(false) {
                    *lock(&self.selected) = page;
                }
                let session = self.session(page)?.session;
                if args["url"] != "about:blank" {
                    self.send(Some(&session), "Page.navigate", json!({ "url": args["url"] }), timeout)?;
                }
                let page = self.infos()?.into_iter().find(|info| info.id == page).ok_or("page non créée")?;
                serde_json::to_value(page).map_err(|error| error.to_string())
            },
            "close_page" => {
                let page = self.session(id()?)?;
                self.send(None, "Target.closeTarget", json!({ "targetId": page.target }), timeout)?;
                // La réponse précède la fermeture : la page serait encore listée.
                let limit = Instant::now() + timeout;
                while Instant::now() < limit && self.infos()?.iter().any(|other| other.id == page.id) {
                    thread::sleep(Duration::from_millis(20));
                }
                lock(&self.shared.pages).retain(|other| other.id != page.id);
                if let Some(first) = lock(&self.shared.pages).first() {
                    *lock(&self.selected) = first.id;
                }
                Ok(Value::Null)
            },
            "select_page" => {
                *lock(&self.selected) = self.session(id()?)?.id;
                Ok(Value::Null)
            },
            "wake_page" => self.session(id()?).map(|_| Value::Null),
            "navigate" => self.evaluate(id()?, &format!("location.href = {}", json!(text(&args, "url")?))),
            "reload" => self.evaluate(id()?, "location.reload()"),
            "back" => self.evaluate(id()?, "history.back()"),
            "forward" => self.evaluate(id()?, "history.forward()"),
            "resize_page" => {
                let session = self.session(id()?)?.session;
                let params = json!({ "width": args["width"], "height": args["height"], "deviceScaleFactor": 0, "mobile": false });
                self.send(Some(&session), "Emulation.setDeviceMetricsOverride", params, timeout)
            },
            "open_devtools" => Ok(Value::Null),
            "eval" => self.evaluate(id()?, text(&args, "script")?),
            "screenshot" => {
                let session = self.session(id()?)?.session;
                let shot = self.send(Some(&session), "Page.captureScreenshot", json!({}), timeout)?;
                Ok(json!({ "image_png": shot["data"] }))
            },
            "ffmpeg" => Ok(std::env::var("FFMPEG").map_or(Value::Null, Value::from)),
            _ => Err(format!("commande inconnue : {command}")),
        }
    }

    fn cdp(&self, page: PageId, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        if !self.devtools {
            return Err("ce moteur ne connaît pas le protocole DevTools".into());
        }
        let main = self.session(page)?.session;
        self.send(Some(session.unwrap_or(&main)), method, params, timeout)
    }

    fn watch(&self, page: PageId, events: &[&str]) -> Result<(), String> {
        lock(&self.shared.watched).entry(page).or_default().extend(events.iter().map(|event| (*event).to_owned()));
        Ok(())
    }

    fn has_cdp(&self) -> bool {
        self.devtools
    }
}

impl Drop for Chromium {
    fn drop(&mut self) {
        let child = self.child.get_mut().unwrap_or_else(|poisoned| poisoned.into_inner());
        let _ = child.kill();
        let _ = child.wait();
        // Les processus fils finissent d'écrire dans le profil.
        let limit = Instant::now() + Duration::from_secs(2);
        while std::fs::remove_dir_all(&self.profile).is_err() && self.profile.exists() && Instant::now() < limit {
            thread::sleep(Duration::from_millis(100));
        }
    }
}

/// Serveur d'essai : petites pages servies sur ce PC, puis le serveur MCP
/// devant un Chromium neuf.
pub struct Bench {
    pub server: crate::protocol::Server,
    pub site: std::net::SocketAddr,
}

impl Bench {
    /// `routes` : chemin → type MIME et corps. Un chemin inconnu donne 404.
    /// D'autres en-têtes peuvent suivre le type, un par ligne ; `Location`
    /// fait une redirection.
    pub fn new(devtools: bool, routes: &'static [(&'static str, &'static str, &'static str)]) -> Self {
        let sessions = Arc::<Sessions>::default();
        let backend = Chromium::launch(sessions.clone(), devtools).expect("Chromium");
        Self { server: crate::protocol::Server { backend, sessions }, site: serve(routes) }
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.site)
    }

    /// Appelle un outil : texte de la réponse, ou de l'erreur.
    pub fn call(&self, name: &str, args: Value) -> Result<String, String> {
        let result = self.raw(name, args);
        let text = result["content"][0]["text"].as_str().unwrap_or_default().to_owned();
        if result["isError"] == true { Err(text) } else { Ok(text) }
    }

    /// Résultat entier de l'outil (images comprises).
    pub fn raw(&self, name: &str, args: Value) -> Value {
        let access = crate::keys::Access { control: true, files: true, lan: false };
        let message = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": name, "arguments": args } });
        let reply = self.server.handle(&message, access).expect("réponse");
        assert!(reply.get("error").is_none(), "{name} : {reply}");
        reply["result"].clone()
    }
}

fn serve(routes: &'static [(&'static str, &'static str, &'static str)]) -> std::net::SocketAddr {
    use std::io::Write;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("port");
    let address = listener.local_addr().expect("adresse");
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            thread::spawn(move || {
                let mut reader = BufReader::new(stream.try_clone().expect("socket"));
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let _ = std::io::copy(&mut std::io::Read::take(reader, length as u64), &mut std::io::sink());
                let path = first.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap_or("/");
                let (status, mime, body) = match routes.iter().find(|route| route.0 == path) {
                    Some((_, mime, body)) => ("200 OK", *mime, *body),
                    // Demandée par Chromium quand il veut : son absence ferait une
                    // erreur de console imprévisible.
                    None if path == "/favicon.ico" => ("204 No Content", "text/plain", ""),
                    None => ("404 Not Found", "text/plain", "introuvable"),
                };
                let (mime, more) = mime.split_once('\n').unwrap_or((mime, ""));
                let status = if more.contains("Location:") { "302 Found" } else { status };
                let more: String = more.lines().map(|line| format!("{line}\r\n")).collect();
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: {mime}; charset=utf-8\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            });
        }
    });
    address
}

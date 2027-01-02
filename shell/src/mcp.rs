//! Serveur MCP du navigateur : un seul pour toutes les fenêtres. Il s'allume,
//! s'éteint et change de port dès que le réglage change, et son état est le
//! même partout.
//!
//! Le protocole, les clés d'accès et les outils sont dans `titanfox-mcp` ; ici,
//! le lien avec l'interface : les demandes arrivent des threads de connexion,
//! passent par le thread de l'interface et repartent par un canal.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, Global, WindowHandle, WindowId};
use serde_json::{Value, json};
use titanfox_ipc::{ENGINE_TAB_ID_BASE, TabId};
use titanfox_mcp::http::{self, Running};
use titanfox_mcp::protocol::Server;
use titanfox_mcp::{Backend, KeyStore, PageId, Sessions, stdio};

use crate::browser::Browser;
use crate::settings::{Settings, SettingsFile};

pub type Reply = Sender<Result<Value, String>>;

/// Demande à exécuter sur le thread de l'interface.
pub enum Call {
    Browser { command: String, args: Value, reply: Reply },
    Cdp { page: PageId, session: Option<String>, method: String, params: Value, reply: Reply },
    Watch { page: PageId, events: Vec<String>, reply: Reply },
}

/// Les pages des fenêtres au-delà de la première sont numérotées à partir de
/// `rang × WINDOW_STEP`, pour rester uniques.
const WINDOW_STEP: u64 = 1_000_000;
/// Dans une fenêtre, les onglets ouverts par une page (numérotés par le
/// moteur à partir de `ENGINE_TAB_ID_BASE`) commencent ici.
const ENGINE_STEP: u64 = WINDOW_STEP / 2;
/// Au-delà de ce silence, un nouvel appel est annoncé à l'utilisateur.
const QUIET: Duration = Duration::from_secs(600);

/// Numéro d'une page, d'après le rang de sa fenêtre et son onglet.
fn number_of(rank: u64, tab: TabId) -> PageId {
    rank * WINDOW_STEP + if tab >= ENGINE_TAB_ID_BASE { ENGINE_STEP + (tab - ENGINE_TAB_ID_BASE) } else { tab }
}

/// Rang de la fenêtre et onglet d'une page. Les anciens outils donnent
/// l'identifiant de l'onglet tel quel, dans la première fenêtre.
fn tab_of(page: PageId) -> (u64, TabId) {
    if page >= ENGINE_TAB_ID_BASE {
        return (0, page);
    }
    let (rank, tab) = (page / WINDOW_STEP, page % WINDOW_STEP);
    (rank, if tab >= ENGINE_STEP { ENGINE_TAB_ID_BASE + (tab - ENGINE_STEP) } else { tab })
}

struct ShellBackend {
    calls: UnboundedSender<Call>,
    has_cdp: Arc<AtomicBool>,
    data_dir: PathBuf,
}

/// ffmpeg installé avec le téléchargement de vidéos, s'il l'a déjà été.
fn installed_ffmpeg(data_dir: &Path) -> Option<PathBuf> {
    let tools = std::fs::read_dir(data_dir.join("downloads").join("outils")).ok()?;
    let name = format!("ffmpeg{}", std::env::consts::EXE_SUFFIX);
    tools
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("ffmpeg-"))
        .map(|entry| entry.path().join(&name))
        .find(|path| path.is_file())
}

impl ShellBackend {
    fn ask(&self, timeout: Duration, call: impl FnOnce(Reply) -> Call) -> Result<Value, String> {
        let (reply, answer) = channel();
        self.calls.unbounded_send(call(reply)).map_err(|_| "le navigateur se ferme".to_owned())?;
        answer.recv_timeout(timeout).map_err(|_| "le navigateur n'a pas répondu à temps".to_owned())?
    }
}

impl Backend for ShellBackend {
    fn browser(&self, command: &str, args: Value, timeout: Duration) -> Result<Value, String> {
        if command == "ffmpeg" {
            return Ok(json!(installed_ffmpeg(&self.data_dir)));
        }
        self.ask(timeout, |reply| Call::Browser { command: command.to_owned(), args, reply })
    }

    fn cdp(&self, page: PageId, session: Option<&str>, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let (session, method) = (session.map(str::to_owned), method.to_owned());
        self.ask(timeout, |reply| Call::Cdp { page, session, method, params, reply })
    }

    fn watch(&self, page: PageId, events: &[&str]) -> Result<(), String> {
        let events = events.iter().map(|event| (*event).to_owned()).collect();
        self.ask(Duration::from_secs(5), |reply| Call::Watch { page, events, reply }).map(drop)
    }

    fn has_cdp(&self) -> bool {
        self.has_cdp.load(Ordering::Relaxed)
    }

    fn own_tools(&self) -> Vec<Value> {
        own_tools()
    }
}

/// État du serveur, commun aux fenêtres.
pub struct McpHub {
    pub keys: Option<Arc<KeyStore>>,
    sessions: Arc<Sessions>,
    server: Option<Arc<Server>>,
    has_cdp: Arc<AtomicBool>,
    running: Option<Running>,
    /// Pourquoi le serveur demandé ne tourne pas.
    error: Option<String>,
    /// Port et ouverture au réseau du dernier démarrage demandé.
    wanted: Option<(u16, bool)>,
    /// Rang des fenêtres, pour numéroter leurs pages.
    ranks: HashMap<WindowId, u64>,
    /// Fenêtres privées ouvertes par un assistant : les autres ne lui sont
    /// pas montrées.
    private: Vec<WindowId>,
    /// Page choisie par `select_page`.
    selected: Option<PageId>,
    last_call: Option<Instant>,
    /// Clé qui vient d'être créée : montrée une seule fois.
    pub revealed: Option<(String, String)>,
}

impl Global for McpHub {}

/// Port imposé au lancement (essais).
fn forced_port() -> Option<u16> {
    std::env::var("TITANFOX_MCP_PORT").ok()?.parse().ok()
}

/// Prépare le serveur et le démarre s'il est activé.
pub fn init(data_dir: &Path, cx: &mut App) {
    let keys = KeyStore::open(data_dir).map(Arc::new).inspect_err(|error| log::error!("clés du serveur MCP : {error}")).ok();
    let (calls, mut receiver) = unbounded();
    let (sessions, has_cdp) = (Arc::<Sessions>::default(), Arc::new(AtomicBool::new(false)));
    let backend = Arc::new(ShellBackend { calls, has_cdp: has_cdp.clone(), data_dir: data_dir.to_owned() });
    cx.set_global(McpHub {
        keys,
        server: Some(Arc::new(Server { backend, sessions: sessions.clone() })),
        sessions,
        has_cdp,
        running: None,
        error: None,
        wanted: None,
        ranks: HashMap::new(),
        private: Vec::new(),
        selected: None,
        last_call: None,
        revealed: None,
    });
    cx.spawn(async move |cx| {
        while let Some(call) = receiver.next().await {
            cx.update(|cx| handle(call, cx));
        }
    })
    .detach();
    apply(&SettingsFile::load(data_dir).settings, cx);
}

/// Met le serveur en accord avec les réglages.
pub fn apply(settings: &Settings, cx: &mut App) {
    if !cx.has_global::<McpHub>() {
        return;
    }
    let hub = cx.global_mut::<McpHub>();
    // Décide des outils annoncés, avant même le premier appel.
    hub.has_cdp.store(cfg!(windows) && settings.engine == crate::settings::EngineKind::System, Ordering::Relaxed);
    let wanted = match forced_port() {
        Some(port) => Some((port, false)),
        None => settings.mcp_enabled.then_some((settings.mcp_port, settings.mcp_lan)),
    };
    if wanted == hub.wanted && (hub.running.is_some() || wanted.is_none()) {
        return;
    }
    // Le même port peut être repris avec une autre ouverture : l'ancien
    // serveur le libère d'abord.
    let stopped = hub.running.take().is_some();
    (hub.wanted, hub.error) = (wanted, None);
    let (Some((port, lan)), Some(server), Some(keys)) = (wanted, hub.server.clone(), hub.keys.clone()) else {
        if wanted.is_some() {
            hub.error = Some("les clés d'accès n'ont pas pu être lues".into());
        }
        return;
    };
    let mut started = http::start(server.clone(), keys.clone(), port, lan);
    if stopped {
        // Fermeture du port encore en cours.
        for _ in 0..10 {
            if started.is_ok() {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
            started = http::start(server.clone(), keys.clone(), port, lan);
        }
    }
    match started {
        Ok(running) => {
            log::info!("serveur MCP : http://{}/mcp", running.address);
            hub.running = Some(running);
        },
        Err(error) => {
            log::error!("serveur MCP non démarré sur le port {port} : {error}");
            hub.error = Some(match error.kind() {
                std::io::ErrorKind::AddrInUse => format!("le port {port} est déjà pris par un autre programme : choisissez-en un autre dans Avancé"),
                std::io::ErrorKind::PermissionDenied => format!("Windows réserve le port {port} : choisissez-en un autre dans Avancé"),
                _ => error.to_string(),
            });
        },
    }
}

impl McpHub {
    /// Adresse pour les programmes de cet ordinateur.
    pub fn local_url(&self) -> Option<String> {
        self.running.as_ref().map(|running| format!("http://127.0.0.1:{}/mcp", running.address.port()))
    }

    /// Adresse pour les autres appareils du réseau local.
    pub fn lan_url(&self) -> Option<String> {
        let running = self.running.as_ref().filter(|running| running.lan)?;
        Some(format!("http://{}:{}/mcp", http::lan_address()?, running.address.port()))
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    fn page_id(&self, window: WindowId, tab: TabId) -> Option<PageId> {
        self.ranks.get(&window).map(|rank| number_of(*rank, tab))
    }
}

/// Événement DevTools reçu du moteur d'une fenêtre.
pub fn on_event(window: WindowId, tab: TabId, session: Option<&str>, method: &str, params: &str, cx: &App) {
    let hub = cx.global::<McpHub>();
    let Some(page) = hub.page_id(window, tab) else { return };
    if let Ok(params) = serde_json::from_str(params) {
        hub.sessions.on_event(page, session, method, &params);
    }
}

/// La page a été recréée dans le moteur : son suivi repart de zéro.
pub fn forget(window: WindowId, tab: TabId, cx: &App) {
    if cx.has_global::<McpHub>()
        && let Some(page) = cx.global::<McpHub>().page_id(window, tab)
    {
        cx.global::<McpHub>().sessions.forget(page);
    }
}

/// Fenêtres montrées aux assistants, dans l'ordre d'ouverture, la principale
/// d'abord. Leur donne un rang au passage.
fn windows(cx: &mut App) -> Vec<(u64, WindowHandle<Browser>)> {
    let private = cx.global::<McpHub>().private.clone();
    let open: Vec<_> = cx
        .windows()
        .into_iter()
        .filter_map(|window| window.downcast::<Browser>())
        .filter_map(|window| {
            let browser = window.read(cx).ok()?;
            let shown = !browser.is_viewer() && (!browser.is_private() || private.contains(&window.window_id()));
            shown.then_some((window, browser.is_main()))
        })
        .collect();
    let hub = cx.global_mut::<McpHub>();
    hub.ranks.retain(|id, _| open.iter().any(|(window, _)| window.window_id() == *id));
    // Le rang 0 va à la fenêtre principale : ses pages gardent leur numéro.
    for main_first in [true, false] {
        for (window, main) in open.iter().filter(|(_, main)| *main == main_first) {
            if !hub.ranks.contains_key(&window.window_id()) {
                let free = (u64::from(!*main)..).find(|rank| !hub.ranks.values().any(|used| used == rank)).unwrap_or(0);
                hub.ranks.insert(window.window_id(), free);
            }
        }
    }
    let mut windows: Vec<_> = open.into_iter().map(|(window, _)| (hub.ranks[&window.window_id()], window)).collect();
    windows.sort_by_key(|(rank, _)| *rank);
    windows
}

/// Fenêtre et onglet d'une page.
fn find(page: PageId, cx: &mut App) -> Result<(WindowHandle<Browser>, TabId), String> {
    let (wanted, tab) = tab_of(page);
    windows(cx)
        .into_iter()
        .find(|(rank, window)| *rank == wanted && window.read(cx).is_ok_and(|browser| browser.has_tab(tab)))
        .map(|(_, window)| (window, tab))
        .ok_or_else(|| format!("page {page} introuvable : voir list_pages"))
}

/// Toutes les pages. `selected` : celle de `select_page`, sinon l'onglet
/// affiché de la fenêtre active.
fn pages(cx: &mut App) -> Vec<Value> {
    let active = cx.active_window().map(|window| window.window_id());
    let windows = windows(cx);
    let front = windows.iter().find(|(_, window)| Some(window.window_id()) == active).or(windows.first()).map(|(rank, _)| *rank);
    let mut pages: Vec<Value> = Vec::new();
    for (rank, window) in windows {
        if let Ok(browser) = window.read(cx) {
            pages.extend(browser.mcp_pages().into_iter().map(|mut page| {
                page["id"] = json!(number_of(rank, page["id"].as_u64().unwrap_or_default()));
                page["selected"] = json!(page["selected"] == true && Some(rank) == front);
                page
            }));
        }
    }
    let chosen = cx.global::<McpHub>().selected.filter(|chosen| pages.iter().any(|page| page["id"] == *chosen));
    if let Some(chosen) = chosen {
        pages.iter_mut().for_each(|page| page["selected"] = json!(page["id"] == chosen));
    }
    pages
}

fn handle(call: Call, cx: &mut App) {
    announce(cx);
    match call {
        Call::Browser { command, args, reply } => browser_call(&command, args, reply, cx),
        Call::Cdp { page, session, method, params, reply } => on_page(page, reply, cx, move |browser, tab, reply| {
            browser.mcp_cdp(tab, session, method, &params, reply);
        }),
        Call::Watch { page, events, reply } => on_page(page, reply, cx, move |browser, tab, reply| {
            browser.mcp_watch(tab, events);
            let _ = reply.send(Ok(Value::Null));
        }),
    }
}

fn on_page(page: PageId, reply: Reply, cx: &mut App, run: impl FnOnce(&mut Browser, TabId, Reply)) {
    match find(page, cx) {
        Ok((window, tab)) => {
            let _ = window.update(cx, |browser, window, cx| {
                if browser.take_renewed(tab) {
                    forget(window.window_handle().window_id(), tab, cx);
                }
                run(browser, tab, reply);
            });
        },
        Err(error) => drop(reply.send(Err(error))),
    }
}

/// Prévient l'utilisateur quand un assistant se met à piloter TitanFox.
fn announce(cx: &mut App) {
    let hub = cx.global_mut::<McpHub>();
    let quiet = hub.last_call.is_none_or(|last| last.elapsed() > QUIET);
    hub.last_call = Some(Instant::now());
    if quiet && let Some((_, window)) = windows(cx).into_iter().next() {
        let _ = window.update(cx, |browser, _, cx| browser.announce_assistant(cx));
    }
}

fn browser_call(command: &str, args: Value, reply: Reply, cx: &mut App) {
    let engine = windows(cx).first().and_then(|(_, window)| window.read(cx).ok().map(Browser::has_devtools_protocol));
    cx.global::<McpHub>().has_cdp.store(engine.unwrap_or(cfg!(windows)), Ordering::Relaxed);
    if command == "pages" {
        let _ = reply.send(Ok(Value::Array(pages(cx))));
        return;
    }
    if (command == "new_page" && args["private"] == true) || command == "open_private_window" {
        return open_private(args, reply, cx);
    }
    // Page désignée, sinon la page sélectionnée ; un onglet neuf s'ouvre dans
    // la même fenêtre.
    let page = match args.get("id").and_then(titanfox_mcp::ctx::number) {
        Some(page) => Some(page),
        None => pages(cx).iter().find(|page| page["selected"] == true).and_then(|page| page["id"].as_u64()),
    };
    let found = page.ok_or_else(|| "aucune fenêtre ouverte".to_owned()).and_then(|page| find(page, cx));
    let (window, tab) = match found {
        Ok(found) => found,
        Err(error) => return drop(reply.send(Err(error))),
    };
    if matches!(command, "select_page" | "activate_tab") || (command == "new_page" && args["background"] != true) {
        cx.global_mut::<McpHub>().selected = (command == "select_page").then_some(page).flatten();
    }
    let rank = cx.global::<McpHub>().ranks.get(&window.window_id()).copied().unwrap_or_default();
    let command = command.to_owned();
    let failed = reply.clone();
    let done = window.update(cx, |browser, window, cx| browser.mcp_browser(&command, tab, args, &|tab| number_of(rank, tab), reply, window, cx));
    if done.is_err() {
        let _ = failed.send(Err("la fenêtre se ferme".into()));
    }
}

/// Fenêtre privée demandée par un assistant : elle seule lui est montrée.
fn open_private(args: Value, reply: Reply, cx: &mut App) {
    let urls = args.get("url").and_then(Value::as_str).map(|url| vec![url.to_owned()]).unwrap_or_default();
    let opened = crate::open_private_window_task(urls, cx);
    cx.spawn(async move |cx| {
        let result = match opened.await {
            Ok(window) => cx.update(|cx| {
                cx.global_mut::<McpHub>().private.push(window.window_id());
                windows(cx);
                let rank = cx.global::<McpHub>().ranks.get(&window.window_id()).copied().unwrap_or_default();
                let page = window.read(cx).ok().and_then(|browser| browser.mcp_pages().into_iter().next());
                page.map(|mut page| {
                    let id = number_of(rank, page["id"].as_u64().unwrap_or_default());
                    page["id"] = json!(id);
                    cx.global_mut::<McpHub>().selected = Some(id);
                    page
                })
                .ok_or_else(|| "fenêtre privée sans onglet".to_owned())
            }),
            Err(error) => Err(format!("fenêtre privée non ouverte : {error:#}")),
        };
        let _ = reply.send(result);
    })
    .detach();
}

/// Outils propres à TitanFox. Les anciens noms de ceux que Chrome a aussi
/// restent acceptés, sans être annoncés (`hidden`).
fn own_tools() -> Vec<Value> {
    let id = json!({ "type": "integer", "description": "Identifiant de l'onglet (voir list_pages) ; sans lui, l'onglet sélectionné." });
    let tool = |name: &str, description: &str, properties: Value, required: &[&str], read_only: bool, hidden: bool| {
        json!({
            "name": name,
            "description": description,
            "inputSchema": { "type": "object", "properties": properties, "required": required },
            "annotations": { "readOnlyHint": read_only },
            "hidden": hidden,
        })
    };
    let url = json!({ "type": "string", "description": "Adresse, page titanfox:// ou recherche." });
    vec![
        tool("get_state", "État de TitanFox : version, moteur, bloqueur, onglet actif.", json!({}), &[], true, false),
        tool("shortcut", "Déclenche un raccourci du navigateur, comme au clavier : zoom_in, zoom_out, zoom_reset, find, find_next, find_previous, print, fullscreen, new_tab, close_tab, reopen_tab, reader_mode…", json!({ "name": { "type": "string" } }), &["name"], false, false),
        tool("move_tab", "Déplace un onglet à une autre place (index à partir de 0).", json!({ "id": id, "index": { "type": "integer" } }), &["id", "index"], false, false),
        tool("split_tab", "Affiche l'onglet à droite de l'onglet actif, côte à côte ; sans id, sépare les deux pages.", json!({ "id": id }), &[], false, false),
        tool("translate_page", "Traduit la page sur l'ordinateur ; télécharge les modèles de Mozilla (environ 25 Mo par langue) s'ils manquent. original : revient au texte d'origine. automatic : active ou coupe la traduction automatique de toutes les pages.", json!({ "id": id, "original": { "type": "boolean" }, "automatic": { "type": "boolean" } }), &[], false, false),
        tool("hibernate_tab", "Met un onglet en veille (sa page est retirée du moteur).", json!({ "id": id }), &["id"], false, false),
        tool("set_engine", "Change le moteur de rendu : « servo » ou « system » (WebView du système). Les onglets se rechargent.", json!({ "engine": { "type": "string", "enum": ["servo", "system"] } }), &["engine"], false, false),
        tool("open_private_window", "Ouvre une fenêtre de navigation privée, éventuellement sur une adresse.", json!({ "url": url }), &[], false, false),
        tool("list_tabs", "", json!({}), &[], true, true),
        tool("open_tab", "", json!({ "url": url }), &[], false, true),
        tool("close_tab", "", json!({ "id": id }), &["id"], false, true),
        tool("activate_tab", "", json!({ "id": id }), &["id"], false, true),
        tool("navigate", "", json!({ "url": url, "id": id }), &["url"], false, true),
        tool("reload", "", json!({}), &[], false, true),
        tool("go_back", "", json!({}), &[], false, true),
        tool("go_forward", "", json!({}), &[], false, true),
        tool("eval_js", "", json!({ "script": { "type": "string" }, "id": id }), &["script"], false, true),
        tool("screenshot", "", json!({ "id": id }), &[], true, true),
        tool("capture_page", "", json!({ "area": { "type": "string", "enum": ["full", "visible", "element"] } }), &["area"], false, true),
    ]
}

/// `titanfox --mcp` : pont stdio, pour les assistants qui lancent une commande.
pub fn run_stdio(data_dir: &Path) {
    let settings = SettingsFile::load(data_dir).settings;
    let port = forced_port().unwrap_or(settings.mcp_port);
    let launch = || {
        // Activé et fermé : TitanFox s'ouvre. S'il tourne déjà, le relancer
        // ne ferait qu'ouvrir une fenêtre de plus.
        if !settings.mcp_enabled || crate::instance::is_running(data_dir) {
            return false;
        }
        let quiet = std::process::Stdio::null;
        std::env::current_exe()
            .and_then(|exe| std::process::Command::new(exe).stdin(quiet()).stdout(quiet()).stderr(quiet()).spawn())
            .is_ok()
    };
    if let Err(error) = stdio::run(data_dir, port, std::io::stdin().lock(), std::io::stdout(), launch) {
        eprintln!("titanfox --mcp : {error}");
    }
}

/// Configurations prêtes à coller dans un assistant.
pub mod setup {
    use serde_json::json;

    /// Commande pour Claude Code.
    pub fn claude_code(url: &str, key: &str) -> String {
        format!("claude mcp add --transport http titanfox {url} --header \"Authorization: Bearer {key}\"")
    }

    /// Bloc `mcpServers` d'un client qui parle HTTP.
    pub fn http_json(url: &str, key: &str) -> String {
        let headers = json!({ "Authorization": format!("Bearer {key}") });
        pretty(json!({ "mcpServers": { "titanfox": { "type": "http", "url": url, "headers": headers } } }))
    }

    /// Bloc `mcpServers` d'un client qui lance une commande sur ce PC : sans clé.
    pub fn stdio_json() -> String {
        let exe = std::env::current_exe().map(|exe| exe.display().to_string()).unwrap_or_else(|_| "titanfox".into());
        pretty(json!({ "mcpServers": { "titanfox": { "command": exe, "args": ["--mcp"] } } }))
    }

    fn pretty(value: serde_json::Value) -> String {
        serde_json::to_string_pretty(&value).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_its_own_page_number() {
        let mut seen = std::collections::HashSet::new();
        for rank in 0..3 {
            for tab in [1, 2, 499_999, ENGINE_TAB_ID_BASE, ENGINE_TAB_ID_BASE + 3] {
                let page = number_of(rank, tab);
                assert_eq!(tab_of(page), (rank, tab));
                assert!(seen.insert(page));
            }
        }
        assert_eq!(number_of(0, 7), 7);
        assert_eq!(tab_of(ENGINE_TAB_ID_BASE + 2), (0, ENGINE_TAB_ID_BASE + 2), "identifiant donné par list_tabs");
    }

    #[test]
    fn own_tools_are_described_unless_hidden() {
        for tool in own_tools() {
            assert_eq!(tool["inputSchema"]["type"], "object");
            assert_eq!(tool["description"] == "", tool["hidden"] == true, "{}", tool["name"]);
        }
    }

    #[test]
    fn ready_made_settings_are_valid() {
        let http: Value = serde_json::from_str(&setup::http_json("http://127.0.0.1:47800/mcp", "tfx_a")).unwrap();
        assert_eq!(http["mcpServers"]["titanfox"]["headers"]["Authorization"], "Bearer tfx_a");
        let stdio: Value = serde_json::from_str(&setup::stdio_json()).unwrap();
        assert_eq!(stdio["mcpServers"]["titanfox"]["args"], json!(["--mcp"]));
        assert!(setup::claude_code("http://x/mcp", "tfx_a").contains("--header \"Authorization: Bearer tfx_a\""));
    }
}

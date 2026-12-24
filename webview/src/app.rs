//! Moteur WebView2 : une fenêtre sans bordure posée sur la zone de page du
//! shell (comme le moteur Servo), et une WebView2 enfant par onglet.
//!
//! Les événements de WebView2 arrivent dans des rappels COM, sur le thread
//! principal, qui ne peuvent pas emprunter l'état du moteur : ils écrivent
//! directement au shell (état partagé [`Shared`]) ou postent un
//! [`UserEvent`] quand il faut modifier la liste des onglets.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use titanfox_host::blocker::{self, Blocker, Engine as Filters};
use titanfox_host::config::Config;
use titanfox_host::ipc::{self, Outbox};
use titanfox_host::{platform, shortcuts};
use titanfox_ipc::{
    Cookie, DarkModeConfig, ENGINE_TAB_ID_BASE, EngineMsg, LoadState, PerformanceConfig, PopupLevel, PrivacyConfig,
    Rect, ShellMsg, Shortcut, TabId, TabStat, TrackingLevel,
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    BrowserExtensionRemoveCompletedHandler, CallDevToolsProtocolMethodCompletedHandler,
    CapturePreviewCompletedHandler, ClearBrowsingDataCompletedHandler, ContextMenuRequestedEventHandler,
    CustomItemSelectedEventHandler,
    ContainsFullScreenElementChangedEventHandler, DownloadStartingEventHandler,
    ExecuteScriptCompletedHandler, FaviconChangedEventHandler, FocusChangedEventHandler,
    GetProcessExtendedInfosCompletedHandler,
    GetCookiesCompletedHandler, GetFaviconCompletedHandler, HistoryChangedEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, IsMutedChangedEventHandler,
    LaunchingExternalUriSchemeEventHandler, NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler, ProcessFailedEventHandler,
    ProfileAddBrowserExtensionCompletedHandler,
    ProfileGetBrowserExtensionsCompletedHandler, SourceChangedEventHandler,
    TrySuspendCompletedHandler, WebResourceRequestedEventHandler,
    WindowCloseRequestedEventHandler, ZoomFactorChangedEventHandler, take_pwstr,
};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_MENU, VK_SHIFT};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_TOP, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos,
};
use windows::core::{BOOL, HSTRING, Interface, PWSTR};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::platform::windows::WindowAttributesExtWindows;
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::{Icon, Window, WindowId};
use wry::{
    NewWindowResponse, PageLoadEvent, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows,
};

use crate::lists::ListCache;
use crate::loads::{Loads, Page};
use crate::{popup, scripts};

mod cdp;
mod native_blocker;
mod optimize;
use cdp::{Driven, PageDialog};
use native_blocker::{NativeBlocker, NativeEvent};
mod translator;

/// Événements postés dans la boucle winit.
pub enum UserEvent {
    Shell(ShellMsg),
    ShellGone,
    /// Le processus principal de WebView2 s'est arrêté : toutes les pages
    /// sont mortes ; le moteur s'arrête et le shell propose de le relancer.
    BrowserProcessExited,
    Filters { filters: Box<Filters>, rules: u32, generation: u64 },
    /// Fenêtre retenue à montrer (sa page arrive, ou le délai est passé).
    RevealWindow { id: TabId },
    /// Page finie de charger, puis moment de suspendre son onglet s'il est
    /// resté en arrière-plan.
    LoadFinished { id: TabId },
    SuspendIfHidden { id: TabId },
    /// Une page demande une nouvelle fenêtre : elle devient un onglet.
    OpenTab { opener: TabId, url: String, background: bool },
    /// La page a demandé sa fermeture (`window.close`).
    CloseTab { id: TabId },
    /// Redirection interne (nettoyage de paramètres de suivi, mise à niveau HTTPS ou repli HTTP).
    RedirectTab { id: TabId, url: String, original_http: Option<String> },
    /// Résultat d'un script (le rappel de wry doit pouvoir changer de thread).
    Eval { request: u64, result: String },
    /// Aperçu réduit prêt (JPEG en base64).
    TabPreview { id: TabId, jpeg: String },
    /// Lien magnet cliqué dans la page.
    Magnet { id: TabId, url: String },
    /// Des pages ont demandé de nouvelles fenêtres (`Shared::new_windows`).
    NewWindows,
    /// Une fenêtre popup se ferme (`window.close` de sa page).
    ClosePopupWindow { id: TabId },
    /// Le popup d'extension a demandé sa fermeture (`window.close`).
    CloseExtensionPopup,
    /// Taille voulue par le contenu du popup d'extension (pixels CSS).
    ExtensionPopupSize { width: u32, height: u32 },
    /// Page invisible des réglages d'extension chargée.
    SettingsPageLoaded,
    /// Relire le résultat de la page des réglages d'extension.
    SettingsPoll,
    /// Résultat lu (JSON d'une chaîne, ou `null` si pas encore prêt).
    SettingsResult(String),
    /// Bloqueur intégré au moteur (extension `declarativeNetRequest`).
    Native(NativeEvent),
    /// Réponse du serveur d'optimisation à une requête en attente (`None` :
    /// charger en direct).
    Optimized { ticket: u64, reply: Option<titanfox_optimize::Reply> },
    /// Dialogue d'une page pilotée, resté sans réponse de l'assistant : à
    /// montrer à l'utilisateur.
    ShowPageDialog { id: TabId },
}

/// Lecture ou écriture des réglages synchronisés d'une extension.
struct SettingsJob {
    folder: String,
    runtime_id: String,
    write: Option<String>,
}

/// Page vide déposée dans le dossier de chaque extension : ouverte
/// (invisible) pour lire et écrire `chrome.storage.sync` avec les droits de l'extension.
const SETTINGS_PAGE: &str = "titanfox-settings.html";
/// Délai maximal d'une lecture ou écriture de réglages d'extension.
const SETTINGS_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Étape du démarrage, notée si `TITANFOX_CHRONO` existe.
fn chrono(step: &str) {
    if let Some(line) = titanfox_ipc::chrono_line(step) {
        eprintln!("{line}");
    }
}

pub fn run() -> Result<(), String> {
    chrono("processus moteur");
    let config = Config::from_env()
        .map_err(|e| format!("{e}. Ce programme est lancé par titanfox, pas directement."))?;
    let (stream, outbox) =
        ipc::connect(config.port, &config.token).map_err(|e| format!("connexion au shell impossible : {e}"))?;

    chrono("connecté au shell");
    // Sans le runtime WebView2 (installé avec Windows 10 et 11, mais
    // désinstallable), le moteur ne peut rien faire : le shell l'affiche.
    let version = match wry::webview_version() {
        Ok(version) => version,
        Err(error) => {
            let reason = format!("le runtime WebView2 de Microsoft est introuvable ({error})");
            outbox.send(&EngineMsg::Failed { reason: reason.clone() });
            return Err(reason);
        },
    };

    chrono("WebView2 trouvé");
    let event_loop =
        EventLoop::<UserEvent>::with_user_event().build().map_err(|e| format!("boucle d'événements : {e}"))?;
    let proxy = event_loop.create_proxy();
    ipc::spawn_reader(stream, move |msg| {
        let event = match msg {
            Some(msg) => UserEvent::Shell(msg),
            None => UserEvent::ShellGone,
        };
        proxy.send_event(event).is_ok()
    })
    .map_err(|e| e.to_string())?;

    let mut app = App {
        start: Some((config, outbox, version)),
        proxy: event_loop.create_proxy(),
        engine: None,
        pending: Vec::new(),
        error: None,
    };
    chrono("boucle d'événements prête");
    event_loop.run_app(&mut app).map_err(|e| e.to_string())?;
    app.error.map_or(Ok(()), Err)
}

struct App {
    start: Option<(Config, Outbox, String)>,
    proxy: EventLoopProxy<UserEvent>,
    engine: Option<Engine>,
    /// Messages reçus avant que la fenêtre existe.
    pending: Vec<ShellMsg>,
    error: Option<String>,
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some((config, outbox, version)) = self.start.take() else { return };
        match Engine::new(event_loop, config, outbox, version, self.proxy.clone()) {
            Ok(mut engine) => {
                for msg in self.pending.drain(..) {
                    engine.handle_shell(msg);
                }
                self.engine = Some(engine);
            },
            Err(error) => {
                self.error = Some(error);
                event_loop.exit();
            },
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Shell(ShellMsg::Shutdown) | UserEvent::ShellGone => event_loop.exit(),
            UserEvent::BrowserProcessExited => {
                eprintln!("titanfox-webview : le processus principal de WebView2 s'est arrêté, arrêt du moteur");
                event_loop.exit();
            },
            // Les fenêtres popup se créent avec la boucle d'événements.
            UserEvent::NewWindows => {
                if let Some(engine) = self.engine.as_mut() {
                    engine.open_new_windows(event_loop);
                }
            },
            UserEvent::Shell(msg) => match self.engine.as_mut() {
                Some(engine) => engine.handle_shell(msg),
                None => self.pending.push(msg),
            },
            other => {
                if let Some(engine) = self.engine.as_mut() {
                    engine.handle_event(other);
                }
            },
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, window_id: WindowId, event: WindowEvent) {
        if let Some(engine) = self.engine.as_mut() {
            engine.handle_window_event(window_id, event);
        }
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        // Les WebView sont fermées avant la fenêtre qui les contient.
        if let Some(engine) = self.engine.as_mut() {
            engine.popup_windows.clear();
            engine.extension_popup = None;
            engine.translator = None;
            engine.side_panels.clear();
            engine.tabs.clear();
        }
    }
}

/// État lu par les rappels de WebView2.
struct Shared {
    outbox: Outbox,
    blocker: RefCell<Blocker>,
    network_capture: Cell<Option<TabId>>,
    /// Requêtes bloquées sur la page, par onglet.
    blocked: RefCell<HashMap<TabId, u32>>,
    /// Adresse de la page en cours de chargement, par onglet : jamais bloquée.
    documents: RefCell<HashMap<TabId, String>>,
    /// Chargements en cours : l'extension du bloqueur ne s'installe pas pendant.
    loads: RefCell<Loads>,
    /// Onglets ouverts par une page dont la première page n'a pas fini de
    /// charger : onglet d'origine et son adresse. Une redirection vers un
    /// domaine publicitaire y ferme l'onglet (fenêtres publicitaires).
    fresh_windows: RefCell<HashMap<TabId, (TabId, String)>>,
    /// Fenêtres acceptées mais pas encore montrées au shell (onglet
    /// d'origine) : le temps de voir où elles mènent vraiment.
    held_windows: RefCell<HashMap<TabId, TabId>>,
    /// Dernier geste dans la page de chaque onglet.
    clicks: RefCell<HashMap<TabId, (popup::Click, Instant)>>,
    popup_policy: RefCell<(PopupLevel, Vec<String>)>,
    /// Scripts des addons, à lancer au début de chaque document.
    addon_scripts: RefCell<Vec<String>>,
    /// Script du gestionnaire de mots de passe (vide : désactivé).
    password_script: RefCell<String>,
    /// Dernière navigation commencée, par onglet (identifiant de WebView2).
    navigations: RefCell<HashMap<TabId, u64>>,
    environment: RefCell<Option<ICoreWebView2Environment>>,
    /// Dernière mesure du temps processeur de chaque processus de rendu
    /// (100 ns, instant) : le pourcentage se calcule entre deux mesures.
    cpu_samples: RefCell<HashMap<u32, (u64, std::time::Instant)>>,
    /// Demandes d'autorisation en attente : arguments et report de WebView2.
    permissions: RefCell<HashMap<u64, (ICoreWebView2PermissionRequestedEventArgs, ICoreWebView2Deferral)>>,
    next_request: Cell<u64>,
    /// Fenêtres demandées par les pages, en attente de leur WebView.
    new_windows: RefCell<Vec<NewWindowRequest>>,
    /// Identifiants des onglets ouverts par le moteur.
    next_tab_id: Cell<TabId>,
    /// Dernière taille physique demandée par le shell (prioritaire sur `window.inner_size()`
    /// qui peut avoir un temps de retard après redimensionnement ou changement d'écran).
    content_size: Cell<Option<(u32, u32)>>,
    proxy: EventLoopProxy<UserEvent>,
    dark: Cell<bool>,
    /// Navigation privée en mémoire (InPrivate) : sans dossier jetable donné
    /// par le shell. Les extensions, dont le bloqueur intégré, n'y tournent pas.
    incognito: bool,
    privacy: RefCell<PrivacyConfig>,
    performance: RefCell<PerformanceConfig>,
    dark_mode: RefCell<DarkModeConfig>,
    /// URL `http://` d'origine d'un onglet mis à niveau en HTTPS (pour repli automatique en cas d'échec).
    https_upgraded: RefCell<HashMap<TabId, String>>,
    /// Hôtes ayant échoué en HTTPS durant cette session (évite une boucle de redirection).
    https_fallback_hosts: RefCell<HashSet<String>>,
    /// Bloqueur intégré au moteur demandé (voir `native_blocker`) ; actif :
    /// les WebView ne soumettent plus à `on_request` que leurs pages.
    native_wanted: bool,
    native_fast: Cell<bool>,
    /// Optimisation réseau (voir `optimize`).
    optimizing: optimize::Optimizing,
    /// Dialogue JavaScript ouvert dans chaque page pilotée (voir `cdp`).
    page_dialogs: RefCell<HashMap<TabId, PageDialog>>,
    /// Pages qui ne répondent plus.
    frozen: RefCell<HashSet<TabId>>,
    /// Page dont le shell affiche le dialogue.
    shown_dialog: Cell<Option<TabId>>,
}

impl Shared {
    fn send(&self, msg: &EngineMsg) {
        self.outbox.send(msg);
    }

    /// Nouvelle navigation : le compteur du bloqueur repart de zéro.
    fn navigation_started(&self, id: TabId, url: String) {
        self.loads.borrow_mut().started(Page::Tab(id), &url, Instant::now());
        self.documents.borrow_mut().insert(id, url);
        self.blocked.borrow_mut().insert(id, 0);
        self.send(&EngineMsg::BlockedCount { id, count: 0, host: None });
        self.send(&EngineMsg::LoadStateChanged { id, state: LoadState::Started });
    }

    /// Fenêtre refusée : comptée au bouclier de la page d'origine, et signalée.
    fn window_blocked(&self, opener: TabId, url: &str, known: bool) {
        let count = {
            let mut blocked = self.blocked.borrow_mut();
            let count = blocked.entry(opener).or_default();
            *count += 1;
            *count
        };
        let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned));
        self.send(&EngineMsg::BlockedCount { id: opener, count, host: Some(host.unwrap_or_else(|| "page vide".to_owned())) });
        self.send(&EngineMsg::WindowBlocked { id: opener, url: url.to_owned(), known });
    }

    /// Le bloqueur refuse-t-il cette ressource ?
    fn blocks(&self, url: &str, page: &str, kind: &str, method: &str) -> bool {
        let blocker = self.blocker.borrow();
        blocker.enabled() && !blocker.is_excepted(page) && blocker.should_block(url, page, kind, method)
    }

    /// Requête d'une page : bloquée si le bloqueur le demande.
    fn on_request(&self, id: TabId, core: &ICoreWebView2, args: &ICoreWebView2WebResourceRequestedEventArgs) {
        // SAFETY: appels COM sur des objets valides pendant le rappel.
        let (url, method, context) = unsafe {
            let Ok(request) = args.Request() else { return };
            let mut uri = PWSTR::null();
            let mut verb = PWSTR::null();
            let _ = request.Uri(&mut uri);
            let _ = request.Method(&mut verb);
            let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT::default();
            let _ = args.ResourceContext(&mut context);
            (take_pwstr(uri), take_pwstr(verb), context)
        };
        // WebView2 attend la réponse de ce rappel pour chaque requête de chaque
        // onglet, sur le fil du moteur : il doit rester très court. Rien à
        // décider pour ce qui ne passe pas par le réseau (data:, blob:…).
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return;
        }
        let raw_source = source(core);
        // Au démarrage à froid avant le commit de la page, `core.Source()` vaut encore
        // « about:blank » : on utilise l'URL de navigation en cours afin qu'adblock-rust
        // reconnaisse bien le domaine de première partie (ex. youtube.com) et ne bloque
        // pas ses propres scripts via des règles `$third-party`.
        let page = if raw_source.is_empty() || raw_source == "about:blank" {
            self.documents.borrow().get(&id).cloned().unwrap_or(raw_source.clone())
        } else {
            raw_source.clone()
        };
        let main_frame = context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT
            && (raw_source.is_empty()
                || raw_source == "about:blank"
                || self.documents.borrow().get(&id).is_some_and(|document| *document == url)
                || page == url);
        // Bloqueur intégré au moteur : Chromium juge lui-même les ressources et
        // les cadres ; restent ici les pages (sites bloqués) et l'onglet inspecté.
        let native = self.native_fast.get();
        if self.optimizing.enabled() {
            eprintln!("SONDE ctx={} native={native} main={main_frame} wants={:?} bloque={} source={raw_source} page={page} {url}", context.0, self.optimizes(&url, &method, context, main_frame), self.blocks(&url, &page, request_type(context), &method));
        }
        let optimized = self.optimizes(&url, &method, context, main_frame);
        if native && !main_frame && self.network_capture.get() != Some(id) {
            // Image à réduire : le bloqueur intégré ne verrait plus une
            // requête servie d'ici. S'il doit la bloquer, elle lui est laissée.
            if let Some(kind) = optimized
                && !self.blocks(&url, &page, request_type(context), &method)
            {
                self.optimize(kind, &url, core, args);
            }
            return;
        }
        // Site bloqué en entier (« Bloquer ce site », listes de sites
        // dangereux) : la page de TitanFox remplace la sienne.
        if main_frame && method.eq_ignore_ascii_case("GET") && self.blocker.borrow().should_block_document(&url) {
            if let Some(environment) = self.environment.borrow().as_ref() {
                let html = blocker::blocked_page_html(&url);
                // SAFETY: objets COM valides pendant le rappel ; le flux copie la page.
                unsafe {
                    let stream = windows::Win32::UI::Shell::SHCreateMemStream(Some(html.as_bytes()));
                    if let Ok(response) = environment.CreateWebResourceResponse(
                        stream.as_ref(),
                        200,
                        &HSTRING::from("OK"),
                        &HSTRING::from("Content-Type: text/html; charset=utf-8"),
                    ) {
                        let _ = args.SetResponse(&response);
                    }
                }
            }
            return;
        }
        let kind = request_type(context);
        // Seuls les interrupteurs utiles : pas de copie de tous les réglages
        // (listes de sites, éléments masqués) à chaque requête.
        let privacy = {
            let p = self.privacy.borrow();
            RequestPrivacy {
                send_gpc: p.send_gpc,
                send_dnt: p.send_dnt,
                strict_referrer: p.strict_referrer,
                block_third_party_cookies: p.block_third_party_cookies,
                block_third_party_scripts: p.block_third_party_scripts,
                block_beacons: p.block_beacons,
            }
        };
        // Tiers : calculé seulement si un réglage s'en sert.
        let third_party = !main_frame
            && (privacy.strict_referrer || privacy.block_third_party_cookies || privacy.block_third_party_scripts)
            && scripts::is_third_party(&url, &page);
        let blocked = !main_frame && {
            let blocker = self.blocker.borrow();
            let excepted = blocker.is_excepted(&page);
            let adblock_hit = !excepted && self.blocks(&url, &page, kind, &method);
            let beacon_hit = privacy.block_beacons
                && matches!(
                    context,
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT
                );
            let third_party_script_hit = privacy.block_third_party_scripts
                && !excepted
                && third_party
                && context == COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT;
            adblock_hit || beacon_hit || third_party_script_hit
        };
        if !blocked {
            // En-têtes de confidentialité (GPC, DNT, Referer strict, blocage cookies tiers).
            // SAFETY: objets COM valides pendant le rappel.
            unsafe {
                if let Ok(request) = args.Request()
                    && let Ok(headers) = request.Headers()
                {
                    if privacy.send_gpc {
                        let _ = headers.SetHeader(&HSTRING::from("Sec-GPC"), &HSTRING::from("1"));
                    }
                    if privacy.send_dnt {
                        let _ = headers.SetHeader(&HSTRING::from("DNT"), &HSTRING::from("1"));
                    }
                    if privacy.strict_referrer && third_party {
                        let mut referer = PWSTR::null();
                        if headers.GetHeader(&HSTRING::from("Referer"), &mut referer).is_ok() {
                            let raw = take_pwstr(referer);
                            if let Some(trimmed) = scripts::origin_only(&raw) {
                                let _ = headers.SetHeader(&HSTRING::from("Referer"), &HSTRING::from(trimmed.as_str()));
                            }
                        }
                    }
                    if privacy.block_third_party_cookies && third_party {
                        let _ = headers.RemoveHeader(&HSTRING::from("Cookie"));
                    }
                }
            }
        }
        if self.network_capture.get() == Some(id) {
            self.send(&EngineMsg::Request {
                id,
                url: url.clone(),
                method,
                kind: kind.to_owned(),
                main_frame,
                blocked,
            });
        }
        if !blocked {
            if let Some(kind) = optimized {
                self.optimize(kind, &url, core, args);
            }
            return;
        }
        if let Some(environment) = self.environment.borrow().as_ref() {
            // SAFETY: idem ; la réponse vide remplace la ressource bloquée.
            unsafe {
                if let Ok(response) = environment.CreateWebResourceResponse(
                    None::<&IStream>,
                    403,
                    &HSTRING::from("Blocked"),
                    &HSTRING::new(),
                ) {
                    let _ = args.SetResponse(&response);
                }
            }
        }
        // Déjà compté par l'extension du bloqueur intégré.
        if native {
            return;
        }
        let count = {
            let mut blocked = self.blocked.borrow_mut();
            let count = blocked.entry(id).or_default();
            *count += 1;
            *count
        };
        let host = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_owned));
        self.send(&EngineMsg::BlockedCount { id, count, host });
    }
}

/// Processus de rendu et onglets qu'ils servent (cadres principaux).
fn renderer_tabs(
    infos: &ICoreWebView2ProcessExtendedInfoCollection,
    frames: &HashMap<u32, TabId>,
) -> Vec<(u32, Vec<TabId>)> {
    let mut processes = Vec::new();
    // SAFETY: lectures COM pendant le rappel de `GetProcessExtendedInfos`.
    unsafe {
        let mut count = 0u32;
        if infos.Count(&mut count).is_err() {
            return processes;
        }
        for index in 0..count {
            let Ok(info) = infos.GetValueAtIndex(index) else { continue };
            let Ok(process) = info.ProcessInfo() else { continue };
            let mut kind = COREWEBVIEW2_PROCESS_KIND::default();
            let mut pid = 0i32;
            if process.Kind(&mut kind).is_err() || kind != COREWEBVIEW2_PROCESS_KIND_RENDERER || process.ProcessId(&mut pid).is_err() {
                continue;
            }
            let mut tabs = Vec::new();
            // La collection doit vivre autant que son itérateur : WebView2 ne
            // la retient pas, et la lire ensuite arrête tout le moteur.
            let associated = info.AssociatedFrameInfos();
            if let Ok(iterator) = associated.as_ref().map_err(Clone::clone).and_then(|frames| frames.GetIterator()) {
                let mut has = BOOL::default();
                let _ = iterator.HasCurrent(&mut has);
                while has.as_bool() {
                    if let Ok(frame) = iterator.GetCurrent().and_then(|frame| frame.cast::<ICoreWebView2FrameInfo2>()) {
                        let mut frame_kind = COREWEBVIEW2_FRAME_KIND::default();
                        let mut frame_id = 0u32;
                        if frame.FrameKind(&mut frame_kind).is_ok()
                            && frame_kind == COREWEBVIEW2_FRAME_KIND_MAIN_FRAME
                            && frame.FrameId(&mut frame_id).is_ok()
                            && let Some(&tab) = frames.get(&frame_id)
                        {
                            tabs.push(tab);
                        }
                    }
                    if iterator.MoveNext(&mut has).is_err() {
                        break;
                    }
                }
            }
            drop(associated);
            if !tabs.is_empty() {
                processes.push((pid as u32, tabs));
            }
        }
    }
    processes
}

/// Mémoire privée et part du processeur de chaque processus, rapportées à ses onglets.
fn tab_stats(processes: &[(u32, Vec<TabId>)], samples: &mut HashMap<u32, (u64, std::time::Instant)>) -> Vec<TabStat> {
    use windows::Win32::Foundation::{CloseHandle, FILETIME};
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows::Win32::System::Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};

    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let now = std::time::Instant::now();
    let mut stats = Vec::new();
    for (pid, tabs) in processes {
        // SAFETY: poignée ouverte puis refermée ici ; structures de la taille annoncée.
        let (memory_kb, cpu_time) = unsafe {
            let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *pid) else { continue };
            let mut counters = PROCESS_MEMORY_COUNTERS_EX {
                cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
                ..Default::default()
            };
            let memory = if K32GetProcessMemoryInfo(
                handle,
                (&mut counters as *mut PROCESS_MEMORY_COUNTERS_EX).cast::<PROCESS_MEMORY_COUNTERS>(),
                counters.cb,
            )
            .as_bool()
            {
                counters.PrivateUsage as u64 / 1024
            } else {
                0
            };
            let (mut created, mut exited, mut kernel, mut user) =
                (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
            let time = GetProcessTimes(handle, &mut created, &mut exited, &mut kernel, &mut user)
                .ok()
                .map(|()| filetime(kernel) + filetime(user));
            let _ = CloseHandle(handle);
            (memory, time)
        };
        let cpu_percent = match (cpu_time, samples.get(pid)) {
            (Some(time), Some(&(previous, at))) if time >= previous => {
                let elapsed = now.duration_since(at).as_secs_f64();
                if elapsed > 0.05 { ((time - previous) as f64 / 1e7 / elapsed / cores * 100.0) as f32 } else { 0.0 }
            },
            _ => 0.0,
        };
        if let Some(time) = cpu_time {
            samples.insert(*pid, (time, now));
        }
        for &id in tabs {
            stats.push(TabStat { id, memory_kb, cpu_percent: cpu_percent.clamp(0.0, 100.0), shared_with: tabs.len() as u32 - 1 });
        }
    }
    // Processus disparus : leurs mesures ne servent plus.
    samples.retain(|pid, _| processes.iter().any(|(p, _)| p == pid));
    stats
}

/// Durée d'un `FILETIME`, en unités de 100 ns.
fn filetime(time: windows::Win32::Foundation::FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// Aperçu de page réduit pour la carte au survol des onglets : 360 px de
/// large, le haut de la page au format 16:10, JPEG en base64 (quelques Ko).
fn preview_jpeg(png: &[u8]) -> Option<String> {
    use base64::Engine as _;
    let image = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?;
    if image.width() == 0 || image.height() == 0 {
        return None;
    }
    let width = 360u32;
    let height = (u64::from(image.height()) * u64::from(width) / u64::from(image.width())).max(1) as u32;
    let small = image.resize_exact(width, height, image::imageops::FilterType::Triangle);
    let cropped = small.crop_imm(0, 0, width, height.min(width * 10 / 16)).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 72).encode_image(&cropped).ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(out))
}

/// Réglages de confidentialité lus à chaque requête (voir `Shared::on_request`).
#[derive(Clone, Copy)]
struct RequestPrivacy {
    send_gpc: bool,
    send_dnt: bool,
    strict_referrer: bool,
    block_third_party_cookies: bool,
    block_third_party_scripts: bool,
    block_beacons: bool,
}

/// Type de ressource au sens des listes de filtres.
fn request_type(context: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    match context {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_TEXT_TRACK => "media",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_EVENT_SOURCE => "xmlhttprequest",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_CSP_VIOLATION_REPORT => "csp_report",
        _ => "other",
    }
}

/// Adresse de la page affichée.
/// Ajoute « Ouvrir le lien à côté » au menu contextuel d'un lien du Web.
fn add_beside_item(shared: &Rc<Shared>, id: TabId, args: &ICoreWebView2ContextMenuRequestedEventArgs) -> windows::core::Result<()> {
    // SAFETY: appels COM pendant le rappel du menu, sur des objets vivants.
    unsafe {
        let target = args.ContextMenuTarget()?;
        let mut has_link = BOOL::default();
        target.HasLinkUri(&mut has_link)?;
        if !has_link.as_bool() {
            return Ok(());
        }
        let mut uri = PWSTR::null();
        target.LinkUri(&mut uri)?;
        let url = take_pwstr(uri);
        if !url.starts_with("https://") && !url.starts_with("http://") {
            return Ok(());
        }
        let Some(environment) = shared.environment.borrow().clone() else { return Ok(()) };
        let item = environment.cast::<ICoreWebView2Environment9>()?.CreateContextMenuItem(
            &HSTRING::from("Ouvrir le lien à côté"),
            None,
            COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_COMMAND,
        )?;
        let shared = shared.clone();
        let mut token = 0;
        item.add_CustomItemSelected(
            &CustomItemSelectedEventHandler::create(Box::new(move |_, _| {
                shared.send(&EngineMsg::OpenBeside { id, url: url.clone() });
                Ok(())
            })),
            &mut token,
        )?;
        let items = args.MenuItems()?;
        let mut count = 0;
        items.Count(&mut count)?;
        items.InsertValueAtIndex(count.min(1), &item)
    }
}

fn source(core: &ICoreWebView2) -> String {
    let mut uri = PWSTR::null();
    // SAFETY: `uri` reçoit une chaîne allouée par WebView2, libérée par `take_pwstr`.
    unsafe {
        let _ = core.Source(&mut uri);
        take_pwstr(uri)
    }
}

/// Ouvre les liens en nouvel onglet au clic molette ou Ctrl+clic (y compris
/// dans le Shadow DOM : YouTube, Chrome Web Store…).
/// Popup d'extension : comme Chrome, il prend la taille de son contenu
/// (Bitwarden : 380 × 600). La page la signale dès qu'elle change.
const POPUP_SIZE_SCRIPT: &str = r#"(() => {
  if (window.top !== window || window.__tfPopupSize) return;
  window.__tfPopupSize = true;
  let last = '';
  const report = () => {
    const root = document.documentElement, body = document.body;
    if (!root || !body) return;
    const width = Math.ceil(Math.max(root.scrollWidth, body.scrollWidth, body.getBoundingClientRect().width));
    const height = Math.ceil(Math.max(root.scrollHeight, body.scrollHeight, body.getBoundingClientRect().height));
    const size = width + ',' + height;
    if (size === last || !width || !height) return;
    last = size;
    try { window.chrome.webview.postMessage('__tf_popup_size:' + size); } catch (_) {}
  };
  const start = () => {
    report();
    try { new ResizeObserver(report).observe(document.documentElement); } catch (_) {}
    if (document.body) { try { new ResizeObserver(report).observe(document.body); } catch (_) {} }
  };
  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', start); else start();
  addEventListener('load', report);
})();"#;

const LINK_NEW_TAB_SCRIPT: &str = r#"(() => {
  if (window.__titanfoxLinks) return;
  window.__titanfoxLinks = true;
  function findLink(event) {
    const path = event.composedPath ? event.composedPath() : [];
    for (const node of path) {
      if (node && node.tagName === 'A' && typeof node.href === 'string' && node.href) return node;
    }
    let el = event.target;
    while (el && el.nodeType === 1) {
      if (el.tagName === 'A' && typeof el.href === 'string' && el.href) return el;
      el = el.parentElement;
    }
    return null;
  }
  function openInNewTab(event) {
    const link = findLink(event);
    if (!link || !/^https?:/i.test(link.href)) return false;
    event.preventDefault();
    event.stopPropagation();
    if (window.ipc && typeof window.ipc.postMessage === 'function') {
      window.ipc.postMessage('__tf_open_tab:' + link.href);
      return true;
    }
    return false;
  }
  document.addEventListener('mousedown', (e) => {
    if (e.button === 1 && findLink(e)) e.preventDefault();
  }, true);
  document.addEventListener('auxclick', (e) => {
    if (e.button === 1 && !e.defaultPrevented) openInNewTab(e);
  }, true);
  document.addEventListener('click', (e) => {
    if (e.button === 0 && (e.ctrlKey || e.metaKey) && !e.shiftKey && !e.altKey && !e.defaultPrevented) {
      openInNewTab(e);
    }
  }, true);
  // WebView2 n'implémente pas `chrome.tabs.create` : pont pour les extensions
  // (ex. Bitwarden : webauthn-fallback-connector, SSO, liens d'aide/réglages).
  if (location.protocol === 'chrome-extension:' && window.ipc && typeof window.ipc.postMessage === 'function') {
    window.chrome = window.chrome || {};
    const origTabs = window.chrome.tabs;
    const origCreate = origTabs && typeof origTabs.create === 'function' ? origTabs.create.bind(origTabs) : null;
    function openViaHost(props, cb) {
      const url = props && typeof props.url === 'string' ? props.url : '';
      if (url && /^(https?|chrome-extension):/i.test(url)) {
        const prefix = props.active === false ? '__tf_open_tab:' : '__tf_open_tab_fg:';
        window.ipc.postMessage(prefix + url);
      }
      const fakeTab = { id: Date.now() % 1000000, url, active: props?.active !== false };
      if (typeof cb === 'function') cb(fakeTab);
      return Promise.resolve(fakeTab);
    }
    try {
      if (!origCreate) {
        window.chrome.tabs = Object.assign({}, origTabs || {}, { create: openViaHost });
      } else {
        window.chrome.tabs.create = function(props, cb) {
          try {
            const res = origCreate(props, (tab) => {
              if (!tab || (window.chrome.runtime && window.chrome.runtime.lastError)) {
                openViaHost(props, cb);
              } else if (typeof cb === 'function') {
                cb(tab);
              }
            });
            if (res && typeof res.catch === 'function') {
              return res.catch(() => openViaHost(props, cb));
            }
            return res;
          } catch (_) {
            return openViaHost(props, cb);
          }
        };
      }
    } catch (_) {}
  }
})();"#;

/// Réglages et rappels communs à tous les onglets, ouverts par le shell ou
/// par une page.
fn tab_builder<'a>(builder: WebViewBuilder<'a>, shared: &Rc<Shared>, id: TabId) -> WebViewBuilder<'a> {
    let (title_shared, nav_shared, load_shared, ipc_shared) =
        (shared.clone(), shared.clone(), shared.clone(), shared.clone());
    let magnet_proxy = shared.proxy.clone();
    let ipc_proxy = shared.proxy.clone();
    let nav_proxy = shared.proxy.clone();
    let theme = if shared.dark.get() { wry::Theme::Dark } else { wry::Theme::Light };
    // Compteur du bouclier avec le bloqueur intégré au moteur (voir `native_blocker`).
    let builder = if shared.native_wanted {
        builder.with_initialization_script(titanfox_pages::dnr::PAGE_COUNTER_SCRIPT)
    } else {
        builder
    };
    builder
        .with_devtools(true)
        .with_incognito(shared.incognito)
        // Ctrl+molette zoome la page ; le shell suit (ZoomFactorChanged).
        // Ctrl+plus et Ctrl+moins passent par les raccourcis du shell.
        .with_hotkeys_zoom(true)
        .with_initialization_script(popup::CLICK_SCRIPT)
        .with_initialization_script(LINK_NEW_TAB_SCRIPT)
        .with_ipc_handler(move |request| {
            let body = request.body();
            if let Some(message) = body.strip_prefix(titanfox_ipc::ADDON_MESSAGE_PREFIX) {
                ipc_shared.send(&EngineMsg::AddonMessage { id, body: message.to_owned() });
            } else if let Some(message) = body.strip_prefix(titanfox_translate::PAGE_PREFIX) {
                ipc_shared.send(&EngineMsg::TranslateMessage { id, body: message.to_owned() });
            } else if let Some(message) = body.strip_prefix(titanfox_pages::passwords::MESSAGE_PREFIX) {
                // Adresse donnée par WebView2 avec le message, pas par la page.
                if message.len() <= titanfox_pages::passwords::MAX_MESSAGE && !ipc_shared.password_script.borrow().is_empty() {
                    ipc_shared.send(&EngineMsg::PasswordMessage { id, source: request.uri().to_string(), body: message.into() });
                }
            } else if let Some(click) = body.strip_prefix(popup::CLICK_MESSAGE) {
                ipc_shared.clicks.borrow_mut().insert(id, (popup::parse_click(click), Instant::now()));
            } else if let Some(url) = body.strip_prefix("__tf_open_tab:") {
                let _ = ipc_proxy.send_event(UserEvent::OpenTab { opener: id, url: url.to_owned(), background: true });
            } else if let Some(url) = body.strip_prefix("__tf_open_tab_fg:") {
                let _ = ipc_proxy.send_event(UserEvent::OpenTab { opener: id, url: url.to_owned(), background: false });
            } else if let Some(hex) = body.strip_prefix("__tf_theme_color:") {
                let color = (!hex.is_empty()).then(|| u32::from_str_radix(hex, 16).ok()).flatten();
                ipc_shared.send(&EngineMsg::ThemeColor { id, color });
            } else if let Some(hex) = body.strip_prefix("__tf_pwa_color:") {
                let color = (!hex.is_empty()).then(|| u32::from_str_radix(hex, 16).ok()).flatten();
                ipc_shared.send(&EngineMsg::PwaThemeColor { id, color });
            } else if let Some(selector) = body.strip_prefix("__tf_pick:") {
                ipc_shared.send(&EngineMsg::ElementPicked { id, selector: selector.to_owned() });
            } else if let Some(hosts) = body.strip_prefix(titanfox_pages::dnr::BLOCKED_MESSAGE_PREFIX) {
                ipc_shared.count_native_blocked(id, hosts);
            } else if let Some(rest) = body.strip_prefix(titanfox_pages::scripts::PAGE_STATE_PREFIX) {
                if let Some((scroll_x, scroll_y, form_dirty)) = titanfox_pages::scripts::parse_page_state(rest) {
                    ipc_shared.send(&EngineMsg::PageState { id, scroll_x, scroll_y, form_dirty });
                }
            } else if let Some(rest) = body.strip_prefix("__tf_dark_report:") {
                let mut parts = rest.split('|');
                if let (Some(host), Some(dark_s), Some(applied_s), Some(af_s)) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                {
                    ipc_shared.send(&EngineMsg::DarkModeReport {
                        id,
                        host: host.to_owned(),
                        page_is_dark: dark_s == "1",
                        applied: applied_s == "1",
                        anti_flash_triggered: af_s == "1",
                    });
                }
            } else if let Some(message) = body.strip_prefix(titanfox_pages::reader::MESSAGE_PREFIX) {
                ipc_shared.send(&EngineMsg::ReaderMessage { id, body: message.to_owned() });
            }
        })
        .with_document_title_changed_handler(move |title| {
            title_shared.send(&EngineMsg::TitleChanged { id, title: Some(title) })
        })
        .with_navigation_handler(move |url| {
            // Les liens magnet vont au gestionnaire de téléchargements.
            if url.to_ascii_lowercase().starts_with("magnet:") {
                let _ = magnet_proxy.send_event(UserEvent::Magnet { id, url });
                return false;
            }
            // Fenêtre ouverte par une page, redirigée vers un domaine
            // publicitaire avant d'avoir fini de charger : fermée.
            let fresh = nav_shared.fresh_windows.borrow().get(&id).cloned();
            if let Some((opener, opener_page)) = fresh
                && nav_shared.blocker.borrow().should_block_popup(&url, &opener_page)
            {
                nav_shared.fresh_windows.borrow_mut().remove(&id);
                nav_shared.window_blocked(opener, &url, true);
                let _ = nav_shared.proxy.send_event(UserEvent::CloseTab { id });
                return false;
            }
            let privacy = nav_shared.privacy.borrow().clone();
            let mut target = url.clone();
            let mut changed = false;
            let mut original_http: Option<String> = None;
            if privacy.strip_tracking_params
                && let Some(cleaned) = scripts::strip_tracking_params(&target)
                && cleaned != target
            {
                target = cleaned;
                changed = true;
            }
            if privacy.upgrade_https
                && let Some(upgraded) = scripts::upgrade_to_https(&target)
            {
                let host = url::Url::parse(&target)
                    .ok()
                    .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()));
                let skip = host.as_deref().is_some_and(|h| nav_shared.https_fallback_hosts.borrow().contains(h));
                if !skip {
                    original_http = Some(target.clone());
                    target = upgraded;
                    changed = true;
                }
            }
            if changed {
                let _ = nav_proxy.send_event(UserEvent::RedirectTab { id, url: target, original_http });
                return false;
            }
            nav_shared.navigation_started(id, url);
            true
        })
        .with_on_page_load_handler(move |event, url| {
            let state = match event {
                PageLoadEvent::Started => {
                    load_shared.loads.borrow_mut().answered(Page::Tab(id));
                    // Fenêtre retenue : sa vraie page arrive, elle peut se
                    // montrer. Vide, elle attend encore : la page d'origine
                    // peut y charger une publicité juste après.
                    if !url.starts_with("about:") && load_shared.held_windows.borrow().contains_key(&id) {
                        let _ = load_shared.proxy.send_event(UserEvent::RevealWindow { id });
                    }
                    LoadState::HeadParsed
                },
                // Voir `add_NavigationCompleted` : une navigation annulée par
                // la suivante ne termine rien.
                PageLoadEvent::Finished => return,
            };
            load_shared.send(&EngineMsg::LoadStateChanged { id, state });
        })
        // Sans gestionnaire, wry refuse les nouvelles fenêtres ; `watch_new_windows`
        // (inscrit après lui) reprend la main sur sa réponse.
        .with_theme(theme)
        .with_browser_accelerator_keys(true)
        .with_default_context_menus(true)
}

/// Fenêtre demandée par une page (`window.open`, lien `target=_blank`), en
/// attente : WebView2 patiente (report) le temps que le moteur crée, dans sa
/// boucle d'événements, la WebView qui l'accueille.
struct NewWindowRequest {
    /// Onglet de la page qui l'a demandée : un nouvel onglet se place à côté.
    opener: TabId,
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: ICoreWebView2Deferral,
    /// Environnement de la page d'origine : WebView2 exige le même.
    environment: ICoreWebView2Environment,
    /// Adresse demandée (vide pour `window.open('')`).
    uri: String,
    /// Taille et position demandées, en pixels CSS.
    size: Option<popup::Size>,
    position: Option<popup::Position>,
    /// Suit un geste de l'utilisateur (d'après WebView2).
    user_initiated: bool,
    /// Adresse du cadre qui la demande, s'il est connu.
    frame: Option<String>,
    received: Instant,
}

impl NewWindowRequest {
    /// Remet la WebView `core` à WebView2 : elle devient la fenêtre demandée,
    /// liée à la page d'origine (`window.opener`, `postMessage`), et WebView2
    /// y charge l'adresse.
    fn accept(&self, core: &ICoreWebView2) -> Result<(), String> {
        // SAFETY: arguments et report reçus de WebView2, vivants jusqu'à `Complete`.
        unsafe {
            self.args.SetNewWindow(core).map_err(|error| format!("SetNewWindow : {error}"))?;
            let _ = self.args.SetHandled(true);
            let _ = self.deferral.Complete();
        }
        Ok(())
    }

    /// Refuse la fenêtre : l'adresse est affichée autrement (popup d'extension).
    fn decline(&self) {
        // SAFETY: arguments et report reçus de WebView2, vivants jusqu'à `Complete`.
        unsafe {
            let _ = self.args.SetHandled(true);
            let _ = self.deferral.Complete();
        }
    }

    /// Repli : la fenêtre popup de WebView2 elle-même, qui garde elle aussi
    /// le lien avec la page d'origine.
    fn fall_back(&self) {
        // SAFETY: idem.
        unsafe {
            let _ = self.args.SetHandled(false);
            let _ = self.deferral.Complete();
        }
    }
}

/// Suit les fenêtres demandées par la page de `core` (`window.open`, liens
/// `target=_blank`). La réponse attend (report) : la WebView qui les accueille
/// est créée dans la boucle du moteur, hors de ce rappel, puis remise à
/// WebView2 pour que la page garde son lien avec elle (`window.opener`,
/// `postMessage`), indispensable aux connexions « Se connecter avec Google »
/// et aux autres fenêtres OAuth. `opener` : l'onglet à côté duquel ouvrir.
/// Attente du message de `popup::CLICK_SCRIPT` avant de juger une fenêtre.
const CLICK_DELAY: Duration = Duration::from_millis(40);
/// Un geste plus ancien n'explique pas une fenêtre.
const CLICK_MAX_AGE: Duration = Duration::from_secs(2);
/// Une fenêtre retenue se montre au plus tard après ce délai.
const HOLD_MAX: Duration = Duration::from_millis(1200);
/// Une page finie de charger en arrière-plan est suspendue après ce délai.
const SUSPEND_AFTER_LOAD: Duration = Duration::from_secs(2);

fn watch_new_windows(shared: &Rc<Shared>, opener: TabId, core: &ICoreWebView2) -> windows::core::Result<()> {
    let shared = shared.clone();
    let mut token = Default::default();
    // SAFETY: inscription COM sur une WebView vivante ; le rappel est appelé
    // sur ce thread tant qu'elle existe.
    unsafe {
        core.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |sender, args| {
                let Some(args) = args else { return Ok(()) };
                let environment = sender
                    .and_then(|core| core.cast::<ICoreWebView2_2>().ok())
                    .and_then(|core| core.Environment().ok());
                let Some(environment) = environment else {
                    // Sans environnement, pas de WebView à remettre : WebView2
                    // ouvre sa propre fenêtre.
                    args.SetHandled(false)?;
                    return Ok(());
                };
                let mut uri = PWSTR::null();
                let _ = args.Uri(&mut uri);
                let (size, position) = window_features(&args);
                let mut user_initiated = BOOL::default();
                let _ = args.IsUserInitiated(&mut user_initiated);
                let frame = args
                    .cast::<ICoreWebView2NewWindowRequestedEventArgs3>()
                    .and_then(|args| args.OriginalSourceFrameInfo())
                    .and_then(|frame| {
                        let mut source = PWSTR::null();
                        frame.Source(&mut source).map(|()| take_pwstr(source))
                    })
                    .ok();
                let deferral = args.GetDeferral()?;
                shared.new_windows.borrow_mut().push(NewWindowRequest {
                    opener,
                    args,
                    deferral,
                    environment,
                    uri: take_pwstr(uri),
                    size,
                    position,
                    user_initiated: user_initiated.as_bool(),
                    frame,
                    received: Instant::now(),
                });
                // Le message du script (ce qui a été touché) peut arriver juste après.
                let proxy = shared.proxy.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(CLICK_DELAY);
                    let _ = proxy.send_event(UserEvent::NewWindows);
                });
                Ok(())
            })),
            &mut token,
        )
    }
}

/// Cause d'un arrêt de processus de WebView2, en clair.
fn process_failure_reason(args: &ICoreWebView2ProcessFailedEventArgs) -> &'static str {
    let mut reason = COREWEBVIEW2_PROCESS_FAILED_REASON_UNEXPECTED;
    // SAFETY: lecture COM pendant le rappel (interface plus récente, facultative).
    unsafe {
        if let Ok(args) = args.cast::<ICoreWebView2ProcessFailedEventArgs2>() {
            let _ = args.Reason(&mut reason);
        }
    }
    match reason {
        COREWEBVIEW2_PROCESS_FAILED_REASON_OUT_OF_MEMORY => "mémoire insuffisante",
        COREWEBVIEW2_PROCESS_FAILED_REASON_CRASHED => "plantage",
        COREWEBVIEW2_PROCESS_FAILED_REASON_TERMINATED => "arrêté par le système",
        COREWEBVIEW2_PROCESS_FAILED_REASON_UNRESPONSIVE => "ne répondait plus",
        COREWEBVIEW2_PROCESS_FAILED_REASON_LAUNCH_FAILED => "lancement impossible",
        COREWEBVIEW2_PROCESS_FAILED_REASON_PROFILE_DELETED => "profil supprimé",
        _ => "cause inconnue",
    }
}

/// Taille et position demandées par `window.open(…, …, "width=…,left=…")`.
fn window_features(args: &ICoreWebView2NewWindowRequestedEventArgs) -> (Option<popup::Size>, Option<popup::Position>) {
    // SAFETY: lectures COM pendant le rappel.
    unsafe {
        let Ok(features) = args.WindowFeatures() else { return (None, None) };
        let (mut has_size, mut has_position) = (BOOL::default(), BOOL::default());
        let _ = features.HasSize(&mut has_size);
        let _ = features.HasPosition(&mut has_position);
        let size = has_size.as_bool().then(|| {
            let (mut width, mut height) = (0, 0);
            let _ = features.Width(&mut width);
            let _ = features.Height(&mut height);
            (width, height)
        });
        let position = has_position.as_bool().then(|| {
            let (mut left, mut top) = (0u32, 0u32);
            let _ = features.Left(&mut left);
            let _ = features.Top(&mut top);
            (left as i32, top as i32)
        });
        (size, position)
    }
}

/// Fenêtre popup ouverte par une page (connexion OAuth, paiement…).
struct PopupWindow {
    /// Gardée en vie avec la popup, fermée avant la fenêtre qui la contient
    /// (ordre des champs).
    _webview: WebView,
    window: Rc<Window>,
    /// Onglet de la page qui l'a ouverte.
    opener: TabId,
}

/// Poignée Win32 d'une fenêtre winit.
fn window_hwnd(window: &Window) -> Option<isize> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// Icône de TitanFox pour les fenêtres popup.
fn window_icon() -> Option<Icon> {
    let image = image::load_from_memory_with_format(
        include_bytes!("../../shell/assets/titanfox-256.png"),
        image::ImageFormat::Png,
    )
    .ok()?
    .into_rgba8();
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).ok()
}

/// Nom d'une autorisation dans le protocole.
fn permission_name(kind: COREWEBVIEW2_PERMISSION_KIND) -> &'static str {
    match kind {
        COREWEBVIEW2_PERMISSION_KIND_CAMERA => "camera",
        COREWEBVIEW2_PERMISSION_KIND_MICROPHONE => "microphone",
        COREWEBVIEW2_PERMISSION_KIND_GEOLOCATION => "geolocation",
        COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS => "notifications",
        COREWEBVIEW2_PERMISSION_KIND_CLIPBOARD_READ => "clipboard",
        COREWEBVIEW2_PERMISSION_KIND_MIDI_SYSTEM_EXCLUSIVE_MESSAGES => "midi",
        COREWEBVIEW2_PERMISSION_KIND_OTHER_SENSORS => "sensors",
        COREWEBVIEW2_PERMISSION_KIND_MULTIPLE_AUTOMATIC_DOWNLOADS => "downloads",
        COREWEBVIEW2_PERMISSION_KIND_AUTOPLAY => "autoplay",
        COREWEBVIEW2_PERMISSION_KIND_WINDOW_MANAGEMENT => "window_management",
        COREWEBVIEW2_PERMISSION_KIND_LOCAL_FONTS => "local_fonts",
        COREWEBVIEW2_PERMISSION_KIND_FILE_READ_WRITE => "file_access",
        _ => "other",
    }
}

/// En-tête `Cookie` à partir des cookies d'une adresse.
fn cookie_header(list: &ICoreWebView2CookieList) -> String {
    let mut parts = Vec::new();
    // SAFETY: lecture d'une liste COM valide pendant le rappel.
    unsafe {
        let mut count = 0u32;
        if list.Count(&mut count).is_err() {
            return String::new();
        }
        for index in 0..count {
            let Ok(cookie) = list.GetValueAtIndex(index) else { continue };
            let (mut name, mut value) = (PWSTR::null(), PWSTR::null());
            if cookie.Name(&mut name).is_ok() && cookie.Value(&mut value).is_ok() {
                parts.push(format!("{}={}", take_pwstr(name), take_pwstr(value)));
            }
        }
    }
    parts.join("; ")
}

/// Lit les cookies de l'adresse `url` et les remet à `done`.
fn read_cookies(core: &ICoreWebView2, url: &str, done: impl Fn(Result<Vec<Cookie>, String>) + 'static) -> Result<(), String> {
    let handler = GetCookiesCompletedHandler::create(Box::new(move |result, list| {
        done(match (result, list) {
            (Ok(()), Some(list)) => Ok(cookies(&list)),
            (Err(error), _) => Err(format!("cookies illisibles : {error}")),
            (Ok(()), None) => Err("cookies illisibles".into()),
        });
        Ok(())
    }));
    // SAFETY: appels COM sur une WebView vivante, depuis son fil.
    let started = unsafe {
        core.cast::<ICoreWebView2_2>()
            .and_then(|core2| core2.CookieManager())
            .and_then(|manager| manager.GetCookies(&HSTRING::from(url), &handler))
    };
    started.map_err(|error| format!("cookies illisibles : {error}"))
}

/// Cookies d'une liste de WebView2.
fn cookies(list: &ICoreWebView2CookieList) -> Vec<Cookie> {
    let mut count = 0u32;
    // SAFETY: lecture d'une liste COM valide pendant le rappel ; chaque texte
    // reçu est libéré par `take_pwstr`.
    unsafe {
        let _ = list.Count(&mut count);
        (0..count)
            .filter_map(|index| {
                let cookie = list.GetValueAtIndex(index).ok()?;
                let (mut name, mut value) = (PWSTR::null(), PWSTR::null());
                let (mut domain, mut path) = (PWSTR::null(), PWSTR::null());
                let (mut secure, mut http_only, mut session) = (BOOL::default(), BOOL::default(), BOOL::default());
                let mut expires = 0f64;
                cookie.Name(&mut name).ok()?;
                let name = take_pwstr(name);
                cookie.Value(&mut value).ok()?;
                let value = take_pwstr(value).into();
                cookie.Domain(&mut domain).ok()?;
                let domain = take_pwstr(domain);
                cookie.Path(&mut path).ok()?;
                let path = take_pwstr(path);
                let _ = cookie.IsSecure(&mut secure);
                let _ = cookie.IsHttpOnly(&mut http_only);
                let _ = cookie.IsSession(&mut session);
                let _ = cookie.Expires(&mut expires);
                let expires = (!session.as_bool() && expires > 0.).then_some(expires as i64);
                Some(Cookie { name, value, domain, path, secure: secure.as_bool(), http_only: http_only.as_bool(), expires })
            })
            .collect()
    }
}

/// Titre du document affiché.
fn document_title(core: &ICoreWebView2) -> String {
    let mut title = PWSTR::null();
    // SAFETY: idem.
    unsafe {
        let _ = core.DocumentTitle(&mut title);
        take_pwstr(title)
    }
}

/// Contenu complet d'un flux COM.
fn read_stream(stream: &IStream) -> windows::core::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer = vec![0u8; 64 * 1024];
    // SAFETY: lecture dans un tampon dont la taille est passée au flux.
    unsafe {
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        loop {
            let mut read = 0u32;
            stream.Read(buffer.as_mut_ptr().cast(), buffer.len() as u32, Some(&mut read)).ok()?;
            if read == 0 {
                break;
            }
            out.extend_from_slice(&buffer[..read as usize]);
        }
    }
    Ok(out)
}

/// Icône du site ramenée à 32×32 au plus, en PNG base64.
fn favicon_png(bytes: &[u8]) -> Option<String> {
    let image = image::load_from_memory_with_format(bytes, image::ImageFormat::Png).ok()?;
    let image = if image.width() > 32 || image.height() > 32 {
        image.resize(32, 32, image::imageops::FilterType::Triangle)
    } else {
        image
    };
    let mut out = std::io::Cursor::new(Vec::new());
    image.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
}

/// Options de lancement de WebView2 : elles sont fixées à la création de
/// l'environnement, donc au premier onglet.
/// `devtools_port` : serveur de débogage de Chromium sur ce PC, pour les
/// outils qui s'y branchent (chrome-devtools-mcp, Playwright, chrome://inspect).
fn browser_args(gpu: &str, smooth_scrolling: bool, engine_flags: &str, devtools_port: Option<u16>) -> String {
    // Options par défaut de wry (voir `with_additional_browser_args`).
    let flags: Vec<&str> = engine_flags.split(',').map(str::trim).filter(|s| !s.is_empty()).collect();
    // Touches multimédia du clavier et commandes de Windows (lecture, piste
    // suivante) pour la musique et les vidéos des pages, comme dans Edge.
    // Une seule option `--enable-features` : la dernière l'emporte.
    let mut features = vec!["HardwareMediaKeyHandling"];
    // Paiements sur le Web (Payment Request de Chromium), expérimental :
    // WebView2 ne les documente pas.
    if flags.contains(&"web_payments") {
        features.push("WebPayments");
    }
    let enable_features = format!("--enable-features={}", features.join(","));
    let mut args = vec![match std::env::var("SONDE_MODE").as_deref() {
        Ok("fond") => "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,BackgroundResourceFetch,BackgroundCodeCacheDecoderStart",
        _ => "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection",
    }, enable_features.as_str()];
    match gpu {
        "high_performance" => args.push("--force_high_performance_gpu"),
        "power_saving" => args.push("--force_low_power_gpu"),
        _ => {},
    }
    if !smooth_scrolling {
        args.push("--disable-smooth-scrolling");
    }
    if flags.contains(&"no_hw_accel") {
        args.push("--disable-gpu");
    } else if flags.contains(&"gpu_raster") {
        args.push("--enable-gpu-rasterization");
        args.push("--enable-zero-copy");
    }
    if flags.contains(&"no_bg_throttle") {
        args.push("--disable-background-timer-throttling");
        args.push("--disable-renderer-backgrounding");
    }
    if flags.contains(&"no_dns_prefetch") {
        args.push("--dns-prefetch-disable");
    }
    if flags.contains(&"webrtc_block") {
        args.push("--force-webrtc-ip-handling-policy=disable_non_proxied_udp");
    }
    let debugging = devtools_port.map(|port| format!("--remote-debugging-port={port}"));
    args.extend(debugging.as_deref());
    args.join(" ")
}


/// Script additionnel dans les panneaux latéraux : détecte `new Notification(...)`
/// et `navigator.setAppBadge(...)` pour mettre en avant les notifications.
const SIDE_PANEL_NOTIFY_SCRIPT: &str = r#"(() => {
  if (window.__titanfoxSideNotify) return;
  window.__titanfoxSideNotify = true;
  const post = (msg) => {
    try {
      if (window.ipc && typeof window.ipc.postMessage === 'function') {
        window.ipc.postMessage(msg);
      }
    } catch (_) {}
  };
  try {
    if (typeof window.Notification === 'function') {
      const OrigNotification = window.Notification;
      const Wrapped = function(title, options) {
        post('__tf_panel_notify:');
        return new OrigNotification(title, options);
      };
      Wrapped.prototype = OrigNotification.prototype;
      Object.defineProperty(Wrapped, 'permission', {
        get: () => OrigNotification.permission,
        configurable: true,
      });
      if (typeof OrigNotification.requestPermission === 'function') {
        Wrapped.requestPermission = OrigNotification.requestPermission.bind(OrigNotification);
      }
      window.Notification = Wrapped;
    }
  } catch (_) {}
  try {
    if (navigator && typeof navigator.setAppBadge === 'function') {
      const origSet = navigator.setAppBadge.bind(navigator);
      navigator.setAppBadge = function(contents) {
        const n = typeof contents === 'number' && Number.isFinite(contents) ? Math.max(0, Math.floor(contents)) : 1;
        post('__tf_panel_badge:' + n);
        return origSet(contents);
      };
    }
    if (navigator && typeof navigator.clearAppBadge === 'function') {
      const origClear = navigator.clearAppBadge.bind(navigator);
      navigator.clearAppBadge = function() {
        post('__tf_panel_badge:0');
        return origClear();
      };
    }
  } catch (_) {}
})();"#;

const MOBILE_USER_AGENT: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/145.0.0.0 Mobile Safari/537.36";

struct Tab {
    webview: WebView,
    core: ICoreWebView2,
    runtime_script_id: Rc<RefCell<Option<String>>>,
    /// Scripts des addons enregistrés dans la page (identifiants de WebView2).
    addon_script_ids: Rc<RefCell<Vec<String>>>,
    suspended: bool,
    /// « Jamais mis en veille » (menu de l'onglet) : jamais suspendu.
    keep_awake: bool,
    /// Ce que le protocole DevTools y a demandé (pilotage par un assistant).
    driven: Driven,
    /// Dessiné hors de la fenêtre, voir `put_away`.
    aside: bool,
}

struct SidePanelTab {
    webview: WebView,
    core: ICoreWebView2,
    mobile: bool,
    runtime_script_id: Rc<RefCell<Option<String>>>,
}

/// Deux pages côte à côte ([`ShellMsg::SetBeside`]).
#[derive(Clone, Copy)]
struct Beside {
    id: TabId,
    active_rect: Rect,
    rect: Rect,
}

struct Engine {
    config: Config,
    window: Rc<Window>,
    /// Seconde fenêtre possédée dédiée aux panneaux latéraux (sites / PWA à gauche).
    panel_window: Rc<Window>,
    shared: Rc<Shared>,
    proxy: EventLoopProxy<UserEvent>,
    /// Créé au premier onglet, quand les options sont connues.
    context: Option<WebContext>,
    tabs: HashMap<TabId, Tab>,
    /// Panneaux latéraux ouverts (partagent le même `WebContext` : cookies, sessions, bloqueur).
    side_panels: HashMap<u64, SidePanelTab>,
    panel_active: Option<u64>,
    panel_visible: bool,
    panel_size: Option<(u32, u32)>,
    panel_overlay_rect: Option<Rect>,
    shell_holes: Vec<Rect>,
    default_user_agent: Option<String>,
    /// Agent utilisateur choisi (Chrome par défaut).
    user_agent: titanfox_ipc::UserAgentConfig,
    /// Popup flottant d'une extension Chrome (ex. Bitwarden), posé au-dessus de la page.
    extension_popup: Option<WebView>,
    /// Réglages d'extensions à lire ou écrire, et page invisible en cours.
    settings_jobs: std::collections::VecDeque<SettingsJob>,
    settings_view: Option<(WebView, SettingsJob, std::time::Instant)>,
    /// Page invisible du traducteur (voir `translator`).
    translator: Option<WebView>,
    /// Fenêtres popup ouvertes par les pages (connexions OAuth…).
    popup_windows: HashMap<TabId, PopupWindow>,
    /// Onglets ouverts par une page (`window.open`, `target=_blank`) et
    /// l'onglet de cette page.
    openers: HashMap<TabId, TabId>,
    /// Extensions déjà synchronisées avec le profil WebView2.
    extensions_synced: bool,
    /// Bloqueur intégré au moteur (extension `declarativeNetRequest`).
    native: NativeBlocker,
    active: Option<TabId>,
    /// Page affichée à côté de l'active, et place de chacune dans la fenêtre.
    beside: Option<Beside>,
    visible: bool,
    dark: bool,
    smooth_scrolling: bool,
}

impl Engine {
    fn new(
        event_loop: &ActiveEventLoop,
        config: Config,
        outbox: Outbox,
        version: String,
        proxy: EventLoopProxy<UserEvent>,
    ) -> Result<Self, String> {
        let attributes = Window::default_attributes()
            .with_title("TitanFox — contenu")
            .with_decorations(false)
            .with_visible(false)
            .with_active(false)
            .with_inner_size(PhysicalSize::new(800u32, 600u32));
        let attributes = platform::configure(attributes, config.parent_window);
        chrono("création des fenêtres");
        let window = event_loop.create_window(attributes).map_err(|e| format!("création de la fenêtre de rendu : {e}"))?;
        chrono("fenêtre des pages créée");
        platform::attach(&window, config.parent_window);
        chrono("fenêtre des pages attachée");
        let window = Rc::new(window);

        let panel_attrs = Window::default_attributes()
            .with_title("TitanFox — panneau latéral")
            .with_decorations(false)
            .with_visible(false)
            .with_active(false)
            .with_inner_size(PhysicalSize::new(400u32, 600u32));
        let panel_attrs = platform::configure(panel_attrs, config.parent_window);
        let panel_window = event_loop
            .create_window(panel_attrs)
            .map_err(|e| format!("création de la fenêtre du panneau latéral : {e}"))?;
        platform::attach(&panel_window, config.parent_window);
        let panel_window = Rc::new(panel_window);
        chrono("fenêtres prêtes");

        let shared = Rc::new(Shared {
            outbox,
            blocker: RefCell::default(),
            network_capture: Cell::new(None),
            blocked: RefCell::default(),
            documents: RefCell::default(),
            loads: RefCell::default(),
            fresh_windows: RefCell::default(),
            held_windows: RefCell::default(),
            clicks: RefCell::default(),
            popup_policy: RefCell::default(),
            addon_scripts: RefCell::default(),
            password_script: RefCell::default(),
            navigations: RefCell::default(),
            environment: RefCell::default(),
            cpu_samples: RefCell::default(),
            permissions: RefCell::default(),
            next_request: Cell::new(1),
            new_windows: RefCell::default(),
            next_tab_id: Cell::new(ENGINE_TAB_ID_BASE),
            content_size: Cell::new(None),
            proxy: proxy.clone(),
            dark: Cell::new(false),
            incognito: config.private && config.webview_folder.is_none(),
            privacy: RefCell::default(),
            performance: RefCell::default(),
            dark_mode: RefCell::default(),
            https_upgraded: RefCell::default(),
            https_fallback_hosts: RefCell::default(),
            native_wanted: config.adblock_native && !(config.private && config.webview_folder.is_none()),
            native_fast: Cell::new(false),
            optimizing: optimize::Optimizing::new(&config.profile_dir),
            page_dialogs: RefCell::default(),
            frozen: RefCell::default(),
            shown_dialog: Cell::new(None),
        });
        shared.send(&EngineMsg::Ready { gpu: String::new(), engine: format!("WebView2 {version}"), native_ui: true });
        let native = NativeBlocker::new(&config);
        Ok(Self {
            config,
            window,
            panel_window,
            shared,
            proxy,
            context: None,
            tabs: HashMap::new(),
            side_panels: HashMap::new(),
            panel_active: None,
            panel_visible: false,
            panel_size: None,
            panel_overlay_rect: None,
            shell_holes: Vec::new(),
            default_user_agent: None,
            user_agent: titanfox_ipc::UserAgentConfig::default(),
            extension_popup: None,
            settings_jobs: std::collections::VecDeque::new(),
            settings_view: None,
            translator: None,
            popup_windows: HashMap::new(),
            openers: HashMap::new(),
            extensions_synced: false,
            native,
            active: None,
            beside: None,
            visible: false,
            dark: false,
            smooth_scrolling: true,
        })
    }

    fn full_bounds(&self) -> wry::Rect {
        let (width, height) = self.shared.content_size.get().unwrap_or_else(|| {
            let size = self.window.inner_size();
            (size.width, size.height)
        });
        wry::Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(width.max(1), height.max(1)).into(),
        }
    }

    fn panel_bounds(&self) -> wry::Rect {
        let (width, height) = self.panel_size.unwrap_or_else(|| {
            let size = self.panel_window.inner_size();
            (size.width, size.height)
        });
        wry::Rect {
            position: PhysicalPosition::new(0, 0).into(),
            size: PhysicalSize::new(width.max(1), height.max(1)).into(),
        }
    }

    /// L'onglet est-il affiché (actif, ou à côté de l'actif) ?
    fn is_shown(&self, id: TabId) -> bool {
        self.active == Some(id) || self.beside.is_some_and(|beside| beside.id == id)
    }

    /// Retire de l'écran un onglet qui n'est plus affiché. Piloté par un
    /// assistant, il continue de se dessiner hors de la fenêtre : une page
    /// masquée ne rend ni capture ni mise en page nouvelle.
    fn put_away(&mut self, id: TabId) {
        let rect = self.tab_rect(id);
        let Some(tab) = self.tabs.get_mut(&id) else { return };
        let aside = tab.driven.is_active();
        if aside {
            let (width, height) = (rect.width.max(1), rect.height.max(1));
            Self::apply_controller_rect(&tab.webview, Rect { x: -(width as i32) - 200, y: 0, width, height });
        }
        if tab.aside != aside || !aside {
            let _ = tab.webview.set_visible(aside);
        }
        tab.aside = aside;
    }

    /// Un onglet masqué que l'assistant se met à piloter.
    fn draw_aside(&mut self, id: TabId) {
        if !self.is_shown(id) && self.tabs.get(&id).is_some_and(|tab| !tab.aside) {
            self.put_away(id);
        }
    }

    /// Place d'un onglet affiché dans la fenêtre des pages.
    fn tab_rect(&self, id: TabId) -> Rect {
        match self.beside {
            Some(beside) if beside.id == id => beside.rect,
            Some(beside) => beside.active_rect,
            None => {
                let (width, height) = self.shared.content_size.get().unwrap_or_else(|| {
                    let size = self.window.inner_size();
                    (size.width, size.height)
                });
                Rect { x: 0, y: 0, width, height }
            },
        }
    }

    /// Place et montre les onglets affichés.
    fn place_shown_tabs(&mut self) {
        for id in self.active.into_iter().chain(self.beside.map(|beside| beside.id)) {
            let rect = self.tab_rect(id);
            if let Some(tab) = self.tabs.get_mut(&id) {
                tab.aside = false;
                Self::apply_controller_rect(&tab.webview, rect);
                let _ = tab.webview.set_visible(self.visible);
            }
        }
    }

    /// Affiche `next` à côté de l'onglet actif (ou l'actif seul).
    fn set_beside(&mut self, next: Option<Beside>) {
        let next = next.filter(|beside| self.tabs.contains_key(&beside.id));
        let previous = std::mem::replace(&mut self.beside, next);
        if let Some(beside) = next {
            self.resume_tab(beside.id);
        }
        // L'onglet voisin peut être l'actif du moment : l'activation de
        // l'autre suit, rien n'est masqué entre-temps.
        self.place_shown_tabs();
        // Les deux pages échangent la main : l'activation qui suit remet tout
        // en place, l'ancienne voisine ne doit pas disparaître un instant.
        let exchanging = next.is_some_and(|beside| self.active == Some(beside.id));
        if let Some(previous) = previous.filter(|previous| !exchanging && !self.is_shown(previous.id)) {
            self.put_away(previous.id);
            if self.shared.performance.borrow().suspend_background_tabs {
                self.suspend_tab(previous.id);
            }
        }
    }

    fn apply_controller_bounds(webview: &WebView, width: u32, height: u32) {
        Self::apply_controller_rect(webview, Rect { x: 0, y: 0, width, height });
    }

    fn apply_controller_rect(webview: &WebView, rect: Rect) {
        let (width, height) = (rect.width.max(1), rect.height.max(1));
        let bounds = wry::Rect {
            position: PhysicalPosition::new(rect.x, rect.y).into(),
            size: PhysicalSize::new(width, height).into(),
        };
        let _ = webview.set_bounds(bounds);
        // SAFETY: contrôleur COM vivant pour toute la durée de `webview`.
        unsafe {
            let controller = webview.controller();
            // Relatif au cadre de la page, que `set_bounds` vient de placer.
            let _ = controller.SetBounds(RECT { left: 0, top: 0, right: width as i32, bottom: height as i32 });
            let _ = controller.NotifyParentWindowPositionChanged();
        }
    }

    /// Applique les dimensions exactes à toutes les WebViews (redimensionnement,
    /// changement d'écran / DPI ou réaffichage après une page interne).
    /// Taille de la zone des pages : seul l'onglet affiché la reçoit tout de
    /// suite (trois appels entre processus par onglet) ; les autres la
    /// prennent à leur activation (`activate`).
    fn sync_all_bounds(&mut self) {
        self.place_shown_tabs();
    }

    fn sync_panel_bounds(&self) {
        let (width, height) = self.panel_size.unwrap_or_else(|| {
            let size = self.panel_window.inner_size();
            (size.width, size.height)
        });
        for panel in self.side_panels.values() {
            Self::apply_controller_bounds(&panel.webview, width, height);
        }
    }

    /// Synchronise les découpes d'occlusion sur la zone principale et le panneau latéral.
    fn sync_holes(&self) {
        let shell_holes: Vec<platform::Hole> = self.shell_holes.iter().copied().map(platform::Hole::auto).collect();
        let mut main_holes = shell_holes.clone();
        // Garde la découpe même si la WebView du panneau est masquée (ex. vues Config/Ajout en mode par-dessus),
        // avec coins droits pour épouser exactement le bord droit du tiroir sans débordement de la page.
        if let Some(rect) = self.panel_overlay_rect {
            main_holes.push(platform::Hole::square(rect));
        }
        platform::set_holes_for(&self.window, main_holes);
        platform::set_holes_for(&self.panel_window, shell_holes);
    }

    /// Dossier des données de WebView2 dans le profil : celui choisi par le
    /// shell (le même pour toutes les fenêtres du navigateur, un dossier
    /// jetable par fenêtre privée), sinon l'ancien nom.
    fn webview_folder(&self) -> String {
        self.config.webview_folder.clone().unwrap_or_else(|| {
            let mut name = titanfox_ipc::webview_folder(&self.config.gpu, self.smooth_scrolling);
            if self.config.private {
                name.push_str("-private");
            }
            name
        })
    }

    fn ensure_context(&mut self) -> Result<(), String> {
        if self.context.is_none() {
            let folder = self.config.profile_dir.join(self.webview_folder());
            self.context = Some(WebContext::new(Some(folder)));
        }
        Ok(())
    }

    fn create_tab(&mut self, id: TabId, url: &str, background: bool) -> Result<(), String> {
        if self.tabs.contains_key(&id) {
            return Ok(());
        }
        let args = browser_args(&self.config.gpu, self.smooth_scrolling, &self.config.engine_flags, self.config.devtools_port);
        self.ensure_context()?;
        let bounds = self.full_bounds();
        let (width, height) = self.shared.content_size.get().unwrap_or_else(|| {
            let size = self.window.inner_size();
            (size.width, size.height)
        });
        let extensions_enabled = self.config.extensions && !self.config.private;
        let visible = !background && self.visible;
        let shared = self.shared.clone();

        let Some(context) = self.context.as_mut() else { return Err("contexte WebView2 absent".into()) };
        // On ne passe PAS `.with_url(url)` au constructeur : la navigation part
        // seulement après `attach_events` (bloqueur actif dès la 1ère requête) et
        // après l'application des dimensions réelles, évitant les mises en page
        // cassées au redémarrage à froid (ex. YouTube).
        chrono("création de l'onglet");
        let mut builder = tab_builder(WebViewBuilder::new_with_web_context(context), &shared, id)
            .with_bounds(bounds)
            .with_visible(visible)
            .with_focused(false)
            .with_additional_browser_args(args);
        // Extensions prises en charge par tous les moteurs du profil (WebView2
        // refuse deux options différentes sur un même dossier de données) :
        // celles de l'utilisateur et celle du bloqueur intégré.
        if !self.shared.incognito {
            builder = builder.with_browser_extensions_enabled(true);
        }
        let webview = builder.build_as_child(&*self.window).map_err(|e| format!("création de la WebView : {e}"))?;
        chrono("onglet créé");
        let core = webview.webview();
        let controller = webview.controller();
        self.shared.environment.borrow_mut().get_or_insert_with(|| webview.environment());
        if !self.extensions_synced {
            self.extensions_synced = true;
            if extensions_enabled {
                self.sync_extensions(&core);
            }
            self.native_start(&core);
            self.native_advance();
        }
        if let Err(error) = Self::attach_events(&self.shared, id, &core, &controller) {
            eprintln!("titanfox-webview : événements de l'onglet {id} : {error}");
        }
        self.apply_tracking_prevention(&core);
        self.apply_default_bg(&webview);
        self.apply_memory_target(&core);
        self.apply_reduced_motion(&core, None);
        self.apply_user_agent(&core, false);
        let runtime_script_id = Rc::new(RefCell::new(None));
        Self::apply_controller_bounds(&webview, width, height);
        // Avant le script de TitanFox : la première navigation attend celui-ci,
        // et WebView2 enregistre les scripts dans l'ordre.
        let addon_script_ids = Rc::default();
        self.install_addon_scripts(&core, &addon_script_ids);
        self.tabs.insert(id, Tab { webview, core: core.clone(), runtime_script_id: runtime_script_id.clone(), addon_script_ids, suspended: false, keep_awake: false, driven: Driven::default(), aside: false });
        if !background {
            self.activate(id);
        }
        let initial_nav = if !url.is_empty() {
            let privacy = self.shared.privacy.borrow().clone();
            let mut nav_url = url.to_owned();
            if privacy.strip_tracking_params
                && let Some(cleaned) = scripts::strip_tracking_params(&nav_url)
            {
                nav_url = cleaned;
            }
            if privacy.upgrade_https
                && let Some(upgraded) = scripts::upgrade_to_https(&nav_url)
            {
                let host = url::Url::parse(&nav_url).ok().and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()));
                let skip = host.as_deref().is_some_and(|h| self.shared.https_fallback_hosts.borrow().contains(h));
                if !skip {
                    self.shared.https_upgraded.borrow_mut().insert(id, nav_url.clone());
                    nav_url = upgraded;
                }
            }
            self.shared.navigation_started(id, nav_url.clone());
            Some(nav_url)
        } else {
            None
        };
        // Attend la fin de `AddScriptToExecuteOnDocumentCreated` avant la toute première
        // navigation (quelques ms) pour stabiliser le contrôleur au démarrage à froid et
        // garantir l'injection du script dès le 1er octet.
        self.install_runtime_script_then(&core, &runtime_script_id, initial_nav);
        Ok(())
    }

    /// Applique le niveau de prévention du pistage natif au profil WebView2.
    fn apply_tracking_prevention(&self, core: &ICoreWebView2) {
        let privacy = self.shared.privacy.borrow();
        let level = if privacy.block_third_party_cookies {
            COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT
        } else {
            match privacy.tracking_prevention {
                TrackingLevel::Off => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_NONE,
                TrackingLevel::Basic => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BASIC,
                TrackingLevel::Balanced => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
                TrackingLevel::Strict => COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
            }
        };
        // SAFETY: appels COM sur une WebView vivante.
        unsafe {
            let _ = core
                .cast::<ICoreWebView2_13>()
                .and_then(|c| c.Profile())
                .and_then(|p| p.cast::<ICoreWebView2Profile3>())
                .and_then(|p| p.SetPreferredTrackingPreventionLevel(level));
        }
    }

    /// Fond natif de la surface WebView2 avant le premier rendu (évite les flashs blancs).
    fn apply_default_bg(&self, webview: &WebView) {
        let dark_cfg = self.shared.dark_mode.borrow();
        let use_dark = self.dark || dark_cfg.active_now || dark_cfg.anti_white_flash;
        let color = if use_dark {
            COREWEBVIEW2_COLOR { A: 255, R: 18, G: 20, B: 24 }
        } else {
            COREWEBVIEW2_COLOR { A: 255, R: 255, G: 255, B: 255 }
        };
        // Même fond pour la zone de rendu, visible le temps qu'une page s'affiche.
        platform::set_background(color.R, color.G, color.B);
        // SAFETY: contrôleur COM vivant.
        unsafe {
            let _ = webview
                .controller()
                .cast::<ICoreWebView2Controller2>()
                .and_then(|c2| c2.SetDefaultBackgroundColor(color));
        }
    }

    /// Niveau cible d'usage mémoire de WebView2 (`LOW` en mode économie de mémoire).
    fn apply_memory_target(&self, core: &ICoreWebView2) {
        let low = self.shared.performance.borrow().low_memory_mode;
        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        // SAFETY: appel COM sur une WebView vivante.
        unsafe {
            let _ = core.cast::<ICoreWebView2_19>().and_then(|c| c.SetMemoryUsageTargetLevel(level));
        }
    }

    /// Émule `prefers-reduced-motion` via CDP si demandé dans Performance.
    /// `emulated` : émulation demandée par un assistant pour cette page.
    fn apply_reduced_motion(&self, core: &ICoreWebView2, emulated: Option<&serde_json::Value>) {
        let reduced = self.shared.performance.borrow().reduced_motion;
        let params = crate::devtools::media_params(emulated, reduced).to_string();
        // SAFETY: appel COM sur une WebView vivante.
        unsafe {
            let _ = core.CallDevToolsProtocolMethod(
                &HSTRING::from("Emulation.setEmulatedMedia"),
                &HSTRING::from(params),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
            );
        }
    }

    /// Enregistre le script de démarrage document (anti-flash, mode sombre, anti-empreinte, theme-color).
    fn install_runtime_script(&self, core: &ICoreWebView2, slot: &Rc<RefCell<Option<String>>>) {
        self.install_runtime_script_then(core, slot, None);
    }

    fn install_runtime_script_then(
        &self,
        core: &ICoreWebView2,
        slot: &Rc<RefCell<Option<String>>>,
        navigate_after: Option<String>,
    ) {
        if let Some(old_id) = slot.borrow_mut().take() {
            // SAFETY: appel COM sur une WebView vivante.
            let _ = unsafe { core.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(old_id.as_str())) };
        }
        let script = {
            let privacy = self.shared.privacy.borrow();
            let perf = self.shared.performance.borrow();
            let dark = self.shared.dark_mode.borrow();
            scripts::build_document_script(&privacy, &perf, &dark)
        };
        let slot_cb = slot.clone();
        let core_cb = core.clone();
        let nav_fallback = navigate_after.clone();
        // SAFETY: appel COM sur une WebView vivante.
        let started = unsafe {
            core.AddScriptToExecuteOnDocumentCreated(
                &HSTRING::from(script.as_str()),
                &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |res, id| {
                    if res.is_ok() {
                        *slot_cb.borrow_mut() = Some(id);
                    }
                    if let Some(url) = navigate_after.as_deref() {
                        chrono("navigation");
                        let _ = core_cb.Navigate(&HSTRING::from(url));
                    }
                    Ok(())
                })),
            )
        };
        if started.is_err()
            && let Some(url) = nav_fallback.as_deref()
        {
            let _ = unsafe { core.Navigate(&HSTRING::from(url)) };
        }
    }

    /// Enregistre les scripts des addons pour les prochains documents, à la
    /// place des précédents.
    fn install_addon_scripts(&self, core: &ICoreWebView2, slot: &Rc<RefCell<Vec<String>>>) {
        for old in slot.borrow_mut().drain(..) {
            // SAFETY: appel COM sur une WebView vivante.
            let _ = unsafe { core.RemoveScriptToExecuteOnDocumentCreated(&HSTRING::from(old.as_str())) };
        }
        let passwords = self.shared.password_script.borrow();
        for script in Some(&*passwords).filter(|script| !script.is_empty()).into_iter().chain(self.shared.addon_scripts.borrow().iter()) {
            let slot = slot.clone();
            // SAFETY: idem.
            let _ = unsafe {
                core.AddScriptToExecuteOnDocumentCreated(
                    &HSTRING::from(script.as_str()),
                    &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |result, id| {
                        if result.is_ok() {
                            slot.borrow_mut().push(id);
                        }
                        Ok(())
                    })),
                )
            };
        }
    }

    /// Gestionnaire de mots de passe activé, changé ou arrêté : son script est
    /// placé dans les prochains documents, et lancé (ou arrêté) dans les pages
    /// ouvertes.
    fn set_password_manager(&mut self, enabled: bool, capture: bool) {
        let script = if enabled { titanfox_pages::passwords::document_script(capture) } else { String::new() };
        if *self.shared.password_script.borrow() == script {
            return;
        }
        let live = if enabled { script.clone() } else { titanfox_pages::passwords::STOP_SCRIPT.to_owned() };
        *self.shared.password_script.borrow_mut() = script;
        for tab in self.tabs.values() {
            self.install_addon_scripts(&tab.core, &tab.addon_script_ids);
            let _ = tab.webview.evaluate_script(&live);
        }
    }

    /// Remplit un formulaire de connexion. Dernière vérification de l'origine
    /// de ce côté : l'adresse que WebView2 donne maintenant. Le script la
    /// revérifie dans la page, qui a pu changer avant qu'il ne s'exécute.
    fn fill_password(
        &self,
        id: TabId,
        origin: &str,
        field: u32,
        username: Option<&str>,
        password: Option<&titanfox_ipc::Secret>,
    ) {
        let Some(tab) = self.tabs.get(&id) else { return };
        if titanfox_pages::passwords::web_origin(&source(&tab.core)).as_deref() != Some(origin) {
            return;
        }
        let script = titanfox_pages::passwords::fill_script(origin, field, username, password);
        let _ = tab.webview.evaluate_script(script.expose());
    }

    /// Met à jour en direct tous les onglets et panneaux latéraux après un changement de réglage.
    fn broadcast_runtime_state(&mut self) {
        let live_js = {
            let privacy = self.shared.privacy.borrow();
            let perf = self.shared.performance.borrow();
            let dark = self.shared.dark_mode.borrow();
            scripts::build_live_update_script(&privacy, &perf, &dark)
        };
        let mut tracking_applied = false;
        let tabs: Vec<_> = self
            .tabs
            .values()
            .map(|t| (t.core.clone(), t.runtime_script_id.clone(), t.driven.media.clone()))
            .collect();
        for tab in self.tabs.values() {
            self.apply_default_bg(&tab.webview);
        }
        for (core, slot, media) in tabs {
            if !tracking_applied {
                self.apply_tracking_prevention(&core);
                tracking_applied = true;
            }
            self.apply_memory_target(&core);
            self.apply_reduced_motion(&core, media.as_ref());
            self.install_runtime_script(&core, &slot);
            // SAFETY: appel COM sur une WebView vivante.
            let _ = unsafe {
                core.ExecuteScript(
                    &HSTRING::from(live_js.as_str()),
                    &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
                )
            };
        }
        let panels: Vec<(ICoreWebView2, Rc<RefCell<Option<String>>>)> =
            self.side_panels.values().map(|p| (p.core.clone(), p.runtime_script_id.clone())).collect();
        for panel in self.side_panels.values() {
            self.apply_default_bg(&panel.webview);
        }
        for (core, slot) in panels {
            if !tracking_applied {
                self.apply_tracking_prevention(&core);
                tracking_applied = true;
            }
            self.apply_memory_target(&core);
            self.apply_reduced_motion(&core, None);
            self.install_runtime_script(&core, &slot);
            let _ = unsafe {
                core.ExecuteScript(
                    &HSTRING::from(live_js.as_str()),
                    &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
                )
            };
        }
    }

    /// Suspend nativement un onglet en arrière-plan pour libérer la RAM et stopper les timers.
    fn suspend_tab(&mut self, id: TabId) {
        // La page d'une fenêtre encore ouverte doit continuer de tourner : une
        // connexion OAuth ouvre souvent une fenêtre vide, puis la page d'origine
        // y charge l'adresse de connexion et attend sa réponse.
        // Une page suspendue pendant son chargement reste figée ; affichée trop
        // tard, le serveur a raccroché et elle ne finit jamais. Elle sera
        // suspendue une fois chargée (`UserEvent::LoadFinished`).
        if self.has_open_windows(id) || self.shared.loads.borrow().busy(Page::Tab(id), Instant::now()) {
            return;
        }
        let Some(tab) = self.tabs.get_mut(&id) else { return };
        if tab.suspended || tab.keep_awake || tab.driven.is_active() {
            return;
        }
        // Ne pas suspendre un onglet qui diffuse du son (musique, appel…).
        let audible = unsafe {
            tab.core
                .cast::<ICoreWebView2_8>()
                .ok()
                .and_then(|c8| {
                    let mut playing = BOOL::default();
                    c8.IsDocumentPlayingAudio(&mut playing).ok().map(|()| playing.as_bool())
                })
                .unwrap_or(false)
        };
        if audible {
            return;
        }
        tab.suspended = true;
        // SAFETY: appel COM sur une WebView vivante.
        unsafe {
            if let Ok(core3) = tab.core.cast::<ICoreWebView2_3>() {
                let _ = core3.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
            }
        }
    }

    /// Réveille un onglet suspendu avant son affichage.
    fn resume_tab(&mut self, id: TabId) {
        let Some(tab) = self.tabs.get_mut(&id) else { return };
        if !tab.suspended {
            return;
        }
        tab.suspended = false;
        // SAFETY: appel COM sur une WebView vivante.
        unsafe {
            if let Ok(core3) = tab.core.cast::<ICoreWebView2_3>() {
                let _ = core3.Resume();
            }
        }
    }

    fn suspend_background_tabs(&mut self) {
        let ids: Vec<TabId> = self.tabs.keys().copied().filter(|&id| !self.is_shown(id)).collect();
        for id in ids {
            // Demandée par le shell chaque minute : une suspension refusée
            // (page qui chargeait…) ou levée depuis est retentée.
            if let Some(tab) = self.tabs.get_mut(&id)
                && tab.suspended
            {
                // SAFETY: appel COM sur une WebView vivante.
                tab.suspended = unsafe {
                    tab.core.cast::<ICoreWebView2_3>().ok().and_then(|core3| {
                        let mut suspended = BOOL::default();
                        core3.IsSuspended(&mut suspended).ok().map(|()| suspended.as_bool())
                    })
                }
                .unwrap_or(true);
            }
            self.suspend_tab(id);
        }
    }

    /// Applique le mode d'affichage PC ou Mobile (User-Agent + métriques CDP + tactile)
    /// sur un panneau latéral.
    fn apply_side_panel_mode(&mut self, core: &ICoreWebView2, mobile: bool) {
        self.apply_user_agent(core, mobile);
        // SAFETY: appels COM sur une WebView vivante.
        unsafe {
            let noop = || CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
            if mobile {
                // `width: 0, height: 0` suit automatiquement la taille de la fenêtre du panneau
                // tout en activant le mode mobile complet (viewport, media queries, touch).
                let _ = core.CallDevToolsProtocolMethod(
                    &HSTRING::from("Emulation.setDeviceMetricsOverride"),
                    &HSTRING::from(r#"{"width":0,"height":0,"deviceScaleFactor":0,"mobile":true}"#),
                    &noop(),
                );
                let _ = core.CallDevToolsProtocolMethod(
                    &HSTRING::from("Emulation.setTouchEmulationEnabled"),
                    &HSTRING::from(r#"{"enabled":true,"maxTouchPoints":5}"#),
                    &noop(),
                );
            } else {
                let _ = core.CallDevToolsProtocolMethod(
                    &HSTRING::from("Emulation.clearDeviceMetricsOverride"),
                    &HSTRING::from("{}"),
                    &noop(),
                );
                let _ = core.CallDevToolsProtocolMethod(
                    &HSTRING::from("Emulation.setTouchEmulationEnabled"),
                    &HSTRING::from(r#"{"enabled":false}"#),
                    &noop(),
                );
            }
        }
    }

    /// Agent utilisateur de la WebView (enregistré à la première, avant toute retouche).
    fn engine_user_agent(&mut self, settings: &ICoreWebView2Settings2) -> String {
        if self.default_user_agent.is_none() {
            let mut ua = PWSTR::null();
            // SAFETY: appel COM sur une WebView vivante ; la chaîne rendue est libérée par `take_pwstr`.
            if unsafe { settings.UserAgent(&mut ua) }.is_ok() {
                let text = take_pwstr(ua);
                if !text.is_empty() {
                    self.default_user_agent = Some(text);
                }
            }
        }
        self.default_user_agent.clone().unwrap_or_default()
    }

    /// Agent utilisateur choisi (Chrome par défaut) et indices client assortis
    /// (`Sec-CH-UA`, `navigator.userAgentData`) : sans eux, les sites voient
    /// « WebView2 » et certains refusent la connexion. `mobile` : panneau
    /// latéral en mode téléphone.
    fn apply_user_agent(&mut self, core: &ICoreWebView2, mobile: bool) {
        // SAFETY: appels COM sur une WebView vivante.
        let Ok(settings) = (unsafe { core.Settings() }).and_then(|s| s.cast::<ICoreWebView2Settings2>()) else {
            return;
        };
        let (string, params) = self.announced_user_agent(&settings, mobile);
        // SAFETY: idem.
        unsafe {
            if !string.is_empty() {
                let _ = settings.SetUserAgent(&HSTRING::from(string.as_str()));
            }
            let _ = core.CallDevToolsProtocolMethod(
                &HSTRING::from("Emulation.setUserAgentOverride"),
                &HSTRING::from(params.to_string()),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
            );
        }
    }

    /// Agent utilisateur à annoncer, et les paramètres de
    /// `Emulation.setUserAgentOverride` qui l'accompagnent.
    fn announced_user_agent(&mut self, settings: &ICoreWebView2Settings2, mobile: bool) -> (String, serde_json::Value) {
        use titanfox_pages::user_agent::{self, UaPlatform};
        let engine = self.engine_user_agent(settings);
        let platform = if mobile { UaPlatform::Android } else { UaPlatform::Windows };
        let chosen = user_agent::compose(&self.user_agent, &engine, platform, user_agent::today());
        match chosen {
            Some(ua) => (ua.string.clone(), ua.devtools_override()),
            None if mobile => (MOBILE_USER_AGENT.to_owned(), serde_json::json!({ "userAgent": MOBILE_USER_AGENT })),
            // Chaîne vide : plus de remplacement, celui du moteur revient.
            None => (engine, serde_json::json!({ "userAgent": "" })),
        }
    }

    fn open_side_panel(&mut self, id: u64, url: &str, mobile: bool, background: bool) -> Result<(), String> {
        if let Some(existing) = self.side_panels.get(&id) {
            let mode_changed = existing.mobile != mobile;
            let core = existing.core.clone();
            if mode_changed {
                if let Some(p) = self.side_panels.get_mut(&id) {
                    p.mobile = mobile;
                }
                self.apply_side_panel_mode(&core, mobile);
                let _ = unsafe { core.Reload() };
            }
            if !background {
                self.activate_side_panel(id);
            }
            return Ok(());
        }
        let args = browser_args(&self.config.gpu, self.smooth_scrolling, &self.config.engine_flags, self.config.devtools_port);
        self.ensure_context()?;
        let bounds = self.panel_bounds();
        let (width, height) = self.panel_size.unwrap_or_else(|| {
            let size = self.panel_window.inner_size();
            (size.width, size.height)
        });
        let extensions_enabled = self.config.extensions && !self.config.private;
        let visible = !background && self.panel_visible;
        let theme = if self.dark { wry::Theme::Dark } else { wry::Theme::Light };

        let shared_title = self.shared.clone();
        let shared_load = self.shared.clone();
        let shared_ipc = self.shared.clone();
        let ipc_proxy = self.proxy.clone();
        let new_win_proxy = self.proxy.clone();
        let opener_fallback = self.active.unwrap_or(0);

        let Some(context) = self.context.as_mut() else { return Err("contexte WebView2 absent".into()) };
        let mut builder = WebViewBuilder::new_with_web_context(context)
            .with_devtools(true)
            .with_incognito(self.shared.incognito)
            .with_hotkeys_zoom(true)
            .with_initialization_script(LINK_NEW_TAB_SCRIPT)
            .with_initialization_script(SIDE_PANEL_NOTIFY_SCRIPT)
            .with_ipc_handler(move |request| {
                let body = request.body();
                if let Some(link) = body.strip_prefix("__tf_open_tab:") {
                    let _ = ipc_proxy.send_event(UserEvent::OpenTab {
                        opener: opener_fallback,
                        url: link.to_owned(),
                        background: true,
                    });
                } else if let Some(link) = body.strip_prefix("__tf_open_tab_fg:") {
                    let _ = ipc_proxy.send_event(UserEvent::OpenTab {
                        opener: opener_fallback,
                        url: link.to_owned(),
                        background: false,
                    });
                } else if body.starts_with("__tf_panel_notify:") {
                    shared_ipc.send(&EngineMsg::SidePanelNotify { id, count: None });
                } else if let Some(num) = body.strip_prefix("__tf_panel_badge:")
                    && let Ok(count) = num.parse::<u32>()
                {
                    shared_ipc.send(&EngineMsg::SidePanelNotify { id, count: Some(count) });
                }
            })
            .with_document_title_changed_handler(move |title| {
                shared_title.send(&EngineMsg::SidePanelState {
                    id,
                    url: None,
                    title: Some(title),
                    loading: None,
                    can_go_back: None,
                });
            })
            .with_on_page_load_handler(move |event, _| {
                let loading = matches!(event, PageLoadEvent::Started);
                if loading {
                    shared_load.loads.borrow_mut().answered(Page::Panel(id));
                } else {
                    shared_load.loads.borrow_mut().finished(Page::Panel(id), Instant::now());
                }
                shared_load.send(&EngineMsg::SidePanelState {
                    id,
                    url: None,
                    title: None,
                    loading: Some(loading),
                    can_go_back: None,
                });
            })
            .with_new_window_req_handler(move |target_url, _| {
                if !target_url.is_empty() {
                    let _ = new_win_proxy.send_event(UserEvent::OpenTab {
                        opener: opener_fallback,
                        url: target_url,
                        background: false,
                    });
                }
                NewWindowResponse::Deny
            })
            .with_theme(theme)
            .with_browser_accelerator_keys(true)
            .with_default_context_menus(true)
            .with_bounds(bounds)
            .with_visible(visible)
            .with_focused(false)
            .with_additional_browser_args(args);
        // Extensions prises en charge par tous les moteurs du profil (WebView2
        // refuse deux options différentes sur un même dossier de données) :
        // celles de l'utilisateur et celle du bloqueur intégré.
        if !self.shared.incognito {
            builder = builder.with_browser_extensions_enabled(true);
        }
        let webview = builder
            .build_as_child(&*self.panel_window)
            .map_err(|e| format!("création du panneau latéral : {e}"))?;
        let core = webview.webview();
        let controller = webview.controller();
        self.shared.environment.borrow_mut().get_or_insert_with(|| webview.environment());
        if !self.extensions_synced {
            self.extensions_synced = true;
            if extensions_enabled {
                self.sync_extensions(&core);
            }
            self.native_start(&core);
            self.native_advance();
        }
        self.attach_side_panel_events(id, &core, &controller);
        self.apply_side_panel_mode(&core, mobile);
        self.apply_tracking_prevention(&core);
        self.apply_default_bg(&webview);
        self.apply_memory_target(&core);
        self.apply_reduced_motion(&core, None);
        let runtime_script_id = Rc::new(RefCell::new(None));
        self.install_runtime_script(&core, &runtime_script_id);
        Self::apply_controller_bounds(&webview, width, height);
        self.shared.loads.borrow_mut().started(Page::Panel(id), url, Instant::now());
        self.side_panels.insert(id, SidePanelTab { webview, core: core.clone(), mobile, runtime_script_id });
        if !background {
            self.activate_side_panel(id);
        }
        if !url.is_empty() {
            // SAFETY: `core` vivant.
            let _ = unsafe { core.Navigate(&HSTRING::from(url)) };
        }
        Ok(())
    }

    fn attach_side_panel_events(&self, id: u64, core: &ICoreWebView2, controller: &ICoreWebView2Controller) {
        let mut token = 0i64;
        // SAFETY: rappels COM enregistrés sur un contrôleur vivant.
        unsafe {
            let shared = self.shared.clone();
            let _ = core.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(core) = sender {
                        shared.send(&EngineMsg::SidePanelState {
                            id,
                            url: Some(source(&core)),
                            title: Some(document_title(&core)),
                            loading: None,
                            can_go_back: None,
                        });
                    }
                    Ok(())
                })),
                &mut token,
            );
            let shared = self.shared.clone();
            let _ = core.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(core) = sender {
                        let mut back = BOOL::default();
                        let _ = core.CanGoBack(&mut back);
                        shared.send(&EngineMsg::SidePanelState {
                            id,
                            url: None,
                            title: None,
                            loading: None,
                            can_go_back: Some(back.as_bool()),
                        });
                    }
                    Ok(())
                })),
                &mut token,
            );
            let shared = self.shared.clone();
            let _ = controller.add_GotFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    shared.send(&EngineMsg::ContentFocused);
                    shared.send(&EngineMsg::ContentPointerDown);
                    Ok(())
                })),
                &mut token,
            );
            if let Ok(core15) = core.cast::<ICoreWebView2_15>() {
                let shared = self.shared.clone();
                let _ = core15.add_FaviconChanged(
                    &FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                        let Some(core15) = sender.and_then(|c| c.cast::<ICoreWebView2_15>().ok()) else {
                            return Ok(());
                        };
                        let shared = shared.clone();
                        let _ = core15.GetFavicon(
                            COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                            &GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
                                let png = result
                                    .ok()
                                    .and(stream)
                                    .and_then(|s| read_stream(&s).ok())
                                    .and_then(|bytes| favicon_png(&bytes));
                                shared.send(&EngineMsg::SidePanelFavicon { id, png });
                                Ok(())
                            })),
                        );
                        Ok(())
                    })),
                    &mut token,
                );
            }
            // Autoriser les notifications dans les panneaux latéraux (le script les remonte au shell).
            let _ = core.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                    let _ = args.PermissionKind(&mut kind);
                    if kind == COREWEBVIEW2_PERMISSION_KIND_NOTIFICATIONS {
                        let _ = args.SetState(COREWEBVIEW2_PERMISSION_STATE_ALLOW);
                    }
                    Ok(())
                })),
                &mut token,
            );
            // Bloqueur de publicités également actif dans les panneaux latéraux.
            // Requêtes des documents seulement (pas des Service Workers : blocage
            // connu de WebView2 au démarrage à froid, YouTube, Twitter/X…) ;
            // pages seules avec le bloqueur intégré au moteur.
            let fast = self.shared.native_fast.get();
            let _ = native_blocker::add_request_filter(core, native_blocker::filter_context(fast));
            let shared = self.shared.clone();
            let synthetic_id = (1u64 << 62) | id;
            let _ = core.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
                    if let (Some(core), Some(args)) = (sender, args) {
                        shared.on_request(synthetic_id, &core, &args);
                    }
                    Ok(())
                })),
                &mut token,
            );
        }
    }

    fn activate_side_panel(&mut self, id: u64) {
        if !self.side_panels.contains_key(&id) {
            return;
        }
        if let Some(previous) = self.panel_active.replace(id).filter(|p| *p != id)
            && let Some(panel) = self.side_panels.get(&previous)
        {
            let _ = panel.webview.set_visible(false);
        }
        let (width, height) = self.panel_size.unwrap_or_else(|| {
            let size = self.panel_window.inner_size();
            (size.width, size.height)
        });
        if let Some(panel) = self.side_panels.get(&id) {
            Self::apply_controller_bounds(&panel.webview, width, height);
            let _ = panel.webview.set_visible(self.panel_visible);
        }
    }

    fn set_side_panel_bounds(&mut self, rect: Rect, visible: bool, overlay_rect: Option<Rect>) {
        let visible = visible && rect.width > 0 && rect.height > 0;
        let size_changed = rect.width > 0
            && rect.height > 0
            && self.panel_size.replace((rect.width, rect.height)) != Some((rect.width, rect.height));
        let overlay_changed = self.panel_overlay_rect != overlay_rect;
        self.panel_overlay_rect = overlay_rect;
        if rect.width > 0 && rect.height > 0 {
            platform::place(&self.panel_window, rect);
        }
        let visibility_changed = self.panel_visible != visible;
        if visibility_changed {
            self.panel_visible = visible;
            platform::show(&self.panel_window, visible);
            if let Some(panel) = self.panel_active.and_then(|id| self.side_panels.get(&id)) {
                let _ = panel.webview.set_visible(visible);
            }
        }
        if visible && (size_changed || visibility_changed) {
            self.sync_panel_bounds();
        }
        if visible {
            // En mode par-dessus, la fenêtre du panneau passe devant la page principale.
            platform::raise_top(&self.panel_window);
        }
        if size_changed || visibility_changed || overlay_changed {
            self.sync_holes();
        }
    }

    /// Synchronise `<profil>/extensions/` avec le profil WebView2 : ajoute chaque
    /// extension active, remonte son identifiant d'exécution au shell, et retire
    /// celles qui ont été désactivées ou supprimées.
    fn sync_extensions(&self, core: &ICoreWebView2) {
        let profile = unsafe {
            core.cast::<ICoreWebView2_13>()
                .and_then(|c| c.Profile())
                .and_then(|p| p.cast::<ICoreWebView2Profile7>())
        };
        let Ok(profile) = profile else { return };
        let dir = self.config.profile_dir.join("extensions");
        let folders: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if path.is_dir() && path.join("manifest.json").is_file() {
                    Some((entry.file_name().to_string_lossy().into_owned(), path))
                } else {
                    None
                }
            })
            .collect();

        fn prune_stale(profile: &ICoreWebView2Profile7, kept: Rc<RefCell<HashSet<String>>>) {
            let _ = unsafe {
                profile.GetBrowserExtensions(&ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
                    move |result, list| {
                        let (Ok(()), Some(list)) = (result, list) else { return Ok(()) };
                        let mut count = 0u32;
                        list.Count(&mut count)?;
                        let kept = kept.borrow();
                        for index in 0..count {
                            if let Ok(ext) = list.GetValueAtIndex(index) {
                                let mut id_pwstr = PWSTR::null();
                                if ext.Id(&mut id_pwstr).is_ok() {
                                    let id = take_pwstr(id_pwstr);
                                    if !id.is_empty() && !kept.contains(&id) {
                                        eprintln!("titanfox-webview : extension {id} retirée du profil (plus dans le dossier)");
                                        let _ = ext.Remove(&BrowserExtensionRemoveCompletedHandler::create(Box::new(
                                            |_| Ok(()),
                                        )));
                                    }
                                }
                            }
                        }
                        Ok(())
                    },
                )))
            };
        }

        // L'extension du bloqueur intégré n'est pas dans ce dossier : elle reste.
        let kept = Rc::new(RefCell::new(HashSet::from([titanfox_pages::dnr::EXTENSION_ID.to_owned()])));
        if folders.is_empty() {
            prune_stale(&profile, kept);
            return;
        }
        let remaining = Rc::new(Cell::new(folders.len()));
        for (folder, path) in folders {
            let shared = self.shared.clone();
            let kept_cb = kept.clone();
            let remaining_cb = remaining.clone();
            let profile_for_cb = profile.clone();
            let path_hs = HSTRING::from(path.as_os_str());
            let started = unsafe {
                profile.AddBrowserExtension(
                    &path_hs,
                    &ProfileAddBrowserExtensionCompletedHandler::create(Box::new(move |result, ext| {
                        // Journal : sans identifiant reçu, le shell ne peut pas ouvrir le popup.
                        if let Err(error) = &result {
                            eprintln!("titanfox-webview : extension {folder} non chargée : {error}");
                        }
                        if result.is_ok()
                            && let Some(ext) = ext
                        {
                            // Désactivée si les extensions ont été coupées (voir `native_start`).
                            native_blocker::enable_if_disabled(&ext);
                            let mut id_pwstr = PWSTR::null();
                            if ext.Id(&mut id_pwstr).is_ok() {
                                let runtime_id = take_pwstr(id_pwstr);
                                if !runtime_id.is_empty() {
                                    eprintln!("titanfox-webview : extension {folder} chargée ({runtime_id})");
                                    kept_cb.borrow_mut().insert(runtime_id.clone());
                                    shared.send(&EngineMsg::ExtensionLoaded {
                                        folder: folder.clone(),
                                        runtime_id,
                                    });
                                }
                            }
                        }
                        let left = remaining_cb.get().saturating_sub(1);
                        remaining_cb.set(left);
                        if left == 0 {
                            prune_stale(&profile_for_cb, kept_cb.clone());
                        }
                        Ok(())
                    })),
                )
            };
            if started.is_err() {
                let left = remaining.get().saturating_sub(1);
                remaining.set(left);
                if left == 0 {
                    prune_stale(&profile, kept.clone());
                }
            }
        }
    }

    /// Lance la prochaine lecture ou écriture de réglages d'extension : une
    /// page vide de l'extension, invisible, avec ses droits (`chrome.storage`).
    fn next_settings_job(&mut self) {
        if self.settings_view.is_some() || !self.config.extensions || self.config.private {
            return;
        }
        let Some(job) = self.settings_jobs.pop_front() else { return };
        let page = self.config.profile_dir.join("extensions").join(&job.folder).join(SETTINGS_PAGE);
        if !page.is_file()
            && let Err(error) = std::fs::write(&page, "<!doctype html><meta charset=\"utf-8\"><title>TitanFox</title>")
        {
            eprintln!("titanfox-webview : page des réglages de {} : {error}", job.folder);
            self.shared.send(&EngineMsg::ExtensionSettings { folder: job.folder, json: None });
            return self.next_settings_job();
        }
        if self.context.is_none() {
            self.context = Some(WebContext::new(Some(self.config.profile_dir.join(self.webview_folder()))));
        }
        let args = browser_args(&self.config.gpu, self.smooth_scrolling, &self.config.engine_flags, self.config.devtools_port);
        let url = format!("chrome-extension://{}/{SETTINGS_PAGE}", job.runtime_id);
        let proxy = self.proxy.clone();
        let Some(context) = self.context.as_mut() else { return };
        let built = WebViewBuilder::new_with_web_context(context)
            .with_url(&url)
            .with_bounds(wry::Rect {
                position: PhysicalPosition::new(0, 0).into(),
                size: PhysicalSize::new(1, 1).into(),
            })
            .with_visible(false)
            .with_focused(false)
            .with_browser_extensions_enabled(true)
            .with_additional_browser_args(args)
            .with_on_page_load_handler(move |event, _| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = proxy.send_event(UserEvent::SettingsPageLoaded);
                }
            })
            .build_as_child(&*self.window);
        match built {
            Ok(view) => self.settings_view = Some((view, job, std::time::Instant::now())),
            Err(error) => {
                eprintln!("titanfox-webview : réglages de {} : {error}", job.folder);
                self.shared.send(&EngineMsg::ExtensionSettings { folder: job.folder, json: None });
                self.next_settings_job();
            },
        }
    }

    /// Écrit (le cas échéant) puis lit `chrome.storage.sync` ; le résultat est
    /// rangé dans `window.__tfSettings`, relu ensuite (les appels sont asynchrones).
    fn run_settings_script(&mut self) {
        let Some((view, job, _)) = &self.settings_view else { return };
        let write = job.write.as_deref().filter(|w| serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(w).is_ok());
        let script = format!(
            r#"(() => {{
  const fail = () => {{ window.__tfSettings = 'ERROR'; }};
  const area = globalThis.chrome && chrome.storage && chrome.storage.sync;
  if (!area) return fail();
  const read = () => area.get(null, (items) => {{
    if (chrome.runtime.lastError) return fail();
    window.__tfSettings = JSON.stringify(items || {{}});
  }});
  const next = {next};
  if (next) area.clear(() => chrome.runtime.lastError ? fail() : area.set(next, () => chrome.runtime.lastError ? fail() : read()));
  else read();
}})();"#,
            next = write.unwrap_or("null"),
        );
        let _ = view.evaluate_script(&script);
        self.schedule_settings_poll();
    }

    fn schedule_settings_poll(&self) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let _ = proxy.send_event(UserEvent::SettingsPoll);
        });
    }

    fn poll_settings(&mut self) {
        let Some((view, _, started)) = &self.settings_view else { return };
        if started.elapsed() > SETTINGS_TIMEOUT {
            return self.finish_settings_job(None);
        }
        let proxy = self.proxy.clone();
        let result = view.evaluate_script_with_callback("window.__tfSettings === undefined ? null : window.__tfSettings", move |result| {
            let _ = proxy.send_event(UserEvent::SettingsResult(result));
        });
        if result.is_err() {
            self.finish_settings_job(None);
        }
    }

    fn on_settings_result(&mut self, result: &str) {
        match serde_json::from_str::<Option<String>>(result) {
            Ok(Some(text)) if text == "ERROR" => self.finish_settings_job(None),
            Ok(Some(text)) => self.finish_settings_job(Some(text)),
            // Pas encore prêt : on relira.
            _ => self.schedule_settings_poll(),
        }
    }

    fn finish_settings_job(&mut self, json: Option<String>) {
        if let Some((_, job, _)) = self.settings_view.take() {
            self.shared.send(&EngineMsg::ExtensionSettings { folder: job.folder, json });
        }
        self.next_settings_job();
    }

    /// Ouvre le popup d'une extension Chrome (ex. Bitwarden) en surimpression
    /// en haut à droite de la zone de page, sous son icône de barre d'outils.
    fn open_extension_popup(&mut self, url: &str, right_x: i32) {
        self.extension_popup = None;
        let args = browser_args(&self.config.gpu, self.smooth_scrolling, &self.config.engine_flags, self.config.devtools_port);
        if self.context.is_none() {
            self.context = Some(WebContext::new(Some(self.config.profile_dir.join(self.webview_folder()))));
        }
        let (content_w, content_h) = self.shared.content_size.get().unwrap_or_else(|| {
            let size = self.window.inner_size();
            (size.width, size.height)
        });
        let scale = self.window.scale_factor();
        let width = ((400.0 * scale).round() as u32).min(content_w.saturating_sub(16).max(200));
        let height = ((580.0 * scale).round() as u32).min(content_h.saturating_sub(16).max(200));
        let max_x = (content_w as i32 - width as i32 - 8).max(0);
        let x = (right_x - width as i32).clamp(8.min(max_x), max_x);
        eprintln!(
            "titanfox-webview : popup d'extension {url} : x={x} largeur={width} hauteur={height} (contenu {content_w}x{content_h}, échelle {scale})"
        );
        let bounds = wry::Rect {
            position: PhysicalPosition::new(x, 0).into(),
            size: PhysicalSize::new(width.max(1), height.max(1)).into(),
        };
        let theme = if self.dark { wry::Theme::Dark } else { wry::Theme::Light };
        let opener = self.active.unwrap_or(1);
        let ipc_proxy = self.proxy.clone();
        let close_proxy = self.proxy.clone();
        let Some(context) = self.context.as_mut() else { return };
        let mut builder = WebViewBuilder::new_with_web_context(context)
            .with_url(url)
            .with_bounds(bounds)
            .with_visible(true)
            .with_focused(true)
            .with_devtools(true)
            .with_theme(theme)
            .with_initialization_script(LINK_NEW_TAB_SCRIPT)
            .with_initialization_script(POPUP_SIZE_SCRIPT)
            .with_ipc_handler(move |request| {
                let body = request.body();
                if let Some(size) = body.strip_prefix("__tf_popup_size:") {
                    let mut parts = size.split(',').map(|n| n.trim().parse::<u32>().ok());
                    if let (Some(Some(width)), Some(Some(height))) = (parts.next(), parts.next()) {
                        let _ = ipc_proxy.send_event(UserEvent::ExtensionPopupSize { width, height });
                    }
                } else if let Some(target) = body.strip_prefix("__tf_open_tab:") {
                    let _ = ipc_proxy.send_event(UserEvent::OpenTab { opener, url: target.to_owned(), background: true });
                } else if let Some(target) = body.strip_prefix("__tf_open_tab_fg:") {
                    let _ = ipc_proxy.send_event(UserEvent::OpenTab { opener, url: target.to_owned(), background: false });
                }
            })
            .with_browser_accelerator_keys(true)
            .with_default_context_menus(true)
            .with_additional_browser_args(args);
        if !self.shared.incognito {
            builder = builder.with_browser_extensions_enabled(true);
        }
        match builder.build_as_child(&*self.window) {
            Ok(webview) => {
                let core = webview.webview();
                let controller = webview.controller();
                if let Err(error) = watch_new_windows(&self.shared, opener, &core) {
                    eprintln!("titanfox-webview : fenêtres du popup d'extension : {error}");
                }
                let perm_shared = self.shared.clone();
                let mut token = Default::default();
                unsafe {
                    let _ = core.add_WindowCloseRequested(
                        &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                            let _ = close_proxy.send_event(UserEvent::CloseExtensionPopup);
                            Ok(())
                        })),
                        &mut token,
                    );
                    let _ = core.add_PermissionRequested(
                        &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                            let Some(args) = args else { return Ok(()) };
                            let mut uri = PWSTR::null();
                            args.Uri(&mut uri)?;
                            let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                            args.PermissionKind(&mut kind)?;
                            let deferral = args.GetDeferral()?;
                            let request = perm_shared.next_request.get();
                            perm_shared.next_request.set(request + 1);
                            perm_shared.permissions.borrow_mut().insert(request, (args, deferral));
                            perm_shared.send(&EngineMsg::PermissionRequest {
                                id: opener,
                                request,
                                origin: take_pwstr(uri),
                                kind: permission_name(kind).into(),
                            });
                            Ok(())
                        })),
                        &mut token,
                    );
                    let mut hwnd = HWND::default();
                    if controller.ParentWindow(&mut hwnd).is_ok() && !hwnd.is_invalid() {
                        let _ = SetWindowPos(
                            hwnd,
                            Some(HWND_TOP),
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                        );
                    }
                }
                // Donne le focus OS au moteur (indispensable pour Windows Hello / WebAuthn
                // dans le popup d'une extension comme Bitwarden).
                platform::focus(&self.window);
                let _ = webview.focus();
                self.extension_popup = Some(webview);
            },
            Err(error) => eprintln!("titanfox-webview : popup d'extension : {error}"),
        }
    }

    /// Popup d'extension à la taille de son contenu (bornes de Chrome :
    /// 800 × 600 au plus), bord droit gardé sous le bouton de la barre.
    fn fit_extension_popup(&mut self, css_width: u32, css_height: u32) {
        let Some(popup) = self.extension_popup.as_ref() else { return };
        let Ok(current) = popup.bounds() else { return };
        let scale = self.window.scale_factor();
        let (content_w, content_h) = self.shared.content_size.get().unwrap_or_else(|| {
            let size = self.window.inner_size();
            (size.width, size.height)
        });
        let width = ((css_width.clamp(200, 800) as f64 * scale).round() as u32).min(content_w.saturating_sub(16).max(200));
        let height = ((css_height.clamp(100, 600) as f64 * scale).round() as u32).min(content_h.saturating_sub(16).max(100));
        let position: PhysicalPosition<i32> = current.position.to_physical(scale);
        let old_size: PhysicalSize<u32> = current.size.to_physical(scale);
        if (old_size.width, old_size.height) == (width, height) {
            return;
        }
        let right = position.x + old_size.width as i32;
        let max_x = (content_w as i32 - width as i32 - 8).max(0);
        let x = (right - width as i32).clamp(8.min(max_x), max_x);
        eprintln!("titanfox-webview : popup d'extension ajusté à {width}x{height} (contenu {css_width}x{css_height} CSS)");
        let _ = popup.set_bounds(wry::Rect {
            position: PhysicalPosition::new(x, position.y).into(),
            size: PhysicalSize::new(width, height).into(),
        });
    }

    /// Événements de WebView2 que wry ne transmet pas.
    fn attach_events(
        shared_ref: &Rc<Shared>,
        id: TabId,
        core: &ICoreWebView2,
        controller: &ICoreWebView2Controller,
    ) -> windows::core::Result<()> {
        let mut token = Default::default();
        // SAFETY: inscriptions COM sur des objets vivants ; les rappels sont
        // appelés sur ce thread tant que la WebView existe.
        unsafe {
            // Processus arrêtés : la page n'est plus qu'une zone blanche sans
            // le dire. Page plantée : le shell affiche « Cette page a planté »
            // et son bouton ; processus principal : tout le moteur est mort.
            let shared = shared_ref.clone();
            core.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |sender, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_PROCESS_FAILED_KIND::default();
                    args.ProcessFailedKind(&mut kind)?;
                    let reason = process_failure_reason(&args);
                    match kind {
                        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_EXITED => {
                            eprintln!("titanfox-webview : onglet {id} : processus de la page arrêté ({reason})");
                            shared.close_page_dialog(id);
                            shared.send(&EngineMsg::Crashed { id, reason: format!("Le processus de la page s'est arrêté ({reason}).") });
                        },
                        COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED => {
                            let _ = shared.proxy.send_event(UserEvent::BrowserProcessExited);
                        },
                        COREWEBVIEW2_PROCESS_FAILED_KIND_RENDER_PROCESS_UNRESPONSIVE => {
                            // Répété par WebView2 tant que cela dure. La
                            // question sans effet n'aura sa réponse que si la
                            // page se remet à vivre.
                            eprintln!("titanfox-webview : onglet {id} : la page ne répond plus");
                            shared.send(&EngineMsg::PageFrozen { id, frozen: true, pid: None });
                            if shared.frozen.borrow_mut().insert(id)
                                && let Some(core) = &sender
                            {
                                let shared = shared.clone();
                                let answered = ExecuteScriptCompletedHandler::create(Box::new(move |_, _| {
                                    if shared.frozen.borrow_mut().remove(&id) {
                                        shared.send(&EngineMsg::PageFrozen { id, frozen: false, pid: None });
                                    }
                                    Ok(())
                                }));
                                let _ = core.ExecuteScript(&HSTRING::from("0"), &answered);
                            }
                        },
                        // Cadre, GPU, utilitaire… : WebView2 les relance seul.
                        other => eprintln!("titanfox-webview : onglet {id} : processus de WebView2 arrêté (type {}, {reason})", other.0),
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let shared = shared_ref.clone();
            core.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(core) = sender {
                        shared.send(&EngineMsg::UrlChanged { id, url: source(&core) });
                        // Le shell efface le titre quand l'adresse change ; WebView2
                        // a pu l'annoncer juste avant : il est renvoyé.
                        let title = document_title(&core);
                        if !title.is_empty() {
                            shared.send(&EngineMsg::TitleChanged { id, title: Some(title) });
                        }
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let shared = shared_ref.clone();
            core.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(core) = sender {
                        let (mut back, mut forward) = (BOOL::default(), BOOL::default());
                        core.CanGoBack(&mut back)?;
                        core.CanGoForward(&mut forward)?;
                        shared.send(&EngineMsg::HistoryChanged {
                            id,
                            can_go_back: back.as_bool(),
                            can_go_forward: forward.as_bool(),
                        });
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let proxy = shared_ref.proxy.clone();
            core.add_WindowCloseRequested(
                &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                    let _ = proxy.send_event(UserEvent::CloseTab { id });
                    Ok(())
                })),
                &mut token,
            )?;

            if let Ok(core15) = core.cast::<ICoreWebView2_15>() {
                let shared = shared_ref.clone();
                core15.add_FaviconChanged(
                    &FaviconChangedEventHandler::create(Box::new(move |sender, _| {
                        let Some(core) = sender else { return Ok(()) };
                        let shared = shared.clone();
                        core.cast::<ICoreWebView2_15>()?.GetFavicon(
                            COREWEBVIEW2_FAVICON_IMAGE_FORMAT_PNG,
                            &GetFaviconCompletedHandler::create(Box::new(move |result, stream| {
                                let png = result
                                    .ok()
                                    .and(stream)
                                    .and_then(|stream| read_stream(&stream).ok())
                                    .and_then(|bytes| favicon_png(&bytes));
                                shared.send(&EngineMsg::Favicon { id, png });
                                Ok(())
                            })),
                        )
                    })),
                    &mut token,
                )?;
            }

            let shared = shared_ref.clone();
            controller.add_GotFocus(
                &FocusChangedEventHandler::create(Box::new(move |_, _| {
                    shared.send(&EngineMsg::PageFocused { id });
                    // Un clic dans la page : les menus du shell se ferment.
                    shared.send(&EngineMsg::ContentFocused);
                    shared.send(&EngineMsg::ContentPointerDown);
                    Ok(())
                })),
                &mut token,
            )?;

            // « Ouvrir le lien à côté », sous « Ouvrir le lien dans un nouvel onglet ».
            if let Ok(core11) = core.cast::<ICoreWebView2_11>() {
                let shared = shared_ref.clone();
                let _ = core11.add_ContextMenuRequested(
                    &ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args
                            && let Err(error) = add_beside_item(&shared, id, &args)
                        {
                            eprintln!("titanfox-webview : menu d'un lien : {error}");
                        }
                        Ok(())
                    })),
                    &mut token,
                );
            }

            let shared = shared_ref.clone();
            controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    args.KeyEventKind(&mut kind)?;
                    if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN && kind != COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN {
                        return Ok(());
                    }
                    let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                    args.PhysicalKeyStatus(&mut status)?;
                    let mut key = 0u32;
                    args.VirtualKey(&mut key)?;
                    let down = |vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY| GetKeyState(vk.0 as i32) < 0;
                    let Some(shortcut) = shortcuts::from_virtual_key(key, down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU))
                    else {
                        return Ok(());
                    };
                    args.SetHandled(true)?;
                    // Une touche maintenue ne répète pas l'action.
                    if status.WasKeyDown.as_bool() {
                        return Ok(());
                    }
                    if matches!(shortcut, Shortcut::FocusAddressBar | Shortcut::NewTab) {
                        platform::focus_shell();
                    }
                    shared.send(&EngineMsg::Shortcut { shortcut });
                    Ok(())
                })),
                &mut token,
            )?;

            // --- Son : l'onglet joue de l'audio, son coupé.
            if let Ok(core8) = core.cast::<ICoreWebView2_8>() {
                let report = {
                    let shared = shared_ref.clone();
                    move |core: Option<ICoreWebView2>| -> windows::core::Result<()> {
                        let Some(core8) = core.and_then(|c| c.cast::<ICoreWebView2_8>().ok()) else { return Ok(()) };
                        let (mut playing, mut muted) = (BOOL::default(), BOOL::default());
                        core8.IsDocumentPlayingAudio(&mut playing)?;
                        core8.IsMuted(&mut muted)?;
                        shared.send(&EngineMsg::Audible { id, playing: playing.as_bool(), muted: muted.as_bool() });
                        Ok(())
                    }
                };
                let report2 = report.clone();
                core8.add_IsDocumentPlayingAudioChanged(
                    &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(move |sender, _| report(sender))),
                    &mut token,
                )?;
                core8.add_IsMutedChanged(
                    &IsMutedChangedEventHandler::create(Box::new(move |sender, _| report2(sender))),
                    &mut token,
                )?;
            }

            // --- Plein écran demandé par la page (vidéo).
            let shared = shared_ref.clone();
            core.add_ContainsFullScreenElementChanged(
                &ContainsFullScreenElementChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(core) = sender {
                        let mut fullscreen = BOOL::default();
                        core.ContainsFullScreenElement(&mut fullscreen)?;
                        shared.send(&EngineMsg::PageFullscreen { id, fullscreen: fullscreen.as_bool() });
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            // --- Zoom : Ctrl+molette dans la page.
            let shared = shared_ref.clone();
            controller.add_ZoomFactorChanged(
                &ZoomFactorChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(controller) = sender {
                        let mut zoom = 1.0f64;
                        controller.ZoomFactor(&mut zoom)?;
                        shared.send(&EngineMsg::ZoomChanged { id, zoom: zoom as f32 });
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            // --- Autorisations : la réponse vient du shell (report de WebView2).
            let shared = shared_ref.clone();
            core.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                    let Some(args) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                    args.PermissionKind(&mut kind)?;
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    let origin = url::Url::parse(&uri).map(|u| u.origin().ascii_serialization()).unwrap_or(uri);
                    let deferral = args.GetDeferral()?;
                    let request = shared.next_request.get();
                    shared.next_request.set(request + 1);
                    shared.permissions.borrow_mut().insert(request, (args.clone(), deferral));
                    shared.send(&EngineMsg::PermissionRequest { id, request, origin, kind: permission_name(kind).into() });
                    Ok(())
                })),
                &mut token,
            )?;

            // --- Téléchargements : confiés au gestionnaire du shell, avec les
            // cookies de la page (téléchargements réservés aux connectés).
            if let Ok(core4) = core.cast::<ICoreWebView2_4>() {
                let shared = shared_ref.clone();
                core4.add_DownloadStarting(
                    &DownloadStartingEventHandler::create(Box::new(move |sender, args| {
                        let (Some(core), Some(args)) = (sender, args) else { return Ok(()) };
                        let operation = args.DownloadOperation()?;
                        let mut uri = PWSTR::null();
                        operation.Uri(&mut uri)?;
                        let url = take_pwstr(uri);
                        // Les téléchargements blob:/data: (exports côté page) restent dans WebView2.
                        let lower = url.to_ascii_lowercase();
                        if !lower.starts_with("http://") && !lower.starts_with("https://") {
                            return Ok(());
                        }
                        let mut path = PWSTR::null();
                        args.ResultFilePath(&mut path)?;
                        let filename = PathBuf::from(take_pwstr(path))
                            .file_name()
                            .map(|name| name.to_string_lossy().into_owned());
                        let mut total = 0i64;
                        let _ = operation.TotalBytesToReceive(&mut total);
                        args.SetCancel(true)?;
                        let _ = args.SetHandled(true);
                        let referrer = Some(source(&core)).filter(|s| !s.is_empty());
                        let user_agent = core.Settings().ok().and_then(|settings| {
                            let settings = settings.cast::<ICoreWebView2Settings2>().ok()?;
                            let mut agent = PWSTR::null();
                            settings.UserAgent(&mut agent).ok()?;
                            Some(take_pwstr(agent))
                        });
                        let size = (total > 0).then_some(total as u64);
                        let send = {
                            let shared = shared.clone();
                            let (url, referrer, filename, user_agent) = (url.clone(), referrer.clone(), filename.clone(), user_agent.clone());
                            move |cookies: Option<String>| {
                                shared.send(&EngineMsg::Download {
                                    id,
                                    url: url.clone(),
                                    referrer: referrer.clone(),
                                    cookies,
                                    user_agent: user_agent.clone(),
                                    filename: filename.clone(),
                                    size,
                                });
                            }
                        };
                        let manager = core.cast::<ICoreWebView2_2>().and_then(|core2| core2.CookieManager());
                        match manager {
                            Ok(manager) => {
                                let send_with = send.clone();
                                let started = manager.GetCookies(
                                    &HSTRING::from(url.as_str()),
                                    &GetCookiesCompletedHandler::create(Box::new(move |result, list| {
                                        let cookies = result.ok().and(list).map(|list| cookie_header(&list)).filter(|c| !c.is_empty());
                                        send_with(cookies);
                                        Ok(())
                                    })),
                                );
                                if started.is_err() {
                                    send(None);
                                }
                            },
                            Err(_) => send(None),
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }

            // --- Liens magnet ouverts par la page (protocole externe).
            if let Ok(core18) = core.cast::<ICoreWebView2_18>() {
                let proxy = shared_ref.proxy.clone();
                core18.add_LaunchingExternalUriScheme(
                    &LaunchingExternalUriSchemeEventHandler::create(Box::new(move |_, args| {
                        let Some(args) = args else { return Ok(()) };
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let url = take_pwstr(uri);
                        if url.to_ascii_lowercase().starts_with("magnet:") {
                            args.SetCancel(true)?;
                            let _ = proxy.send_event(UserEvent::Magnet { id, url });
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }

            let shared = shared_ref.clone();
            let starting = shared_ref.clone();
            core.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    let mut navigation = 0;
                    if let Some(args) = args
                        && args.NavigationId(&mut navigation).is_ok()
                    {
                        starting.navigations.borrow_mut().insert(id, navigation);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            core.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                    let Some(args) = args else { return Ok(()) };
                    // Navigation remplacée par une autre (adresse nettoyée,
                    // passage en https) : c'est l'autre qui terminera.
                    let mut navigation = 0;
                    let _ = args.NavigationId(&mut navigation);
                    if shared.navigations.borrow().get(&id).is_none_or(|last| *last == navigation) {
                        shared.loads.borrow_mut().finished(Page::Tab(id), Instant::now());
                        shared.send(&EngineMsg::LoadStateChanged { id, state: LoadState::Complete });
                        let _ = shared.proxy.send_event(UserEvent::LoadFinished { id });
                    }
                    // Première page web chargée : la fenêtre redevient un onglet ordinaire.
                    // (Aperçus de la carte au survol : demandés par le shell au survol
                    // et en quittant l'onglet, plus après chaque navigation.)
                    if sender.as_ref().is_some_and(|core| source(core).starts_with("http")) {
                        shared.fresh_windows.borrow_mut().remove(&id);
                    }
                    let mut ok = BOOL::default();
                    let _ = args.IsSuccess(&mut ok);
                    if let Some(orig_http) = shared.https_upgraded.borrow_mut().remove(&id)
                        && !ok.as_bool()
                    {
                        if let Some(host) = url::Url::parse(&orig_http)
                            .ok()
                            .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
                        {
                            shared.https_fallback_hosts.borrow_mut().insert(host);
                        }
                        let _ = shared.proxy.send_event(UserEvent::RedirectTab {
                            id,
                            url: orig_http,
                            original_http: None,
                        });
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            // Toutes les requêtes des documents et cadres passent par le bloqueur.
            // On utilise `DOCUMENT` (et non `ALL`) pour éviter le deadlock connu de
            // WebView2 sur l'initialisation des Service Workers au démarrage à froid
            // (ex. squelette YouTube figé sans rechargement manuel).
            // Avec le bloqueur intégré au moteur, seules les pages passent par
            // TitanFox (sauf l'onglet inspecté) : voir `native_blocker`.
            let fast = shared_ref.native_fast.get() && shared_ref.network_capture.get() != Some(id);
            native_blocker::add_request_filter(core, native_blocker::filter_context(fast))?;
            if shared_ref.optimizing.enabled() {
                optimize::watch_images(core, true);
            }
            let shared = shared_ref.clone();
            core.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |sender, args| {
                    if let (Some(core), Some(args)) = (sender, args) {
                        shared.on_request(id, &core, &args);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        watch_new_windows(shared_ref, id, core)
    }

    /// Ouvre les fenêtres demandées par les pages : une popup si la page a
    /// demandé une taille ou une position (connexion OAuth, paiement…), comme
    /// dans Chrome et Firefox, sinon un onglet. Les fenêtres des extensions,
    /// et toute fenêtre qui n'a pas pu être créée, sont ouvertes par WebView2
    /// lui-même, toujours liées à la page.
    fn open_new_windows(&mut self, event_loop: &ActiveEventLoop) {
        // Les plus récentes attendent leur propre événement (voir `CLICK_DELAY`).
        let (requests, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut *self.shared.new_windows.borrow_mut())
            .into_iter()
            .partition(|request| request.received.elapsed() >= CLICK_DELAY);
        self.shared.new_windows.borrow_mut().extend(waiting);
        for request in requests {
            // Fenêtre publicitaire (domaine des listes, site bloqué) : refusée
            // avant d'ouvrir quoi que ce soit ; `window.open` rend `null`.
            let opener_page = self.shared.documents.borrow().get(&request.opener).cloned().unwrap_or_default();
            let known = self.shared.blocker.borrow().should_block_popup(&request.uri, &opener_page);
            let click = self
                .shared
                .clicks
                .borrow()
                .get(&request.opener)
                .filter(|(_, at)| request.received.saturating_duration_since(*at) < CLICK_MAX_AGE)
                .map(|(click, _)| click.clone());
            if known || self.is_suspicious_window(&request, &opener_page, click.as_ref()) {
                request.decline();
                self.shared.window_blocked(request.opener, &request.uri, known);
                continue;
            }
            let opened = if popup::is_extension_page(&request.uri) {
                // Fenêtre d'une extension (Bitwarden : déverrouillage, clé
                // d'accès…) : WebView2 la laisse vide dans sa propre fenêtre ;
                // le popup d'extension, lui, fait tourner ses pages. Il se
                // pose en haut à droite de la page, sous les icônes.
                request.decline();
                let right = self.shared.content_size.get().map_or(0, |(width, _)| width as i32) - 8;
                self.open_extension_popup(&request.uri, right);
                if self.extension_popup.is_some() {
                    self.shared.send(&EngineMsg::ExtensionPopupOpened);
                }
                continue;
            } else if popup::is_popup(request.size, request.position) {
                self.open_popup_window(event_loop, &request)
            } else {
                // Le lien touché : l'onglet s'ouvre tout de suite. Sinon, il
                // attend sa vraie page (redirections vers une publicité).
                let at_once = popup::follows_link(&request.uri, click.as_ref());
                self.open_window_tab(&request, at_once)
            };
            if let Err(error) = opened {
                eprintln!("titanfox-webview : fenêtre demandée par la page ({}) : {error}", request.uri);
                request.fall_back();
            }
        }
    }

    /// Fenêtre hors des listes mais au comportement de publicité.
    fn is_suspicious_window(&self, request: &NewWindowRequest, opener_page: &str, click: Option<&popup::Click>) -> bool {
        if popup::is_extension_page(&request.uri) || popup::is_extension_page(opener_page) {
            return false;
        }
        let blocker = self.shared.blocker.borrow();
        if !blocker.enabled() || blocker.is_excepted(opener_page) {
            return false;
        }
        let policy = self.shared.popup_policy.borrow();
        let (level, allowed) = (&policy.0, &policy.1);
        let host = url::Url::parse(opener_page).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default();
        if allowed.iter().any(|site| host == *site || host.strip_suffix(site.as_str()).is_some_and(|rest| rest.ends_with('.'))) {
            return false;
        }
        let web = request.uri.starts_with("http");
        let same_as = |page: &str| web && page.starts_with("http") && !scripts::is_third_party(&request.uri, page);
        popup::is_suspicious(
            *level,
            &popup::Opening {
                url: &request.uri,
                same_site: same_as(opener_page) || request.frame.as_deref().is_some_and(same_as),
                user_initiated: request.user_initiated,
                click,
            },
        )
    }

    /// Montre au shell une fenêtre retenue, avec l'état de sa page.
    fn reveal_window(&mut self, id: TabId) {
        let Some(opener) = self.shared.held_windows.borrow_mut().remove(&id) else { return };
        let Some(tab) = self.tabs.get(&id) else { return };
        self.shared.send(&EngineMsg::TabOpened { id, opener, background: false });
        let progress = self.shared.loads.borrow().progress(Page::Tab(id));
        let mut url = source(&tab.core);
        if (url.is_empty() || url == "about:blank") && progress.is_some() {
            url = self.shared.documents.borrow().get(&id).cloned().unwrap_or(url);
        }
        if url.is_empty() {
            url = "about:blank".to_owned();
        }
        self.shared.send(&EngineMsg::UrlChanged { id, url });
        let mut title = PWSTR::null();
        // SAFETY: appel COM sur une WebView vivante.
        if unsafe { tab.core.DocumentTitle(&mut title) }.is_ok() {
            let title = take_pwstr(title);
            if !title.is_empty() {
                self.shared.send(&EngineMsg::TitleChanged { id, title: Some(title) });
            }
        }
        let state = match progress {
            Some(true) => LoadState::HeadParsed,
            Some(false) => LoadState::Started,
            // Fenêtre vide que la page remplit elle-même : rien ne charge.
            None => LoadState::Complete,
        };
        self.shared.send(&EngineMsg::LoadStateChanged { id, state });
    }

    /// Nouvel onglet demandé par une page, lié à elle ; montré `at_once`, ou
    /// quand sa page arrive.
    fn open_window_tab(&mut self, request: &NewWindowRequest, at_once: bool) -> Result<(), String> {
        let id = self.shared.next_tab_id.get();
        let webview = tab_builder(WebViewBuilder::new().with_environment(request.environment.clone()), &self.shared, id)
            .with_bounds(self.full_bounds())
            .with_visible(false)
            .with_focused(false)
            .build_as_child(&*self.window)
            .map_err(|error| format!("création de la WebView : {error}"))?;
        let core = webview.webview();
        self.apply_user_agent(&core, false);
        request.accept(&core)?;
        self.shared.next_tab_id.set(id + 1);
        // Après `SetNewWindow` : WebView2 demande d'y inscrire le filtre des
        // requêtes (bloqueur) ensuite.
        if let Err(error) = Self::attach_events(&self.shared, id, &core, &webview.controller()) {
            eprintln!("titanfox-webview : événements de l'onglet {id} : {error}");
        }
        self.apply_tracking_prevention(&core);
        self.apply_default_bg(&webview);
        self.apply_memory_target(&core);
        self.apply_reduced_motion(&core, None);
        let runtime_script_id = Rc::new(RefCell::new(None));
        self.install_runtime_script(&core, &runtime_script_id);
        let addon_script_ids = Rc::default();
        self.install_addon_scripts(&core, &addon_script_ids);
        self.tabs.insert(id, Tab { webview, core, runtime_script_id, addon_script_ids, suspended: false, keep_awake: false, driven: Driven::default(), aside: false });
        self.openers.insert(id, request.opener);
        let opener_page = self.shared.documents.borrow().get(&request.opener).cloned().unwrap_or_default();
        self.shared.fresh_windows.borrow_mut().insert(id, (request.opener, opener_page));
        // Le shell le place à côté de la page d'origine et répondra par ActivateTab.
        self.shared.held_windows.borrow_mut().insert(id, request.opener);
        if at_once {
            self.reveal_window(id);
        } else {
            let proxy = self.proxy.clone();
            std::thread::spawn(move || {
                std::thread::sleep(HOLD_MAX);
                let _ = proxy.send_event(UserEvent::RevealWindow { id });
            });
        }
        Ok(())
    }

    /// Fenêtre popup demandée par une page : posée sur la page (centrée, ou à
    /// la position demandée si elle tient à l'écran), au-dessus du navigateur.
    /// La page d'origine reste affichée et active pendant la connexion.
    fn open_popup_window(&mut self, event_loop: &ActiveEventLoop, request: &NewWindowRequest) -> Result<(), String> {
        let scale = self.window.scale_factor();
        let origin = self.window.outer_position().unwrap_or_default();
        let size = self.window.inner_size();
        let page = Rect { x: origin.x, y: origin.y, width: size.width, height: size.height };
        let screen = self.window.current_monitor().map_or(page, |monitor| {
            let (position, size) = (monitor.position(), monitor.size());
            Rect { x: position.x, y: position.y, width: size.width, height: size.height }
        });
        let place = popup::place(request.size, request.position, scale, page, screen);
        let mut attributes = Window::default_attributes()
            .with_title(popup::initial_title(&request.uri))
            .with_window_icon(window_icon())
            .with_inner_size(PhysicalSize::new(place.width, place.height))
            .with_position(PhysicalPosition::new(place.x, place.y))
            .with_min_inner_size(LogicalSize::new(popup::MIN_SIZE.0, popup::MIN_SIZE.1))
            .with_theme(Some(if self.dark { winit::window::Theme::Dark } else { winit::window::Theme::Light }))
            .with_visible(false)
            .with_skip_taskbar(true);
        // Possédée par la zone de page : toujours au-dessus du navigateur,
        // réduite et fermée avec lui.
        if let Some(owner) = window_hwnd(&self.window) {
            attributes = attributes.with_owner_window(owner);
        }
        let window = Rc::new(event_loop.create_window(attributes).map_err(|error| format!("fenêtre popup : {error}"))?);

        let id = self.shared.next_tab_id.get();
        let title_window = Rc::downgrade(&window);
        let theme = if self.dark { wry::Theme::Dark } else { wry::Theme::Light };
        let webview = WebViewBuilder::new()
            .with_environment(request.environment.clone())
            .with_incognito(self.shared.incognito)
            .with_devtools(true)
            .with_hotkeys_zoom(true)
            .with_theme(theme)
            .with_browser_accelerator_keys(true)
            .with_default_context_menus(true)
            .with_document_title_changed_handler(move |title| {
                if let Some(window) = title_window.upgrade()
                    && !title.trim().is_empty()
                {
                    window.set_title(&title);
                }
            })
            .build(&*window)
            .map_err(|error| format!("création de la WebView : {error}"))?;
        let core = webview.webview();
        self.apply_user_agent(&core, false);
        request.accept(&core)?;
        self.shared.next_tab_id.set(id + 1);

        let proxy = self.proxy.clone();
        let mut token = Default::default();
        // SAFETY: inscription COM sur une WebView vivante.
        unsafe {
            let _ = core.add_WindowCloseRequested(
                &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                    let _ = proxy.send_event(UserEvent::ClosePopupWindow { id });
                    Ok(())
                })),
                &mut token,
            );
        }
        // Une fenêtre ouverte depuis la popup suit les mêmes règles.
        if let Err(error) = watch_new_windows(&self.shared, request.opener, &core) {
            eprintln!("titanfox-webview : fenêtres de la popup {id} : {error}");
        }
        window.set_visible(true);
        window.focus_window();
        let _ = webview.focus();
        self.popup_windows.insert(id, PopupWindow { _webview: webview, window, opener: request.opener });
        Ok(())
    }

    /// Ferme une fenêtre popup et rend la main à la page.
    fn close_popup_window(&mut self, id: TabId) {
        let Some(popup) = self.popup_windows.remove(&id) else { return };
        popup.window.set_visible(false);
        drop(popup);
        if self.visible {
            platform::focus(&self.window);
            if let Some(tab) = self.active.and_then(|id| self.tabs.get(&id)) {
                let _ = tab.webview.focus();
            }
        }
    }

    /// L'onglet `id` a-t-il ouvert un onglet ou une popup encore ouverts ?
    fn has_open_windows(&self, id: TabId) -> bool {
        self.popup_windows.values().any(|popup| popup.opener == id)
            || self.openers.iter().any(|(child, opener)| *opener == id && self.tabs.contains_key(child))
    }

    fn activate(&mut self, id: TabId) {
        self.extension_popup = None;
        if !self.tabs.contains_key(&id) {
            return;
        }
        let suspend_bg = self.shared.performance.borrow().suspend_background_tabs;
        let previous = self.active.replace(id).filter(|previous| *previous != id);
        self.resume_tab(id);
        // Nouvel actif : la place des deux pages arrive avec `SetBeside`.
        // La nouvelle page s'affiche avant que l'ancienne soit masquée : jamais
        // d'instant où la zone de rendu est vide.
        self.place_shown_tabs();
        if let Some(previous) = previous.filter(|previous| !self.is_shown(*previous)) {
            self.put_away(previous);
            if suspend_bg {
                self.suspend_tab(previous);
            }
        }
        self.dialogs_follow_the_active_tab(id);
    }

    fn remove(&mut self, id: TabId) {
        self.tabs.remove(&id);
        self.openers.remove(&id);
        self.shared.fresh_windows.borrow_mut().remove(&id);
        self.shared.held_windows.borrow_mut().remove(&id);
        self.shared.clicks.borrow_mut().remove(&id);
        self.shared.navigations.borrow_mut().remove(&id);
        self.shared.blocked.borrow_mut().remove(&id);
        self.shared.documents.borrow_mut().remove(&id);
        self.shared.loads.borrow_mut().forget(Page::Tab(id));
        self.shared.https_upgraded.borrow_mut().remove(&id);
        self.shared.close_page_dialog(id);
        self.shared.frozen.borrow_mut().remove(&id);
        if self.active == Some(id) {
            self.active = None;
        }
        if self.beside.is_some_and(|beside| beside.id == id) {
            self.beside = None;
        }
        if self.shared.network_capture.get() == Some(id) {
            self.shared.network_capture.set(None);
        }
    }

    fn set_bounds(&mut self, rect: Rect, visible: bool) {
        let visible = visible && rect.width > 0 && rect.height > 0;
        let size_changed = rect.width > 0
            && rect.height > 0
            && self.shared.content_size.replace(Some((rect.width, rect.height))) != Some((rect.width, rect.height));
        if rect.width > 0 && rect.height > 0 {
            platform::place(&self.window, rect);
        }
        let visibility_changed = self.visible != visible;
        if visibility_changed {
            self.visible = visible;
            if !visible {
                self.extension_popup = None;
            }
            platform::show(&self.window, visible);
            for id in self.active.into_iter().chain(self.beside.map(|beside| beside.id)) {
                if let Some(tab) = self.tabs.get(&id) {
                    let _ = tab.webview.set_visible(visible);
                }
            }
        }
        if visible && (size_changed || visibility_changed) {
            self.sync_all_bounds();
        }
        if visible && self.panel_visible {
            platform::raise_top(&self.panel_window);
        }
    }

    fn handle_shell(&mut self, msg: ShellMsg) {
        match msg {
            ShellMsg::CreateTab { id, url, background } => {
                if let Err(error) = self.create_tab(id, &url, background) {
                    eprintln!("titanfox-webview : onglet {id} : {error}");
                    self.shared.send(&EngineMsg::Crashed { id, reason: error });
                }
            },
            ShellMsg::CloseTab { id } => self.remove(id),
            ShellMsg::ActivateTab { id } => self.activate(id),
            ShellMsg::Navigate { id, url } => {
                if let Some(tab) = self.tabs.get(&id) {
                    let _ = tab.webview.load_url(&url);
                }
            },
            // SAFETY (trois branches) : appels COM sur une WebView vivante.
            ShellMsg::GoBack { id } => {
                if let Some(tab) = self.tabs.get(&id) {
                    let _ = unsafe { tab.core.GoBack() };
                }
            },
            ShellMsg::GoForward { id } => {
                if let Some(tab) = self.tabs.get(&id) {
                    let _ = unsafe { tab.core.GoForward() };
                }
            },
            ShellMsg::Reload { id } => {
                if self.native_defers_reload(id) {
                    return;
                }
                if let Some(tab) = self.tabs.get(&id) {
                    let _ = unsafe { tab.core.Reload() };
                }
            },
            ShellMsg::SetBounds { rect, visible } => self.set_bounds(rect, visible),
            ShellMsg::SetZoom { id, zoom } => {
                if let Some(tab) = self.tabs.get(&id) {
                    let _ = tab.webview.zoom(f64::from(zoom.clamp(0.25, 5.0)));
                }
            },
            ShellMsg::SetColorScheme { dark } => {
                self.dark = dark;
                self.shared.dark.set(dark);
                let theme = if dark { wry::Theme::Dark } else { wry::Theme::Light };
                for tab in self.tabs.values() {
                    let _ = tab.webview.set_theme(theme);
                    self.apply_default_bg(&tab.webview);
                }
                for panel in self.side_panels.values() {
                    let _ = panel.webview.set_theme(theme);
                    self.apply_default_bg(&panel.webview);
                }
            },
            ShellMsg::SetAdblock { enabled, lists, user_filters } => {
                let generation = self.shared.blocker.borrow_mut().configure(enabled);
                self.native.set_adblock(enabled, generation);
                if enabled {
                    let database = self.config.database.clone();
                    let proxy = self.proxy.clone();
                    // Bloqueur intégré au moteur : les mêmes listes deviennent une extension.
                    let native_base = self.native.base_for_lists();
                    let wanted_lists = lists.len();
                    blocker::spawn_loader_with_lists(
                        move || {
                            database.and_then(|path| {
                                ListCache::open(&path)
                                    .inspect_err(|e| eprintln!("titanfox-webview : cache des listes indisponible : {e}"))
                                    .ok()
                            })
                        },
                        lists,
                        user_filters,
                        move |filters, rules, texts| {
                            let _ = proxy.send_event(UserEvent::Filters { filters: Box::new(filters), rules, generation });
                            // Listes pas encore téléchargées (premier lancement) : TitanFox
                            // filtre avec ses règles de base, l'extension les attend.
                            let loaded = texts.len().saturating_sub(1);
                            if let Some(base) = &native_base
                                && (loaded > 0 || wanted_lists == 0)
                            {
                                let _ = proxy.send_event(UserEvent::Native(native_blocker::prepare(base, generation, texts)));
                            }
                        },
                    );
                } else {
                    self.shared.send(&EngineMsg::AdblockStatus { enabled: false, rules: 0 });
                }
                self.native_advance();
            },
            ShellMsg::SetAdblockExceptions { hosts } => {
                self.native.set_exceptions(&hosts);
                self.shared.blocker.borrow_mut().set_exceptions(hosts);
                self.native_advance();
            },
            // Pris en compte à la création de l'environnement (premier onglet).
            ShellMsg::SetSmoothScrolling { enabled } => self.smooth_scrolling = enabled,
            ShellMsg::Cdp { id, request, session, method, params } => {
                self.cdp(id, request, session.as_deref(), &method, params);
            },
            ShellMsg::CdpWatch { id, events } => self.cdp_watch(id, events),
            ShellMsg::SetNetworkCapture { id } => {
                self.shared.network_capture.set(id);
                self.native_capture_changed(id);
            },
            ShellMsg::SetOcclusion { rects } => {
                self.shell_holes = rects;
                self.sync_holes();
            },
            ShellMsg::FocusContent => {
                platform::focus(&self.window);
                if let Some(tab) = self.active.and_then(|id| self.tabs.get(&id)) {
                    let _ = tab.webview.focus();
                }
            },
            ShellMsg::ClearCache => {
                self.shared.optimizing.clear_cache();
                if let Some(tab) = self.tabs.values().next() {
                    // SAFETY: appels COM sur une WebView vivante.
                    let result = unsafe {
                        tab.core
                            .cast::<ICoreWebView2_13>()
                            .and_then(|core| core.Profile())
                            .and_then(|profile| profile.cast::<ICoreWebView2Profile2>())
                            .and_then(|profile| {
                                profile.ClearBrowsingData(
                                    COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
                                    &ClearBrowsingDataCompletedHandler::create(Box::new(|_| Ok(()))),
                                )
                            })
                    };
                    if let Err(error) = result {
                        eprintln!("titanfox-webview : cache non vidé : {error}");
                    }
                }
            },
            ShellMsg::SetAddons { scripts, live } => {
                let changed = *self.shared.addon_scripts.borrow() != scripts;
                *self.shared.addon_scripts.borrow_mut() = scripts;
                for tab in self.tabs.values() {
                    if changed {
                        self.install_addon_scripts(&tab.core, &tab.addon_script_ids);
                    }
                    if !live.is_empty() {
                        // SAFETY: appel COM sur une WebView vivante.
                        let _ = unsafe {
                            tab.core.ExecuteScript(
                                &HSTRING::from(live.as_str()),
                                &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
                            )
                        };
                    }
                }
            },
            ShellMsg::SetPasswordManager { enabled, capture } => self.set_password_manager(enabled, capture),
            ShellMsg::FillPassword { id, origin, field, username, password } => {
                self.fill_password(id, &origin, field, username.as_deref(), password.as_ref());
            },
            ShellMsg::SetPopupPolicy { level, allowed } => *self.shared.popup_policy.borrow_mut() = (level, allowed),
            ShellMsg::PickElement { id } => {
                if let Some(tab) = self.tabs.get(&id) {
                    let _ = tab.webview.evaluate_script("window.__tfPickElement && window.__tfPickElement()");
                }
            },
            ShellMsg::EvalJs { id, request, script } => match self.tabs.get(&id) {
                Some(tab) => {
                    let proxy = self.proxy.clone();
                    let started = tab.webview.evaluate_script_with_callback(&script, move |result| {
                        let _ = proxy.send_event(UserEvent::Eval { request, result });
                    });
                    if let Err(error) = started {
                        self.shared.send(&EngineMsg::EvalResult { request, result: Err(error.to_string()) });
                    }
                },
                None => {
                    let result = Err(format!("onglet {id} absent du moteur"));
                    self.shared.send(&EngineMsg::EvalResult { request, result });
                },
            },
            ShellMsg::ReadCookies { id, request, origin } => {
                let started = match self.tabs.get(&id) {
                    Some(tab) if titanfox_ipc::same_origin(&source(&tab.core), &origin) => {
                        let shared = self.shared.clone();
                        read_cookies(&tab.core, &origin, move |result| shared.send(&EngineMsg::Cookies { request, result }))
                    },
                    Some(_) => Err("la page a changé de site".to_owned()),
                    None => Err(format!("onglet {id} absent du moteur")),
                };
                if let Err(error) = started {
                    self.shared.send(&EngineMsg::Cookies { request, result: Err(error) });
                }
            },
            ShellMsg::Screenshot { id, request } => {
                let result = match self.tabs.get(&id) {
                    Some(tab) => self.capture(&tab.core, request),
                    None => Err(format!("onglet {id} absent du moteur")),
                };
                if let Err(error) = result {
                    self.shared.send(&EngineMsg::ScreenshotResult { request, result: Err(error) });
                }
            },
            ShellMsg::Print { id } => {
                if let Some(tab) = self.tabs.get(&id) {
                    // SAFETY: appel COM sur une WebView vivante.
                    let shown = unsafe {
                        tab.core
                            .cast::<ICoreWebView2_16>()
                            .and_then(|core| core.ShowPrintUI(COREWEBVIEW2_PRINT_DIALOG_KIND_BROWSER))
                    };
                    if let Err(error) = shown {
                        eprintln!("titanfox-webview : impression : {error}");
                    }
                }
            },
            ShellMsg::SetMuted { id, muted } => {
                if let Some(tab) = self.tabs.get(&id) {
                    // SAFETY: idem.
                    let _ = unsafe { tab.core.cast::<ICoreWebView2_8>().and_then(|core| core.SetIsMuted(muted)) };
                }
            },
            ShellMsg::PermissionResult { request, allow } => {
                if let Some((args, deferral)) = self.shared.permissions.borrow_mut().remove(&request) {
                    let state = if allow { COREWEBVIEW2_PERMISSION_STATE_ALLOW } else { COREWEBVIEW2_PERMISSION_STATE_DENY };
                    // SAFETY: les arguments restent valides jusqu'à la fin du report.
                    unsafe {
                        let _ = args.SetState(state);
                        let _ = deferral.Complete();
                    }
                }
            },
            ShellMsg::ExitPageFullscreen { id } => {
                if let Some(tab) = self.tabs.get(&id) {
                    // SAFETY: idem.
                    let _ = unsafe {
                        tab.core.ExecuteScript(
                            &HSTRING::from("document.fullscreenElement && document.exitFullscreen()"),
                            &ExecuteScriptCompletedHandler::create(Box::new(|_, _| Ok(()))),
                        )
                    };
                }
            },
            ShellMsg::OpenDevTools { id } => {
                if let Some(tab) = self.tabs.get(&id) {
                    tab.webview.open_devtools();
                }
            },
            // Seulement les dialogues des pages pilotées (voir `cdp`).
            ShellMsg::DialogResult { ok, value } => self.on_dialog_result(ok, value),
            // Le WebView affiche lui-même menus et listes, et dessine les SVG
            // correctement : rien à faire.
            ShellMsg::SetCompatFixes { .. }
            | ShellMsg::PageMenuResult { .. }
            | ShellMsg::SelectResult { .. }
            | ShellMsg::FilesResult { .. } => {},
            ShellMsg::OpenExtensionPopup { url, right_x } => self.open_extension_popup(&url, right_x),
            ShellMsg::CloseExtensionPopup => self.extension_popup = None,
            ShellMsg::ExtensionSettings { folder, runtime_id, write } => {
                self.settings_jobs.push_back(SettingsJob { folder, runtime_id, write });
                self.next_settings_job();
            },
            ShellMsg::OpenSidePanel { id, url, mobile, background } => {
                if let Err(error) = self.open_side_panel(id, &url, mobile, background) {
                    eprintln!("titanfox-webview : panneau latéral {id} : {error}");
                }
            },
            ShellMsg::ConfigureSidePanel { id, mobile } => {
                if let Some(panel) = self.side_panels.get_mut(&id)
                    && panel.mobile != mobile
                {
                    panel.mobile = mobile;
                    let core = panel.core.clone();
                    self.apply_side_panel_mode(&core, mobile);
                    let _ = unsafe { core.Reload() };
                }
            },
            ShellMsg::SetSidePanelBounds { rect, visible, overlay_rect } => {
                self.set_side_panel_bounds(rect, visible, overlay_rect);
            },
            ShellMsg::ActivateSidePanel { id } => self.activate_side_panel(id),
            ShellMsg::SidePanelBack { id } => {
                if let Some(panel) = self.side_panels.get(&id) {
                    let _ = unsafe { panel.core.GoBack() };
                }
            },
            ShellMsg::SidePanelReload { id } => {
                if let Some(panel) = self.side_panels.get(&id) {
                    let _ = unsafe { panel.core.Reload() };
                }
            },
            ShellMsg::CloseSidePanel { id } => {
                self.side_panels.remove(&id);
                self.shared.loads.borrow_mut().forget(Page::Panel(id));
                if self.panel_active == Some(id) {
                    self.panel_active = None;
                }
            },
            // Réglages identiques à ceux en place : rien à refaire (le script
            // de 46 Ko serait retiré puis réinstallé dans chaque onglet).
            ShellMsg::SetPrivacy(privacy) => {
                if *self.shared.privacy.borrow() != privacy {
                    *self.shared.privacy.borrow_mut() = privacy;
                    self.broadcast_runtime_state();
                    self.native.privacy_changed();
                    self.native_advance();
                }
            },
            ShellMsg::SetUserAgent(config) => {
                if self.user_agent != config {
                    self.user_agent = config;
                    // Pris en compte à la prochaine navigation de chaque page.
                    // Un assistant peut en avoir choisi un autre pour sa page.
                    let tabs: Vec<ICoreWebView2> =
                        self.tabs.values().filter(|tab| !tab.driven.user_agent).map(|tab| tab.core.clone()).collect();
                    for core in tabs {
                        self.apply_user_agent(&core, false);
                    }
                    let panels: Vec<(ICoreWebView2, bool)> =
                        self.side_panels.values().map(|panel| (panel.core.clone(), panel.mobile)).collect();
                    for (core, mobile) in panels {
                        self.apply_user_agent(&core, mobile);
                    }
                }
            },
            ShellMsg::SetPerformance(perf) if *self.shared.performance.borrow() == perf => {},
            ShellMsg::SetPerformance(perf) => {
                let suspend = perf.suspend_background_tabs;
                *self.shared.performance.borrow_mut() = perf;
                self.broadcast_runtime_state();
                if !suspend {
                    let ids: Vec<TabId> = self.tabs.keys().copied().collect();
                    for id in ids {
                        self.resume_tab(id);
                    }
                }
            },
            ShellMsg::SetOptimize { config } => self.set_optimize(config),
            ShellMsg::SetDarkMode(dark) => {
                if *self.shared.dark_mode.borrow() != dark {
                    *self.shared.dark_mode.borrow_mut() = dark;
                    self.broadcast_runtime_state();
                }
            },
            ShellMsg::SuspendBackgroundTabs => self.suspend_background_tabs(),
            ShellMsg::SetKeepAwake { id, keep_awake } => {
                if let Some(tab) = self.tabs.get_mut(&id) {
                    tab.keep_awake = keep_awake;
                }
                if keep_awake {
                    self.resume_tab(id);
                } else if !self.is_shown(id) && self.tabs.get(&id).is_some_and(|tab| tab.aside) {
                    // L'assistant a fini : l'onglet redevient masqué.
                    self.put_away(id);
                }
            },
            ShellMsg::CaptureTabPreview { id } => self.capture_tab_preview(id),
            ShellMsg::RequestTabStats => self.request_tab_stats(),
            ShellMsg::SetBeside { other, active_rect, other_rect } => {
                self.set_beside(other.map(|id| Beside { id, active_rect, rect: other_rect }));
            },
            ShellMsg::SetTranslator { dir } => self.set_translator(dir),
            ShellMsg::TranslatorJob { job } => self.translator_job(&job),
            ShellMsg::Shutdown => {},
        }
    }

    /// Aperçu de l'onglet pour la carte au survol des onglets : seulement s'il
    /// est affiché (une page cachée n'a rien à montrer). Réduit hors du fil
    /// du moteur.
    fn capture_tab_preview(&self, id: TabId) {
        if !self.is_shown(id) || !self.visible {
            return;
        }
        let Some(tab) = self.tabs.get(&id) else { return };
        let proxy = self.proxy.clone();
        // SAFETY: le flux mémoire vit jusqu'au rappel, qui en garde une copie.
        unsafe {
            let Some(stream) = SHCreateMemStream(None) else { return };
            let kept = stream.clone();
            let _ = tab.core.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                &stream,
                &CapturePreviewCompletedHandler::create(Box::new(move |result| {
                    if let Ok(bytes) = result.and_then(|()| read_stream(&kept)) {
                        let proxy = proxy.clone();
                        std::thread::spawn(move || {
                            if let Some(jpeg) = preview_jpeg(&bytes) {
                                let _ = proxy.send_event(UserEvent::TabPreview { id, jpeg });
                            }
                        });
                    }
                    Ok(())
                })),
            );
        }
    }

    /// Mémoire et processeur de chaque onglet : WebView2 donne ses processus
    /// et les cadres qu'ils servent ; chaque onglet est retrouvé par
    /// l'identifiant de son cadre principal.
    fn request_tab_stats(&self) {
        let mut frames: HashMap<u32, TabId> = HashMap::new();
        for (&id, tab) in &self.tabs {
            let mut frame = 0u32;
            // SAFETY: appels COM sur des WebView vivantes.
            if unsafe { tab.core.cast::<ICoreWebView2_20>().and_then(|core| core.FrameId(&mut frame)) }.is_ok() {
                frames.insert(frame, id);
            }
        }
        let Some(environment) = self.shared.environment.borrow().clone() else { return };
        let Ok(environment) = environment.cast::<ICoreWebView2Environment13>() else { return };
        let shared = self.shared.clone();
        // SAFETY: le rappel est appelé sur ce fil avec une collection vivante.
        let _ = unsafe {
            environment.GetProcessExtendedInfos(&GetProcessExtendedInfosCompletedHandler::create(Box::new(
                move |result, infos| {
                    let Ok(()) = result else { return Ok(()) };
                    let Some(infos) = infos else { return Ok(()) };
                    let processes = renderer_tabs(&infos, &frames);
                    let stats = tab_stats(&processes, &mut shared.cpu_samples.borrow_mut());
                    shared.send(&EngineMsg::TabStats { stats });
                    Ok(())
                },
            )))
        };
    }

    /// Capture de la page en PNG ; la réponse part du rappel de WebView2.
    fn capture(&self, core: &ICoreWebView2, request: u64) -> Result<(), String> {
        // SAFETY: le flux mémoire vit jusqu'au rappel, qui en garde une copie.
        unsafe {
            let stream = SHCreateMemStream(None).ok_or("flux mémoire indisponible")?;
            let kept = stream.clone();
            let shared = self.shared.clone();
            core.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                &stream,
                &CapturePreviewCompletedHandler::create(Box::new(move |result| {
                    let result = result
                        .and_then(|()| read_stream(&kept))
                        .map(|bytes| base64::engine::general_purpose::STANDARD.encode(bytes))
                        .map_err(|error| error.to_string());
                    shared.send(&EngineMsg::ScreenshotResult { request, result });
                    Ok(())
                })),
            )
            .map_err(|error| error.to_string())
        }
    }

    fn handle_event(&mut self, event: UserEvent) {
        match event {
            UserEvent::Filters { filters, rules, generation } => {
                chrono("listes compilées");
                if self.shared.blocker.borrow_mut().install(*filters, generation) {
                    self.shared.send(&EngineMsg::AdblockStatus { enabled: true, rules });
                }
            },
            // Demandé par le script d'une page : un site ne doit ouvrir ni un
            // fichier de l'ordinateur ni une page interne.
            UserEvent::OpenTab { url, .. }
                if !["http://", "https://", "chrome-extension://"].iter().any(|scheme| url.starts_with(scheme)) => {},
            UserEvent::OpenTab { opener, url, background } => {
                let id = self.shared.next_tab_id.get();
                self.shared.next_tab_id.set(id + 1);
                match self.create_tab(id, &url, true) {
                    // Le shell choisit l'onglet affiché : il répondra par ActivateTab si !background.
                    Ok(()) => self.shared.send(&EngineMsg::TabOpened { id, opener, background }),
                    Err(error) => eprintln!("titanfox-webview : nouvel onglet : {error}"),
                }
            },
            UserEvent::ClosePopupWindow { id } => self.close_popup_window(id),
            UserEvent::RedirectTab { id, url, original_http } => {
                if let Some(orig) = original_http {
                    self.shared.https_upgraded.borrow_mut().insert(id, orig);
                } else {
                    self.shared.https_upgraded.borrow_mut().remove(&id);
                }
                if let Some(tab) = self.tabs.get(&id) {
                    self.shared.navigation_started(id, url.clone());
                    let _ = unsafe { tab.core.Navigate(&HSTRING::from(url.as_str())) };
                }
            },
            UserEvent::RevealWindow { id } => self.reveal_window(id),
            UserEvent::LoadFinished { id } => {
                if !self.is_shown(id) && self.shared.performance.borrow().suspend_background_tabs {
                    let proxy = self.proxy.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(SUSPEND_AFTER_LOAD);
                        let _ = proxy.send_event(UserEvent::SuspendIfHidden { id });
                    });
                }
            },
            UserEvent::SuspendIfHidden { id } => {
                if !self.is_shown(id) && !self.shared.held_windows.borrow().contains_key(&id) {
                    self.suspend_tab(id);
                }
            },
            UserEvent::CloseTab { id } => {
                self.remove(id);
                self.shared.send(&EngineMsg::TabClosed { id });
            },
            UserEvent::Magnet { id, url } => {
                self.shared.send(&EngineMsg::Download {
                    id,
                    url,
                    referrer: None,
                    cookies: None,
                    user_agent: None,
                    filename: None,
                    size: None,
                });
            },
            UserEvent::Eval { request, result } => {
                self.shared.send(&EngineMsg::EvalResult { request, result: Ok(result) });
            },
            UserEvent::TabPreview { id, jpeg } => self.shared.send(&EngineMsg::TabPreview { id, jpeg }),
            UserEvent::CloseExtensionPopup => self.extension_popup = None,
            UserEvent::ExtensionPopupSize { width, height } => self.fit_extension_popup(width, height),
            UserEvent::SettingsPageLoaded => self.run_settings_script(),
            UserEvent::SettingsPoll => self.poll_settings(),
            UserEvent::SettingsResult(result) => self.on_settings_result(&result),
            UserEvent::Native(event) => self.on_native_event(event),
            UserEvent::Optimized { ticket, reply } => self.shared.on_optimized(ticket, reply),
            UserEvent::ShowPageDialog { id } => self.show_page_dialog(id),
            UserEvent::NewWindows | UserEvent::Shell(_) | UserEvent::ShellGone | UserEvent::BrowserProcessExited => {},
        }
    }

    fn handle_window_event(&mut self, window_id: WindowId, event: WindowEvent) {
        if let Some(id) = self.popup_windows.iter().find(|(_, popup)| popup.window.id() == window_id).map(|(id, _)| *id) {
            if matches!(event, WindowEvent::CloseRequested | WindowEvent::Destroyed) {
                self.close_popup_window(id);
            }
            return;
        }
        if window_id == self.panel_window.id() {
            match event {
                WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                    self.panel_size = Some((size.width, size.height));
                    self.sync_panel_bounds();
                },
                WindowEvent::ScaleFactorChanged { .. } => {
                    let size = self.panel_window.inner_size();
                    if size.width > 0 && size.height > 0 {
                        self.panel_size = Some((size.width, size.height));
                    }
                    self.sync_panel_bounds();
                },
                _ => {},
            }
            return;
        }
        // Derniers événements d'une popup déjà fermée : rien à voir avec la page.
        if window_id != self.window.id() {
            return;
        }
        match event {
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                self.shared.content_size.set(Some((size.width, size.height)));
                self.sync_all_bounds();
            },
            WindowEvent::ScaleFactorChanged { .. } => {
                let size = self.window.inner_size();
                if size.width > 0 && size.height > 0 {
                    self.shared.content_size.set(Some((size.width, size.height)));
                }
                self.sync_all_bounds();
            },
            WindowEvent::CloseRequested => self.shared.send(&EngineMsg::CloseRequested),
            _ => {},
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_and_data_folders_follow_the_gpu_and_scrolling() {
        assert_eq!(
            browser_args("auto", true, "", None),
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --enable-features=HardwareMediaKeyHandling"
        );
        assert!(browser_args("high_performance", true, "", None).ends_with("--force_high_performance_gpu"));
        assert!(browser_args("power_saving", false, "", None).contains("--force_low_power_gpu --disable-smooth-scrolling"));
        assert!(browser_args("auto", true, "gpu_raster,webrtc_block", None).contains("--enable-gpu-rasterization"));
        assert!(browser_args("auto", true, "no_hw_accel", None).contains("--disable-gpu"));
        assert!(browser_args("auto", true, "web_payments", None).contains("--enable-features=HardwareMediaKeyHandling,WebPayments"));
        assert!(browser_args("auto", true, "", Some(6080)).ends_with(" --remote-debugging-port=6080"));
        assert_eq!(titanfox_ipc::webview_folder("auto", true), "webview2");
        assert_eq!(titanfox_ipc::webview_folder("high_performance", false), "webview2-hp-noss");
    }

    #[test]
    fn resource_contexts_map_to_filter_types() {
        assert_eq!(request_type(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT), "script");
        assert_eq!(request_type(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH), "xmlhttprequest");
        assert_eq!(request_type(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT), "subdocument");
        assert_eq!(request_type(COREWEBVIEW2_WEB_RESOURCE_CONTEXT_OTHER), "other");
    }

    #[test]
    fn favicons_are_resized_to_32_pixels() {
        let big = image::RgbaImage::from_pixel(64, 64, image::Rgba([10, 20, 30, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(big).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let encoded = favicon_png(png.get_ref()).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).unwrap();
        let back = image::load_from_memory(&bytes).unwrap();
        assert_eq!((back.width(), back.height()), (32, 32));
        assert!(favicon_png(b"pas une image").is_none());
    }
}

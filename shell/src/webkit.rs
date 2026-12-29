//! Moteur WebKit (macOS) : les pages s'affichent dans des WKWebView (le moteur
//! de Safari, à jour avec macOS) posées dans la fenêtre de TitanFox, dans le
//! même processus. Il parle la même langue que les autres moteurs
//! (`ShellMsg` reçus, `EngineMsg` envoyés), sans passer par le réseau local.
//!
//! Chaque page est confiée à GPUI (`gpui::NativeView`) : le shell la place
//! dans la zone de contenu comme n'importe quel élément. GPUI la dessine sous
//! son interface (les menus et bulles de TitanFox la recouvrent d'eux-mêmes),
//! lui donne les clics qui lui reviennent et le clavier quand elle a le focus.
//!
//! Ce que WebKit fait lui-même : menus contextuels, listes `<select>`,
//! sélecteur de fichiers, inspecteur web (`native_ui`). Ce que TitanFox
//! ajoute devant les délégués de wry (voir `delegates`) : bloqueur (règles
//! compilées par WebKit, voir `rules`, et décisions de TitanFox pour les
//! pages et fenêtres), dialogues JavaScript, caméra et micro, adresse des
//! pages à une seule page (`pushState`). Captures, mesures et son : voir
//! `capture`.
//!
//! Les rappels de WebKit et de wry n'empruntent jamais l'état du moteur
//! ([`State`]) : ils lisent l'état partagé ([`Shared`]) ou programment un
//! travail sur le fil principal ([`later`]), comme le moteur WebView2 poste
//! un événement dans sa boucle.

mod capture;
mod certificates;
mod delegates;
mod downloads;
mod external;
mod extensions;
mod forms;
mod icons;
mod notices;
mod page_menu;
mod position;
mod proxy;
mod popups;
mod rules;
mod translator;
mod watchdog;

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use dispatch2::{DispatchQueue, DispatchTime};
use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly, Message};
use objc2_app_kit::NSView;
use objc2_foundation::{NSString, NSURL, NSUUID};
use objc2_web_kit::{
    WKUserContentController, WKUserScript, WKUserScriptInjectionTime, WKWebExtensionTabChangedProperties, WKWebsiteDataStore,
};
use raw_window_handle::{AppKitWindowHandle, HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use titanfox_ipc::{
    DarkModeConfig, ENGINE_TAB_ID_BASE, EngineMsg, LoadState, PerformanceConfig, PrivacyConfig, Rect, ShellMsg,
    Shortcut, TabId, TabStat,
};
use titanfox_pages::blocker::{self, Blocker};
use wry::dpi::{PhysicalPosition, PhysicalSize};
use wry::{
    NewWindowResponse, PageLoadEvent, WebView, WebViewBuilder, WebViewBuilderExtDarwin, WebViewBuilderExtMacos,
    WebViewExtMacOS, WryWebView,
};

/// Ce que le moteur rapporte au shell (aussi depuis les rappels de WebKit).
pub type Emit = Arc<dyn Fn(EngineMsg) + Send + Sync>;

/// Raccourcis de TitanFox saisis pendant que la page a le clavier : WebKit
/// les garde, ce script les renvoie au shell (comme le moteur WebView2).
/// Aussi : un clic dans la page ferme les menus de TitanFox.
const PAGE_BRIDGE_JS: &str = r#"(() => {
  if (window.__titanfoxBridge) return;
  window.__titanfoxBridge = true;
  const post = (m) => { try { window.ipc.postMessage(m); } catch (_) {} };
  const plain = { t: 'new_tab', w: 'close_tab', l: 'focus_address_bar', r: 'reload', d: 'toggle_bookmark',
    y: 'show_history', f: 'find', g: 'find_next', p: 'print', o: 'open_file', '=': 'zoom_in', '+': 'zoom_in', '-': 'zoom_out',
    '0': 'zoom_reset', '[': 'back', ']': 'forward', ',': 'show_settings' };
  const shifted = { t: 'reopen_closed_tab', r: 'hard_reload', n: 'new_private_window', b: 'toggle_bookmarks_bar', g: 'find_previous',
    j: 'show_downloads', ']': 'next_tab', '[': 'previous_tab', '}': 'next_tab', '{': 'previous_tab' };
  addEventListener('keydown', (e) => {
    const key = (e.key || '').toLowerCase();
    let name = null;
    if (e.metaKey && e.altKey && key === 'i') name = 'dev_tools';
    else if (e.metaKey && e.shiftKey) name = shifted[key] || null;
    else if (e.metaKey && /^[1-9]$/.test(key)) name = 'select_tab:' + key;
    else if (e.metaKey && e.ctrlKey) name = key === 'e' ? 'edge_to_edge' : null;
    else if (e.metaKey) name = plain[key] || null;
    else if (e.ctrlKey && key === 'tab') name = e.shiftKey ? 'previous_tab' : 'next_tab';
    else if (key === 'f9' && !e.shiftKey && !e.altKey && !e.ctrlKey) name = 'reader_mode';
    if (!name) {
      // Autre combinaison avec ⌘ : peut-être celle d'une extension (Bitwarden : ⌘⇧L).
      if (e.metaKey && (e.shiftKey || e.altKey)) {
        const code = e.code || '';
        const base = code.startsWith('Key') ? code.slice(3).toLowerCase() : code.startsWith('Digit') ? code.slice(5) : '';
        if (base) post('__tf_key:' + base + '|' + (e.shiftKey ? 's' : '') + (e.altKey ? 'a' : '') + (e.ctrlKey ? 'c' : ''));
      }
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    post('__tf_shortcut:' + name);
  }, true);
  addEventListener('pointerdown', () => post('__tf_pointerdown'), true);
  // Icônes du site, à l'ouverture puis à chaque changement (voir `icons`).
  let sent = null;
  let timer = 0;
  const icons = () => {
    timer = 0;
    const found = [];
    for (const link of document.querySelectorAll('link[rel][href]')) {
      const rel = (link.getAttribute('rel') || '').toLowerCase().split(/\s+/);
      const touch = rel.includes('apple-touch-icon') || rel.includes('apple-touch-icon-precomposed');
      if (!touch && !rel.includes('icon')) continue;
      const media = link.getAttribute('media');
      if (!link.href || (media && !matchMedia(media).matches)) continue;
      found.push({ src: link.href, sizes: link.getAttribute('sizes') || '', type: link.getAttribute('type') || '', touch });
      if (found.length === 20) break;
    }
    const text = JSON.stringify(found);
    if (text === sent || text.length > 400000) return;
    sent = text;
    post('__tf_icons:' + text);
  };
  const plan = () => { timer = timer || setTimeout(icons, 250); };
  const isLink = (node) => node.localName === 'link';
  const start = () => {
    plan();
    if (!document.head) return;
    new MutationObserver((changes) => {
      if (changes.some((c) => isLink(c.target) || [...c.addedNodes, ...c.removedNodes].some(isLink))) plan();
    }).observe(document.head, { childList: true, subtree: true, attributes: true, attributeFilter: ['href', 'rel', 'media'] });
  };
  if (document.readyState === 'loading') addEventListener('DOMContentLoaded', start, { once: true }); else start();
  // Page retrouvée telle quelle par « Précédent ».
  addEventListener('pageshow', (e) => { if (e.persisted) { sent = null; plan(); } });
})();"#;

/// Sortie du plein écran d'un élément (vidéo, jeu) demandé par la page.
const EXIT_FULLSCREEN_JS: &str = "(() => { const d = document; \
    if (d.fullscreenElement || d.webkitFullscreenElement) (d.exitFullscreen || d.webkitExitFullscreen).call(d); })()";

/// Onglet passé en arrière-plan : WebKit n'offre pas de suspension, mais
/// ses vidéos et sons inaudibles (coupés, volume nul, onglet muet) n'ont plus
/// à tourner. Marqués pour reprendre au retour ; ce qui s'entend continue
/// (musique, appel).
fn pause_media_script(tab_muted: bool) -> String {
    format!(
        "document.querySelectorAll('video, audio').forEach((m) => {{ \
            if (!m.paused && ({tab_muted} || m.muted || m.volume === 0)) {{ m.pause(); m.dataset.tfPaused = '1'; }} }})"
    )
}

/// Retour sur l'onglet : les médias mis en pause par [`pause_media_script`] reprennent.
const RESUME_MEDIA_JS: &str = "document.querySelectorAll('[data-tf-paused]').forEach((m) => { \
    delete m.dataset.tfPaused; const p = m.play(); if (p && p.catch) p.catch(() => {}); })";

/// Son coupé sans l'API de WebKit (versions qui ne l'ont pas) : médias de la page.
fn mute_script(muted: bool) -> String {
    format!("document.querySelectorAll('video, audio').forEach((m) => {{ m.muted = {muted}; }})")
}

/// Raccourci renvoyé par la page (voir [`PAGE_BRIDGE_JS`]).
fn shortcut(name: &str) -> Option<Shortcut> {
    if let Some(digit) = name.strip_prefix("select_tab:") {
        return digit.parse().ok().map(Shortcut::SelectTab);
    }
    Some(match name {
        "new_tab" => Shortcut::NewTab,
        "close_tab" => Shortcut::CloseTab,
        "reopen_closed_tab" => Shortcut::ReopenClosedTab,
        "next_tab" => Shortcut::NextTab,
        "previous_tab" => Shortcut::PreviousTab,
        "focus_address_bar" => Shortcut::FocusAddressBar,
        "toggle_bookmark" => Shortcut::ToggleBookmark,
        "show_history" => Shortcut::ShowHistory,
        "show_settings" => Shortcut::ShowSettings,
        "zoom_in" => Shortcut::ZoomIn,
        "zoom_out" => Shortcut::ZoomOut,
        "zoom_reset" => Shortcut::ZoomReset,
        "reload" => Shortcut::Reload,
        "hard_reload" => Shortcut::HardReload,
        "back" => Shortcut::Back,
        "forward" => Shortcut::Forward,
        "find" => Shortcut::Find,
        "find_next" => Shortcut::FindNext,
        "find_previous" => Shortcut::FindPrevious,
        "print" => Shortcut::Print,
        "open_file" => Shortcut::OpenFile,
        "new_private_window" => Shortcut::NewPrivateWindow,
        "show_downloads" => Shortcut::ShowDownloads,
        "toggle_bookmarks_bar" => Shortcut::ToggleBookmarksBar,
        "dev_tools" => Shortcut::DevTools,
        "reader_mode" => Shortcut::ReaderMode,
        "edge_to_edge" => Shortcut::EdgeToEdge,
        _ => return None,
    })
}

/// Charge `url` dans la page. L'adresse est d'abord normalisée par `url`,
/// puis les caractères que `NSURL` refuse avant macOS 14 (`|`, `^`, `[`…
/// hors de l'hôte) sont encodés : wry s'arrêterait net sur une adresse
/// refusée, ici elle est seulement ignorée.
fn load(webview: &objc2_web_kit::WKWebView, url: &str) {
    let Ok(parsed) = url::Url::parse(url.trim()) else { return };
    let text = String::from(parsed);
    let nsurl = NSURL::URLWithString(&NSString::from_str(&text))
        .or_else(|| NSURL::URLWithString(&NSString::from_str(&escape_for_nsurl(&text))));
    let Some(nsurl) = nsurl else {
        log::warn!("adresse refusée par WebKit : {text}");
        return;
    };
    // Fichier de l'ordinateur : WebKit exige le dossier que la page peut lire
    // (images et styles à côté d'elle).
    if text.starts_with("file:") {
        let folder = if text.ends_with('/') { None } else { nsurl.URLByDeletingLastPathComponent() };
        let folder = folder.unwrap_or_else(|| nsurl.clone());
        // SAFETY: WKWebView vivante, sur le fil principal.
        unsafe { drop(webview.loadFileURL_allowingReadAccessToURL(&nsurl, &folder)) };
        return;
    }
    let request = objc2_foundation::NSURLRequest::requestWithURL(&nsurl);
    // SAFETY: WKWebView vivante, sur le fil principal.
    unsafe { drop(webview.loadRequest(&request)) };
}

/// Encode, après l'hôte, les caractères qu'une adresse normalisée par `url`
/// peut garder mais que `NSURL` refusait (RFC 2396).
fn escape_for_nsurl(url: &str) -> String {
    let start = url.find("://").map_or(0, |scheme| url[scheme + 3..].find('/').map_or(url.len(), |path| scheme + 3 + path));
    let (head, tail) = url.split_at(start);
    let mut out = String::with_capacity(url.len() + 8);
    out.push_str(head);
    for c in tail.chars() {
        match c {
            '|' | '^' | '[' | ']' | '`' | '{' | '}' | '\\' | '"' | '<' | '>' | ' ' => out.push_str(&format!("%{:02X}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

/// Adresse de la page affichée par une WKWebView.
fn page_url(webview: &objc2_web_kit::WKWebView) -> String {
    // SAFETY: WKWebView vivante, sur le fil principal.
    unsafe { webview.URL() }.and_then(|url| url.absoluteString()).map(|url| url.to_string()).unwrap_or_default()
}

// --- Retour sur le fil principal -----------------------------------------------

thread_local! {
    /// Moteurs vivants (fil principal), pour les travaux différés.
    static ENGINES: RefCell<HashMap<u64, Weak<RefCell<State>>>> = RefCell::new(HashMap::new());
}

static NEXT_ENGINE: AtomicU64 = AtomicU64::new(1);

/// Travail pour le moteur `key`, sur le fil principal, au prochain tour de
/// boucle (depuis un thread de travail ou un rappel de WebKit).
fn later(key: u64, job: impl FnOnce(&mut State) + Send + 'static) {
    DispatchQueue::main().exec_async(move || run(key, job));
}

/// Travail pour le moteur `key` tout de suite (fil principal), ou un peu
/// plus tard s'il est occupé ; rien s'il n'existe plus.
fn run(key: u64, job: impl FnOnce(&mut State) + Send + 'static) {
    let Some(state) = ENGINES.with(|engines| engines.borrow().get(&key).and_then(Weak::upgrade)) else { return };
    let Ok(mut borrowed) = state.try_borrow_mut() else {
        after(Duration::from_millis(20), move || run(key, job));
        return;
    };
    job(&mut borrowed);
}

/// Travail immédiat sur le moteur `key` (fil principal, depuis un rappel de
/// WebKit) ; `None` s'il n'existe plus ou s'il est occupé.
fn now<R>(key: u64, job: impl FnOnce(&mut State) -> R) -> Option<R> {
    let state = ENGINES.with(|engines| engines.borrow().get(&key).and_then(Weak::upgrade))?;
    let mut borrowed = state.try_borrow_mut().ok()?;
    Some(job(&mut borrowed))
}

/// Travail sur le fil principal après `delay`.
fn after(delay: Duration, job: impl FnOnce() + Send + 'static) {
    let when = DispatchTime::try_from(delay).unwrap_or(DispatchTime::NOW);
    let _ = DispatchQueue::main().after(when, job);
}

// --- Conteneur d'attente ------------------------------------------------------

/// Stockage des sites (cookies, cache) du profil de TitanFox : celui de
/// l'application pour le principal, le sien pour un autre (macOS 14).
fn profile_store(mtm: MainThreadMarker) -> Retained<WKWebsiteDataStore> {
    // SAFETY: objets WebKit sur le fil principal, qui les garde par identifiant.
    unsafe {
        match crate::profiles::store_identifier(crate::profiles::current_id()).filter(|_| separate_stores()) {
            Some(bytes) => WKWebsiteDataStore::dataStoreForIdentifier(&NSUUID::from_bytes(bytes), mtm),
            None => WKWebsiteDataStore::defaultDataStore(mtm),
        }
    }
}

fn separate_stores() -> bool {
    <WKWebsiteDataStore as objc2::ClassType>::class().metaclass().responds_to(objc2::sel!(dataStoreForIdentifier:))
}

/// Efface le stockage d'un profil supprimé.
pub fn remove_profile_store(id: &str) {
    let (Some(bytes), Some(mtm)) = (crate::profiles::store_identifier(id), MainThreadMarker::new()) else { return };
    if separate_stores() {
        let done = block2::RcBlock::new(|error: *mut objc2_foundation::NSError| {
            // SAFETY: erreur nulle ou vivante pendant le rappel.
            if let Some(error) = unsafe { error.as_ref() } {
                log::warn!("stockage du profil effacé : {}", error.localizedDescription());
            }
        });
        // SAFETY: idem ; aucune page de ce profil n'est ouverte ici.
        unsafe { WKWebsiteDataStore::removeDataStoreForIdentifier_completionHandler(&NSUUID::from_bytes(bytes), &done, mtm) };
    }
}

/// Vue masquée où wry crée les pages, avant que le shell ne les confie à GPUI.
struct Parent(Retained<NSView>);

impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let view = NonNull::from(&*self.0).cast();
        // SAFETY: la vue vit aussi longtemps que `self`.
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::AppKit(AppKitWindowHandle::new(view))) })
    }
}

// --- État partagé avec les rappels -------------------------------------------------

/// Ce que lisent les rappels de WebKit et de wry.
struct Shared {
    emit: Emit,
    /// Clé du moteur dans [`ENGINES`].
    key: u64,
    /// Bloqueur de TitanFox (adblock-rust) : pages entières (« Bloquer ce
    /// site ») et fenêtres publicitaires. Les ressources des pages sont
    /// bloquées par WebKit lui-même (voir `rules`).
    blocker: RefCell<Blocker>,
    /// Blocages comptés sur la page affichée, par onglet (bouclier).
    blocked: RefCell<HashMap<TabId, u32>>,
    /// Onglets ouverts par une page dont la première page n'a pas fini de
    /// charger : onglet d'origine et son adresse. Une redirection vers un
    /// domaine publicitaire y ferme l'onglet (fenêtres publicitaires).
    fresh: RefCell<HashMap<TabId, (TabId, String)>>,
    /// Page de TitanFox (site bloqué) en cours de chargement, par onglet :
    /// son adresse passe une fois.
    allowed_once: RefCell<HashMap<TabId, (String, Instant)>>,
    /// Certificats acceptés par l'utilisateur, derniers vus (par serveur) et
    /// avertissements affichés (voir `certificates`).
    certificates: RefCell<crate::site_certificates::Accepted>,
    certificates_seen: RefCell<HashMap<String, String>>,
    certificate_offers: RefCell<HashMap<TabId, certificates::Offer>>,
    /// Dialogue JavaScript en attente de la réponse de l'utilisateur.
    dialog: RefCell<Option<delegates::PendingDialog>>,
    /// Demandes de caméra et de micro en attente, par numéro.
    permissions: RefCell<HashMap<u64, Rc<delegates::MediaRequest>>>,
    /// Liens vers d'autres applications, en attente de l'accord.
    app_links: RefCell<HashMap<u64, external::AppLink>>,
    next_request: Cell<u64>,
    /// Listes de règles de TitanFox en place (bloqueur, protections) :
    /// ajoutées à chaque page, sauf sur les sites autorisés (voir `rules`).
    rule_lists: RefCell<Vec<rules::RuleList>>,
    /// Contrôleur de contenu de chaque page (scripts, listes de règles).
    controllers: RefCell<HashMap<TabId, Retained<WKUserContentController>>>,
    /// Pages d'un site autorisé : sans listes de règles.
    unruled: RefCell<HashSet<TabId>>,
    /// Onglets et fenêtre présentés aux extensions (voir `extensions`).
    ext: RefCell<extensions::Tabs>,
}

impl Shared {
    fn emit(&self, msg: EngineMsg) {
        (self.emit)(msg);
    }

    /// Nouvelle page dans l'onglet : le bouclier repart de zéro.
    fn navigation_started(&self, id: TabId) {
        self.blocked.borrow_mut().insert(id, 0);
        self.emit(EngineMsg::BlockedCount { id, count: 0, host: None });
        self.emit(EngineMsg::LoadStateChanged { id, state: LoadState::Started });
    }

    /// Un blocage de plus sur la page de l'onglet `id`.
    fn count_blocked(&self, id: TabId, url: &str) {
        let count = {
            let mut blocked = self.blocked.borrow_mut();
            let count = blocked.entry(id).or_default();
            *count += 1;
            *count
        };
        let host = url::Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_owned));
        self.emit(EngineMsg::BlockedCount { id, count, host: Some(host.unwrap_or_else(|| url.to_owned())) });
    }

    /// Site bloqué en entier (« Bloquer ce site », listes de sites dangereux) ?
    fn blocks_document(&self, url: &str) -> bool {
        self.blocker.try_borrow().is_ok_and(|blocker| blocker.should_block_document(url))
    }

    /// Fenêtre demandée par la page `opener` vers `url` à refuser ?
    fn blocks_popup(&self, url: &str, opener: &str) -> bool {
        self.blocker.try_borrow().is_ok_and(|blocker| blocker.should_block_popup(url, opener))
    }

    /// Onglet tout juste ouvert par une page et redirigé vers un domaine
    /// publicitaire : compté à la page d'origine et fermé.
    fn refuse_fresh_window(&self, id: TabId, url: &str) -> bool {
        let Some((opener, opener_page)) = self.fresh.borrow().get(&id).cloned() else { return false };
        if !self.blocks_popup(url, &opener_page) {
            return false;
        }
        self.fresh.borrow_mut().remove(&id);
        self.count_blocked(opener, url);
        self.emit(EngineMsg::WindowBlocked { id: opener, url: url.to_owned(), known: true });
        later(self.key, move |state| state.close_page(id));
        true
    }

    fn allow_once(&self, id: TabId, url: String) {
        self.allowed_once.borrow_mut().insert(id, (url, Instant::now()));
    }

    /// La page de TitanFox d'un site bloqué peut-elle passer ?
    fn take_allowed_once(&self, id: TabId, url: &str) -> bool {
        let entry = self.allowed_once.borrow_mut().remove(&id);
        entry.is_some_and(|(allowed, at)| allowed == url && at.elapsed() < Duration::from_secs(5))
    }

    fn next_request(&self) -> u64 {
        let request = self.next_request.get() + 1;
        self.next_request.set(request);
        request
    }
}

// --- Moteur ----------------------------------------------------------------------------

struct Page {
    view: WebView,
    /// Script des pages (tous les cadres, comme avec WebView2), remplacé
    /// quand les réglages changent.
    script: Retained<WKUserScript>,
    /// Scripts des addons de TitanFox.
    addon_scripts: Vec<Retained<WKUserScript>>,
    /// Délégués de TitanFox posés devant ceux de wry (la WKWebView ne les
    /// retient pas).
    _navigation: Option<Retained<delegates::Navigation>>,
    _ui: Option<Retained<delegates::Ui>>,
    _url_observer: Retained<delegates::UrlObserver>,
    /// La page joue du son (dernier relevé).
    audible: bool,
    muted: bool,
    /// « Jamais mis en veille » : ses médias ne sont jamais mis en pause.
    keep_awake: bool,
    /// Identifiant de l'extension dont c'est une page (options, popup détaché).
    extension: Option<String>,
    /// Messagerie des adresses et des cartes (pages web seulement).
    forms: Option<Retained<forms::Handler>>,
}

struct State {
    parent: Parent,
    shared: Rc<Shared>,
    pages: HashMap<TabId, Page>,
    /// Pages créées que le shell n'a pas encore confiées à GPUI.
    new_pages: Vec<TabId>,
    watchdog: watchdog::Watchdog,
    /// Zone des pages (pixels physiques), pour leur taille à la création.
    bounds: Rect,
    next_id: TabId,
    private: bool,
    /// Base de TitanFox : cache des listes du bloqueur.
    database: Option<PathBuf>,
    privacy: PrivacyConfig,
    performance: PerformanceConfig,
    dark: DarkModeConfig,
    /// Thème annoncé aux pages (`prefers-color-scheme`) ; `None` : celui du système.
    dark_scheme: Option<bool>,
    /// Agent utilisateur choisi (Chrome par défaut).
    user_agent: titanfox_ipc::UserAgentConfig,
    /// Listes de règles du bloqueur (voir `rules`).
    rules: rules::Rules,
    /// Dernière mesure du temps processeur de chaque processus des pages.
    cpu_samples: HashMap<i32, (u64, Instant)>,
    /// Extensions chargées dans les pages de ce moteur (macOS 15.4).
    extensions: bool,
    /// Onglet affiché ; les autres sont en arrière-plan.
    active: Option<TabId>,
    /// Onglet affiché à côté de l'actif.
    beside: Option<TabId>,
    /// Scripts des addons de TitanFox, pour chaque document.
    addon_scripts: Vec<String>,
    /// Page invisible du traducteur (voir `translator`).
    translator: Option<WebView>,
    /// Script du gestionnaire de mots de passe (vide : désactivé).
    password_script: String,
    /// Script des adresses et des cartes (voir `forms`).
    form_script: String,
    /// Icônes des sites (voir `icons`).
    icons: icons::Icons,
    /// Port du relais réseau de TitanFox (voir `proxy`).
    relay: Option<u16>,
    notices: notices::Notices,
    positions: position::Positions,
}

/// Moteur WebKit d'une fenêtre ; le détruire ferme ses pages.
pub struct WebKitEngine {
    state: Rc<RefCell<State>>,
    key: u64,
}

impl WebKitEngine {
    /// `window` : la fenêtre de TitanFox (vue de GPUI) ; `database` : base de
    /// TitanFox, où sont gardées les listes du bloqueur ; `extensions` :
    /// dossier du profil quand les extensions sont activées.
    pub fn new(
        window: RawWindowHandle,
        private: bool,
        database: Option<PathBuf>,
        extensions: Option<PathBuf>,
        relay: Option<u16>,
        emit: Emit,
    ) -> anyhow::Result<Self> {
        let RawWindowHandle::AppKit(handle) = window else { anyhow::bail!("fenêtre macOS attendue") };
        let mtm = MainThreadMarker::new().ok_or_else(|| anyhow::anyhow!("moteur WebKit hors du fil principal"))?;
        // SAFETY: GPUI donne la vue de sa fenêtre, vivante tant que la fenêtre l'est.
        let gpui_view: &NSView = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        // wry veut une vue parente dans la fenêtre ; les pages n'y restent
        // que le temps que le shell les confie à GPUI.
        let container = NSView::initWithFrame(NSView::alloc(mtm), gpui_view.bounds());
        container.setHidden(true);
        gpui_view.addSubview(&container);
        let key = NEXT_ENGINE.fetch_add(1, Ordering::Relaxed);
        let shared = Rc::new(Shared {
            emit: emit.clone(),
            key,
            blocker: RefCell::default(),
            blocked: RefCell::default(),
            fresh: RefCell::default(),
            allowed_once: RefCell::default(),
            dialog: RefCell::default(),
            certificates: RefCell::new(crate::site_certificates::Accepted::load(
                database.as_ref().filter(|_| !private).and_then(|file| Some(file.parent()?.join("certificats.json"))),
                certificates::now(),
            )),
            certificates_seen: RefCell::default(),
            certificate_offers: RefCell::default(),
            permissions: RefCell::default(),
            app_links: RefCell::default(),
            next_request: Cell::new(0),
            rule_lists: RefCell::default(),
            controllers: RefCell::default(),
            unruled: RefCell::default(),
            ext: RefCell::default(),
        });
        let state = Rc::new(RefCell::new(State {
            parent: Parent(container),
            shared,
            pages: HashMap::new(),
            new_pages: Vec::new(),
            watchdog: watchdog::Watchdog::default(),
            bounds: Rect { x: 0, y: 0, width: 0, height: 0 },
            next_id: ENGINE_TAB_ID_BASE,
            private,
            database,
            privacy: PrivacyConfig::default(),
            performance: PerformanceConfig::default(),
            dark: DarkModeConfig::default(),
            dark_scheme: None,
            user_agent: titanfox_ipc::UserAgentConfig {
                preset: titanfox_ipc::UserAgentPreset::Safari,
                ..Default::default()
            },
            rules: rules::Rules::default(),
            cpu_samples: HashMap::new(),
            extensions: false,
            active: None,
            beside: None,
            addon_scripts: Vec::new(),
            translator: None,
            password_script: String::new(),
            form_script: String::new(),
            icons: icons::Icons::default(),
            relay,
            notices: notices::Notices::default(),
            positions: position::Positions::default(),
        }));
        ENGINES.with(|engines| engines.borrow_mut().insert(key, Rc::downgrade(&state)));
        // Extensions : WKWebExtension (macOS 15.4), jamais en navigation privée.
        if let Some(profile) = extensions.filter(|_| !private) {
            if extensions::available() {
                let shared = state.borrow().shared.clone();
                let window = extensions::ExtWindow::new(Rc::downgrade(&shared), gpui_view.retain(), mtm);
                shared.ext_set_window(window.clone());
                state.borrow_mut().extensions = true;
                extensions::register(key, emit.clone(), window, &profile);
            } else {
                log::warn!("extensions : WebKit ne les prend en charge qu'à partir de macOS 15.4");
            }
        }
        poll_audio(key);
        let version = objc2_foundation::NSProcessInfo::processInfo().operatingSystemVersionString().to_string();
        // Menus contextuels, listes, sélecteur de fichiers et outils de
        // développement : ceux de WebKit.
        emit(EngineMsg::Ready { gpu: format!("WebKit ({version})"), engine: "WebKit (Safari)".into(), native_ui: true });
        Ok(Self { state, key })
    }

    /// Message du shell.
    pub fn handle(&self, msg: ShellMsg) {
        let Ok(mut state) = self.state.try_borrow_mut() else {
            // Rare (rappel de WebKit en cours) : traité au prochain tour.
            run(self.key, move |state| state.handle(msg));
            return;
        };
        state.handle(msg);
    }

    /// Confie à GPUI les pages créées depuis le dernier appel : le shell les
    /// affiche ensuite comme des éléments (`gpui::NativeView`).
    pub fn adopt_pages(&self, window: &mut gpui::Window, cx: &mut gpui::App) -> Vec<(TabId, gpui::NativeView)> {
        let Ok(mut state) = self.state.try_borrow_mut() else { return Vec::new() };
        let ids = std::mem::take(&mut state.new_pages);
        let mut adopted = Vec::new();
        for id in ids {
            let Some(page) = state.pages.get(&id) else { continue };
            let webview = page.view.webview();
            let view: &NSView = &webview;
            // GPUI veut une vue hors de toute hiérarchie.
            view.removeFromSuperview();
            let pointer: NonNull<c_void> = NonNull::from(view).cast();
            // SAFETY: vue AppKit vivante (gardée par wry et retenue par GPUI),
            // sortie de sa vue parente juste au-dessus ; GPUI décide ensuite
            // seul de son cadre, de son affichage et de son ordre.
            match unsafe { gpui::NativeView::new(pointer, window, cx) } {
                Ok(native) => adopted.push((id, native)),
                Err(error) => log::warn!("page WebKit {id} non affichable : {error:#}"),
            }
        }
        adopted
    }
}

impl Drop for WebKitEngine {
    fn drop(&mut self) {
        ENGINES.with(|engines| engines.borrow_mut().remove(&self.key));
        if let Ok(state) = self.state.try_borrow()
            && state.extensions
        {
            extensions::unregister(self.key, &state.shared.ext_tabs());
        }
        if let Ok(mut state) = self.state.try_borrow_mut() {
            state.shutdown();
            state.parent.0.removeFromSuperview();
        }
    }
}

/// Relève toutes les secondes quelles pages jouent du son (icône de
/// l'onglet, et onglets à ne pas mettre en veille) et lesquelles ne répondent
/// plus, tant que le moteur vit.
fn poll_audio(key: u64) {
    after(Duration::from_secs(1), move || {
        run(key, |state| {
            state.poll_audio();
            state.watch_pages();
            poll_audio(state.shared.key);
        })
    });
}

impl State {
    fn emit(&self, msg: EngineMsg) {
        self.shared.emit(msg);
    }

    fn handle(&mut self, msg: ShellMsg) {
        match msg {
            ShellMsg::CreateTab { id, url, background } => {
                self.create(id, &url);
                // Onglet affiché d'emblée : actif pour les extensions.
                if self.extensions && !background {
                    self.shared.ext_activate_tab(id);
                }
            },
            ShellMsg::CloseTab { id } => self.remove_page(id),
            // Le shell n'affiche que la page de l'onglet actif : GPUI cache
            // les autres. Les extensions apprennent l'onglet actif. Les
            // médias inaudibles de l'onglet quitté se mettent en pause (s'il
            // n'est pas à garder éveillé) et reprennent à son retour.
            ShellMsg::ActivateTab { id } => {
                if self.extensions {
                    self.shared.ext_activate_tab(id);
                }
                // Affichée à côté, la page quittée reste vivante.
                let previous = self.active.replace(id).filter(|previous| *previous != id && self.beside != Some(*previous));
                if let Some(previous) = previous
                    && self.performance.suspend_background_tabs
                {
                    self.pause_background_media(previous);
                }
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.evaluate_script(RESUME_MEDIA_JS);
                }
            },
            ShellMsg::Navigate { id, url } => self.navigate(id, &url),
            ShellMsg::GoBack { id } => self.native(id, |wk| unsafe { drop(wk.goBack()) }),
            ShellMsg::GoForward { id } => self.native(id, |wk| unsafe { drop(wk.goForward()) }),
            ShellMsg::HardReload { id, clear } => {
                let Some(webview) = self.pages.get(&id).map(|page| page.view.webview()) else { return };
                if clear {
                    capture::clear_cache_then_reload(&webview);
                } else {
                    // SAFETY: WKWebView vivante, sur le fil principal.
                    unsafe { drop(webview.reloadFromOrigin()) };
                }
            },
            ShellMsg::ClearSiteData { id, origin } => {
                if let Some(webview) = self.pages.get(&id).map(|page| page.view.webview())
                    && titanfox_ipc::same_origin(&page_url(&webview), &origin)
                {
                    capture::clear_site_data(&webview, &origin);
                }
            },
            ShellMsg::SaveDownload { ticket, path } => downloads::save(ticket, path.as_deref(), &self.shared.emit),
            ShellMsg::CancelDownload { ticket } => downloads::cancel(ticket),
            ShellMsg::Reload { id } => {
                // Bloqueur en cours de mise à jour (site autorisé, « Bloquer
                // ce site ») : la page attend ses nouvelles règles.
                if self.rules_pending() {
                    self.defer_reload(id);
                } else {
                    self.native(id, |wk| unsafe { drop(wk.reload()) });
                }
            },
            // GPUI place et montre les pages (élément de la zone de contenu) ;
            // la taille ne sert qu'à créer les suivantes aux bonnes dimensions.
            ShellMsg::SetBounds { rect, .. } => {
                self.bounds = rect;
                self.shared.ext.borrow_mut().set_bounds(rect);
            },
            // GPUI place les deux pages ; seule la pause des médias change.
            ShellMsg::SetBeside { other, .. } => {
                let previous = std::mem::replace(&mut self.beside, other);
                if let Some(page) = other.and_then(|id| self.pages.get(&id)) {
                    let _ = page.view.evaluate_script(RESUME_MEDIA_JS);
                }
                if let Some(previous) = previous.filter(|previous| Some(*previous) != other && Some(*previous) != self.active)
                    && self.performance.suspend_background_tabs
                {
                    self.pause_background_media(previous);
                }
            },
            ShellMsg::SetZoom { id, zoom } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.zoom(f64::from(zoom.clamp(0.25, 5.0)));
                }
            },
            ShellMsg::SetColorScheme { dark } => {
                self.dark_scheme = Some(dark);
                for page in self.pages.values() {
                    capture::set_appearance(&page.view.webview(), dark);
                }
            },
            ShellMsg::SetAdblock { enabled, lists, user_filters } => self.set_adblock(enabled, lists, user_filters),
            ShellMsg::SetAdblockExceptions { hosts } => self.set_adblock_exceptions(hosts),
            ShellMsg::PickElement { id, capture } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.evaluate_script(&format!("window.__tfPickElement && window.__tfPickElement({capture})"));
                }
            },
            // Le clavier suit le focus de GPUI, que le shell donne à la page
            // (`Browser::focus_content`) : la page ne le prend pas d'elle-même.
            ShellMsg::FocusContent => {},
            ShellMsg::SetNotificationDecisions { decisions } => self.set_notice_decisions(decisions),
            ShellMsg::ForgetCertificate { url } => self.forget_certificate(&url),
            ShellMsg::ClearCache => {
                let stores = self.pages.values().map(|page| page.view.webview()).collect::<Vec<_>>();
                capture::clear_cache(&stores);
            },
            ShellMsg::EvalJs { id, request, script } => {
                let emit = self.shared.emit.clone();
                let started = self.pages.get(&id).map(|page| {
                    page.view.evaluate_script_with_callback(&script, move |result| {
                        emit(EngineMsg::EvalResult { request, result: Ok(result) });
                    })
                });
                if !matches!(started, Some(Ok(()))) {
                    self.emit(EngineMsg::EvalResult { request, result: Err(format!("onglet {id} absent du moteur")) });
                }
            },
            ShellMsg::ReadCookies { id, request, origin } => match self.pages.get(&id).map(|page| page.view.webview()) {
                Some(webview) if titanfox_ipc::same_origin(&page_url(&webview), &origin) => {
                    capture::read_cookies(&webview, &origin, request, self.shared.emit.clone());
                },
                Some(_) => self.emit(EngineMsg::Cookies { request, result: Err("la page a changé de site".into()) }),
                None => self.emit(EngineMsg::Cookies { request, result: Err(format!("onglet {id} absent du moteur")) }),
            },
            ShellMsg::Screenshot { id, request } => match self.pages.get(&id) {
                Some(page) => capture::screenshot(&page.view.webview(), request, self.shared.emit.clone()),
                None => {
                    self.emit(EngineMsg::ScreenshotResult { request, result: Err(format!("onglet {id} absent du moteur")) })
                },
            },
            // GPUI dessine son interface par-dessus les pages : rien à découper.
            ShellMsg::SetOcclusion { .. } => {},
            // WebKit défile en douceur avec le système et dessine les SVG
            // correctement ; il ne signale pas ses requêtes à l'application.
            ShellMsg::SetOptimize { .. } | ShellMsg::SetPopupPolicy { .. } | ShellMsg::SetSmoothScrolling { .. } | ShellMsg::SetCompatFixes { .. } | ShellMsg::SetNetworkCapture { .. } => {},
            // WebKit ne connaît pas le protocole DevTools de Chromium : le
            // serveur MCP passe par du JavaScript.
            ShellMsg::Cdp { request, .. } => {
                self.emit(EngineMsg::CdpResult { request, result: Err("WebKit ne connaît pas le protocole DevTools".into()) });
            },
            ShellMsg::CdpWatch { .. } => {},
            ShellMsg::OpenDevTools { id } => {
                if let Some(page) = self.pages.get(&id)
                    && !capture::open_inspector(&page.view.webview())
                {
                    log::warn!("inspecteur web de WebKit indisponible");
                }
            },
            // WebKit affiche lui-même menus contextuels, listes et sélecteur
            // de fichiers : le shell n'en ouvre pas pour lui.
            ShellMsg::PageMenuResult { .. } | ShellMsg::SelectResult { .. } | ShellMsg::FilesResult { .. } => {},
            ShellMsg::DialogResult { ok, value } => {
                let dialog = self.shared.dialog.borrow_mut().take();
                if let Some(dialog) = dialog {
                    dialog.answer(ok, value);
                }
            },
            ShellMsg::PermissionResult { request, allow } if self.shared.answer_app_link(request, allow) => {},
            ShellMsg::PermissionResult { request, allow } if self.answer_notice(request, allow) || self.answer_position(request, allow) => {},
            ShellMsg::PermissionResult { request, allow } => {
                let pending = self.shared.permissions.borrow_mut().remove(&request);
                if let Some(pending) = pending {
                    pending.answer(allow);
                }
            },
            ShellMsg::Print { id } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.print();
                }
            },
            ShellMsg::SetMuted { id, muted } => {
                if let Some(page) = self.pages.get_mut(&id) {
                    page.muted = muted;
                    if !capture::set_muted(&page.view.webview(), muted) {
                        let _ = page.view.evaluate_script(&mute_script(muted));
                    }
                    let playing = page.audible;
                    self.emit(EngineMsg::Audible { id, playing, muted });
                }
            },
            ShellMsg::ExitPageFullscreen { id } => {
                if let Some(page) = self.pages.get(&id) {
                    let _ = page.view.evaluate_script(EXIT_FULLSCREEN_JS);
                    capture::close_media_presentations(&page.view.webview());
                }
            },
            ShellMsg::OpenExtensionPopup { url, right_x } => {
                if self.extensions {
                    extensions::open_popup(&self.shared, &url, right_x);
                }
            },
            ShellMsg::CloseExtensionPopup => extensions::close_popup(),
            // WebKit garde les réglages synchronisés (`storage.sync`) des
            // extensions pour lui : pas de lecture ni d'écriture possibles.
            ShellMsg::ExtensionSettings { folder, .. } => self.emit(EngineMsg::ExtensionSettings { folder, json: None }),
            // Panneaux latéraux : WebView2 seulement.
            ShellMsg::OpenSidePanel { .. }
            | ShellMsg::ConfigureSidePanel { .. }
            | ShellMsg::SetSidePanelBounds { .. }
            | ShellMsg::ActivateSidePanel { .. }
            | ShellMsg::SidePanelBack { .. }
            | ShellMsg::SidePanelReload { .. }
            | ShellMsg::CloseSidePanel { .. } => {},
            ShellMsg::SetPrivacy(privacy) => {
                self.privacy = privacy;
                self.update_scripts();
                self.privacy_changed();
            },
            ShellMsg::SetUserAgent(config) => {
                self.user_agent = config;
                let agent = self.user_agent_string().map(|agent| NSString::from_str(&agent));
                // Les pages des extensions gardent l'agent de WebKit (voir `extensions`).
                for page in self.pages.values().filter(|page| page.extension.is_none()) {
                    let webview = page.view.webview();
                    // SAFETY: WKWebView vivante, sur le fil principal ; pris en
                    // compte à la prochaine navigation.
                    unsafe { webview.setCustomUserAgent(agent.as_deref()) };
                }
            },
            ShellMsg::SetPerformance(performance) => {
                self.performance = performance;
                self.update_scripts();
            },
            ShellMsg::SetAddons { scripts, live } => self.set_addons(scripts, &live),
            ShellMsg::SetPasswordManager { enabled, capture } => self.set_password_manager(enabled, capture),
            ShellMsg::SetFormFiller { addresses, cards, capture } => self.set_form_filler(addresses, cards, capture),
            ShellMsg::FillForm { id, page, origin, frame, field, values } => self.fill_form(id, &page, &origin, frame, field, &values),
            ShellMsg::FillPassword { id, origin, field, username, password } => {
                self.fill_password(id, &origin, field, username.as_deref(), password.as_ref());
            },
            ShellMsg::SetDarkMode(dark) => {
                self.dark = dark;
                self.update_scripts();
            },
            // WebKit ralentit déjà de lui-même les pages cachées (minuteurs,
            // rendu) et n'offre pas de mise en veille d'une page à la demande :
            // les médias inaudibles des onglets d'arrière-plan sont mis en
            // pause ; décharger les onglets reste l'affaire du shell.
            ShellMsg::SuspendBackgroundTabs => {
                let background: Vec<TabId> = self.pages.keys().copied().filter(|id| Some(*id) != self.active).collect();
                for id in background {
                    self.pause_background_media(id);
                }
            },
            ShellMsg::SetKeepAwake { id, keep_awake } => {
                if let Some(page) = self.pages.get_mut(&id) {
                    page.keep_awake = keep_awake;
                    if keep_awake {
                        let _ = page.view.evaluate_script(RESUME_MEDIA_JS);
                    }
                }
            },
            // Le shell ne le demande que pour l'onglet affiché ; une page
            // cachée n'a rien à montrer (WebKit refuse la capture).
            ShellMsg::CaptureTabPreview { id } => {
                if let Some(page) = self.pages.get(&id) {
                    capture::tab_preview(&page.view.webview(), id, self.shared.emit.clone());
                }
            },
            ShellMsg::RequestTabStats => {
                let pages: Vec<(TabId, Retained<WryWebView>)> =
                    self.pages.iter().map(|(id, page)| (*id, page.view.webview())).collect();
                let stats: Vec<TabStat> = capture::tab_stats(&pages, &mut self.cpu_samples);
                self.emit(EngineMsg::TabStats { stats });
            },
            ShellMsg::Shutdown => self.shutdown(),
            ShellMsg::SetTranslator { dir } => self.set_translator(dir),
            ShellMsg::TranslatorJob { job } => self.translator_job(&job),
        }
    }

    /// Met en pause les médias inaudibles d'un onglet d'arrière-plan
    /// (voir [`pause_media_script`]), sauf s'il est à garder éveillé.
    fn pause_background_media(&self, id: TabId) {
        if let Some(page) = self.pages.get(&id).filter(|page| !page.keep_awake && page.extension.is_none()) {
            let _ = page.view.evaluate_script(&pause_media_script(page.muted));
        }
    }

    /// Appel sur la WKWebView d'un onglet.
    fn native(&self, id: TabId, call: impl FnOnce(&WryWebView)) {
        if let Some(page) = self.pages.get(&id) {
            call(&page.view.webview());
        }
    }

    /// Ferme toutes les pages ; les questions en attente sont refusées.
    fn shutdown(&mut self) {
        let dialog = self.shared.dialog.borrow_mut().take();
        drop(dialog);
        let permissions = std::mem::take(&mut *self.shared.permissions.borrow_mut());
        drop(permissions);
        self.pages.clear();
        self.new_pages.clear();
        self.translator = None;
        self.shared.controllers.borrow_mut().clear();
        self.shared.unruled.borrow_mut().clear();
    }

    /// Ferme la page d'un onglet (onglet fermé par le shell).
    fn remove_page(&mut self, id: TabId) {
        self.drop_page(id, false);
    }

    /// Retire la page d'un onglet ; `replacing` : une autre page prend sa
    /// place dans le même onglet (passage d'une page web à une page
    /// d'extension, ou l'inverse).
    fn drop_page(&mut self, id: TabId, replacing: bool) {
        if self.extensions {
            self.shared.ext_close_tab(id, replacing);
        }
        // Dialogue et demandes de la page : refusés avant qu'elle disparaisse.
        let dialog = {
            let mut dialog = self.shared.dialog.borrow_mut();
            if dialog.as_ref().is_some_and(|dialog| dialog.tab() == id) { dialog.take() } else { None }
        };
        drop(dialog);
        let dropped: Vec<Rc<delegates::MediaRequest>> = {
            let mut permissions = self.shared.permissions.borrow_mut();
            let requests: Vec<u64> =
                permissions.iter().filter(|(_, pending)| pending.tab() == id).map(|(request, _)| *request).collect();
            requests.iter().filter_map(|request| permissions.remove(request)).collect()
        };
        drop(dropped);
        self.shared.forget_app_links(id);
        let frozen = self.watchdog.forget(id);
        let pid = self.pages.get(&id).filter(|_| frozen).and_then(|page| capture::web_process(&page.view.webview()));
        if let Some(page) = self.pages.remove(&id) {
            page_menu::detach(&page.view.webview());
            notices::forget(&self.shared, id);
            self.forget_positions(id);
        }
        if let Some(pid) = pid {
            // Figée, la page n'entendra pas qu'on la ferme : son processus
            // garderait un cœur occupé.
            log::warn!("page figée (onglet {id}) : processus {pid} arrêté");
            // SAFETY: signal à un processus de page de WebKit, lancé pour TitanFox.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        self.new_pages.retain(|page| *page != id);
        self.forget_icon(id);
        self.shared.detach_rules(id);
        self.shared.blocked.borrow_mut().remove(&id);
        self.shared.fresh.borrow_mut().remove(&id);
        self.shared.allowed_once.borrow_mut().remove(&id);
        self.shared.certificate_offers.borrow_mut().remove(&id);
    }

    /// Ferme une page de lui-même (fenêtre publicitaire) : le shell ferme l'onglet.
    fn close_page(&mut self, id: TabId) {
        if self.pages.contains_key(&id) {
            self.remove_page(id);
            self.emit(EngineMsg::TabClosed { id });
        }
    }

    /// Affiche la page de TitanFox à la place d'un site bloqué, à son adresse.
    fn show_blocked_page(&mut self, id: TabId, url: String) {
        let Some(page) = self.pages.get(&id) else { return };
        let html = NSString::from_str(&blocker::blocked_page_html(&url));
        let base = NSURL::URLWithString(&NSString::from_str(&url));
        self.shared.allow_once(id, url);
        // SAFETY: WKWebView vivante, sur le fil principal.
        unsafe { drop(page.view.webview().loadHTMLString_baseURL(&html, base.as_deref())) };
    }

    /// Page de TitanFox à la place d'une adresse qui n'a pas pu s'ouvrir.
    fn show_error_page(&mut self, id: TabId, url: String, message: String) {
        let Some(page) = self.pages.get(&id) else { return };
        let html = NSString::from_str(&error_page_html(&url, &message));
        let base = NSURL::URLWithString(&NSString::from_str(&url));
        // SAFETY: WKWebView vivante, sur le fil principal.
        unsafe { drop(page.view.webview().loadHTMLString_baseURL(&html, base.as_deref())) };
    }

    /// Adresse demandée par le shell. Une page web et une page d'extension ne
    /// partagent pas la même configuration WebKit : passer de l'une à
    /// l'autre remplace la page de l'onglet.
    fn navigate(&mut self, id: TabId, url: &str) {
        let url = if self.extensions { extensions::translate(url) } else { url.to_owned() };
        let Some(page) = self.pages.get(&id) else { return };
        if self.extensions && extensions::extension_of(&url) != page.extension {
            self.drop_page(id, true);
            self.create_page(id, &url, true);
            // Le shell confie la nouvelle page à GPUI à son prochain rendu.
            self.emit(EngineMsg::UrlChanged { id, url });
            return;
        }
        load(&page.view.webview(), &url);
    }

    /// Onglet ouvert pour une extension (`tabs.create`, options, fenêtre) :
    /// comme un onglet ouvert par une page, à côté de l'onglet actif.
    fn open_extension_tab(&mut self, url: String, background: bool) -> Option<Retained<extensions::ExtTab>> {
        let opener = self.shared.ext.borrow().active_id().unwrap_or_default();
        let child = self.next_id;
        self.next_id += 1;
        self.create(child, &url);
        if !self.pages.contains_key(&child) {
            return None;
        }
        self.emit(EngineMsg::TabOpened { id: child, opener, background });
        self.emit(EngineMsg::UrlChanged { id: child, url });
        self.shared.ext.borrow().tab(child)
    }

    /// Nouvel onglet demandé par la page de l'onglet `opener` : fenêtre
    /// ouverte par la page (`window_of` : adresse de la page, l'onglet est
    /// surveillé tant que sa première page n'a pas fini de charger), ou lien
    /// ouvert par l'utilisateur (Cmd+clic, clic molette).
    fn open_child(&mut self, opener: TabId, url: String, window_of: Option<String>, background: bool) {
        let child = self.next_id;
        self.next_id += 1;
        self.create(child, &url);
        if self.pages.contains_key(&child) {
            if let Some(opener_page) = window_of {
                self.shared.fresh.borrow_mut().insert(child, (opener, opener_page));
            }
            // Le shell le place à côté de la page d'origine.
            self.emit(EngineMsg::TabOpened { id: child, opener, background });
            self.emit(EngineMsg::UrlChanged { id: child, url });
        }
    }

    /// Signale les pages affichées qui ne répondent plus.
    fn watch_pages(&mut self) {
        let mut changes = Vec::new();
        for (&id, page) in &self.pages {
            let webview = page.view.webview();
            let shown = webview.window().is_some_and(|window| window.isVisible()) && !webview.isHiddenOrHasHiddenAncestor();
            let asking = self.shared.dialog.borrow().as_ref().is_some_and(|dialog| dialog.tab() == id);
            if let Some(frozen) = self.watchdog.tick(id, &webview, shown && !asking) {
                changes.push(EngineMsg::PageFrozen { id, frozen, pid: capture::web_process(&webview).map(|pid| pid as u32) });
            }
        }
        for msg in changes {
            self.emit(msg);
        }
    }

    fn poll_audio(&mut self) {
        let mut changes = Vec::new();
        for (id, page) in &mut self.pages {
            let Some(playing) = capture::playing_audio(&page.view.webview()) else { continue };
            if playing != page.audible {
                page.audible = playing;
                changes.push(EngineMsg::Audible { id: *id, playing, muted: page.muted });
            }
        }
        for msg in changes {
            self.emit(msg);
        }
    }

    /// Agent utilisateur à annoncer ; `None` : celui de WebKit (Safari).
    fn user_agent_string(&self) -> Option<String> {
        use titanfox_pages::user_agent::{self, UaPlatform};
        user_agent::compose(&self.user_agent, "", UaPlatform::Mac, user_agent::today()).map(|agent| agent.string)
    }

    fn page_script(&self) -> String {
        titanfox_pages::scripts::build_document_script(&self.privacy, &self.performance, &self.dark)
    }

    /// Réglages des pages changés : le script de chaque page est remplacé
    /// (documents suivants, comme avec WebView2) et les pages ouvertes
    /// suivent tout de suite.
    fn update_scripts(&mut self) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let source = NSString::from_str(&self.page_script());
        let live = titanfox_pages::scripts::build_live_update_script(&self.privacy, &self.performance, &self.dark);
        for page in self.pages.values_mut() {
            let script = user_script(&source, false, mtm);
            replace_user_script(&page.view.manager(), &page.script, &script);
            page.script = script;
            let _ = page.view.evaluate_script(&live);
        }
    }

    fn addon_user_scripts(&self, mtm: MainThreadMarker) -> Vec<Retained<WKUserScript>> {
        let notices = self.notice_script() + "\n" + titanfox_pages::geolocation::SCRIPT;
        let fillers = [&self.password_script, &self.form_script].into_iter().filter(|script| !script.is_empty());
        std::iter::once(&notices).chain(fillers).chain(&self.addon_scripts).map(|source| user_script(&NSString::from_str(source), false, mtm)).collect()
    }

    /// Addons changés : leurs scripts sont remplacés pour les prochains
    /// documents, et `live` est lancé dans les pages ouvertes.
    fn set_addons(&mut self, scripts: Vec<String>, live: &str) {
        if self.addon_scripts != scripts {
            self.addon_scripts = scripts;
            self.replace_addon_scripts();
        }
        if !live.is_empty() {
            for page in self.pages.values() {
                let _ = page.view.evaluate_script(live);
            }
        }
    }

    /// Place dans chaque page les scripts des addons et des mots de passe, à
    /// la place des précédents.
    fn replace_addon_scripts(&mut self) {
        let Some(mtm) = MainThreadMarker::new() else { return };
        let new = self.addon_user_scripts(mtm);
        for page in self.pages.values_mut() {
            let controller = page.view.manager();
            // SAFETY: contrôleur et scripts vivants, sur le fil principal.
            unsafe {
                let all = controller.userScripts();
                controller.removeAllUserScripts();
                for script in all.iter().filter(|script| !page.addon_scripts.iter().any(|old| std::ptr::eq(&**script, &**old))) {
                    controller.addUserScript(&script);
                }
                for script in &new {
                    controller.addUserScript(script);
                }
            }
            page.addon_scripts = new.clone();
        }
    }

    /// Gestionnaire de mots de passe activé, changé ou arrêté : dans les
    /// prochains documents et dans les pages ouvertes.
    fn set_password_manager(&mut self, enabled: bool, capture: bool) {
        let script = if enabled { titanfox_pages::passwords::document_script(capture) } else { String::new() };
        if self.password_script == script {
            return;
        }
        let live = if enabled { script.clone() } else { titanfox_pages::passwords::STOP_SCRIPT.to_owned() };
        self.password_script = script;
        self.replace_addon_scripts();
        for page in self.pages.values() {
            let _ = page.view.evaluate_script(&live);
        }
    }

    /// Remplit un formulaire de connexion. L'origine est comparée à l'adresse
    /// que WebKit donne maintenant, puis revérifiée dans la page par le script.
    fn fill_password(
        &self,
        id: TabId,
        origin: &str,
        field: u32,
        username: Option<&str>,
        password: Option<&titanfox_ipc::Secret>,
    ) {
        let Some(page) = self.pages.get(&id).filter(|page| page.extension.is_none()) else { return };
        if titanfox_pages::passwords::web_origin(&page_url(&page.view.webview())).as_deref() != Some(origin) {
            return;
        }
        let script = titanfox_pages::passwords::fill_script(origin, field, username, password);
        let _ = page.view.evaluate_script(script.expose());
    }

    fn create(&mut self, id: TabId, url: &str) {
        self.create_page(id, url, false);
    }

    /// Crée la page d'un onglet ; `replaces` : elle remplace une page
    /// retirée juste avant (voir [`Self::navigate`]).
    fn create_page(&mut self, id: TabId, url: &str, replaces: bool) {
        if self.pages.contains_key(&id) {
            return;
        }
        let Some(mtm) = MainThreadMarker::new() else { return };
        // Avec les extensions : configuration reliée à leur contrôleur, ou
        // celle de l'extension pour une de ses pages.
        let url = if self.extensions { extensions::translate(url) } else { url.to_owned() };
        let configuration = if self.extensions { extensions::page_configuration(&url) } else { None };
        let extension = configuration.as_ref().and_then(|(_, extension)| extension.clone());
        let shared = self.shared.clone();
        let key = shared.key;
        let native: Rc<OnceCell<Retained<WryWebView>>> = Rc::new(OnceCell::new());
        let (load_shared, load_native) = (shared.clone(), native.clone());
        let title_shared = shared.clone();
        let (ipc_emit, download_emit, crash_emit) = (shared.emit.clone(), shared.emit.clone(), shared.emit.clone());
        let popup_shared = shared.clone();
        let mut builder = WebViewBuilder::new();
        if let Some((configuration, _)) = configuration {
            builder = builder.with_webview_configuration(configuration);
        }
        // Les pages des extensions gardent l'agent de WebKit (voir `extensions`).
        if extension.is_none()
            && let Some(agent) = self.user_agent_string()
        {
            builder = builder.with_user_agent(agent);
        }
        // Pas d'adresse ni de script ici : la page se charge une fois les
        // délégués de TitanFox, le script et les règles du bloqueur en place.
        if let Some(store) = crate::profiles::store_identifier(crate::profiles::current_id()).filter(|_| !self.private) {
            builder = builder.with_data_store_identifier(store);
        }
        let built = builder
            .with_bounds(self.wry_bounds())
            // Visible dans son conteneur ; c'est GPUI qui la montre ou la cache.
            .with_visible(true)
            // Le clavier suit le focus de GPUI : la page ne le prend pas seule.
            .with_focused(false)
            .with_incognito(self.private)
            .with_back_forward_navigation_gestures(true)
            // Inspecteur web de Safari (F12) et « Inspecter l'élément ».
            .with_devtools(true)
            .with_on_page_load_handler(move |event, url| {
                let state = match event {
                    PageLoadEvent::Started => LoadState::HeadParsed,
                    PageLoadEvent::Finished => {
                        // Première page chargée : l'onglet n'est plus une fenêtre neuve.
                        load_shared.fresh.borrow_mut().remove(&id);
                        LoadState::Complete
                    },
                };
                // Adresse finale (après redirections) : listes de règles du site.
                load_shared.sync_rules(id, &url);
                certificates::report(&load_shared, id, &url);
                let address = url.clone();
                let started = matches!(state, LoadState::HeadParsed);
                later(key, move |state| {
                    state.notice_page_changed(id, &address);
                    if started {
                        state.forget_positions(id);
                    }
                });
                load_shared.emit(EngineMsg::UrlChanged { id, url });
                load_shared.emit(EngineMsg::LoadStateChanged { id, state });
                load_shared.ext_tab_changed(
                    id,
                    WKWebExtensionTabChangedProperties::Loading
                        | WKWebExtensionTabChangedProperties::URL
                        | WKWebExtensionTabChangedProperties::Title,
                );
                if let Some(wk) = load_native.get() {
                    let (back, forward) = unsafe { (wk.canGoBack(), wk.canGoForward()) };
                    load_shared.emit(EngineMsg::HistoryChanged { id, can_go_back: back, can_go_forward: forward });
                    if let Some(title) = unsafe { wk.title() } {
                        let title = title.to_string();
                        load_shared.emit(EngineMsg::TitleChanged { id, title: (!title.is_empty()).then_some(title) });
                    }
                }
            })
            .with_document_title_changed_handler(move |title| {
                title_shared.emit(EngineMsg::TitleChanged { id, title: (!title.is_empty()).then_some(title) });
                title_shared.ext_tab_changed(id, WKWebExtensionTabChangedProperties::Title);
            })
            .with_ipc_handler(move |request| {
                // Mots de passe : avec l'adresse du cadre, donnée par WebKit.
                if let Some(message) = request.body().strip_prefix(titanfox_pages::passwords::MESSAGE_PREFIX) {
                    if message.len() <= titanfox_pages::passwords::MAX_MESSAGE {
                        ipc_emit(EngineMsg::PasswordMessage { id, source: request.uri().to_string(), body: message.into() });
                    }
                    return;
                }
                let address = request.uri().to_string();
                if icons::on_message(key, id, &address, request.body())
                    || notices::on_message(key, id, &address, request.body())
                    || position::on_message(key, id, &address, request.body())
                {
                    return;
                }
                on_page_message(&ipc_emit, id, request.body())
            })
            .with_new_window_req_handler(move |url, features| {
                let opener_page = page_url(&features.opener.webview);
                // Lien vers une autre application : pas d'onglet vide.
                if popup_shared.hand_over(id, &opener_page, &url, true) {
                    return NewWindowResponse::Deny;
                }
                // Fenêtre publicitaire (domaine des listes, site bloqué) :
                // refusée avant d'ouvrir quoi que ce soit.
                if popup_shared.blocks_popup(&url, &opener_page) {
                    popup_shared.count_blocked(id, &url);
                    popup_shared.emit(EngineMsg::WindowBlocked { id, url: url.clone(), known: true });
                    return NewWindowResponse::Deny;
                }
                // Fenêtre de connexion (taille demandée : Google, Apple,
                // paiements…) : vraie fenêtre liée à la page, sinon la
                // connexion ne revient pas au site.
                if let Some(webview) = popups::open(&url, &features) {
                    return NewWindowResponse::Create { webview };
                }
                // Nouvelle fenêtre demandée par la page : un onglet, comme
                // ailleurs dans TitanFox, créé hors de ce rappel de WebKit.
                later(key, move |state| state.open_child(id, url, Some(opener_page), false));
                NewWindowResponse::Deny
            })
            // wry ne laisse WebKit télécharger qu'avec ce rappel ; le délégué
            // de TitanFox (voir `downloads`) passe avant lui.
            .with_download_started_handler(move |url, _path| {
                download_emit(EngineMsg::Download {
                    id,
                    url,
                    referrer: None,
                    cookies: None,
                    user_agent: None,
                    filename: None,
                    size: None,
                    ticket: None,
                    engine_only: false,
                });
                false
            })
            .with_on_web_content_process_terminate_handler(move || {
                crash_emit(EngineMsg::Crashed { id, reason: "Le processus de la page s'est arrêté (WebKit).".into() });
            })
            .build_as_child(&self.parent);
        let view = match built {
            Ok(view) => view,
            Err(error) => {
                self.emit(EngineMsg::Crashed { id, reason: format!("WebKit : {error}") });
                return;
            },
        };
        let webview = view.webview();
        if !proxy::attach(&webview, self.relay) {
            log::warn!("DNS chiffré et proxy : macOS 14 au moins");
        }
        let _ = native.set(webview.clone());
        // Scripts de TitanFox, après celui de wry (`window.ipc`) : raccourcis
        // (page principale seule : dans un cadre, ils passent par les menus
        // de l'application) et script des pages, dans tous les cadres.
        let bridge = user_script(&NSString::from_str(PAGE_BRIDGE_JS), true, mtm);
        let script = user_script(&NSString::from_str(&self.page_script()), false, mtm);
        let controller = view.manager();
        // SAFETY: contrôleur de la page, sur le fil principal.
        unsafe {
            controller.addUserScript(&bridge);
            controller.addUserScript(&script);
        }
        let addon_scripts = self.addon_user_scripts(mtm);
        for script in &addon_scripts {
            // SAFETY: idem.
            unsafe { controller.addUserScript(script) };
        }
        let forms = extension.is_none().then(|| forms::attach(&webview, &controller, &shared, id, mtm));
        // Règles du bloqueur avant le premier chargement.
        shared.attach_rules(id, controller);
        if let Some(dark) = self.dark_scheme {
            capture::set_appearance(&webview, dark);
        }
        let navigation = delegates::Navigation::install(&webview, shared.clone(), id, mtm);
        let ui = delegates::Ui::install(&webview, shared.clone(), id, mtm);
        if extension.is_none() {
            page_menu::attach(&webview, &shared, id, mtm);
        }
        let url_observer = delegates::UrlObserver::new(&webview, shared.clone(), id, mtm);
        self.pages.insert(
            id,
            Page {
                view,
                script,
                addon_scripts,
                _navigation: navigation,
                _ui: ui,
                _url_observer: url_observer,
                audible: false,
                muted: false,
                keep_awake: false,
                extension,
                forms,
            },
        );
        self.new_pages.push(id);
        if self.extensions {
            self.shared.ext_open_tab(id, Retained::into_super(webview.clone()), replaces);
        }
        if let Some(page) = self.pages.get(&id) {
            load(&page.view.webview(), &url);
        }
    }

    fn wry_bounds(&self) -> wry::Rect {
        wry::Rect {
            position: PhysicalPosition::new(self.bounds.x, self.bounds.y).into(),
            size: PhysicalSize::new(self.bounds.width.max(1), self.bounds.height.max(1)).into(),
        }
    }
}

/// Texte sûr dans une page HTML.
fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Page affichée quand une adresse n'a pas pu s'ouvrir : site, raison donnée
/// par le système et bouton pour réessayer.
fn error_page_html(url: &str, message: &str) -> String {
    let host = url::Url::parse(url).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_default();
    let (host, message, url) = (html_escape(&host), html_escape(message), html_escape(url));
    format!(
        r#"<!DOCTYPE html><html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>{host} inaccessible</title><style>
:root{{color-scheme:light dark;font-family:system-ui,sans-serif}}
body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:Canvas;color:CanvasText}}
main{{max-width:520px;padding:32px;text-align:center}}
h1{{font-size:24px;margin:16px 0 8px}}p{{opacity:.75;line-height:1.5}}
.icon{{font-size:48px}}a{{display:inline-block;margin-top:16px;padding:10px 22px;border-radius:20px;background:#6750a4;color:#fff;text-decoration:none}}
</style></head><body><main><div class="icon">⚠️</div><h1>Impossible d'ouvrir {host}</h1>
<p>{message}</p><a href="{url}">Réessayer</a></main></body></html>"#
    )
}

/// Script injecté au début de chaque document (`main_frame_only` : page
/// principale seule, sinon aussi ses cadres).
fn user_script(source: &NSString, main_frame_only: bool, mtm: MainThreadMarker) -> Retained<WKUserScript> {
    // SAFETY: création d'un objet WebKit sur le fil principal.
    unsafe {
        WKUserScript::initWithSource_injectionTime_forMainFrameOnly(
            WKUserScript::alloc(mtm),
            source,
            WKUserScriptInjectionTime::AtDocumentStart,
            main_frame_only,
        )
    }
}

/// Remplace le script `old` par `new`, à sa place parmi les scripts de la
/// page (après celui de wry, qui définit `window.ipc`). WebKit ne sait
/// retirer un script qu'en les retirant tous.
fn replace_user_script(controller: &WKUserContentController, old: &WKUserScript, new: &WKUserScript) {
    // SAFETY: contrôleur et scripts vivants, sur le fil principal.
    unsafe {
        let scripts = controller.userScripts();
        controller.removeAllUserScripts();
        let mut placed = false;
        for script in scripts.iter() {
            if std::ptr::eq(&*script, old) {
                controller.addUserScript(new);
                placed = true;
            } else {
                controller.addUserScript(&script);
            }
        }
        if !placed {
            controller.addUserScript(new);
        }
    }
}

/// Message du script de la page (`window.ipc.postMessage`).
fn on_page_message(emit: &Emit, id: TabId, body: &str) {
    if let Some(name) = body.strip_prefix("__tf_shortcut:") {
        if let Some(shortcut) = shortcut(name) {
            emit(EngineMsg::Shortcut { shortcut });
        }
    } else if let Some(rest) = body.strip_prefix("__tf_key:") {
        // Raccourci d'une extension (`commands` du manifeste).
        if let Some((key, modifiers)) = rest.split_once('|') {
            let mut flags = objc2_app_kit::NSEventModifierFlags::Command;
            for (letter, flag) in [
                ('s', objc2_app_kit::NSEventModifierFlags::Shift),
                ('a', objc2_app_kit::NSEventModifierFlags::Option),
                ('c', objc2_app_kit::NSEventModifierFlags::Control),
            ] {
                if modifiers.contains(letter) {
                    flags |= flag;
                }
            }
            extensions::perform_key_command(key, flags);
        }
    } else if let Some(message) = body.strip_prefix(titanfox_ipc::ADDON_MESSAGE_PREFIX) {
        emit(EngineMsg::AddonMessage { id, body: message.to_owned() });
    } else if let Some(message) = body.strip_prefix(titanfox_translate::PAGE_PREFIX) {
        emit(EngineMsg::TranslateMessage { id, body: message.to_owned() });
    } else if body == "__tf_pointerdown" {
        emit(EngineMsg::PageFocused { id });
        emit(EngineMsg::ContentPointerDown);
    } else if let Some(selector) = body.strip_prefix("__tf_pick:") {
        emit(EngineMsg::ElementPicked { id, selector: selector.to_owned() });
    } else if let Some(hex) = body.strip_prefix("__tf_theme_color:") {
        let color = (!hex.is_empty()).then(|| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()).flatten();
        emit(EngineMsg::ThemeColor { id, color });
    } else if let Some(hex) = body.strip_prefix("__tf_pwa_color:") {
        let color = (!hex.is_empty()).then(|| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok()).flatten();
        emit(EngineMsg::PwaThemeColor { id, color });
    } else if let Some(rest) = body.strip_prefix(titanfox_pages::scripts::PAGE_STATE_PREFIX) {
        if let Some((scroll_x, scroll_y, form_dirty)) = titanfox_pages::scripts::parse_page_state(rest) {
            emit(EngineMsg::PageState { id, scroll_x, scroll_y, form_dirty });
        }
    } else if let Some(rest) = body.strip_prefix("__tf_dark_report:") {
        let mut parts = rest.split('|');
        if let (Some(host), Some(dark), Some(applied), Some(anti_flash)) = (parts.next(), parts.next(), parts.next(), parts.next()) {
            emit(EngineMsg::DarkModeReport {
                id,
                host: host.to_owned(),
                page_is_dark: dark == "1",
                applied: applied == "1",
                anti_flash_triggered: anti_flash == "1",
            });
        }
    } else if let Some(message) = body.strip_prefix(titanfox_pages::reader::MESSAGE_PREFIX) {
        emit(EngineMsg::ReaderMessage { id, body: message.to_owned() });
    }
}

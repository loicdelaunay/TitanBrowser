//! Notifications des sites sous macOS. WebKit n'offre pas l'API `Notification`
//! aux applications : le script de `titanfox_pages::notifications` la fournit
//! aux pages, et ce module montre les notifications par le centre de macOS.
//!
//! Le site est celui que WebKit donne avec le message, jamais celui que la
//! page prétend être ; son autorisation est vérifiée à chaque notification.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{LazyLock, Mutex};

use block2::{DynBlock, RcBlock};
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, define_class, msg_send};
use objc2_foundation::{NSArray, NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSound, UNUserNotificationCenter,
    UNUserNotificationCenterDelegate,
};
use titanfox_ipc::{EngineMsg, TabId};
use titanfox_pages::notifications::{self as pages, Event, Notice, PageMessage, Permission};
use wry::WebViewExtMacOS;

use super::{Shared, State, later};

/// Notifications gardées en mémoire pour le clic ; les plus anciennes restent
/// à l'écran, mais leur clic ne fait que ramener TitanFox.
const MAX_LIVE: usize = 200;

/// Autorisations des sites, et demandes en attente.
#[derive(Default)]
pub(super) struct Notices {
    /// Décisions du shell, par origine.
    decisions: BTreeMap<String, bool>,
    /// « Autoriser cette fois » : pour l'onglet, jusqu'à ce qu'il change de site.
    once: HashSet<(TabId, String)>,
    asked: HashMap<u64, (TabId, String)>,
    /// Le refus de macOS a déjà été expliqué.
    refusal_told: bool,
}

/// Page d'une notification affichée : moteur, onglet, numéro donné par la page.
type Owner = (u64, TabId, u64);

static LIVE: LazyLock<Mutex<HashMap<String, Owner>>> = LazyLock::new(Mutex::default);

fn live<R>(work: impl FnOnce(&mut HashMap<String, Owner>) -> R) -> R {
    work(&mut LIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner()))
}

pub(super) fn origin(address: &str) -> Option<String> {
    let url = url::Url::parse(address).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

/// Même étiquette et même site : la notification précédente est remplacée.
fn identifier(origin: &str, (key, tab, id): Owner, tag: &str) -> String {
    if tag.is_empty() { format!("page:{key}:{tab}:{id}") } else { format!("site:{origin}#{tag}") }
}

/// Message d'une page ; vrai s'il concernait les notifications.
pub(super) fn on_message(key: u64, tab: TabId, address: &str, body: &str) -> bool {
    let Some(message) = body.strip_prefix(pages::MESSAGE_PREFIX) else { return false };
    if let (Some(message), Some(origin)) = (pages::parse(message), origin(address)) {
        later(key, move |state| state.on_notice(tab, origin, message));
    }
    true
}

impl State {
    pub(super) fn notice_script(&self) -> String {
        if self.private {
            return pages::private_script();
        }
        pages::document_script(self.notices.decisions.iter().map(|(origin, allow)| (origin.as_str(), *allow)))
    }

    /// Décisions du shell : pour les prochains documents, et dans les pages
    /// ouvertes des sites dont la décision change.
    pub(super) fn set_notice_decisions(&mut self, decisions: BTreeMap<String, bool>) {
        if self.private || self.notices.decisions == decisions {
            return;
        }
        let old = std::mem::replace(&mut self.notices.decisions, decisions);
        self.replace_addon_scripts();
        for page in self.pages.values() {
            let Some(site) = origin(&super::page_url(&page.view.webview())) else { continue };
            let new = self.notices.decisions.get(&site).copied();
            if new != old.get(&site).copied() {
                let _ = page.view.evaluate_script(&pages::permission_script(Permission::from_decision(new)));
            }
        }
    }

    fn on_notice(&mut self, tab: TabId, origin: String, message: PageMessage) {
        let owner = |id| (self.shared.key, tab, id);
        match message {
            PageMessage::Ask => {
                let request = self.shared.next_request();
                self.notices.asked.insert(request, (tab, origin.clone()));
                self.emit(EngineMsg::PermissionRequest { id: tab, request, origin, kind: pages::PERMISSION.into() });
            },
            PageMessage::Close(id) => close(owner(id)),
            PageMessage::Show(notice) => {
                let once = self.notices.once.contains(&(tab, origin.clone()));
                if self.private || !(once || self.notices.decisions.get(&origin) == Some(&true)) {
                    self.report_notice(tab, notice.id, Event::Failed);
                    return;
                }
                self.show_notice(tab, origin, notice);
            },
        }
    }

    /// Réponse du shell à une demande ; vrai si elle venait d'ici.
    pub(super) fn answer_notice(&mut self, request: u64, allow: bool) -> bool {
        let Some((tab, origin)) = self.notices.asked.remove(&request) else { return false };
        // Un refus mémorisé arrive juste après, avec les décisions du shell :
        // une question fermée sans réponse pourra être reposée.
        let permission = if allow { Permission::Granted } else { Permission::Default };
        if allow {
            self.notices.once.insert((tab, origin));
        }
        if let Some(page) = self.pages.get(&tab) {
            let _ = page.view.evaluate_script(&pages::permission_script(permission));
        }
        true
    }

    /// L'onglet a changé de page : « cette fois » ne vaut plus pour un autre site.
    pub(super) fn notice_page_changed(&mut self, tab: TabId, address: &str) {
        let site = origin(address);
        self.notices.once.retain(|(id, origin)| *id != tab || Some(origin) == site.as_ref());
    }

    pub(super) fn report_notice(&self, tab: TabId, id: u64, event: Event) {
        if let Some(page) = self.pages.get(&tab) {
            let _ = page.view.evaluate_script(&pages::event_script(id, event));
        }
    }

    fn show_notice(&self, tab: TabId, origin: String, notice: Notice) {
        let key = self.shared.key;
        let Some(center) = center() else {
            self.report_notice(tab, notice.id, Event::Failed);
            return;
        };
        log::info!("notification demandée à macOS pour un site");
        // macOS pose sa propre question la première fois, puis répond aussitôt.
        let answered = RcBlock::new(move |granted: Bool, error: *mut NSError| {
            // SAFETY: erreur nulle ou vivante pendant le rappel.
            let error = unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string());
            let (origin, notice, granted) = (origin.clone(), notice.clone(), granted.as_bool());
            later(key, move |state| {
                log::info!("notifications : macOS {}", if granted { "autorise TitanFox" } else { "refuse" });
                if granted {
                    deliver(key, tab, &origin, &notice);
                } else {
                    log::warn!("notifications refusées par macOS : {}", error.unwrap_or_default());
                    state.report_notice(tab, notice.id, Event::Failed);
                    state.tell_refusal(tab, origin);
                }
            });
        });
        center.requestAuthorizationWithOptions_completionHandler(UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound, &answered);
    }

    /// Le site est autorisé, mais pas TitanFox : dit une fois par lancement.
    fn tell_refusal(&mut self, tab: TabId, origin: String) {
        if std::mem::replace(&mut self.notices.refusal_told, true) {
            return;
        }
        let request = self.shared.next_request();
        self.emit(EngineMsg::PermissionRequest { id: tab, request, origin, kind: "system_notifications".into() });
    }
}

/// Centre de notifications ; `None` hors d'une application (il s'arrêterait
/// sur une erreur). TitanFox en devient le délégué au premier usage.
fn center() -> Option<Retained<UNUserNotificationCenter>> {
    NSBundle::mainBundle().bundleIdentifier()?;
    let center = UNUserNotificationCenter::currentNotificationCenter();
    static DELEGATE: std::sync::OnceLock<Retained<Delegate>> = std::sync::OnceLock::new();
    let delegate = DELEGATE.get_or_init(|| {
        // SAFETY: initialiseur de NSObject.
        unsafe { msg_send![Delegate::alloc(), init] }
    });
    if center.delegate().is_none() {
        center.setDelegate(Some(ProtocolObject::from_ref(&**delegate)));
    }
    Some(center)
}

fn deliver(key: u64, tab: TabId, origin: &str, notice: &Notice) {
    let Some(center) = center() else { return };
    let id = notice.id;
    let name = identifier(origin, (key, tab, id), &notice.tag);
    let replaced = live(|live| {
        if live.len() >= MAX_LIVE {
            live.clear();
        }
        live.insert(name.clone(), (key, tab, id))
    });
    if let Some((key, tab, old)) = replaced.filter(|owner| *owner != (key, tab, id)) {
        later(key, move |state| state.report_notice(tab, old, Event::Closed));
    }
    let text = NSString::from_str;
    let content = UNMutableNotificationContent::new();
    content.setTitle(&text(&notice.title));
    // Le site, que la page ne choisit pas.
    content.setSubtitle(&text(origin.split_once("://").map_or(origin, |(_, host)| host)));
    content.setBody(&text(&notice.body));
    content.setThreadIdentifier(&text(origin));
    if !notice.silent && (replaced.is_none() || notice.renotify) {
        content.setSound(Some(&UNNotificationSound::defaultSound()));
    }
    let request = UNNotificationRequest::requestWithIdentifier_content_trigger(&text(&name), &content, None);
    let added = RcBlock::new(move |error: *mut NSError| {
        // SAFETY: erreur nulle ou vivante pendant le rappel.
        let error = unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string());
        if let Some(error) = &error {
            log::warn!("notification : {error}");
        }
        let event = if error.is_some() { Event::Failed } else { Event::Shown };
        later(key, move |state| state.report_notice(tab, id, event));
    });
    center.addNotificationRequest_withCompletionHandler(&request, Some(&added));
}

/// La page retire sa notification.
fn close(owner: Owner) {
    let Some(name) = live(|live| live.iter().find(|(_, other)| **other == owner).map(|(name, _)| name.clone())) else { return };
    live(|live| live.remove(&name));
    if let Some(center) = center() {
        center.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&[NSString::from_str(&name)]));
    }
}

/// Une notification a été touchée : la page le sait, et l'onglet revient.
fn clicked(name: &str) {
    if let Some((key, tab, id)) = live(|live| live.remove(name)) {
        later(key, move |state| {
            state.report_notice(tab, id, Event::Clicked);
            state.emit(EngineMsg::NotificationClicked { id: tab });
        });
    }
}

define_class!(
    // SAFETY: NSObject n'impose rien à ses sous-classes ; pas de `Drop`, pas d'état.
    #[unsafe(super(NSObject))]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        // Sans cette réponse, rien ne s'affiche tant que TitanFox est devant.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            handler: &DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            handler.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn received(&self, _center: &UNUserNotificationCenter, response: &UNNotificationResponse, handler: &DynBlock<dyn Fn()>) {
            clicked(&response.notification().request().identifier().to_string());
            handler.call(());
        }
    }
);

// SAFETY: sans état ; macOS l'appelle depuis le fil de son choix.
unsafe impl Send for Delegate {}
// SAFETY: idem.
unsafe impl Sync for Delegate {}

/// L'onglet est fermé : ses notifications ne mènent plus nulle part.
pub(super) fn forget(shared: &Shared, tab: TabId) {
    let key = shared.key;
    let names: Vec<String> =
        live(|live| live.iter().filter(|(_, owner)| (owner.0, owner.1) == (key, tab)).map(|(name, _)| name.clone()).collect());
    if names.is_empty() {
        return;
    }
    live(|live| live.retain(|name, _| !names.contains(name)));
    if let Some(center) = center() {
        let names: Vec<_> = names.iter().map(|name| NSString::from_str(name)).collect();
        center.removeDeliveredNotificationsWithIdentifiers(&NSArray::from_retained_slice(&names));
    }
}

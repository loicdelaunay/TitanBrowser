//! Position donnée aux pages (`navigator.geolocation`) par le service de
//! localisation de macOS : WebKit ne le fait pas pour une application avant
//! macOS 27. Le script des pages est `titanfox_pages::geolocation`.
//!
//! Le site est celui que donne WebKit avec le message ; le shell pose la
//! question (autorisation `geolocation`), puis macOS la sienne pour TitanFox.

use std::cell::RefCell;
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadMarker, MainThreadOnly, define_class, msg_send};
use objc2_core_location::{
    CLAuthorizationStatus, CLLocation, CLLocationManager, CLLocationManagerDelegate, kCLLocationAccuracyBest,
    kCLLocationAccuracyHundredMeters,
};
use objc2_foundation::{NSArray, NSError};
use titanfox_ipc::{EngineMsg, TabId};
use titanfox_pages::geolocation::{self as pages, Coordinates, PageMessage};

use super::{State, later};

/// Demande d'une page : numéro qu'elle a donné, et ce qu'elle veut.
#[derive(Clone, Copy)]
struct Wish {
    id: u64,
    watch: bool,
    precise: bool,
}

/// Demandes qui attendent la réponse de l'utilisateur.
#[derive(Default)]
pub(super) struct Positions {
    asked: HashMap<u64, (TabId, String, Wish)>,
}

/// Le service de macOS, partagé par toutes les fenêtres, et les pages servies.
#[derive(Default)]
struct Service {
    manager: Option<Retained<CLLocationManager>>,
    delegate: Option<Retained<Delegate>>,
    /// Par moteur et onglet ; l'origine pour laquelle l'accord a été donné.
    wishes: Vec<(u64, TabId, String, Wish)>,
}

thread_local! {
    static SERVICE: RefCell<Service> = RefCell::default();
}

/// Message d'une page ; vrai s'il concernait la position.
pub(super) fn on_message(key: u64, tab: TabId, address: &str, body: &str) -> bool {
    let Some(message) = body.strip_prefix(pages::MESSAGE_PREFIX) else { return false };
    if let (Some(message), Some(origin)) = (pages::parse(message), super::notices::origin(address)) {
        later(key, move |state| state.on_position(tab, origin, message));
    }
    true
}

impl State {
    fn on_position(&mut self, tab: TabId, origin: String, message: PageMessage) {
        match message {
            PageMessage::Ask { id, watch, precise } => {
                let request = self.shared.next_request();
                self.positions.asked.insert(request, (tab, origin.clone(), Wish { id, watch, precise }));
                self.emit(EngineMsg::PermissionRequest { id: tab, request, origin, kind: pages::PERMISSION.into() });
            },
            PageMessage::Stop { id } => {
                self.positions.asked.retain(|_, (owner, _, wish)| *owner != tab || wish.id != id);
                let key = self.shared.key;
                drop_wishes(|(k, owner, _, wish)| (*k, *owner, wish.id) == (key, tab, id));
            },
        }
    }

    /// Réponse du shell à une demande ; vrai si elle venait d'ici.
    pub(super) fn answer_position(&mut self, request: u64, allow: bool) -> bool {
        let Some((tab, origin, wish)) = self.positions.asked.remove(&request) else { return false };
        if allow {
            start(self.shared.key, tab, origin, wish);
        } else {
            self.position_failed(tab, &[wish.id], pages::DENIED);
        }
        true
    }

    /// L'onglet affiche une autre page : la précédente n'écoute plus.
    pub(super) fn forget_positions(&mut self, tab: TabId) {
        self.positions.asked.retain(|_, (owner, ..)| *owner != tab);
        let key = self.shared.key;
        drop_wishes(|(k, owner, ..)| (*k, *owner) == (key, tab));
    }

    fn position_failed(&self, tab: TabId, ids: &[u64], code: u8) {
        if let Some(page) = self.pages.get(&tab) {
            let _ = page.view.evaluate_script(&pages::error_script(ids, code));
        }
    }
}

fn start(key: u64, tab: TabId, origin: String, wish: Wish) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    SERVICE.with_borrow_mut(|service| {
        service.wishes.push((key, tab, origin, wish));
        let manager = service.manager.get_or_insert_with(|| {
            // SAFETY: création et réglage sur le fil principal, qui a une boucle.
            unsafe {
                let manager = CLLocationManager::new();
                let delegate: Retained<Delegate> = msg_send![Delegate::alloc(mtm), init];
                manager.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
                service.delegate = Some(delegate);
                manager
            }
        });
        let precise = service.wishes.iter().any(|(.., wish)| wish.precise);
        // SAFETY: gestionnaire vivant, constantes de CoreLocation. Un nouvel
        // appel à `start…` fait donner de nouveau la dernière position.
        unsafe {
            manager.setDesiredAccuracy(if precise { kCLLocationAccuracyBest } else { kCLLocationAccuracyHundredMeters });
            if manager.authorizationStatus() == CLAuthorizationStatus::NotDetermined {
                manager.requestWhenInUseAuthorization();
            }
            manager.stopUpdatingLocation();
            manager.startUpdatingLocation();
        }
    });
}

fn drop_wishes(gone: impl Fn(&(u64, TabId, String, Wish)) -> bool) {
    SERVICE.with_borrow_mut(|service| {
        service.wishes.retain(|wish| !gone(wish));
        if let Some(manager) = service.manager.as_ref().filter(|_| service.wishes.is_empty()) {
            // SAFETY: gestionnaire vivant, sur le fil principal.
            unsafe { manager.stopUpdatingLocation() };
        }
    });
}

/// Pages à prévenir, regroupées par onglet : moteur, onglet, origine, numéros.
fn served() -> Vec<(u64, TabId, String, Vec<u64>)> {
    SERVICE.with_borrow(|service| {
        let mut all: Vec<(u64, TabId, String, Vec<u64>)> = Vec::new();
        for (key, tab, origin, wish) in &service.wishes {
            match all.iter_mut().find(|(k, t, o, _)| (*k, *t, &*o) == (*key, *tab, origin)) {
                Some((.., ids)) => ids.push(wish.id),
                None => all.push((*key, *tab, origin.clone(), vec![wish.id])),
            }
        }
        all
    })
}

fn found(place: Coordinates, time: f64) {
    let served = served();
    drop_wishes(|(.., wish)| !wish.watch);
    for (key, tab, origin, ids) in served {
        later(key, move |state| {
            let Some(page) = state.pages.get(&tab) else { return };
            // La page a pu changer entre-temps : jamais la position à un autre site.
            if super::notices::origin(&super::page_url(&wry::WebViewExtMacOS::webview(&page.view))) == Some(origin) {
                let _ = page.view.evaluate_script(&pages::position_script(&ids, time, &place));
            }
        });
    }
}

fn failed(denied: bool) {
    let served = served();
    drop_wishes(|(.., wish)| denied || !wish.watch);
    for (key, tab, origin, ids) in served {
        later(key, move |state| {
            state.position_failed(tab, &ids, if denied { pages::DENIED } else { pages::UNAVAILABLE });
            if denied {
                let request = state.shared.next_request();
                state.emit(EngineMsg::PermissionRequest { id: tab, request, origin, kind: "system_geolocation".into() });
            }
        });
    }
}

define_class!(
    // SAFETY: NSObject n'impose rien à ses sous-classes ; pas de `Drop`, pas d'état.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl CLLocationManagerDelegate for Delegate {
        #[unsafe(method(locationManager:didUpdateLocations:))]
        fn updated(&self, _manager: &CLLocationManager, places: &NSArray<CLLocation>) {
            let Some(place) = places.lastObject() else { return };
            let known = |value: f64| (value >= 0.).then_some(value);
            // SAFETY: lecture d'une position donnée par macOS.
            unsafe {
                let point = place.coordinate();
                let vertical = known(place.verticalAccuracy());
                found(
                    Coordinates {
                        latitude: point.latitude,
                        longitude: point.longitude,
                        accuracy: place.horizontalAccuracy().max(0.),
                        altitude: vertical.map(|_| place.altitude()),
                        altitude_accuracy: vertical,
                        heading: known(place.course()),
                        speed: known(place.speed()),
                    },
                    place.timestamp().timeIntervalSince1970() * 1000.,
                );
            }
        }

        #[unsafe(method(locationManager:didFailWithError:))]
        fn failed(&self, _manager: &CLLocationManager, error: &NSError) {
            // 1 : refusée à TitanFox. 0 : pas encore connue, macOS continue.
            match error.code() {
                1 => failed(true),
                0 => {},
                _ => failed(false),
            }
        }

        #[unsafe(method(locationManagerDidChangeAuthorization:))]
        fn authorized(&self, manager: &CLLocationManager) {
            // SAFETY: gestionnaire vivant, sur le fil principal.
            let status = unsafe { manager.authorizationStatus() };
            if status == CLAuthorizationStatus::Denied || status == CLAuthorizationStatus::Restricted {
                failed(true);
            }
        }
    }
);

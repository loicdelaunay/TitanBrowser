//! Pages par le relais local de TitanFox (DNS chiffré, proxy choisi), à partir
//! de macOS 14. Les fonctions de `Network.framework` sont cherchées à
//! l'exécution : elles manquent aux versions plus anciennes.

use std::cell::Cell;
use std::ffi::{CStr, CString, c_char, c_void};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject};
use objc2::{msg_send, sel};
use objc2_foundation::NSArray;
use objc2_web_kit::{WKWebView, WKWebsiteDataStore};

type CreateHost = unsafe extern "C" fn(*const c_char, *const c_char) -> *mut AnyObject;
type CreateProxy = unsafe extern "C" fn(*mut AnyObject, *mut AnyObject) -> *mut AnyObject;

thread_local! {
    /// Port déjà donné au stockage commun : le redonner couperait ses connexions.
    static COMMON: Cell<Option<u16>> = const { Cell::new(None) };
}

fn symbol(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: bibliothèque du système, jamais refermée.
    unsafe {
        let library = libc::dlopen(c"/System/Library/Frameworks/Network.framework/Network".as_ptr(), libc::RTLD_LAZY);
        let found = if library.is_null() { std::ptr::null_mut() } else { libc::dlsym(library, name.as_ptr()) };
        (!found.is_null()).then_some(found)
    }
}

fn configuration(port: u16) -> Option<Retained<AnyObject>> {
    let (host, port) = (c"127.0.0.1", CString::new(port.to_string()).ok()?);
    // SAFETY: signatures de <Network/endpoint.h> et <Network/proxy_config.h> ;
    // les deux fonctions rendent un objet que l'appelant doit relâcher.
    unsafe {
        let create_host: CreateHost = std::mem::transmute(symbol(c"nw_endpoint_create_host")?);
        let create_proxy: CreateProxy = std::mem::transmute(symbol(c"nw_proxy_config_create_http_connect")?);
        let endpoint = Retained::from_raw(create_host(host.as_ptr(), port.as_ptr()))?;
        Retained::from_raw(create_proxy(Retained::as_ptr(&endpoint).cast_mut(), std::ptr::null_mut()))
    }
}

/// À faire avant le premier chargement de la page. Faux : macOS trop ancien.
pub(super) fn attach(webview: &WKWebView, port: Option<u16>) -> bool {
    // SAFETY: WKWebView vivante, sur le fil principal.
    let store: Retained<WKWebsiteDataStore> = unsafe { webview.configuration().websiteDataStore() };
    // SAFETY: tout objet répond à `respondsToSelector:`.
    let known: bool = unsafe { msg_send![&*store, respondsToSelector: sel!(setProxyConfigurations:)] };
    if !known {
        return port.is_none();
    }
    // SAFETY: lecture d'une propriété.
    let common = unsafe { store.isPersistent() };
    if common && COMMON.replace(port) == port {
        return true;
    }
    let list: Retained<NSArray<NSObject>> = match port {
        None => NSArray::new(),
        Some(port) => {
            let Some(configuration) = configuration(port) else { return false };
            // SAFETY: les objets de Network.framework sont des NSObject.
            NSArray::from_retained_slice(&[unsafe { Retained::cast_unchecked::<NSObject>(configuration) }])
        },
    };
    // SAFETY: propriété `proxyConfigurations`, vérifiée plus haut.
    unsafe {
        let () = msg_send![&*store, setProxyConfigurations: &*list];
    }
    true
}

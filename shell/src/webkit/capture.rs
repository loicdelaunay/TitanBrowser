//! Captures des pages (carte au survol des onglets, outils de TitanFox),
//! mémoire et processeur des pages, son, apparence et cache de WebKit.
//!
//! Deux propriétés privées de WKWebView servent ici, vérifiées avant chaque
//! appel (sans elles, la fonction ne rapporte rien) : `_webProcessIdentifier`
//! (processus de la page, pour la carte au survol) et `_isPlayingAudio` /
//! `_setPageMuted:` (son de l'onglet), celles dont Safari se sert ; WebKit
//! n'a pas d'équivalent public.

use std::collections::{HashMap, HashSet};
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::time::Instant;

use base64::Engine as _;
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObjectProtocol};
use objc2::{MainThreadMarker, msg_send, sel};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSBitmapImageFileType,
    NSBitmapImageRep, NSImage, NSImageCompressionFactor,
};
use objc2_foundation::{NSArray, NSData, NSDate, NSDictionary, NSError, NSHTTPCookie, NSNumber, NSPoint, NSRect, NSSet, NSSize, NSString};
use objc2_web_kit::{
    WKSnapshotConfiguration, WKWebView, WKWebsiteDataRecord, WKWebsiteDataStore, WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache,
};
use titanfox_ipc::{Cookie, EngineMsg, TabId, TabStat};
use wry::WryWebView;

use super::Emit;

/// Largeur de l'aperçu de la carte au survol, en pixels (comme WebView2).
const PREVIEW_WIDTH: f64 = 360.0;

/// Aperçu de la page pour la carte au survol des onglets : 360 px de large,
/// le haut de la page au format 16:10, JPEG (qualité 72) en base64.
pub(super) fn tab_preview(webview: &WKWebView, id: TabId, emit: Emit) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let bounds = webview.bounds();
    if bounds.size.width < 1.0 || bounds.size.height < 1.0 {
        return;
    }
    let scale = webview.window().map_or(2.0, |window| window.backingScaleFactor()).max(1.0);
    let height = bounds.size.height.min(bounds.size.width * 10.0 / 16.0);
    // Le haut de la page, quel que soit le sens des coordonnées de la vue.
    let y = if webview.isFlipped() { 0.0 } else { bounds.size.height - height };
    let done = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
        // SAFETY: image passée par WebKit, vivante pendant le rappel.
        let Some(image) = (unsafe { image.as_ref() }) else { return };
        if let Some(jpeg) = encode(image, NSBitmapImageFileType::JPEG, Some(0.72)) {
            emit(EngineMsg::TabPreview { id, jpeg: base64::engine::general_purpose::STANDARD.encode(jpeg) });
        }
    });
    // SAFETY: objets WebKit sur le fil principal.
    unsafe {
        let configuration = WKSnapshotConfiguration::new(mtm);
        configuration.setRect(NSRect::new(NSPoint::new(0.0, y), NSSize::new(bounds.size.width, height)));
        // Largeur en points : `PREVIEW_WIDTH` pixels sur l'écran de la fenêtre.
        configuration.setSnapshotWidth(Some(&NSNumber::numberWithDouble(PREVIEW_WIDTH / scale)));
        webview.takeSnapshotWithConfiguration_completionHandler(Some(&configuration), &done);
    }
}

/// Cookies que la page enverrait au site `origin`, dans son propre magasin
/// (celui d'une fenêtre privée ne contient que les siens).
pub(super) fn read_cookies(webview: &WKWebView, origin: &str, request: u64, emit: Emit) {
    site_cookies(webview, origin, move |cookies| emit(EngineMsg::Cookies { request, result: Ok(cookies) }));
}

/// Remet à `done` les cookies que recevrait l'hôte de l'adresse `origin`.
pub(super) fn site_cookies(webview: &WKWebView, origin: &str, done: impl Fn(Vec<Cookie>) + 'static) {
    let host = origin.split("://").nth(1).unwrap_or_default().split(['/', ':']).next().unwrap_or_default().to_ascii_lowercase();
    let handler = RcBlock::new(move |list: NonNull<NSArray<NSHTTPCookie>>| {
        // SAFETY: liste passée par WebKit, vivante pendant le rappel.
        let cookies = unsafe { list.as_ref() }
            .iter()
            .filter(|cookie| {
                let domain = cookie.domain().to_string().to_ascii_lowercase();
                match domain.strip_prefix('.') {
                    Some(base) => host == base || host.ends_with(&domain),
                    None => host == domain,
                }
            })
            .map(|cookie| Cookie {
                name: cookie.name().to_string(),
                value: cookie.value().to_string().into(),
                domain: cookie.domain().to_string(),
                path: cookie.path().to_string(),
                secure: cookie.isSecure(),
                http_only: cookie.isHTTPOnly(),
                expires: cookie.expiresDate().map(|date| date.timeIntervalSince1970() as i64),
            })
            .collect();
        done(cookies);
    });
    // SAFETY: objets WebKit sur le fil principal.
    unsafe { webview.configuration().websiteDataStore().httpCookieStore().getAllCookies(&handler) };
}

/// Capture de la partie visible de la page, en PNG (base64).
pub(super) fn screenshot(webview: &WKWebView, request: u64, emit: Emit) {
    let done = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
        // SAFETY: objets passés par WebKit, vivants pendant le rappel.
        let result = match unsafe { image.as_ref() }.and_then(|image| encode(image, NSBitmapImageFileType::PNG, None)) {
            Some(png) => Ok(base64::engine::general_purpose::STANDARD.encode(png)),
            None => Err(unsafe { error.as_ref() }
                .map(|error| error.localizedDescription().to_string())
                .unwrap_or_else(|| "capture impossible".into())),
        };
        emit(EngineMsg::ScreenshotResult { request, result });
    });
    // SAFETY: WKWebView vivante, sur le fil principal.
    unsafe { webview.takeSnapshotWithConfiguration_completionHandler(None, &done) };
}

/// Page complète (ressources comprises) dans un fichier `.webarchive`.
pub(super) fn save_archive(webview: &WKWebView, request: u64, path: String, emit: Emit) {
    let done = RcBlock::new(move |data: *mut NSData, error: *mut NSError| {
        // SAFETY: objets passés par WebKit, vivants pendant le rappel.
        let result = match unsafe { data.as_ref() } {
            Some(data) => std::fs::write(&path, data.to_vec()).map(|()| "null".to_owned()).map_err(|error| error.to_string()),
            None => Err(unsafe { error.as_ref() }
                .map(|error| error.localizedDescription().to_string())
                .unwrap_or_else(|| "la page n'a pas donné son contenu".into())),
        };
        emit(EngineMsg::EvalResult { request, result });
    });
    // SAFETY: WKWebView vivante, sur le fil principal.
    unsafe { webview.createWebArchiveDataWithCompletionHandler(&done) };
}

/// Image AppKit → fichier PNG ou JPEG (`quality` : 0 à 1).
fn encode(image: &NSImage, kind: NSBitmapImageFileType, quality: Option<f64>) -> Option<Vec<u8>> {
    let tiff = image.TIFFRepresentation()?;
    let bitmap = NSBitmapImageRep::imageRepWithData(&tiff)?;
    let properties = match quality {
        Some(quality) => {
            let value = NSNumber::numberWithDouble(quality);
            let value: &AnyObject = &value;
            // SAFETY: clé constante d'AppKit.
            NSDictionary::from_slices(&[unsafe { NSImageCompressionFactor }], &[value])
        },
        None => NSDictionary::new(),
    };
    // SAFETY: propriétés du type attendu par AppKit.
    let data = unsafe { bitmap.representationUsingType_properties(kind, &properties) }?;
    Some(data.to_vec())
}

/// Thème annoncé à la page (`prefers-color-scheme`) : apparence de sa vue.
pub(super) fn set_appearance(webview: &WKWebView, dark: bool) {
    // SAFETY: noms constants d'AppKit.
    let name = unsafe { if dark { NSAppearanceNameDarkAqua } else { NSAppearanceNameAqua } };
    webview.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
}

/// Coupe ou rétablit le son de la page ; `false` si WebKit n'en a pas le moyen.
pub(super) fn set_muted(webview: &WKWebView, muted: bool) -> bool {
    if !webview.respondsToSelector(sel!(_setPageMuted:)) {
        return false;
    }
    // `_WKMediaAudioMuted` : son des médias de la page (pas la caméra).
    let state: usize = if muted { 1 } else { 0 };
    // SAFETY: méthode privée de WKWebView, présente (vérifié juste au-dessus).
    unsafe {
        let () = msg_send![webview, _setPageMuted: state];
    }
    true
}

/// La page joue-t-elle du son ? `None` : WebKit ne le dit pas.
pub(super) fn playing_audio(webview: &WKWebView) -> Option<bool> {
    // SAFETY: propriété privée de WKWebView, présente (vérifié avant l'appel).
    webview.respondsToSelector(sel!(_isPlayingAudio)).then(|| unsafe { msg_send![webview, _isPlayingAudio] })
}

/// Ouvre l'inspecteur web de WebKit (celui de Safari) pour la page ; `false`
/// s'il n'est pas disponible. Méthodes privées (celles qu'utilise wry),
/// vérifiées avant l'appel plutôt que de risquer un arrêt du navigateur.
pub(super) fn open_inspector(webview: &WKWebView) -> bool {
    if !webview.respondsToSelector(sel!(_inspector)) {
        return false;
    }
    // SAFETY: méthode privée de WKWebView, présente (vérifié juste au-dessus).
    let inspector: Option<Retained<AnyObject>> = unsafe { msg_send![webview, _inspector] };
    let Some(inspector) = inspector else { return false };
    // SAFETY: tout objet Objective-C répond à `respondsToSelector:`.
    let can_show: bool = unsafe { msg_send![&*inspector, respondsToSelector: sel!(show)] };
    if can_show {
        // SAFETY: méthode de `_WKInspector`, présente (vérifié juste au-dessus).
        unsafe {
            let () = msg_send![&*inspector, show];
        }
    }
    can_show
}

/// Ferme le plein écran des vidéos et l'image dans l'image (macOS 12).
pub(super) fn close_media_presentations(webview: &WKWebView) {
    if webview.respondsToSelector(sel!(closeAllMediaPresentationsWithCompletionHandler:)) {
        // SAFETY: méthode publique, présente (vérifié juste au-dessus).
        unsafe { webview.closeAllMediaPresentationsWithCompletionHandler(None) };
    }
}

/// Vide le cache HTTP (disque et mémoire) de WebKit : celui du profil et
/// ceux des pages (fenêtre privée).
pub(super) fn clear_cache(webviews: &[Retained<WryWebView>]) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    // SAFETY: objets WebKit sur le fil principal ; constantes de WebKit.
    unsafe {
        let mut stores = vec![super::profile_store(mtm)];
        for webview in webviews {
            let store = webview.configuration().websiteDataStore();
            if !stores.iter().any(|known| Retained::as_ptr(known) == Retained::as_ptr(&store)) {
                stores.push(store);
            }
        }
        let types: Retained<NSSet<NSString>> =
            NSSet::from_slice(&[WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache]);
        let since = NSDate::distantPast();
        let done = RcBlock::new(|| {});
        for store in stores {
            store.removeDataOfTypes_modifiedSince_completionHandler(&types, &since, &done);
        }
    }
}

/// Vide le cache du profil de la page, puis la recharge depuis le réseau.
pub(super) fn clear_cache_then_reload(webview: &Retained<WryWebView>) {
    let page = webview.clone();
    // SAFETY: objets WebKit sur le fil principal, où WebKit rappelle.
    unsafe {
        let types: Retained<NSSet<NSString>> = NSSet::from_slice(&[WKWebsiteDataTypeDiskCache, WKWebsiteDataTypeMemoryCache]);
        let done = RcBlock::new(move || drop(page.reloadFromOrigin()));
        webview.configuration().websiteDataStore().removeDataOfTypes_modifiedSince_completionHandler(&types, &NSDate::distantPast(), &done);
    }
}

/// Efface cookies, cache et données du site `origin`, puis recharge la page.
/// WebKit range les données par domaine (« exemple.fr » pour « www.exemple.fr »).
pub(super) fn clear_site_data(webview: &Retained<WryWebView>, origin: &str) {
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(host) = url::Url::parse(origin).ok().and_then(|url| url.host_str().map(str::to_owned)) else { return };
    let page = webview.clone();
    // SAFETY: objets WebKit sur le fil principal, où WebKit rappelle.
    unsafe {
        let store = webview.configuration().websiteDataStore();
        let types = WKWebsiteDataStore::allWebsiteDataTypes(mtm);
        let (owner, kinds) = (store.clone(), types.clone());
        let found = RcBlock::new(move |records: NonNull<NSArray<WKWebsiteDataRecord>>| {
            let records: Vec<_> = records
                .as_ref()
                .iter()
                .filter(|record| {
                    let domain = record.displayName().to_string();
                    host == domain || host.strip_suffix(&domain).is_some_and(|start| start.ends_with('.'))
                })
                .collect();
            let page = page.clone();
            let done = RcBlock::new(move || drop(page.reloadFromOrigin()));
            owner.removeDataOfTypes_forDataRecords_completionHandler(&kinds, &NSArray::from_retained_slice(&records), &done);
        });
        store.fetchDataRecordsOfTypes_completionHandler(&types, &found);
    }
}

// --- Mémoire et processeur ---------------------------------------------------------

/// Processus de la page (WebKit les fait tourner à part) ; `None` si WebKit
/// ne le dit pas ou s'il n'est pas encore lancé.
pub(super) fn web_process(webview: &WKWebView) -> Option<i32> {
    if !webview.respondsToSelector(sel!(_webProcessIdentifier)) {
        return None;
    }
    // SAFETY: propriété privée de WKWebView (`pid_t`), présente (vérifié juste au-dessus).
    let pid: i32 = unsafe { msg_send![webview, _webProcessIdentifier] };
    (pid > 0).then_some(pid)
}

/// Rapport entre les unités de temps du noyau et les nanosecondes (1 sur
/// Intel, autre chose sur Apple Silicon).
#[allow(deprecated)]
fn timebase() -> (u128, u128) {
    static TIMEBASE: OnceLock<(u128, u128)> = OnceLock::new();
    *TIMEBASE.get_or_init(|| {
        let mut info = libc::mach_timebase_info { numer: 1, denom: 1 };
        // SAFETY: structure de la taille attendue.
        let ok = unsafe { libc::mach_timebase_info(&mut info) } == 0;
        if ok && info.denom > 0 { (u128::from(info.numer), u128::from(info.denom)) } else { (1, 1) }
    })
}

/// Mémoire (Kio, empreinte physique comme dans le Moniteur d'activité) et
/// temps processeur (ns) d'un processus.
fn usage(pid: i32) -> Option<(u64, u64)> {
    // SAFETY: structure zéro-initialisable, remplie par le noyau.
    let mut info: libc::rusage_info_v2 = unsafe { std::mem::zeroed() };
    // SAFETY: tampon de la taille de la version demandée.
    let status = unsafe {
        libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V2, (&mut info as *mut libc::rusage_info_v2).cast())
    };
    if status != 0 {
        return None;
    }
    let (numer, denom) = timebase();
    let ticks = u128::from(info.ri_user_time) + u128::from(info.ri_system_time);
    Some((info.ri_phys_footprint / 1024, (ticks * numer / denom) as u64))
}

/// Mémoire et part du processeur des pages, rapportées à leurs onglets ; un
/// onglet sans processus connu n'a pas de mesure.
pub(super) fn tab_stats(
    pages: &[(TabId, Retained<WryWebView>)],
    samples: &mut HashMap<i32, (u64, Instant)>,
) -> Vec<TabStat> {
    let mut processes: HashMap<i32, Vec<TabId>> = HashMap::new();
    for (id, webview) in pages {
        if let Some(pid) = web_process(webview) {
            processes.entry(pid).or_default().push(*id);
        }
    }
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
    let now = Instant::now();
    let mut stats = Vec::new();
    for (pid, tabs) in &processes {
        let Some((memory_kb, cpu_ns)) = usage(*pid) else { continue };
        let cpu_percent = match samples.get(pid) {
            Some(&(previous, at)) if cpu_ns >= previous => {
                let elapsed = now.duration_since(at).as_secs_f64();
                if elapsed > 0.05 { ((cpu_ns - previous) as f64 / 1e9 / elapsed / cores * 100.0) as f32 } else { 0.0 }
            },
            _ => 0.0,
        };
        samples.insert(*pid, (cpu_ns, now));
        for &id in tabs {
            stats.push(TabStat {
                id,
                memory_kb,
                cpu_percent: cpu_percent.clamp(0.0, 100.0),
                shared_with: tabs.len() as u32 - 1,
            });
        }
    }
    // Processus disparus : leurs mesures ne servent plus.
    let alive: HashSet<i32> = processes.keys().copied().collect();
    samples.retain(|pid, _| alive.contains(pid));
    stats
}

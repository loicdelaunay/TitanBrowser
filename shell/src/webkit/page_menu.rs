//! Entrées de TitanFox dans le menu contextuel des pages, qui est celui de
//! WebKit : « Lire plus tard », « Enregistrer la page », « Capturer la page ».
//!
//! AppKit prévient la vue juste avant d'ouvrir son menu
//! (`willOpenMenu:withEvent:`) : c'est le moyen prévu pour le compléter. La
//! vue est celle de wry, qui ne s'en occupe pas : la méthode est ajoutée à sa
//! classe au premier onglet.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, Imp, NSObject, NSObjectProtocol, Sel};
use objc2::{ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSImage, NSMenu, NSMenuItem};
use objc2_foundation::NSString;
use objc2_web_kit::WKWebView;
use titanfox_ipc::{EngineMsg, PageCommand, TabId};

use super::Shared;

/// Libellé, symbole de macOS et action, dans l'ordre des étiquettes du menu.
const CAPTURES: [(&str, &str, PageCommand); 3] = [
    ("Toute la page", "doc.text", PageCommand::CaptureFull),
    ("La page visible", "macwindow", PageCommand::CaptureVisible),
    ("Un élément…", "viewfinder", PageCommand::CaptureElement),
];

/// Étiquettes des autres entrées.
const READ_LATER: isize = 100;
const SAVE_PAGE: isize = 101;

/// Lien sous la souris au dernier clic droit : le menu de WebKit ne donne pas
/// son adresse, le script de la page l'annonce juste avant qu'il s'ouvre.
#[derive(serde::Deserialize)]
pub(super) struct MenuLink {
    url: String,
    title: String,
}

/// Message du script de la page : le lien visé, ou rien.
pub(super) fn on_message(shared: &Shared, id: TabId, body: &str) -> bool {
    let Some(link) = body.strip_prefix("__tf_menu:") else { return false };
    let link = serde_json::from_str::<MenuLink>(link).ok().filter(|link| link.url.starts_with("https://") || link.url.starts_with("http://"));
    *shared.menu_link.borrow_mut() = link.map(|link| (id, link));
    true
}

pub(super) struct TargetIvars {
    shared: Weak<Shared>,
    id: TabId,
}

define_class!(
    // SAFETY: NSObject n'impose rien à ses sous-classes ; pas de `Drop`.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = TargetIvars]
    pub(super) struct Target;

    unsafe impl NSObjectProtocol for Target {}

    impl Target {
        #[unsafe(method(titanfoxPageCommand:))]
        fn chosen(&self, item: &NSMenuItem) {
            let TargetIvars { shared, id } = self.ivars();
            let Some(shared) = shared.upgrade() else { return };
            let command = match item.tag() {
                READ_LATER => {
                    let link = shared.menu_link.take().filter(|(page, _)| page == id).map(|(_, link)| link);
                    let title = link.as_ref().map(|link| link.title.clone()).unwrap_or_default();
                    PageCommand::ReadLater { link: link.map(|link| link.url), title }
                },
                SAVE_PAGE => PageCommand::SavePage,
                tag => match CAPTURES.get(tag as usize) {
                    Some((_, _, command)) => command.clone(),
                    None => return,
                },
            };
            shared.emit(EngineMsg::PageCommand { id: *id, command });
        }
    }
);

thread_local! {
    /// Cible des entrées de chaque page, par adresse de sa vue. Un menu ne
    /// retient pas sa cible.
    static TARGETS: RefCell<HashMap<usize, Retained<Target>>> = RefCell::default();
}

fn address(view: &AnyObject) -> usize {
    std::ptr::from_ref(view) as usize
}

unsafe extern "C-unwind" fn will_open_menu(view: &AnyObject, _: Sel, menu: &NSMenu, event: *mut AnyObject) {
    // SAFETY: même message, mêmes arguments, à la classe de WebKit.
    unsafe {
        let () = msg_send![super(view, WKWebView::class()), willOpenMenu: menu, withEvent: event];
    }
    let Some(mtm) = MainThreadMarker::new() else { return };
    let Some(target) = TARGETS.with_borrow(|targets| targets.get(&address(view)).cloned()) else { return };
    let item = |title: &str, symbol: &str, action: Option<Sel>| {
        // SAFETY: sélecteur de `Target`, ou aucun pour le titre du sous-menu.
        let item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &NSString::from_str(title), action, &NSString::new())
        };
        item.setImage(NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(symbol), None).as_deref());
        item
    };
    let command = |title: &str, symbol: &str, tag: isize| {
        let entry = item(title, symbol, Some(sel!(titanfoxPageCommand:)));
        entry.setTag(tag);
        // SAFETY: la cible répond à ce sélecteur et vit autant que la page.
        unsafe { entry.setTarget(Some(&target)) };
        entry
    };
    let captures = NSMenu::new(mtm);
    for (index, (title, symbol, _)) in CAPTURES.iter().enumerate() {
        captures.addItem(&command(title, symbol, index as isize));
    }
    let TargetIvars { shared, id } = target.ivars();
    let on_link = shared.upgrade().is_some_and(|shared| shared.menu_link.borrow().as_ref().is_some_and(|(page, _)| page == id));
    let parent = item("Capturer la page", "camera", None);
    parent.setSubmenu(Some(&captures));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&command(if on_link { "Lire le lien plus tard" } else { "Lire la page plus tard" }, "clock", READ_LATER));
    menu.addItem(&command("Enregistrer la page…", "square.and.arrow.down", SAVE_PAGE));
    // Reste la dernière (essais : flèche du haut).
    menu.addItem(&parent);
}

/// Complète le menu de la page `id`.
pub(super) fn attach(webview: &WKWebView, shared: &Rc<Shared>, id: TabId, mtm: MainThreadMarker) {
    let view: &AnyObject = webview;
    let class: &AnyClass = view.class();
    // Sans effet si la classe l'a déjà (onglets suivants).
    // SAFETY: signature « rien, (menu, événement) » du sélecteur d'AppKit.
    unsafe {
        let method: unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSMenu, *mut AnyObject) = will_open_menu;
        objc2::ffi::class_addMethod(
            std::ptr::from_ref(class).cast_mut(),
            sel!(willOpenMenu:withEvent:),
            std::mem::transmute::<unsafe extern "C-unwind" fn(&AnyObject, Sel, &NSMenu, *mut AnyObject), Imp>(method),
            c"v@:@@".as_ptr(),
        );
    }
    let target = mtm.alloc::<Target>().set_ivars(TargetIvars { shared: Rc::downgrade(shared), id });
    // SAFETY: initialiseur de NSObject.
    let target: Retained<Target> = unsafe { msg_send![super(target), init] };
    TARGETS.with_borrow_mut(|targets| targets.insert(address(view), target));
}

/// La page est retirée.
pub(super) fn detach(webview: &WKWebView) {
    let view: &AnyObject = webview;
    TARGETS.with_borrow_mut(|targets| targets.remove(&address(view)));
}

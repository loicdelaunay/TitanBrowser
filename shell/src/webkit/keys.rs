//! Touches avec ⌘ : la page les voit, comme dans Safari.
//!
//! wry les refuse à une page placée dans une fenêtre qui n'est pas la sienne
//! (`performKeyEquivalent:` y répond toujours non) : ni ⌘B d'un traitement de
//! texte en ligne, ni ⌘S n'arrivaient au site. WebKit reprend ici la main, et
//! renvoie à la fenêtre ce dont la page ne fait rien (⌘C du menu Édition,
//! ⌘S…). Les raccourcis de TitanFox passent avant, sans attendre la page
//! (`gpui::NativeView::reserve_action`).

use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
use objc2::{ClassType, msg_send, sel};
use objc2_web_kit::WKWebView;

unsafe extern "C-unwind" fn perform_key_equivalent(view: &AnyObject, _: Sel, event: *mut AnyObject) -> Bool {
    // SAFETY: même message, même argument, à la classe de WebKit.
    unsafe { msg_send![super(view, WKWebView::class()), performKeyEquivalent: event] }
}

/// Rend les touches ⌘ aux pages de la classe de `webview` (celle de wry).
pub(super) fn attach(webview: &WKWebView) {
    let view: &AnyObject = webview;
    let class: &AnyClass = view.class();
    // SAFETY: signature « booléen, (événement) » du sélecteur d'AppKit ;
    // remplacer deux fois la méthode par la même ne change rien.
    unsafe {
        let method: unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> Bool = perform_key_equivalent;
        objc2::ffi::class_replaceMethod(
            std::ptr::from_ref(class).cast_mut(),
            sel!(performKeyEquivalent:),
            std::mem::transmute::<unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> Bool, Imp>(method),
            const { if cfg!(target_arch = "aarch64") { c"B@:@".as_ptr() } else { c"c@:@".as_ptr() } },
        );
    }
}

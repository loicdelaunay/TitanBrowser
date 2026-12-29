//! Certificats que macOS refuse : TitanFox montre un avertissement avec
//! « Continuer quand même » (voir `site_certificates` pour l'accord).
//!
//! WebKit demande son avis à chaque connexion chiffrée : TitanFox laisse
//! macOS décider, sauf pour un certificat déjà accepté. Quand la page échoue
//! pour cette raison, le certificat vu juste avant est celui à accepter.

use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

use objc2::encode::{Encoding, RefEncode};
use objc2::rc::Retained;
use objc2::{class, msg_send};
use objc2_foundation::{NSString, NSURL, NSURLCredential, NSURLProtectionSpace};
use security_framework::trust::SecTrust;
use sha2::{Digest, Sha256};
use titanfox_ipc::{EngineMsg, TabId};
use wry::WebViewExtMacOS;

use super::{Shared, State, html_escape};
use crate::site_certificates::{explain, server_of};

/// Lien « Continuer quand même » de la page d'avertissement.
const CONTINUE: &str = "titanfox-continuer:";
/// Serveurs dont le dernier certificat est retenu.
const MAX_SEEN: usize = 300;

/// `SecTrustRef`, pour les messages Objective-C.
#[repr(C)]
struct RawTrust {
    _private: [u8; 0],
}

// SAFETY: type opaque de Security.framework, toujours derrière un pointeur.
unsafe impl RefEncode for RawTrust {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__SecTrust", &[]));
}

/// Avertissement affiché dans un onglet, et ce qu'il propose d'accepter.
pub(super) struct Offer {
    nonce: String,
    url: String,
    server: String,
    fingerprint: String,
}

pub(super) fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs())
}

/// Identifiants à rendre pour ce serveur : son certificat a été accepté.
/// `None` : macOS décide.
pub(super) fn answer(shared: &Shared, space: &NSURLProtectionSpace) -> Option<Retained<NSURLCredential>> {
    // SAFETY: `serverTrust` rend un `SecTrustRef` (ou nul) qui vit autant que l'espace.
    let raw: *mut RawTrust = unsafe { msg_send![space, serverTrust] };
    if raw.is_null() {
        return None;
    }
    use core_foundation::base::TCFType;
    // SAFETY: référence valide, retenue pendant son usage.
    let trust = unsafe { SecTrust::wrap_under_get_rule(raw.cast()) };
    let leaf = trust.chain().first()?.to_der();
    let fingerprint: String = Sha256::digest(leaf).iter().map(|byte| format!("{byte:02x}")).collect();
    let host = space.host().to_string();
    let server = format!("{}:{}", host.trim_matches(['[', ']']), space.port());
    let accepted = shared.certificates.borrow().allows(&server, &fingerprint, now());
    let mut seen = shared.certificates_seen.borrow_mut();
    if seen.len() >= MAX_SEEN {
        seen.clear();
    }
    seen.insert(server.to_ascii_lowercase(), fingerprint);
    // SAFETY: `+[NSURLCredential credentialForTrust:]`, avec la même référence.
    accepted.then(|| unsafe { msg_send![class!(NSURLCredential), credentialForTrust: raw] })
}

/// Lien de l'avertissement : l'accord est retenu et la page rechargée.
/// Vrai : l'adresse est traitée.
pub(super) fn follow(shared: &Shared, id: TabId, url: &str) -> bool {
    let Some(nonce) = url.strip_prefix(CONTINUE) else { return false };
    let offer = shared.certificate_offers.borrow_mut().remove(&id).filter(|offer| offer.nonce == nonce);
    if let Some(offer) = offer {
        shared.certificates.borrow_mut().accept(&offer.server, &offer.fingerprint, now());
        super::later(shared.key, move |state| state.navigate(id, &offer.url));
    }
    true
}

/// Dit au shell si la page affichée ne tient que par un accord de l'utilisateur.
pub(super) fn report(shared: &Shared, id: TabId, url: &str) {
    let accepted = server_of(url).is_some_and(|server| shared.certificates.borrow().covers(&server, now()));
    shared.emit(EngineMsg::CertificateState { id, accepted });
}

impl State {
    /// Avertissement à la place de la page ; faux : l'erreur n'est pas celle
    /// d'un certificat, ou il n'y a rien à accepter.
    pub(super) fn show_certificate_page(&mut self, id: TabId, url: &str, code: isize) -> bool {
        let (Some(detail), Some(server)) = (explain(code), server_of(url)) else { return false };
        let Some(fingerprint) = self.shared.certificates_seen.borrow().get(&server.to_ascii_lowercase()).cloned() else { return false };
        let Some(page) = self.pages.get(&id) else { return false };
        // Imprévisible : seule cette page peut suivre le lien.
        let random = || std::collections::hash_map::RandomState::new().build_hasher().finish();
        let nonce = format!("{:016x}{:016x}", random(), random());
        let html = NSString::from_str(&warning_html(&server, detail, &nonce, url));
        let base = NSURL::URLWithString(&NSString::from_str(url));
        self.shared.certificate_offers.borrow_mut().insert(id, Offer { nonce, url: url.to_owned(), server, fingerprint });
        // SAFETY: WKWebView vivante, sur le fil principal.
        unsafe { drop(page.view.webview().loadHTMLString_baseURL(&html, base.as_deref())) };
        true
    }

    pub(super) fn forget_certificate(&mut self, url: &str) {
        if let Some(server) = server_of(url) {
            self.shared.certificates.borrow_mut().forget(&server);
        }
    }
}

fn warning_html(server: &str, detail: &str, nonce: &str, url: &str) -> String {
    let (server, url) = (html_escape(server.strip_suffix(":443").unwrap_or(server)), html_escape(url));
    format!(
        r#"<!DOCTYPE html><html lang="fr"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">
<title>Connexion non sûre</title><style>
:root{{color-scheme:light dark;font-family:system-ui,sans-serif}}
body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:Canvas;color:CanvasText}}
main{{max-width:560px;padding:32px}}h1{{font-size:24px;margin:16px 0 8px}}p{{opacity:.8;line-height:1.5}}.icon{{font-size:48px}}
.actions{{display:flex;gap:12px;margin-top:20px;flex-wrap:wrap}}
a{{padding:10px 22px;border-radius:20px;text-decoration:none;background:#6750a4;color:#fff}}a.risk{{background:transparent;color:#b3261e;border:1px solid currentColor}}
@media(prefers-color-scheme:dark){{a.risk{{color:#f2b8b5}}}}
</style></head><body><main><div class="icon">🔓</div><h1>La connexion à {server} n'est pas sûre</h1>
<p>{detail}</p><p>Quelqu'un pourrait se faire passer pour ce site et lire ce que vous y écrivez, mots de passe compris. Continuez seulement si vous connaissez ce serveur : le vôtre, ou celui de votre réseau.</p>
<p>Votre choix vaut 30 jours, pour ce certificat seulement. Il se retire en cliquant le cadenas de la barre d'adresse.</p>
<div class="actions"><a href="{url}">Réessayer</a><a class="risk" href="{CONTINUE}{nonce}">Continuer quand même</a></div></main></body></html>"#
    )
}

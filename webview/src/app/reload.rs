//! Rechargements à la demande : sans le cache, cache vidé, données du site effacées.

use webview2_com::{CallDevToolsProtocolMethodCompletedHandler, ClearBrowsingDataCompletedHandler};

use super::*;

/// Commande DevTools dont seule la fin compte.
fn command(core: &ICoreWebView2, method: &str, params: &str, then: impl FnOnce() + 'static) {
    let handler = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, _| {
        if let Err(error) = result {
            eprintln!("titanfox-webview : commande DevTools refusée : {error}");
        }
        then();
        Ok(())
    }));
    // SAFETY: appel COM sur une WebView vivante.
    if let Err(error) = unsafe { core.CallDevToolsProtocolMethod(&HSTRING::from(method), &HSTRING::from(params), &handler) } {
        eprintln!("titanfox-webview : {method} : {error}");
    }
}

fn reload_without_cache(core: &ICoreWebView2) {
    command(core, "Page.reload", r#"{"ignoreCache":true}"#, || {});
}

/// Vide le cache HTTP du profil, puis `then` (même en cas d'échec).
pub(super) fn clear_cache(core: &ICoreWebView2, then: impl FnOnce() + Clone + 'static) {
    let after = then.clone();
    // SAFETY: appels COM sur une WebView vivante.
    let result = unsafe {
        core.cast::<ICoreWebView2_13>()
            .and_then(|core| core.Profile())
            .and_then(|profile| profile.cast::<ICoreWebView2Profile2>())
            .and_then(|profile| {
                profile.ClearBrowsingData(
                    COREWEBVIEW2_BROWSING_DATA_KINDS_DISK_CACHE,
                    &ClearBrowsingDataCompletedHandler::create(Box::new(move |_| {
                        after();
                        Ok(())
                    })),
                )
            })
    };
    if let Err(error) = result {
        eprintln!("titanfox-webview : cache non vidé : {error}");
        then();
    }
}

impl Engine {
    /// Recharge sans rien reprendre du cache ; `clear` : le vide d'abord.
    pub(super) fn hard_reload(&mut self, id: TabId, clear: bool) {
        // Images réduites par le serveur : TitanFox les garde à part.
        self.shared.optimizing.clear_cache();
        let Some(core) = self.tabs.get(&id).map(|tab| tab.core.clone()) else { return };
        if clear {
            clear_cache(&core.clone(), move || reload_without_cache(&core));
        } else if !self.native_defers_reload(id) {
            reload_without_cache(&core);
        }
    }

    /// Cookies que reçoit la page et données de son origine, puis rechargement.
    pub(super) fn clear_site_data(&mut self, id: TabId, origin: &str) {
        let Some(core) = self.tabs.get(&id).map(|tab| tab.core.clone()) else { return };
        let page = source(&core);
        // La page a pu changer de site depuis la demande.
        if !titanfox_ipc::same_origin(&page, origin) {
            return;
        }
        // SAFETY: appels COM sur une WebView vivante.
        let cookies = unsafe {
            core.cast::<ICoreWebView2_2>().and_then(|core| core.CookieManager()).and_then(|manager| {
                let deleter = manager.clone();
                manager.GetCookies(
                    &HSTRING::from(page.as_str()),
                    &GetCookiesCompletedHandler::create(Box::new(move |result, list| {
                        let Some(list) = result.ok().and(list) else { return Ok(()) };
                        let mut count = 0u32;
                        list.Count(&mut count)?;
                        for index in 0..count {
                            if let Ok(cookie) = list.GetValueAtIndex(index) {
                                let _ = deleter.DeleteCookie(&cookie);
                            }
                        }
                        Ok(())
                    })),
                )
            })
        };
        if let Err(error) = cookies {
            eprintln!("titanfox-webview : cookies du site non effacés : {error}");
        }
        let params = serde_json::json!({ "origin": origin, "storageTypes": "all" }).to_string();
        command(&core.clone(), "Storage.clearDataForOrigin", &params, move || reload_without_cache(&core));
    }
}

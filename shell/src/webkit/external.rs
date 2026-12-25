//! Liens vers d'autres applications : demandés à l'utilisateur par le
//! dialogue des autorisations, puis remis à macOS.

use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSString, NSURL};
use titanfox_ipc::{EngineMsg, TabId};

use super::Shared;
use crate::app_links;

/// Lien en attente de la réponse de l'utilisateur.
pub(super) struct AppLink {
    tab: TabId,
    scheme: String,
    url: String,
}

fn open(url: &str) {
    let opened = NSURL::URLWithString(&NSString::from_str(url)).is_some_and(|url| NSWorkspace::sharedWorkspace().openURL(&url));
    if !opened {
        log::warn!("aucune application n'a ouvert un lien {}:", url.split(':').next().unwrap_or_default());
    }
}

impl Shared {
    /// Lien pour une autre application, demandé par la page `page` : `true`
    /// s'il est pris en charge ici. `clicked` : lien cliqué, pas un script.
    pub(super) fn hand_over(&self, tab: TabId, page: &str, url: &str, clicked: bool) -> bool {
        let Some(scheme) = app_links::app_scheme(url) else { return false };
        // Écrire à une adresse : sans question, comme les autres navigateurs.
        if scheme == "mailto" && clicked {
            open(url);
            return true;
        }
        let mut links = self.app_links.borrow_mut();
        // Déjà demandé (la page insiste, ou le bouton est cliqué de nouveau) :
        // la question reste, pour le lien le plus récent.
        if let Some(link) = links.values_mut().find(|link| link.tab == tab && link.scheme == scheme) {
            link.url = url.to_owned();
            return true;
        }
        let request = self.next_request();
        links.insert(request, AppLink { tab, scheme: scheme.clone(), url: url.to_owned() });
        drop(links);
        let origin = url::Url::parse(page).ok().filter(|page| page.has_host()).map(|page| page.origin().ascii_serialization());
        self.emit(EngineMsg::PermissionRequest {
            id: tab,
            request,
            origin: origin.unwrap_or_default(),
            kind: app_links::permission_kind(&scheme),
        });
        true
    }

    /// Réponse de l'utilisateur ; `false` : la demande n'est pas un lien.
    pub(super) fn answer_app_link(&self, request: u64, allow: bool) -> bool {
        let link = self.app_links.borrow_mut().remove(&request);
        if let Some(link) = link.as_ref().filter(|_| allow) {
            open(&link.url);
        }
        link.is_some()
    }

    /// Onglet fermé : ses liens en attente sont oubliés.
    pub(super) fn forget_app_links(&self, tab: TabId) {
        self.app_links.borrow_mut().retain(|_, link| link.tab != tab);
    }
}

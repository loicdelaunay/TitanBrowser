//! Pages en cours de chargement.
//!
//! Installer une extension dans le profil WebView2 pendant qu'une page se
//! charge la laisse sans réponse, pour toujours (vu sur un vrai Windows : la
//! première page d'un profil neuf ne s'affichait jamais). Le bloqueur intégré
//! attend donc un moment de calme, et redemande une page restée bloquée.
#![cfg_attr(not(windows), allow(dead_code))]

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Calme : rien ne charge depuis ce délai.
const QUIET: Duration = Duration::from_secs(1);
/// Au-delà, une page qui charge toujours (flux, serveur muet) ne fait plus attendre.
const LONG_LOAD: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Page {
    Tab(u64),
    /// Panneau latéral.
    Panel(u64),
}

struct Load {
    url: String,
    since: Instant,
    /// Le serveur a répondu : la page n'est pas perdue.
    answered: bool,
}

#[derive(Default)]
pub struct Loads {
    pages: HashMap<Page, Load>,
    ended: Option<Instant>,
}

impl Loads {
    pub fn started(&mut self, page: Page, url: &str, now: Instant) {
        self.pages.insert(page, Load { url: url.to_owned(), since: now, answered: false });
    }

    pub fn answered(&mut self, page: Page) {
        if let Some(load) = self.pages.get_mut(&page) {
            load.answered = true;
        }
    }

    pub fn finished(&mut self, page: Page, now: Instant) {
        self.pages.remove(&page);
        self.ended = Some(now);
    }

    /// Onglet ou panneau fermé.
    pub fn forget(&mut self, page: Page) {
        self.pages.remove(&page);
    }

    pub fn quiet(&self, now: Instant) -> bool {
        self.pages.values().all(|load| now.duration_since(load.since) >= LONG_LOAD)
            && self.ended.is_none_or(|ended| now.duration_since(ended) >= QUIET)
    }

    /// Pages demandées avant `moment` et toujours sans réponse.
    pub fn stuck(&self, moment: Instant) -> Vec<(Page, String)> {
        self.pages
            .iter()
            .filter(|(_, load)| !load.answered && load.since <= moment)
            .map(|(page, load)| (*page, load.url.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extension_waits_for_every_page() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut loads = Loads::default();
        assert!(loads.quiet(at(0)));
        loads.started(Page::Tab(1), "https://a.test/", at(0));
        loads.started(Page::Panel(1), "https://b.test/", at(100));
        loads.finished(Page::Tab(1), at(500));
        assert!(!loads.quiet(at(5_000)), "le panneau charge encore");
        loads.finished(Page::Panel(1), at(6_000));
        assert!(!loads.quiet(at(6_500)), "une autre page suit souvent");
        assert!(loads.quiet(at(7_000)));
        // Un chargement sans fin n'empêche pas le bloqueur de s'installer.
        loads.started(Page::Tab(2), "https://flux.test/", at(8_000));
        assert!(!loads.quiet(at(20_000)));
        assert!(loads.quiet(at(38_000)));
        loads.started(Page::Tab(3), "https://c.test/", at(39_000));
        loads.forget(Page::Tab(3));
        assert!(loads.quiet(at(39_000)));
    }

    #[test]
    fn only_unanswered_pages_are_asked_again() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut loads = Loads::default();
        loads.started(Page::Tab(1), "https://perdue.test/", at(0));
        loads.started(Page::Tab(2), "https://lente.test/", at(0));
        loads.answered(Page::Tab(2));
        loads.started(Page::Tab(3), "https://recente.test/", at(2_000));
        assert_eq!(loads.stuck(at(1_000)), [(Page::Tab(1), "https://perdue.test/".to_owned())]);
    }
}

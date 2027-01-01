//! Veille des onglets : suspendre d'abord, décharger en dernier.
//!
//! - **Suspendre** garde la page intacte (historique précédent/suivant,
//!   formulaires, défilement) :
//!   - Windows (WebView2) : un onglet quitté est suspendu par le moteur
//!     (`TrySuspend`). Toutes les minutes, le shell redemande la suspension
//!     des onglets d'arrière-plan qui y auraient échappé (ouverts en
//!     arrière-plan, son arrêté depuis) ;
//!   - macOS (WebKit, sans suspension à la demande) : les vidéos et sons
//!     inaudibles d'un onglet quitté sont mis en pause, et reprennent à son
//!     retour.
//! - **Décharger** un onglet (le retirer du moteur) libère sa mémoire mais
//!   perd son historique précédent/suivant. Seulement :
//!   - quand la mémoire manque (`platform::memory_pressure`), pour un onglet
//!     en arrière-plan depuis le délai réglé, le plus ancien d'abord, un par
//!     tick de 5 secondes ;
//!   - en économie de mémoire automatique (batterie, économiseur
//!     d'énergie), après 10 minutes au plus, comme avant ;
//!   - sur macOS, en plus, après un délai plus long (au moins 2 heures).
//!
//!   Jamais un onglet dont un champ de formulaire a été modifié (signalé par
//!   le script des pages), qui joue du son ou à garder éveillé. Sa position
//!   de défilement est retenue et rétablie quand il est rechargé.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use titanfox_ipc::{LoadState, ShellMsg, TabId};

use super::{Browser, TabContent};
use crate::platform;

/// Délai de déchargement en économie de mémoire automatique (minutes).
const MEMORY_SAVER_MINUTES: u32 = 10;
/// macOS : déchargement sans manque de mémoire, au plus tôt après ce délai.
const MAC_UNLOAD_MINUTES: u32 = 120;
/// Nouvelle demande de suspension des onglets d'arrière-plan.
const SUSPEND_SWEEP: Duration = Duration::from_secs(60);

/// État d'une page signalé par son script.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct PageState {
    pub scroll: (i32, i32),
    pub form_dirty: bool,
}

#[derive(Default)]
pub(super) struct SleepState {
    pages: HashMap<TabId, PageState>,
    /// Onglets déchargés : adresse et défilement à rétablir au rechargement.
    restore: HashMap<TabId, (String, (i32, i32))>,
    last_sweep: Option<Instant>,
}

/// Délais au bout desquels un onglet d'arrière-plan peut être déchargé.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Delays {
    /// Mémoire suffisante ou non.
    pub always: Option<Duration>,
    /// Seulement quand la mémoire manque.
    pub pressure: Option<Duration>,
}

impl Delays {
    /// `setting_minutes` : réglage « Décharger les onglets inactifs » (0 :
    /// jamais) ; `memory_saver` : économie de mémoire automatique active ;
    /// `mac` : moteur sans suspension (WebKit).
    pub fn new(setting_minutes: u32, memory_saver: bool, mac: bool) -> Self {
        let minutes = |m: u32| Some(Duration::from_secs(u64::from(m) * 60));
        if memory_saver {
            let m = if setting_minutes == 0 { MEMORY_SAVER_MINUTES } else { setting_minutes.min(MEMORY_SAVER_MINUTES) };
            return Self { always: minutes(m), pressure: minutes(m) };
        }
        if setting_minutes == 0 {
            return Self { always: None, pressure: None };
        }
        Self {
            always: if mac { minutes(setting_minutes.max(MAC_UNLOAD_MINUTES)) } else { None },
            pressure: minutes(setting_minutes),
        }
    }
}

/// Onglet vu par la sélection.
#[derive(Clone, Copy, Debug)]
pub(super) struct Candidate {
    pub index: usize,
    /// Temps passé en arrière-plan.
    pub idle: Duration,
    /// Jamais déchargé automatiquement : affiché, pas chargé, page interne,
    /// à garder éveillé, son audible, formulaire modifié.
    pub protected: bool,
}

/// Onglets à décharger : tous ceux au-delà du délai `always` ; si la mémoire
/// manque, en plus le plus ancien au-delà du délai `pressure` (un seul :
/// le suivant au tick d'après, si la mémoire manque encore).
pub(super) fn tabs_to_unload(candidates: &[Candidate], delays: Delays, pressure: bool) -> Vec<usize> {
    let eligible = |limit: Option<Duration>, c: &&Candidate| !c.protected && limit.is_some_and(|limit| c.idle >= limit);
    let mut chosen: Vec<usize> = candidates.iter().filter(|c| eligible(delays.always, c)).map(|c| c.index).collect();
    if pressure
        && let Some(oldest) = candidates
            .iter()
            .filter(|c| eligible(delays.pressure, c) && !chosen.contains(&c.index))
            .max_by_key(|c| c.idle)
    {
        chosen.push(oldest.index);
    }
    chosen
}

impl Browser {
    /// État signalé par le script de la page (défilement, saisie en cours).
    pub(super) fn on_page_state(&mut self, id: TabId, scroll_x: i32, scroll_y: i32, form_dirty: bool) {
        self.sleep.pages.insert(id, PageState { scroll: (scroll_x, scroll_y), form_dirty });
    }

    /// Un champ modifié n'a pas été envoyé.
    pub(super) fn has_unsaved_input(&self, id: TabId) -> bool {
        self.sleep.pages.get(&id).is_some_and(|state| state.form_dirty)
    }

    /// Changement d'état de chargement : un nouveau document repart de zéro ;
    /// la page d'un onglet déchargé, une fois rechargée, retrouve son défilement.
    pub(super) fn sleep_on_load_state(&mut self, id: TabId, state: LoadState) {
        match state {
            LoadState::Started => {
                self.sleep.pages.remove(&id);
            },
            LoadState::Complete => {
                let Some((url, (x, y))) = self.sleep.restore.remove(&id) else { return };
                if self.index_of(id).is_some_and(|index| self.tabs[index].url == url) {
                    let script = titanfox_pages::scripts::restore_scroll_script(x, y);
                    // Réponse sans demande en attente : ignorée par `on_engine_result`.
                    self.send(ShellMsg::EvalJs { id, request: u64::MAX, script });
                }
            },
            _ => {},
        }
    }

    /// L'onglet `index` va être déchargé : sa position de défilement est
    /// gardée pour son rechargement.
    pub(super) fn remember_scroll(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else { return };
        let id = tab.id;
        if let Some(state) = self.sleep.pages.remove(&id)
            && state.scroll != (0, 0)
        {
            self.sleep.restore.insert(id, (tab.url.clone(), state.scroll));
        }
    }

    /// Onglets de la fenêtre, vus par la sélection des onglets à décharger.
    fn unload_candidates(&self, now: Instant) -> Vec<Candidate> {
        self.tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| Candidate {
                index,
                idle: now.saturating_duration_since(tab.last_active),
                protected: index == self.active
                    || self.beside_index() == Some(index)
                    || tab.content != TabContent::Web
                    || !tab.in_engine
                    || tab.keep_awake
                    || self.is_driven(tab.id)
                    || self.is_read_aloud(tab.id)
                    || self.addon_keeps_awake(&tab.url)
                    || self.activity_keeps_awake(tab)
                    || (tab.audible && !tab.muted)
                    || self.has_unsaved_input(tab.id),
            })
            .collect()
    }

    /// Décharge les onglets inactifs selon les délais réglés (voir le haut
    /// de ce module). Renvoie `true` si un onglet a changé.
    pub(super) fn hibernate_idle_tabs(&mut self) -> bool {
        self.release_driven_tabs();
        self.sweep_background_suspension();
        // Onglets fermés : leur état n'a plus lieu d'être.
        let open: std::collections::HashSet<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        self.sleep.pages.retain(|id, _| open.contains(id));
        self.sleep.restore.retain(|id, _| open.contains(id));

        let delays = Delays::new(self.settings().hibernate_after_minutes, self.memory_saver_active(), cfg!(target_os = "macos"));
        let now = Instant::now();
        let candidates = self.unload_candidates(now);
        // La mémoire n'est mesurée que si un onglet pourrait être déchargé.
        let pressure = delays
            .pressure
            .is_some_and(|limit| candidates.iter().any(|c| !c.protected && c.idle >= limit))
            && platform::memory_pressure();
        let targets = tabs_to_unload(&candidates, delays, pressure);
        if pressure && !targets.is_empty() {
            log::info!("mémoire faible : {} onglet(s) inactif(s) déchargé(s)", targets.len());
        }
        let mut changed = false;
        for index in targets {
            changed |= self.hibernate(index, false);
        }
        changed
    }

    /// Toutes les minutes, si la suspension est activée : les onglets
    /// d'arrière-plan qui ne sont pas encore suspendus le sont (WebView2), ou
    /// leurs médias inaudibles mis en pause (WebKit).
    fn sweep_background_suspension(&mut self) {
        if !self.settings().performance.suspend_background_tabs {
            return;
        }
        if self.sleep.last_sweep.is_some_and(|last| last.elapsed() < SUSPEND_SWEEP) {
            return;
        }
        self.sleep.last_sweep = Some(Instant::now());
        let active = self.active;
        if self.tabs.iter().enumerate().any(|(index, tab)| index != active && tab.in_engine) {
            self.send(ShellMsg::SuspendBackgroundTabs);
        }
    }

    /// Prévient le moteur qu'un onglet est à garder éveillé (ou ne l'est plus).
    pub(super) fn send_keep_awake(&mut self, index: usize) {
        if let Some(tab) = self.tabs.get(index).filter(|tab| tab.in_engine) {
            let id = tab.id;
            let keep_awake = tab.keep_awake || self.addon_keeps_awake(&tab.url) || self.activity_keeps_awake(tab)
                || self.is_driven(id) || self.is_read_aloud(id);
            self.send(ShellMsg::SetKeepAwake { id, keep_awake });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    fn tab(index: usize, idle_minutes: u64, protected: bool) -> Candidate {
        Candidate { index, idle: MIN * idle_minutes as u32, protected }
    }

    #[test]
    fn delays_follow_the_setting_and_the_platform() {
        // Windows : suspension seulement, sauf mémoire faible.
        assert_eq!(Delays::new(30, false, false), Delays { always: None, pressure: Some(MIN * 30) });
        // macOS : aussi après un délai plus long.
        assert_eq!(Delays::new(30, false, true), Delays { always: Some(MIN * 120), pressure: Some(MIN * 30) });
        assert_eq!(Delays::new(240, false, true), Delays { always: Some(MIN * 240), pressure: Some(MIN * 240) });
        // Jamais : jamais, même mémoire faible.
        assert_eq!(Delays::new(0, false, true), Delays { always: None, pressure: None });
        // Économie de mémoire automatique : 10 minutes au plus, comme avant.
        assert_eq!(Delays::new(0, true, false), Delays { always: Some(MIN * 10), pressure: Some(MIN * 10) });
        assert_eq!(Delays::new(5, true, false), Delays { always: Some(MIN * 5), pressure: Some(MIN * 5) });
    }

    #[test]
    fn under_memory_pressure_the_oldest_unprotected_tab_goes_first() {
        let delays = Delays::new(30, false, false);
        let tabs = [tab(0, 0, true), tab(1, 45, false), tab(2, 300, true), tab(3, 90, false), tab(4, 10, false)];
        // Mémoire suffisante (Windows) : rien.
        assert!(tabs_to_unload(&tabs, delays, false).is_empty());
        // Mémoire faible : le plus ancien non protégé (le 2, protégé, est
        // sauté : formulaire modifié, son, garder éveillé…), un seul.
        assert_eq!(tabs_to_unload(&tabs, delays, true), [3]);
        // Le suivant au tick d'après.
        let rest = [tab(0, 0, true), tab(1, 45, false), tab(2, 300, true), tab(4, 10, false)];
        assert_eq!(tabs_to_unload(&rest, delays, true), [1]);
        // Aucun au-delà du délai : rien, même mémoire faible.
        assert!(tabs_to_unload(&[tab(4, 10, false)], delays, true).is_empty());
    }

    #[test]
    fn timed_unloading_still_skips_protected_tabs() {
        let delays = Delays::new(30, false, true);
        let tabs = [tab(0, 200, false), tab(1, 200, true), tab(2, 60, false), tab(3, 150, false)];
        // macOS : tous ceux au-delà de 2 h ; mémoire faible : en plus le plus
        // ancien des autres au-delà du réglage.
        assert_eq!(tabs_to_unload(&tabs, delays, false), [0, 3]);
        assert_eq!(tabs_to_unload(&tabs, delays, true), [0, 3, 2]);
    }
}

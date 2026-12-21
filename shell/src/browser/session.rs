//! Session (onglets rouverts au démarrage), mise en veille des onglets
//! inactifs et lancement en arrière-plan.

use std::time::{Duration, Instant};

use gpui::{Context, Window};
use titanfox_ipc::ShellMsg;

use super::{Browser, Mode, TabContent};
use crate::omnibox::InternalPage;
use crate::platform;
use crate::store::{SessionGroup, SessionTab};
use crate::update::Version;

/// Période de la tâche de fond (enregistrement, mise en veille).
const TICK: Duration = Duration::from_secs(5);
/// Veille des onglets inactifs en économie de mémoire automatique (minutes).
const MEMORY_SAVER_HIBERNATE_MINUTES: u32 = 10;
/// Clé de la dernière version dont on a montré les nouveautés.
const LAST_SEEN_VERSION: &str = "update.last_seen_version";

impl Browser {
    /// État des onglets et groupes tel qu'il sera enregistré.
    pub(super) fn session_snapshot(&self) -> (Vec<SessionTab>, Vec<SessionGroup>) {
        let tabs: Vec<SessionTab> = self
            .tabs
            .iter()
            .enumerate()
            .filter(|(_, tab)| !tab.url.is_empty())
            .map(|(index, tab)| SessionTab {
                url: tab.url.clone(),
                title: if tab.is_web() { tab.title.clone() } else { String::new() },
                active: index == self.active,
                hibernated: tab.hibernated,
                zoom: tab.zoom,
                keep_awake: tab.keep_awake,
                group_id: tab.group,
            })
            .collect();
        let groups: Vec<SessionGroup> = self
            .groups
            .iter()
            .map(|g| SessionGroup {
                id: g.id,
                title: g.title.clone(),
                color: g.color.as_str().to_owned(),
                collapsed: g.collapsed,
            })
            .collect();
        (tabs, groups)
    }

    /// Enregistre la session de la fenêtre si elle a changé (ou toujours
    /// avec `force`). Chaque fenêtre du navigateur a la sienne ; les fenêtres
    /// privées et d'applications web n'en ont pas.
    ///
    /// Toutes les 5 secondes, l'écriture part en file sur le fil de la base.
    /// Avec `force` (fermeture, sortie), elle est faite tout de suite, après
    /// celles en file : rien ne doit la suivre ni se perdre.
    pub(super) fn save_session(&mut self, force: bool) {
        if !matches!(self.mode, Mode::Main | Mode::Window) || self.closing_for_merge {
            return;
        }
        let Some(key) = self.session_key.clone() else { return };
        let snapshot = self.session_snapshot();
        if !force && snapshot == self.saved_session {
            return;
        }
        let position = self.session_position;
        if !force {
            let (tabs, groups) = snapshot.clone();
            self.saved_session = snapshot;
            self.write_later("session", move |store| store.save_window_session(&key, position, &tabs, &groups));
            return;
        }
        self.flush_writes();
        if let Some(store) = self.store.as_mut() {
            match store.save_window_session(&key, position, &snapshot.0, &snapshot.1) {
                Ok(()) => self.saved_session = snapshot,
                Err(error) => log::error!("session non enregistrée : {error:#}"),
            }
        }
    }

    pub(super) fn start_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self._tick = Some(cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let alive = this.update(cx, |this, cx| {
                    this.save_session(false);
                    this.purge_history_if_due();
                    this.refresh_extension_settings(cx);
                    this.report_tabs_to_sync(cx);
                    let on_home = this
                        .tabs
                        .get(this.active)
                        .is_some_and(|t| t.content == TabContent::Page(InternalPage::NewTab));
                    if this.check_power_saving()
                        | this.hibernate_idle_tabs()
                        | this.hibernate_idle_side_panels()
                        | this.sync_dark_mode_schedule()
                        || on_home
                    {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        }));
    }

    /// Économie de mémoire automatique active (réglage et batterie ou économie d'énergie).
    pub(super) fn memory_saver_active(&self) -> bool {
        self.settings().performance.auto_memory_saver && self.power_saving.is_some()
    }

    /// Branchement, débranchement, économiseur d'énergie : le moteur suit.
    /// Renvoie `true` si l'état a changé.
    fn check_power_saving(&mut self) -> bool {
        let now = crate::platform::power_saving();
        if now == self.power_saving {
            return false;
        }
        self.power_saving = now;
        self.send_performance_settings();
        true
    }

    /// Met en veille les onglets restés en arrière-plan trop longtemps (plus
    /// tôt en économie de mémoire automatique). Renvoie `true` si un onglet a changé.
    fn hibernate_idle_tabs(&mut self) -> bool {
        let mut minutes = self.settings().hibernate_after_minutes;
        if self.memory_saver_active() {
            minutes = if minutes == 0 { MEMORY_SAVER_HIBERNATE_MINUTES } else { minutes.min(MEMORY_SAVER_HIBERNATE_MINUTES) };
        }
        if minutes == 0 {
            return false;
        }
        let limit = Duration::from_secs(u64::from(minutes) * 60);
        let now = Instant::now();
        let idle: Vec<usize> = (0..self.tabs.len())
            .filter(|&index| {
                let tab = &self.tabs[index];
                // Un onglet qui joue du son ou à garder éveillé n'est pas endormi.
                index != self.active
                    && tab.in_engine
                    && !tab.keep_awake
                    && !(tab.audible && !tab.muted)
                    && now.duration_since(tab.last_active) >= limit
            })
            .collect();
        for &index in &idle {
            self.hibernate(index, false);
        }
        !idle.is_empty()
    }

    /// Met immédiatement en veille tous les onglets inactifs éligibles et renvoie leur nombre.
    pub(super) fn hibernate_all_inactive_tabs(&mut self) -> usize {
        let targets: Vec<usize> = (0..self.tabs.len())
            .filter(|&index| {
                let tab = &self.tabs[index];
                index != self.active && tab.in_engine && !tab.keep_awake && !(tab.audible && !tab.muted)
            })
            .collect();
        let mut count = 0;
        for index in targets {
            if self.hibernate(index, false) {
                count += 1;
            }
        }
        count
    }

    /// Retire la page du moteur ; elle sera rechargée à l'affichage.
    /// L'onglet actif n'est mis en veille qu'avec `force` (fenêtre masquée).
    pub(super) fn hibernate(&mut self, index: usize, force: bool) -> bool {
        let active = index == self.active;
        let Some(tab) = self.tabs.get_mut(index) else { return false };
        if tab.content != TabContent::Web || !tab.in_engine || (active && !force) {
            return false;
        }
        // Même fenêtre masquée (mode arrière-plan), il reste chargé : musique,
        // messagerie…
        if tab.keep_awake {
            return false;
        }
        let id = tab.id;
        tab.in_engine = false;
        tab.hibernated = true;
        tab.loading = false;
        tab.can_go_back = false;
        tab.can_go_forward = false;
        tab.blocked = 0;
        tab.audible = false;
        self.send(ShellMsg::CloseTab { id });
        true
    }

    /// Après une mise à jour, ouvre la page des nouveautés une fois.
    pub(super) fn show_whats_new(&mut self) {
        let Some(store) = &self.store else { return };
        let current = Version::current();
        let seen = store.get_value(LAST_SEEN_VERSION).ok().flatten();
        let _ = store.set_value(LAST_SEEN_VERSION, &current.to_string());
        let Some(seen) = seen.and_then(|v| Version::parse(&v)) else {
            // Premier lancement : rien à annoncer.
            return;
        };
        if seen < current {
            let id = self.allocate_tab_id();
            self.tabs.push(super::Tab::page(id, InternalPage::Updates));
            self.active = self.tabs.len() - 1;
        }
    }

    /// Commande inscrite au démarrage du système.
    fn launch_command() -> Option<String> {
        let exe = std::env::current_exe().ok()?;
        Some(format!("\"{}\" --background", exe.display()))
    }

    /// En mode portable, le dossier peut avoir été déplacé : l'inscription
    /// au démarrage est remise à jour à chaque lancement.
    pub(super) fn refresh_launch_at_login(&self) {
        if self.settings().background_mode
            && let Some(command) = Self::launch_command()
            && platform::launch_at_login().as_deref() != Some(command.as_str())
        {
            let _ = platform::set_launch_at_login(Some(&command));
        }
    }

    /// Active ou coupe le lancement en arrière-plan.
    pub(super) fn set_background_mode(&mut self, enabled: bool, cx: &mut Context<Self>) {
        let command = if enabled { Self::launch_command() } else { None };
        match platform::set_launch_at_login(command.as_deref()) {
            Ok(()) => {
                self.update_settings(cx, |settings| {
                    settings.background_mode = enabled;
                    settings.background_prompt_done = true;
                });
            },
            Err(error) => {
                log::error!("lancement au démarrage : {error:#}");
                self.notice = Some(format!("Impossible de modifier le démarrage : {error}"));
                self.update_settings(cx, |settings| settings.background_prompt_done = true);
            },
        }
    }
}

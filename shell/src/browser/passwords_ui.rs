//! Mots de passe dans les pages : liste sous les champs de connexion,
//! proposition d'un mot de passe fort et d'enregistrer ce qui a été envoyé.
//!
//! Trois règles :
//! - l'origine d'une page vient du moteur (`source`), et doit être celle de
//!   l'onglet ; elle est revérifiée au moment de remplir, ici puis dans le
//!   moteur, puis dans la page ;
//! - rien ne part vers la page sans un vrai clic dans ces panneaux, dessinés
//!   par TitanFox et hors de portée des scripts ; un clic donné dans la
//!   demi-seconde qui suit leur apparition ne compte pas (la page choisit où
//!   et quand ils apparaissent, elle pourrait viser un clic en cours) ;
//! - la page n'apprend rien : ni qu'une liste s'est ouverte, ni pourquoi.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Anchor, ClickEvent, Context, Div, Entity, MouseButton, SharedString, Stateful, Window, anchored, deferred,
    div, point, prelude::*, px,
};
use titanfox_ipc::{LoadState, Rect, ShellMsg, TabId};
use titanfox_pages::passwords::{FieldKind, Focus, PageMessage, Submission, parse};

use super::{Browser, passwords_page};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::passwords::offer::{self, Attempt, Offer, decide};
use crate::passwords::site::{self, Fit};
use crate::passwords::{self, Secret, Vault, managers, now_ms, strength};
use crate::settings::EngineKind;
use crate::text_input::TextInput;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{filled_button, icon, text_button};

/// Temps pendant lequel un panneau qui vient d'apparaître (ou de bouger)
/// ignore les clics, comme dans Chrome.
const CLICK_GUARD: Duration = Duration::from_millis(500);
/// Cliquer dans la liste ôte le focus à la page, qui l'annonce : la liste
/// attend un peu avant de se fermer.
const BLUR_DELAY: Duration = Duration::from_millis(250);
/// La page ouverte après un envoi a ce temps pour redemander le mot de passe.
const AFTER_LOAD: Duration = Duration::from_millis(1500);
/// Proposition d'enregistrer laissée sans réponse.
const PROMPT_LIFE: Duration = Duration::from_secs(5 * 60);

#[derive(Default)]
pub(super) struct PasswordsState {
    popup: Option<Popup>,
    pub(super) popup_rect: Rc<Cell<Option<Rect>>>,
    prompts: HashMap<TabId, SavePrompt>,
    pub(super) prompt_rect: Rc<Cell<Option<Rect>>>,
    attempts: HashMap<TabId, Attempt>,
    serial: u64,
    /// Coffre illisible : signalé une fois dans les journaux.
    pub(super) failed: bool,
    pub(super) page: passwords_page::PageState,
}

/// Liste sous un champ de connexion.
struct Popup {
    tab: TabId,
    /// Origine de la page qui l'a demandée, d'après le moteur.
    origin: String,
    focus: Focus,
    entries: Vec<Entry>,
    /// Mot de passe fort proposé.
    suggestion: Option<Secret>,
    /// Apparition, et place du champ à ce moment-là.
    since: Instant,
    since_at: (f32, f32),
    serial: u64,
}

/// Ligne de la liste : jamais le mot de passe.
#[derive(Clone, PartialEq)]
struct Entry {
    id: String,
    username: String,
    /// Autre adresse du même site d'où il vient.
    other_host: Option<String>,
}

/// Proposition d'enregistrer ou de mettre à jour.
struct SavePrompt {
    origin: String,
    /// Enregistrement à mettre à jour ; `None` : nouveau.
    update: Option<String>,
    username: Entity<TextInput>,
    password: Secret,
    since: Instant,
    serial: u64,
    error: Option<String>,
}

impl PasswordsState {
    fn next_serial(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }
}

impl Browser {
    /// Extension de mots de passe active dans cette fenêtre.
    pub(super) fn password_extension(&self) -> Option<&str> {
        let loaded = self.settings.settings.webview_extensions && !self.is_private();
        loaded.then(|| managers::active(&self.extensions.list)).flatten()
    }

    /// Le gestionnaire agit-il dans les pages de cette fenêtre ? (Réglages de
    /// l'utilisateur, sans ceux qu'imposent les addons.)
    pub(super) fn passwords_active(&self) -> bool {
        let settings = &self.settings.settings.passwords;
        cfg!(any(windows, target_os = "macos"))
            && settings.enabled
            && self.settings.settings.engine == EngineKind::System
            && (settings.beside_extension || self.password_extension().is_none())
    }

    /// Enregistrer : jamais en navigation privée.
    fn passwords_can_save(&self) -> bool {
        self.passwords_active() && self.settings.settings.passwords.offer_save && !self.is_private()
    }

    pub(super) fn send_password_settings(&self) {
        self.send(ShellMsg::SetPasswordManager { enabled: self.passwords_active(), capture: self.passwords_can_save() });
        self.send_form_settings();
    }

    /// Coffre du profil s'il existe ; une erreur n'est signalée qu'une fois,
    /// et expliquée sur la page des mots de passe.
    pub(super) fn known_vault(&mut self) -> Option<Arc<Vault>> {
        match passwords::existing(&self.profile.data_dir) {
            Ok(vault) => vault,
            Err(error) => {
                if !std::mem::replace(&mut self.passwords.failed, true) {
                    log::error!("coffre des mots de passe : {error:#}");
                }
                None
            },
        }
    }

    /// Le coffre a changé ici : pages ouvertes et synchronisation suivent.
    pub(super) fn passwords_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_passwords_page();
        for other in cx.windows().into_iter().filter_map(|w| w.downcast::<Browser>()) {
            // Cette fenêtre-ci, en cours de mise à jour, est ignorée.
            let _ = other.update(cx, |browser, _, cx| {
                browser.refresh_passwords_page();
                cx.notify();
            });
        }
        if self.settings.settings.sync.passwords
            && let Some(hub) = crate::sync::hub::hub(cx)
        {
            hub.update(cx, |hub, cx| hub.schedule(cx));
        }
        cx.notify();
    }

    // --- Messages des pages ---------------------------------------------------

    /// Message du script d'une page. `source` : adresse donnée par le moteur.
    pub(super) fn on_password_message(&mut self, tab: TabId, source: &str, body: &Secret, window: &mut Window, cx: &mut Context<Self>) {
        if !self.passwords_active() {
            return;
        }
        let Some(index) = self.index_of(tab) else { return };
        // Message d'une page que l'onglet n'affiche plus, ou d'un cadre d'une
        // autre origine : ignoré.
        let Some(origin) = site::origin_of(source).filter(|origin| self.tab_origin(index).as_ref() == Some(origin)) else {
            return;
        };
        let Some(message) = parse(body.expose()) else { return };
        let can_save = self.passwords_can_save();
        match message {
            PageMessage::Focus(focus) if index == self.active => self.show_password_popup(tab, origin, focus, cx),
            // Champ de la page d'à côté : elle prend d'abord la main.
            PageMessage::Focus(focus) if self.beside_index() == Some(index) => {
                self.on_page_focused(tab, window, cx);
                self.show_password_popup(tab, origin, focus, cx);
            },
            PageMessage::Focus(_) => {},
            PageMessage::Blur => self.hide_password_popup_soon(tab, cx),
            PageMessage::Username(username) if can_save => {
                self.passwords.attempts.entry(tab).or_default().username(&origin, username, Instant::now());
            },
            PageMessage::Submit(submission) if can_save => {
                self.passwords.attempts.entry(tab).or_default().submit(&origin, submission, Instant::now());
                // Sans suite, ces identifiants sont oubliés.
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(offer::SURE_LIFE).await;
                    let _ = this.update(cx, |this, _| {
                        if let Some(attempt) = this.passwords.attempts.get_mut(&tab) {
                            attempt.forget_old(Instant::now());
                        }
                    });
                })
                .detach();
            },
            PageMessage::Gone => self.password_success(tab, window, cx),
            PageMessage::LoginShown => {
                if let Some(attempt) = self.passwords.attempts.get_mut(&tab) {
                    attempt.login_shown(&origin);
                }
            },
            PageMessage::Username(_) | PageMessage::Submit(_) => {},
        }
    }

    /// Liste ou proposition des mots de passe ouverte sur cet onglet : elle
    /// passe avant celle des adresses et des cartes.
    pub(super) fn shows_password_popup(&self, tab: TabId) -> bool {
        self.passwords.popup.as_ref().is_some_and(|popup| popup.tab == tab)
    }

    pub(super) fn shows_password_prompt(&self, tab: TabId) -> bool {
        self.passwords.prompts.contains_key(&tab)
    }

    pub(super) fn tab_origin(&self, index: usize) -> Option<String> {
        self.tabs.get(index).filter(|tab| tab.is_web() && tab.in_engine).and_then(|tab| site::origin_of(&tab.url))
    }

    /// Chargement d'un onglet : la page suivante dit si la connexion a réussi.
    pub(super) fn passwords_on_load(&mut self, tab: TabId, state: LoadState, window: &mut Window, cx: &mut Context<Self>) {
        if state == LoadState::Started && self.passwords.popup.as_ref().is_some_and(|popup| popup.tab == tab) {
            self.close_password_popup(cx);
        }
        let Some(attempt) = self.passwords.attempts.get_mut(&tab) else { return };
        let delay = match state {
            LoadState::Started => return attempt.leaving(),
            // Page qui n'en finit pas de charger : on n'attend pas la fin.
            LoadState::HeadParsed => AFTER_LOAD * 4,
            LoadState::Complete => AFTER_LOAD,
        };
        if !attempt.has_left() {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.passwords.attempts.get(&tab).is_some_and(Attempt::has_left) {
                    this.password_success(tab, window, cx);
                }
            });
        })
        .detach();
    }

    fn password_success(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(attempt) = self.passwords.attempts.get_mut(&tab) else { return };
        let candidate = attempt.succeeded(Instant::now());
        if attempt.is_empty() {
            self.passwords.attempts.remove(&tab);
        }
        if let Some(candidate) = candidate.filter(|_| self.passwords_can_save()) {
            self.offer_to_save(tab, candidate.origin, &candidate.submission, window, cx);
        }
    }

    // --- Proposer d'enregistrer ------------------------------------------------

    fn offer_to_save(&mut self, tab: TabId, origin: String, submission: &Submission, window: &mut Window, cx: &mut Context<Self>) {
        // Même mot de passe déjà proposé (mot de passe fort) : seul le nom,
        // maintenant connu, complète la proposition.
        if let Some(prompt) = self.passwords.prompts.get(&tab)
            && prompt.origin == origin
            && prompt.password == submission.password
        {
            if prompt.username.read(cx).text().is_empty() && !submission.username.is_empty() {
                let username = submission.username.clone();
                prompt.username.update(cx, |input, cx| input.set_text(username, cx));
            }
            return;
        }
        let known = match self.known_vault() {
            Some(vault) => {
                if vault.is_never(&origin).unwrap_or(false) {
                    return;
                }
                let Ok(logins) = vault.for_page(&origin) else { return };
                logins.into_iter().filter(|(_, fit)| *fit == Fit::Exact).map(|(login, _)| login).collect()
            },
            // Coffre illisible : ne pas proposer ce qui échouerait.
            None if self.passwords.failed => return,
            None => Vec::new(),
        };
        let (update, username) = match decide(&known, submission) {
            None => return,
            Some(Offer::Save { username }) => (None, username),
            Some(Offer::Update { id, username }) => (Some(id), username),
        };
        let input = cx.new(|cx| TextInput::new("Identifiant (facultatif)", window, cx));
        input.update(cx, |input, cx| input.set_text(username, cx));
        let serial = self.passwords.next_serial();
        self.passwords.prompts.insert(
            tab,
            SavePrompt { origin, update, username: input, password: submission.password.clone(), since: Instant::now(), serial, error: None },
        );
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PROMPT_LIFE).await;
            let _ = this.update(cx, |this, cx| {
                if this.passwords.prompts.get(&tab).is_some_and(|prompt| prompt.serial == serial) {
                    this.close_save_prompt(tab, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn close_save_prompt(&mut self, tab: TabId, cx: &mut Context<Self>) {
        self.passwords.prompts.remove(&tab);
        self.passwords.prompt_rect.set(None);
        self.sync_occlusion();
        cx.notify();
    }

    fn accept_save_prompt(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(prompt) = self.passwords.prompts.get(&tab).filter(|prompt| prompt.since.elapsed() >= CLICK_GUARD) else { return };
        let username = prompt.username.read(cx).text().trim().to_owned();
        let saved = passwords::vault(&self.profile.data_dir).and_then(|vault| match &prompt.update {
            // Supprimé ou renommé entre-temps : enregistré comme un nouveau.
            Some(id) => vault
                .update(id, &username, Some(&prompt.password), None, now_ms())
                .or_else(|_| vault.save(&prompt.origin, &username, &prompt.password, None, now_ms()).map(drop)),
            None => vault.save(&prompt.origin, &username, &prompt.password, None, now_ms()).map(drop),
        });
        match saved {
            Ok(()) => {
                self.close_save_prompt(tab, cx);
                self.passwords_changed(cx);
            },
            Err(error) => {
                log::error!("identifiant non enregistré : {error:#}");
                if let Some(prompt) = self.passwords.prompts.get_mut(&tab) {
                    prompt.error = Some(format!("Non enregistré : {error:#}."));
                }
                cx.notify();
            },
        }
    }

    fn never_save(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(prompt) = self.passwords.prompts.get(&tab).filter(|prompt| prompt.since.elapsed() >= CLICK_GUARD) else { return };
        if let Err(error) = passwords::vault(&self.profile.data_dir).and_then(|vault| vault.set_never(&prompt.origin, true)) {
            log::error!("« jamais pour ce site » non retenu : {error:#}");
        }
        self.close_save_prompt(tab, cx);
        self.passwords_changed(cx);
    }

    // --- Liste sous le champ -----------------------------------------------------

    fn show_password_popup(&mut self, tab: TabId, origin: String, focus: Focus, cx: &mut Context<Self>) {
        // Une adresse vient d'être remplie : c'est elle qui a déplacé le focus.
        if self.just_filled_form() {
            return;
        }
        let vault = self.known_vault();
        let mut entries = Vec::new();
        let mut suggestion = None;
        if focus.kind == FieldKind::New {
            let never = vault.is_some_and(|vault| vault.is_never(&origin).unwrap_or(false));
            if self.settings.settings.passwords.suggest && self.passwords_can_save() && !never && !self.passwords.failed {
                // Le même tant que la liste reste ouverte.
                suggestion = Some(
                    self.passwords
                        .popup
                        .as_ref()
                        .filter(|popup| popup.tab == tab && popup.origin == origin && popup.focus.max_length == focus.max_length)
                        .and_then(|popup| popup.suggestion.clone())
                        .unwrap_or_else(|| strength::generate(focus.max_length)),
                );
            }
        } else if let Some(Ok(logins)) = vault.map(|vault| vault.for_page(&origin)) {
            entries = logins
                .into_iter()
                .map(|(login, fit)| Entry {
                    id: login.id,
                    username: login.username,
                    other_host: (fit == Fit::Related).then(|| site::host_of(&login.origin)),
                })
                .collect();
        }
        if entries.is_empty() && suggestion.is_none() {
            return self.close_password_popup(cx);
        }
        self.close_form_popup(cx);
        let serial = self.passwords.next_serial();
        // Même liste au même endroit : le délai avant de pouvoir cliquer court toujours.
        let place = (focus.rect.x, focus.rect.y);
        let (since, since_at) = self
            .passwords
            .popup
            .as_ref()
            .filter(|old| {
                old.tab == tab
                    && old.origin == origin
                    && old.focus.kind == focus.kind
                    && old.entries == entries
                    && (old.since_at.0 - place.0).abs() < 2.
                    && (old.since_at.1 - place.1).abs() < 2.
            })
            .map_or_else(|| (Instant::now(), place), |old| (old.since, old.since_at));
        self.passwords.popup = Some(Popup { tab, origin, focus, entries, suggestion, since, since_at, serial });
        cx.notify();
    }

    pub(super) fn close_password_popup(&mut self, cx: &mut Context<Self>) {
        if self.passwords.popup.take().is_some() {
            self.passwords.popup_rect.set(None);
            self.sync_occlusion();
            cx.notify();
        }
    }

    fn hide_password_popup_soon(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(serial) = self.passwords.popup.as_ref().filter(|popup| popup.tab == tab).map(|popup| popup.serial) else { return };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BLUR_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.passwords.popup.as_ref().is_some_and(|popup| popup.serial == serial) {
                    this.close_password_popup(cx);
                }
            });
        })
        .detach();
    }

    /// La liste, si elle peut encore servir : même onglet, même origine, et
    /// affichée depuis assez longtemps pour que le clic la vise.
    fn take_clicked_popup(&mut self, cx: &mut Context<Self>) -> Option<Popup> {
        let popup = self.passwords.popup.as_ref()?;
        if popup.since.elapsed() < CLICK_GUARD {
            // La page reprend le focus que ce clic lui a ôté : la liste reste.
            self.send(ShellMsg::FocusContent);
            return None;
        }
        let valid = self.passwords_active()
            && self.tabs.get(self.active).is_some_and(|tab| tab.id == popup.tab)
            && self.tab_origin(self.active).as_ref() == Some(&popup.origin);
        let popup = self.passwords.popup.take();
        self.passwords.popup_rect.set(None);
        self.sync_occlusion();
        cx.notify();
        popup.filter(|_| valid)
    }

    /// Clic sur un identifiant : il est envoyé au formulaire.
    fn fill_login(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.take_clicked_popup(cx) else { return };
        let Some(vault) = self.known_vault() else { return };
        let Ok(Some(login)) = vault.login(id) else { return };
        // Le coffre a pu changer depuis que la liste est ouverte.
        if site::fit(&login.origin, &popup.origin) == Fit::None {
            return;
        }
        // Première étape d'une connexion : la page n'a pas à recevoir le mot
        // de passe tant qu'elle n'a pas de champ pour lui.
        let password = (popup.focus.kind == FieldKind::Current || popup.focus.password).then(|| login.password.clone());
        self.send(ShellMsg::FillPassword {
            id: popup.tab,
            origin: popup.origin,
            field: popup.focus.field,
            username: Some(login.username.clone()),
            password,
        });
        self.focus_content(window, cx);
        if !self.is_private()
            && let Err(error) = vault.mark_used(id, now_ms())
        {
            log::warn!("coffre : {error:#}");
        }
    }

    /// Clic sur le mot de passe fort : écrit dans le formulaire, et proposé à
    /// l'enregistrement tout de suite (il serait perdu sinon).
    fn use_strong_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.take_clicked_popup(cx) else { return };
        let Some(password) = popup.suggestion else { return };
        self.send(ShellMsg::FillPassword {
            id: popup.tab,
            origin: popup.origin.clone(),
            field: popup.focus.field,
            username: None,
            password: Some(password.clone()),
        });
        let submission = Submission { username: popup.focus.username, password, previous: None, new: true, sure: true };
        self.offer_to_save(popup.tab, popup.origin, &submission, window, cx);
        self.focus_content(window, cx);
    }

    // --- Dessin --------------------------------------------------------------------

    /// Liste et proposition de l'onglet affiché.
    pub(super) fn render_password_layers(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Onglets fermés : leurs identifiants en attente sont oubliés.
        if !self.passwords.attempts.is_empty() || !self.passwords.prompts.is_empty() {
            let tabs = &self.tabs;
            let open = |id: &TabId| tabs.iter().any(|tab| tab.id == *id);
            self.passwords.attempts.retain(|id, _| open(id));
            self.passwords.prompts.retain(|id, _| open(id));
        }
        let showing = self.shows_web_content() && self.overlay.is_none() && self.fullscreen != Some(super::Fullscreen::Page);
        let origin = self.tab_origin(self.active);
        let active = self.tabs.get(self.active).map(|tab| tab.id);
        let popup_fits = self.passwords.popup.as_ref().is_some_and(|popup| Some(popup.tab) == active && Some(&popup.origin) == origin.as_ref());
        if self.passwords.popup.is_some() && !(showing && popup_fits) {
            self.passwords.popup = None;
        }
        let mut layers = Vec::new();
        layers.extend(self.render_password_popup(window, cx));
        let permission = self.permission_prompts.iter().any(|prompt| Some(prompt.tab) == active);
        if showing && !permission {
            layers.extend(self.render_save_prompt(window, cx));
        }
        // Panneaux disparus : la page reprend leur place.
        let mut freed = false;
        if self.passwords.popup.is_none() {
            freed |= self.passwords.popup_rect.replace(None).is_some();
        }
        if !showing || permission || active.is_none_or(|id| !self.passwords.prompts.contains_key(&id)) {
            freed |= self.passwords.prompt_rect.replace(None).is_some();
        }
        if freed {
            self.sync_occlusion();
        }
        layers
    }

    fn render_password_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let popup = self.passwords.popup.as_ref()?;
        let zoom = self.tabs.get(self.active)?.zoom;
        let theme = Theme::get(cx);
        // Pixels CSS → pixels de la fenêtre ; la liste reste dans la page.
        let scale = window.scale_factor();
        let area = self.active_page_rect();
        let (left, top) = (area.x as f32 / scale, area.y as f32 / scale);
        let (width, height) = (area.width as f32 / scale, area.height as f32 / scale);
        let rect = popup.focus.rect;
        let x = left + (rect.x * zoom).clamp(0., width);
        let (above, below) = ((rect.y * zoom).clamp(0., height), ((rect.y + rect.height) * zoom).clamp(0., height));
        // Sous le champ, ou au-dessus s'il est en bas de la page.
        let (y, anchor) = if height - below < 220. && above > height - below {
            (top + above - 4., Anchor::BottomLeft)
        } else {
            (top + below + 4., Anchor::TopLeft)
        };

        let mut panel = div()
            .w(px((rect.width * zoom).clamp(280., 380.)))
            .py(sp(6.))
            .flex()
            .flex_col()
            .child(
                div()
                    .px(sp(14.))
                    .py(sp(6.))
                    .flex()
                    .items_center()
                    .gap(sp(8.))
                    .child(icon(Icon::Key, ic(16.), theme.primary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .label_medium()
                            .text_color(theme.on_surface_variant)
                            .child(format!("TitanFox · {}", site::host_of(&popup.origin))),
                    ),
            );
        if site::is_insecure(&popup.origin) {
            panel = panel.child(
                div()
                    .px(sp(14.))
                    .pb(sp(6.))
                    .body_small()
                    .text_color(theme.error)
                    .child("Connexion non sécurisée : ce que vous envoyez peut être lu en chemin."),
            );
        }
        let mut list = div().id("password-popup-list").max_h(px(260.)).overflow_y_scroll().flex().flex_col();
        for (index, entry) in popup.entries.iter().enumerate() {
            let id = entry.id.clone();
            let name = if entry.username.is_empty() { "Sans identifiant".to_owned() } else { entry.username.clone() };
            let detail: SharedString = match &entry.other_host {
                Some(host) => format!("Autre adresse du site : {host}").into(),
                None => "••••••••".into(),
            };
            let glyph = if entry.other_host.is_some() { Icon::Info } else { Icon::Lock };
            list = list.child(
                Self::password_row(&theme, ("password-entry", index), glyph, name.into(), detail)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.fill_login(&id, window, cx))),
            );
        }
        if let Some(password) = &popup.suggestion {
            list = list.child(
                Self::password_row(
                    &theme,
                    ("password-strong", 0),
                    Icon::Shield,
                    "Utiliser ce mot de passe fort".into(),
                    SharedString::from(password.expose().to_owned()),
                )
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.use_strong_password(window, cx))),
            );
        }
        panel = panel.child(list).child(div().my(sp(4.)).h(px(1.)).w_full().bg(theme.outline_variant)).child(
            div()
                .id("password-manage")
                .h(sp(34.))
                .px(sp(14.))
                .flex()
                .items_center()
                .body_medium()
                .text_color(theme.on_surface_variant)
                .hover({
                    let hover = theme.hover(theme.on_surface);
                    move |style| style.bg(hover)
                })
                .child("Gérer les mots de passe…")
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        if this.take_clicked_popup(cx).is_some() {
                            this.show_page(InternalPage::Passwords, window, cx);
                        }
                    }),
                ),
        );
        let panel = self.floating(panel, self.passwords.popup_rect.clone(), window, cx);
        Some(
            deferred(
                anchored().position(point(px(x), px(y))).anchor(anchor).snap_to_window_with_margin(px(8.)).child(panel),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    pub(super) fn password_row(theme: &Theme, id: (&'static str, usize), glyph: Icon, title: SharedString, detail: SharedString) -> Stateful<Div> {
        let hover = theme.hover(theme.on_surface);
        div()
            .id(id)
            .px(sp(14.))
            .py(sp(6.))
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(12.))
            .hover(move |style| style.bg(hover))
            .child(icon(glyph, ic(18.), theme.on_surface_variant))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().truncate().body_medium().text_color(theme.on_surface).child(title))
                    .child(div().truncate().body_small().text_color(theme.on_surface_variant).child(detail)),
            )
    }

    /// « Enregistrer le mot de passe ? », sous la barre d'adresse.
    fn render_save_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.tabs.get(self.active)?.id;
        let prompt = self.passwords.prompts.get(&tab)?;
        let theme = Theme::get(cx);
        let updating = prompt.update.is_some();
        let panel = div()
            .w(px(470.))
            .p(sp(16.))
            .flex()
            .flex_col()
            .gap(sp(12.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(sp(12.))
                    .child(icon(Icon::Key, ic(24.), theme.primary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().title_small().child(if updating {
                                "Mettre à jour le mot de passe ?"
                            } else {
                                "Enregistrer le mot de passe ?"
                            }))
                            .child(
                                div().truncate().body_medium().text_color(theme.on_surface_variant).child(site::host_of(&prompt.origin)),
                            ),
                    ),
            )
            .child(
                div()
                    .h(sp(40.))
                    .px(sp(12.))
                    .flex()
                    .items_center()
                    .rounded(shape::SMALL)
                    .bg(theme.surface_container_high)
                    .body_medium()
                    .child(prompt.username.clone()),
            )
            .child(
                div()
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .child("•••••••• · chiffré dans le coffre de TitanFox"),
            )
            .children(prompt.error.clone().map(|error| div().body_small().text_color(theme.error).child(error)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(sp(8.))
                    .child(
                        text_button("password-never", "Jamais pour ce site", theme.primary)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.never_save(tab, cx))),
                    )
                    .child(
                        text_button("password-later", "Pas maintenant", theme.primary)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.close_save_prompt(tab, cx))),
                    )
                    .child(
                        filled_button("password-save", if updating { "Mettre à jour" } else { "Enregistrer" }, &theme)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.accept_save_prompt(tab, cx))),
                    ),
            );
        let panel = self.floating(panel, self.passwords.prompt_rect.clone(), window, cx);
        let position = self.suggest.bar_bounds.get().map_or(point(sp(120.), sp(92.)), |bar| {
            point(bar.origin.x, bar.origin.y + bar.size.height + sp(4.))
        });
        Some(
            deferred(anchored().position(position).anchor(Anchor::TopLeft).snap_to_window_with_margin(px(8.)).child(panel))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

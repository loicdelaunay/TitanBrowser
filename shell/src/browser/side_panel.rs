//! Panneau latéral gauche : pages web et PWA épinglées, mode pousser ou
//! par-dessus, affichage PC ou Mobile (tailles au choix + cadre téléphone),
//! maintien éveillé et mise en avant des notifications.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use gpui::{
    Anchor, AnyElement, Context, Div, Entity, Image, ImageFormat, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, Window, canvas, div, img, prelude::*, px, rgb,
};
use titanfox_ipc::{Rect, ShellMsg};

use super::chrome::to_physical;
use super::overlay::{MenuEntry, MenuItem, OverlayKind};
use super::{Browser, host_of};
use crate::assets::Icon;
use crate::omnibox::{self, Destination};
use crate::settings::{
    EngineKind, MobileSize, SidePanelEntry, SidePanelPlacement, SidePanelVisibility,
};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{chip, filled_button, icon, icon_button, segmented, switch, text_button};

/// Largeur du rail d'icônes à gauche.
pub(super) const SIDE_RAIL_WIDTH: f32 = 46.;

/// Ce que montre le tiroir du panneau latéral quand il est en état `Open`.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum SidePanelView {
    #[default]
    Web,
    Add,
    Config(u64),
}

/// État d'exécution d'un panneau latéral (non persisté).
#[derive(Clone, Debug)]
pub(super) struct PanelRuntime {
    pub in_engine: bool,
    pub current_url: String,
    pub live_title: String,
    pub loading: bool,
    pub can_go_back: bool,
    pub last_active: Instant,
    pub favicon: Option<Arc<Image>>,
    pub unread_count: u32,
    pub has_notification: bool,
}

impl PanelRuntime {
    fn new(url: String) -> Self {
        Self {
            in_engine: false,
            current_url: url,
            live_title: String::new(),
            loading: false,
            can_go_back: false,
            last_active: Instant::now(),
            favicon: None,
            unread_count: 0,
            has_notification: false,
        }
    }
}

/// État complet du panneau latéral dans une fenêtre [`Browser`].
pub(super) struct SidePanelState {
    pub view: SidePanelView,
    pub runtime: HashMap<u64, PanelRuntime>,
    /// Rectangle physique de la WebView du panneau.
    pub web_rect: Rc<Cell<Rect>>,
    /// Rectangle physique complet du tiroir en mode « par-dessus » (découpe la page principale).
    pub overlay_rect: Rc<Cell<Option<Rect>>>,
    /// Dernières dimensions transmises au moteur.
    pub sent_bounds: Option<(Rect, bool, Option<Rect>)>,
    /// Redimensionnement en cours du bord droit en mode PC.
    pub resizing: bool,
    /// Champs de saisie (ajout / édition d'un panneau).
    pub title_input: Entity<TextInput>,
    pub url_input: Entity<TextInput>,
    /// État du formulaire d'ajout (avant enregistrement).
    pub draft_mobile: bool,
    pub draft_mobile_size: MobileSize,
    pub draft_phone_frame: bool,
    pub draft_keep_awake: bool,
    pub draft_highlight_notifications: bool,
}

impl SidePanelState {
    pub fn new(window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let title_input = cx.new(|cx| TextInput::new("Nom (ex. WhatsApp, Discord…)", window, cx));
        let url_input = cx.new(|cx| TextInput::new("https://… adresse du site", window, cx));
        Self {
            view: SidePanelView::Web,
            runtime: HashMap::new(),
            web_rect: Rc::default(),
            overlay_rect: Rc::default(),
            sent_bounds: None,
            resizing: false,
            title_input,
            url_input,
            draft_mobile: false,
            draft_mobile_size: MobileSize::Standard,
            draft_phone_frame: false,
            draft_keep_awake: false,
            draft_highlight_notifications: true,
        }
    }
}

/// Extrait un compteur non lu en tête de titre (`(3) WhatsApp`, `[12] Discord`, `• Slack`).
pub(super) fn parse_unread_badge(title: &str) -> Option<u32> {
    let trimmed = title.trim_start();
    if let Some(rest) = trimmed.strip_prefix('(')
        && let Some((inside, _)) = rest.split_once(')')
    {
        let digits: String = inside.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>()
            && n > 0
        {
            return Some(n);
        }
    }
    if let Some(rest) = trimmed.strip_prefix('[')
        && let Some((inside, _)) = rest.split_once(']')
    {
        let digits: String = inside.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>()
            && n > 0
        {
            return Some(n);
        }
    }
    if trimmed.starts_with(['•', '●', '🔴', '*']) {
        return Some(1);
    }
    None
}

impl Browser {
    /// Visibilité courante du panneau latéral (masquée dans les fenêtres PWA / visionneuse).
    pub(super) fn side_panel_visibility(&self) -> SidePanelVisibility {
        if self.is_app() || matches!(self.mode, super::Mode::Viewer { .. }) {
            return SidePanelVisibility::Hidden;
        }
        self.settings().side_panel_visibility
    }

    /// Cycle en 3 états sur le bouton Sidepanel : Masqué → Icônes seules → Affiché → Masqué.
    pub(super) fn cycle_side_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = self.settings().side_panel_visibility.next();
        self.set_side_panel_visibility(next, window, cx);
    }

    pub(super) fn set_side_panel_visibility(
        &mut self,
        visibility: SidePanelVisibility,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let active_id = if visibility == SidePanelVisibility::Open {
            let current = self.settings().side_panel_active;
            let valid = current.filter(|id| self.settings().side_panels.iter().any(|p| p.id == *id));
            valid.or_else(|| self.settings().side_panels.first().map(|p| p.id))
        } else {
            self.settings().side_panel_active
        };
        self.update_settings(cx, |s| {
            s.side_panel_visibility = visibility;
            s.side_panel_active = active_id;
        });
        if visibility == SidePanelVisibility::Open {
            if let Some(id) = active_id {
                self.open_side_panel_entry(id, cx);
            } else {
                self.open_add_side_panel(window, cx);
            }
        } else {
            self.side_panel.overlay_rect.set(None);
            self.sync_side_panel_bounds();
        }
        cx.notify();
    }

    /// Résumé des notifications en attente dans les panneaux latéraux activés :
    /// `(somme des compteurs non lus, au moins une notification mise en avant)`.
    pub(super) fn side_panel_notification_summary(&self) -> (u32, bool) {
        let mut total = 0u32;
        let mut alert = false;
        for entry in &self.settings().side_panels {
            if !entry.highlight_notifications {
                continue;
            }
            if let Some(rt) = self.side_panel.runtime.get(&entry.id) {
                total = total.saturating_add(rt.unread_count);
                if rt.has_notification || rt.unread_count > 0 {
                    alert = true;
                }
            }
        }
        (total, alert)
    }

    /// Vrai si la WebView du panneau latéral doit être affichée.
    pub(super) fn shows_side_panel_web(&self) -> bool {
        self.visible
            && self.fullscreen.is_none()
            && self.install.is_none()
            && self.page_dialog.is_none()
            && self.rename_bookmark.is_none()
            && !self.media_session.is_asking()
            && self.engine_ready()
            && self.settings().engine == EngineKind::System
            && self.side_panel_visibility() == SidePanelVisibility::Open
            && self.side_panel.view == SidePanelView::Web
            && self.active_side_panel().is_some()
    }

    pub(super) fn active_side_panel(&self) -> Option<&SidePanelEntry> {
        let id = self.settings().side_panel_active?;
        self.settings().side_panels.iter().find(|p| p.id == id)
    }

    /// Transmet au moteur l'emplacement et la visibilité du panneau latéral.
    pub(super) fn sync_side_panel_bounds(&mut self) {
        let visible = self.shows_side_panel_web();
        let rect = self.side_panel.web_rect.get();
        let overlay_rect = if self.side_panel_visibility() == SidePanelVisibility::Open
            && self.settings().side_panel_placement == SidePanelPlacement::Overlay
            && self.fullscreen.is_none()
        {
            self.side_panel.overlay_rect.get()
        } else {
            None
        };
        let desired = (rect, visible, overlay_rect);
        if self.side_panel.sent_bounds != Some(desired) {
            self.side_panel.sent_bounds = Some(desired);
            self.send(ShellMsg::SetSidePanelBounds { rect, visible, overlay_rect });
        }
    }

    /// Démarre les panneaux marqués « Ne jamais mettre en veille » (et le panneau
    /// actif s'il est ouvert) lorsque le moteur est prêt.
    pub(super) fn start_side_panels_in_engine(&mut self) {
        if !self.engine_ready() || self.settings().engine != EngineKind::System {
            return;
        }
        let entries = self.settings().side_panels.clone();
        let active_open = (self.side_panel_visibility() == SidePanelVisibility::Open
            && self.side_panel.view == SidePanelView::Web)
            .then(|| self.settings().side_panel_active)
            .flatten();
        for entry in entries {
            let is_active = active_open == Some(entry.id);
            if is_active || entry.keep_awake {
                self.ensure_side_panel_in_engine(&entry, !is_active);
            }
        }
        if let Some(id) = active_open {
            self.send(ShellMsg::ActivateSidePanel { id });
        }
        self.sync_side_panel_bounds();
    }

    fn ensure_side_panel_in_engine(&mut self, entry: &SidePanelEntry, background: bool) {
        if !self.engine_ready() || self.settings().engine != EngineKind::System {
            return;
        }
        let rt = self
            .side_panel
            .runtime
            .entry(entry.id)
            .or_insert_with(|| PanelRuntime::new(entry.url.clone()));
        if rt.in_engine {
            return;
        }
        rt.in_engine = true;
        rt.loading = true;
        rt.last_active = Instant::now();
        self.send(ShellMsg::OpenSidePanel {
            id: entry.id,
            url: entry.url.clone(),
            mobile: entry.mobile,
            background,
        });
    }

    /// Ouvre et active le panneau latéral `id` sans le replier s'il est déjà ouvert.
    fn open_side_panel_entry(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(entry) = self.settings().side_panels.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.update_settings(cx, |s| {
            s.side_panel_visibility = SidePanelVisibility::Open;
            s.side_panel_active = Some(id);
        });
        self.side_panel.view = SidePanelView::Web;
        if let Some(rt) = self.side_panel.runtime.get_mut(&id) {
            rt.last_active = Instant::now();
            rt.has_notification = false;
        }
        self.ensure_side_panel_in_engine(&entry, false);
        self.send(ShellMsg::ActivateSidePanel { id });
        self.sync_side_panel_bounds();
        cx.notify();
    }

    /// Clic sur une icône du rail : ouvre le panneau, ou replie vers « Icônes seules »
    /// si ce même panneau était déjà affiché en vue Web.
    pub(super) fn activate_side_panel_entry(&mut self, id: u64, cx: &mut Context<Self>) {
        let was_open_same = self.side_panel_visibility() == SidePanelVisibility::Open
            && self.settings().side_panel_active == Some(id)
            && self.side_panel.view == SidePanelView::Web;
        if was_open_same {
            self.update_settings(cx, |s| s.side_panel_visibility = SidePanelVisibility::IconsOnly);
            self.side_panel.overlay_rect.set(None);
            self.sync_side_panel_bounds();
            cx.notify();
            return;
        }
        self.open_side_panel_entry(id, cx);
    }

    /// Met en veille les panneaux latéraux inactifs dont `keep_awake == false`.
    pub(super) fn hibernate_idle_side_panels(&mut self) -> bool {
        let minutes = self.settings().hibernate_after_minutes;
        if minutes == 0 {
            return false;
        }
        let limit = Duration::from_secs(u64::from(minutes) * 60);
        let now = Instant::now();
        let active_visible = self.shows_side_panel_web().then(|| self.settings().side_panel_active).flatten();
        let entries = self.settings().side_panels.clone();
        let mut changed = false;
        for entry in entries {
            if entry.keep_awake || active_visible == Some(entry.id) {
                continue;
            }
            if let Some(rt) = self.side_panel.runtime.get_mut(&entry.id)
                && rt.in_engine
                && now.duration_since(rt.last_active) >= limit
            {
                rt.in_engine = false;
                rt.loading = false;
                self.send(ShellMsg::CloseSidePanel { id: entry.id });
                changed = true;
            }
        }
        changed
    }

    /// Réception d'un changement d'état envoyé par le moteur pour un panneau latéral.
    pub(super) fn on_side_panel_state(
        &mut self,
        id: u64,
        url: Option<String>,
        title: Option<String>,
        loading: Option<bool>,
        can_go_back: Option<bool>,
    ) {
        let visible_now = self.shows_side_panel_web() && self.settings().side_panel_active == Some(id);
        let fallback_url = self
            .settings()
            .side_panels
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.url.clone())
            .unwrap_or_default();
        let rt = self
            .side_panel
            .runtime
            .entry(id)
            .or_insert_with(|| PanelRuntime::new(fallback_url));
        if let Some(url) = url {
            rt.current_url = url;
        }
        if let Some(title) = title {
            let new_badge = parse_unread_badge(&title).unwrap_or(0);
            if new_badge > rt.unread_count && !visible_now {
                rt.has_notification = true;
            }
            if new_badge > 0 || rt.unread_count > 0 {
                rt.unread_count = new_badge;
            }
            rt.live_title = title;
        }
        if let Some(loading) = loading {
            rt.loading = loading;
        }
        if let Some(back) = can_go_back {
            rt.can_go_back = back;
        }
    }

    /// Réception d'une notification / badge Web (`Notification`, `setAppBadge`).
    pub(super) fn on_side_panel_notify(&mut self, id: u64, count: Option<u32>) {
        let visible_now = self.shows_side_panel_web() && self.settings().side_panel_active == Some(id);
        let fallback_url = self
            .settings()
            .side_panels
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.url.clone())
            .unwrap_or_default();
        let rt = self
            .side_panel
            .runtime
            .entry(id)
            .or_insert_with(|| PanelRuntime::new(fallback_url));
        match count {
            Some(0) => {
                rt.unread_count = 0;
                rt.has_notification = false;
            },
            Some(n) => {
                if n > rt.unread_count && !visible_now {
                    rt.has_notification = true;
                }
                rt.unread_count = n;
            },
            None => {
                if !visible_now {
                    rt.has_notification = true;
                    rt.unread_count = rt.unread_count.max(1);
                }
            },
        }
    }

    pub(super) fn on_side_panel_favicon(&mut self, id: u64, png: Option<String>) {
        let bytes = png.and_then(|png| base64::engine::general_purpose::STANDARD.decode(png).ok());
        let image = bytes.as_ref().map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone())));
        let url = self
            .settings()
            .side_panels
            .iter()
            .find(|p| p.id == id)
            .map(|p| p.url.clone())
            .unwrap_or_default();
        let rt = self.side_panel.runtime.entry(id).or_insert_with(|| PanelRuntime::new(url.clone()));
        rt.favicon = image.clone();
        if let (Some(host), Some(bytes)) = (host_of(&url), bytes) {
            if !self.is_private() {
                let host = host.clone();
                self.write_later("icône", move |store| store.set_favicon(&host, &bytes, super::now()));
            }
            self.favicons.insert(host, image);
        }
    }

    // --- Formulaire d'ajout et de configuration ---------------------------

    pub(super) fn open_add_side_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(store) = &self.store
            && let Ok(apps) = store.apps()
        {
            self.page_data.apps = apps;
        }
        self.side_panel.view = SidePanelView::Add;
        self.side_panel.draft_mobile = false;
        self.side_panel.draft_mobile_size = MobileSize::Standard;
        self.side_panel.draft_phone_frame = false;
        self.side_panel.draft_keep_awake = false;
        self.side_panel.draft_highlight_notifications = true;
        self.side_panel.title_input.update(cx, |i, cx| i.set_text("", cx));
        self.side_panel.url_input.update(cx, |i, cx| {
            i.set_text("", cx);
            i.focus_and_select_all(window, cx);
        });
        self.update_settings(cx, |s| s.side_panel_visibility = SidePanelVisibility::Open);
        self.sync_side_panel_bounds();
        cx.notify();
    }

    pub(super) fn open_config_side_panel(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.settings().side_panels.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        self.side_panel.view = SidePanelView::Config(id);
        self.side_panel.title_input.update(cx, |i, cx| i.set_text(entry.title, cx));
        self.side_panel.url_input.update(cx, |i, cx| {
            i.set_text(entry.url, cx);
            let _ = window;
        });
        self.update_settings(cx, |s| {
            s.side_panel_visibility = SidePanelVisibility::Open;
            s.side_panel_active = Some(id);
        });
        self.sync_side_panel_bounds();
        cx.notify();
    }

    pub(super) fn on_side_panel_input_submit(&mut self, _: &Entity<TextInput>, event: &TextInputEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let TextInputEvent::Submit(_) = event {
            match self.side_panel.view {
                SidePanelView::Add => self.save_new_side_panel(cx),
                SidePanelView::Config(id) => self.save_config_side_panel(id, cx),
                SidePanelView::Web => {},
            }
        }
    }

    fn next_side_panel_id(&self) -> u64 {
        self.settings().side_panels.iter().map(|p| p.id).max().unwrap_or(0) + 1
    }

    /// Ajoute un panneau latéral à partir des champs brouillon courants.
    pub(super) fn add_side_panel_from_draft(
        &mut self,
        title: String,
        url: String,
        app_id: Option<i64>,
        cx: &mut Context<Self>,
    ) {
        let Some(Destination::Url(resolved)) = omnibox::resolve(&url, &self.settings().engines()) else {
            return;
        };
        let label = if title.trim().is_empty() {
            host_of(&resolved).unwrap_or_else(|| resolved.clone())
        } else {
            title.trim().to_owned()
        };
        let id = self.next_side_panel_id();
        let entry = SidePanelEntry {
            id,
            title: label,
            url: resolved,
            app_id,
            mobile: self.side_panel.draft_mobile,
            mobile_size: self.side_panel.draft_mobile_size,
            phone_frame: self.side_panel.draft_phone_frame,
            keep_awake: self.side_panel.draft_keep_awake,
            highlight_notifications: self.side_panel.draft_highlight_notifications,
            desktop_width: 460.,
        };
        self.update_settings(cx, |s| {
            s.side_panels.push(entry.clone());
            s.side_panel_active = Some(id);
            s.side_panel_visibility = SidePanelVisibility::Open;
        });
        self.side_panel.view = SidePanelView::Web;
        self.ensure_side_panel_in_engine(&entry, false);
        self.send(ShellMsg::ActivateSidePanel { id });
        self.sync_side_panel_bounds();
        cx.notify();
    }

    fn save_new_side_panel(&mut self, cx: &mut Context<Self>) {
        let url = self.side_panel.url_input.read(cx).text().trim().to_owned();
        if url.is_empty() {
            return;
        }
        let title = self.side_panel.title_input.read(cx).text().trim().to_owned();
        self.add_side_panel_from_draft(title, url, None, cx);
    }

    fn save_config_side_panel(&mut self, id: u64, cx: &mut Context<Self>) {
        let raw_url = self.side_panel.url_input.read(cx).text().trim().to_owned();
        let raw_title = self.side_panel.title_input.read(cx).text().trim().to_owned();
        let resolved_url = omnibox::resolve(&raw_url, &self.settings().engines()).and_then(|d| match d {
            Destination::Url(u) => Some(u),
            Destination::Internal(_) => None,
        });
        let mut url_changed = false;
        self.update_settings(cx, |s| {
            if let Some(entry) = s.side_panels.iter_mut().find(|p| p.id == id) {
                if let Some(u) = resolved_url.clone()
                    && u != entry.url
                {
                    entry.url = u;
                    url_changed = true;
                }
                if !raw_title.is_empty() {
                    entry.title = raw_title;
                }
            }
        });
        if url_changed {
            // Recrée la WebView sur la nouvelle URL.
            self.side_panel.runtime.remove(&id);
            self.send(ShellMsg::CloseSidePanel { id });
            if let Some(entry) = self.settings().side_panels.iter().find(|p| p.id == id).cloned() {
                self.ensure_side_panel_in_engine(&entry, false);
                self.send(ShellMsg::ActivateSidePanel { id });
            }
        }
        self.side_panel.view = SidePanelView::Web;
        self.sync_side_panel_bounds();
        cx.notify();
    }

    pub(super) fn remove_side_panel(&mut self, id: u64, cx: &mut Context<Self>) {
        self.side_panel.runtime.remove(&id);
        self.send(ShellMsg::CloseSidePanel { id });
        self.update_settings(cx, |s| {
            s.side_panels.retain(|p| p.id != id);
            if s.side_panel_active == Some(id) {
                s.side_panel_active = s.side_panels.first().map(|p| p.id);
                if s.side_panel_active.is_none() && s.side_panel_visibility == SidePanelVisibility::Open {
                    s.side_panel_visibility = SidePanelVisibility::IconsOnly;
                }
            }
        });
        self.side_panel.view = SidePanelView::Web;
        self.sync_side_panel_bounds();
        cx.notify();
    }

    pub(super) fn side_panel_item_menu(&mut self, id: u64) -> Vec<MenuEntry> {
        let Some(entry) = self.settings().side_panels.iter().find(|p| p.id == id).cloned() else {
            return Vec::new();
        };
        let open_url = entry.url.clone();
        vec![
            MenuItem::new("Ouvrir le panneau", move |this, _, cx| {
                this.open_side_panel_entry(id, cx);
            })
            .icon(Icon::DockToLeft)
            .into(),
            MenuItem::new("Actualiser", move |this, _, _| {
                this.send(ShellMsg::SidePanelReload { id });
            })
            .icon(Icon::Refresh)
            .into(),
            MenuItem::new("Ouvrir dans un onglet", move |this, window, cx| {
                this.open_url_in_new_tab(open_url.clone(), window, cx);
            })
            .icon(Icon::OpenInNew)
            .into(),
            MenuEntry::Separator,
            MenuItem::new("Configurer…", move |this, window, cx| {
                this.open_config_side_panel(id, window, cx);
            })
            .icon(Icon::Settings)
            .into(),
            MenuItem::new("Supprimer du panneau latéral", move |this, _, cx| {
                this.remove_side_panel(id, cx);
            })
            .icon(Icon::Delete)
            .into(),
        ]
    }

    /// Glisser le bord droit du panneau latéral en mode PC pour changer sa largeur.
    pub(super) fn drag_side_panel_resize(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.side_panel.resizing {
            return;
        }
        let Some(active_id) = self.settings().side_panel_active else { return };
        let new_width = (f32::from(event.position.x) - SIDE_RAIL_WIDTH).clamp(300., 920.);
        self.update_settings(cx, |s| {
            if let Some(entry) = s.side_panels.iter_mut().find(|p| p.id == active_id) {
                entry.desktop_width = new_width;
            }
        });
    }

    // --- Rendu ------------------------------------------------------------

    fn side_panel_icon(&mut self, entry: &SidePanelEntry) -> Option<Arc<Image>> {
        if let Some(rt) = self.side_panel.runtime.get(&entry.id)
            && let Some(img) = &rt.favicon
        {
            return Some(img.clone());
        }
        if let Some(app_id) = entry.app_id
            && let Some(app) = self.page_data.apps.iter().find(|a| a.id == app_id)
            && let Some(img) = crate::ui::png_image(&app.icon_png)
        {
            return Some(img);
        }
        self.favicon_for(&entry.url)
    }

    /// Rail d'icônes sur le bord gauche (affiché en mode `IconsOnly` et `Open`).
    pub(super) fn render_side_panel_rail(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let panels = self.settings().side_panels.clone();
        let is_open = self.side_panel_visibility() == SidePanelVisibility::Open;
        let active_id = is_open.then(|| self.settings().side_panel_active).flatten();
        let hover = theme.hover(theme.on_surface);

        let mut list = div()
            .id("side-rail-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .gap(sp(6.))
            .py(sp(6.));
        for entry in panels {
            let id = entry.id;
            let active = active_id == Some(id) && self.side_panel.view == SidePanelView::Web;
            let rt = self.side_panel.runtime.get(&id).cloned();
            let unread = if entry.highlight_notifications {
                rt.as_ref().map_or(0, |r| r.unread_count)
            } else {
                0
            };
            let has_alert = entry.highlight_notifications
                && rt.as_ref().is_some_and(|r| r.has_notification || r.unread_count > 0);
            let icon_img = self.side_panel_icon(&entry);
            let tip = if unread > 0 {
                format!("{} ({unread}) — clic droit : options", entry.title)
            } else {
                format!("{} — clic droit : options", entry.title)
            };

            let badge = has_alert.then(|| {
                let text = if unread > 99 {
                    "99+".into()
                } else if unread > 0 {
                    unread.to_string()
                } else {
                    String::new()
                };
                div()
                    .absolute()
                    .top(px(-2.))
                    .right(px(-2.))
                    .min_w(if text.is_empty() { px(10.) } else { px(16.) })
                    .h(if text.is_empty() { px(10.) } else { px(16.) })
                    .px(if text.is_empty() { px(0.) } else { px(4.) })
                    .rounded_full()
                    .bg(theme.error)
                    .text_color(gpui::white())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.))
                    .child(text)
            });

            let awake_dot = (entry.keep_awake && !has_alert).then(|| {
                div()
                    .absolute()
                    .bottom(px(1.))
                    .right(px(1.))
                    .size(px(7.))
                    .rounded_full()
                    .bg(theme.primary)
            });

            let mut btn = div()
                .id(("side-rail-item", id))
                .relative()
                .size(sp(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(shape::MEDIUM)
                .cursor_pointer()
                .tooltip(crate::ui::tooltip(tip))
                .on_click(cx.listener(move |this, _, _, cx| this.activate_side_panel_entry(id, cx)))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                        this.open_overlay(OverlayKind::SidePanelItem(id), event.position, Anchor::TopLeft, cx);
                    }),
                )
                .child(match icon_img {
                    Some(image) => img(image).size(ic(20.)).rounded(px(4.)).into_any_element(),
                    None => icon(
                        if entry.app_id.is_some() { Icon::Apps } else { Icon::Public },
                        ic(20.),
                        if active { theme.on_secondary_container } else { theme.on_surface_variant },
                    )
                    .into_any_element(),
                })
                .children(badge)
                .children(awake_dot);

            btn = if active {
                btn.bg(theme.secondary_container)
            } else if has_alert {
                btn.bg(theme.error.opacity(0.16))
                    .border_1()
                    .border_color(theme.error.opacity(0.7))
                    .hover(move |s| s.bg(hover))
            } else {
                btn.hover(move |s| s.bg(hover))
            };
            list = list.child(btn);
        }

        let add_active = is_open && self.side_panel.view == SidePanelView::Add;
        let add_btn = div()
            .id("side-rail-add")
            .size(sp(36.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .when(add_active, |s| s.bg(theme.secondary_container))
            .when(!add_active, |s| s.hover(move |st| st.bg(hover)))
            .tooltip(crate::ui::tooltip("Ajouter un site ou une PWA au panneau latéral"))
            .on_click(cx.listener(|this, _, window, cx| this.open_add_side_panel(window, cx)))
            .child(icon(Icon::Add, ic(20.), if add_active { theme.on_secondary_container } else { theme.on_surface_variant }));

        div()
            .w(px(SIDE_RAIL_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .pb(sp(8.))
            .border_r_1()
            .border_color(theme.outline_variant.opacity(0.4))
            .bg(theme.surface_container)
            .child(list)
            .child(add_btn)
    }

    /// Largeur logique souhaitée du tiroir selon la vue et le mode PC / Mobile.
    fn side_panel_drawer_width(&self) -> Pixels {
        match self.side_panel.view {
            SidePanelView::Add | SidePanelView::Config(_) => px(380.),
            SidePanelView::Web => {
                let Some(entry) = self.active_side_panel() else { return px(380.) };
                if entry.mobile {
                    let (mw, _) = entry.mobile_size.dimensions();
                    if entry.phone_frame {
                        px(mw + 48.)
                    } else {
                        px(mw)
                    }
                } else {
                    px(entry.desktop_width.clamp(300., 920.))
                }
            },
        }
    }

    /// Tiroir principal du panneau latéral (en mode `Push` ou `Overlay`).
    pub(super) fn render_side_panel_drawer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let width = self.side_panel_drawer_width();
        let placement = self.settings().side_panel_placement;
        let is_overlay = placement == SidePanelPlacement::Overlay;

        let body: AnyElement = match self.side_panel.view {
            SidePanelView::Add => self.render_side_panel_add(cx).into_any_element(),
            SidePanelView::Config(id) => self.render_side_panel_config(id, cx).into_any_element(),
            SidePanelView::Web => self.render_side_panel_web(window, cx).into_any_element(),
        };

        let can_resize = self.side_panel.view == SidePanelView::Web
            && self.active_side_panel().is_some_and(|e| !e.mobile);
        let resize_handle = can_resize.then(|| {
            let hover = theme.primary.opacity(0.35);
            div()
                .id("side-panel-resize")
                .w(px(5.))
                .h_full()
                .flex_none()
                .cursor_col_resize()
                .hover(move |s| s.bg(hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, _| {
                        this.side_panel.resizing = true;
                    }),
                )
        });

        let scale = window.scale_factor();
        let overlay_slot = self.side_panel.overlay_rect.clone();
        let browser = cx.entity();

        let mut drawer = div()
            .relative()
            .occlude()
            .w(width)
            .h_full()
            .flex_none()
            .flex()
            .bg(theme.surface_container_low)
            .border_r_1()
            .border_color(theme.outline_variant.opacity(0.6))
            .when(is_overlay, |s| s.shadow_lg())
            .child(div().flex_1().min_w_0().h_full().flex().flex_col().child(body))
            .children(resize_handle);

        if is_overlay {
            drawer = drawer.child(
                canvas(
                    move |bounds, _, cx| {
                        let rect = Some(to_physical(bounds, scale));
                        if overlay_slot.replace(rect) != rect {
                            browser.update(cx, |this, _| this.sync_side_panel_bounds());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        } else if self.side_panel.overlay_rect.replace(None).is_some() {
            self.sync_side_panel_bounds();
        }
        drawer
    }

    fn render_side_panel_web(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let Some(entry) = self.active_side_panel().cloned() else {
            return self.render_side_panel_add(cx);
        };
        let id = entry.id;
        let rt = self.side_panel.runtime.get(&id).cloned();
        let can_back = rt.as_ref().is_some_and(|r| r.can_go_back);
        let live_title = rt
            .as_ref()
            .map(|r| r.live_title.trim().to_owned())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| entry.title.clone());
        let open_url = rt
            .as_ref()
            .map(|r| r.current_url.clone())
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| entry.url.clone());
        let placement = self.settings().side_panel_placement;
        let is_overlay = placement == SidePanelPlacement::Overlay;

        let header = div()
            .h(sp(40.))
            .px(sp(6.))
            .flex_none()
            .flex()
            .items_center()
            .gap(sp(2.))
            .border_b_1()
            .border_color(theme.outline_variant.opacity(0.4))
            .bg(theme.surface_container)
            .child(
                icon_button("sp-back", Icon::ArrowBack, &theme)
                    .size(sp(28.))
                    .opacity(if can_back { 1.0 } else { 0.35 })
                    .tooltip(crate::ui::tooltip("Précédente"))
                    .on_click(cx.listener(move |this, _, _, _| {
                        if can_back {
                            this.send(ShellMsg::SidePanelBack { id });
                        }
                    })),
            )
            .child(
                icon_button("sp-reload", Icon::Refresh, &theme)
                    .size(sp(28.))
                    .tooltip(crate::ui::tooltip("Actualiser"))
                    .on_click(cx.listener(move |this, _, _, _| {
                        this.send(ShellMsg::SidePanelReload { id });
                    })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(sp(4.))
                    .truncate()
                    .label_large()
                    .text_color(theme.on_surface)
                    .child(live_title),
            )
            .child(
                icon_button(
                    "sp-mobile-toggle",
                    if entry.mobile { Icon::Smartphone } else { Icon::DesktopWindows },
                    &theme,
                )
                .size(sp(28.))
                .tooltip(crate::ui::tooltip(if entry.mobile {
                    "Affichage Mobile (clic : passer en affichage PC)"
                } else {
                    "Affichage PC (clic : passer en affichage Mobile)"
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next_mobile = !entry.mobile;
                    this.update_settings(cx, |s| {
                        if let Some(p) = s.side_panels.iter_mut().find(|p| p.id == id) {
                            p.mobile = next_mobile;
                        }
                    });
                    this.send(ShellMsg::ConfigureSidePanel { id, mobile: next_mobile });
                    this.sync_side_panel_bounds();
                })),
            )
            .child(
                icon_button(
                    "sp-placement",
                    if is_overlay { Icon::Layers } else { Icon::DockToLeft },
                    &theme,
                )
                .size(sp(28.))
                .tooltip(crate::ui::tooltip(if is_overlay {
                    "Mode : par-dessus la page (clic : pousser le contenu)"
                } else {
                    "Mode : pousse le contenu (clic : afficher par-dessus)"
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let next = if is_overlay { SidePanelPlacement::Push } else { SidePanelPlacement::Overlay };
                    this.update_settings(cx, |s| s.side_panel_placement = next);
                    if next == SidePanelPlacement::Push {
                        this.side_panel.overlay_rect.set(None);
                    }
                    this.sync_side_panel_bounds();
                })),
            )
            .child(
                icon_button("sp-config", Icon::Settings, &theme)
                    .size(sp(28.))
                    .tooltip(crate::ui::tooltip("Configurer ce panneau (PC/Mobile, cadre, veille, notifications)"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_config_side_panel(id, window, cx);
                    })),
            )
            .child(
                icon_button("sp-open-tab", Icon::OpenInNew, &theme)
                    .size(sp(28.))
                    .tooltip(crate::ui::tooltip("Ouvrir dans un onglet"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_url_in_new_tab(open_url.clone(), window, cx);
                    })),
            )
            .child(
                icon_button("sp-close", Icon::Close, &theme)
                    .size(sp(28.))
                    .tooltip(crate::ui::tooltip("Replier vers les icônes"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.set_side_panel_visibility(SidePanelVisibility::IconsOnly, window, cx);
                    })),
            );

        if self.settings().engine != EngineKind::System {
            return div().size_full().flex().flex_col().child(header).child(
                div()
                    .flex_1()
                    .p(sp(20.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(sp(12.))
                    .text_center()
                    .child(icon(Icon::Web, ic(36.), theme.primary))
                    .child(div().title_small().child("Moteur WebView2 requis"))
                    .child(
                        div()
                            .body_small()
                            .text_color(theme.on_surface_variant)
                            .child("Le panneau latéral web fonctionne avec le moteur « WebView du système » (Réglages › Performance › Moteur de rendu)."),
                    ),
            );
        }

        let scale = window.scale_factor();
        let web_rect_slot = self.side_panel.web_rect.clone();
        let browser = cx.entity();
        let web_canvas = div().size_full().bg(theme.surface).child(
            canvas(
                move |bounds, _, cx| {
                    let rect = to_physical(bounds, scale);
                    if web_rect_slot.replace(rect) != rect {
                        browser.update(cx, |this, _| this.sync_side_panel_bounds());
                    }
                },
                |_, _, _, _| {},
            )
            .size_full(),
        );

        let content: AnyElement = if entry.mobile && entry.phone_frame {
            let (mw, mh) = entry.mobile_size.dimensions();
            let clock = jiff::ZonedDateTime::now().strftime("%H:%M").to_string();
            let phone = div()
                .w(px(mw + 20.))
                .h_full()
                .max_h(px(mh + 64.))
                .p(px(10.))
                .rounded(px(34.))
                .bg(rgb(0x14171D))
                .border_2()
                .border_color(rgb(0x3B404C))
                .shadow_lg()
                .flex()
                .flex_col()
                .child(
                    // Barre de statut + encoche Dynamic Island.
                    div()
                        .h(px(28.))
                        .px(px(14.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_between()
                        .text_color(rgb(0xE8EAED))
                        .label_small()
                        .child(clock)
                        .child(div().w(px(84.)).h(px(20.)).rounded_full().bg(rgb(0x050608)))
                        .child(div().flex().items_center().gap(px(4.)).child("5G").child("▮")),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .rounded(px(20.))
                        .overflow_hidden()
                        .child(web_canvas),
                )
                .child(
                    // Barre d'accueil en bas du téléphone.
                    div()
                        .h(px(18.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().w(px(108.)).h(px(4.)).rounded_full().bg(rgb(0x6E7380))),
                );
            div()
                .flex_1()
                .min_h_0()
                .p(sp(12.))
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.surface_container_low)
                .child(phone)
                .into_any_element()
        } else {
            div().flex_1().min_h_0().w_full().child(web_canvas).into_any_element()
        };

        div().size_full().flex().flex_col().child(header).child(content)
    }

    fn render_side_panel_add(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let current_tab = self.tabs.get(self.active).filter(|t| t.is_web() && super::is_web_url(&t.url));
        let current_tab_info = current_tab.map(|t| (t.display_title(), t.url.clone()));
        let apps = self.page_data.apps.clone();
        let draft_mobile = self.side_panel.draft_mobile;
        let draft_size = self.side_panel.draft_mobile_size;
        let draft_frame = self.side_panel.draft_phone_frame;
        let draft_awake = self.side_panel.draft_keep_awake;
        let draft_notif = self.side_panel.draft_highlight_notifications;

        let header = div()
            .h(sp(40.))
            .px(sp(12.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(theme.outline_variant.opacity(0.4))
            .bg(theme.surface_container)
            .child(div().title_small().child("Ajouter un panneau latéral"))
            .child(icon_button("sp-add-close", Icon::Close, &theme).size(sp(28.)).on_click(cx.listener(
                |this, _, window, cx| {
                    if this.active_side_panel().is_some() {
                        this.side_panel.view = SidePanelView::Web;
                        this.sync_side_panel_bounds();
                        cx.notify();
                    } else {
                        this.set_side_panel_visibility(SidePanelVisibility::IconsOnly, window, cx);
                    }
                },
            )));

        let mut body = div()
            .id("sp-add-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(sp(14.))
            .flex()
            .flex_col()
            .gap(sp(14.));

        if let Some((tab_title, tab_url)) = current_tab_info {
            let (t_clone, u_clone) = (tab_title.clone(), tab_url.clone());
            body = body.child(
                div()
                    .p(sp(10.))
                    .rounded(shape::MEDIUM)
                    .bg(theme.surface_container)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(sp(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().label_medium().text_color(theme.primary).child("Onglet actuel"))
                            .child(div().truncate().body_small().child(tab_title)),
                    )
                    .child(
                        filled_button("sp-add-current", "Ajouter", &theme).on_click(cx.listener(move |this, _, _, cx| {
                            this.add_side_panel_from_draft(t_clone.clone(), u_clone.clone(), None, cx);
                        })),
                    ),
            );
        }

        let input_box = |input: Entity<TextInput>| {
            div()
                .h(sp(36.))
                .px(sp(10.))
                .flex()
                .items_center()
                .rounded(shape::SMALL)
                .bg(theme.surface_container)
                .border_1()
                .border_color(theme.outline_variant)
                .body_medium()
                .child(input)
        };

        let mode_picker = segmented(
            "sp-draft-mode",
            &[(false, "PC"), (true, "Mobile")],
            draft_mobile,
            &theme,
            Self::setter(cx, |this, mobile, _, cx| {
                this.side_panel.draft_mobile = mobile;
                cx.notify();
            }),
        );

        let mut mobile_opts = div().flex().flex_col().gap(sp(8.));
        if draft_mobile {
            let mut sizes = div().flex().flex_wrap().gap(sp(6.));
            for (idx, (sz, label)) in MobileSize::ALL.iter().copied().enumerate() {
                sizes = sizes.child(chip(("sp-draft-sz", idx), label, draft_size == sz, &theme).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.side_panel.draft_mobile_size = sz;
                        cx.notify();
                    },
                )));
            }
            mobile_opts = mobile_opts.child(sizes).child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().body_medium().child("Cadre du téléphone"))
                    .child(switch("sp-draft-frame", draft_frame, &theme).on_click(cx.listener(|this, _, _, cx| {
                        this.side_panel.draft_phone_frame = !this.side_panel.draft_phone_frame;
                        cx.notify();
                    }))),
            );
        }

        body = body
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(sp(8.))
                    .child(div().label_medium().text_color(theme.on_surface_variant).child("Site web"))
                    .child(input_box(self.side_panel.url_input.clone()))
                    .child(input_box(self.side_panel.title_input.clone())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().body_medium().child("Affichage"))
                    .child(mode_picker),
            )
            .children(draft_mobile.then_some(mobile_opts))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().body_medium().child("Empêcher la mise en veille"))
                    .child(switch("sp-draft-awake", draft_awake, &theme).on_click(cx.listener(|this, _, _, cx| {
                        this.side_panel.draft_keep_awake = !this.side_panel.draft_keep_awake;
                        cx.notify();
                    }))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().body_medium().child("Mettre en avant les notifications"))
                    .child(switch("sp-draft-notif", draft_notif, &theme).on_click(cx.listener(|this, _, _, cx| {
                        this.side_panel.draft_highlight_notifications = !this.side_panel.draft_highlight_notifications;
                        cx.notify();
                    }))),
            )
            .child(
                div().flex().justify_end().child(
                    filled_button("sp-save-new", "Enregistrer le panneau", &theme)
                        .on_click(cx.listener(|this, _, _, cx| this.save_new_side_panel(cx))),
                ),
            );

        if !apps.is_empty() {
            let mut app_list = div().flex().flex_col().gap(sp(6.));
            for app in apps {
                let (app_id, name, url) = (app.id, app.name.clone(), app.start_url.clone());
                let image = crate::ui::png_image(&app.icon_png);
                app_list = app_list.child(
                    div()
                        .id(("sp-add-pwa", app_id as u64))
                        .h(sp(42.))
                        .px(sp(10.))
                        .rounded(shape::SMALL)
                        .bg(theme.surface_container)
                        .flex()
                        .items_center()
                        .gap(sp(10.))
                        .child(match image {
                            Some(im) => img(im).size(ic(20.)).rounded(px(4.)).into_any_element(),
                            None => icon(Icon::Apps, ic(20.), theme.primary).into_any_element(),
                        })
                        .child(div().flex_1().min_w_0().truncate().body_medium().child(name.clone()))
                        .child(
                            text_button(("sp-pwa-btn", app_id as u64), "Ajouter", theme.primary).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    this.add_side_panel_from_draft(name.clone(), url.clone(), Some(app_id), cx);
                                }),
                            ),
                        ),
                );
            }
            body = body
                .child(div().h(px(1.)).w_full().bg(theme.outline_variant))
                .child(div().label_medium().text_color(theme.on_surface_variant).child("Applications web (PWA) installées"))
                .child(app_list);
        }

        div().size_full().flex().flex_col().child(header).child(body)
    }

    fn render_side_panel_config(&mut self, id: u64, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let Some(entry) = self.settings().side_panels.iter().find(|p| p.id == id).cloned() else {
            self.side_panel.view = SidePanelView::Web;
            return div();
        };
        let placement = self.settings().side_panel_placement;

        let header = div()
            .h(sp(40.))
            .px(sp(12.))
            .flex_none()
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(theme.outline_variant.opacity(0.4))
            .bg(theme.surface_container)
            .child(div().title_small().child("Configurer le panneau"))
            .child(icon_button("sp-cfg-back", Icon::Close, &theme).size(sp(28.)).on_click(cx.listener(
                move |this, _, _, cx| this.save_config_side_panel(id, cx),
            )));

        let input_box = |input: Entity<TextInput>| {
            div()
                .h(sp(36.))
                .px(sp(10.))
                .flex()
                .items_center()
                .rounded(shape::SMALL)
                .bg(theme.surface_container)
                .border_1()
                .border_color(theme.outline_variant)
                .body_medium()
                .child(input)
        };

        let mode_picker = segmented(
            "sp-cfg-mode",
            &[(false, "PC"), (true, "Mobile")],
            entry.mobile,
            &theme,
            Self::setter(cx, move |this, mobile, _, cx| {
                this.update_settings(cx, |s| {
                    if let Some(p) = s.side_panels.iter_mut().find(|p| p.id == id) {
                        p.mobile = mobile;
                    }
                });
                this.send(ShellMsg::ConfigureSidePanel { id, mobile });
                this.sync_side_panel_bounds();
            }),
        );

        let placement_picker = segmented(
            "sp-cfg-placement",
            &[(SidePanelPlacement::Push, "Pousser"), (SidePanelPlacement::Overlay, "Par-dessus")],
            placement,
            &theme,
            Self::setter(cx, |this, place, _, cx| {
                this.update_settings(cx, |s| s.side_panel_placement = place);
                if place == SidePanelPlacement::Push {
                    this.side_panel.overlay_rect.set(None);
                }
                this.sync_side_panel_bounds();
            }),
        );

        let mut mobile_section = div().flex().flex_col().gap(sp(10.));
        if entry.mobile {
            let mut sizes = div().flex().flex_wrap().gap(sp(6.));
            for (idx, (sz, label)) in MobileSize::ALL.iter().copied().enumerate() {
                sizes = sizes.child(chip(("sp-cfg-sz", idx), label, entry.mobile_size == sz, &theme).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.update_settings(cx, |s| {
                            if let Some(p) = s.side_panels.iter_mut().find(|p| p.id == id) {
                                p.mobile_size = sz;
                            }
                        });
                        this.sync_side_panel_bounds();
                    },
                )));
            }
            mobile_section = mobile_section
                .child(div().label_medium().text_color(theme.on_surface_variant).child("Taille du mobile"))
                .child(sizes)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().body_medium().child("Cadre du téléphone"))
                        .child(switch("sp-cfg-frame", entry.phone_frame, &theme).on_click(cx.listener(move |this, _, _, cx| {
                            this.update_settings(cx, |s| {
                                if let Some(p) = s.side_panels.iter_mut().find(|p| p.id == id) {
                                    p.phone_frame = !p.phone_frame;
                                }
                            });
                            this.sync_side_panel_bounds();
                        }))),
                );
        } else {
            let mut widths = div().flex().flex_wrap().gap(sp(6.));
            for (idx, w) in [380.0f32, 460., 560., 680.].into_iter().enumerate() {
                let selected = (entry.desktop_width - w).abs() < 25.;
                widths = widths.child(chip(("sp-cfg-w", idx), format!("{} px", w as i32), selected, &theme).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.update_settings(cx, |s| {
                            if let Some(p) = s.side_panels.iter_mut().find(|p| p.id == id) {
                                p.desktop_width = w;
                            }
                        });
                        this.sync_side_panel_bounds();
                    }),
                ));
            }
            mobile_section = mobile_section
                .child(div().label_medium().text_color(theme.on_surface_variant).child("Largeur en mode PC"))
                .child(widths);
        }

        let body = div()
            .id("sp-cfg-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p(sp(14.))
            .flex()
            .flex_col()
            .gap(sp(14.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(sp(8.))
                    .child(div().label_medium().text_color(theme.on_surface_variant).child("Nom et adresse"))
                    .child(input_box(self.side_panel.title_input.clone()))
                    .child(input_box(self.side_panel.url_input.clone())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().body_medium().child("Affichage"))
                    .child(mode_picker),
            )
            .child(mobile_section)
            .child(div().h(px(1.)).w_full().bg(theme.outline_variant))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().body_medium().child("Ouverture"))
                    .child(placement_picker),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(sp(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().body_medium().child("Empêcher la mise en veille"))
                            .child(
                                div()
                                    .body_small()
                                    .text_color(theme.on_surface_variant)
                                    .child("Garde la page active en arrière-plan même repliée."),
                            ),
                    )
                    .child(switch("sp-cfg-awake", entry.keep_awake, &theme).on_click(cx.listener(move |this, _, _, cx| {
                        let mut now_awake = false;
                        this.update_settings(cx, |s| {
                            if let Some(p) = s.side_panels.iter_mut().find(|p| p.id == id) {
                                p.keep_awake = !p.keep_awake;
                                now_awake = p.keep_awake;
                            }
                        });
                        if now_awake
                            && let Some(e) = this.settings().side_panels.iter().find(|p| p.id == id).cloned()
                        {
                            this.ensure_side_panel_in_engine(&e, false);
                        }
                    }))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(sp(8.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().body_medium().child("Mettre en avant les notifications"))
                            .child(
                                div()
                                    .body_small()
                                    .text_color(theme.on_surface_variant)
                                    .child("Affiche un badge sur l'icône et le bouton du panneau."),
                            ),
                    )
                    .child(switch("sp-cfg-notif", entry.highlight_notifications, &theme).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.update_settings(cx, |s| {
                                if let Some(p) = s.side_panels.iter_mut().find(|p| p.id == id) {
                                    p.highlight_notifications = !p.highlight_notifications;
                                }
                            });
                        },
                    ))),
            )
            .child(div().h(px(1.)).w_full().bg(theme.outline_variant))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        text_button("sp-cfg-delete", "Supprimer", theme.error)
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_side_panel(id, cx))),
                    )
                    .child(
                        filled_button("sp-cfg-done", "Terminer", &theme)
                            .on_click(cx.listener(move |this, _, _, cx| this.save_config_side_panel(id, cx))),
                    ),
            );

        div().size_full().flex().flex_col().child(header).child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_unread_notification_titles() {
        assert_eq!(parse_unread_badge("(3) WhatsApp"), Some(3));
        assert_eq!(parse_unread_badge("(12) Discord | #general"), Some(12));
        assert_eq!(parse_unread_badge("(99+) Gmail"), Some(99));
        assert_eq!(parse_unread_badge("[5] Messages"), Some(5));
        assert_eq!(parse_unread_badge("• Slack"), Some(1));
        assert_eq!(parse_unread_badge("YouTube"), None);
        assert_eq!(parse_unread_badge("(0) Inbox"), None);
    }
}

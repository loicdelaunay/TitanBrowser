//! Menus et panneaux flottants (menu principal, menus contextuels, listes de
//! favoris, bloqueur, listes `<select>`).
//!
//! La page web est dessinée par le moteur dans sa propre fenêtre, posée sur
//! celle du shell : un menu dessiné par le shell serait caché par la page.
//! Chaque panneau mesure donc sa place à chaque image, et le moteur découpe
//! sa fenêtre à cet endroit (`ShellMsg::SetOcclusion`).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Anchor, Bounds, ClickEvent, Context, Div, Image, MouseButton, Pixels, Point, SharedString, Stateful,
    Window, anchored, canvas, deferred, div, img, prelude::*, px,
};
use titanfox_ipc::{PageMenuEntry, PageOption, Rect, ShellMsg, TabId};

use super::bookmarks_bar::Slot;
use super::Browser;
use super::chrome::to_physical;
use crate::assets::Icon;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::icon;

/// Action d'une entrée de menu.
pub(super) type Handler = Rc<dyn Fn(&mut Browser, &mut Window, &mut Context<Browser>)>;

pub(super) struct MenuItem {
    label: SharedString,
    icon: Option<Icon>,
    image: Option<Arc<Image>>,
    shortcut: Option<SharedString>,
    enabled: bool,
    checked: Option<bool>,
    /// Interrupteur à droite, l'icône restant à gauche.
    toggled: Option<bool>,
    /// Reste visible sous la liste quand elle défile.
    pinned: bool,
    /// Ouvre un sous-niveau (flèche à droite, le menu reste ouvert).
    submenu: bool,
    /// Le menu reste ouvert après un clic.
    keep_open: bool,
    action: Handler,
    /// Action secondaire (clic molette ou Ctrl+clic : ouvrir en arrière-plan).
    background_action: Option<Handler>,
    /// Favori ou dossier de la liste : se glisse et reçoit les autres.
    slot: Option<Slot>,
    /// Clic droit.
    context_action: Option<Handler>,
}

impl MenuItem {
    pub fn new(
        label: impl Into<SharedString>,
        action: impl Fn(&mut Browser, &mut Window, &mut Context<Browser>) + 'static,
    ) -> Self {
        Self {
            label: label.into(),
            icon: None,
            image: None,
            shortcut: None,
            enabled: true,
            checked: None,
            toggled: None,
            pinned: false,
            submenu: false,
            keep_open: false,
            action: Rc::new(action),
            background_action: None,
            slot: None,
            context_action: None,
        }
    }

    pub fn slot(mut self, slot: Slot) -> Self {
        self.slot = Some(slot);
        self
    }

    pub fn context(mut self, action: impl Fn(&mut Browser, &mut Window, &mut Context<Browser>) + 'static) -> Self {
        self.context_action = Some(Rc::new(action));
        self
    }

    pub fn background(
        mut self,
        action: impl Fn(&mut Browser, &mut Window, &mut Context<Browser>) + 'static,
    ) -> Self {
        self.background_action = Some(Rc::new(action));
        self
    }

    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn image(mut self, image: Option<Arc<Image>>) -> Self {
        self.image = image;
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<SharedString>) -> Self {
        self.shortcut = Some(shortcut.into());
        self
    }

    /// Raccourci de la table commune, s'il y en a un.
    pub fn keys(mut self, keys: Option<String>) -> Self {
        self.shortcut = keys.map(Into::into);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = Some(checked);
        self
    }

    pub fn toggled(mut self, on: bool) -> Self {
        self.toggled = Some(on);
        self
    }

    pub fn submenu(mut self) -> Self {
        self.submenu = true;
        self.keep_open = true;
        self
    }

    /// Ligne qui ramène au niveau précédent (le menu reste ouvert).
    pub fn back(mut self) -> Self {
        self.keep_open = true;
        self.pinned = true;
        self
    }
}

pub(super) enum MenuEntry {
    Item(MenuItem),
    Separator,
    Header(SharedString),
    /// Ligne dessinée sur mesure (zoom, thème).
    Custom(AnyElement),
}

impl From<MenuItem> for MenuEntry {
    fn from(item: MenuItem) -> Self {
        MenuEntry::Item(item)
    }
}

/// Sous-menus du menu « ⋮ ».
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Submenu {
    Tabs,
    Bookmarks,
    Extensions,
    Page,
    View,
    Profiles,
}

/// Ce qu'affiche le panneau ouvert.
pub(super) enum OverlayKind {
    /// Menu du bouton Réglages, à sa racine ou dans un de ses sous-menus.
    AppMenu(Option<Submenu>),
    /// Bloqueur de publicités de l'onglet actif.
    Adblock,
    /// Panneau du module Mode sombre / anti-flashs blancs.
    DarkMode,
    /// Menu contextuel d'un onglet.
    Tab(TabId),
    /// Menu contextuel d'un favori de la barre.
    Bookmark(i64),
    /// Menu contextuel du fond de la barre de favoris.
    BarBackground,
    /// Contenu d'un dossier de favoris (dossier affiché, dossier de départ).
    Folder { path: String, root: String },
    /// Favoris de la barre qui n'y tiennent pas.
    Overflow { from: usize },
    /// Menu contextuel d'une page web.
    Page(PageMenu),
    /// Liste `<select>` d'une page web.
    Select(SelectPopup),
    /// Panneau du cadenas : connexion et autorisations du site.
    Site,
    /// Clic droit sur Actualiser ; `confirm` : confirmation de l'effacement
    /// des données du site.
    Reload { confirm: bool },
    /// Derniers téléchargements.
    Downloads,
    Activities,
    /// Panneau des extensions installées (ouverture et épinglage).
    Extensions,
    /// Menu contextuel d'une extension épinglée dans la barre d'outils.
    ExtensionItem(String),
    /// Menu contextuel d'une icône du panneau latéral.
    SidePanelItem(u64),
    /// Menu « ⋮ » d'une fenêtre d'application web ; `confirm` : confirmation
    /// de la désinstallation.
    AppWindow { confirm: bool },
    /// Fenêtres ouvertes et fermées (flèche à gauche des onglets).
    Windows,
    /// Éditeur flottant d'un groupe d'onglets (nom, couleur, actions).
    GroupEditor(super::groups::GroupId),
    /// Panneau de la traduction de la page.
    Translate,
    /// Nom et dossier d'un favori, à son ajout ou pour le modifier.
    BookmarkEditor,
    /// Vitesse ou voix de la lecture à voix haute.
    Aloud(super::aloud::AloudMenu),
}

/// Famille de panneau : un second clic sur le bouton qui l'a ouvert le ferme.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Tag {
    Activities,
    AppMenu,
    Adblock,
    DarkMode,
    Downloads,
    Extensions,
    Windows,
    Other,
    Translate,
    BookmarkEditor,
    Aloud,
}

impl OverlayKind {
    fn tag(&self) -> Tag {
        match self {
            Self::AppMenu(_) => Tag::AppMenu,
            Self::Adblock => Tag::Adblock,
            Self::DarkMode => Tag::DarkMode,
            Self::Downloads => Tag::Downloads,
            Self::Activities => Tag::Activities,
            Self::Extensions => Tag::Extensions,
            Self::Windows => Tag::Windows,
            Self::Translate => Tag::Translate,
            Self::BookmarkEditor => Tag::BookmarkEditor,
            Self::Aloud(_) => Tag::Aloud,
            _ => Tag::Other,
        }
    }
}

pub(super) struct PageMenu {
    pub tab: TabId,
    pub items: Vec<PageMenuEntry>,
    pub link_url: Option<String>,
    pub image_url: Option<String>,
    /// Point du clic, en pixels physiques dans la zone de page.
    pub x: i32,
    pub y: i32,
    /// Sous-menu « Capturer la page » affiché.
    pub capture: bool,
}

pub(super) struct SelectPopup {
    pub options: Vec<PageOption>,
    pub selected: Vec<usize>,
    pub multiple: bool,
    pub width: Pixels,
}

pub(super) struct Overlay {
    pub kind: OverlayKind,
    pub position: Point<Pixels>,
    pub anchor: Anchor,
}

/// Délai pendant lequel un clic sur le bouton qui vient de fermer son menu
/// ne le rouvre pas.
const REOPEN_GUARD: Duration = Duration::from_millis(300);

impl Browser {
    pub(super) fn open_overlay(&mut self, kind: OverlayKind, position: Point<Pixels>, anchor: Anchor, cx: &mut Context<Self>) {
        self.close_extension_popup(cx);
        self.close_overlay(cx);
        self.overlay = Some(Overlay { kind, position, anchor });
        cx.notify();
    }

    /// Ouvre le panneau, ou le ferme s'il vient de l'être par ce même clic.
    pub(super) fn toggle_overlay(&mut self, kind: OverlayKind, position: Point<Pixels>, anchor: Anchor, cx: &mut Context<Self>) {
        let tag = kind.tag();
        let open_same = self.overlay.as_ref().is_some_and(|o| o.kind.tag() == tag && tag != Tag::Other);
        let just_closed = self.last_overlay_close.is_some_and(|(closed, at)| closed == tag && at.elapsed() < REOPEN_GUARD);
        if open_same || just_closed {
            self.close_overlay(cx);
            self.last_overlay_close = None;
            return;
        }
        self.open_overlay(kind, position, anchor, cx);
    }

    /// Ferme le panneau ouvert. Une liste ou un menu de page reçoit sa
    /// réponse « fermé sans choix ».
    pub(super) fn close_overlay(&mut self, cx: &mut Context<Self>) {
        let Some(overlay) = self.overlay.take() else { return };
        self.last_overlay_close = Some((overlay.kind.tag(), Instant::now()));
        match overlay.kind {
            OverlayKind::Page(_) => self.send(ShellMsg::PageMenuResult { action: None }),
            OverlayKind::Select(select) => {
                // Choix multiple : la sélection en cours est gardée.
                let selected = select.multiple.then_some(select.selected);
                self.send(ShellMsg::SelectResult { selected });
            },
            OverlayKind::GroupEditor(_) => {
                self.group_editor_input = None;
                self.group_editor_sub = None;
                self.save_session(false);
            },
            OverlayKind::BookmarkEditor => self.finish_bookmark_editor(cx),
            _ => {},
        }
        self.overlay_rect.set(None);
        self.sync_occlusion();
        cx.notify();
    }

    /// Transmet au moteur les zones à découper dans la page.
    pub(crate) fn sync_occlusion(&mut self) {
        let rects: Vec<Rect> = [
            self.overlay_rect.get(),
            self.suggest_rect.get(),
            self.permission_rect.get(),
            self.tooltip_rect.get(),
            self.update_toast_rect.get(),
            self.hover_card_rect.get(),
            self.popup_notice_rect.get(),
            self.page_capture.rect.get(),
            self.toast.rect.get(),
            self.addons.live.rect.get(),
            self.aloud.rect.get(),
            self.edge.prompt_rect.get(),
            self.split_gap(),
            self.passwords.popup_rect.get(),
            self.passwords.prompt_rect.get(),
            self.forms.popup_rect.get(),
            self.forms.prompt_rect.get(),
        ]
        .into_iter()
        .flatten()
        .collect();
        if rects != self.sent_occlusion {
            self.sent_occlusion = rects.clone();
            self.send(ShellMsg::SetOcclusion { rects });
        }
    }

    /// Enveloppe d'un panneau flottant : fond, ombre, mesure de sa place,
    /// fermeture par un clic à l'extérieur.
    pub(super) fn floating(
        &self,
        panel: Div,
        slot: Rc<Cell<Option<Rect>>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = Theme::get(cx);
        let scale = window.scale_factor();
        let browser = cx.entity();
        panel
            .relative()
            .occlude()
            .rounded(shape::MEDIUM)
            .bg(theme.surface_container)
            .border_1()
            .border_color(theme.outline_variant.opacity(0.5))
            .shadow_lg()
            .text_color(theme.on_surface)
            .child(
                canvas(
                    move |bounds: Bounds<Pixels>, _window, cx| {
                        // Découpe exacte du panneau (arrondie côté moteur par `CreateRoundRectRgn`) :
                        // sans marge rectangulaire qui laisserait apparaître un cadre sombre.
                        let rect = Some(to_physical(bounds, scale));
                        if slot.replace(rect) != rect {
                            browser.update(cx, |this, _| this.sync_occlusion());
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }

    /// Le panneau ouvert, prêt à être ajouté à la racine de la fenêtre.
    pub(super) fn render_overlay(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let overlay = self.overlay.as_ref()?;
        let (position, anchor) = (overlay.position, overlay.anchor);
        let panel = match &overlay.kind {
            OverlayKind::Adblock => self.render_adblock_panel(window, cx),
            OverlayKind::DarkMode => self.render_dark_mode_panel(window, cx),
            OverlayKind::Downloads => self.render_downloads_panel(cx),
            OverlayKind::Activities => self.render_activities(window, cx),
            OverlayKind::Extensions => self.render_extensions_panel(cx),
            OverlayKind::GroupEditor(gid) => self.render_group_editor(*gid, cx),
            OverlayKind::Select(_) => self.render_select_popup(window, cx),
            OverlayKind::Translate => self.render_translate_panel(cx),
            OverlayKind::BookmarkEditor => self.render_bookmark_editor(cx),
            _ => {
                let entries = self.menu_entries(window, cx);
                self.render_menu(entries, cx)
            },
        };
        let panel = self
            .floating(panel, self.overlay_rect.clone(), window, cx)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_overlay(cx)));
        Some(
            deferred(anchored().position(position).anchor(anchor).snap_to_window_with_margin(px(8.)).child(panel))
                .with_priority(2)
                .into_any_element(),
        )
    }

    /// Entrées du menu ouvert.
    fn menu_entries(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<MenuEntry> {
        let Some(overlay) = self.overlay.as_ref() else { return Vec::new() };
        match &overlay.kind {
            OverlayKind::AppMenu(submenu) => {
                let submenu = *submenu;
                self.app_menu(submenu, window, cx)
            },
            OverlayKind::Tab(id) => self.tab_menu(*id, cx),
            OverlayKind::Bookmark(id) => self.bookmark_menu(*id),
            OverlayKind::BarBackground => self.bar_menu(),
            OverlayKind::Folder { path, root } => self.folder_menu(&path.clone(), &root.clone()),
            OverlayKind::Overflow { from } => self.overflow_menu(*from),
            OverlayKind::Page(menu) if menu.capture => self.capture_menu(menu.tab),
            OverlayKind::Page(menu) => {
                let (tab, items, link, image, x, y) =
                    (menu.tab, menu.items.clone(), menu.link_url.clone(), menu.image_url.clone(), menu.x, menu.y);
                self.page_menu(tab, items, link, image, x, y)
            },
            OverlayKind::Site => self.site_menu(),
            OverlayKind::Reload { confirm } => self.reload_menu(*confirm, overlay.position),
            OverlayKind::Windows => self.windows_menu(window, cx),
            OverlayKind::ExtensionItem(id) => self.extension_item_menu(id.clone()),
            OverlayKind::SidePanelItem(id) => self.side_panel_item_menu(*id),
            OverlayKind::Aloud(menu) => self.aloud_menu(*menu),
            OverlayKind::AppWindow { confirm } => {
                let (confirm, position) = (*confirm, overlay.position);
                self.app_window_menu(confirm, position)
            },
            OverlayKind::Adblock
            | OverlayKind::DarkMode
            | OverlayKind::Select(_)
            | OverlayKind::Downloads
            | OverlayKind::Activities
            | OverlayKind::Extensions
            | OverlayKind::GroupEditor(_)
            | OverlayKind::Translate
            | OverlayKind::BookmarkEditor => Vec::new(),
        }
    }

    /// Menu Material 3 : lignes avec icône, libellé et raccourci.
    pub(super) fn render_menu(&self, entries: Vec<MenuEntry>, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let mut pinned = None;
        let mut list = div().id("menu-list").flex().flex_col().py(sp(6.)).max_h(px(640.)).overflow_y_scroll();
        for (index, entry) in entries.into_iter().enumerate() {
            let element = match entry {
                MenuEntry::Separator => {
                    div().my(sp(4.)).h(px(1.)).w_full().bg(theme.outline_variant).into_any_element()
                },
                MenuEntry::Header(text) => div()
                    .px(sp(14.))
                    .pt(sp(8.))
                    .pb(sp(4.))
                    .label_medium()
                    .text_color(theme.primary)
                    .child(text)
                    .into_any_element(),
                MenuEntry::Custom(element) => element,
                MenuEntry::Item(item) if item.pinned => {
                    pinned = Some(self.render_menu_item(index, item, &theme, cx));
                    continue;
                },
                MenuEntry::Item(item) => self.render_menu_item(index, item, &theme, cx).into_any_element(),
            };
            list = list.child(element);
        }
        let pinned = pinned.map(|row| div().py(sp(6.)).border_t_1().border_color(theme.outline_variant).child(row));
        div().min_w(sp(232.)).max_w(px(420.)).child(list).children(pinned)
    }

    fn render_menu_item(&self, index: usize, item: MenuItem, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let MenuItem { label, icon: glyph, image, shortcut, enabled, checked, toggled, pinned: _, submenu, keep_open, action, background_action, slot, context_action } = item;
        let content = if enabled { theme.on_surface } else { theme.on_surface.opacity(0.38) };
        let muted = if enabled { theme.on_surface_variant } else { theme.on_surface.opacity(0.38) };
        let hover = theme.hover(theme.on_surface);
        let lead: AnyElement = match (checked, image, glyph) {
            (Some(true), _, _) => icon(Icon::Check, ic(18.), theme.primary).into_any_element(),
            (Some(false), _, _) => div().size(ic(18.)).into_any_element(),
            (None, Some(image), _) => img(image).size(ic(16.)).mx(px(1.)).into_any_element(),
            (None, None, Some(glyph)) => icon(glyph, ic(18.), muted).into_any_element(),
            (None, None, None) => div().size(ic(18.)).into_any_element(),
        };
        let mut row = div()
            .id(("menu-item", index))
            .h(sp(36.))
            .px(sp(12.))
            .flex()
            .items_center()
            .gap(sp(12.))
            .text_color(content)
            .body_medium()
            .child(lead.into_any_element())
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(shortcut.map(|s| div().pl(sp(16.)).body_small().text_color(muted).child(s)))
            .children(toggled.map(|on| {
                // Le petit frère de `ui::switch`, à la taille d'une ligne de menu.
                let track = div().w(sp(30.)).h(sp(18.)).flex_none().flex().items_center().rounded_full().px(sp(3.));
                if on {
                    track.bg(theme.primary).justify_end().child(div().size(sp(12.)).rounded_full().bg(theme.on_primary))
                } else {
                    track.border_2().border_color(theme.outline).child(div().size(sp(8.)).rounded_full().bg(theme.outline))
                }
            }))
            .children(submenu.then(|| icon(Icon::ChevronRight, ic(18.), muted)));
        if let Some(context) = context_action {
            row = row.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    context(this, window, cx);
                }),
            );
        }
        if let Some(slot) = slot {
            row = self.drag_slot(row, slot, keep_open.then(|| action.clone()), cx);
        }
        if enabled {
            let bg_click = background_action.clone();
            row = row.hover(move |style| style.bg(hover)).on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                let run_bg = event.modifiers().secondary(cx) && bg_click.is_some();
                if !keep_open {
                    this.overlay_rect.set(None);
                    // Le menu est fermé avant l'action : elle peut en ouvrir un autre.
                    if let Some(overlay) = this.overlay.take() {
                        // Une action de menu de page envoie elle-même sa réponse.
                        this.last_overlay_close = Some((overlay.kind.tag(), Instant::now()));
                    }
                    this.sync_occlusion();
                }
                if run_bg && let Some(bg) = &bg_click {
                    bg(this, window, cx);
                } else {
                    action(this, window, cx);
                }
                cx.notify();
            }));
            if let Some(bg) = background_action {
                row = row.on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| {
                        this.close_overlay(cx);
                        bg(this, window, cx);
                        cx.notify();
                    }),
                );
            }
        }
        row
    }

    /// Point de la fenêtre (pixels logiques) correspondant à un point de la
    /// zone de page (pixels physiques).
    pub(super) fn content_point(&self, x: i32, y: i32, window: &Window) -> Point<Pixels> {
        let scale = window.scale_factor();
        let area = self.content_rect.get();
        Point::new(px((area.x + x) as f32 / scale), px((area.y + y) as f32 / scale))
    }
}

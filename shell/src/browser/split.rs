//! Deux pages côte à côte : une paire d'onglets affichés ensemble, comme
//! dans Chrome, Edge ou Firefox.
//!
//! L'onglet actif garde la barre d'adresse et les outils ; toucher l'autre
//! page lui donne la main, sans que rien ne bouge. Une fine barre au-dessus de
//! chaque page porte son titre et les commandes de la paire.
//!
//! La fenêtre du moteur couvre les deux pages (`EngineView`) ; la séparation
//! entre elles y est découpée, pour rester à la souris du shell. Une page de
//! TitanFox (réglages, nouvel onglet…) peut être d'un côté : le moteur ne
//! couvre alors que l'autre.

use gpui::{
    AnyElement, Bounds, ClickEvent, Context, Div, DragMoveEvent, MouseButton, MouseDownEvent, Pixels, Window, canvas, div,
    prelude::*, px, relative,
};
use titanfox_ipc::{Rect, ShellMsg, TabId};

use super::chrome::to_physical;
use super::overlay::{MenuEntry, MenuItem};
use super::{Browser, Fullscreen, Tab, is_web_url};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{icon, icon_button};

const DIVIDER: f32 = 8.;
const BAR_HEIGHT: f32 = 32.;
const SHARE_MIN: f32 = 0.2;
const SHARE_MAX: f32 = 0.8;

/// Paire d'onglets affichés ensemble.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Split {
    pub left: TabId,
    pub right: TabId,
    /// Part de la largeur donnée à la page de gauche.
    pub share: f32,
}

impl Split {
    pub fn partner(&self, id: TabId) -> Option<TabId> {
        match id {
            id if id == self.left => Some(self.right),
            id if id == self.right => Some(self.left),
            _ => None,
        }
    }
}

/// Ce que le moteur doit afficher.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct EngineView {
    /// Place de la fenêtre du moteur.
    pub rect: Rect,
    pub visible: bool,
    /// Onglet du moteur qui a la main.
    pub active: Option<TabId>,
    /// Seconde page : son onglet, la place de la première et la sienne,
    /// relatives à `rect`.
    pub beside: Option<(TabId, Rect, Rect)>,
}

/// Séparation, pendant qu'on la glisse.
struct SplitDivider;

/// Place des deux pages, réunies : la fenêtre du moteur, puis chaque page dedans.
fn union(active: Rect, other: Rect) -> (Rect, Rect, Rect) {
    let x = active.x.min(other.x);
    let y = active.y.min(other.y);
    let right = (active.x + active.width as i32).max(other.x + other.width as i32);
    let bottom = (active.y + active.height as i32).max(other.y + other.height as i32);
    let inside = |rect: Rect| Rect { x: rect.x - x, y: rect.y - y, ..rect };
    (Rect { x, y, width: (right - x) as u32, height: (bottom - y) as u32 }, inside(active), inside(other))
}

fn is_measured(rect: Rect) -> bool {
    rect.width > 0 && rect.height > 0
}

impl Browser {
    /// Les pages côte à côte demandent un moteur qui en affiche deux (WebView
    /// du système) et une fenêtre à plusieurs onglets.
    pub(super) fn can_split(&self) -> bool {
        self.settings().engine != crate::settings::EngineKind::Servo && !self.is_app()
    }

    /// Paire de l'onglet `id`, affichée ou non.
    pub(super) fn split_of(&self, id: TabId) -> Option<Split> {
        self.splits.iter().find(|split| split.partner(id).is_some()).copied()
    }

    /// Paire affichée : celle de l'onglet actif. Aucune pendant qu'une page
    /// occupe tout l'écran (vidéo).
    pub(super) fn shown_split(&self) -> Option<Split> {
        if !self.can_split() || self.fullscreen == Some(Fullscreen::Page) {
            return None;
        }
        let split = self.split_of(self.tabs.get(self.active)?.id)?;
        (self.index_of(split.left).is_some() && self.index_of(split.right).is_some()).then_some(split)
    }

    /// Onglet affiché à côté de l'onglet actif.
    pub(super) fn beside_index(&self) -> Option<usize> {
        let split = self.shown_split()?;
        self.index_of(split.partner(self.tabs[self.active].id)?)
    }

    /// Oublie les paires dont un onglet a disparu.
    pub(super) fn prune_splits(&mut self) {
        let ids: Vec<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
        self.splits.retain(|split| ids.contains(&split.left) && ids.contains(&split.right));
    }

    /// Affiche `left` et `right` côte à côte ; `active` : celle qui a la main.
    pub(super) fn split_tabs(&mut self, left: TabId, right: TabId, active: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if left == right || !self.can_split() || self.index_of(left).is_none() || self.index_of(right).is_none() {
            return;
        }
        self.splits.retain(|split| split.partner(left).is_none() && split.partner(right).is_none());
        self.splits.push(Split { left, right, share: 0.5 });
        // Les deux onglets se suivent dans la barre, dans l'ordre des pages.
        let (kept, moved) = if active == left { (left, right) } else { (right, left) };
        if let (Some(from), Some(target)) = (self.index_of(moved), self.index_of(kept)) {
            let current = self.tabs[self.active].id;
            let mut tab = self.tabs.remove(from);
            tab.group = self.tabs[self.index_of(kept).unwrap_or(target.min(self.tabs.len() - 1))].group;
            let at = self.index_of(kept).map_or(self.tabs.len(), |index| if moved == right { index + 1 } else { index });
            self.tabs.insert(at, tab);
            self.active = self.index_of(current).unwrap_or(0);
        }
        self.clear_tab_selection();
        if let Some(index) = self.index_of(active) {
            self.activate(index, window, cx);
        }
        self.save_session(true);
        cx.notify();
    }

    /// Ouvre `url` (ou un nouvel onglet) à droite de l'onglet actif.
    pub(super) fn open_beside(&mut self, url: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_split() {
            if let Some(url) = url {
                self.open_url_in_new_tab(url, window, cx);
            }
            return;
        }
        let current = self.tabs[self.active].id;
        // Déjà deux pages : le lien remplace celle d'à côté.
        if let (Some(url), Some(index)) = (&url, self.beside_index())
            && self.tabs[index].is_web()
            && self.tabs[index].in_engine
        {
            let id = self.tabs[index].id;
            self.send(ShellMsg::Navigate { id, url: url.clone() });
            return;
        }
        let id = self.allocate_tab_id();
        let focus = if url.is_some() { current } else { id };
        let tab = match url {
            Some(url) if is_web_url(&url) => Tab::web(id, url),
            _ => Tab::page(id, InternalPage::NewTab),
        };
        self.tabs.insert(self.active + 1, tab);
        self.split_tabs(current, id, focus, window, cx);
    }

    /// Sépare la paire de l'onglet `id` : les deux onglets restent ouverts.
    pub(super) fn unsplit(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.splits.retain(|split| split.partner(id).is_none());
        self.sync_content();
        self.save_session(true);
        cx.notify();
    }

    fn swap_split(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(split) = self.splits.iter_mut().find(|split| split.partner(id).is_some()) else { return };
        std::mem::swap(&mut split.left, &mut split.right);
        split.share = 1. - split.share;
        let (left, right) = (split.left, split.right);
        if let (Some(l), Some(r)) = (self.index_of(left), self.index_of(right))
            && l > r
        {
            let current = self.tabs[self.active].id;
            self.tabs.swap(l, r);
            self.active = self.index_of(current).unwrap_or(self.active);
        }
        self.save_session(true);
        cx.notify();
    }

    /// La page de l'onglet `id` a pris le clavier : si elle est à côté, elle
    /// devient l'onglet actif.
    pub(super) fn on_page_focused(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(index) = self.beside_index().filter(|index| self.tabs[*index].id == id) {
            self.activate(index, window, cx);
        }
    }

    /// Paires, pour la session : place des onglets et partage.
    pub(super) fn splits_to_save(&self) -> String {
        let pairs: Vec<(usize, usize, f32)> =
            self.splits.iter().filter_map(|split| Some((self.index_of(split.left)?, self.index_of(split.right)?, split.share))).collect();
        serde_json::to_string(&pairs).unwrap_or_default()
    }

    pub(super) fn restore_splits(&mut self, saved: &str) {
        let pairs: Vec<(usize, usize, f32)> = serde_json::from_str(saved).unwrap_or_default();
        self.splits = pairs
            .into_iter()
            .filter_map(|(left, right, share)| {
                let (left, right) = (self.tabs.get(left)?.id, self.tabs.get(right)?.id);
                (left != right).then(|| Split { left, right, share: share.clamp(SHARE_MIN, SHARE_MAX) })
            })
            .collect();
    }

    /// Ce que le moteur doit montrer, d'après les onglets et les places mesurées.
    pub(super) fn engine_view(&self) -> EngineView {
        let ready = self.visible
            && self.install.is_none()
            && self.page_dialog.is_none()
            && self.rename_bookmark.is_none()
            && !self.media_session.is_asking()
            && self.engine_ready();
        let shows = |index: usize| self.tabs.get(index).is_some_and(|tab| tab.is_web() && tab.crashed.is_none());
        let active = shows(self.active).then(|| self.tabs[self.active].id);
        let single = EngineView { rect: self.content_rect.get(), visible: ready && active.is_some(), active, beside: None };
        let Some(split) = self.shown_split() else { return single };
        let Some(other_index) = self.beside_index() else { return single };
        let other = shows(other_index).then(|| self.tabs[other_index].id);
        let [left, right] = self.pane_rects.get();
        if !is_measured(left) || !is_measured(right) {
            // Pas encore dessinées : la place suit à l'image d'après.
            return single;
        }
        let (mine, theirs) = if self.tabs[self.active].id == split.left { (left, right) } else { (right, left) };
        match (active, other) {
            (Some(active), Some(other)) => {
                let (rect, mine, theirs) = union(mine, theirs);
                EngineView { rect, visible: ready, active: Some(active), beside: Some((other, mine, theirs)) }
            },
            (Some(active), None) => EngineView { rect: mine, visible: ready, active: Some(active), beside: None },
            (None, Some(other)) => EngineView { rect: theirs, visible: ready, active: Some(other), beside: None },
            (None, None) => EngineView { visible: false, ..single },
        }
    }

    /// Découpe de la séparation dans la fenêtre du moteur (deux pages web).
    /// Place, dans la fenêtre, de la page de l'onglet actif (seule ou à côté d'une autre).
    pub(super) fn active_page_rect(&self) -> Rect {
        let [left, right] = self.pane_rects.get();
        match self.shown_split() {
            Some(split) if is_measured(left) && is_measured(right) => {
                if self.tabs[self.active].id == split.left { left } else { right }
            },
            _ => self.content_rect.get(),
        }
    }

    pub(super) fn split_gap(&self) -> Option<Rect> {
        self.engine_view().beside.as_ref()?;
        let [left, right] = self.pane_rects.get();
        let x = left.x + left.width as i32;
        Some(Rect { x, y: left.y, width: (right.x - x).max(0) as u32, height: left.height })
    }

    // --- Rendu ------------------------------------------------------------

    /// Les deux pages, leurs barres et la séparation.
    pub(super) fn render_split(&mut self, split: Split, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let left = self.render_split_side(split, true, window, cx);
        let right = self.render_split_side(split, false, window, cx);
        let hover = theme.primary.opacity(0.6);
        let divider = div()
            .id("split-divider")
            .occlude()
            .w(px(DIVIDER))
            .h_full()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .cursor_col_resize()
            .group("split-divider")
            .on_drag(SplitDivider, |_, _, _, cx| cx.new(|_| gpui::Empty))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if event.click_count() == 2 {
                    this.set_split_share(split.left, 0.5, cx);
                }
            }))
            .child(
                div().w(px(3.)).h(sp(44.)).rounded_full().bg(theme.outline_variant).group_hover("split-divider", move |s| s.bg(hover)),
            );
        div()
            .size_full()
            .flex()
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<SplitDivider>, _, cx| {
                let width = event.bounds.size.width.max(px(1.));
                this.set_split_share(split.left, (event.event.position.x - event.bounds.origin.x) / width, cx);
            }))
            .child(div().h_full().min_w_0().flex_basis(relative(split.share)).flex_shrink(1.).child(left))
            .child(divider)
            .child(div().h_full().min_w_0().flex_basis(relative(1. - split.share)).flex_shrink(1.).child(right))
    }

    fn set_split_share(&mut self, id: TabId, share: f32, cx: &mut Context<Self>) {
        let share = share.clamp(SHARE_MIN, SHARE_MAX);
        if let Some(split) = self.splits.iter_mut().find(|split| split.partner(id).is_some())
            && (split.share - share).abs() > 0.001
        {
            split.share = share;
            cx.notify();
        }
    }

    fn render_split_side(&mut self, split: Split, left: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let id = if left { split.left } else { split.right };
        let Some(index) = self.index_of(id) else { return div() };
        let active = index == self.active;
        let title = self.tabs[index].display_title();
        let favicon = Self::tab_icon(&self.tabs[index], &theme, active, None);
        let small = |name: &'static str, glyph: Icon, tip: &'static str| {
            icon_button((name, id), glyph, &theme).size(sp(26.)).occlude().tooltip(crate::ui::tooltip(tip))
        };
        let bar = div()
            .id(("split-bar", id))
            .h(sp(BAR_HEIGHT))
            .w_full()
            .flex_none()
            .px(sp(10.))
            .flex()
            .items_center()
            .gap(sp(8.))
            .label_large()
            .text_color(if active { theme.on_secondary_container } else { theme.on_surface_variant })
            .when(active, |bar| bar.bg(theme.secondary_container))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if let Some(index) = this.index_of(id) {
                    this.activate(index, window, cx);
                }
            }))
            .child(favicon)
            .child(div().flex_1().min_w_0().truncate().child(title))
            .child(small("split-swap", Icon::SwapHoriz, "Inverser les deux pages").on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    cx.stop_propagation();
                    this.swap_split(id, cx);
                },
            )))
            .child(small("split-close", Icon::Close, "Séparer : cette page reste dans son onglet").on_click(cx.listener(
                move |this, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    // L'autre page prend toute la place.
                    let other = this.split_of(id).and_then(|split| split.partner(id));
                    this.unsplit(id, cx);
                    if let Some(index) = other.and_then(|other| this.index_of(other)) {
                        this.activate(index, window, cx);
                    }
                },
            )));
        let body = self.render_pane(index, window, cx);
        let rects = self.pane_rects.clone();
        let scale = window.scale_factor();
        let browser = cx.entity();
        let measure = canvas(
            move |bounds: Bounds<Pixels>, _, cx| {
                let rect = to_physical(bounds, scale);
                let mut all = rects.get();
                let slot = usize::from(!left);
                if all[slot] != rect {
                    all[slot] = rect;
                    rects.set(all);
                    browser.update(cx, |this, _| {
                        this.sync_content();
                        this.sync_occlusion();
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full();
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(shape::SMALL)
            .border_1()
            .border_color(if active { theme.primary.opacity(0.7) } else { theme.outline_variant.opacity(0.5) })
            .bg(theme.surface_container)
            .child(bar)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    // Page de TitanFox : un clic dedans lui donne la main.
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| this.on_page_focused(id, window, cx)),
                    )
                    .child(body)
                    .child(measure),
            )
    }

    /// Repère d'un onglet affiché à côté d'un autre, dans la barre d'onglets.
    pub(super) fn split_mark(&self, id: TabId, theme: &Theme) -> Option<AnyElement> {
        self.split_of(id)?;
        self.can_split().then(|| icon(Icon::SplitscreenRight, ic(14.), theme.primary).into_any_element())
    }

    /// Entrées du menu d'un onglet ; `selected` : onglets sélectionnés.
    pub(super) fn split_menu(&self, id: TabId, selected: &[TabId]) -> Vec<MenuEntry> {
        if !self.can_split() {
            return Vec::new();
        }
        let active = self.tabs[self.active].id;
        if let [first, second] = *selected {
            return vec![
                MenuItem::new("Afficher les deux côte à côte", move |this, window, cx| {
                    this.split_tabs(first, second, first, window, cx);
                })
                .icon(Icon::SplitscreenRight)
                .into(),
            ];
        }
        if selected.len() > 1 {
            return Vec::new();
        }
        if self.split_of(id).is_some() {
            return vec![
                MenuItem::new("Séparer les deux pages", move |this, _, cx| this.unsplit(id, cx)).icon(Icon::SplitscreenRight).into(),
                MenuItem::new("Inverser les deux pages", move |this, _, cx| this.swap_split(id, cx)).icon(Icon::SwapHoriz).into(),
            ];
        }
        let entry = if id == active {
            MenuItem::new("Ouvrir un onglet à côté", |this, window, cx| this.open_beside(None, window, cx))
        } else {
            MenuItem::new("Afficher à côté de l'onglet actif", move |this, window, cx| {
                let active = this.tabs[this.active].id;
                this.split_tabs(active, id, active, window, cx);
            })
        };
        vec![entry.icon(Icon::SplitscreenRight).into()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_window_covers_both_pages() {
        let left = Rect { x: 6, y: 120, width: 700, height: 660 };
        let right = Rect { x: 714, y: 120, width: 720, height: 660 };
        let (window, mine, theirs) = union(right, left);
        assert_eq!(window, Rect { x: 6, y: 120, width: 1428, height: 660 });
        // Relatives à la fenêtre du moteur, l'active d'abord.
        assert_eq!(mine, Rect { x: 708, y: 0, width: 720, height: 660 });
        assert_eq!(theirs, Rect { x: 0, y: 0, width: 700, height: 660 });
    }

    #[test]
    fn partners_are_found_both_ways() {
        let split = Split { left: 3, right: 7, share: 0.5 };
        assert_eq!((split.partner(3), split.partner(7), split.partner(4)), (Some(7), Some(3), None));
    }
}

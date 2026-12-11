//! Groupes d'onglets (façon Google Chrome) : couleurs, repliage, éditeur
//! flottant et transfert d'onglets/groupes entre fenêtres.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui::{
    Anchor, Context, Div, Hsla, Image, Pixels, Point, Window, div, prelude::*, px, rgb,
};
use titanfox_ipc::TabId;

use super::overlay::OverlayKind;
use super::{Browser, Tab, TabContent};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::icon;

pub type GroupId = u64;

/// Palette de 9 couleurs inspirée des groupes d'onglets de Chrome.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum GroupColor {
    Grey,
    #[default]
    Blue,
    Red,
    Yellow,
    Green,
    Pink,
    Purple,
    Cyan,
    Orange,
}

impl GroupColor {
    pub const ALL: [Self; 9] = [
        Self::Grey,
        Self::Blue,
        Self::Red,
        Self::Yellow,
        Self::Green,
        Self::Pink,
        Self::Purple,
        Self::Cyan,
        Self::Orange,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Grey => "grey",
            Self::Blue => "blue",
            Self::Red => "red",
            Self::Yellow => "yellow",
            Self::Green => "green",
            Self::Pink => "pink",
            Self::Purple => "purple",
            Self::Cyan => "cyan",
            Self::Orange => "orange",
        }
    }

    pub fn parse(value: &str) -> Self {
        match value {
            "grey" => Self::Grey,
            "red" => Self::Red,
            "yellow" => Self::Yellow,
            "green" => Self::Green,
            "pink" => Self::Pink,
            "purple" => Self::Purple,
            "cyan" => Self::Cyan,
            "orange" => Self::Orange,
            _ => Self::Blue,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Grey => "Gris",
            Self::Blue => "Bleu",
            Self::Red => "Rouge",
            Self::Yellow => "Jaune",
            Self::Green => "Vert",
            Self::Pink => "Rose",
            Self::Purple => "Violet",
            Self::Cyan => "Cyan",
            Self::Orange => "Orange",
        }
    }

    /// Couleur de la pastille et du filet du groupe (adaptée au thème clair/sombre).
    pub fn swatch(self, dark: bool) -> Hsla {
        let hex = if dark {
            match self {
                Self::Grey => 0xDADCE0,
                Self::Blue => 0x8AB4F8,
                Self::Red => 0xF28B82,
                Self::Yellow => 0xFDD663,
                Self::Green => 0x81C995,
                Self::Pink => 0xFF8BCB,
                Self::Purple => 0xC58AF9,
                Self::Cyan => 0x78D9EC,
                Self::Orange => 0xFCAD70,
            }
        } else {
            match self {
                Self::Grey => 0x5F6368,
                Self::Blue => 0x1A73E8,
                Self::Red => 0xD93025,
                Self::Yellow => 0xF9AB00,
                Self::Green => 0x188038,
                Self::Pink => 0xD01884,
                Self::Purple => 0x9334E6,
                Self::Cyan => 0x007B83,
                Self::Orange => 0xE8710A,
            }
        };
        rgb(hex).into()
    }

    /// Couleur du texte sur la pastille du groupe.
    pub fn on_swatch(self, dark: bool) -> Hsla {
        if dark || self == Self::Yellow {
            rgb(0x202124).into()
        } else {
            rgb(0xFFFFFF).into()
        }
    }
}

/// Un groupe d'onglets dans la fenêtre.
#[derive(Clone, Debug, PartialEq)]
pub struct TabGroup {
    pub id: GroupId,
    pub title: String,
    pub color: GroupColor,
    pub collapsed: bool,
}

/// Onglet transféré vers une autre fenêtre (détachement ou glisser-déposer inter-fenêtres).
#[derive(Clone, Debug)]
pub struct TransferTab {
    pub url: String,
    pub title: String,
    pub zoom: f32,
    pub keep_awake: bool,
    pub muted: bool,
    pub favicon: Option<Arc<Image>>,
    /// Index dans `TabTransfer::groups`.
    pub group_index: Option<usize>,
}

/// Groupe d'onglets transféré avec ses onglets.
#[derive(Clone, Debug)]
pub struct TransferGroup {
    pub title: String,
    pub color: GroupColor,
    pub collapsed: bool,
}

/// Paquet d'onglets (et de groupes) déplacé entre fenêtres.
#[derive(Clone, Debug)]
pub struct TabTransfer {
    pub tabs: Vec<TransferTab>,
    pub groups: Vec<TransferGroup>,
    pub active_index: usize,
}

impl Browser {
    pub(super) fn allocate_group_id(&mut self) -> GroupId {
        let id = self.next_group_id;
        self.next_group_id += 1;
        id
    }

    pub(super) fn group(&self, id: GroupId) -> Option<&TabGroup> {
        self.groups.iter().find(|g| g.id == id)
    }

    pub(super) fn group_mut(&mut self, id: GroupId) -> Option<&mut TabGroup> {
        self.groups.iter_mut().find(|g| g.id == id)
    }

    /// Couleur suivante peu utilisée pour un nouveau groupe.
    fn next_group_color(&self) -> GroupColor {
        let used: HashSet<GroupColor> = self.groups.iter().map(|g| g.color).collect();
        GroupColor::ALL
            .iter()
            .copied()
            .skip(1) // commencer par Bleu comme Chrome plutôt que Gris
            .find(|c| !used.contains(c))
            .unwrap_or_else(|| GroupColor::ALL[(self.groups.len() + 1) % GroupColor::ALL.len()])
    }

    /// Supprime les groupes devenus vides.
    pub(super) fn prune_empty_groups(&mut self) {
        let used: HashSet<GroupId> = self.tabs.iter().filter_map(|t| t.group).collect();
        self.groups.retain(|g| used.contains(&g.id));
    }

    /// Vrai si cet onglet appartient à un groupe replié.
    pub(super) fn is_tab_collapsed(&self, index: usize) -> bool {
        self.tabs
            .get(index)
            .and_then(|t| t.group)
            .and_then(|gid| self.group(gid))
            .is_some_and(|g| g.collapsed)
    }

    /// Nombre d'onglets appartenant au groupe `gid`.
    pub(super) fn group_tab_count(&self, gid: GroupId) -> usize {
        self.tabs.iter().filter(|t| t.group == Some(gid)).count()
    }

    /// Plage (inclusive) des indices appartenant au groupe `gid` (si non vide).
    pub(super) fn group_range(&self, gid: GroupId) -> Option<(usize, usize)> {
        let first = self.tabs.iter().position(|t| t.group == Some(gid))?;
        let last = self.tabs.iter().rposition(|t| t.group == Some(gid))?;
        Some((first, last))
    }

    /// Crée un nouveau groupe avec `tab_ids`, les regroupe de façon contiguë
    /// et ouvre immédiatement l'éditeur du groupe (nom + couleur).
    pub(super) fn create_group_with_tabs(
        &mut self,
        tab_ids: Vec<TabId>,
        anchor_pos: Option<Point<Pixels>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id_set: HashSet<TabId> = tab_ids.into_iter().collect();
        let indices: Vec<usize> = self
            .tabs
            .iter()
            .enumerate()
            .filter_map(|(i, t)| id_set.contains(&t.id).then_some(i))
            .collect();
        if indices.is_empty() {
            return;
        }
        let gid = self.allocate_group_id();
        let color = self.next_group_color();
        self.groups.push(TabGroup { id: gid, title: String::new(), color, collapsed: false });

        // Rassemble les onglets choisis de manière contiguë à la position du premier.
        let insert_at = indices[0];
        let active_id = self.tabs[self.active].id;
        let mut extracted = Vec::with_capacity(indices.len());
        let mut remaining = Vec::with_capacity(self.tabs.len() - indices.len());
        for (i, mut tab) in self.tabs.drain(..).enumerate() {
            if id_set.contains(&tab.id) {
                tab.group = Some(gid);
                extracted.push(tab);
            } else {
                let _ = i;
                remaining.push(tab);
            }
        }
        let at = insert_at.min(remaining.len());
        remaining.splice(at..at, extracted);
        self.tabs = remaining;
        if let Some(new_active) = self.index_of(active_id) {
            self.active = new_active;
        }
        self.prune_empty_groups();
        self.clear_tab_selection();
        self.save_session(true);
        let pos = anchor_pos.unwrap_or_else(|| gpui::point(sp(80.), sp(44.)));
        self.open_group_editor(gid, pos, window, cx);
    }

    /// Ajoute `tab_ids` à un groupe existant `gid` (de manière contiguë).
    pub(super) fn add_tabs_to_group(&mut self, tab_ids: Vec<TabId>, gid: GroupId, cx: &mut Context<Self>) {
        if self.group(gid).is_none() {
            return;
        }
        let id_set: HashSet<TabId> = tab_ids.into_iter().collect();
        if id_set.is_empty() {
            return;
        }
        let active_id = self.tabs[self.active].id;
        let mut extracted = Vec::new();
        let mut remaining = Vec::new();
        for mut tab in self.tabs.drain(..) {
            if id_set.contains(&tab.id) {
                tab.group = Some(gid);
                extracted.push(tab);
            } else {
                remaining.push(tab);
            }
        }
        // Insère juste après le dernier onglet déjà présent dans le groupe.
        let at = remaining
            .iter()
            .rposition(|t| t.group == Some(gid))
            .map_or(remaining.len(), |last| last + 1);
        remaining.splice(at..at, extracted);
        self.tabs = remaining;
        if let Some(new_active) = self.index_of(active_id) {
            self.active = new_active;
        }
        if let Some(g) = self.group_mut(gid) {
            g.collapsed = false;
        }
        self.prune_empty_groups();
        self.clear_tab_selection();
        self.save_session(true);
        cx.notify();
    }

    /// Retire `tab_ids` de leur groupe (en les plaçant juste après le groupe si besoin
    /// pour préserver la contiguïté des groupes).
    pub(super) fn remove_tabs_from_group(&mut self, tab_ids: Vec<TabId>, cx: &mut Context<Self>) {
        let id_set: HashSet<TabId> = tab_ids.into_iter().collect();
        for tab in &mut self.tabs {
            if id_set.contains(&tab.id) {
                tab.group = None;
            }
        }
        self.ensure_groups_contiguous();
        self.prune_empty_groups();
        self.clear_tab_selection();
        self.save_session(true);
        cx.notify();
    }

    /// Assure que les onglets de chaque groupe sont contigus (en déplaçant d'éventuels
    /// onglets séparés juste après le premier membre de leur groupe).
    pub(super) fn ensure_groups_contiguous(&mut self) {
        if self.groups.is_empty() || self.tabs.len() <= 2 {
            return;
        }
        let active_id = self.tabs.get(self.active).map(|t| t.id);
        let mut result: Vec<Tab> = Vec::with_capacity(self.tabs.len());
        let mut group_end: HashMap<GroupId, usize> = HashMap::new();
        for tab in self.tabs.drain(..) {
            if let Some(gid) = tab.group {
                if let Some(&end) = group_end.get(&gid) {
                    let insert_at = end + 1;
                    result.insert(insert_at, tab);
                    for val in group_end.values_mut() {
                        if *val >= insert_at {
                            *val += 1;
                        }
                    }
                    group_end.insert(gid, insert_at);
                } else {
                    let pos = result.len();
                    result.push(tab);
                    group_end.insert(gid, pos);
                }
            } else {
                result.push(tab);
            }
        }
        self.tabs = result;
        if let Some(aid) = active_id
            && let Some(idx) = self.index_of(aid)
        {
            self.active = idx;
        }
    }

    /// Replie ou déplie un groupe d'onglets.
    pub(super) fn toggle_group_collapsed(&mut self, gid: GroupId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.group_mut(gid) else { return };
        g.collapsed = !g.collapsed;
        let now_collapsed = g.collapsed;
        // Si l'onglet actif se trouve dans le groupe qu'on replie, on bascule sur un
        // onglet voisin hors du groupe s'il en existe un.
        if now_collapsed && self.tabs.get(self.active).is_some_and(|t| t.group == Some(gid)) {
            let outside = (self.active + 1..self.tabs.len())
                .chain((0..self.active).rev())
                .find(|&i| !self.is_tab_collapsed(i));
            if let Some(target) = outside {
                self.clear_tab_selection();
                self.activate(target, window, cx);
                self.save_session(true);
                return;
            }
        }
        self.save_session(true);
        cx.notify();
    }

    /// Dissocie un groupe (garde tous ses onglets).
    pub(super) fn ungroup(&mut self, gid: GroupId, cx: &mut Context<Self>) {
        for tab in &mut self.tabs {
            if tab.group == Some(gid) {
                tab.group = None;
            }
        }
        self.groups.retain(|g| g.id != gid);
        self.close_overlay(cx);
        self.save_session(true);
        cx.notify();
    }

    /// Ouvre un nouvel onglet à la fin du groupe `gid`.
    pub(super) fn new_tab_in_group(&mut self, gid: GroupId, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(g) = self.group_mut(gid) {
            g.collapsed = false;
        }
        let at = self.group_range(gid).map_or(self.tabs.len(), |(_, last)| last + 1);
        let id = self.allocate_tab_id();
        let mut tab = Tab::page(id, InternalPage::NewTab);
        tab.group = Some(gid);
        self.tabs.insert(at, tab);
        if at <= self.active {
            self.active += 1;
        }
        self.clear_tab_selection();
        self.close_overlay(cx);
        self.activate(at, window, cx);
        self.save_session(true);
    }

    /// Ferme tous les onglets d'un groupe.
    pub(super) fn close_group(&mut self, gid: GroupId, window: &mut Window, cx: &mut Context<Self>) {
        let ids: Vec<TabId> = self.tabs.iter().filter(|t| t.group == Some(gid)).map(|t| t.id).collect();
        self.close_overlay(cx);
        self.close_tabs_by_ids(&ids, window, cx);
    }

    /// Ouvre le panneau d'édition d'un groupe (nom, couleur, actions).
    pub(super) fn open_group_editor(
        &mut self,
        gid: GroupId,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(title) = self.group(gid).map(|g| g.title.clone()) else { return };
        let input = cx.new(|cx| TextInput::new("Nommer ce groupe", window, cx));
        input.update(cx, |input, cx| input.set_text(title, cx));
        let sub = cx.subscribe_in(&input, window, move |this, input, event, _, cx| match event {
            TextInputEvent::Changed(_) => {
                let text = input.read(cx).text().to_owned();
                if let Some(g) = this.group_mut(gid) {
                    g.title = text;
                    this.save_session(false);
                    cx.notify();
                }
            },
            TextInputEvent::Submit(_) | TextInputEvent::Cancel => {
                this.save_session(true);
                this.close_overlay(cx);
            },
            _ => {},
        });
        input.update(cx, |input, cx| input.focus_and_select_all(window, cx));
        self.group_editor_input = Some(input);
        self.group_editor_sub = Some(sub);
        self.open_overlay(OverlayKind::GroupEditor(gid), position, Anchor::TopLeft, cx);
    }

    /// Construit un [`TabTransfer`] à partir d'une liste ordonnée d'indices d'onglets.
    pub(super) fn build_transfer(&self, indices: &[usize]) -> TabTransfer {
        let mut group_map: HashMap<GroupId, usize> = HashMap::new();
        let mut groups: Vec<TransferGroup> = Vec::new();
        let mut tabs: Vec<TransferTab> = Vec::with_capacity(indices.len());
        let mut active_index = 0;

        for (pos, &idx) in indices.iter().enumerate() {
            let Some(tab) = self.tabs.get(idx) else { continue };
            if idx == self.active {
                active_index = pos;
            }
            let group_index = tab.group.and_then(|gid| {
                if let Some(&mapped) = group_map.get(&gid) {
                    return Some(mapped);
                }
                let g = self.group(gid)?;
                let mapped = groups.len();
                groups.push(TransferGroup {
                    title: g.title.clone(),
                    color: g.color,
                    collapsed: g.collapsed,
                });
                group_map.insert(gid, mapped);
                Some(mapped)
            });
            let url = match &tab.content {
                TabContent::Web => tab.url.clone(),
                TabContent::Page(page) => page.url().to_owned(),
            };
            tabs.push(TransferTab {
                url,
                title: tab.title.clone(),
                zoom: tab.zoom,
                keep_awake: tab.keep_awake,
                muted: tab.muted,
                favicon: tab.favicon.clone(),
                group_index,
            });
        }
        TabTransfer { tabs, groups, active_index }
    }

    /// Panneau flottant d'édition d'un groupe (façon Chrome).
    pub(super) fn render_group_editor(&mut self, gid: GroupId, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let Some(group) = self.group(gid).cloned() else { return div() };
        let can_detach = self.group_tab_count(gid) < self.tabs.len();

        let mut swatches = div().flex().items_center().justify_between().gap(sp(6.)).py(sp(4.));
        for color in GroupColor::ALL {
            let selected = color == group.color;
            let fill = color.swatch(theme.dark);
            let check_color = color.on_swatch(theme.dark);
            swatches = swatches.child(
                div()
                    .id(("group-color", color as usize))
                    .size(sp(22.))
                    .rounded_full()
                    .bg(fill)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .when(selected, |s| s.border_2().border_color(theme.on_surface))
                    .tooltip(crate::ui::tooltip(color.label()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(g) = this.group_mut(gid) {
                            g.color = color;
                            this.save_session(true);
                            cx.notify();
                        }
                    }))
                    .children(selected.then(|| icon(Icon::Check, ic(12.), check_color))),
            );
        }

        let hover = theme.hover(theme.on_surface);
        let action_row = |id_tag: &'static str,
                          glyph: Icon,
                          label: &'static str,
                          enabled: bool,
                          handler: super::overlay::Handler| {
            let fg = if enabled { theme.on_surface } else { theme.on_surface.opacity(0.38) };
            let mut row = div()
                .id((id_tag, gid))
                .h(sp(36.))
                .px(sp(10.))
                .rounded(shape::SMALL)
                .flex()
                .items_center()
                .gap(sp(10.))
                .body_medium()
                .text_color(fg)
                .child(icon(glyph, ic(18.), if enabled { theme.on_surface_variant } else { fg }))
                .child(label);
            if enabled {
                row = row.cursor_pointer().hover(move |s| s.bg(hover)).on_click(cx.listener(
                    move |this, _, window, cx| {
                        handler(this, window, cx);
                    },
                ));
            }
            row
        };

        let mut body = div().w(sp(276.)).p(sp(12.)).flex().flex_col().gap(sp(8.));
        if let Some(input) = &self.group_editor_input {
            body = body.child(
                div()
                    .h(sp(36.))
                    .px(sp(10.))
                    .flex()
                    .items_center()
                    .rounded(shape::SMALL)
                    .bg(theme.surface_container_high)
                    .border_1()
                    .border_color(group.color.swatch(theme.dark))
                    .body_medium()
                    .child(input.clone()),
            );
        }
        body = body
            .child(swatches)
            .child(div().my(sp(2.)).h(px(1.)).w_full().bg(theme.outline_variant))
            .child(action_row(
                "grp-new-tab",
                Icon::Add,
                "Nouvel onglet dans le groupe",
                true,
                std::rc::Rc::new(move |this, window, cx| this.new_tab_in_group(gid, window, cx)),
            ))
            .child(action_row(
                "grp-ungroup",
                Icon::Tab,
                "Dissocier le groupe",
                true,
                std::rc::Rc::new(move |this, _, cx| this.ungroup(gid, cx)),
            ))
            .child(action_row(
                "grp-detach",
                Icon::OpenInNew,
                "Déplacer dans une nouvelle fenêtre",
                can_detach,
                std::rc::Rc::new(move |this, window, cx| {
                    this.close_overlay(cx);
                    this.detach_group(gid, None, window, cx);
                }),
            ))
            .child(action_row(
                "grp-close",
                Icon::Delete,
                "Fermer le groupe",
                true,
                std::rc::Rc::new(move |this, window, cx| this.close_group(gid, window, cx)),
            ));
        body
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_color_round_trips() {
        for color in GroupColor::ALL {
            assert_eq!(GroupColor::parse(color.as_str()), color);
            assert!(!color.label().is_empty());
        }
        assert_eq!(GroupColor::parse("unknown"), GroupColor::Blue);
    }
}

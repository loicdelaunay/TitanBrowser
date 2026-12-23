//! Barre de favoris : le contenu d'un dossier de marque-pages, sous la barre
//! d'outils. Les sous-dossiers s'ouvrent en menu ; ce qui ne tient pas en
//! largeur passe dans le menu « » » au bout de la barre.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Anchor, AnyElement, Bounds, Context, Div, DragMoveEvent, Image, MouseButton, Pixels, Point, SharedString, Stateful,
    TextRun, Window, canvas, div, img, point, prelude::*, px,
};

use super::overlay::{Handler, OverlayKind};
use super::{Browser, TabContent};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::settings::BarVisibility;
use crate::store::Bookmark;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::icon;

/// Dossiers montrés par défaut, s'ils existent : ceux de la barre de Chrome
/// et de Firefox, sous les noms que leur donne l'import.
const DEFAULT_BAR_FOLDERS: [&str; 2] = ["Barre de favoris", "Barre personnelle"];
const MAX_ITEM_WIDTH: f32 = 180.;
/// Hauteur d'un favori de la barre.
const BAR_ITEM_HEIGHT: f32 = 26.;
/// Espace sous les favoris : le même qu'entre la barre d'adresse et le bas de
/// la barre d'outils (48 − 36) / 2, et que la marge autour de la page.
const BAR_GAP: f32 = 6.;
/// Survol d'un dossier, favori en main, avant qu'il ne s'ouvre.
const OPEN_ON_DRAG: Duration = Duration::from_millis(600);

#[derive(Default)]
pub(super) struct BarState {
    /// Tous les marque-pages, dans l'ordre d'ajout.
    pub bookmarks: Vec<Bookmark>,
    /// Largeur disponible, mesurée à l'image précédente.
    pub width: Rc<Cell<Pixels>>,
}

/// Ce qui est glissé : un favori, ou un dossier entier.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Dragged {
    Bookmark(i64),
    Folder(String),
}

/// Favori ou dossier en cours de glisser-déposer.
#[derive(Clone)]
pub(super) struct DraggedBookmark {
    what: Dragged,
    title: SharedString,
    favicon: Option<Arc<Image>>,
}

/// Image du favori qui suit la souris.
struct BookmarkDragPreview(DraggedBookmark);

impl Render for BookmarkDragPreview {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        div()
            .h(sp(28.))
            .max_w(sp(220.))
            .px(sp(8.))
            .flex()
            .items_center()
            .gap(sp(6.))
            .rounded(shape::SMALL)
            .bg(theme.secondary_container)
            .text_color(theme.on_secondary_container)
            .label_medium()
            .shadow_lg()
            .opacity(0.92)
            .child(match &self.0.favicon {
                Some(image) => img(image.clone()).size(ic(16.)).flex_none().into_any_element(),
                None => {
                    let glyph = if matches!(self.0.what, Dragged::Folder(_)) { Icon::Folder } else { Icon::Public };
                    icon(glyph, ic(16.), theme.on_secondary_container).into_any_element()
                },
            })
            .child(div().min_w_0().truncate().child(self.0.title.clone()))
    }
}

/// Où tombera ce qui est glissé, parmi les éléments d'un dossier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum BarDrop {
    /// Avant ou après l'élément `index`.
    Beside { index: usize, after: bool },
    /// Dans le dossier `index`.
    Into(usize),
    /// Dans le dossier lui-même, à la fin (ligne « retour » d'une liste).
    End,
}

/// Place d'un élément : son dossier et son rang. La barre et les listes des
/// dossiers s'en servent pour recevoir ce qui est glissé.
#[derive(Clone)]
pub(super) struct Slot {
    pub folder: String,
    /// Rang dans le dossier ; `None` : la ligne « retour » vers ce dossier.
    pub index: Option<usize>,
    pub is_folder: bool,
    /// Ce qu'on prend en glissant l'élément.
    pub dragged: Option<DraggedBookmark>,
    /// Liste verticale (menu) ou barre horizontale.
    pub vertical: bool,
}

impl Slot {
    /// Où tomberait ce qui est tenu à `position`.
    fn drop_at(&self, position: Point<Pixels>, bounds: Bounds<Pixels>) -> BarDrop {
        let Some(index) = self.index else { return BarDrop::End };
        let from_start = position - bounds.origin;
        let ratio = if self.vertical {
            f32::from(from_start.y) / f32::from(bounds.size.height).max(1.)
        } else {
            f32::from(from_start.x) / f32::from(bounds.size.width).max(1.)
        };
        if self.is_folder && (0.25..=0.75).contains(&ratio) {
            BarDrop::Into(index)
        } else {
            BarDrop::Beside { index, after: ratio > 0.5 }
        }
    }
}

/// Premier favori d'un élément de la barre, dans l'ordre global.
fn first_bookmark_of(bookmarks: &[Bookmark], item: &BarItem) -> Option<i64> {
    match item {
        BarItem::Bookmark(bookmark) => Some(bookmark.id),
        BarItem::Folder { path, .. } => bookmarks
            .iter()
            .find(|b| b.folder == *path || b.folder.starts_with(&format!("{path}/")))
            .map(|b| b.id),
    }
}

/// Dossier et marque-page devant lequel ranger le favori déposé
/// (`None` : à la fin du dossier).
pub(super) fn drop_target(bookmarks: &[Bookmark], root: &str, drop: BarDrop) -> (String, Option<i64>) {
    let items = folder_items(bookmarks, root);
    match drop {
        BarDrop::End => (root.to_owned(), None),
        BarDrop::Into(index) => match items.get(index) {
            Some(BarItem::Folder { path, .. }) => (path.clone(), None),
            _ => (root.to_owned(), None),
        },
        BarDrop::Beside { index, after } => {
            let at = if after { index + 1 } else { index };
            let before = items.get(at).and_then(|item| first_bookmark_of(bookmarks, item));
            (root.to_owned(), before)
        },
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum BarItem {
    Bookmark(Bookmark),
    Folder { name: String, path: String },
}

/// Contenu direct d'un dossier : ses favoris et ses sous-dossiers, mêlés
/// dans l'ordre d'apparition (un dossier prend la place de son premier favori).
pub(super) fn folder_items(bookmarks: &[Bookmark], folder: &str) -> Vec<BarItem> {
    let mut items = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for bookmark in bookmarks {
        if bookmark.folder == folder {
            items.push(BarItem::Bookmark(bookmark.clone()));
            continue;
        }
        let rest = if folder.is_empty() {
            bookmark.folder.as_str()
        } else {
            match bookmark.folder.strip_prefix(folder).and_then(|r| r.strip_prefix('/')) {
                Some(rest) => rest,
                None => continue,
            }
        };
        let name = rest.split('/').next().unwrap_or(rest);
        if !name.is_empty() && seen.insert(name.to_owned()) {
            let path = if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") };
            items.push(BarItem::Folder { name: name.to_owned(), path });
        }
    }
    items
}

/// Tous les dossiers, chacun suivi de ses sous-dossiers, dans leur ordre.
pub(super) fn all_folders(bookmarks: &[Bookmark]) -> Vec<String> {
    fn visit(bookmarks: &[Bookmark], folder: &str, out: &mut Vec<String>) {
        for item in folder_items(bookmarks, folder) {
            if let BarItem::Folder { path, .. } = item {
                out.push(path.clone());
                visit(bookmarks, &path, out);
            }
        }
    }
    let mut out = Vec::new();
    visit(bookmarks, "", &mut out);
    out
}

/// Dossiers de premier niveau, pour le réglage du dossier de la barre.
pub(super) fn top_folders(bookmarks: &[Bookmark]) -> Vec<String> {
    let mut folders: Vec<String> = Vec::new();
    for bookmark in bookmarks {
        let top = bookmark.folder.split('/').next().unwrap_or_default();
        if !top.is_empty() && !folders.iter().any(|f| f == top) {
            folders.push(top.to_owned());
        }
    }
    folders
}

impl Browser {
    /// Dossier affiché dans la barre (et où l'étoile range les nouveaux favoris).
    pub(super) fn bar_folder(&self) -> String {
        if let Some(folder) = &self.settings().bookmarks_bar_folder {
            return folder.clone();
        }
        DEFAULT_BAR_FOLDERS
            .iter()
            .find(|name| {
                self.bar.bookmarks.iter().any(|b| b.folder == **name || b.folder.starts_with(&format!("{name}/")))
            })
            .map_or_else(String::new, |name| (*name).to_owned())
    }

    /// Après un changement des favoris fait ici : les relit, prévient les
    /// autres fenêtres et l'envoie tout de suite aux autres appareils.
    pub(super) fn refresh_bar(&mut self, cx: &mut Context<Self>) {
        let before = std::mem::take(&mut self.bar.bookmarks);
        self.reload_bar(cx);
        if self.bar.bookmarks == before {
            return;
        }
        for window in cx.windows().into_iter().filter_map(|window| window.downcast::<Browser>()) {
            // Celle-ci, en cours de mise à jour, est ignorée.
            let _ = window.update(cx, |browser, _, cx| browser.reload_bar(cx));
        }
        self.sync_soon(cx);
    }

    /// Relit les favoris.
    pub(super) fn reload_bar(&mut self, cx: &mut Context<Self>) {
        if let Some(store) = &self.store {
            match store.all_bookmarks() {
                Ok(bookmarks) => self.bar.bookmarks = bookmarks,
                Err(error) => log::error!("lecture des favoris : {error:#}"),
            }
        }
        self.refresh_page_data(cx);
        cx.notify();
    }

    pub(super) fn toggle_bookmarks_bar(&mut self, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| {
            s.bookmarks_bar =
                if s.bookmarks_bar == BarVisibility::Never { BarVisibility::Always } else { BarVisibility::Never };
        });
    }

    pub(super) fn bar_visible(&self) -> bool {
        match self.settings().bookmarks_bar {
            BarVisibility::Always => true,
            BarVisibility::NewTabOnly => self.tabs[self.active].content == TabContent::Page(InternalPage::NewTab),
            BarVisibility::Never => false,
        }
    }

    /// Range le favori ou le dossier déposé à l'endroit indiqué par le trait.
    fn drop_bookmark(&mut self, dragged: &Dragged, cx: &mut Context<Self>) {
        self.drag_open = None;
        let Some((root, drop)) = self.bar_drop.take() else { return };
        let (folder, before) = drop_target(&self.bar.bookmarks, &root, drop);
        // Déposé devant lui-même : il ne bouge pas.
        let itself = self.bar.bookmarks.iter().find(|b| Some(b.id) == before).is_some_and(|b| match dragged {
            Dragged::Bookmark(id) => b.id == *id,
            Dragged::Folder(path) => b.folder == *path || b.folder.starts_with(&format!("{path}/")),
        });
        if !itself && let Some(store) = self.store.as_mut() {
            let moved = match dragged {
                Dragged::Bookmark(id) => store.move_bookmark(*id, &folder, before),
                Dragged::Folder(path) => store.move_bookmark_folder(path, &folder, before),
            };
            if let Err(error) = moved {
                log::error!("déplacement du favori : {error:#}");
            }
        }
        self.refresh_bar(cx);
    }

    /// Note où tomberait ce qui est glissé. `open` ouvre le dossier survolé si
    /// on y reste un moment.
    fn aim_drop(&mut self, target: Option<(String, BarDrop)>, open: Option<Handler>, window: &mut Window, cx: &mut Context<Self>) {
        if self.bar_drop == target {
            return;
        }
        self.bar_drop = target.clone();
        let opens = matches!(target, Some((_, BarDrop::Into(_) | BarDrop::End)));
        self.drag_open = open.filter(|_| opens).map(|open| {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(OPEN_ON_DRAG).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    if cx.has_active_drag() && this.bar_drop == target {
                        this.bar_drop = None;
                        open(this, window, cx);
                        cx.notify();
                    }
                });
            })
        });
        cx.notify();
    }

    /// Rend un élément de la barre ou d'une liste déplaçable, et capable de
    /// recevoir ce qui est glissé : trait d'insertion, dossier surligné.
    /// `open` : ouvre le dossier survolé pendant un glisser-déposer.
    pub(super) fn drag_slot(&self, element: Stateful<Div>, slot: Slot, open: Option<Handler>, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = Theme::get(cx);
        let aimed = self.bar_drop.as_ref().filter(|(folder, _)| cx.has_active_drag() && *folder == slot.folder).map(|(_, drop)| *drop);
        let line = match aimed {
            Some(BarDrop::Beside { index, after }) if Some(index) == slot.index => {
                let line = div().absolute().rounded_full().bg(theme.primary);
                Some(match (slot.vertical, after) {
                    (true, false) => line.left(sp(8.)).right(sp(8.)).h(px(3.)).top(px(-1.5)),
                    (true, true) => line.left(sp(8.)).right(sp(8.)).h(px(3.)).bottom(px(-1.5)),
                    (false, false) => line.top(sp(2.)).bottom(sp(2.)).w(px(3.)).left(px(-3.)),
                    (false, true) => line.top(sp(2.)).bottom(sp(2.)).w(px(3.)).right(px(-3.)),
                })
            },
            _ => None,
        };
        let into = match aimed {
            Some(BarDrop::Into(index)) => Some(index) == slot.index,
            Some(BarDrop::End) => slot.index.is_none(),
            _ => false,
        };
        let dragged = slot.dragged.clone();
        let element = element
            .relative()
            .when(into, |item| item.bg(theme.secondary_container))
            .children(line)
            .on_drop(cx.listener(|this, dragged: &DraggedBookmark, _, cx| {
                cx.stop_propagation();
                this.drop_bookmark(&dragged.what, cx);
            }))
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<DraggedBookmark>, window, cx| {
                let position = event.event.position;
                if event.bounds.contains(&position) {
                    let target = (slot.folder.clone(), slot.drop_at(position, event.bounds));
                    this.aim_drop(Some(target), open.clone(), window, cx);
                }
            }));
        match dragged {
            Some(dragged) => element.on_drag(dragged, |bookmark: &DraggedBookmark, _, _, cx| cx.new(|_| BookmarkDragPreview(bookmark.clone()))),
            None => element,
        }
    }

    /// Ce qu'on tient en glissant un favori ou un dossier.
    pub(super) fn dragged(&mut self, item: &BarItem) -> DraggedBookmark {
        match item {
            BarItem::Folder { name, path } => DraggedBookmark { what: Dragged::Folder(path.clone()), title: name.clone().into(), favicon: None },
            BarItem::Bookmark(bookmark) => {
                let title = if bookmark.title.trim().is_empty() { bookmark.url.clone() } else { bookmark.title.clone() };
                DraggedBookmark { what: Dragged::Bookmark(bookmark.id), title: title.into(), favicon: self.favicon_for(&bookmark.url) }
            },
        }
    }

    pub(super) fn render_bookmarks_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let theme = Theme::get(cx);
        let labels = self.settings().bookmarks_bar_labels;
        let folder = self.bar_folder();
        let items = folder_items(&self.bar.bookmarks, &folder);
        let available = self.bar.width.get();

        // Largeur de chaque élément, texte mesuré : on sait combien tiennent.
        let style = window.text_style();
        let font_size = crate::theme::text_px(12.);
        let measure = |text: &str, window: &mut Window| -> Pixels {
            if text.is_empty() {
                return px(0.);
            }
            let run = TextRun {
                len: text.len(),
                font: style.font(),
                color: theme.on_surface,
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            window.text_system().shape_line(SharedString::from(text.to_owned()), font_size, &[run], None).width()
        };
        let overflow_width = sp(32.);
        let mut used = px(0.);
        let mut fitting = items.len();
        let mut widths = Vec::with_capacity(items.len());
        for (index, item) in items.iter().enumerate() {
            let label = match item {
                BarItem::Bookmark(b) if labels => b.title.as_str(),
                BarItem::Bookmark(_) => "",
                BarItem::Folder { name, .. } => name.as_str(),
            };
            let text = measure(label, window).min(sp(MAX_ITEM_WIDTH));
            let width = sp(8.) * 2. + ic(16.) + if text > px(0.) { sp(6.) + text } else { px(0.) } + sp(2.);
            widths.push(width);
            used += width;
            let room = if index + 1 < items.len() { available - overflow_width } else { available };
            if available > px(0.) && used > room && fitting == items.len() {
                fitting = index;
            }
        }

        let mut row = div().flex_1().min_w_0().h_full().flex().items_center().gap(sp(2.)).overflow_hidden();
        if items.is_empty() {
            row = row.child(
                div()
                    .px(sp(8.))
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .child("Pour ajouter un favori ici, cliquez sur l'étoile de la barre d'adresse."),
            );
        }
        for (index, item) in items.into_iter().enumerate().take(fitting) {
            row = row.child(self.render_bar_item(index, item, labels, widths[index], &folder, cx));
        }
        let hover = theme.hover(theme.on_surface_variant);
        let overflow = (fitting < widths.len()).then(|| {
            div()
                .id("bar-overflow")
                .occlude()
                .h(sp(BAR_ITEM_HEIGHT))
                .w(overflow_width)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(shape::SMALL)
                .hover(move |s| s.bg(hover))
                .on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    let position = event.position();
                    this.toggle_overlay(
                        OverlayKind::Overflow { from: fitting },
                        point(position.x + sp(16.), position.y + sp(14.)),
                        Anchor::TopRight,
                        cx,
                    );
                }))
                .child(icon(Icon::ChevronRight, ic(18.), theme.on_surface_variant))
        });

        let measured = self.bar.width.clone();
        let browser = cx.entity();
        let item_count = widths.len().min(fitting);
        let bar_folder = folder.clone();
        // Favoris (26 de haut) collés au haut de la barre et 6 d'espace dessous :
        // autant qu'entre la barre d'adresse et le bas de la barre d'outils, et
        // que la marge autour de la page. L'espace est le même au-dessus et
        // en dessous des favoris.
        div()
            .id("bookmarks-bar")
            .h(sp(BAR_ITEM_HEIGHT + BAR_GAP))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .pb(sp(BAR_GAP))
            .px(sp(8.))
            // Glisser-déposer : hors des favoris, le trait va à la fin. Hors
            // de la barre, seule une liste ouverte peut encore le recevoir.
            .on_drag_move(cx.listener(move |this, event: &DragMoveEvent<DraggedBookmark>, window, cx| {
                let aimed_here = this.bar_drop.as_ref().is_some_and(|(aimed, _)| *aimed == bar_folder);
                if event.bounds.contains(&event.event.position) {
                    if !aimed_here && item_count > 0 {
                        let end = BarDrop::Beside { index: item_count - 1, after: true };
                        this.aim_drop(Some((bar_folder.clone(), end)), None, window, cx);
                    }
                } else if this.overlay.is_none() {
                    this.aim_drop(None, None, window, cx);
                }
            }))
            .on_drop(cx.listener(|this, dragged: &DraggedBookmark, _, cx| this.drop_bookmark(&dragged.what, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &gpui::MouseDownEvent, _, cx| {
                    this.open_overlay(OverlayKind::BarBackground, event.position, Anchor::TopLeft, cx);
                }),
            )
            .child(
                row.child(
                    canvas(
                        move |bounds, _, cx| {
                            if measured.replace(bounds.size.width) != bounds.size.width {
                                browser.update(cx, |_, cx| cx.notify());
                            }
                        },
                        |_, _, _, _| {},
                    )
                    .absolute()
                    .size_full(),
                )
                .relative(),
            )
            .children(overflow)
    }

    fn render_bar_item(
        &mut self,
        index: usize,
        item: BarItem,
        labels: bool,
        width: Pixels,
        root: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = Theme::get(cx);
        let hover = theme.hover(theme.on_surface);
        let slot = Slot {
            folder: root.to_owned(),
            index: Some(index),
            is_folder: matches!(item, BarItem::Folder { .. }),
            dragged: Some(self.dragged(&item)),
            vertical: false,
        };
        let base = div()
            .id(("bar-item", index))
            .occlude()
            .h(sp(BAR_ITEM_HEIGHT))
            .max_w(width)
            .flex_none()
            .px(sp(8.))
            .flex()
            .items_center()
            .gap(sp(6.))
            .rounded(shape::SMALL)
            .label_medium()
            .text_color(theme.on_surface)
            .hover(move |s| s.bg(hover));
        match item {
            BarItem::Folder { name, path } => {
                let root = root.to_owned();
                let (open_path, open_root) = (path.clone(), root.clone());
                let open: Handler = Rc::new(move |this, window, cx| {
                    let position = window.mouse_position();
                    let kind = OverlayKind::Folder { path: open_path.clone(), root: open_root.clone() };
                    this.open_overlay(kind, point(position.x - sp(12.), position.y + sp(18.)), Anchor::TopLeft, cx);
                });
                self.drag_slot(base, slot, Some(open), cx).on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
                    let position = event.position();
                    this.toggle_overlay(
                        OverlayKind::Folder { path: path.clone(), root: root.clone() },
                        point(position.x - sp(12.), position.y + sp(14.)),
                        Anchor::TopLeft,
                        cx,
                    );
                }))
                .child(icon(Icon::Folder, ic(16.), theme.on_surface_variant))
                .child(div().min_w_0().truncate().child(name))
                .into_any_element()
            },
            BarItem::Bookmark(bookmark) => {
                let favicon = self.favicon_for(&bookmark.url);
                let (url, background, id) = (bookmark.url.clone(), bookmark.url.clone(), bookmark.id);
                let title = if bookmark.title.trim().is_empty() { bookmark.url.clone() } else { bookmark.title.clone() };
                self.drag_slot(base, slot, None, cx)
                    .tooltip(crate::ui::tooltip(format!("{title}\n{}", bookmark.url)))
                    .on_click(cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                        if event.modifiers().secondary(cx) {
                            this.open_url_in_background_tab(url.clone(), cx);
                        } else {
                            this.navigate_input(&url, window, cx);
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, _, cx| this.open_url_in_background_tab(background.clone(), cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_overlay(OverlayKind::Bookmark(id), event.position, Anchor::TopLeft, cx);
                        }),
                    )
                    .child(match favicon {
                        Some(image) => img(image).size(ic(16.)).flex_none().into_any_element(),
                        None => icon(Icon::Public, ic(16.), theme.on_surface_variant).into_any_element(),
                    })
                    .children(labels.then(|| div().min_w_0().truncate().child(title)))
                    .into_any_element()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bookmark(id: i64, folder: &str, title: &str) -> Bookmark {
        Bookmark { id, url: format!("https://{title}.test/"), title: title.into(), folder: folder.into(), created: 0, position: id }
    }

    #[test]
    fn folder_contents_mix_folders_and_bookmarks_in_order() {
        let all = [
            bookmark(1, "Barre", "a"),
            bookmark(2, "Barre/Dev", "rust"),
            bookmark(3, "Barre", "b"),
            bookmark(4, "Barre/Dev/Web", "mdn"),
            bookmark(5, "Barre/Jeux", "steam"),
            bookmark(6, "Autres", "x"),
            bookmark(7, "", "racine"),
        ];
        let names: Vec<String> = folder_items(&all, "Barre")
            .into_iter()
            .map(|item| match item {
                BarItem::Bookmark(b) => b.title,
                BarItem::Folder { name, .. } => format!("[{name}]"),
            })
            .collect();
        assert_eq!(names, ["a", "[Dev]", "b", "[Jeux]"]);

        let dev = folder_items(&all, "Barre/Dev");
        assert_eq!(dev.len(), 2);
        assert_eq!(dev[1], BarItem::Folder { name: "Web".into(), path: "Barre/Dev/Web".into() });

        let root: Vec<_> = folder_items(&all, "").into_iter().map(|i| matches!(i, BarItem::Folder { .. })).collect();
        assert_eq!(root, [true, true, false], "Barre, Autres, puis le favori à la racine");
    }

    #[test]
    fn drops_resolve_to_a_folder_and_a_neighbour() {
        let all = [
            bookmark(1, "Barre", "a"),
            bookmark(2, "Barre/Dev", "rust"),
            bookmark(3, "Barre", "b"),
            bookmark(4, "Barre", "c"),
        ];
        // Barre : a, [Dev], b, c.
        assert_eq!(drop_target(&all, "Barre", BarDrop::Beside { index: 0, after: false }), ("Barre".into(), Some(1)));
        assert_eq!(drop_target(&all, "Barre", BarDrop::Beside { index: 0, after: true }), ("Barre".into(), Some(2)));
        assert_eq!(drop_target(&all, "Barre", BarDrop::Beside { index: 3, after: true }), ("Barre".into(), None));
        assert_eq!(drop_target(&all, "Barre", BarDrop::Into(1)), ("Barre/Dev".into(), None));
        // « Dans » un favori : reste à la fin du dossier affiché.
        assert_eq!(drop_target(&all, "Barre", BarDrop::Into(0)), ("Barre".into(), None));
    }

    #[test]
    fn top_level_folders() {
        let all = [bookmark(1, "Barre/Dev", "a"), bookmark(2, "", "b"), bookmark(3, "Autres", "c"), bookmark(4, "Barre", "d")];
        assert_eq!(top_folders(&all), ["Barre", "Autres"]);
        assert_eq!(all_folders(&all), ["Barre", "Barre/Dev", "Autres"]);
    }

    #[test]
    fn a_slot_receives_before_into_and_after() {
        let slot = |is_folder| Slot { folder: "Barre".into(), index: Some(2), is_folder, dragged: None, vertical: true };
        let bounds = Bounds::new(point(px(10.), px(100.)), gpui::size(px(200.), px(40.)));
        let at = |slot: Slot, y: f32| slot.drop_at(point(px(50.), px(100. + y)), bounds);
        assert_eq!(at(slot(false), 5.), BarDrop::Beside { index: 2, after: false });
        assert_eq!(at(slot(false), 35.), BarDrop::Beside { index: 2, after: true });
        assert_eq!(at(slot(true), 20.), BarDrop::Into(2));
        assert_eq!(at(slot(true), 2.), BarDrop::Beside { index: 2, after: false });
        let back = Slot { index: None, ..slot(true) };
        assert_eq!(at(back, 20.), BarDrop::End);
        assert_eq!(drop_target(&[bookmark(1, "Barre", "a")], "Barre", BarDrop::End), ("Barre".into(), None));
    }
}

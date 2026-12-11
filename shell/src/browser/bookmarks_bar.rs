//! Barre de favoris : le contenu d'un dossier de marque-pages, sous la barre
//! d'outils. Les sous-dossiers s'ouvrent en menu ; ce qui ne tient pas en
//! largeur passe dans le menu « » » au bout de la barre.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    Anchor, AnyElement, Context, Div, MouseButton, Pixels, SharedString, TextRun, Window, canvas,
    div, img, point, prelude::*, px,
};

use super::overlay::OverlayKind;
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

#[derive(Default)]
pub(super) struct BarState {
    /// Tous les marque-pages, dans l'ordre d'ajout.
    pub bookmarks: Vec<Bookmark>,
    /// Largeur disponible, mesurée à l'image précédente.
    pub width: Rc<Cell<Pixels>>,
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

    /// Relit les favoris après un changement.
    pub(super) fn refresh_bar(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn render_bookmarks_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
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
                .h(sp(26.))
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
        div()
            .h(sp(32.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .px(sp(8.))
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
        let base = div()
            .id(("bar-item", index))
            .occlude()
            .h(sp(26.))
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
                base.on_click(cx.listener(move |this, event: &gpui::ClickEvent, _, cx| {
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
                base.tooltip(crate::ui::tooltip(format!("{title}\n{}", bookmark.url)))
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
        Bookmark { id, url: format!("https://{title}.test/"), title: title.into(), folder: folder.into(), created: 0 }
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
    fn top_level_folders() {
        let all = [bookmark(1, "Barre/Dev", "a"), bookmark(2, "", "b"), bookmark(3, "Autres", "c"), bookmark(4, "Barre", "d")];
        assert_eq!(top_folders(&all), ["Barre", "Autres"]);
    }
}

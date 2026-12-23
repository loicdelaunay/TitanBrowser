//! Panneau d'un favori : son nom et son dossier. Il s'ouvre sous l'étoile
//! quand on ajoute une page, pour choisir tout de suite où la ranger, et
//! sert ensuite à la modifier.

use std::time::Duration;

use gpui::{Anchor, ClickEvent, Context, Div, Entity, Pixels, Point, Subscription, Window, div, point, prelude::*, px};

use super::bookmarks_bar::all_folders;
use super::overlay::{OverlayKind, Tag};
use super::{Browser, is_web_url, now};
use crate::assets::Icon;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{filled_button, icon, text_button};

/// Dernier dossier choisi, proposé au favori suivant.
const LAST_FOLDER: &str = "bookmark_folder";

pub(super) struct BookmarkEditor {
    id: i64,
    /// Favori tout juste ajouté (seul le titre du panneau change).
    added: bool,
    name: Entity<TextInput>,
    new_folder: Entity<TextInput>,
    _subscriptions: [Subscription; 2],
}

/// Chemin d'un nouveau dossier `name` dans `parent`. Le « / » sépare les
/// dossiers : il n'a pas sa place dans un nom.
fn new_folder_path(parent: &str, name: &str) -> Option<String> {
    let name = name.split('/').map(str::trim).filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" ");
    match (name.is_empty(), parent) {
        (true, _) => None,
        (false, "") => Some(name),
        (false, parent) => Some(format!("{parent}/{name}")),
    }
}

impl Browser {
    /// Étoile, Ctrl+D : ajoute la page et demande où la ranger ; déjà en
    /// favori, ouvre de quoi la modifier ou la retirer.
    pub(super) fn toggle_bookmark(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.overlay.as_ref().map(|overlay| &overlay.kind), Some(OverlayKind::BookmarkEditor)) {
            return self.close_overlay(cx);
        }
        // Ce clic sur l'étoile vient de fermer le panneau : il ne le rouvre pas.
        if self.last_overlay_close.take().is_some_and(|(tag, at)| tag == Tag::BookmarkEditor && at.elapsed() < Duration::from_millis(300)) {
            return;
        }
        let Some(tab) = self.tabs.get(self.active).filter(|tab| tab.is_web() && is_web_url(&tab.url)) else { return };
        let (url, title) = (tab.url.clone(), tab.display_title());
        self.bookmark_page(&url, &title, None, window, cx);
    }

    /// Ajoute une adresse aux favoris (si elle n'y est pas) et ouvre le panneau
    /// à `position`, ou sous l'étoile.
    pub(super) fn bookmark_page(&mut self, url: &str, title: &str, position: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let added = !self.is_bookmarked(url);
        if added {
            let folder = self.default_bookmark_folder();
            self.with_store(|store| store.add_bookmark(url, title, &folder, now()));
            self.refresh_bar(cx);
        }
        if let Some(id) = self.bar.bookmarks.iter().find(|bookmark| bookmark.url == url).map(|bookmark| bookmark.id) {
            self.edit_bookmark(id, added, position, window, cx);
        }
    }

    /// Dernier dossier choisi, s'il existe encore ; sinon celui de la barre.
    fn default_bookmark_folder(&self) -> String {
        let last = self.store.as_ref().and_then(|store| store.get_value(LAST_FOLDER).ok().flatten());
        last.filter(|last| all_folders(&self.bar.bookmarks).contains(last)).unwrap_or_else(|| self.bar_folder())
    }

    pub(super) fn edit_bookmark(&mut self, id: i64, added: bool, position: Option<Point<Pixels>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bookmark) = self.bar.bookmarks.iter().find(|bookmark| bookmark.id == id).cloned() else { return };
        let name = cx.new(|cx| {
            let mut input = TextInput::new("Nom du favori", window, cx);
            input.set_text(bookmark.title, cx);
            input
        });
        let new_folder = cx.new(|cx| TextInput::new("Nouveau dossier ici", window, cx));
        let subscriptions = [
            cx.subscribe_in(&name, window, |this, _, event, _, cx| {
                if matches!(event, TextInputEvent::Submit(_) | TextInputEvent::Cancel) {
                    this.close_overlay(cx);
                }
            }),
            cx.subscribe_in(&new_folder, window, |this, _, event, _, cx| match event {
                TextInputEvent::Submit(_) => this.create_bookmark_folder(cx),
                TextInputEvent::Cancel => this.close_overlay(cx),
                _ => {},
            }),
        ];
        let (position, anchor) = match position {
            Some(position) => (position, Anchor::TopLeft),
            None => {
                let star = self.star_corner.get().unwrap_or_else(|| point(window.viewport_size().width - px(16.), px(84.)));
                (star, Anchor::TopRight)
            },
        };
        self.open_overlay(OverlayKind::BookmarkEditor, position, anchor, cx);
        name.update(cx, |input, cx| input.focus_and_select_all(window, cx));
        self.bookmark_editor = Some(BookmarkEditor { id, added, name, new_folder, _subscriptions: subscriptions });
    }

    /// Panneau fermé : le nom saisi est gardé.
    pub(super) fn finish_bookmark_editor(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.bookmark_editor.take() else { return };
        let name = editor.name.read(cx).text().trim().to_owned();
        let changed = self.bar.bookmarks.iter().any(|bookmark| bookmark.id == editor.id && bookmark.title != name);
        if changed && !name.is_empty() {
            self.with_store(|store| store.rename_bookmark(editor.id, &name));
            self.refresh_bar(cx);
        }
    }

    fn move_edited_bookmark(&mut self, folder: &str, cx: &mut Context<Self>) {
        let Some(id) = self.bookmark_editor.as_ref().map(|editor| editor.id) else { return };
        if let Some(store) = self.store.as_mut()
            && let Err(error) = store.move_bookmark(id, folder, None).and_then(|()| store.set_value(LAST_FOLDER, folder))
        {
            log::error!("déplacement du favori : {error:#}");
        }
        self.refresh_bar(cx);
    }

    fn create_bookmark_folder(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = &self.bookmark_editor else { return };
        let (id, input) = (editor.id, editor.new_folder.clone());
        let parent = self.bar.bookmarks.iter().find(|bookmark| bookmark.id == id).map(|b| b.folder.clone()).unwrap_or_default();
        if let Some(path) = new_folder_path(&parent, input.read(cx).text()) {
            input.update(cx, |input, cx| input.set_text("", cx));
            self.move_edited_bookmark(&path, cx);
        }
    }

    pub(super) fn render_bookmark_editor(&self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let Some(editor) = &self.bookmark_editor else { return div() };
        let Some(bookmark) = self.bar.bookmarks.iter().find(|bookmark| bookmark.id == editor.id) else { return div() };
        let field = |input: &Entity<TextInput>| {
            div()
                .flex_1()
                .min_w_0()
                .h(sp(36.))
                .px(sp(10.))
                .flex()
                .items_center()
                .rounded(shape::SMALL)
                .bg(theme.surface_container_highest)
                .body_medium()
                .child(input.clone())
        };

        // La barre et le dossier du favori sont proposés même vides.
        let bar = self.bar_folder();
        let mut folders = all_folders(&self.bar.bookmarks);
        if !bar.is_empty() && !folders.contains(&bar) {
            folders.insert(0, bar.clone());
        }
        folders.insert(0, String::new());
        let hover = theme.hover(theme.on_surface);
        let mut list = div().id("bookmark-folders").max_h(sp(216.)).overflow_y_scroll().flex().flex_col();
        for (index, folder) in folders.into_iter().enumerate() {
            let selected = folder == bookmark.folder;
            let (depth, label) = match folder.rsplit_once('/') {
                Some((parent, name)) => (parent.matches('/').count() + 1, name.to_owned()),
                None if folder.is_empty() => (0, if bar.is_empty() { "Barre de favoris" } else { "Sans dossier" }.to_owned()),
                None => (0, folder.clone()),
            };
            let glyph = if folder.is_empty() { Icon::Bookmarks } else { Icon::Folder };
            let color = if selected { theme.on_secondary_container } else { theme.on_surface };
            list = list.child(
                div()
                    .id(("bookmark-folder", index))
                    .h(sp(32.))
                    .flex_none()
                    .pl(sp(8. + 16. * depth as f32))
                    .pr(sp(8.))
                    .flex()
                    .items_center()
                    .gap(sp(8.))
                    .rounded(shape::SMALL)
                    .body_medium()
                    .text_color(color)
                    .when(selected, |row| row.bg(theme.secondary_container))
                    .when(!selected, |row| row.hover(move |style| style.bg(hover)))
                    .child(icon(glyph, ic(18.), color))
                    .child(div().flex_1().min_w_0().truncate().child(label))
                    .children(selected.then(|| icon(Icon::Check, ic(16.), color)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.move_edited_bookmark(&folder, cx))),
            );
        }

        // Le dossier choisi peut être plus bas dans la liste.
        let place = if bookmark.folder.is_empty() { "Dossier".to_owned() } else { format!("Dossier : {}", bookmark.folder.replace('/', " › ")) };
        let id = editor.id;
        div()
            .w(sp(320.))
            .p(sp(14.))
            .flex()
            .flex_col()
            .gap(sp(10.))
            .child(div().title_medium().child(if editor.added { "Favori ajouté" } else { "Modifier le favori" }))
            .child(div().flex().child(field(&editor.name)))
            .child(div().truncate().label_medium().text_color(theme.on_surface_variant).child(place))
            .child(list)
            .child(
                div().flex().items_center().gap(sp(4.)).child(field(&editor.new_folder)).child(
                    text_button("bookmark-folder-new", "Créer", theme.primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.create_bookmark_folder(cx))),
                ),
            )
            .child(
                div()
                    .flex()
                    .justify_between()
                    .child(text_button("bookmark-remove", "Supprimer", theme.error).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.with_store(|store| store.remove_bookmark_id(id));
                            this.refresh_bar(cx);
                            this.close_overlay(cx);
                        },
                    )))
                    .child(
                        filled_button("bookmark-done", "Terminé", &theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_overlay(cx))),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_folders_go_inside_the_chosen_one() {
        assert_eq!(new_folder_path("Barre/Serveurs", " NAS "), Some("Barre/Serveurs/NAS".into()));
        assert_eq!(new_folder_path("", "Recettes"), Some("Recettes".into()));
        assert_eq!(new_folder_path("Barre", "a / b"), Some("Barre/a b".into()));
        assert_eq!(new_folder_path("Barre", " / "), None);
    }
}

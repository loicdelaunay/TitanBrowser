//! Dialogues ouverts par une page : `alert()`, `confirm()`, `prompt()`, et le
//! sélecteur de fichiers d'un `<input type=file>`.

use gpui::{Context, Div, Entity, Focusable, PathPromptOptions, Stateful, Subscription, Window, div, prelude::*, px};
use titanfox_ipc::{DialogKind, ShellMsg, TabId};

use super::{Browser, host_of};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, sp};
use crate::ui::{filled_button, text_button};

pub(super) struct PageDialog {
    pub kind: DialogKind,
    pub message: String,
    /// Site qui pose la question : le dialogue ne doit pas pouvoir passer
    /// pour un message du navigateur.
    pub origin: String,
    pub input: Option<Entity<TextInput>>,
    /// Mot de passe ([`DialogKind::Login`]).
    pub password: Option<Entity<TextInput>>,
    _subscriptions: Vec<Subscription>,
}

/// Dialogue de renommage d'un favori (barre de favoris ou page Marque-pages).
pub(super) struct RenameBookmark {
    pub id: i64,
    pub url: String,
    pub input: Entity<TextInput>,
    _subscription: Subscription,
}

impl Browser {
    pub(super) fn show_page_dialog(
        &mut self,
        tab: TabId,
        kind: DialogKind,
        message: String,
        default: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let origin = self.index_of(tab).and_then(|i| host_of(&self.tabs[i].url)).unwrap_or_else(|| "Cette page".into());
        // Le serveur qui demande, vu par le moteur : l'adresse de l'onglet peut
        // encore être celle de la page précédente.
        let origin = if kind == DialogKind::Login { default.clone() } else { origin };
        let mut password = None;
        let (input, subscriptions) = if kind == DialogKind::Login {
            let user = cx.new(|cx| TextInput::new("Identifiant", window, cx));
            let secret = cx.new(|cx| TextInput::new("Mot de passe", window, cx).masked());
            let next = secret.clone();
            let subscriptions = vec![
                cx.subscribe_in(&user, window, move |this, _, event, window, cx| match event {
                    TextInputEvent::Submit(_) => next.update(cx, |input, cx| input.focus_and_select_all(window, cx)),
                    TextInputEvent::Cancel => this.answer_page_dialog(false, None, cx),
                    _ => {},
                }),
                cx.subscribe_in(&secret, window, |this, _, event, _, cx| match event {
                    TextInputEvent::Submit(_) => this.accept_page_dialog(cx),
                    TextInputEvent::Cancel => this.answer_page_dialog(false, None, cx),
                    _ => {},
                }),
            ];
            user.update(cx, |input, cx| input.focus_and_select_all(window, cx));
            password = Some(secret);
            (Some(user), subscriptions)
        } else if kind == DialogKind::Prompt {
            let input = cx.new(|cx| TextInput::new("", window, cx));
            input.update(cx, |input, cx| input.set_text(default, cx));
            let subscription = cx.subscribe_in(&input, window, |this, input, event, _, cx| match event {
                TextInputEvent::Submit(_) => {
                    let value = input.read(cx).text().to_owned();
                    this.answer_page_dialog(true, Some(value), cx);
                },
                TextInputEvent::Cancel => this.answer_page_dialog(false, None, cx),
                _ => {},
            });
            input.update(cx, |input, cx| input.focus_and_select_all(window, cx));
            (Some(input), vec![subscription])
        } else {
            (None, Vec::new())
        };
        self.page_dialog = Some(PageDialog { kind, message, origin, input, password, _subscriptions: subscriptions });
        // La page est cachée pendant que le dialogue est ouvert.
        self.sync_content();
        cx.notify();
    }

    /// « OK », avec ce qui a été saisi.
    fn accept_page_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.page_dialog.as_ref() else { return };
        let text = |input: &Option<Entity<TextInput>>| input.as_ref().map(|input| input.read(cx).text().to_owned());
        let value = match text(&dialog.password) {
            Some(password) => Some(serde_json::json!({ "user": text(&dialog.input).unwrap_or_default(), "password": password }).to_string()),
            None => text(&dialog.input),
        };
        self.answer_page_dialog(true, value, cx);
    }

    pub(super) fn answer_page_dialog(&mut self, ok: bool, value: Option<String>, cx: &mut Context<Self>) {
        if self.page_dialog.take().is_some() {
            self.send(ShellMsg::DialogResult { ok, value });
            self.sync_content();
            cx.notify();
        }
    }

    /// Sélecteur de fichiers du système, puis réponse au moteur.
    pub(super) fn pick_files(&mut self, multiple: bool, directory: bool, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !directory,
            directories: directory,
            multiple,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            let paths = match receiver.await {
                Ok(Ok(Some(paths))) => Some(paths.into_iter().map(|p| p.to_string_lossy().into_owned()).collect()),
                _ => None,
            };
            let _ = this.update(cx, |this, _| this.send(ShellMsg::FilesResult { paths }));
        })
        .detach();
    }

    pub(super) fn render_page_dialog(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let theme = Theme::get(cx);
        let dialog = self.page_dialog.as_ref()?;
        let mut body = div()
            .w(sp(420.))
            .p(sp(24.))
            .flex()
            .flex_col()
            .gap(sp(16.))
            .rounded(px(28.))
            .bg(theme.surface_container_high)
            .text_color(theme.on_surface)
            .child(div().title_large().child(if dialog.kind == DialogKind::Login {
                format!("Connexion à {}", dialog.origin)
            } else {
                format!("{} indique :", dialog.origin)
            }))
            .when(!dialog.message.is_empty(), |body| body.child(
                div()
                    .id("page-dialog-message")
                    .max_h(px(320.))
                    .overflow_y_scroll()
                    .body_medium()
                    .text_color(theme.on_surface_variant)
                    .child(dialog.message.clone()),
            ));
        for input in dialog.input.iter().chain(&dialog.password) {
            body = body.child(
                div()
                    .h(sp(40.))
                    .px(sp(12.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .border_2()
                    .border_color(theme.primary)
                    .body_large()
                    .child(input.clone()),
            );
        }
        // Tabulation : de l'identifiant au mot de passe, et retour.
        if let (Some(user), Some(secret)) = (dialog.input.clone(), dialog.password.clone()) {
            body = body.capture_key_down(cx.listener(move |_, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "tab" {
                    cx.stop_propagation();
                    let next = if user.focus_handle(cx).is_focused(window) { &secret } else { &user };
                    next.update(cx, |input, cx| input.focus_and_select_all(window, cx));
                }
            }));
        }
        let mut buttons = div().flex().justify_end().gap(sp(8.));
        if dialog.kind != DialogKind::Alert {
            buttons = buttons.child(
                text_button("page-dialog-cancel", "Annuler", theme.primary)
                    .on_click(cx.listener(|this, _, _, cx| this.answer_page_dialog(false, None, cx))),
            );
        }
        buttons = buttons.child(filled_button("page-dialog-ok", if dialog.kind == DialogKind::Login { "Se connecter" } else { "OK" }, &theme)
            .on_click(cx.listener(|this, _, _, cx| this.accept_page_dialog(cx))));
        body = body.child(buttons);
        Some(
            div()
                .id("page-dialog-scrim")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.on_surface.opacity(0.32))
                .child(body),
        )
    }

    // --- Renommage d'un favori -------------------------------------------

    pub(super) fn start_rename_bookmark(&mut self, id: i64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bookmark) = self
            .bar
            .bookmarks
            .iter()
            .chain(self.page_data.bookmarks.iter())
            .find(|b| b.id == id)
            .cloned()
        else {
            return;
        };
        let input = cx.new(|cx| TextInput::new("Nom du favori", window, cx));
        input.update(cx, |input, cx| input.set_text(bookmark.title.clone(), cx));
        let subscription = cx.subscribe_in(&input, window, |this, _, event, _, cx| match event {
            TextInputEvent::Submit(_) => this.confirm_rename_bookmark(cx),
            TextInputEvent::Cancel => this.cancel_rename_bookmark(cx),
            _ => {},
        });
        input.update(cx, |input, cx| input.focus_and_select_all(window, cx));
        self.rename_bookmark = Some(RenameBookmark { id, url: bookmark.url, input, _subscription: subscription });
        self.sync_content();
        cx.notify();
    }

    pub(super) fn confirm_rename_bookmark(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.rename_bookmark.take() else { return };
        let title = dialog.input.read(cx).text().trim().to_owned();
        if !title.is_empty() {
            self.with_store(|store| store.rename_bookmark(dialog.id, &title));
            self.refresh_bar(cx);
        }
        self.sync_content();
        cx.notify();
    }

    pub(super) fn cancel_rename_bookmark(&mut self, cx: &mut Context<Self>) {
        if self.rename_bookmark.take().is_some() {
            self.sync_content();
            cx.notify();
        }
    }

    pub(super) fn render_rename_bookmark_dialog(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let theme = Theme::get(cx);
        let dialog = self.rename_bookmark.as_ref()?;
        let body = div()
            .w(sp(420.))
            .p(sp(24.))
            .flex()
            .flex_col()
            .gap(sp(16.))
            .rounded(px(28.))
            .bg(theme.surface_container_high)
            .text_color(theme.on_surface)
            .child(div().title_large().child("Renommer le favori"))
            .child(div().truncate().body_small().text_color(theme.on_surface_variant).child(dialog.url.clone()))
            .child(
                div()
                    .h(sp(40.))
                    .px(sp(12.))
                    .flex()
                    .items_center()
                    .rounded(px(8.))
                    .border_2()
                    .border_color(theme.primary)
                    .body_large()
                    .child(dialog.input.clone()),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(sp(8.))
                    .child(
                        text_button("rename-bookmark-cancel", "Annuler", theme.primary)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_rename_bookmark(cx))),
                    )
                    .child(
                        filled_button("rename-bookmark-ok", "Enregistrer", &theme)
                            .on_click(cx.listener(|this, _, _, cx| this.confirm_rename_bookmark(cx))),
                    ),
            );
        Some(
            div()
                .id("rename-bookmark-scrim")
                .occlude()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(theme.on_surface.opacity(0.32))
                .child(body),
        )
    }
}

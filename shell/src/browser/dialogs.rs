//! Dialogues ouverts par une page : `alert()`, `confirm()`, `prompt()`, et le
//! sélecteur de fichiers d'un `<input type=file>`.

use gpui::{Context, Div, Entity, FocusHandle, Focusable, PathPromptOptions, Stateful, Subscription, Window, div, prelude::*, px};
use titanfox_ipc::{DialogKind, LoginChallenge, ShellMsg, TabId};

use super::{Browser, host_of};
use crate::assets::Icon;
use crate::passwords::{self, site};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, ic, sp};
use crate::ui::{filled_button, icon, text_button};

pub(super) struct PageDialog {
    pub kind: DialogKind,
    pub message: String,
    /// Site qui pose la question : le dialogue ne doit pas pouvoir passer
    /// pour un message du navigateur.
    pub origin: String,
    pub input: Option<Entity<TextInput>>,
    /// Mot de passe ([`DialogKind::Login`]).
    pub password: Option<Entity<TextInput>>,
    login: Option<LoginRequest>,
    _subscriptions: Vec<Subscription>,
}

/// Serveur qui demande des identifiants.
struct LoginRequest {
    challenge: LoginChallenge,
    /// Case « Se souvenir de ces identifiants », accessible au clavier.
    remember: bool,
    focus: FocusHandle,
}

/// Le coffre existe-t-il sur cet ordinateur ?
const CAN_REMEMBER: bool = cfg!(any(windows, target_os = "macos"));

/// Ce que la fenêtre de connexion dit du serveur.
fn login_lines(challenge: &LoginChallenge) -> String {
    let mut lines = Vec::new();
    if challenge.refused {
        lines.push("Identifiant ou mot de passe refusé.".to_owned());
    }
    if challenge.proxy {
        lines.push("Le serveur mandataire (proxy) de votre réseau demande vos identifiants.".into());
    } else if !challenge.own {
        lines.push("Ce n'est pas le site affiché : un élément de la page vient de ce serveur.".into());
    }
    let realm: String = challenge.realm.trim().chars().take(200).collect();
    if !realm.is_empty() {
        lines.push(format!("Le site indique : « {realm} »"));
    }
    if !challenge.proxy && site::is_insecure(&challenge.server) {
        lines.push("Connexion non chiffrée : le mot de passe peut être lu sur le réseau.".into());
    }
    lines.join("\n")
}

/// Répondre seul avec des identifiants gardés ? Pas s'ils viennent d'être
/// refusés, ni pour l'image d'un autre site, ni sur une connexion que
/// n'importe qui peut détourner.
fn answers_alone(challenge: &LoginChallenge) -> bool {
    !challenge.refused && (challenge.proxy || (challenge.own && !site::is_insecure(&challenge.server)))
}

fn login_answer(user: &str, password: &str) -> String {
    serde_json::json!({ "user": user, "password": password }).to_string()
}

/// Dialogue de renommage d'un favori (barre de favoris ou page Marque-pages).
pub(super) struct RenameBookmark {
    pub id: i64,
    pub url: String,
    pub input: Entity<TextInput>,
    _subscription: Subscription,
}

impl Browser {
    /// Un serveur demande des identifiants : ceux dont on se souvient, ou la
    /// question. En navigation privée, rien ne part sans un clic et rien n'est gardé.
    pub(super) fn on_login_challenge(&mut self, tab: TabId, challenge: LoginChallenge, window: &mut Window, cx: &mut Context<Self>) {
        let saved = self.known_vault().and_then(|vault| vault.http_login(&challenge.server, &challenge.realm).ok().flatten());
        if let Some(saved) = &saved
            && !self.is_private()
            && answers_alone(&challenge)
        {
            self.send(ShellMsg::DialogResult { ok: true, value: Some(login_answer(&saved.username, saved.password.expose())) });
            return;
        }
        let server = challenge.server.strip_prefix("https://").unwrap_or(&challenge.server).to_owned();
        self.show_page_dialog(tab, DialogKind::Login, login_lines(&challenge), server, window, cx);
        let Some(dialog) = self.page_dialog.as_mut() else { return };
        if let Some(saved) = &saved
            && let (Some(user), Some(secret)) = (&dialog.input, &dialog.password)
        {
            user.update(cx, |input, cx| input.set_text(saved.username.clone(), cx));
            // Refusé : le mot de passe est à retaper.
            if !challenge.refused {
                secret.update(cx, |input, cx| input.set_text(saved.password.expose().to_owned(), cx));
            }
            secret.update(cx, |input, cx| input.focus_and_select_all(window, cx));
        }
        dialog.login = Some(LoginRequest { challenge, remember: saved.is_some(), focus: cx.focus_handle() });
    }

    /// Garde ou oublie les identifiants donnés, selon la case.
    fn remember_login(&mut self, request: &LoginRequest, user: &str, password: &str, cx: &mut Context<Self>) {
        if !CAN_REMEMBER || self.is_private() {
            return;
        }
        let LoginChallenge { server, realm, .. } = &request.challenge;
        let result = if request.remember {
            passwords::vault(&self.profile.data_dir)
                .and_then(|vault| vault.save_http_login(server, realm, user, &password.into(), passwords::now_ms()))
        } else {
            match self.known_vault() {
                Some(vault) => vault.http_login(server, realm).and_then(|known| known.map_or(Ok(()), |known| vault.remove_http_login(&known.id))),
                None => Ok(()),
            }
        };
        if let Err(error) = result {
            log::warn!("identifiants du serveur non enregistrés : {error:#}");
            self.show_toast(format!("Identifiants non enregistrés : {error:#}."), None, cx);
        }
        self.passwords_changed(cx);
    }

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
        self.page_dialog = Some(PageDialog { kind, message, origin, input, password, login: None, _subscriptions: subscriptions });
        // La page est cachée pendant que le dialogue est ouvert.
        self.sync_content();
        cx.notify();
    }

    /// « OK », avec ce qui a été saisi.
    fn accept_page_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.page_dialog.as_mut() else { return };
        let login = dialog.login.take();
        let text = |input: &Option<Entity<TextInput>>| input.as_ref().map(|input| input.read(cx).text().to_owned());
        let value = match text(&dialog.password) {
            Some(password) => {
                let user = text(&dialog.input).unwrap_or_default();
                if let Some(login) = &login {
                    self.remember_login(login, &user, &password, cx);
                }
                Some(login_answer(&user, &password))
            },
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

    fn toggle_remember_login(&mut self, cx: &mut Context<Self>) {
        if let Some(login) = self.page_dialog.as_mut().and_then(|dialog| dialog.login.as_mut()) {
            login.remember = !login.remember;
        }
        cx.notify();
    }

    pub(super) fn render_page_dialog(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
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
        // Tabulation : l'identifiant, le mot de passe, la case, puis retour.
        let remember = dialog.login.as_ref().filter(|_| CAN_REMEMBER && !self.is_private()).map(|login| login.focus.clone());
        if let (Some(user), Some(secret)) = (dialog.input.clone(), dialog.password.clone()) {
            body = body.capture_key_down(cx.listener(move |_, event: &gpui::KeyDownEvent, window, cx| {
                if event.keystroke.key == "tab" {
                    cx.stop_propagation();
                    let back = event.keystroke.modifiers.shift;
                    let (on_user, on_secret) = (user.focus_handle(cx).is_focused(window), secret.focus_handle(cx).is_focused(window));
                    match &remember {
                        Some(focus) if (on_secret && !back) || (on_user && back) => {
                            window.focus(focus, cx);
                            cx.notify();
                        },
                        _ => {
                            let to_secret = if back { !on_user && !on_secret } else { on_user };
                            let next = if to_secret || (remember.is_none() && on_user) { &secret } else { &user };
                            next.update(cx, |input, cx| input.focus_and_select_all(window, cx));
                        },
                    }
                }
            }));
        }
        if let Some(login) = dialog.login.as_ref().filter(|_| CAN_REMEMBER && !self.is_private()) {
            let (on, focus) = (login.remember, login.focus.clone());
            let focused = focus.is_focused(window);
            let square = div().size(sp(18.)).flex_none().flex().items_center().justify_center().rounded(px(4.));
            body = body.child(
                div()
                    .id("page-dialog-remember")
                    .track_focus(&focus)
                    .p(sp(6.))
                    .rounded(px(8.))
                    .border_2()
                    .border_color(if focused { theme.primary } else { gpui::transparent_black() })
                    .flex()
                    .items_center()
                    .gap(sp(12.))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_remember_login(cx)))
                    // Espace : GPUI en fait un clic.
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| match event.keystroke.key.as_str() {
                        "enter" => this.accept_page_dialog(cx),
                        "escape" => this.answer_page_dialog(false, None, cx),
                        _ => {},
                    }))
                    .child(if on {
                        square.bg(theme.primary).child(icon(Icon::Check, ic(14.), theme.on_primary))
                    } else {
                        square.border_2().border_color(theme.on_surface_variant)
                    })
                    .child(div().flex_1().body_medium().child("Se souvenir de ces identifiants")),
            );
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_logins_only_leave_alone_for_the_right_server() {
        let asked = |server: &str| LoginChallenge { server: server.into(), realm: "Coulisses".into(), own: true, proxy: false, refused: false };
        assert!(answers_alone(&asked("https://exemple.fr")));
        assert!(answers_alone(&asked("http://localhost:8080")));
        // Sans chiffrement, le clic reste nécessaire.
        assert!(!answers_alone(&asked("http://exemple.fr")));
        assert!(!answers_alone(&LoginChallenge { refused: true, ..asked("https://exemple.fr") }));
        assert!(!answers_alone(&LoginChallenge { own: false, ..asked("https://exemple.fr") }));
        assert!(login_lines(&asked("http://exemple.fr")).contains("non chiffrée"));
        assert!(!login_lines(&asked("https://exemple.fr")).contains("non chiffrée"));
    }
}

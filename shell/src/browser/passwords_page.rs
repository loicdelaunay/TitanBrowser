//! Page `titanfox://passwords` : chercher, montrer, copier, modifier, ajouter
//! et supprimer les identifiants, repérer les mots de passe faibles ou
//! réutilisés, importer et exporter. Et la section des réglages.
//!
//! La page ne garde en mémoire que les sites et les noms : un mot de passe
//! n'est lu dans le coffre qu'au moment de le montrer ou de le copier, après
//! la confirmation du système quand elle existe.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use gpui::{
    ClickEvent, ClipboardItem, Context, Div, Entity, PathPromptOptions, SharedString, Subscription, Window, div, img, prelude::*, px,
};
use zeroize::Zeroizing;

use super::Browser;
use super::settings_page::{Block, Row};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::passwords::consent::{self, Consent};
use crate::passwords::strength::{self, Issue};
use crate::passwords::vault::Saved;
use crate::passwords::{self, Login, Secret, Vault, clipboard, csv, now_ms, site};
use crate::platform;
use crate::settings::EngineKind;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, shape};
use crate::ui::{card, chip, divider, filled_button, icon, icon_button, switch, text_button, tooltip};

/// Une confirmation du système vaut pour la minute qui suit (sauf l'export).
const CONSENT_LIFE: Duration = Duration::from_secs(60);
/// Un mot de passe montré se cache tout seul.
const REVEAL_LIFE: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct PageState {
    /// Serveurs protégés : enregistrement, adresse, ce qu'ils protègent, identifiant.
    servers: Vec<(String, String, String, String)>,
    inputs: Option<Inputs>,
    rows: Vec<Line>,
    never: Vec<String>,
    /// Enregistrements altérés, illisibles.
    damaged: usize,
    /// Le coffre ne s'ouvre pas.
    error: Option<String>,
    /// Dernier message : (erreur ?, texte).
    message: Option<(bool, SharedString)>,
    filter: Filter,
    editor: Option<Editor>,
    revealed: Option<(String, Secret)>,
    reveal_serial: u64,
    confirm_delete: Option<String>,
    confirm_export: bool,
    confirm_reset: bool,
    confirmed: Option<Instant>,
    /// Le système peut confirmer l'identité (`None` : pas encore demandé).
    verifies: Option<bool>,
    /// Question du système en cours : une seule à la fois.
    asking: bool,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Filter {
    #[default]
    All,
    Weak,
    Reused,
}

/// Identifiant affiché : jamais son mot de passe.
#[derive(Clone)]
struct Line {
    id: String,
    origin: String,
    username: String,
    issue: Issue,
}

struct Editor {
    /// Enregistrement modifié ; `None` : ajout.
    id: Option<String>,
    origin: String,
    shown: bool,
    error: Option<String>,
}

struct Inputs {
    search: Entity<TextInput>,
    site: Entity<TextInput>,
    username: Entity<TextInput>,
    password: Entity<TextInput>,
    note: Entity<TextInput>,
    _subscriptions: Vec<Subscription>,
}

impl Inputs {
    fn new(window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let mut input = |placeholder: &'static str| cx.new(|cx| TextInput::new(placeholder, window, cx));
        let (search, site, username, note) =
            (input("Rechercher un site ou un identifiant"), input("exemple.fr"), input("Identifiant ou adresse e-mail"), input("Note (facultatif)"));
        let password = cx.new(|cx| TextInput::new("Mot de passe", window, cx).masked());
        let mut subscriptions = vec![cx.subscribe_in(&search, window, |_, _, event, _, cx| {
            if matches!(event, TextInputEvent::Changed(_)) {
                cx.notify();
            }
        })];
        for field in [&site, &username, &password, &note] {
            subscriptions.push(cx.subscribe_in(field, window, |this, _, event, _, cx| match event {
                TextInputEvent::Submit(_) => this.save_password_editor(cx),
                TextInputEvent::Cancel => this.close_password_editor(cx),
                _ => {},
            }));
        }
        Self { search, site, username, password, note, _subscriptions: subscriptions }
    }
}

impl Line {
    fn matches(&self, query: &str, filter: Filter) -> bool {
        let kept = match filter {
            Filter::All => true,
            Filter::Weak => self.issue.weak,
            Filter::Reused => self.issue.reused > 0,
        };
        kept && query
            .split_whitespace()
            .all(|word| self.origin.contains(word) || self.username.to_lowercase().contains(word))
    }
}

fn plural(count: usize, one: &str, many: &str) -> String {
    format!("{count} {}", if count > 1 { many } else { one })
}

impl Browser {
    /// Relit le coffre, si la page est ouverte ou va l'être.
    pub(super) fn refresh_passwords_page(&mut self) {
        let read = || -> anyhow::Result<(Vec<Login>, Vec<String>, usize)> {
            match passwords::existing(&self.profile.data_dir)? {
                Some(vault) => Ok((vault.logins()?, vault.never()?, vault.damaged()?)),
                None => Ok((Vec::new(), Vec::new(), 0)),
            }
        };
        if !cfg!(any(windows, target_os = "macos")) {
            self.passwords.page.error = Some("Le gestionnaire de mots de passe n'existe que sous Windows et macOS.".into());
            return;
        }
        let result = read();
        let servers = passwords::existing(&self.profile.data_dir).ok().flatten().and_then(|vault| vault.http_logins().ok());
        let page = &mut self.passwords.page;
        page.servers = servers.unwrap_or_default().into_iter().map(|login| (login.id, login.server, login.realm, login.username)).collect();
        page.error = None;
        match result {
            Ok((logins, never, damaged)) => {
                page.damaged = damaged;
                let mut issues: HashMap<String, Issue> = strength::audit(&logins);
                page.rows = logins
                    .iter()
                    .map(|login| Line {
                        id: login.id.clone(),
                        origin: login.origin.clone(),
                        username: login.username.clone(),
                        issue: issues.remove(&login.id).unwrap_or_default(),
                    })
                    .collect();
                page.never = never;
            },
            Err(error) => {
                page.rows.clear();
                page.never.clear();
                page.error = Some(format!("{error:#}"));
            },
        }
    }

    /// La page n'est plus affichée : rien de confidentiel n'y reste.
    pub(super) fn leave_passwords_page(&mut self, cx: &mut Context<Self>) {
        let page = &mut self.passwords.page;
        page.revealed = None;
        page.confirm_export = false;
        page.confirm_delete = None;
        page.message = None;
        if page.editor.is_some() {
            self.close_password_editor(cx);
        }
    }

    fn password_message(&mut self, error: bool, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.passwords.page.message = Some((error, text.into()));
        cx.notify();
    }

    fn open_vault(&mut self, cx: &mut Context<Self>) -> Option<std::sync::Arc<Vault>> {
        match passwords::vault(&self.profile.data_dir) {
            Ok(vault) => Some(vault),
            Err(error) => {
                self.password_message(true, format!("Coffre indisponible : {error:#}."), cx);
                None
            },
        }
    }

    // --- Confirmation du système ------------------------------------------------

    /// Lance `then` après la confirmation du système. `always` : la redemander
    /// même si elle vient d'être donnée.
    fn with_consent(
        &mut self,
        reason: &'static str,
        always: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if !always && self.passwords.page.confirmed.is_some_and(|at| at.elapsed() < CONSENT_LIFE) {
            return then(self, window, cx);
        }
        if std::mem::replace(&mut self.passwords.page.asking, true) {
            return;
        }
        let handle = platform::window_id(window);
        cx.spawn_in(window, async move |this, cx| {
            let answer = cx.background_spawn(async move { consent::ask(handle, reason) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.passwords.page.asking = false;
                match answer {
                    Consent::Confirmed => this.passwords.page.confirmed = Some(Instant::now()),
                    Consent::Refused => {
                        return this.password_message(true, "Confirmation refusée : le mot de passe reste caché.", cx);
                    },
                    // La page le dit en permanence (`verifies`).
                    Consent::Unavailable => this.passwords.page.verifies = Some(false),
                }
                then(this, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_reveal(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.passwords.page.revealed.take().is_some_and(|(shown, _)| shown == id) {
            return cx.notify();
        }
        self.with_consent("Afficher un mot de passe enregistré dans TitanFox", false, window, cx, move |this, _, cx| {
            let Some(vault) = this.open_vault(cx) else { return };
            let Ok(Some(login)) = vault.login(&id) else { return };
            this.passwords.page.revealed = Some((id, login.password.clone()));
            this.passwords.page.reveal_serial += 1;
            let serial = this.passwords.page.reveal_serial;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REVEAL_LIFE).await;
                let _ = this.update(cx, |this, cx| {
                    if this.passwords.page.reveal_serial == serial {
                        this.passwords.page.revealed = None;
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
        });
    }

    fn copy_password(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.with_consent("Copier un mot de passe enregistré dans TitanFox", false, window, cx, move |this, _, cx| {
            let Some(vault) = this.open_vault(cx) else { return };
            let Ok(Some(login)) = vault.login(&id) else { return };
            match clipboard::copy(&login.password) {
                Ok(serial) => {
                    this.password_message(false, "Mot de passe copié : il sera effacé du presse-papiers dans 30 secondes.", cx);
                    // Indépendant de la fenêtre, qui peut se fermer avant.
                    cx.spawn(async move |_, cx| {
                        cx.background_executor().timer(clipboard::LIFE).await;
                        clipboard::clear(serial);
                    })
                    .detach();
                },
                Err(error) => this.password_message(true, format!("Copie impossible : {error:#}."), cx),
            }
        });
    }

    // --- Ajout et modification ------------------------------------------------------

    fn open_password_editor(&mut self, line: Option<Line>, window: &mut Window, cx: &mut Context<Self>) {
        let note = line
            .as_ref()
            .and_then(|line| self.open_vault(cx)?.login(&line.id).ok()?)
            .map_or_else(String::new, |login| login.note.expose().to_owned());
        let Some(inputs) = &self.passwords.page.inputs else { return };
        let (origin, username) = line.as_ref().map_or_else(Default::default, |line| (line.origin.clone(), line.username.clone()));
        inputs.site.update(cx, |input, cx| input.set_text(origin.clone(), cx));
        inputs.username.update(cx, |input, cx| input.set_text(username, cx));
        inputs.note.update(cx, |input, cx| input.set_text(note, cx));
        inputs.password.update(cx, |input, cx| {
            input.set_text("", cx);
            input.set_masked(true, cx);
        });
        let first = if line.is_some() { &inputs.username } else { &inputs.site };
        first.clone().update(cx, |input, cx| input.focus_and_select_all(window, cx));
        self.passwords.page.revealed = None;
        self.passwords.page.message = None;
        self.passwords.page.editor = Some(Editor { id: line.map(|line| line.id), origin, shown: false, error: None });
        cx.notify();
    }

    fn close_password_editor(&mut self, cx: &mut Context<Self>) {
        self.passwords.page.editor = None;
        if let Some(inputs) = &self.passwords.page.inputs {
            for input in [&inputs.site, &inputs.username, &inputs.password, &inputs.note] {
                input.update(cx, |input, cx| input.set_text("", cx));
            }
        }
        cx.notify();
    }

    fn save_password_editor(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(inputs)) = (&self.passwords.page.editor, &self.passwords.page.inputs) else { return };
        let id = editor.id.clone();
        let read = |input: &Entity<TextInput>| input.read(cx).text().trim().to_owned();
        let (site_text, username, note) = (read(&inputs.site), read(&inputs.username), Secret::new(read(&inputs.note)));
        let password = Secret::from(inputs.password.read(cx).text());
        let Some(vault) = self.open_vault(cx) else { return };
        let result = match (&id, site::origin_from_input(&site_text)) {
            (Some(id), _) => vault.update(id, &username, (!password.is_empty()).then_some(&password), Some(&note), now_ms()),
            (None, None) => Err(anyhow::anyhow!("indiquez l'adresse du site (exemple.fr)")),
            (None, Some(_)) if password.is_empty() => Err(anyhow::anyhow!("indiquez un mot de passe")),
            (None, Some(origin)) => match vault.logins() {
                // Pas de remplacement par mégarde.
                Ok(logins) if logins.iter().any(|l| l.origin == origin && l.username == username) => {
                    Err(anyhow::anyhow!("cet identifiant existe déjà pour ce site : modifiez-le"))
                },
                Ok(_) => vault.save(&origin, &username, &password, Some(&note), now_ms()).map(drop),
                Err(error) => Err(error),
            },
        };
        match result {
            Ok(()) => {
                self.close_password_editor(cx);
                self.password_message(false, if id.is_some() { "Identifiant modifié." } else { "Identifiant ajouté." }, cx);
                self.passwords_changed(cx);
            },
            Err(error) => {
                if let Some(editor) = &mut self.passwords.page.editor {
                    editor.error = Some(format!("Non enregistré : {error:#}."));
                }
                cx.notify();
            },
        }
    }

    fn delete_password(&mut self, id: &str, cx: &mut Context<Self>) {
        self.passwords.page.confirm_delete = None;
        let Some(vault) = self.open_vault(cx) else { return };
        match vault.remove(id, now_ms()) {
            Ok(()) => self.password_message(false, "Identifiant supprimé.", cx),
            Err(error) => self.password_message(true, format!("Non supprimé : {error:#}."), cx),
        }
        self.passwords_changed(cx);
    }

    // --- Import et export ---------------------------------------------------------------

    fn import_passwords(&mut self, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Importer".into()) });
        let profile = self.profile.data_dir.clone();
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let result = cx.background_spawn(async move { import_file(&profile, &path) }).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(text) => this.password_message(false, text, cx),
                    Err(error) => this.password_message(true, format!("Import impossible : {error:#}."), cx),
                }
                this.passwords_changed(cx);
            });
        })
        .detach();
    }

    fn export_passwords(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.passwords.page.confirm_export = false;
        self.with_consent("Exporter tous les mots de passe de TitanFox dans un fichier en clair", true, window, cx, |this, _, cx| {
            let Some(vault) = this.open_vault(cx) else { return };
            let receiver = cx.prompt_for_new_path(&platform::downloads_dir(), Some("mots-de-passe-titanfox.csv"));
            cx.spawn(async move |this, cx| {
                let Ok(Ok(Some(path))) = receiver.await else { return };
                let result = cx
                    .background_spawn(async move {
                        let logins = vault.logins()?;
                        write_private(&path, csv::export(&logins).as_bytes())?;
                        anyhow::Ok(logins.len())
                    })
                    .await;
                let _ = this.update(cx, |this, cx| match result {
                    Ok(count) => this.password_message(
                        false,
                        format!(
                            "{} : le fichier les contient en clair, supprimez-le dès que possible.",
                            plural(count, "identifiant exporté", "identifiants exportés")
                        ),
                        cx,
                    ),
                    Err(error) => this.password_message(true, format!("Export impossible : {error:#}."), cx),
                });
            })
            .detach();
        });
    }

    fn reset_vault(&mut self, cx: &mut Context<Self>) {
        self.passwords.page.confirm_reset = false;
        match Vault::set_aside(&self.profile.data_dir) {
            Ok(aside) => {
                self.passwords.failed = false;
                let name = aside.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
                self.password_message(false, format!("Nouveau coffre vide ; l'ancien est gardé sous le nom « {name} »."), cx);
            },
            Err(error) => self.password_message(true, format!("{error:#}."), cx),
        }
        self.passwords_changed(cx);
    }

    // --- Dessin ---------------------------------------------------------------------------

    pub(super) fn render_passwords_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.passwords.page.inputs.is_none() {
            self.passwords.page.inputs = Some(Inputs::new(window, cx));
            cx.spawn(async move |this, cx| {
                let verifies = cx.background_spawn(async { consent::is_available() }).await;
                let _ = this.update(cx, |this, cx| {
                    this.passwords.page.verifies = Some(verifies);
                    cx.notify();
                });
            })
            .detach();
        }
        let theme = Theme::get(cx);
        let page = &self.passwords.page;
        let inputs = page.inputs.as_ref().expect("champs créés");
        let blocked = page.error.is_some();
        let query = inputs.search.read(cx).text().trim().to_lowercase();
        let (filter, total) = (page.filter, page.rows.len());
        let weak = page.rows.iter().filter(|line| line.issue.weak).count();
        let reused = page.rows.iter().filter(|line| line.issue.reused > 0).count();
        let lines: Vec<Line> = page.rows.iter().filter(|line| line.matches(&query, filter)).cloned().collect();

        let header = div()
            .w_full()
            .pt(px(28.))
            .pb(px(12.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(div().headline_small().text_color(theme.on_surface).child("Mots de passe"))
            .child(text_button("passwords-forms", "Adresses et cartes", theme.primary).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| this.show_page(InternalPage::Autofill, window, cx),
            )))
            .child(div().flex_1())
            .child(field(&theme, None, &inputs.search).w(px(280.)))
            .children((!blocked).then(|| {
                filled_button("password-add", "Ajouter", &theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.open_password_editor(None, window, cx)))
            }));

        let mut body = div().w_full().flex().flex_col().gap(px(12.)).pb(px(32.));
        if let Some((error, text)) = &page.message {
            let (background, content) = if *error {
                (theme.error_container, theme.on_error_container)
            } else {
                (theme.secondary_container, theme.on_secondary_container)
            };
            body = body.child(
                div().w_full().px(px(16.)).py(px(10.)).rounded(shape::MEDIUM).bg(background).text_color(content).body_medium().child(text.clone()),
            );
        }
        if let Some(error) = page.error.clone() {
            body = body.child(self.render_vault_error(&theme, error, cx));
            return Self::passwords_layout(header, body);
        }
        if let Some(editor) = &page.editor
            && editor.id.is_none()
        {
            body = body.child(self.render_password_editor(&theme, cx));
        }

        if page.damaged > 0 {
            body = body.child(div().body_medium().text_color(theme.error).child(format!(
                "{} dans le coffre : la synchronisation des mots de passe est suspendue sur cet ordinateur.",
                plural(page.damaged, "enregistrement altéré est illisible", "enregistrements altérés sont illisibles")
            )));
        }
        // Dit clairement quand personne ne vérifie qui est devant l'écran.
        if total > 0 && page.verifies == Some(false) {
            body = body.child(div().body_small().text_color(theme.on_surface_variant).child(if cfg!(windows) {
                "Windows Hello n'est pas configuré sur cet ordinateur : afficher, copier ou exporter un mot de passe se fait sans \
                 confirmation. Pour en avoir une : Paramètres de Windows › Comptes › Options de connexion."
            } else {
                "Cet ordinateur ne propose pas de confirmation : afficher, copier ou exporter un mot de passe se fait sans vérifier que c'est vous."
            }));
        }

        if total > 0 {
            let choice = |id: &'static str, label: String, value: Filter, cx: &mut Context<Self>| {
                chip(id, label, filter == value, &theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.passwords.page.filter = value;
                    cx.notify();
                }))
            };
            body = body.child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(choice("passwords-all", format!("Tous ({total})"), Filter::All, cx))
                    .child(choice("passwords-weak", format!("Faibles ({weak})"), Filter::Weak, cx))
                    .child(choice("passwords-reused", format!("Réutilisés ({reused})"), Filter::Reused, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(200.))
                            .body_small()
                            .text_color(theme.on_surface_variant)
                            .child("Vérifiés sur cet ordinateur, sans rien envoyer."),
                    ),
            );
        }
        if lines.is_empty() {
            body = body.child(Self::empty_state(
                &theme,
                Icon::Key,
                if total == 0 {
                    "Aucun mot de passe : TitanFox proposera d'enregistrer ceux que vous utilisez."
                } else {
                    "Aucun résultat"
                },
            ));
        } else {
            let mut list = card(&theme).py(px(4.));
            for (index, line) in lines.iter().enumerate() {
                if index > 0 {
                    list = list.child(div().px(px(16.)).child(divider(&theme)));
                }
                let edited = self.passwords.page.editor.as_ref().is_some_and(|editor| editor.id.as_ref() == Some(&line.id));
                list = list.child(if edited {
                    div().p(px(8.)).child(self.render_password_editor(&theme, cx))
                } else {
                    self.render_password_line(&theme, index, line, cx)
                });
            }
            body = body.child(list);
        }
        body = body.children(self.render_protected_servers(&theme, cx));
        body = body.child(self.render_password_files(&theme, total, cx)).children(self.render_never_sites(&theme, cx));
        Self::passwords_layout(header, body)
    }

    fn passwords_layout(header: Div, body: Div) -> Div {
        div().size_full().flex().justify_center().px(px(24.)).child(
            div()
                .w_full()
                .max_w(px(860.))
                .h_full()
                .flex()
                .flex_col()
                .child(header)
                .child(div().id("passwords-scroll").flex_1().min_h_0().overflow_y_scroll().child(body)),
        )
    }

    /// Sites protégés (« htaccess ») dont on se souvient.
    fn render_protected_servers(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let servers = &self.passwords.page.servers;
        if servers.is_empty() {
            return None;
        }
        let mut list = card(theme).p(px(16.)).gap(px(8.)).child(div().title_small().text_color(theme.on_surface).child("Sites protégés par mot de passe")).child(
            div()
                .body_small()
                .text_color(theme.on_surface_variant)
                .child("Demandés par le serveur avant d'ouvrir la page (« htaccess »). En https, TitanFox s'y connecte seul. Propres à cet ordinateur."),
        );
        for (index, (id, server, realm, username)) in servers.iter().enumerate() {
            let id = id.clone();
            let detail = if realm.trim().is_empty() { username.clone() } else { format!("{username} · {realm}") };
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icon(Icon::Lock, px(20.), theme.on_surface_variant))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().body_large().text_color(theme.on_surface).child(shown_site(server)))
                            .child(div().truncate().body_medium().text_color(theme.on_surface_variant).child(detail)),
                    )
                    .child(text_button(("server-forget", index), "Oublier", theme.error).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if let Some(vault) = this.open_vault(cx) {
                            match vault.remove_http_login(&id) {
                                Ok(()) => this.passwords_changed(cx),
                                Err(error) => this.password_message(true, format!("Non supprimé : {error:#}."), cx),
                            }
                        }
                    }))),
            );
        }
        Some(list)
    }

    fn render_vault_error(&self, theme: &Theme, error: String, cx: &mut Context<Self>) -> Div {
        let supported = cfg!(any(windows, target_os = "macos"));
        let confirm = self.passwords.page.confirm_reset;
        card(theme)
            .p(px(16.))
            .gap(px(12.))
            .child(div().title_medium().text_color(theme.error).child("Le coffre ne s'ouvre pas"))
            .child(div().body_medium().text_color(theme.on_surface).child(error))
            .children(supported.then(|| {
                div()
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().body_medium().text_color(theme.on_surface_variant).child(
                        "Sa clé est liée à votre session sur l'ordinateur où il a été créé : copié ailleurs, il reste illisible. \
                         Pour changer d'ordinateur, utilisez la synchronisation ou un export CSV depuis l'ancien.",
                    ))
                    .child(if confirm {
                        filled_button("vault-reset", "Mettre l'ancien de côté et repartir d'un coffre vide", theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.reset_vault(cx)))
                    } else {
                        text_button("vault-reset", "Repartir d'un coffre vide…", theme.error).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.passwords.page.confirm_reset = true;
                                cx.notify();
                            },
                        ))
                    })
            }))
    }

    fn render_password_line(&mut self, theme: &Theme, index: usize, line: &Line, cx: &mut Context<Self>) -> Div {
        let favicon = self.favicon_for(&line.origin);
        let page = &self.passwords.page;
        let revealed = page.revealed.as_ref().filter(|(id, _)| *id == line.id).map(|(_, password)| password.expose().to_owned());
        let shown = revealed.is_some();
        let mut badges = div().flex().flex_none().gap(px(6.));
        let badge = |text: String| {
            div().px(px(8.)).py(px(2.)).rounded_full().bg(theme.error_container).text_color(theme.on_error_container).label_small().child(text)
        };
        if line.issue.weak {
            badges = badges.child(badge("Faible".into()));
        }
        if line.issue.reused > 0 {
            badges = badges.child(badge(format!("Aussi sur {}", plural(line.issue.reused, "autre site", "autres sites"))));
        }
        let name = if line.username.is_empty() { "Sans identifiant".to_owned() } else { line.username.clone() };
        let (reveal_id, copy_id, edit_line, delete_id) = (line.id.clone(), line.id.clone(), line.clone(), line.id.clone());
        let mut row = div()
            .w_full()
            .px(px(16.))
            .py(px(8.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(match favicon {
                Some(image) => img(image).size(px(20.)).flex_none().into_any_element(),
                None => icon(Icon::Public, px(20.), theme.on_surface_variant).into_any_element(),
            })
            .child(
                div()
                    .flex_1()
                    .min_w(px(180.))
                    .child(div().truncate().body_large().text_color(theme.on_surface).child(shown_site(&line.origin)))
                    .child(div().truncate().body_medium().text_color(theme.on_surface_variant).child(name)),
            )
            .child(badges)
            .child(
                div()
                    .w(px(180.))
                    .min_w_0()
                    .truncate()
                    .code()
                    .text_color(theme.on_surface)
                    .child(revealed.unwrap_or_else(|| "••••••••".into())),
            );
        if page.confirm_delete.as_ref() == Some(&line.id) {
            row = row
                .child(text_button(("password-keep", index), "Garder", theme.primary).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.passwords.page.confirm_delete = None;
                    cx.notify();
                })))
                .child(
                    text_button(("password-delete-sure", index), "Supprimer", theme.error)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.delete_password(&delete_id, cx))),
                );
            return row;
        }
        let username = line.username.clone();
        row.child(
            div()
                .flex()
                .flex_none()
                .children((!username.is_empty()).then(|| {
                    icon_button(("password-copy-name", index), Icon::ContentCopy, theme)
                        .tooltip(tooltip("Copier l'identifiant"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(username.clone()));
                            this.password_message(false, "Identifiant copié.", cx);
                        }))
                }))
                .child(
                    icon_button(("password-copy", index), Icon::Key, theme)
                        .tooltip(tooltip("Copier le mot de passe"))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.copy_password(copy_id.clone(), window, cx))),
                )
                .child(
                    icon_button(("password-show", index), if shown { Icon::VisibilityOff } else { Icon::Visibility }, theme)
                        .tooltip(tooltip(if shown { "Masquer" } else { "Afficher" }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.toggle_reveal(reveal_id.clone(), window, cx))),
                )
                .child(icon_button(("password-edit", index), Icon::Edit, theme).tooltip(tooltip("Modifier")).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| this.open_password_editor(Some(edit_line.clone()), window, cx),
                )))
                .child(icon_button(("password-delete", index), Icon::Delete, theme).tooltip(tooltip("Supprimer")).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.passwords.page.confirm_delete = Some(delete_id.clone());
                        cx.notify();
                    },
                ))),
        )
    }

    fn render_password_editor(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let page = &self.passwords.page;
        let (Some(editor), Some(inputs)) = (&page.editor, &page.inputs) else { return div() };
        let adding = editor.id.is_none();
        let shown = editor.shown;
        let mut form = div()
            .w_full()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(shape::MEDIUM)
            .bg(theme.surface_container)
            .child(div().title_medium().text_color(theme.on_surface).child(if adding { "Nouvel identifiant".to_owned() } else { shown_site(&editor.origin) }));
        if adding {
            form = form.child(field(theme, Some("Site"), &inputs.site));
        }
        form = form
            .child(field(theme, Some("Identifiant"), &inputs.username))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(4.))
                    .child(field(theme, Some(if adding { "Mot de passe" } else { "Nouveau mot de passe (vide : inchangé)" }), &inputs.password).flex_1())
                    .child(
                        icon_button("password-editor-show", if shown { Icon::VisibilityOff } else { Icon::Visibility }, theme)
                            .tooltip(tooltip(if shown { "Masquer la saisie" } else { "Afficher la saisie" }))
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                let page = &mut this.passwords.page;
                                if let (Some(editor), Some(inputs)) = (&mut page.editor, &page.inputs) {
                                    editor.shown = !editor.shown;
                                    let masked = !editor.shown;
                                    inputs.password.update(cx, |input, cx| input.set_masked(masked, cx));
                                }
                                cx.notify();
                            })),
                    )
                    .child(text_button("password-editor-generate", "Générer", theme.primary).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            let page = &mut this.passwords.page;
                            if let (Some(editor), Some(inputs)) = (&mut page.editor, &page.inputs) {
                                editor.shown = true;
                                let password = strength::generate(0);
                                inputs.password.update(cx, |input, cx| {
                                    input.set_masked(false, cx);
                                    input.set_text(password.expose(), cx);
                                });
                            }
                            cx.notify();
                        },
                    ))),
            )
            .child(field(theme, Some("Note"), &inputs.note));
        if let Some(error) = &editor.error {
            form = form.child(div().body_small().text_color(theme.error).child(error.clone()));
        }
        form.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    text_button("password-editor-cancel", "Annuler", theme.primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_password_editor(cx))),
                )
                .child(
                    filled_button("password-editor-save", "Enregistrer", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save_password_editor(cx))),
                ),
        )
    }

    fn render_password_files(&self, theme: &Theme, total: usize, cx: &mut Context<Self>) -> Div {
        let mut panel = card(theme).p(px(16.)).gap(px(12.)).child(div().title_medium().text_color(theme.on_surface).child("Importer et exporter")).child(
            div().body_medium().text_color(theme.on_surface_variant).child(
                "Import : fichiers CSV de Chrome, Edge, Firefox et Bitwarden. Un identifiant déjà dans TitanFox avec un autre \
                 mot de passe n'est pas remplacé. Supprimez ensuite le fichier : il contient vos mots de passe en clair.",
            ),
        );
        if self.passwords.page.confirm_export {
            panel = panel.child(
                div()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(shape::MEDIUM)
                    .bg(theme.error_container)
                    .text_color(theme.on_error_container)
                    .body_medium()
                    .child(
                        "Le fichier exporté contiendra tous vos mots de passe en clair : toute personne ou tout programme qui l'ouvre \
                         peut les lire. Ne l'envoyez pas, ne le laissez pas dans un dossier synchronisé, et supprimez-le après usage.",
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .child(text_button("password-export-cancel", "Annuler", theme.on_error_container).on_click(cx.listener(
                                |this, _: &ClickEvent, _, cx| {
                                    this.passwords.page.confirm_export = false;
                                    cx.notify();
                                },
                            )))
                            .child(
                                filled_button("password-export-sure", "Exporter en clair", theme)
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.export_passwords(window, cx))),
                            ),
                    ),
            );
        }
        panel.child(
            div()
                .flex()
                .gap(px(8.))
                .child(
                    text_button("password-import", "Importer un fichier CSV…", theme.primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.import_passwords(cx))),
                )
                .children((total > 0).then(|| {
                    text_button("password-export", "Exporter…", theme.primary).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.passwords.page.confirm_export = true;
                        cx.notify();
                    }))
                })),
        )
    }

    fn render_never_sites(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let sites = &self.passwords.page.never;
        if sites.is_empty() {
            return None;
        }
        let mut panel =
            card(theme).p(px(16.)).gap(px(4.)).child(div().title_medium().text_color(theme.on_surface).child("Jamais enregistrés"));
        for (index, origin) in sites.iter().enumerate() {
            let target = origin.clone();
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().body_medium().text_color(theme.on_surface).child(shown_site(origin)))
                    .child(icon_button(("password-never-remove", index), Icon::Close, theme).tooltip(tooltip("Proposer de nouveau")).on_click(
                        cx.listener(move |this, _: &ClickEvent, _, cx| {
                            if let Some(vault) = this.open_vault(cx)
                                && let Err(error) = vault.set_never(&target, false)
                            {
                                this.password_message(true, format!("{error:#}."), cx);
                            }
                            this.passwords_changed(cx);
                        }),
                    )),
            );
        }
        Some(panel)
    }

    // --- Réglages ---------------------------------------------------------------------------

    pub(super) fn passwords_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings.settings.passwords.clone();
        let extension = self.password_extension().map(str::to_owned);
        let toggle = |id: &'static str, on: bool, change: fn(&mut passwords::PasswordSettings), cx: &mut Context<Self>| {
            switch(id, on, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.update_settings(cx, |s| change(&mut s.passwords));
                this.send_password_settings();
            }))
        };
        let state = match &extension {
            Some(name) if settings.enabled && !settings.beside_extension => {
                format!("En retrait : l'extension « {name} » s'en charge. TitanFox ne propose rien dans les pages.")
            },
            _ if self.settings.settings.engine == EngineKind::Servo => {
                "Servo ne sait pas encore remplir les formulaires : TitanFox ne propose rien dans les pages avec ce moteur.".to_owned()
            },
            _ => "Enregistre vos identifiants avec votre accord et les propose sur leur site, au clic. Chiffrés sur cet ordinateur, avec une clé protégée par le système."
                .to_owned(),
        };
        let mut rows = vec![
            Row::new("Gestionnaire de mots de passe", state)
                .keywords("mot de passe identifiant connexion coffre remplir enregistrer password bitwarden")
                .control(toggle("passwords-enabled", settings.enabled, |s| s.enabled = !s.enabled, cx)),
        ];
        if settings.enabled {
            rows.push(
                Row::new("Proposer d'enregistrer", "Après une connexion réussie. Jamais en navigation privée.")
                    .keywords("mot de passe enregistrer")
                    .control(toggle("passwords-save", settings.offer_save, |s| s.offer_save = !s.offer_save, cx)),
            );
            rows.push(
                Row::new("Proposer des mots de passe forts", "Dans les inscriptions et les changements de mot de passe.")
                    .keywords("mot de passe generer fort inscription")
                    .control(toggle("passwords-suggest", settings.suggest, |s| s.suggest = !s.suggest, cx)),
            );
        }
        rows.push(
            Row::new("Mots de passe enregistrés", "Chercher, modifier, importer, exporter ; mots de passe faibles ou réutilisés.")
                .keywords("mot de passe import export csv faible reutilise")
                .control(text_button("passwords-open", "Ouvrir", theme.primary).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| this.show_page(InternalPage::Passwords, window, cx),
                ))),
        );
        Block {
            id: "passwords",
            title: "Mots de passe",
            rows,
            advanced: vec![
                Row::new(
                    "Rester actif avec une extension de mots de passe",
                    "Bitwarden, 1Password, KeePassXC… Désactivé, TitanFox leur laisse la place : une seule proposition par champ.",
                )
                .keywords("bitwarden 1password lastpass dashlane keepassxc proton pass extension")
                .control(toggle("passwords-beside", settings.beside_extension, |s| s.beside_extension = !s.beside_extension, cx)),
            ],
        }
    }

    /// Ligne « Mots de passe » des options de synchronisation.
    pub(super) fn passwords_sync_row(&self, theme: &Theme, cx: &mut Context<Self>) -> Row {
        if !passwords::CAN_SYNC {
            return Row::new("Mots de passe", "Pas encore synchronisés sur Mac : ceux de TitanFox restent sur cet ordinateur.")
                .keywords("mots de passe identifiants coffre");
        }
        Row::new(
            "Mots de passe",
            "Ceux du gestionnaire de TitanFox, entre vos ordinateurs et vos téléphones. Chiffrés de bout en bout comme le reste : ils dépendent alors aussi \
             du mot de passe de votre compte de synchronisation, choisissez-le long. Désactivé par défaut, à activer sur chaque appareil.",
        )
        .keywords("mots de passe identifiants coffre")
        .control(switch("sync-passwords", self.settings.settings.sync.passwords, theme).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.sync.passwords = !s.sync.passwords),
        )))
    }
}

/// Site affiché : l'hôte, avec « http:// » quand la connexion n'est pas chiffrée.
pub(super) fn shown_site(origin: &str) -> String {
    if origin.starts_with("http://") { origin.to_owned() } else { site::host_of(origin) }
}

pub(super) fn field(theme: &Theme, label: Option<&'static str>, input: &Entity<TextInput>) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(4.))
        .children(label.map(|label| div().label_medium().text_color(theme.on_surface_variant).child(label)))
        .child(
            div()
                .h(px(40.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(shape::SMALL)
                .bg(theme.surface_container_high)
                .body_medium()
                .text_color(theme.on_surface)
                .child(input.clone()),
        )
}

/// Importe un fichier CSV ; renvoie le bilan à afficher. Bloquant.
fn import_file(profile_dir: &std::path::Path, path: &PathBuf) -> anyhow::Result<String> {
    use anyhow::Context;
    let size = std::fs::metadata(path).context("fichier illisible")?.len();
    anyhow::ensure!(size <= csv::MAX_FILE, "fichier trop gros");
    let bytes = Zeroizing::new(std::fs::read(path).context("fichier illisible")?);
    let text = std::str::from_utf8(&bytes).map_err(|_| anyhow::anyhow!("ce fichier n'est pas du texte UTF-8"))?;
    let import = csv::import(text)?;
    let results = passwords::vault(profile_dir)?.save_many(import.entries, false, now_ms())?;
    let count = |kind: Saved| results.iter().filter(|saved| **saved == kind).count();
    let mut parts = vec![plural(count(Saved::Added), "identifiant ajouté", "identifiants ajoutés")];
    for (count, one, many) in [
        (count(Saved::Same), "déjà présent", "déjà présents"),
        (count(Saved::Updated), "laissé tel quel (autre mot de passe dans TitanFox)", "laissés tels quels (autre mot de passe dans TitanFox)"),
        (import.skipped, "ligne ignorée (sans site web ou sans mot de passe)", "lignes ignorées (sans site web ou sans mot de passe)"),
    ] {
        if count > 0 {
            parts.push(plural(count, one, many));
        }
    }
    Ok(format!("{}. Supprimez maintenant le fichier : il contient vos mots de passe en clair.", parts.join(", ")))
}

/// Écrit un fichier que seul l'utilisateur peut lire (droits du dossier sous Windows).
fn write_private(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_are_found_by_site_or_name() {
        let line = Line {
            id: "1".into(),
            origin: "https://compte.exemple.fr".into(),
            username: "Camille@exemple.org".into(),
            issue: Issue { weak: true, reused: 0 },
        };
        assert!(line.matches("", Filter::All));
        assert!(line.matches("exemple camille", Filter::Weak));
        assert!(!line.matches("autre", Filter::All));
        assert!(!line.matches("", Filter::Reused));
        assert_eq!(shown_site("https://exemple.fr:8443"), "exemple.fr:8443");
        assert_eq!(shown_site("http://routeur"), "http://routeur");
    }

    #[test]
    fn imports_are_summed_up() {
        assert_eq!(plural(1, "identifiant ajouté", "identifiants ajoutés"), "1 identifiant ajouté");
        assert_eq!(plural(0, "x", "xs"), "0 x");
    }
}

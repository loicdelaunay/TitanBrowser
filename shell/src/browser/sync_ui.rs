//! Synchronisation dans les fenêtres : compte et options (Réglages ›
//! Synchronisation), page « Onglets synchronisés », effets reçus du service
//! (onglets ouverts à distance, mode miroir, réglages et données à relire).

use gpui::{ClickEvent, ClipboardItem, Context, Div, Entity, SharedString, Subscription, Window, div, prelude::*, px};

use super::settings_page::{Block, Row};
use super::{Browser, Mode, Tab};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::settings::{SettingsFile, TabsSync};
use crate::sync::data::TabSet;
use crate::sync::engine::{Effect, LocalTab};
use crate::sync::hub::{self, SavedTabs, Status, SyncEffect, SyncHub};
use crate::text_input::TextInput;
use crate::theme::{Theme, Typography, shape};
use crate::ui::{card, divider, filled_button, icon, icon_button, segmented, switch, text_button};

/// Formulaire du compte quand l'appareil n'est pas connecté.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum AccountForm {
    #[default]
    Login,
    Register,
    Recover,
    Reset,
}

/// Champs de saisie de la synchronisation.
pub(super) struct SyncInputs {
    server: Entity<TextInput>,
    login: Entity<TextInput>,
    password: Entity<TextInput>,
    confirm: Entity<TextInput>,
    invite: Entity<TextInput>,
    recovery: Entity<TextInput>,
    code: Entity<TextInput>,
    current: Entity<TextInput>,
    device_name: Entity<TextInput>,
    session_name: Entity<TextInput>,
}

impl SyncInputs {
    pub(super) fn new(server: &str, device_name: &str, window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Browser>| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| TextInput::new(placeholder, window, cx))
        };
        let secret = |placeholder: &str, window: &mut Window, cx: &mut Context<Browser>| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| TextInput::new(placeholder, window, cx).masked())
        };
        let this = Self {
            server: input("sync.exemple.fr ou 192.168.1.10:8787", window, cx),
            login: input("Adresse e-mail ou nom", window, cx),
            password: secret("Mot de passe (8 caractères au moins)", window, cx),
            confirm: secret("Confirmer le mot de passe", window, cx),
            invite: input("Code d'invitation (si le serveur en demande un)", window, cx),
            recovery: input("Clé de secours : XXXX-XXXX-…", window, cx),
            code: input("Code donné par l'administrateur", window, cx),
            current: secret("Mot de passe actuel", window, cx),
            device_name: input("Nom de cet appareil", window, cx),
            session_name: input("Nom de la session (« Projet X »…)", window, cx),
        };
        let (server, device_name) = (server.to_owned(), device_name.to_owned());
        this.server.update(cx, |input, cx| input.set_text(server, cx));
        this.device_name.update(cx, |input, cx| input.set_text(device_name, cx));
        this
    }

    fn clear_secrets(&self, cx: &mut Context<Browser>) {
        for input in [&self.password, &self.confirm, &self.current, &self.recovery, &self.code] {
            input.update(cx, |input, cx| input.set_text("", cx));
        }
    }
}

fn text(input: &Entity<TextInput>, cx: &Context<Browser>) -> String {
    input.read(cx).text().trim().to_owned()
}

/// Champ de saisie avec son libellé.
fn field(theme: &Theme, label: &'static str, input: &Entity<TextInput>) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(div().label_medium().text_color(theme.on_surface_variant).child(label))
        .child(
            div()
                .h(px(40.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(shape::SMALL)
                .bg(theme.surface_container_high)
                .text_color(theme.on_surface)
                .child(input.clone()),
        )
}

/// « il y a 3 min », « hier à 18:02 »…
pub(super) fn ago(ms: i64) -> String {
    let seconds = (hub::now_ms() - ms) / 1000;
    match seconds {
        ..60 => "à l'instant".into(),
        60..3600 => format!("il y a {} min", seconds / 60),
        3600..86_400 => format!("il y a {} h", seconds / 3600),
        _ => jiff::Timestamp::from_millisecond(ms)
            .ok()
            .map(|t| {
                let zoned = t.to_zoned_datetime(jiff::tz::TimeZone::system());
                format!("le {:02}/{:02}/{} à {:02}:{:02}", zoned.day(), zoned.month(), zoned.year(), zoned.hour(), zoned.minute())
            })
            .unwrap_or_default(),
    }
}

fn host(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_else(|| url.to_owned())
}

/// Nom et version du serveur, et ce qu'il faut en penser.
fn server_version(info: &crate::sync::api::Info) -> String {
    use crate::update::Version;
    let current = Version::current();
    let advice = match Version::parse(&info.version) {
        Some(version) if version < current => {
            format!(". La {} est disponible sur la page des versions de TitanFox", env!("CARGO_PKG_VERSION"))
        },
        Some(version) if version == current => ", la même que TitanFox".to_owned(),
        _ => String::new(),
    };
    let name = if info.name.trim().is_empty() { "titanfox-sync" } else { info.name.trim() };
    format!("{name} · version {}{advice}.", info.version)
}

impl Browser {
    fn sync_hub(cx: &Context<Self>) -> Option<Entity<SyncHub>> {
        hub::hub(cx)
    }

    /// Envoie bientôt aux autres appareils ce qui vient de changer ici.
    pub(super) fn sync_soon(&self, cx: &mut Context<Self>) {
        if let Some(hub) = Self::sync_hub(cx) {
            hub.update(cx, |hub, cx| hub.schedule_soon(cx));
        }
    }

    /// Abonnements au service : affichage à jour et effets reçus.
    pub(super) fn sync_subscriptions(window: &mut Window, cx: &mut Context<Self>) -> Vec<Subscription> {
        let Some(hub) = Self::sync_hub(cx) else { return Vec::new() };
        vec![cx.observe(&hub, |this, _, cx| this.on_hub_changed(cx)), cx.subscribe_in(&hub, window, Self::on_sync_effect)]
    }

    fn on_sync_effect(&mut self, hub: &Entity<SyncHub>, effect: &SyncEffect, window: &mut Window, cx: &mut Context<Self>) {
        let main = self.mode == Mode::Main;
        match &effect.0 {
            Effect::DataChanged | Effect::AppsChanged => {
                if let Some(store) = &self.store
                    && let Ok(apps) = store.apps()
                {
                    self.page_data.apps = apps;
                }
                self.reload_bar(cx);
            },
            Effect::ExtensionsChanged if main => {
                let before: Vec<String> = self.extensions.list.iter().map(|e| format!("{}:{}", e.id, e.enabled)).collect();
                self.refresh_extensions();
                let after: Vec<String> = self.extensions.list.iter().map(|e| format!("{}:{}", e.id, e.enabled)).collect();
                if before != after {
                    // Installées, retirées, activées ailleurs : chargées au redémarrage du moteur.
                    self.pending_extensions_restart = true;
                    self.extensions.message =
                        Some((true, "Extensions synchronisées depuis un autre appareil : redémarrez le moteur pour les charger.".into()));
                }
                // Réglages reçus : écrits tout de suite dans les extensions chargées.
                let folders: Vec<String> = self.extensions.runtime_ids.keys().cloned().collect();
                for folder in folders {
                    if crate::sync::extensions_bridge::pending(&self.profile.data_dir, &folder).is_some() {
                        self.request_extension_settings(&folder, cx);
                    }
                }
            },
            Effect::PasswordsChanged => self.refresh_passwords_page(),
            Effect::SettingsChanged => {
                self.settings = SettingsFile::load(&self.profile.data_dir);
                self.apply_addons(window, cx);
                self.send_privacy_settings();
                self.send_performance_settings();
                self.send_optimize_settings();
                self.send_dark_mode_settings();
                self.refresh_readers();
            },
            Effect::Open(url) if main => {
                self.open_synced_tab(url.clone(), cx);
            },
            Effect::Close(url) if main => {
                if let Some(index) = self.tabs.iter().position(|tab| tab.is_web() && tab.url == *url) {
                    self.close_tab(index, window, cx);
                }
            },
            Effect::MirrorOpen { key, url } if main => {
                let id = self.open_synced_tab(url.clone(), cx);
                let key = key.clone();
                hub.update(cx, |hub, _| hub.mirror_bind(key, id));
            },
            Effect::MirrorClose(id) if main => {
                if let Some(index) = self.index_of(*id) {
                    self.close_tab(index, window, cx);
                }
            },
            Effect::MirrorNavigate { tab_id, url } if main => {
                if let Some(index) = self.index_of(*tab_id) {
                    let tab = &mut self.tabs[index];
                    tab.url = url.clone();
                    if tab.in_engine {
                        let id = tab.id;
                        self.send(titanfox_ipc::ShellMsg::Navigate { id, url: url.clone() });
                    }
                }
            },
            _ => {},
        }
        cx.notify();
    }

    /// Ouvre un onglet en arrière-plan, à la fin de la barre ; renvoie son numéro.
    fn open_synced_tab(&mut self, url: String, cx: &mut Context<Self>) -> u64 {
        let id = self.allocate_tab_id();
        let mut tab = Tab::web(id, url);
        tab.loading = false;
        self.tabs.push(tab);
        let index = self.tabs.len() - 1;
        self.ensure_in_engine(index);
        cx.notify();
        id
    }

    /// Ouvre une série d'onglets (session, instantané, autre appareil) ; le premier est affiché.
    fn open_tab_set(&mut self, set: &TabSet, window: &mut Window, cx: &mut Context<Self>) {
        let mut urls = set.tabs.iter().map(|tab| tab.url.clone());
        if let Some(first) = urls.next() {
            self.open_url_in_new_tab(first, window, cx);
        }
        for url in urls {
            self.open_synced_tab(url, cx);
        }
    }

    /// Onglets de la fenêtre principale, transmis au service (toutes les 5 s au plus).
    pub(super) fn report_tabs_to_sync(&mut self, cx: &mut Context<Self>) {
        if self.mode != Mode::Main {
            return;
        }
        let Some(hub) = Self::sync_hub(cx) else { return };
        if !hub.read(cx).signed_in() {
            return;
        }
        let (tabs, groups) = self.session_snapshot();
        let set = TabSet::from_session(&tabs, &groups);
        let mirror = self
            .tabs
            .iter()
            .filter(|tab| tab.is_web())
            .map(|tab| LocalTab { tab_id: tab.id, url: tab.url.clone(), title: tab.display_title() })
            .collect();
        hub.update(cx, |hub, cx| hub.tabs_changed(set, mirror, cx));
    }

    /// Options de synchronisation changées : le service suit.
    pub(super) fn push_sync_settings(&self, cx: &mut Context<Self>) {
        if let Some(hub) = Self::sync_hub(cx) {
            let settings = self.settings().sync.clone();
            hub.update(cx, |hub, cx| hub.set_settings(settings, cx));
        }
    }

    fn submit_account_form(&mut self, cx: &mut Context<Self>) {
        let Some(hub) = Self::sync_hub(cx) else { return };
        let inputs = &self.sync_inputs;
        let server = text(&inputs.server, cx);
        let login = text(&inputs.login, cx);
        let password = inputs.password.read(cx).text().to_owned();
        let confirm = inputs.confirm.read(cx).text().to_owned();
        let form = self.sync_form;
        let error = if server.is_empty() || login.is_empty() {
            Some("Indiquez l'adresse du serveur et votre identifiant.")
        } else if form != AccountForm::Login && password != confirm {
            Some("Les deux mots de passe diffèrent.")
        } else if password.chars().count() < 8 {
            Some("Le mot de passe doit faire au moins 8 caractères.")
        } else {
            None
        };
        if let Some(error) = error {
            hub.update(cx, |hub, cx| {
                hub.message = Some((true, error.into()));
                cx.notify();
            });
            return;
        }
        let (invite, recovery, code) = (text(&inputs.invite, cx), text(&inputs.recovery, cx), text(&inputs.code, cx));
        self.update_settings(cx, |s| s.sync.server = server.clone());
        hub.update(cx, |hub, cx| match form {
            AccountForm::Login => hub.login(server, login, password, cx),
            AccountForm::Register => hub.register(server, login, password, invite, cx),
            AccountForm::Recover => hub.recover(server, login, recovery, password, cx),
            AccountForm::Reset => hub.reset(server, login, code, password, cx),
        });
        self.sync_inputs.clear_secrets(cx);
    }

    // --- Réglages › Synchronisation --------------------------------------------

    pub(super) fn sync_blocks(&mut self, theme: &Theme, _window: &mut Window, cx: &mut Context<Self>) -> Vec<Block> {
        let Some(hub_entity) = Self::sync_hub(cx) else { return Vec::new() };
        let hub = hub_entity.read(cx);
        let mut blocks = vec![if hub.signed_in() { self.account_block(theme, cx) } else { self.sign_in_block(theme, cx) }];
        blocks.push(self.sync_data_block(theme, cx));
        if Self::sync_hub(cx).is_some_and(|hub| hub.read(cx).signed_in()) {
            blocks.push(self.devices_block(theme, cx));
        }
        blocks
    }

    fn message_row(theme: &Theme, message: &Option<(bool, String)>, busy: Option<&'static str>) -> Option<Div> {
        let (error, text) = match (busy, message) {
            (Some(label), _) => (false, label.to_owned()),
            (None, Some((error, text))) => (*error, text.clone()),
            (None, None) => return None,
        };
        let (background, foreground, glyph) = if error {
            (theme.error_container, theme.on_error_container, Icon::Error)
        } else {
            (theme.secondary_container, theme.on_secondary_container, if busy.is_some() { Icon::Progress } else { Icon::CheckCircle })
        };
        Some(
            div()
                .w_full()
                .p(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(shape::SMALL)
                .bg(background)
                .text_color(foreground)
                .body_medium()
                .child(icon(glyph, px(18.), foreground))
                .child(div().flex_1().child(text)),
        )
    }

    fn sign_in_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let hub = Self::sync_hub(cx).expect("service présent").read(cx);
        let (busy, message, status, info) = (hub.busy, hub.message.clone(), hub.status.clone(), hub.info.clone());
        let form = self.sync_form;
        let inputs = &self.sync_inputs;
        let choices = segmented(
            "sync-form",
            &[
                (AccountForm::Login, "Se connecter"),
                (AccountForm::Register, "Créer un compte"),
                (AccountForm::Recover, "Mot de passe oublié"),
                (AccountForm::Reset, "Code de l'administrateur"),
            ],
            form,
            theme,
            Self::setter(cx, |this, form, _, cx| {
                this.sync_form = form;
                if let Some(hub) = Self::sync_hub(cx) {
                    hub.update(cx, |hub, _| hub.message = None);
                }
                cx.notify();
            }),
        );
        let mut body = div().w_full().flex().flex_col().gap(px(12.)).child(choices);
        if status == Status::SignedOut {
            body = body.child(
                Self::message_row(
                    theme,
                    &Some((true, "Cet appareil a été déconnecté du compte (depuis un autre appareil ou par l'administrateur).".into())),
                    None,
                )
                .expect("message"),
            );
        }
        body = body
            .child(field(theme, "Serveur de synchronisation", &inputs.server))
            .child(field(theme, "Identifiant", &inputs.login));
        let password_label = match form {
            AccountForm::Login => "Mot de passe",
            AccountForm::Register => "Mot de passe (il chiffre aussi vos données)",
            AccountForm::Recover | AccountForm::Reset => "Nouveau mot de passe",
        };
        match form {
            AccountForm::Login => body = body.child(field(theme, password_label, &inputs.password)),
            AccountForm::Register => {
                body = body
                    .child(field(theme, password_label, &inputs.password))
                    .child(field(theme, "Confirmer le mot de passe", &inputs.confirm));
                let registration = info.as_ref().map(|info| info.registration.as_str());
                if registration != Some("open") {
                    body = body.child(field(theme, "Code d'invitation", &inputs.invite));
                }
                if registration == Some("closed") {
                    body = body.child(
                        Self::message_row(theme, &Some((true, "Ce serveur n'accepte pas de nouveaux comptes.".into())), None).expect("message"),
                    );
                }
            },
            AccountForm::Recover => {
                body = body
                    .child(field(theme, "Clé de secours (notée à la création du compte)", &inputs.recovery))
                    .child(field(theme, password_label, &inputs.password))
                    .child(field(theme, "Confirmer le mot de passe", &inputs.confirm));
            },
            AccountForm::Reset => {
                body = body
                    .child(
                        div()
                            .body_small()
                            .text_color(theme.on_surface_variant)
                            .child("Sans clé de secours : les données du compte sur le serveur sont effacées, puis renvoyées par cet appareil et vos autres appareils."),
                    )
                    .child(field(theme, "Code de l'administrateur", &inputs.code))
                    .child(field(theme, password_label, &inputs.password))
                    .child(field(theme, "Confirmer le mot de passe", &inputs.confirm));
            },
        }
        let label = match form {
            AccountForm::Login => "Se connecter",
            AccountForm::Register => "Créer le compte",
            AccountForm::Recover => "Choisir ce mot de passe",
            AccountForm::Reset => "Réinitialiser le compte",
        };
        let mut actions = div().flex().items_center().gap(px(8.)).child(
            filled_button("sync-submit", label, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.submit_account_form(cx))),
        );
        if form == AccountForm::Register {
            actions = actions.child(text_button("sync-probe", "Vérifier le serveur", theme.primary).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    let server = text(&this.sync_inputs.server, cx);
                    if let Some(hub) = Self::sync_hub(cx) {
                        hub.update(cx, |hub, cx| hub.probe_server(server, cx));
                    }
                },
            )));
            if let Some(info) = &info {
                let mode = match info.registration.as_str() {
                    "open" => "inscription libre",
                    "invite" => "inscription sur invitation",
                    _ => "inscription fermée",
                };
                actions = actions.child(
                    div().body_small().text_color(theme.on_surface_variant).child(format!("{} · {} · version {}", info.name, mode, info.version)),
                );
            }
        }
        body = body.child(actions);
        if let Some(row) = Self::message_row(theme, &message, busy) {
            body = body.child(row);
        }
        Block {
            id: "sync-account",
            title: "Compte de synchronisation",
            rows: vec![
                Row::new(
                    "Votre serveur, vos données",
                    "Onglets, historique, favoris et réglages passent par votre propre serveur TitanFox Sync, chiffrés de bout en bout : le serveur ne peut pas les lire.",
                )
                .keywords("sync synchronisation compte serveur connexion inscription"),
                Row::new("", "").keywords("sync compte connexion mot de passe invitation secours").wide(body),
            ],
            advanced: vec![],
        }
    }

    fn account_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let hub = Self::sync_hub(cx).expect("service présent").read(cx);
        let credentials = hub.credentials().cloned().expect("connecté");
        let status = match &hub.status {
            Status::Syncing => "Synchronisation en cours…".to_owned(),
            Status::Synced(at) => format!("À jour ({}){}", ago(*at), if hub.live_connected { " · temps réel" } else { "" }),
            Status::Error(error) => format!("Échec : {error}"),
            Status::Off | Status::SignedOut => "Pas encore synchronisé.".to_owned(),
        };
        let usage = hub.account.as_ref().map(|account| {
            let quota = if account.usage.quota_bytes > 0 {
                format!(" sur {}", super::settings_page::human_size(account.usage.quota_bytes))
            } else {
                String::new()
            };
            format!("{} éléments · {}{quota}", account.usage.records, super::settings_page::human_size(account.usage.bytes))
        });
        let (busy, message, recovery_key) = (hub.busy, hub.message.clone(), hub.recovery_key.clone());
        let info = hub.info.clone();

        let mut rows = Vec::new();
        if let Some(key) = recovery_key {
            let copy = key.clone();
            rows.push(Row::new("", "").wide(
                div()
                    .w_full()
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(shape::SMALL)
                    .bg(theme.primary_container)
                    .text_color(theme.on_primary_container)
                    .child(div().title_small().child("Notez votre clé de secours"))
                    .child(div().body_medium().child(
                        "Elle seule permet de retrouver vos données si vous oubliez votre mot de passe. Elle ne sera plus affichée.",
                    ))
                    .child(div().title_medium().font_family("monospace").child(key))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(filled_button("sync-copy-key", "Copier", theme).on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                            }))
                            .child(text_button("sync-key-done", "Je l'ai notée", theme.on_primary_container).on_click(cx.listener(
                                |_, _: &ClickEvent, _, cx| {
                                    if let Some(hub) = Self::sync_hub(cx) {
                                        hub.update(cx, |hub, cx| {
                                            hub.recovery_key = None;
                                            cx.notify();
                                        });
                                    }
                                },
                            ))),
                    ),
            ));
        }
        rows.push(
            Row::new(credentials.login.clone(), format!("Compte sur {}", credentials.server))
                .keywords("sync compte serveur deconnexion")
                .control(text_button("sync-logout", "Se déconnecter", theme.error).on_click(cx.listener(
                    |_, _: &ClickEvent, _, cx| {
                        if let Some(hub) = Self::sync_hub(cx) {
                            hub.update(cx, |hub, cx| hub.logout(cx));
                        }
                    },
                ))),
        );
        rows.push(
            Row::new("État", status).keywords("sync etat maintenant").control(
                text_button("sync-now", "Synchroniser maintenant", theme.primary).on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                    if let Some(hub) = Self::sync_hub(cx) {
                        hub.update(cx, |hub, cx| {
                            hub.sync_now(cx);
                            hub.refresh_account(cx);
                        });
                    }
                })),
            ),
        );
        if let Some(info) = &info {
            rows.push(Row::new("Serveur", server_version(info)).keywords("serveur version mise a jour"));
        }
        if let Some(usage) = usage {
            rows.push(Row::new("Espace sur le serveur", usage).keywords("quota espace stockage"));
        }
        rows.push(
            Row::new("Nom de cet appareil", "Ainsi le voient vos autres appareils.").keywords("appareil nom").wide(
                div()
                    .w_full()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(div().flex_1().child(field(theme, "Nom", &self.sync_inputs.device_name)))
                    .child(filled_button("sync-device-name", "Enregistrer", theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            let name = text(&this.sync_inputs.device_name, cx);
                            this.update_settings(cx, |s| s.sync.device_name = name.clone());
                            if let Some(hub) = Self::sync_hub(cx)
                                && let Some(id) = hub.read(cx).device_id().map(str::to_owned)
                            {
                                hub.update(cx, |hub, cx| hub.rename_device(id, name, cx));
                            }
                        },
                    ))),
            ),
        );
        if let Some(row) = Self::message_row(theme, &message, busy) {
            rows.push(Row::new("", "").wide(row));
        }

        // Avancé : mot de passe, clé de secours, suppression du compte.
        let inputs = &self.sync_inputs;
        let advanced = vec![
            Row::new("Changer le mot de passe", "Vos données restent : seule la clé qui les protège est rescellée.")
                .keywords("mot de passe changer")
                .wide(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(field(theme, "Mot de passe actuel", &inputs.current))
                        .child(field(theme, "Nouveau mot de passe", &inputs.password))
                        .child(field(theme, "Confirmer", &inputs.confirm))
                        .child(div().flex().child(filled_button("sync-change-password", "Changer", theme).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                let current = this.sync_inputs.current.read(cx).text().to_owned();
                                let new = this.sync_inputs.password.read(cx).text().to_owned();
                                let confirm = this.sync_inputs.confirm.read(cx).text().to_owned();
                                let Some(hub) = Self::sync_hub(cx) else { return };
                                hub.update(cx, |hub, cx| {
                                    if new != confirm {
                                        hub.message = Some((true, "Les deux mots de passe diffèrent.".into()));
                                        cx.notify();
                                    } else {
                                        hub.change_password(current, new, cx);
                                    }
                                });
                                this.sync_inputs.clear_secrets(cx);
                            },
                        )))),
                ),
            Row::new("Nouvelle clé de secours", "Si vous avez perdu la vôtre : l'ancienne ne servira plus.")
                .keywords("cle secours recuperation")
                .wide(
                    div()
                        .w_full()
                        .flex()
                        .items_end()
                        .gap(px(8.))
                        .child(div().flex_1().child(field(theme, "Mot de passe actuel", &inputs.current)))
                        .child(filled_button("sync-new-key", "Générer", theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            let current = this.sync_inputs.current.read(cx).text().to_owned();
                            if let Some(hub) = Self::sync_hub(cx) {
                                hub.update(cx, |hub, cx| hub.new_recovery_key(current, cx));
                            }
                            this.sync_inputs.clear_secrets(cx);
                        }))),
                ),
            Row::new(
                "Supprimer le compte",
                "Efface le compte et toutes ses données du serveur. Les données de vos appareils restent sur eux.",
            )
            .keywords("supprimer compte effacer")
            .wide(
                div()
                    .w_full()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .child(div().flex_1().child(field(theme, "Mot de passe actuel", &inputs.current)))
                    .child(
                        text_button(
                            "sync-delete-account",
                            if self.sync_confirm_delete { "Confirmer la suppression" } else { "Supprimer" },
                            theme.error,
                        )
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            if !this.sync_confirm_delete {
                                this.sync_confirm_delete = true;
                                cx.notify();
                                return;
                            }
                            this.sync_confirm_delete = false;
                            let current = this.sync_inputs.current.read(cx).text().to_owned();
                            if let Some(hub) = Self::sync_hub(cx) {
                                hub.update(cx, |hub, cx| hub.delete_account(current, cx));
                            }
                            this.sync_inputs.clear_secrets(cx);
                        })),
                    ),
            ),
        ];
        Block { id: "sync-account", title: "Compte de synchronisation", rows, advanced }
    }

    fn sync_data_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let sync = self.settings().sync.clone();
        let toggle = |id: &'static str, on: bool, change: fn(&mut crate::settings::SyncSettings), cx: &mut Context<Self>| {
            switch(id, on, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.update_settings(cx, |s| change(&mut s.sync));
            }))
        };
        let tabs_description = match sync.tabs {
            TabsSync::Off => "Les onglets de cet appareil restent ici.",
            TabsSync::Devices => "Comme Chrome et Firefox : vos onglets sont visibles depuis vos autres appareils, et les leurs d'ici (page « Onglets synchronisés »).",
            TabsSync::Mirror => "Les mêmes onglets partout : ouvrir, fermer ou changer de page sur un appareil le fait sur les autres appareils en miroir.",
        };
        let mut rows = vec![
            Row::new("Onglets ouverts", tabs_description).keywords("onglets miroir appareils").wide(segmented(
                "sync-tabs",
                &[(TabsSync::Off, "Non"), (TabsSync::Devices, "Autres appareils"), (TabsSync::Mirror, "Miroir")],
                sync.tabs,
                theme,
                Self::setter(cx, |this, mode, _, cx| this.update_settings(cx, |s| s.sync.tabs = mode)),
            )),
            Row::new("Historique", "Les pages visitées, et leur suppression.")
                .keywords("historique visites")
                .control(toggle("sync-history", sync.history, |s| s.history = !s.history, cx)),
        ];
        if sync.history {
            rows.push(Row::new("Ancienneté de l'historique", "Seules les visites récentes voyagent.").keywords("historique jours").control(
                segmented(
                    "sync-history-days",
                    &[(30, "30 jours"), (90, "90 jours"), (365, "1 an"), (0, "Tout")],
                    sync.history_days,
                    theme,
                    Self::setter(cx, |this, days, _, cx| this.update_settings(cx, |s| s.sync.history_days = days)),
                ),
            ));
        }
        rows.extend([
            Row::new("Favoris", "Barre de favoris et dossiers, dans leur ordre.")
                .keywords("favoris marque-pages")
                .control(toggle("sync-bookmarks", sync.bookmarks, |s| s.bookmarks = !s.bookmarks, cx)),
            Row::new(
                "Réglages",
                "Thème, recherche, confidentialité, mode sombre, page d'accueil… Les réglages propres à l'appareil (GPU, moteur, téléchargements) restent ici.",
            )
            .keywords("reglages theme")
            .control(toggle("sync-settings", sync.settings, |s| s.settings = !s.settings, cx)),
            Row::new("Zoom et autorisations des sites", "Zoom mémorisé par site, caméra, micro, notifications…")
                .keywords("zoom autorisations permissions sites")
                .control(toggle("sync-sites", sync.sites, |s| s.sites = !s.sites, cx)),
            Row::new("Applications installées", "Les applications web (PWA), avec leur icône.")
                .keywords("applications pwa")
                .control(toggle("sync-apps", sync.apps, |s| s.apps = !s.apps, cx)),
            Row::new(
                "Extensions",
                "Celles du Chrome Web Store, activées ou non : installées et retirées sur vos autres ordinateurs.",
            )
            .keywords("extensions chrome web store")
            .control(toggle("sync-extensions", sync.extensions, |s| s.extensions = !s.extensions, cx)),
            Row::new("Instantanés des onglets", "Copie régulière de vos onglets, à rouvrir sur n'importe quel appareil.")
                .keywords("sauvegarde instantane onglets")
                .control(toggle("sync-snapshots", sync.snapshots, |s| s.snapshots = !s.snapshots, cx)),
        ]);
        if sync.extensions {
            rows.push(
                Row::new(
                    "Réglages des extensions",
                    "Leurs réglages synchronisés (chrome.storage.sync), comme dans Chrome : thème de Dark Reader, listes de uBlock… Jamais les mots de passe ni les données propres à l'appareil.",
                )
                .keywords("extensions reglages configuration storage")
                .control(toggle("sync-extension-settings", sync.extension_settings, |s| s.extension_settings = !s.extension_settings, cx)),
            );
        }
        if sync.snapshots {
            rows.push(Row::new("Fréquence des instantanés", "Seulement si les onglets ont changé.").keywords("instantane frequence").control(
                segmented(
                    "sync-snapshot-minutes",
                    &[(15, "15 min"), (60, "1 h"), (360, "6 h"), (1440, "24 h")],
                    sync.snapshot_minutes,
                    theme,
                    Self::setter(cx, |this, minutes, _, cx| this.update_settings(cx, |s| s.sync.snapshot_minutes = minutes)),
                ),
            ));
            rows.push(Row::new("Instantanés gardés", "Par appareil ; les plus anciens sont effacés.").keywords("instantane nombre").control(
                segmented(
                    "sync-snapshot-keep",
                    &[(5, "5"), (10, "10"), (30, "30")],
                    sync.snapshot_keep,
                    theme,
                    Self::setter(cx, |this, keep, _, cx| this.update_settings(cx, |s| s.sync.snapshot_keep = keep)),
                ),
            ));
        }
        rows.push(
            Row::new("Sessions nommées", "Des groupes d'onglets enregistrés sous un nom, à rouvrir partout.")
                .keywords("sessions onglets nom")
                .control(toggle("sync-sessions", sync.sessions, |s| s.sessions = !s.sessions, cx)),
        );
        rows.push(
            Row::new("Onglets synchronisés", "Onglets des autres appareils, instantanés et sessions.")
                .keywords("onglets appareils")
                .control(text_button("sync-open-tabs-page", "Ouvrir", theme.primary).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| this.show_page(InternalPage::SyncedTabs, window, cx),
                ))),
        );
        rows.push(self.passwords_sync_row(theme, cx));
        Block { id: "sync-data", title: "Ce qui est synchronisé", rows, advanced: vec![] }
    }

    fn devices_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let hub = Self::sync_hub(cx).expect("service présent").read(cx);
        let devices = hub.devices.clone();
        let mut rows = Vec::new();
        for device in devices {
            let id = device.id.clone();
            let description = format!(
                "{}{} · actif {}",
                match device.platform.as_str() {
                    "windows" => "Windows",
                    "linux" => "Linux",
                    "macos" => "macOS",
                    other => other,
                },
                if device.current { " · cet appareil" } else { "" },
                ago(device.last_seen)
            );
            let mut row = Row::new(device.name.clone(), description).keywords("appareils connectes");
            if !device.current {
                row = row.control(text_button(SharedString::from(format!("sync-remove-{id}")), "Déconnecter", theme.error).on_click(
                    cx.listener(move |_, _: &ClickEvent, _, cx| {
                        let id = id.clone();
                        if let Some(hub) = Self::sync_hub(cx) {
                            hub.update(cx, |hub, cx| hub.remove_device(id, cx));
                        }
                    }),
                ));
            }
            rows.push(row);
        }
        if rows.is_empty() {
            rows.push(Row::new("Appareils", "Chargement…").control(text_button("sync-devices-refresh", "Actualiser", theme.primary).on_click(
                cx.listener(|_, _: &ClickEvent, _, cx| {
                    if let Some(hub) = Self::sync_hub(cx) {
                        hub.update(cx, |hub, cx| hub.refresh_account(cx));
                    }
                }),
            )));
        }
        Block { id: "sync-devices", title: "Appareils connectés", rows, advanced: vec![] }
    }

    // --- Page « Onglets synchronisés » ------------------------------------------

    pub(super) fn render_synced_tabs(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let mut page = div().w_full().max_w(px(860.)).flex().flex_col().gap(px(16.)).pb(px(40.)).child(
            div().pt(px(24.)).title_large().text_color(theme.on_surface).child("Onglets synchronisés"),
        );
        let Some(hub_entity) = Self::sync_hub(cx) else { return self.centered(page) };
        let hub = hub_entity.read(cx);
        if !hub.signed_in() {
            page = page.child(
                card(&theme).p(px(24.)).gap(px(12.)).child(div().body_large().text_color(theme.on_surface).child(
                    "Connectez TitanFox à votre serveur de synchronisation pour retrouver ici les onglets de vos autres appareils.",
                ))
                .child(div().flex().child(filled_button("synced-sign-in", "Configurer la synchronisation", &theme).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.settings_category = super::settings_page::SYNC_CATEGORY;
                        this.show_page(InternalPage::Settings, window, cx);
                    },
                )))),
            );
            return self.centered(page);
        }
        let remote = hub.remote.clone();
        let sync = self.settings().sync.clone();

        // Enregistrer les onglets ouverts sous un nom.
        if sync.sessions && self.mode == Mode::Main {
            page = page.child(
                card(&theme).p(px(16.)).child(
                    div()
                        .flex()
                        .items_end()
                        .gap(px(8.))
                        .child(div().flex_1().child(field(&theme, "Enregistrer les onglets ouverts", &self.sync_inputs.session_name)))
                        .child(filled_button("synced-save-session", "Enregistrer", &theme).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                let name = text(&this.sync_inputs.session_name, cx);
                                let name = if name.is_empty() { format!("Session du {}", ago(hub::now_ms())) } else { name };
                                let (tabs, groups) = this.session_snapshot();
                                let set = TabSet::from_session(&tabs, &groups);
                                if let Some(hub) = Self::sync_hub(cx) {
                                    hub.update(cx, |hub, cx| hub.save_session(name, set, cx));
                                }
                                this.sync_inputs.session_name.update(cx, |input, cx| input.set_text("", cx));
                            },
                        ))),
                ),
            );
        }

        page = page.child(Self::section_title(&theme, "Autres appareils"));
        if sync.tabs != TabsSync::Devices {
            page = page.child(Self::hint(&theme, "Activez « Onglets ouverts : autres appareils » dans les réglages de synchronisation."));
        } else if remote.devices.is_empty() {
            page = page.child(Self::hint(&theme, "Aucun autre appareil ne partage ses onglets pour l'instant."));
        }
        if sync.tabs == TabsSync::Devices {
            for device in &remote.devices {
                page = page.child(self.tab_set_card(&theme, "device", device, true, cx));
            }
        }
        if sync.sessions {
            page = page.child(Self::section_title(&theme, "Sessions enregistrées"));
            if remote.sessions.is_empty() {
                page = page.child(Self::hint(&theme, "Aucune session : enregistrez vos onglets ouverts ci-dessus."));
            }
            for session in &remote.sessions {
                page = page.child(self.tab_set_card(&theme, crate::sync::data::SESSIONS, session, false, cx));
            }
        }
        if sync.snapshots {
            page = page.child(Self::section_title(&theme, "Instantanés automatiques"));
            if remote.snapshots.is_empty() {
                page = page.child(Self::hint(&theme, "Le premier instantané arrive à la prochaine synchronisation."));
            }
            for snapshot in &remote.snapshots {
                page = page.child(self.tab_set_card(&theme, crate::sync::data::SNAPSHOTS, snapshot, false, cx));
            }
        }
        self.centered(page)
    }

    fn centered(&self, content: Div) -> Div {
        div().size_full().child(
            div()
                .id("synced-tabs-scroll")
                .size_full()
                .overflow_y_scroll()
                .child(div().w_full().flex().justify_center().px(px(24.)).child(content)),
        )
    }

    fn section_title(theme: &Theme, title: &'static str) -> Div {
        div().pt(px(8.)).title_medium().text_color(theme.on_surface).child(title)
    }

    fn hint(theme: &Theme, text: &'static str) -> Div {
        div().body_medium().text_color(theme.on_surface_variant).child(text)
    }

    /// Carte d'une série d'onglets : appareil, session ou instantané.
    fn tab_set_card(&self, theme: &Theme, kind: &'static str, saved: &SavedTabs, live: bool, cx: &mut Context<Self>) -> Div {
        let set = saved.set.clone();
        let title = match kind {
            crate::sync::data::SESSIONS => set.name.clone(),
            crate::sync::data::SNAPSHOTS => format!("{} · {}", set.device, ago(set.updated)),
            _ => set.device.clone(),
        };
        let subtitle = match kind {
            crate::sync::data::SESSIONS => format!("{} onglets · {} · {}", set.tabs.len(), set.device, ago(set.updated)),
            _ => format!("{} onglets · mis à jour {}", set.tabs.len(), ago(saved.modified)),
        };
        let glyph = match kind {
            crate::sync::data::SESSIONS => Icon::Layers,
            crate::sync::data::SNAPSHOTS => Icon::History,
            _ if set.platform == "android" => Icon::Smartphone,
            _ => Icon::DesktopWindows,
        };
        let key = SharedString::from(format!("{kind}-{}", saved.id));
        let open_all = set.clone();
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(16.))
            .py(px(12.))
            .child(icon(glyph, px(22.), theme.primary))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().title_small().text_color(theme.on_surface).truncate().child(title))
                    .child(div().body_small().text_color(theme.on_surface_variant).child(subtitle)),
            )
            .child(
                text_button(SharedString::from(format!("{key}-open-all")), "Tout ouvrir", theme.primary)
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.open_tab_set(&open_all, window, cx))),
            );
        if kind != "device" {
            let (collection, id) = (if kind == crate::sync::data::SESSIONS { crate::sync::data::SESSIONS } else { crate::sync::data::SNAPSHOTS }, saved.id.clone());
            header = header.child(
                icon_button(SharedString::from(format!("{key}-delete")), Icon::Delete, theme)
                    .tooltip(crate::ui::tooltip("Supprimer"))
                    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                        let id = id.clone();
                        if let Some(hub) = Self::sync_hub(cx) {
                            hub.update(cx, |hub, cx| hub.delete_saved(collection, id, cx));
                        }
                    })),
            );
        }
        let mut list = card(theme).child(header);
        for (index, tab) in set.tabs.iter().enumerate() {
            let url = tab.url.clone();
            let hover = theme.hover(theme.on_surface);
            let mut row = div()
                .id(SharedString::from(format!("{key}-tab-{index}")))
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(16.))
                .h(px(44.))
                .hover(move |style| style.bg(hover))
                .on_click(cx.listener({
                    let url = url.clone();
                    move |this, _: &ClickEvent, window, cx| this.open_url_in_new_tab(url.clone(), window, cx)
                }))
                .child(icon(Icon::Public, px(18.), theme.on_surface_variant))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .child(div().body_medium().text_color(theme.on_surface).truncate().child(if tab.title.is_empty() {
                            url.clone()
                        } else {
                            tab.title.clone()
                        }))
                        .child(div().body_small().text_color(theme.on_surface_variant).flex_none().child(host(&url))),
                );
            if live {
                let (device, close_url) = (saved.id.clone(), url.clone());
                row = row.child(
                    icon_button(SharedString::from(format!("{key}-close-{index}")), Icon::Close, theme)
                        .tooltip(crate::ui::tooltip("Fermer sur cet appareil"))
                        .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
                            cx.stop_propagation();
                            let (device, url) = (device.clone(), close_url.clone());
                            if let Some(hub) = Self::sync_hub(cx) {
                                hub.update(cx, |hub, cx| hub.send_to_device(device, url, true, cx));
                            }
                        })),
                );
            }
            list = list.child(divider(theme)).child(row);
        }
        list
    }

    /// Envoie l'onglet actif vers un autre appareil (menu de l'onglet).
    pub(super) fn send_tab_to_device(&mut self, device: String, url: String, cx: &mut Context<Self>) {
        if let Some(hub) = Self::sync_hub(cx) {
            hub.update(cx, |hub, cx| hub.send_to_device(device, url, false, cx));
        }
    }

    /// Appareils vers lesquels envoyer un onglet : (id, nom).
    pub(super) fn sync_targets(&self, cx: &Context<Self>) -> Vec<(String, String)> {
        let Some(hub) = Self::sync_hub(cx) else { return Vec::new() };
        let hub = hub.read(cx);
        if !hub.signed_in() {
            return Vec::new();
        }
        hub.remote.devices.iter().map(|d| (d.id.clone(), d.set.device.clone())).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_version_is_compared_to_ours() {
        let info = |version: &str| crate::sync::api::Info { name: "Maison".into(), version: version.into(), protocol: 1, registration: "open".into(), optimize: false };
        assert!(server_version(&info(env!("CARGO_PKG_VERSION"))).contains("la même que TitanFox"));
        assert!(server_version(&info("0.0.1")).starts_with("Maison · version 0.0.1. La "));
        assert_eq!(server_version(&info("999.0.0")), "Maison · version 999.0.0.");
        assert_eq!(server_version(&info("dev")), "Maison · version dev.");
    }
}

//! Service de synchronisation de l'application (un seul, partagé par toutes
//! les fenêtres) : compte, cycles en arrière-plan, temps réel, appareils.
//! Les fenêtres l'observent pour s'afficher et reçoivent ses effets
//! (onglets à ouvrir, réglages à relire…).

use std::time::Duration;

use anyhow::Result;
use futures::StreamExt;
use gpui::{App, AppContext, Context, Entity, EventEmitter, Global, Task};

use super::account::{self, Credentials};
use super::api::{self, Api};
use super::data::{self, TabSet};
use super::engine::{self, Effect, LocalTab, MirrorState, Outgoing};
use super::live::{Live, LiveEvent};
use crate::profile::Profile;
use crate::settings::{SettingsFile, SyncSettings};
use crate::store::Store;

/// Attente après un changement local avant d'envoyer (regroupe les rafales).
const DEBOUNCE: Duration = Duration::from_secs(3);
const SOON: Duration = Duration::from_millis(500);
/// Cycle de secours, même sans signal du serveur.
const PERIOD: Duration = Duration::from_secs(5 * 60);

pub struct SyncGlobal(pub Entity<SyncHub>);

impl Global for SyncGlobal {}

pub fn init(profile: &Profile, cx: &mut App) {
    let profile = profile.clone();
    let hub = cx.new(|cx| SyncHub::new(profile, cx));
    cx.set_global(SyncGlobal(hub));
}

/// Le service, s'il a été lancé (toujours, sauf en test).
pub fn hub(cx: &App) -> Option<Entity<SyncHub>> {
    cx.try_global::<SyncGlobal>().map(|global| global.0.clone())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Pas de compte sur cet appareil.
    Off,
    Syncing,
    /// À jour (date en ms).
    Synced(i64),
    Error(String),
    /// Déconnecté depuis un autre appareil ou par l'administrateur.
    SignedOut,
}

/// Onglets enregistrés ailleurs : ceux d'un autre appareil, un instantané ou une session.
#[derive(Clone, Debug, PartialEq)]
pub struct SavedTabs {
    pub id: String,
    pub device_id: String,
    pub modified: i64,
    pub set: TabSet,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemoteView {
    pub devices: Vec<SavedTabs>,
    pub snapshots: Vec<SavedTabs>,
    pub sessions: Vec<SavedTabs>,
}

impl RemoteView {
    fn load(profile: &Profile, own_device: Option<&str>) -> Self {
        let Ok(store) = Store::open(&profile.database) else { return Self::default() };
        let read = |collection: &str| -> Vec<SavedTabs> {
            store
                .sync_remotes(collection)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(id, device_id, modified, json)| {
                    Some(SavedTabs { id, device_id, modified, set: serde_json::from_str(&json).ok()? })
                })
                .collect()
        };
        let mut devices = read(data::TABS);
        devices.retain(|d| Some(d.id.as_str()) != own_device);
        Self { devices, snapshots: read(data::SNAPSHOTS), sessions: read(data::SESSIONS) }
    }
}

/// Effet d'un cycle à appliquer par les fenêtres.
#[derive(Clone, Debug, PartialEq)]
pub struct SyncEffect(pub Effect);

pub struct SyncHub {
    profile: Profile,
    settings: SyncSettings,
    credentials: Option<Credentials>,
    pub status: Status,
    running: bool,
    again: bool,
    full: bool,
    tabs: Option<TabSet>,
    mirror_tabs: Option<Vec<LocalTab>>,
    mirror: MirrorState,
    pending: Vec<Outgoing>,
    live: Option<Live>,
    pub live_connected: bool,
    /// Opération de compte en cours (« Création du compte… »).
    pub busy: Option<&'static str>,
    /// Dernier message pour la page des réglages : (erreur ?, texte).
    pub message: Option<(bool, String)>,
    /// Clé de secours à montrer une fois, après création ou renouvellement.
    pub recovery_key: Option<String>,
    pub account: Option<api::Account>,
    pub devices: Vec<api::Device>,
    pub info: Option<api::Info>,
    pub remote: RemoteView,
    _live_task: Option<Task<()>>,
    _timer: Option<Task<()>>,
    _debounce: Option<Task<()>>,
}

impl EventEmitter<SyncEffect> for SyncHub {}

impl SyncHub {
    fn new(profile: Profile, cx: &mut Context<Self>) -> Self {
        let settings = SettingsFile::load(&profile.data_dir).settings.sync;
        let credentials = account::load(&profile.data_dir);
        let remote = RemoteView::load(&profile, credentials.as_ref().map(|c| c.device_id.as_str()));
        let mut hub = Self {
            profile,
            settings,
            credentials,
            status: Status::Off,
            running: false,
            again: false,
            full: false,
            tabs: None,
            mirror_tabs: None,
            mirror: MirrorState::default(),
            pending: Vec::new(),
            live: None,
            live_connected: false,
            busy: None,
            message: None,
            recovery_key: None,
            account: None,
            devices: Vec::new(),
            info: None,
            remote,
            _live_task: None,
            _timer: None,
            _debounce: None,
        };
        if hub.credentials.is_some() {
            hub.connect(cx);
        }
        hub
    }

    pub fn credentials(&self) -> Option<&Credentials> {
        self.credentials.as_ref()
    }

    pub fn signed_in(&self) -> bool {
        self.credentials.is_some()
    }

    pub fn device_id(&self) -> Option<&str> {
        self.credentials.as_ref().map(|c| c.device_id.as_str())
    }

    /// Nom de cet appareil chez les autres.
    pub fn device_name(&self) -> String {
        if self.settings.device_name.trim().is_empty() { default_device_name() } else { self.settings.device_name.trim().to_owned() }
    }

    // --- Cycles ------------------------------------------------------------

    /// Connexion temps réel, cycle périodique et premier cycle.
    fn connect(&mut self, cx: &mut Context<Self>) {
        let Some(credentials) = &self.credentials else { return };
        let Ok(api) = credentials.api() else { return };
        let (sender, mut receiver) = futures::channel::mpsc::unbounded();
        self.live = Some(Live::start(api.live_url(), credentials.token.clone(), sender));
        self._live_task = Some(cx.spawn(async move |this, cx| {
            while let Some(event) = receiver.next().await {
                let alive = this.update(cx, |hub, cx| hub.on_live(event, cx));
                if alive.is_err() {
                    break;
                }
            }
        }));
        self._timer = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PERIOD).await;
                if this.update(cx, |hub, cx| hub.sync_now(cx)).is_err() {
                    break;
                }
            }
        }));
        self.sync_now(cx);
    }

    fn on_live(&mut self, event: LiveEvent, cx: &mut Context<Self>) {
        match event {
            LiveEvent::Connected(_) => {
                self.live_connected = true;
                self.sync_now(cx);
            },
            LiveEvent::Changed { device, .. } => {
                if device.as_deref() != self.device_id() {
                    self.sync_now(cx);
                }
            },
            LiveEvent::SignedOut => self.signed_out(cx),
            LiveEvent::Disconnected(reason) => {
                log::info!("synchronisation temps réel interrompue : {reason}");
                self.live_connected = false;
            },
        }
        cx.notify();
    }

    /// Synchronise dès que possible (après le cycle en cours, s'il y en a un).
    pub fn sync_now(&mut self, cx: &mut Context<Self>) {
        let Some(credentials) = self.credentials.clone() else { return };
        if self.running {
            self.again = true;
            return;
        }
        self.running = true;
        self.again = false;
        self.status = Status::Syncing;
        let input = engine::Input {
            database: self.profile.database.clone(),
            shared_settings: std::sync::Arc::new(super::DesktopSettings::new(self.profile.data_dir.clone())),
            extensions: Some(std::sync::Arc::new(super::extensions_bridge::DesktopExtensions::new(self.profile.data_dir.clone()))),
            passwords: self.password_host(),
            credentials,
            settings: self.settings.clone(),
            device_name: self.device_name(),
            tabs: self.tabs.clone(),
            mirror_tabs: self.mirror_tabs.clone(),
            mirror: self.mirror.clone(),
            pending: std::mem::take(&mut self.pending),
            full: std::mem::take(&mut self.full),
            now: now_ms(),
        };
        let pending = input.pending.clone();
        let full = input.full;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { engine::run(input) }).await;
            let _ = this.update(cx, |hub, cx| hub.finish(result, pending, full, cx));
        })
        .detach();
    }

    /// Coffre des mots de passe, seulement s'il est synchronisé : illisible, il
    /// est laissé de côté (rien n'est supprimé sur les autres appareils).
    fn password_host(&self) -> Option<std::sync::Arc<dyn data::PasswordHost>> {
        if !self.settings.passwords || !crate::passwords::CAN_SYNC {
            return None;
        }
        match crate::passwords::vault(&self.profile.data_dir) {
            Ok(vault) => Some(vault),
            Err(error) => {
                log::error!("mots de passe non synchronisés : {error:#}");
                None
            },
        }
    }

    fn finish(&mut self, result: Result<engine::Output>, pending: Vec<Outgoing>, full: bool, cx: &mut Context<Self>) {
        self.running = false;
        match result {
            Ok(output) => {
                // Les rattachements faits pendant le cycle (onglets miroir ouverts) sont gardés.
                let keys = std::mem::take(&mut self.mirror.keys);
                self.mirror = output.mirror;
                self.mirror.keys.extend(keys);
                self.status = Status::Synced(now_ms());
                self.remote = RemoteView::load(&self.profile, self.device_id());
                for effect in output.effects {
                    cx.emit(SyncEffect(effect));
                }
                // L'espace utilisé a changé : la page des réglages le montre à jour.
                if output.pushed > 0 && self.account.is_some() {
                    self.refresh_account(cx);
                }
                if output.again {
                    self.again = true;
                }
            },
            Err(error) => {
                // Rien n'est perdu : ce qui devait partir repartira.
                self.pending.splice(0..0, pending);
                self.full |= full;
                match api::error_code(&error) {
                    Some("unauthorized" | "account_disabled") => {
                        if api::error_code(&error) == Some("account_disabled") {
                            self.message = Some((true, error.to_string()));
                        }
                        self.signed_out(cx);
                        return;
                    },
                    _ => self.status = Status::Error(format!("{error:#}")),
                }
            },
        }
        if self.again {
            self.sync_now(cx);
        }
        cx.notify();
    }

    /// Changement local : envoi groupé quelques secondes plus tard.
    pub fn schedule(&mut self, cx: &mut Context<Self>) {
        self.schedule_in(DEBOUNCE, cx);
    }

    /// Changement voulu par l'utilisateur (favori rangé, supprimé…) : ses
    /// autres appareils le voient presque aussitôt.
    pub fn schedule_soon(&mut self, cx: &mut Context<Self>) {
        self.schedule_in(SOON, cx);
    }

    fn schedule_in(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if self.credentials.is_none() {
            return;
        }
        self._debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |hub, cx| hub.sync_now(cx));
        }));
    }

    /// Onglets de la fenêtre principale, après chaque changement.
    pub fn tabs_changed(&mut self, tabs: TabSet, mirror_tabs: Vec<LocalTab>, cx: &mut Context<Self>) {
        if self.tabs.as_ref() == Some(&tabs) && self.mirror_tabs.as_ref() == Some(&mirror_tabs) {
            return;
        }
        self.tabs = Some(tabs);
        self.mirror_tabs = Some(mirror_tabs);
        self.schedule(cx);
    }

    /// Onglet ouvert ici pour une clé du miroir.
    pub fn mirror_bind(&mut self, key: String, tab_id: u64) {
        self.mirror.keys.insert(key, tab_id);
    }

    /// Réglages de synchronisation changés dans une fenêtre.
    pub fn set_settings(&mut self, settings: SyncSettings, cx: &mut Context<Self>) {
        if settings == self.settings {
            return;
        }
        let old = std::mem::replace(&mut self.settings, settings);
        let new = &self.settings;
        // Une collection activée : tout relire pour la remplir.
        let enabled = |s: &SyncSettings| [s.history, s.bookmarks, s.settings, s.sites, s.apps];
        if enabled(&old).iter().zip(enabled(new)).any(|(before, after)| !before && after) || old.tabs != new.tabs {
            self.full = true;
            if let Ok(store) = Store::open(&self.profile.database) {
                for (collection, was, is) in [
                    (data::HISTORY, old.history, new.history),
                    (data::BOOKMARKS, old.bookmarks, new.bookmarks),
                    (data::SETTINGS, old.settings, new.settings),
                    (data::SITE_ZOOM, old.sites, new.sites),
                    (data::SITE_PERMISSIONS, old.sites, new.sites),
                    (data::APPS, old.apps, new.apps),
                ] {
                    if !was && is {
                        let _ = store.clear_sync_collection(collection);
                    }
                }
            }
        }
        self.schedule(cx);
        cx.notify();
    }

    // --- Compte ------------------------------------------------------------

    /// Lance une opération de compte en arrière-plan.
    fn account_task<T: Send + 'static>(
        &mut self,
        label: &'static str,
        work: impl FnOnce() -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) {
        if self.busy.is_some() {
            return;
        }
        self.busy = Some(label);
        self.message = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { work() }).await;
            let _ = this.update(cx, |hub, cx| {
                hub.busy = None;
                match result {
                    Ok(value) => done(hub, value, cx),
                    Err(error) => hub.message = Some((true, sentence(&error))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn register(&mut self, server: String, login: String, password: String, invite: String, cx: &mut Context<Self>) {
        let device = self.device_name();
        self.account_task(
            "Création du compte…",
            move || account::register(&server, &login, &password, Some(&invite), &device),
            |hub, (credentials, recovery), cx| {
                hub.recovery_key = Some(recovery.display());
                hub.adopt(credentials, "Compte créé : cet appareil est synchronisé.", cx);
            },
            cx,
        );
    }

    pub fn login(&mut self, server: String, login: String, password: String, cx: &mut Context<Self>) {
        let device = self.device_name();
        self.account_task(
            "Connexion…",
            move || account::login(&server, &login, &password, &device, None),
            |hub, credentials, cx| hub.adopt(credentials, "Connecté : cet appareil est synchronisé.", cx),
            cx,
        );
    }

    pub fn recover(&mut self, server: String, login: String, recovery: String, password: String, cx: &mut Context<Self>) {
        let device = self.device_name();
        self.account_task(
            "Récupération du compte…",
            move || account::recover(&server, &login, &recovery, &password, &device),
            |hub, credentials, cx| {
                hub.adopt(credentials, "Nouveau mot de passe enregistré ; reconnectez vos autres appareils.", cx)
            },
            cx,
        );
    }

    pub fn reset(&mut self, server: String, login: String, code: String, password: String, cx: &mut Context<Self>) {
        let device = self.device_name();
        self.account_task(
            "Réinitialisation du compte…",
            move || account::reset(&server, &login, &code, &password, &device),
            |hub, (credentials, recovery), cx| {
                hub.recovery_key = Some(recovery.display());
                hub.adopt(credentials, "Compte réinitialisé : les données de cet appareil repartent vers le serveur.", cx);
            },
            cx,
        );
    }

    /// Adopte une connexion : conservée, synchronisation repartant de zéro.
    fn adopt(&mut self, credentials: Credentials, message: &str, cx: &mut Context<Self>) {
        if let Err(error) = account::save(&self.profile.data_dir, &credentials) {
            self.message = Some((true, sentence(&error)));
            return;
        }
        if let Ok(store) = Store::open(&self.profile.database) {
            let _ = store.clear_sync();
        }
        self.credentials = Some(credentials);
        self.mirror = MirrorState::default();
        self.pending.clear();
        self.full = true;
        self.status = Status::Syncing;
        self.message = Some((false, message.to_owned()));
        self.remote = RemoteView::default();
        self.connect(cx);
        self.refresh_account(cx);
    }

    pub fn logout(&mut self, cx: &mut Context<Self>) {
        let Some(credentials) = self.credentials.clone() else { return };
        self.account_task(
            "Déconnexion…",
            move || {
                // Les autres appareils cessent de voir nos onglets.
                if let Ok(api) = credentials.api() {
                    let _ = api.write(&[api::RecordWrite {
                        collection: data::TABS.into(),
                        id: credentials.device_id.clone(),
                        payload: None,
                        if_revision: None,
                    }]);
                    let _ = api.logout();
                }
                Ok(())
            },
            |hub, (), cx| {
                hub.forget(cx);
                hub.status = Status::Off;
                hub.message = Some((false, "Cet appareil n'est plus synchronisé.".into()));
            },
            cx,
        );
    }

    fn signed_out(&mut self, cx: &mut Context<Self>) {
        self.forget(cx);
        self.status = Status::SignedOut;
        cx.notify();
    }

    /// Oublie le compte sur cet appareil (les données locales restent).
    fn forget(&mut self, cx: &mut Context<Self>) {
        account::forget(&self.profile.data_dir);
        if let Ok(store) = Store::open(&self.profile.database) {
            let _ = store.clear_sync();
        }
        self.credentials = None;
        self.live = None;
        self.live_connected = false;
        self._live_task = None;
        self._timer = None;
        self._debounce = None;
        self.pending.clear();
        self.mirror = MirrorState::default();
        self.remote = RemoteView::default();
        self.account = None;
        self.devices.clear();
        cx.notify();
    }

    pub fn change_password(&mut self, current: String, new_password: String, cx: &mut Context<Self>) {
        let Some(credentials) = self.credentials.clone() else { return };
        self.account_task(
            "Changement du mot de passe…",
            move || account::change_password(&credentials, &current, &new_password),
            |hub, (), _| hub.message = Some((false, "Mot de passe changé.".into())),
            cx,
        );
    }

    pub fn new_recovery_key(&mut self, password: String, cx: &mut Context<Self>) {
        let Some(credentials) = self.credentials.clone() else { return };
        self.account_task(
            "Nouvelle clé de secours…",
            move || account::new_recovery_key(&credentials, &password),
            |hub, recovery, _| {
                hub.recovery_key = Some(recovery.display());
                hub.message = Some((false, "Nouvelle clé de secours : l'ancienne ne sert plus.".into()));
            },
            cx,
        );
    }

    pub fn delete_account(&mut self, password: String, cx: &mut Context<Self>) {
        let Some(credentials) = self.credentials.clone() else { return };
        self.account_task(
            "Suppression du compte…",
            move || account::delete_account(&credentials, &password),
            |hub, (), cx| {
                hub.forget(cx);
                hub.status = Status::Off;
                hub.message = Some((false, "Compte supprimé du serveur.".into()));
            },
            cx,
        );
    }

    /// Informations du serveur saisi (mode d'inscription), avant connexion.
    pub fn probe_server(&mut self, server: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let info = cx.background_spawn(async move { Api::new(&server, None)?.info() }).await;
            let _ = this.update(cx, |hub, cx| {
                hub.info = info.ok();
                cx.notify();
            });
        })
        .detach();
    }

    /// Espace utilisé et appareils du compte.
    pub fn refresh_account(&mut self, cx: &mut Context<Self>) {
        let Some(credentials) = self.credentials.clone() else { return };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    let api = credentials.api()?;
                    Ok::<_, anyhow::Error>((api.account()?, api.devices()?, api.info().ok()))
                })
                .await;
            let _ = this.update(cx, |hub, cx| {
                match result {
                    Ok((account, devices, info)) => {
                        hub.account = Some(account);
                        hub.devices = devices;
                        hub.info = info.or(hub.info.take());
                    },
                    Err(error) if matches!(api::error_code(&error), Some("unauthorized")) => hub.signed_out(cx),
                    Err(error) => hub.message = Some((true, sentence(&error))),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn rename_device(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        let Some(credentials) = self.credentials.clone() else { return };
        self.account_task(
            "Renommage…",
            move || credentials.api()?.rename_device(&id, &name),
            |hub, (), cx| hub.refresh_account(cx),
            cx,
        );
    }

    pub fn remove_device(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(credentials) = self.credentials.clone() else { return };
        self.account_task(
            "Déconnexion de l'appareil…",
            move || credentials.api()?.delete_device(&id),
            |hub, (), cx| hub.refresh_account(cx),
            cx,
        );
    }

    // --- Onglets enregistrés et actions à distance ---------------------------

    /// Enregistre des onglets sous un nom (sessions nommées).
    pub fn save_session(&mut self, name: String, tabs: TabSet, cx: &mut Context<Self>) {
        let Some(device) = self.device_id().map(str::to_owned) else { return };
        let id = super::crypto::random::<12>().iter().map(|b| format!("{b:02x}")).collect::<String>();
        let set = TabSet { name, device_id: device.clone(), device: self.device_name(), updated: now_ms(), ..tabs };
        let json = serde_json::to_string(&set).unwrap_or_default();
        if let Ok(store) = Store::open(&self.profile.database) {
            let _ = store.set_sync_remote(data::SESSIONS, &id, &device, set.updated, &json);
        }
        self.pending.push(Outgoing { collection: data::SESSIONS.into(), id, natural: String::new(), json: Some(json) });
        self.remote = RemoteView::load(&self.profile, Some(&device));
        self.sync_now(cx);
        cx.notify();
    }

    /// Supprime une session nommée ou un instantané.
    pub fn delete_saved(&mut self, collection: &'static str, id: String, cx: &mut Context<Self>) {
        if let Ok(store) = Store::open(&self.profile.database) {
            let _ = store.remove_sync_remote(collection, &id);
        }
        self.pending.push(Outgoing { collection: collection.into(), id, natural: String::new(), json: None });
        self.remote = RemoteView::load(&self.profile, self.device_id());
        self.sync_now(cx);
        cx.notify();
    }

    /// Ouvre (ou ferme) une adresse sur un autre appareil.
    pub fn send_to_device(&mut self, target: String, url: String, close: bool, cx: &mut Context<Self>) {
        let Some(from) = self.device_id().map(str::to_owned) else { return };
        let command = data::Command { target, action: if close { "close" } else { "open" }.into(), url, from, created: now_ms() };
        let id = super::crypto::random::<12>().iter().map(|b| format!("{b:02x}")).collect::<String>();
        self.pending.push(Outgoing {
            collection: data::COMMANDS.into(),
            id,
            natural: String::new(),
            json: serde_json::to_string(&command).ok(),
        });
        self.sync_now(cx);
    }
}

/// Première phrase lisible d'une erreur (avec sa cause).
fn sentence(error: &anyhow::Error) -> String {
    let text = format!("{error:#}");
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect::<String>() + ".",
        None => "Erreur inconnue.".into(),
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// Nom de l'ordinateur, sinon celui du système.
pub fn default_device_name() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .filter(|name| !name.trim().is_empty())
        .unwrap_or_else(|| match std::env::consts::OS {
            "windows" => "PC Windows".into(),
            "linux" => "PC Linux".into(),
            other => other.into(),
        })
}

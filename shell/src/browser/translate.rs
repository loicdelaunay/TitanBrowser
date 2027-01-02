//! Traduction des pages sur l'ordinateur (voir `titanfox-translate`) : icône
//! de la barre d'adresse, panneau, réglages, et liaison entre les pages et la
//! page invisible du traducteur.
//!
//! Le moteur de rendu ne fait que transporter : une page demande la traduction
//! d'un lot ([`EngineMsg::TranslateMessage`]), le shell y joint les modèles et
//! le confie au traducteur ([`ShellMsg::TranslatorJob`]), puis rend la réponse
//! à la page. Rien n'est téléchargé ni traduit sans que l'utilisateur l'ait
//! demandé : pour cette page, pour cette langue, ou pour toutes
//! (« Traduire automatiquement », qui annonce le téléchargement des modèles).
//!
//! [`EngineMsg::TranslateMessage`]: titanfox_ipc::EngineMsg::TranslateMessage

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use gpui::{Anchor, ClickEvent, Context, Div, Stateful, div, point, prelude::*, px, relative};
use titanfox_ipc::{LoadState, ShellMsg, TabId};
use titanfox_translate::{self as engine, LANGUAGES, Model, PageMessage, Store, TranslatorReply, capitalized};

use super::overlay::{MenuItem, OverlayKind};
use super::settings_page::{Block, Row, Section, human_size};
use super::{Browser, host_of, is_web_url};
use crate::assets::Icon;
use crate::settings::TranslateSettings;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{chip, divider, filled_button, icon, switch, text_button};

/// Sans travail depuis ce temps, le traducteur rend sa mémoire (300 Mo et plus).
const IDLE: Duration = Duration::from_secs(150);
/// Un lot sans réponse depuis ce temps : le traducteur est relancé.
const STUCK: Duration = Duration::from_secs(120);
const WATCH: Duration = Duration::from_secs(20);
/// Rafraîchissement de l'avancement d'un téléchargement.
const PROGRESS: Duration = Duration::from_millis(250);

type Code = &'static str;

/// Où en est la traduction d'une page.
#[derive(Clone, Debug, Default, PartialEq)]
enum Phase {
    #[default]
    Idle,
    /// Modèles en cours de téléchargement, après accord.
    Downloading,
    /// Page traduite ; `left` : textes demandés pas encore traduits.
    Running { page: u64, models: Vec<Model>, left: u32 },
    Failed(String),
}

/// Traduction de la page d'un onglet.
#[derive(Clone, Debug, Default)]
struct PageTranslation {
    /// Langue reconnue.
    language: Option<Code>,
    /// Le site demande à ne pas être traduit : rien n'est proposé.
    refuses: bool,
    /// Le texte est déjà dans la langue de l'utilisateur, quoi que la page annonce.
    native: bool,
    /// L'utilisateur a demandé l'original : plus de traduction automatique.
    original: bool,
    /// Langues choisies dans le panneau pour cette page.
    from: Option<Code>,
    to: Option<Code>,
    phase: Phase,
}

/// Page invisible du traducteur, ouverte dans le moteur de rendu.
struct Translator {
    ready: bool,
    /// Travaux reçus avant qu'elle soit prête.
    queue: Vec<String>,
    /// Lots confiés, dans l'ordre : ils sont traités un par un.
    pending: usize,
    last: Instant,
}

/// Liste de langues dépliée.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Picker {
    From,
    To,
    Settings,
}

#[derive(Default)]
pub(super) struct TranslateState {
    pages: HashMap<TabId, PageTranslation>,
    translator: Option<Translator>,
    serial: u64,
    picker: Option<Picker>,
    /// Installations de modèles en cours.
    installing: usize,
    /// Langues dont le téléchargement a échoué ou a été annulé : il n'est plus lancé seul.
    held: HashSet<(Code, Code)>,
}

/// Une page en `from` est-elle à traduire sans demander ?
fn automatic(settings: &TranslateSettings, page: &PageTranslation, from: &str, host: Option<&str>) -> bool {
    let listed = |list: &[String], value: &str| list.iter().any(|entry| entry == value);
    !page.refuses
        && !page.original
        && !host.is_some_and(|host| listed(&settings.never_sites, host))
        && (listed(&settings.always, from) || (settings.automatic && !page.native && !listed(&settings.never, from)))
}

/// Modèles installés, communs à toutes les fenêtres.
fn store(data_dir: &Path) -> Arc<Store> {
    static STORE: OnceLock<Arc<Store>> = OnceLock::new();
    STORE.get_or_init(|| Arc::new(Store::new(data_dir))).clone()
}

/// Le nom s'élide-t-il (« l'anglais », « l'hébreu », mais « le hongrois ») ?
fn elided(name: &str) -> bool {
    name.starts_with(['a', 'e', 'é', 'i', 'o', 'u']) || name == "hébreu"
}

/// « de l'anglais », « du français ».
fn from_language(code: &str) -> String {
    let name = engine::name(code);
    if elided(name) { format!("de l'{name}") } else { format!("du {name}") }
}

/// « vers l'anglais », « vers le français ».
fn to_language(code: &str) -> String {
    let name = engine::name(code);
    if elided(name) { format!("vers l'{name}") } else { format!("vers le {name}") }
}

fn toggle(list: &mut Vec<String>, value: &str) {
    match list.iter().position(|known| known == value) {
        Some(index) => drop(list.remove(index)),
        None => list.push(value.to_owned()),
    }
}

impl Browser {
    /// Seuls les WebView du système savent traduire (Servo n'a pas la page du traducteur).
    fn can_translate(&self) -> bool {
        self.native_ui && self.engine_ready()
    }

    fn translate_target(&self) -> Code {
        engine::language(&self.settings().translate.target).map_or("fr", |language| language.code)
    }

    fn page_translation(&mut self, id: TabId) -> &mut PageTranslation {
        self.translate.pages.entry(id).or_default()
    }

    /// Langues de la traduction d'une page : choisies, sinon reconnues ou réglées.
    fn translate_pair(&self, id: TabId) -> (Option<Code>, Code) {
        let page = self.translate.pages.get(&id);
        let from = page.and_then(|page| page.from.or(page.language));
        (from, page.and_then(|page| page.to).unwrap_or_else(|| self.translate_target()))
    }

    // --- Pages ----------------------------------------------------------------

    /// Nouveau moteur : ni traducteur, ni page traduite.
    pub(super) fn reset_translation(&mut self) {
        self.translate.pages.clear();
        self.translate.translator = None;
    }

    pub(super) fn translate_on_load_state(&mut self, id: TabId, state: LoadState) {
        match state {
            LoadState::Started => {
                self.translate.pages.remove(&id);
            },
            LoadState::Complete if self.can_translate() => {
                let open: HashSet<TabId> = self.tabs.iter().map(|tab| tab.id).collect();
                self.translate.pages.retain(|id, _| open.contains(id));
                let known = self.translate.pages.get(&id).is_some_and(|page| page.language.is_some());
                let web = self.index_of(id).is_some_and(|index| is_web_url(&self.tabs[index].url));
                if web && !known {
                    self.run_in_page(id, engine::DETECT_SCRIPT.to_owned());
                }
            },
            _ => {},
        }
    }

    pub(super) fn on_translate_message(&mut self, id: TabId, body: &str, cx: &mut Context<Self>) {
        if self.index_of(id).is_none() {
            return;
        }
        match PageMessage::parse(body) {
            Some(PageMessage::Langue { annonce, extrait, refus }) => {
                let language = engine::page_language(&annonce, &extrait);
                let native = engine::reads_as(&extrait, self.translate_target());
                let page = self.page_translation(id);
                page.language = language;
                page.native = native;
                page.refuses = refus;
                self.translate_automatically(id, cx);
            },
            Some(PageMessage::Lot { page, lot, textes }) => {
                let Some(Phase::Running { page: current, models, .. }) = self.translate.pages.get(&id).map(|p| &p.phase) else { return };
                if *current != page {
                    return;
                }
                let job = engine::Job { onglet: id, page, lot, modeles: models.clone(), textes };
                match serde_json::to_string(&job) {
                    Ok(job) => self.translator_job(job, cx),
                    Err(error) => log::error!("traduction : {error}"),
                }
                return;
            },
            Some(PageMessage::Etat { page, reste, .. }) => {
                if let Some(Phase::Running { page: current, left, .. }) = self.translate.pages.get_mut(&id).map(|p| &mut p.phase)
                    && *current == page
                {
                    *left = reste;
                }
            },
            // La raison est arrivée avec la réponse du traducteur.
            Some(PageMessage::Erreur { .. }) | None => return,
        }
        cx.notify();
    }

    /// Traduit la page sans demander, si les réglages le veulent. Les modèles
    /// manquants ne sont téléchargés que pour « Traduire automatiquement », et
    /// un téléchargement à la fois ; pour « Toujours traduire » une langue,
    /// l'icône le propose.
    pub(super) fn translate_automatically(&mut self, id: TabId, cx: &mut Context<Self>) {
        let (Some(from), to) = self.translate_pair(id) else { return };
        let host = self.index_of(id).and_then(|index| host_of(&self.tabs[index].url));
        let settings = &self.settings().translate;
        let wanted = from != to
            && self.translate.pages.get(&id).is_some_and(|page| page.phase == Phase::Idle && automatic(settings, page, from, host.as_deref()));
        if !wanted {
            return;
        }
        let download = settings.automatic && self.translate.installing == 0 && !self.translate.held.contains(&(from, to));
        if download || store(&self.profile.data_dir).ready(from, to).is_some() {
            self.start_translation(id, cx);
        }
    }

    /// « Traduire automatiquement » : toutes les langues, vers celle de l'utilisateur.
    fn set_automatic_translation(&mut self, id: TabId, on: bool, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| s.translate.automatic = on);
        if on {
            self.translate.held.clear();
            self.page_translation(id).original = false;
            self.translate_automatically(id, cx);
        }
    }

    /// Site où l'utilisateur ne veut pas de traduction.
    fn translation_refused(&self, id: TabId) -> bool {
        let host = self.index_of(id).and_then(|index| host_of(&self.tabs[index].url));
        host.is_some_and(|host| self.settings().translate.never_sites.contains(&host))
    }

    /// Faut-il proposer la traduction de cette page ?
    fn suggests_translation(&self, id: TabId) -> bool {
        let settings = &self.settings().translate;
        let Some(page) = self.translate.pages.get(&id) else { return false };
        settings.suggest
            && !page.refuses
            && page.language.is_some_and(|code| code != self.translate_target() && !settings.never.iter().any(|never| never == code))
            && !self.translation_refused(id)
    }

    /// Traduit la page, après avoir téléchargé les modèles s'il en manque :
    /// appelé d'un bouton qui en annonce la taille.
    fn start_translation(&mut self, id: TabId, cx: &mut Context<Self>) {
        let (Some(from), to) = self.translate_pair(id) else { return };
        if from == to || !self.can_translate() {
            return;
        }
        let store = store(&self.profile.data_dir);
        if let Some(models) = store.ready(from, to) {
            self.translate.serial += 1;
            let page = self.translate.serial;
            self.page_translation(id).phase = Phase::Running { page, models, left: 1 };
            // Ouvert avant le premier lot : le moteur se charge pendant que la page se prépare.
            self.open_translator(cx);
            self.run_in_page(id, engine::start_script(page, from, to));
            cx.notify();
            return;
        }
        self.page_translation(id).phase = Phase::Downloading;
        self.translate.installing += 1;
        let job = cx.background_executor().spawn(async move { store.install(from, to) });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |this, cx| {
                this.translate.installing -= 1;
                if result.is_ok() {
                    this.translate.held.remove(&(from, to));
                } else {
                    this.translate.held.insert((from, to));
                }
                // L'onglet affiché attendait peut-être ces modèles, ou son tour.
                if let Some(active) = this.tabs.get(this.active).map(|tab| tab.id).filter(|active| *active != id) {
                    this.translate_automatically(active, cx);
                }
                // Page quittée ou autre choix pendant le téléchargement : les modèles restent, rien ne se traduit.
                let waiting = this.translate.pages.get(&id).is_some_and(|page| page.phase == Phase::Downloading);
                if !waiting || this.translate_pair(id) != (Some(from), to) {
                    // Une autre page a pu s'ouvrir dans cet onglet entre-temps.
                    this.translate_automatically(id, cx);
                    return cx.notify();
                }
                this.page_translation(id).phase = match &result {
                    Err(error) if !Store::was_cancelled(error) => {
                        log::warn!("modèles de traduction : {error}");
                        Phase::Failed(format!("Téléchargement impossible : {error}."))
                    },
                    _ => Phase::Idle,
                };
                if result.is_ok() {
                    this.start_translation(id, cx);
                }
                cx.notify();
            });
        })
        .detach();
        // Avancement dans le panneau.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS).await;
                let going = this.update(cx, |this, cx| {
                    cx.notify();
                    this.translate.pages.get(&id).is_some_and(|page| page.phase == Phase::Downloading)
                });
                if !going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// Commande d'automatisation `translate_page`.
    pub(super) fn translate_from_tool(&mut self, id: TabId, original: bool, automatic: Option<bool>, cx: &mut Context<Self>) -> Result<(), String> {
        if let Some(on) = automatic {
            self.set_automatic_translation(id, on, cx);
            return Ok(());
        }
        if original {
            self.keep_original(id, cx);
            return Ok(());
        }
        let (from, to) = self.translate_pair(id);
        match from {
            _ if !self.can_translate() => Err("la traduction demande le WebView du système".into()),
            None => Err("langue de la page inconnue".into()),
            Some(from) if from == to => Err("la page est déjà dans cette langue".into()),
            Some(_) => {
                self.start_translation(id, cx);
                Ok(())
            },
        }
    }

    /// À la demande de l'utilisateur : la page n'est plus retraduite d'elle-même.
    fn keep_original(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.show_original(id, cx);
        self.page_translation(id).original = true;
    }

    fn show_original(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.page_translation(id).phase = Phase::Idle;
        self.run_in_page(id, engine::ORIGINAL_SCRIPT.to_owned());
        cx.notify();
    }

    // --- Traducteur -------------------------------------------------------------

    fn open_translator(&mut self, cx: &mut Context<Self>) {
        if let Some(translator) = &mut self.translate.translator {
            translator.last = Instant::now();
            return;
        }
        self.translate.translator = Some(Translator { ready: false, queue: Vec::new(), pending: 0, last: Instant::now() });
        let dir = store(&self.profile.data_dir).dir().to_string_lossy().into_owned();
        self.send(ShellMsg::SetTranslator { dir: Some(dir) });
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(WATCH).await;
                if !this.update(cx, |this, cx| this.watch_translator(cx)).unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    /// Ferme le traducteur inutile ou muet ; `false` : plus rien à surveiller.
    fn watch_translator(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(translator) = &self.translate.translator else { return false };
        let quiet = translator.last.elapsed();
        if translator.pending > 0 && quiet > STUCK {
            self.fail_translations("le traducteur ne répond pas", cx);
        } else if translator.pending == 0 && quiet > IDLE {
            self.close_translator();
        }
        self.translate.translator.is_some()
    }

    fn close_translator(&mut self) {
        if self.translate.translator.take().is_some() {
            self.send(ShellMsg::SetTranslator { dir: None });
        }
    }

    fn translator_job(&mut self, job: String, cx: &mut Context<Self>) {
        self.open_translator(cx);
        let Some(translator) = &mut self.translate.translator else { return };
        translator.pending += 1;
        if translator.ready {
            self.send(ShellMsg::TranslatorJob { job });
        } else {
            translator.queue.push(job);
        }
    }

    pub(super) fn on_translator_reply(&mut self, body: &str, cx: &mut Context<Self>) {
        let Ok(reply) = serde_json::from_str::<TranslatorReply>(body) else { return };
        let Some(translator) = &mut self.translate.translator else { return };
        translator.last = Instant::now();
        if reply.pret {
            translator.ready = true;
            for job in std::mem::take(&mut translator.queue) {
                self.send(ShellMsg::TranslatorJob { job });
            }
            return;
        }
        translator.pending = translator.pending.saturating_sub(1);
        if let Some(error) = &reply.erreur {
            log::warn!("traducteur : {error}");
            self.fail_translations(error, cx);
            return;
        }
        let current = self.translate.pages.get(&reply.onglet).map(|page| &page.phase);
        if matches!(current, Some(Phase::Running { page, .. }) if *page == reply.page) {
            self.run_in_page(reply.onglet, engine::result_script(&reply));
        }
    }

    /// Le traducteur est perdu : les pages en cours reviennent à l'original.
    fn fail_translations(&mut self, reason: &str, cx: &mut Context<Self>) {
        self.close_translator();
        let running: Vec<TabId> =
            self.translate.pages.iter().filter(|(_, page)| matches!(page.phase, Phase::Running { left: 1.., .. })).map(|(id, _)| *id).collect();
        for id in running {
            self.show_original(id, cx);
            self.page_translation(id).phase = Phase::Failed(format!("Traduction interrompue : {reason}."));
        }
        cx.notify();
    }

    // --- Interface ----------------------------------------------------------------

    /// Icône de la barre d'adresse : page dans une autre langue, ou traduite.
    pub(super) fn render_translate_button(&mut self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let tab = self.tabs.get(self.active)?;
        if !self.can_translate() || !tab.is_web() || !is_web_url(&tab.url) {
            return None;
        }
        let phase = self.translate.pages.get(&tab.id).map(|page| page.phase.clone()).unwrap_or_default();
        if phase == Phase::Idle && !self.suggests_translation(tab.id) {
            return None;
        }
        let theme = Theme::get(cx);
        let (from, to) = self.translate_pair(tab.id);
        let from = from.map(from_language).unwrap_or_default();
        let (tip, active) = match &phase {
            Phase::Running { left: 0, .. } => (format!("Page traduite {from}"), true),
            Phase::Running { .. } => (format!("Traduction {from}…"), true),
            Phase::Downloading => ("Téléchargement des modèles de traduction…".to_owned(), true),
            Phase::Failed(_) => ("La traduction n'a pas abouti".to_owned(), false),
            Phase::Idle => (format!("Traduire {from} {}", to_language(to)), false),
        };
        let (bg, color) = if active { (theme.primary_container, theme.on_primary_container) } else { (gpui::transparent_black(), theme.primary) };
        let hover = if active { theme.hovered(bg, color) } else { theme.hover(color) };
        Some(
            div()
                .id("translate-page")
                .size(sp(28.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(bg)
                .hover(move |style| style.bg(hover))
                .tooltip(crate::ui::tooltip(tip))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    let position = event.position();
                    this.translate.picker = None;
                    this.toggle_overlay(OverlayKind::Translate, point(position.x + sp(40.), position.y + sp(20.)), Anchor::TopRight, cx);
                }))
                .child(icon(Icon::Translate, ic(18.), color)),
        )
    }

    /// Entrée « Traduire la page… » des menus.
    pub(super) fn translate_menu_item(&self) -> MenuItem {
        let enabled = self.can_translate() && self.tabs.get(self.active).is_some_and(|tab| tab.is_web() && is_web_url(&tab.url));
        MenuItem::new("Traduire la page…", |this, window, cx| {
            let position = point(window.viewport_size().width - sp(8.), sp(92.));
            this.translate.picker = None;
            this.open_overlay(OverlayKind::Translate, position, Anchor::TopRight, cx);
        })
        .icon(Icon::Translate)
        .enabled(enabled)
    }

    /// Interrupteur « Traduire automatiquement » du menu Page.
    pub(super) fn automatic_translation_item(&self) -> MenuItem {
        let on = self.settings().translate.automatic;
        MenuItem::new("Traduire automatiquement", move |this, _, cx| {
            if let Some(id) = this.tabs.get(this.active).map(|tab| tab.id) {
                this.set_automatic_translation(id, !on, cx);
            }
        })
        .icon(Icon::Translate)
        .toggled(on)
        .enabled(self.can_translate())
    }

    /// Bouton d'une langue, qui déplie la liste.
    fn language_button(&self, picker: Picker, label: String, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.translate.picker == Some(picker);
        let id = match picker {
            Picker::From => "translate-from",
            Picker::To => "translate-to",
            Picker::Settings => "translate-target",
        };
        let hover = theme.hover(theme.on_surface);
        div()
            .id(id)
            .h(sp(36.))
            .min_w_0()
            .pl(sp(12.))
            .pr(sp(6.))
            .flex()
            .items_center()
            .gap(sp(4.))
            .rounded(shape::SMALL)
            .border_1()
            .border_color(if open { theme.primary } else { theme.outline_variant })
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.translate.picker = (this.translate.picker != Some(picker)).then_some(picker);
                cx.notify();
            }))
            .child(div().flex_1().min_w_0().truncate().label_large().child(label))
            .child(icon(if open { Icon::ExpandLess } else { Icon::ExpandMore }, ic(18.), theme.on_surface_variant))
    }

    fn language_list(&self, picker: Picker, selected: Option<Code>, theme: &Theme, cx: &mut Context<Self>) -> Stateful<Div> {
        let hover = theme.hover(theme.on_surface);
        let mut list = div()
            .id("translate-languages")
            .max_h(px(240.))
            .overflow_y_scroll()
            .py(sp(4.))
            .rounded(shape::SMALL)
            .bg(theme.surface_container_high);
        if picker == Picker::From {
            list = list.child(
                div()
                    .id("translate-language-auto")
                    .h(sp(32.))
                    .px(sp(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .body_medium()
                    .when(selected.is_none(), |row| row.text_color(theme.primary))
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_language(picker, None, cx)))
                    .child("Détection automatique")
                    .children(selected.is_none().then(|| icon(Icon::Check, ic(16.), theme.primary))),
            );
        }
        for (index, language) in LANGUAGES.iter().enumerate() {
            let code = language.code;
            let chosen = selected == Some(code);
            list = list.child(
                div()
                    .id(("translate-language", index))
                    .h(sp(32.))
                    .px(sp(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .body_medium()
                    .when(chosen, |row| row.text_color(theme.primary))
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.pick_language(picker, Some(code), cx)))
                    .child(capitalized(code))
                    .children(chosen.then(|| icon(Icon::Check, ic(16.), theme.primary))),
            );
        }
        list
    }

    /// `None` : langue reconnue par TitanFox.
    fn pick_language(&mut self, picker: Picker, code: Option<Code>, cx: &mut Context<Self>) {
        self.translate.picker = None;
        if picker == Picker::Settings {
            if let Some(code) = code {
                self.update_settings(cx, |s| s.translate.target = code.to_owned());
            }
            return;
        }
        let Some(id) = self.tabs.get(self.active).map(|tab| tab.id) else { return };
        // Page déjà traduite : elle le sera de nouveau, dans les langues choisies.
        if matches!(self.translate.pages.get(&id).map(|page| &page.phase), Some(Phase::Running { .. })) {
            self.show_original(id, cx);
        }
        let page = self.page_translation(id);
        page.phase = Phase::Idle;
        if picker == Picker::From { page.from = code } else { page.to = code }
        cx.notify();
    }

    /// Panneau de la traduction.
    pub(super) fn render_translate_panel(&mut self, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let panel = div().w(sp(360.)).p(sp(16.)).flex().flex_col().gap(sp(12.));
        let Some(tab) = self.tabs.get(self.active) else { return panel };
        let (id, host) = (tab.id, host_of(&tab.url));
        let page = self.translate.pages.get(&id).cloned().unwrap_or_default();
        let (from, to) = self.translate_pair(id);
        let store = store(&self.profile.data_dir);
        let status = match (&page.phase, from) {
            (Phase::Failed(reason), _) => reason.clone(),
            (Phase::Downloading, _) => "Téléchargement des modèles…".to_owned(),
            (Phase::Running { left: 0, .. }, Some(from)) => format!("Traduite {} sur cet ordinateur", from_language(from)),
            (Phase::Running { left: 0..=1, .. }, _) => "Traduction en cours…".to_owned(),
            (Phase::Running { left, .. }, _) => format!("Traduction en cours ({left} textes)…"),
            (Phase::Idle, _) => match page.language {
                Some(code) => format!("Page en {}", engine::name(code)),
                None => "Langue non reconnue : choisissez-la".to_owned(),
            },
        };
        let from_label = match (page.from, page.language) {
            (Some(chosen), _) => capitalized(chosen),
            (None, Some(found)) => format!("Auto ({})", engine::name(found)),
            (None, None) => "Langue ?".to_owned(),
        };
        let mut panel = panel
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(12.))
                    .child(
                        div()
                            .size(sp(40.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .bg(theme.primary_container)
                            .child(icon(Icon::Translate, ic(22.), theme.on_primary_container)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().title_small().child("Traduire cette page"))
                            .child(
                                div()
                                    .body_small()
                                    .text_color(if matches!(page.phase, Phase::Failed(_)) { theme.error } else { theme.on_surface_variant })
                                    .child(status),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(8.))
                    .child(self.language_button(Picker::From, from_label, &theme, cx).flex_1())
                    .child(icon(Icon::ArrowForward, ic(18.), theme.on_surface_variant))
                    .child(self.language_button(Picker::To, capitalized(to), &theme, cx).flex_1()),
            );
        match self.translate.picker {
            Some(Picker::From) => panel = panel.child(self.language_list(Picker::From, page.from, &theme, cx)),
            Some(Picker::To) => panel = panel.child(self.language_list(Picker::To, Some(to), &theme, cx)),
            _ => {},
        }
        if page.phase == Phase::Downloading {
            let (received, total) = store.progress();
            let fraction = if total == 0 { 0. } else { (received as f32 / total as f32).min(1.) };
            panel = panel
                .child(
                    div()
                        .w_full()
                        .h(px(6.))
                        .rounded_full()
                        .overflow_hidden()
                        .bg(theme.surface_container_highest)
                        .child(div().h_full().rounded_full().bg(theme.primary).w(relative(fraction))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .body_small()
                                .text_color(theme.on_surface_variant)
                                .child(format!("{} sur {}", human_size(received), human_size(total))),
                        )
                        .child(text_button("translate-cancel", "Annuler", theme.primary).h(sp(32.)).on_click(cx.listener(move |this, _, _, cx| {
                            self::store(&this.profile.data_dir).cancel();
                            if let (Some(from), to) = this.translate_pair(id) {
                                this.translate.held.insert((from, to));
                            }
                            this.page_translation(id).phase = Phase::Idle;
                            cx.notify();
                        }))),
                );
        } else if matches!(page.phase, Phase::Running { .. }) {
            panel = panel.child(
                filled_button("translate-original", "Afficher l'original", &theme)
                    .on_click(cx.listener(move |this, _, _, cx| this.keep_original(id, cx))),
            );
        } else if let Some(from) = from.filter(|from| *from != to) {
            let missing = if store.ready(from, to).is_some() { 0 } else { store.missing_bytes(from, to) };
            if missing > 0 {
                panel = panel.child(div().body_small().text_color(theme.on_surface_variant).child(
                    "La traduction se fait sur cet ordinateur : le texte des pages ne part nulle part. \
                     Les modèles de Firefox sont à télécharger une fois, chez Mozilla.",
                ));
            }
            let label = if missing > 0 { format!("Télécharger et traduire (≈ {} Mo)", missing.div_ceil(1_000_000)) } else { "Traduire".to_owned() };
            panel = panel.child(
                filled_button("translate-start", label, &theme).on_click(cx.listener(move |this, _, _, cx| {
                    this.translate.picker = None;
                    this.start_translation(id, cx);
                })),
            );
        }

        let settings = self.settings().translate.clone();
        let line = |id: &'static str, label: String, on: bool| {
            (
                div().flex_1().min_w_0().body_medium().child(label),
                switch(id, on, &theme),
            )
        };
        let row = |label: Div, control: Stateful<Div>| div().flex().items_center().gap(sp(10.)).child(label).child(control);
        panel = panel.child(divider(&theme)).child(row(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().body_medium().child(format!("Auto → {}", engine::name(self.translate_target()))))
                .child(div().body_small().text_color(theme.on_surface_variant).child(
                    "Traduit chaque page dès son ouverture. Le modèle d'une nouvelle langue (≈ 25 Mo) se télécharge seul.",
                )),
            switch("translate-automatic", settings.automatic, &theme)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let on = !this.settings().translate.automatic;
                    this.set_automatic_translation(id, on, cx);
                })),
        ));
        if let Some(code) = page.from.or(page.language).filter(|code| *code != self.translate_target()) {
            if !settings.automatic {
                let (label, control) = line("translate-always", format!("Toujours traduire : {}", engine::name(code)), settings.always.iter().any(|c| c == code));
                panel = panel.child(row(
                    label,
                    control.on_click(cx.listener(move |this, _, _, cx| {
                        this.update_settings(cx, |s| {
                            toggle(&mut s.translate.always, code);
                            s.translate.never.retain(|never| never != code);
                        });
                        this.page_translation(id).original = false;
                        this.translate_automatically(id, cx);
                    })),
                ));
            }
            let (label, control) = line("translate-never", format!("Ne jamais traduire : {}", engine::name(code)), settings.never.iter().any(|c| c == code));
            panel = panel.child(row(
                label,
                control.on_click(cx.listener(move |this, _, _, cx| {
                    this.update_settings(cx, |s| {
                        toggle(&mut s.translate.never, code);
                        s.translate.always.retain(|always| always != code);
                    });
                })),
            ));
        }
        if let Some(host) = host {
            let (label, control) = line("translate-never-site", format!("Jamais sur {host}"), settings.never_sites.contains(&host));
            panel = panel.child(row(
                label.truncate(),
                control.on_click(cx.listener(move |this, _, _, cx| this.update_settings(cx, |s| toggle(&mut s.translate.never_sites, &host)))),
            ));
        }
        panel.child(div().flex().justify_end().child(text_button("translate-settings", "Réglages", theme.primary).h(sp(32.)).on_click(
            cx.listener(|this, _, window, cx| {
                this.close_overlay(cx);
                this.open_settings(Section::Translate, window, cx);
            }),
        )))
    }

    /// Puces d'une liste de réglages ; un clic retire l'entrée.
    fn removable_chips(
        &self,
        id: &'static str,
        entries: Vec<(String, String)>,
        theme: &Theme,
        cx: &mut Context<Self>,
        remove: fn(&mut TranslateSettings, &str),
    ) -> Div {
        let mut chips = div().flex().flex_wrap().gap(px(8.));
        if entries.is_empty() {
            return chips.child(div().body_small().text_color(theme.on_surface_variant).child("Aucune."));
        }
        for (index, (value, label)) in entries.into_iter().enumerate() {
            chips = chips.child(
                chip((id, index), label, false, theme)
                    .child(icon(Icon::Close, px(14.), theme.on_surface_variant))
                    .tooltip(crate::ui::tooltip("Retirer"))
                    .on_click(cx.listener(move |this, _, _, cx| this.update_settings(cx, |s| remove(&mut s.translate, &value)))),
            );
        }
        chips
    }

    /// Réglages de la traduction.
    pub(super) fn translate_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().translate.clone();
        let target = self.translate_target();
        let mut target_control =
            div().flex().flex_col().gap(px(8.)).child(div().flex().child(self.language_button(Picker::Settings, capitalized(target), theme, cx).w(px(240.))));
        if self.translate.picker == Some(Picker::Settings) {
            target_control = target_control.child(self.language_list(Picker::Settings, Some(target), theme, cx).w(px(240.)));
        }
        let languages = |codes: &[String]| codes.iter().map(|code| (code.clone(), capitalized(code))).collect();
        let sites = settings.never_sites.iter().map(|site| (site.clone(), site.clone())).collect();

        let models = store(&self.profile.data_dir);
        let installed = models.installed();
        let mut list = div().flex().flex_col().gap(px(4.));
        if installed.is_empty() {
            list = list.child(div().body_small().text_color(theme.on_surface_variant).child("Aucun."));
        }
        let several = installed.len() > 1;
        for (index, model) in installed.into_iter().enumerate() {
            let label = format!("{} → {}", capitalized(&model.from), engine::name(&model.to));
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon(Icon::Translate, px(18.), theme.on_surface_variant))
                    .child(div().flex_1().min_w_0().truncate().body_medium().child(label))
                    .child(
                        div().body_small().text_color(theme.on_surface_variant).child(format!("version {} · {}", model.version, human_size(model.bytes))),
                    )
                    .child(text_button(("translate-model", index), "Supprimer", theme.error).on_click(cx.listener(move |this, _, _, cx| {
                        let store = store(&this.profile.data_dir);
                        this.remove_models(|| store.remove(&model.from, &model.to), cx);
                    }))),
            );
        }
        if several {
            list = list.child(div().flex().justify_end().child(text_button("translate-models-all", "Tout supprimer", theme.error).on_click(
                cx.listener(|this, _, _, cx| {
                    let store = store(&this.profile.data_dir);
                    this.remove_models(|| store.remove_all(), cx);
                }),
            )));
        }
        Block {
            id: "translate",
            title: "Traduction des pages",
            rows: vec![
                Row::new(
                    "Proposer la traduction",
                    "Une icône dans la barre d'adresse quand une page est dans une autre langue. La traduction se fait sur cet ordinateur : \
                     le texte des pages n'est envoyé à aucun service.",
                )
                .keywords("traduire traduction langue translate")
                .control(switch("translate-suggest", settings.suggest, theme).on_click(
                    cx.listener(|this, _, _, cx| this.update_settings(cx, |s| s.translate.suggest = !s.translate.suggest)),
                )),
                Row::new(
                    "Traduire automatiquement",
                    "Langue détectée → la vôtre, dès l'ouverture de chaque page. Le modèle d'une nouvelle langue (environ 25 Mo) se télécharge seul.",
                )
                .keywords("traduire traduction automatique auto langue detection")
                .control(switch("translate-automatic-setting", settings.automatic, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.translate.held.clear();
                    this.update_settings(cx, |s| s.translate.automatic = !s.translate.automatic);
                }))),
                Row::new("Traduire vers", "Votre langue : les pages qui y sont déjà ne sont pas proposées.")
                    .keywords("traduire traduction langue cible")
                    .wide(target_control),
                Row::new("Modèles installés", "Ceux de Firefox, téléchargés chez Mozilla quand vous le demandez, un par langue.")
                    .keywords("traduire traduction modele telechargement espace disque")
                    .wide(list),
            ],
            advanced: vec![
                Row::new("Toujours traduire", "Ces langues sont traduites dès l'ouverture d'une page. S'ajoutent depuis le panneau de traduction.")
                    .keywords("traduire traduction automatique langue")
                    .wide(self.removable_chips("translate-always-chip", languages(&settings.always), theme, cx, |s, code| s.always.retain(|c| c != code))),
                Row::new("Ne jamais traduire", "Langues que vous lisez : rien n'est proposé.")
                    .keywords("traduire traduction jamais langue")
                    .wide(self.removable_chips("translate-never-chip", languages(&settings.never), theme, cx, |s, code| s.never.retain(|c| c != code))),
                Row::new("Jamais sur ces sites", "Ni proposition, ni traduction automatique.")
                    .keywords("traduire traduction jamais site")
                    .wide(self.removable_chips("translate-site-chip", sites, theme, cx, |s, site| s.never_sites.retain(|c| c != site))),
            ],
        }
    }

    /// Supprime des modèles ; le traducteur, qui les a en mémoire, se ferme.
    fn remove_models(&mut self, remove: impl FnOnce() -> std::io::Result<()>, cx: &mut Context<Self>) {
        self.close_translator();
        if let Err(error) = remove() {
            log::warn!("modèles de traduction : {error}");
            self.notice = Some(format!("Les modèles de traduction n'ont pas pu être supprimés : {error}"));
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_articles() {
        assert_eq!(from_language("en"), "de l'anglais");
        assert_eq!(from_language("de"), "de l'allemand");
        assert_eq!(from_language("he"), "de l'hébreu");
        assert_eq!(from_language("hu"), "du hongrois");
        assert_eq!(from_language("fr"), "du français");
        assert_eq!(to_language("fr"), "vers le français");
        assert_eq!(to_language("en"), "vers l'anglais");
    }

    #[test]
    fn automatic_translation_respects_the_exceptions() {
        let page = PageTranslation::default();
        let mut settings = TranslateSettings::default();
        assert!(!automatic(&settings, &page, "en", Some("a.test")));
        settings.always.push("de".into());
        assert!(automatic(&settings, &page, "de", None) && !automatic(&settings, &page, "en", None));
        settings.automatic = true;
        assert!(automatic(&settings, &page, "en", Some("a.test")));
        // Langue que l'utilisateur lit, site écarté, page qui refuse, original demandé, texte déjà dans sa langue.
        settings.never.push("es".into());
        settings.never_sites.push("a.test".into());
        assert!(!automatic(&settings, &page, "es", None) && !automatic(&settings, &page, "en", Some("a.test")));
        assert!(!automatic(&settings, &PageTranslation { refuses: true, ..Default::default() }, "en", None));
        assert!(!automatic(&settings, &PageTranslation { original: true, ..Default::default() }, "de", None));
        assert!(!automatic(&settings, &PageTranslation { native: true, ..Default::default() }, "en", None));
    }

    #[test]
    fn lists_are_toggled() {
        let mut list = vec!["en".to_owned()];
        toggle(&mut list, "de");
        toggle(&mut list, "en");
        assert_eq!(list, ["de"]);
    }
}

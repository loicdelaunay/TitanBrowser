//! Adresses et cartes dans les pages : liste sous les champs reconnus, et
//! proposition d'enregistrer ce qui a été envoyé.
//!
//! Mêmes règles que pour les mots de passe (`passwords_ui.rs`) : l'origine de
//! la page et celle du cadre viennent du moteur et sont revérifiées au moment
//! de remplir ; rien ne part sans un vrai clic dans ces panneaux ; la page
//! n'apprend rien. En plus :
//! - une carte n'est proposée que si la page et le cadre sont en https (ou sur
//!   cet ordinateur), et le système confirme l'identité avant d'en donner le
//!   numéro ;
//! - dans un cadre d'un autre site (Stripe, Adyen…), la liste nomme ce site :
//!   c'est lui qui recevra ce qui est rempli.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    AnyElement, Anchor, ClickEvent, Context, Entity, MouseButton, SharedString, Window, anchored, deferred, div, point, prelude::*, px,
};
use titanfox_ipc::{FormFrame, LoadState, Rect, ShellMsg, TabId};
use titanfox_pages::forms::{self, Address, Card, CardDraft, Focus, Kind, Offer, PageMessage, Submission, address, card};
use titanfox_pages::passwords::FieldRect;

use super::{Browser, forms_page};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::passwords::consent::{self, Consent};
use crate::passwords::vault::wallet::{Entry, Item};
use crate::passwords::{self, Secret, Vault, now_ms, site};
use crate::platform;
use crate::settings::EngineKind;
use crate::text_input::TextInput;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{filled_button, icon, text_button};

/// Temps pendant lequel un panneau qui vient d'apparaître ignore les clics.
const CLICK_GUARD: Duration = Duration::from_millis(500);
/// Cliquer dans la liste ôte le focus à la page : la liste attend un peu.
const BLUR_DELAY: Duration = Duration::from_millis(250);
/// Le focus que déplace un remplissage ne rouvre aucune liste.
const AFTER_FILL: Duration = Duration::from_millis(1500);
/// La page ouverte après un envoi a ce temps avant la proposition.
const AFTER_LOAD: Duration = Duration::from_millis(1500);
/// Envoi suivi d'aucun changement de page : oublié (vrai envoi, simple clic).
const SURE_LIFE: Duration = Duration::from_secs(90);
const GUESS_LIFE: Duration = Duration::from_secs(20);
/// Carte saisie dans un cadre d'un autre site, en attente de l'envoi.
const DRAFT_LIFE: Duration = Duration::from_secs(10 * 60);
/// Proposition d'enregistrer laissée sans réponse.
const PROMPT_LIFE: Duration = Duration::from_secs(5 * 60);
/// Une confirmation du système vaut pour la minute qui suit.
const CONSENT_LIFE: Duration = Duration::from_secs(60);

#[derive(Default)]
pub(super) struct FormsState {
    popup: Option<Popup>,
    pub(super) popup_rect: Rc<Cell<Option<Rect>>>,
    /// Propositions de chaque onglet : une adresse et une carte peuvent se suivre.
    prompts: HashMap<TabId, Vec<Prompt>>,
    pub(super) prompt_rect: Rc<Cell<Option<Rect>>>,
    pending: HashMap<TabId, Pending>,
    drafts: HashMap<TabId, Draft>,
    serial: u64,
    filled: Option<Instant>,
    confirmed: Option<Instant>,
    /// Disponibilité de la confirmation déjà demandée au système.
    warmed: bool,
    /// Question du système en cours : une seule à la fois.
    asking: bool,
    pub(super) page: forms_page::PageState,
}

/// Liste sous un champ.
struct Popup {
    tab: TabId,
    /// Origine de l'onglet, et du document qui a le champ : la même, sauf dans
    /// un cadre d'un autre site (`frame`).
    page: String,
    origin: String,
    frame: Option<u32>,
    focus: Focus,
    /// Place du champ dans la page de l'onglet.
    rect: FieldRect,
    lines: Vec<Line>,
    since: Instant,
    since_at: (f32, f32),
    serial: u64,
}

/// Ligne de la liste : d'une carte, seulement ses 4 derniers chiffres.
#[derive(Clone, PartialEq)]
struct Line {
    id: String,
    title: String,
    detail: String,
}

/// Formulaire envoyé, dont on attend de savoir s'il a été accepté.
struct Pending {
    page: String,
    address: Option<Address>,
    card: Option<Card>,
    sent: Instant,
    sure: bool,
    /// La page a commencé à changer depuis.
    left: bool,
}

struct Draft {
    origin: String,
    card: CardDraft,
    at: Instant,
}

#[allow(clippy::large_enum_variant)]
enum Proposal {
    Address(Offer<Address>),
    Card(Offer<Card>),
}

struct Prompt {
    page: String,
    proposal: Proposal,
    label: Entity<TextInput>,
    since: Instant,
    serial: u64,
    error: Option<String>,
}

/// « Maison · Camille Essai », ou le nom seul.
pub(super) fn titled(label: &str, title: &str) -> String {
    if label.is_empty() { title.to_owned() } else { format!("{label} · {title}") }
}

/// Année et mois en cours, pour les cartes périmées.
pub(super) fn this_month() -> (u16, u8) {
    let now = jiff::ZonedDateTime::now();
    (now.year() as u16, now.month() as u8)
}

fn address_line(entry: Entry<Address>) -> Line {
    Line { title: titled(&entry.label, &entry.value.title()), detail: entry.value.summary(), id: entry.id }
}

fn card_line(entry: Entry<Card>) -> Line {
    let expired = entry.value.expired(this_month());
    let mut detail = format!("{} {}", if expired { "Expirée depuis" } else { "Expire" }, entry.value.expiry());
    if !entry.value.holder.is_empty() {
        detail = format!("{detail} · {}", entry.value.holder.expose());
    }
    Line { title: titled(&entry.label, &entry.value.title()), detail, id: entry.id }
}

/// Place, dans l'onglet, d'un champ du cadre `frame` ; `None` si le moteur ne
/// sait pas où est ce cadre, ou s'il est invisible.
fn place_in_tab(rect: FieldRect, frame: Option<FormFrame>) -> Option<FieldRect> {
    let Some(frame) = frame else { return Some(rect) };
    let place = frame.place?;
    let end = |start: f32, size: f32, limit: f32| (start + size).clamp(0., limit);
    let (x, y) = ((rect.x * place.scale).clamp(0., place.width), (rect.y * place.scale).clamp(0., place.height));
    // Un cadre ne fait pas apparaître la liste hors de chez lui.
    let width = end(rect.x * place.scale, rect.width * place.scale, place.width) - x;
    let height = end(rect.y * place.scale, rect.height * place.scale, place.height) - y;
    (width >= 1. && height >= 1.).then_some(FieldRect { x: place.x + x, y: place.y + y, width, height })
}

impl Browser {
    /// Le remplissage agit-il dans les pages de cette fenêtre ? Adresses, cartes.
    fn forms_active(&self) -> (bool, bool) {
        let settings = &self.settings.settings;
        let on = cfg!(any(windows, target_os = "macos"))
            && settings.engine == EngineKind::System
            // Bitwarden, 1Password… remplissent aussi les adresses et les cartes.
            && (settings.passwords.beside_extension || self.password_extension().is_none());
        (on && settings.forms.addresses, on && settings.forms.cards)
    }

    pub(super) fn send_form_settings(&self) {
        let (addresses, cards) = self.forms_active();
        // Enregistrer : jamais en navigation privée.
        self.send(ShellMsg::SetFormFiller { addresses, cards, capture: !self.is_private() });
    }

    pub(super) fn just_filled_form(&self) -> bool {
        self.forms.asking || self.forms.filled.is_some_and(|at| at.elapsed() < AFTER_FILL)
    }

    /// Le coffre a changé ici : les pages de gestion ouvertes suivent.
    pub(super) fn forms_changed(&mut self, cx: &mut Context<Self>) {
        self.refresh_forms_page();
        for other in cx.windows().into_iter().filter_map(|w| w.downcast::<Browser>()) {
            // Cette fenêtre-ci, en cours de mise à jour, est ignorée.
            let _ = other.update(cx, |browser, _, cx| {
                browser.refresh_forms_page();
                cx.notify();
            });
        }
        cx.notify();
    }

    // --- Messages des pages ---------------------------------------------------

    /// Message du script d'une page ou d'un cadre. `page`, `source` et `frame`
    /// viennent du moteur ; `body`, de la page.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn on_form_message(
        &mut self,
        tab: TabId,
        page: &str,
        source: &str,
        frame: Option<FormFrame>,
        body: &Secret,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (addresses, cards) = self.forms_active();
        let Some(index) = self.index_of(tab).filter(|_| addresses || cards) else { return };
        let (Some(page), Some(origin)) = (site::origin_of(page), site::origin_of(source)) else { return };
        // Message d'une page que l'onglet n'affiche plus : ignoré.
        if self.tab_origin(index).as_ref() != Some(&page) || (frame.is_none() && origin != page) {
            return;
        }
        let Some(message) = forms::parse(body.expose()) else { return };
        let secure = forms::is_secure(&page) && forms::is_secure(&origin);
        let can_save = !self.is_private();
        match message {
            PageMessage::Focus(focus) => {
                let wanted = match focus.kind {
                    Kind::Address => addresses,
                    Kind::Card => cards && secure,
                };
                let beside = self.beside_index() == Some(index);
                if !wanted || self.just_filled_form() || !(beside || index == self.active) {
                    return;
                }
                let Some(rect) = place_in_tab(focus.rect, frame) else { return };
                // Champ de la page d'à côté : elle prend d'abord la main.
                if beside {
                    self.on_page_focused(tab, window, cx);
                }
                self.show_form_popup(tab, page, origin, frame.map(|frame| frame.key), focus, rect, cx);
            },
            PageMessage::Blur(field) => self.hide_form_popup_soon(tab, field, cx),
            PageMessage::Moved => {
                if self.forms.popup.as_ref().is_some_and(|popup| popup.tab == tab && popup.frame.is_some()) {
                    self.close_form_popup(cx);
                }
            },
            PageMessage::Draft(card) if can_save && cards && secure && frame.is_some() => self.keep_draft(tab, origin, card, cx),
            PageMessage::Submit(submission) if can_save => {
                let submission = Submission {
                    address: submission.address.filter(|_| addresses),
                    card: submission.card.filter(|_| cards && secure),
                    ..submission
                };
                self.keep_submission(tab, page, submission, cx);
            },
            PageMessage::Gone => self.form_accepted(tab, window, cx),
            PageMessage::Draft(_) | PageMessage::Submit(_) => {},
        }
    }

    /// Carte saisie dans un cadre d'un prestataire de paiement, parfois une
    /// case par cadre : les morceaux d'un même site sont réunis.
    fn keep_draft(&mut self, tab: TabId, origin: String, card: CardDraft, cx: &mut Context<Self>) {
        let now = Instant::now();
        match self.forms.drafts.get_mut(&tab).filter(|draft| draft.origin == origin) {
            Some(draft) => {
                draft.card.merge(card);
                draft.at = now;
            },
            None => {
                self.forms.drafts.insert(tab, Draft { origin, card, at: now });
            },
        }
        self.forget_forms_later(DRAFT_LIFE, cx);
    }

    fn keep_submission(&mut self, tab: TabId, page: String, submission: Submission, cx: &mut Context<Self>) {
        let now = Instant::now();
        let card = submission.card.as_ref().and_then(CardDraft::complete).or_else(|| {
            let draft = self.forms.drafts.get(&tab).filter(|draft| now.duration_since(draft.at) < DRAFT_LIFE)?;
            self.settings.settings.forms.cards.then(|| draft.card.complete()).flatten()
        });
        let address = submission.address.filter(Address::is_complete);
        // Un clic ailleurs dans la page n'efface pas ce qui vient d'être envoyé.
        if address.is_none() && card.is_none() {
            return;
        }
        let sure = submission.sure;
        let pending = self.forms.pending.entry(tab).or_insert_with(|| Pending { page: page.clone(), address: None, card: None, sent: now, sure, left: false });
        if pending.page != page {
            *pending = Pending { page, address: None, card: None, sent: now, sure, left: false };
        }
        // Commande en plusieurs étapes : l'adresse, puis la carte.
        pending.address = address.or(pending.address.take());
        pending.card = card.or(pending.card.take());
        (pending.sent, pending.sure, pending.left) = (now, sure, false);
        self.forget_forms_later(SURE_LIFE, cx);
    }

    /// Ce qui n'a pas eu de suite ne reste pas en mémoire.
    fn forget_forms_later(&self, delay: Duration, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update(cx, |this, _| {
                let now = Instant::now();
                this.forms.pending.retain(|_, pending| now.duration_since(pending.sent) < SURE_LIFE);
                this.forms.drafts.retain(|_, draft| now.duration_since(draft.at) < DRAFT_LIFE);
            });
        })
        .detach();
    }

    /// Chargement d'un onglet : la page suivante veut dire que l'envoi est passé.
    pub(super) fn forms_on_load(&mut self, tab: TabId, state: LoadState, window: &mut Window, cx: &mut Context<Self>) {
        if state == LoadState::Started && self.forms.popup.as_ref().is_some_and(|popup| popup.tab == tab) {
            self.close_form_popup(cx);
        }
        let Some(pending) = self.forms.pending.get_mut(&tab) else { return };
        let delay = match state {
            LoadState::Started => {
                pending.left = true;
                return;
            },
            // Page qui n'en finit pas de charger : on n'attend pas la fin.
            LoadState::HeadParsed => AFTER_LOAD * 4,
            LoadState::Complete => AFTER_LOAD,
        };
        if !pending.left {
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.forms.pending.get(&tab).is_some_and(|pending| pending.left) {
                    this.form_accepted(tab, window, cx);
                }
            });
        })
        .detach();
    }

    // --- Proposer d'enregistrer ------------------------------------------------

    fn form_accepted(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(pending) = self.forms.pending.remove(&tab) else { return };
        self.forms.drafts.remove(&tab);
        let life = if pending.sure { SURE_LIFE } else { GUESS_LIFE };
        if pending.sent.elapsed() >= life || self.is_private() {
            return;
        }
        let vault = self.known_vault();
        // Coffre illisible : ne pas proposer ce qui échouerait.
        if vault.is_none() && self.passwords.failed {
            return;
        }
        fn known<T: Item>(vault: Option<&Vault>, page: &str) -> Option<Vec<(String, T)>> {
            let Some(vault) = vault else { return Some(Vec::new()) };
            if vault.never_entries::<T>().ok()?.iter().any(|site| site == page) {
                return None;
            }
            Some(vault.entries::<T>().ok()?.into_iter().map(|entry| (entry.id, entry.value)).collect())
        }
        let (addresses, cards) = self.forms_active();
        let mut proposals = Vec::new();
        if let Some(sent) = pending.address.filter(|_| addresses)
            && let Some(known) = known::<Address>(vault.as_deref(), &pending.page)
        {
            proposals.extend(address::decide(&known, &sent).map(Proposal::Address));
        }
        if let Some(sent) = pending.card.filter(|_| cards)
            && let Some(known) = known::<Card>(vault.as_deref(), &pending.page)
        {
            proposals.extend(card::decide(&known, &sent, this_month()).map(Proposal::Card));
        }
        if proposals.is_empty() {
            return;
        }
        let mut prompts = Vec::new();
        for proposal in proposals {
            self.forms.serial += 1;
            let label = cx.new(|cx| TextInput::new("Surnom, facultatif (« Maison », « Carte pro »…)", window, cx));
            prompts.push(Prompt { page: pending.page.clone(), proposal, label, since: Instant::now(), serial: self.forms.serial, error: None });
        }
        let serials: Vec<u64> = prompts.iter().map(|prompt| prompt.serial).collect();
        self.forms.prompts.insert(tab, prompts);
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PROMPT_LIFE).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(prompts) = this.forms.prompts.get_mut(&tab) {
                    prompts.retain(|prompt| !serials.contains(&prompt.serial));
                    this.after_prompt(tab, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Proposition retirée : la suivante de l'onglet prend sa place.
    fn after_prompt(&mut self, tab: TabId, cx: &mut Context<Self>) {
        match self.forms.prompts.get_mut(&tab) {
            Some(prompts) if prompts.is_empty() => {
                self.forms.prompts.remove(&tab);
            },
            // Elle apparaît sous la souris : le délai avant de cliquer repart.
            Some(prompts) => prompts[0].since = Instant::now(),
            None => {},
        }
        self.forms.prompt_rect.set(None);
        self.sync_occlusion();
        cx.notify();
    }

    fn close_form_prompt(&mut self, tab: TabId, cx: &mut Context<Self>) {
        if let Some(prompts) = self.forms.prompts.get_mut(&tab)
            && !prompts.is_empty()
        {
            prompts.remove(0);
        }
        self.after_prompt(tab, cx);
    }

    fn accept_form_prompt(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(prompt) = self.forms.prompts.get(&tab).and_then(|prompts| prompts.first()).filter(|p| p.since.elapsed() >= CLICK_GUARD) else {
            return;
        };
        let label = prompt.label.read(cx).text().trim().to_owned();
        fn save<T: Item>(vault: &Vault, offer: &Offer<T>, label: &str) -> anyhow::Result<()> {
            match offer {
                Offer::Save(value) => vault.save_entry(None, Some(label), value.clone(), now_ms()),
                // Supprimé entre-temps : enregistré comme neuf.
                Offer::Update(id, value) => {
                    vault.save_entry(Some(id), None, value.clone(), now_ms()).or_else(|_| vault.save_entry(None, None, value.clone(), now_ms()))
                },
            }
        }
        let saved = passwords::vault(&self.profile.data_dir).and_then(|vault| match &prompt.proposal {
            Proposal::Address(offer) => save(&vault, offer, &label),
            Proposal::Card(offer) => save(&vault, offer, &label),
        });
        match saved {
            Ok(()) => {
                self.close_form_prompt(tab, cx);
                self.forms_changed(cx);
            },
            Err(error) => {
                log::error!("adresse ou carte non enregistrée : {error:#}");
                if let Some(prompt) = self.forms.prompts.get_mut(&tab).and_then(|prompts| prompts.first_mut()) {
                    prompt.error = Some(format!("Non enregistré : {error:#}."));
                }
                cx.notify();
            },
        }
    }

    fn never_save_form(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(prompt) = self.forms.prompts.get(&tab).and_then(|prompts| prompts.first()).filter(|p| p.since.elapsed() >= CLICK_GUARD) else {
            return;
        };
        let kept = passwords::vault(&self.profile.data_dir).and_then(|vault| match prompt.proposal {
            Proposal::Address(_) => vault.set_never_entry::<Address>(&prompt.page, true),
            Proposal::Card(_) => vault.set_never_entry::<Card>(&prompt.page, true),
        });
        if let Err(error) = kept {
            log::error!("« jamais pour ce site » non retenu : {error:#}");
        }
        self.close_form_prompt(tab, cx);
        self.forms_changed(cx);
    }

    // --- Liste sous le champ -----------------------------------------------------

    #[allow(clippy::too_many_arguments)]
    fn show_form_popup(
        &mut self,
        tab: TabId,
        page: String,
        origin: String,
        frame: Option<u32>,
        focus: Focus,
        rect: FieldRect,
        cx: &mut Context<Self>,
    ) {
        // Même champ pour les deux (l'adresse e-mail) : un compte connu du site passe avant.
        if self.shows_password_popup(tab) {
            return;
        }
        let lines: Vec<Line> = match (self.known_vault(), focus.kind) {
            (None, _) => Vec::new(),
            (Some(vault), Kind::Address) => vault.entries().unwrap_or_default().into_iter().map(address_line).collect(),
            (Some(vault), Kind::Card) => vault.entries().unwrap_or_default().into_iter().map(card_line).collect(),
        };
        if lines.is_empty() {
            return self.close_form_popup(cx);
        }
        self.forms.serial += 1;
        // Même liste au même endroit : le délai avant de pouvoir cliquer court toujours.
        let place = (rect.x, rect.y);
        let (since, since_at) = self
            .forms
            .popup
            .as_ref()
            .filter(|old| {
                old.tab == tab
                    && (&old.page, &old.origin, old.frame) == (&page, &origin, frame)
                    && old.focus.kind == focus.kind
                    && old.focus.tokens == focus.tokens
                    && old.lines == lines
                    && (old.since_at.0 - place.0).abs() < 2.
                    && (old.since_at.1 - place.1).abs() < 2.
            })
            .map_or_else(|| (Instant::now(), place), |old| (old.since, old.since_at));
        // Windows met parfois des secondes à dire, la première fois, s'il peut
        // confirmer l'identité : la question est posée avant le clic.
        if cfg!(windows) && focus.kind == Kind::Card && !std::mem::replace(&mut self.forms.warmed, true) {
            cx.background_spawn(async { consent::is_available() }).detach();
        }
        self.forms.popup = Some(Popup { tab, page, origin, frame, focus, rect, lines, since, since_at, serial: self.forms.serial });
        cx.notify();
    }

    pub(super) fn close_form_popup(&mut self, cx: &mut Context<Self>) {
        if self.forms.popup.take().is_some() {
            self.forms.popup_rect.set(None);
            self.sync_occlusion();
            cx.notify();
        }
    }

    /// L'onglet affiché change : liste fermée, et plus rien de confidentiel sur
    /// la page de gestion.
    pub(super) fn leave_forms(&mut self, cx: &mut Context<Self>) {
        self.close_form_popup(cx);
        self.leave_forms_page(cx);
    }

    fn hide_form_popup_soon(&mut self, tab: TabId, field: u32, cx: &mut Context<Self>) {
        // D'un cadre à l'autre, l'adieu du premier peut arriver après l'annonce
        // du second : il ne ferme que sa propre liste.
        let Some(serial) = self.forms.popup.as_ref().filter(|popup| popup.tab == tab && popup.focus.field == field).map(|popup| popup.serial) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(BLUR_DELAY).await;
            let _ = this.update(cx, |this, cx| {
                if this.forms.popup.as_ref().is_some_and(|popup| popup.serial == serial) {
                    this.close_form_popup(cx);
                }
            });
        })
        .detach();
    }

    /// La liste peut-elle encore remplir ? Même onglet, même page, réglage actif.
    fn form_popup_fits(&self, popup: &Popup) -> bool {
        let (addresses, cards) = self.forms_active();
        (if popup.focus.kind == Kind::Card { cards } else { addresses })
            && self.tabs.get(self.active).is_some_and(|tab| tab.id == popup.tab)
            && self.tab_origin(self.active).as_ref() == Some(&popup.page)
    }

    fn take_clicked_form_popup(&mut self, cx: &mut Context<Self>) -> Option<Popup> {
        let popup = self.forms.popup.as_ref()?;
        if popup.since.elapsed() < CLICK_GUARD {
            // La page reprend le focus que ce clic lui a ôté : la liste reste.
            self.send(ShellMsg::FocusContent);
            return None;
        }
        let popup = self.forms.popup.take();
        self.forms.popup_rect.set(None);
        self.sync_occlusion();
        cx.notify();
        popup.filter(|popup| self.form_popup_fits(popup))
    }

    /// Clic sur une ligne : l'adresse part tout de suite, la carte après la
    /// confirmation du système.
    fn fill_form(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(popup) = self.take_clicked_form_popup(cx) else { return };
        let Some(vault) = self.known_vault() else { return };
        match popup.focus.kind {
            Kind::Address => {
                let Ok(Some(entry)) = vault.entry::<Address>(&id) else { return };
                let values = Secret::new(entry.value.values(&popup.focus.tokens).to_string());
                self.send_form_values::<Address>(popup, &id, values, window, cx);
            },
            Kind::Card => {
                let Ok(Some(entry)) = vault.entry::<Card>(&id) else { return };
                let reason = format!("Remplir la carte {} sur {}", entry.value.title(), site::host_of(&popup.origin));
                self.with_card_consent(reason, window, cx, move |this, confirmed, window, cx| {
                    // La page a pu changer pendant la question.
                    if confirmed && this.form_popup_fits(&popup) {
                        let values = entry.value.values(&popup.focus.tokens);
                        this.send_form_values::<Card>(popup, &id, values, window, cx);
                    } else {
                        this.focus_content(window, cx);
                    }
                });
            },
        }
    }

    fn send_form_values<T: Item>(&mut self, popup: Popup, id: &str, values: Secret, window: &mut Window, cx: &mut Context<Self>) {
        self.forms.filled = Some(Instant::now());
        self.send(ShellMsg::FillForm {
            id: popup.tab,
            page: popup.page,
            origin: popup.origin,
            frame: popup.frame,
            field: popup.focus.field,
            values,
        });
        self.focus_content(window, cx);
        if !self.is_private()
            && let Some(vault) = self.known_vault()
            && let Err(error) = vault.mark_entry_used::<T>(id, now_ms())
        {
            log::warn!("coffre : {error:#}");
        }
    }

    /// Lance `then` après la confirmation du système (Windows Hello, Touch ID,
    /// mot de passe du Mac) ; faux : refusée. Sans rien pour confirmer,
    /// l'action se fait, comme pour les mots de passe : la page de gestion le dit.
    pub(super) fn with_card_consent(
        &mut self,
        reason: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, bool, &mut Window, &mut Context<Self>) + 'static,
    ) {
        if self.forms.confirmed.is_some_and(|at| at.elapsed() < CONSENT_LIFE) {
            return then(self, true, window, cx);
        }
        if std::mem::replace(&mut self.forms.asking, true) {
            return;
        }
        let handle = platform::window_id(window);
        cx.spawn_in(window, async move |this, cx| {
            let answer = cx.background_spawn(async move { consent::ask(handle, &reason) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.forms.asking = false;
                if answer == Consent::Confirmed {
                    this.forms.confirmed = Some(Instant::now());
                }
                then(this, answer != Consent::Refused, window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    // --- Dessin --------------------------------------------------------------------

    /// Liste et proposition de l'onglet affiché.
    pub(super) fn render_form_layers(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        // Onglets fermés : ce qu'ils ont envoyé est oublié.
        let tabs = &self.tabs;
        let open = |id: &TabId| tabs.iter().any(|tab| tab.id == *id);
        self.forms.pending.retain(|id, _| open(id));
        self.forms.drafts.retain(|id, _| open(id));
        self.forms.prompts.retain(|id, _| open(id));
        let showing = self.shows_web_content() && self.overlay.is_none() && self.fullscreen != Some(super::Fullscreen::Page);
        let active = self.tabs.get(self.active).map(|tab| tab.id);
        if self.forms.popup.as_ref().is_some_and(|popup| !showing || !self.form_popup_fits(popup)) {
            self.forms.popup = None;
        }
        let mut layers = Vec::new();
        layers.extend(self.render_form_popup(window, cx));
        // Une seule question à la fois sous la barre d'adresse.
        let busy = self.permission_prompts.iter().any(|prompt| Some(prompt.tab) == active) || active.is_some_and(|id| self.shows_password_prompt(id));
        let prompting = showing && !busy && active.is_some_and(|id| self.forms.prompts.contains_key(&id));
        if prompting {
            layers.extend(self.render_form_prompt(window, cx));
        }
        // Panneaux disparus : la page reprend leur place.
        let mut freed = false;
        if self.forms.popup.is_none() {
            freed |= self.forms.popup_rect.replace(None).is_some();
        }
        if !prompting {
            freed |= self.forms.prompt_rect.replace(None).is_some();
        }
        if freed {
            self.sync_occlusion();
        }
        layers
    }

    fn render_form_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let popup = self.forms.popup.as_ref()?;
        let zoom = self.tabs.get(self.active)?.zoom;
        let theme = Theme::get(cx);
        // Pixels CSS → pixels de la fenêtre ; la liste reste dans la page.
        let scale = window.scale_factor();
        let area = self.active_page_rect();
        let (left, top) = (area.x as f32 / scale, area.y as f32 / scale);
        let (width, height) = (area.width as f32 / scale, area.height as f32 / scale);
        let rect = popup.rect;
        let x = left + (rect.x * zoom).clamp(0., width);
        let (above, below) = ((rect.y * zoom).clamp(0., height), ((rect.y + rect.height) * zoom).clamp(0., height));
        // Sous le champ, ou au-dessus s'il est en bas de la page.
        let (y, anchor) =
            if height - below < 260. && above > height - below { (top + above - 4., Anchor::BottomLeft) } else { (top + below + 4., Anchor::TopLeft) };

        let is_card = popup.focus.kind == Kind::Card;
        let glyph = if is_card { Icon::CreditCard } else { Icon::LocationOn };
        let mut panel = div().w(px((rect.width * zoom).clamp(300., 420.))).py(sp(6.)).flex().flex_col().child(
            div()
                .px(sp(14.))
                .py(sp(6.))
                .flex()
                .items_center()
                .gap(sp(8.))
                .child(icon(glyph, ic(16.), theme.primary))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .label_medium()
                        .text_color(theme.on_surface_variant)
                        .child(format!("TitanFox · {}", site::host_of(&popup.page))),
                ),
        );
        // Le champ est à un autre site : c'est lui qui recevra tout.
        if popup.frame.is_some() && popup.origin != popup.page {
            panel = panel.child(
                div()
                    .mx(sp(8.))
                    .mb(sp(6.))
                    .px(sp(8.))
                    .py(sp(6.))
                    .rounded(shape::SMALL)
                    .bg(theme.secondary_container)
                    .text_color(theme.on_secondary_container)
                    .body_small()
                    .child(format!("Formulaire d'un autre site, inclus dans cette page : {}", site::host_of(&popup.origin))),
            );
        }
        if site::is_insecure(&popup.origin) || site::is_insecure(&popup.page) {
            panel = panel.child(
                div()
                    .px(sp(14.))
                    .pb(sp(6.))
                    .body_small()
                    .text_color(theme.error)
                    .child("Connexion non sécurisée : ce que vous envoyez peut être lu en chemin."),
            );
        }
        let mut list = div().id("form-popup-list").max_h(px(260.)).overflow_y_scroll().flex().flex_col();
        for (index, line) in popup.lines.iter().enumerate() {
            let id = line.id.clone();
            list = list.child(
                Self::password_row(&theme, ("form-entry", index), glyph, line.title.clone().into(), line.detail.clone().into())
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, window, cx| this.fill_form(id.clone(), window, cx))),
            );
        }
        panel = panel
            .child(list)
            // Tout ce qui partira est dit, y compris hors de l'écran.
            .child(
                div()
                    .px(sp(14.))
                    .pt(sp(4.))
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .child(format!("Remplira : {}.", forms::labels(&popup.focus.tokens))),
            )
            .child(div().my(sp(4.)).h(px(1.)).w_full().bg(theme.outline_variant))
            .child(
                div()
                    .id("form-manage")
                    .h(sp(34.))
                    .px(sp(14.))
                    .flex()
                    .items_center()
                    .body_medium()
                    .text_color(theme.on_surface_variant)
                    .hover({
                        let hover = theme.hover(theme.on_surface);
                        move |style| style.bg(hover)
                    })
                    .child("Gérer les adresses et les cartes…")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            if this.take_clicked_form_popup(cx).is_some() {
                                this.show_page(InternalPage::Autofill, window, cx);
                            }
                        }),
                    ),
            );
        let panel = self.floating(panel, self.forms.popup_rect.clone(), window, cx);
        Some(
            deferred(anchored().position(point(px(x), px(y))).anchor(anchor).snap_to_window_with_margin(px(8.)).child(panel))
                .with_priority(1)
                .into_any_element(),
        )
    }

    /// « Enregistrer l'adresse ? », sous la barre d'adresse.
    fn render_form_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.tabs.get(self.active)?.id;
        let prompt = self.forms.prompts.get(&tab)?.first()?;
        let theme = Theme::get(cx);
        let (glyph, title, lines, note, updating): (_, _, Vec<SharedString>, _, _) = match &prompt.proposal {
            Proposal::Address(offer) => {
                let (Offer::Save(value) | Offer::Update(_, value)) = offer;
                let updating = matches!(offer, Offer::Update(..));
                let contact = [value.phone.as_str(), value.email.as_str()].into_iter().filter(|text| !text.is_empty()).collect::<Vec<_>>().join(" · ");
                let lines = [value.title(), value.organization.clone(), value.summary(), contact];
                (
                    Icon::LocationOn,
                    if updating { "Compléter l'adresse enregistrée ?" } else { "Enregistrer l'adresse ?" },
                    lines.into_iter().filter(|line| !line.is_empty()).map(SharedString::from).collect(),
                    "Chiffrée dans le coffre de TitanFox, sur cet ordinateur seulement.",
                    updating,
                )
            },
            Proposal::Card(offer) => {
                let (Offer::Save(value) | Offer::Update(_, value)) = offer;
                let updating = matches!(offer, Offer::Update(..));
                let mut lines = vec![value.title().into(), format!("Expire {}", value.expiry()).into()];
                if !value.holder.is_empty() {
                    lines.push(value.holder.expose().to_owned().into());
                }
                (
                    Icon::CreditCard,
                    if updating { "Mettre à jour la carte ?" } else { "Enregistrer la carte ?" },
                    lines,
                    "Chiffrée dans le coffre de TitanFox, sur cet ordinateur seulement. Le cryptogramme n'est jamais enregistré.",
                    updating,
                )
            },
        };
        let panel = div()
            .w(px(470.))
            .p(sp(16.))
            .flex()
            .flex_col()
            .gap(sp(12.))
            .child(
                div().flex().items_start().gap(sp(12.)).child(icon(glyph, ic(24.), theme.primary)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().title_small().child(title))
                        .child(div().truncate().body_medium().text_color(theme.on_surface_variant).child(site::host_of(&prompt.page))),
                ),
            )
            .child(
                div()
                    .px(sp(12.))
                    .py(sp(8.))
                    .flex()
                    .flex_col()
                    .rounded(shape::SMALL)
                    .bg(theme.surface_container_high)
                    .body_medium()
                    .children(lines.into_iter().map(|line| div().child(line))),
            )
            .children((!updating).then(|| {
                div()
                    .h(sp(40.))
                    .px(sp(12.))
                    .flex()
                    .items_center()
                    .rounded(shape::SMALL)
                    .bg(theme.surface_container_high)
                    .body_medium()
                    .child(prompt.label.clone())
            }))
            .child(div().body_small().text_color(theme.on_surface_variant).child(note))
            .children(prompt.error.clone().map(|error| div().body_small().text_color(theme.error).child(error)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(sp(8.))
                    .child(
                        text_button("form-never", "Jamais pour ce site", theme.primary)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.never_save_form(tab, cx))),
                    )
                    .child(
                        text_button("form-later", "Pas maintenant", theme.primary)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.close_form_prompt(tab, cx))),
                    )
                    .child(
                        filled_button("form-save", if updating { "Mettre à jour" } else { "Enregistrer" }, &theme)
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.accept_form_prompt(tab, cx))),
                    ),
            );
        let panel = self.floating(panel, self.forms.prompt_rect.clone(), window, cx);
        let position =
            self.suggest.bar_bounds.get().map_or(point(sp(120.), sp(92.)), |bar| point(bar.origin.x, bar.origin.y + bar.size.height + sp(4.)));
        Some(
            deferred(anchored().position(position).anchor(Anchor::TopLeft).snap_to_window_with_margin(px(8.)).child(panel))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use titanfox_ipc::FramePlace;

    #[test]
    fn a_frame_keeps_the_list_at_home() {
        let rect = |x, y, width, height| FieldRect { x, y, width, height };
        assert_eq!(place_in_tab(rect(5., 6., 70., 8.), None), Some(rect(5., 6., 70., 8.)));
        let frame = |scale| Some(FormFrame { key: 1, place: Some(FramePlace { x: 100., y: 200., width: 300., height: 50., scale }) });
        assert_eq!(place_in_tab(rect(10., 10., 200., 30.), frame(1.)), Some(rect(110., 210., 200., 30.)));
        assert_eq!(place_in_tab(rect(10., 10., 100., 20.), frame(2.)), Some(rect(120., 220., 200., 30.)));
        // Champ annoncé hors du cadre : la liste ne s'ouvre pas ailleurs dans la page.
        assert_eq!(place_in_tab(rect(-500., -500., 100., 20.), frame(1.)), None);
        assert_eq!(place_in_tab(rect(2000., 10., 100., 20.), frame(1.)), None);
        // Cadre invisible ou introuvable : pas de proposition.
        assert_eq!(place_in_tab(rect(1., 1., 10., 10.), Some(FormFrame { key: 1, place: None })), None);
    }
}

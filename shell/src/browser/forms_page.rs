//! Page `titanfox://autofill` : adresses et cartes bancaires enregistrées
//! (ajouter, modifier, supprimer), et la section des réglages.
//!
//! D'une carte, la page ne garde en mémoire que les 4 derniers chiffres : le
//! numéro entier n'est lu dans le coffre qu'après la confirmation du système,
//! et se cache de nouveau tout seul.

use std::time::Duration;

use gpui::{ClickEvent, Context, Div, Entity, SharedString, Subscription, Window, div, prelude::*, px};
use titanfox_pages::forms::{Address, Card, card, countries};

use super::Browser;
use super::forms_ui::{this_month, titled};
use super::passwords_page::{field, shown_site};
use super::settings_page::{Block, Row};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::passwords::vault::wallet::{Entry, Item};
use crate::passwords::{self, FormSettings, Vault, consent, now_ms};
use crate::settings::EngineKind;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, shape};
use crate::ui::{card as panel, divider, filled_button, icon, icon_button, switch, text_button, tooltip};

/// Un numéro montré se cache tout seul.
const REVEAL_LIFE: Duration = Duration::from_secs(30);

#[derive(Default)]
pub(super) struct PageState {
    inputs: Option<Inputs>,
    addresses: Vec<Line>,
    cards: Vec<Line>,
    never_addresses: Vec<String>,
    never_cards: Vec<String>,
    /// Enregistrements altérés, illisibles.
    damaged: usize,
    /// Le coffre ne s'ouvre pas.
    error: Option<String>,
    /// Dernier message : (erreur ?, texte).
    message: Option<(bool, SharedString)>,
    editor: Option<Editor>,
    /// Carte dont le numéro est montré.
    revealed: Option<(String, passwords::Secret)>,
    reveal_serial: u64,
    confirm_delete: Option<String>,
    /// Le système peut confirmer l'identité (`None` : pas encore demandé).
    verifies: Option<bool>,
}

/// Enregistrement affiché.
#[derive(Clone)]
struct Line {
    id: String,
    title: String,
    detail: String,
    expired: bool,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum What {
    Address,
    Card,
}

struct Editor {
    what: What,
    /// Enregistrement modifié ; `None` : ajout.
    id: Option<String>,
    error: Option<String>,
}

/// Champs de saisie, dans l'ordre d'`ADDRESS_FIELDS` et de `CARD_FIELDS`.
struct Inputs {
    label: Entity<TextInput>,
    address: Vec<Entity<TextInput>>,
    card: Vec<Entity<TextInput>>,
    _subscriptions: Vec<Subscription>,
}

/// Libellé, exemple.
const ADDRESS_FIELDS: [(&str, &str); 11] = [
    ("Prénom", "Prénom"),
    ("Nom", "Nom"),
    ("Société", "Facultatif"),
    ("Adresse", "Numéro et rue"),
    ("Complément", "Bâtiment, étage… (facultatif)"),
    ("Code postal", "Code postal"),
    ("Ville", "Ville"),
    ("Région, province ou État", "Facultatif"),
    ("Pays", "Nom ou code (FR)"),
    ("Téléphone", "Facultatif"),
    ("E-mail", "Facultatif"),
];
const CARD_FIELDS: [(&str, &str); 3] = [("Numéro", "Numéro de la carte"), ("Date d'expiration", "MM/AA"), ("Titulaire", "Nom écrit sur la carte")];

impl Inputs {
    fn new(window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let mut input = |placeholder: &'static str| cx.new(|cx| TextInput::new(placeholder, window, cx));
        let label = input("« Maison », « Bureau »… (facultatif)");
        let address: Vec<_> = ADDRESS_FIELDS.iter().map(|(_, example)| input(example)).collect();
        let card: Vec<_> = CARD_FIELDS.iter().map(|(_, example)| input(example)).collect();
        let mut subscriptions = Vec::new();
        for field in std::iter::once(&label).chain(&address).chain(&card) {
            subscriptions.push(cx.subscribe_in(field, window, |this, _, event, _, cx| match event {
                TextInputEvent::Submit(_) => this.save_form_editor(cx),
                TextInputEvent::Cancel => this.close_form_editor(cx),
                _ => {},
            }));
        }
        Self { label, address, card, _subscriptions: subscriptions }
    }

    fn clear(&self, cx: &mut Context<Browser>) {
        for input in std::iter::once(&self.label).chain(&self.address).chain(&self.card) {
            input.update(cx, |input, cx| input.set_text("", cx));
        }
    }
}

fn address_fields(address: &Address) -> [String; 11] {
    let country = countries::names(&address.country).map_or_else(|| address.country.clone(), |(french, _)| french.to_owned());
    [
        address.given_name.clone(), address.family_name.clone(), address.organization.clone(), address.line1.clone(), address.line2.clone(),
        address.postal_code.clone(), address.city.clone(), address.region.clone(), country, address.phone.clone(), address.email.clone(),
    ]
}

/// Adresse saisie ; l'erreur dit quoi corriger.
fn address_from(fields: [String; 11]) -> anyhow::Result<Address> {
    let [given_name, family_name, organization, line1, line2, postal_code, city, region, country, phone, email] = fields;
    anyhow::ensure!(country.is_empty() || countries::code_of(&country).is_some(), "pays inconnu : écrivez son nom en français, en anglais, ou son code (FR)");
    anyhow::ensure!(!line1.is_empty() || !email.is_empty() || !phone.is_empty(), "indiquez au moins une rue, un téléphone ou un e-mail");
    Ok(Address { given_name, family_name, organization, line1, line2, postal_code, city, region, country, phone, email })
}

impl Browser {
    /// Relit le coffre, si la page est ouverte ou va l'être.
    pub(super) fn refresh_forms_page(&mut self) {
        if !cfg!(any(windows, target_os = "macos")) {
            self.forms.page.error = Some("Le coffre de TitanFox n'existe que sous Windows et macOS.".into());
            return;
        }
        type Read = (Vec<Entry<Address>>, Vec<Entry<Card>>, Vec<String>, Vec<String>, usize);
        let read = || -> anyhow::Result<Read> {
            let Some(vault) = passwords::existing(&self.profile.data_dir)? else { return Ok(Default::default()) };
            Ok((
                vault.entries()?,
                vault.entries()?,
                vault.never_entries::<Address>()?,
                vault.never_entries::<Card>()?,
                vault.damaged_entries::<Address>()? + vault.damaged_entries::<Card>()?,
            ))
        };
        let result = read();
        let page = &mut self.forms.page;
        page.error = None;
        match result {
            Ok((addresses, cards, never_addresses, never_cards, damaged)) => {
                page.addresses = addresses
                    .into_iter()
                    .map(|entry| Line {
                        title: titled(&entry.label, &entry.value.title()),
                        detail: [entry.value.summary(), entry.value.phone, entry.value.email].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "),
                        id: entry.id,
                        expired: false,
                    })
                    .collect();
                page.cards = cards
                    .into_iter()
                    .map(|entry| Line {
                        title: titled(&entry.label, &entry.value.title()),
                        detail: match entry.value.holder.expose() {
                            "" => format!("Expire {}", entry.value.expiry()),
                            holder => format!("Expire {} · {holder}", entry.value.expiry()),
                        },
                        expired: entry.value.expired(this_month()),
                        id: entry.id,
                    })
                    .collect();
                (page.never_addresses, page.never_cards, page.damaged) = (never_addresses, never_cards, damaged);
            },
            Err(error) => {
                page.addresses.clear();
                page.cards.clear();
                page.error = Some(format!("{error:#}"));
            },
        }
    }

    /// La page n'est plus affichée : rien de confidentiel n'y reste.
    pub(super) fn leave_forms_page(&mut self, cx: &mut Context<Self>) {
        let page = &mut self.forms.page;
        page.revealed = None;
        page.confirm_delete = None;
        page.message = None;
        if page.editor.is_some() {
            self.close_form_editor(cx);
        }
    }

    fn form_message(&mut self, error: bool, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.forms.page.message = Some((error, text.into()));
        cx.notify();
    }

    fn form_vault(&mut self, cx: &mut Context<Self>) -> Option<std::sync::Arc<Vault>> {
        match passwords::vault(&self.profile.data_dir) {
            Ok(vault) => Some(vault),
            Err(error) => {
                self.form_message(true, format!("Coffre indisponible : {error:#}."), cx);
                None
            },
        }
    }

    fn toggle_card_number(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.forms.page.revealed.take().is_some_and(|(shown, _)| shown == id) {
            return cx.notify();
        }
        let reason = "Afficher une carte bancaire enregistrée dans TitanFox".to_owned();
        self.with_card_consent(reason, window, cx, move |this, confirmed, _, cx| {
            if !confirmed {
                return this.form_message(true, "Confirmation refusée : le numéro reste caché.", cx);
            }
            let Some(vault) = this.form_vault(cx) else { return };
            let Ok(Some(entry)) = vault.entry::<Card>(&id) else { return };
            this.forms.page.revealed = Some((id, entry.value.number.clone()));
            this.forms.page.reveal_serial += 1;
            let serial = this.forms.page.reveal_serial;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(REVEAL_LIFE).await;
                let _ = this.update(cx, |this, cx| {
                    if this.forms.page.reveal_serial == serial {
                        this.forms.page.revealed = None;
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
        });
    }

    // --- Ajout et modification ------------------------------------------------------

    fn open_form_editor(&mut self, what: What, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (mut label, mut address, mut expiry, mut holder) = (String::new(), <[String; 11]>::default(), String::new(), String::new());
        if let Some(id) = &id {
            let Some(vault) = self.form_vault(cx) else { return };
            match what {
                What::Address => {
                    let Ok(Some(entry)) = vault.entry::<Address>(id) else { return };
                    (label, address) = (entry.label, address_fields(&entry.value));
                },
                // Le numéro n'est pas remis dans le champ : vide, il ne change pas.
                What::Card => {
                    let Ok(Some(entry)) = vault.entry::<Card>(id) else { return };
                    (label, expiry, holder) = (entry.label, entry.value.expiry(), entry.value.holder.expose().to_owned());
                },
            }
        }
        let Some(inputs) = &self.forms.page.inputs else { return };
        inputs.label.update(cx, |input, cx| input.set_text(label, cx));
        for (input, text) in inputs.address.iter().zip(address).chain(inputs.card.iter().zip([String::new(), expiry, holder])) {
            input.update(cx, |input, cx| input.set_text(text, cx));
        }
        let first = if what == What::Address { &inputs.address[0] } else { &inputs.card[0] };
        first.clone().update(cx, |input, cx| input.focus_and_select_all(window, cx));
        let page = &mut self.forms.page;
        (page.revealed, page.message) = (None, None);
        page.editor = Some(Editor { what, id, error: None });
        cx.notify();
    }

    fn close_form_editor(&mut self, cx: &mut Context<Self>) {
        self.forms.page.editor = None;
        if let Some(inputs) = &self.forms.page.inputs {
            inputs.clear(cx);
        }
        cx.notify();
    }

    fn save_form_editor(&mut self, cx: &mut Context<Self>) {
        let (Some(editor), Some(inputs)) = (&self.forms.page.editor, &self.forms.page.inputs) else { return };
        let (what, id) = (editor.what, editor.id.clone());
        let read = |input: &Entity<TextInput>| input.read(cx).text().trim().to_owned();
        let label = read(&inputs.label);
        let address: [String; 11] = std::array::from_fn(|index| read(&inputs.address[index]));
        let [number, expiry, holder]: [String; 3] = std::array::from_fn(|index| read(&inputs.card[index]));
        let number = passwords::Secret::from(number);
        let Some(vault) = self.form_vault(cx) else { return };
        let result = match what {
            What::Address => address_from(address).and_then(|address| vault.save_entry(id.as_deref(), Some(&label), address, now_ms())),
            What::Card => (|| {
                let (month, year) = card::expiry_of(&expiry).ok_or_else(|| anyhow::anyhow!("date d'expiration attendue : MM/AA"))?;
                let number = match &id {
                    Some(id) if number.is_empty() => {
                        vault.entry::<Card>(id)?.ok_or_else(|| anyhow::anyhow!("carte supprimée entre-temps"))?.value.number.clone()
                    },
                    _ => number,
                };
                let card = Card::checked(&holder, number.expose(), month, year).map_err(|error| anyhow::anyhow!(error))?;
                vault.save_entry(id.as_deref(), Some(&label), card, now_ms())
            })(),
        };
        match result {
            Ok(()) => {
                self.close_form_editor(cx);
                let text = match (what, id.is_some()) {
                    (What::Address, false) => "Adresse ajoutée.",
                    (What::Address, true) => "Adresse modifiée.",
                    (What::Card, false) => "Carte ajoutée.",
                    (What::Card, true) => "Carte modifiée.",
                };
                self.form_message(false, text, cx);
                self.forms_changed(cx);
            },
            Err(error) => {
                if let Some(editor) = &mut self.forms.page.editor {
                    editor.error = Some(format!("Non enregistré : {error:#}."));
                }
                cx.notify();
            },
        }
    }

    fn delete_form_entry(&mut self, what: What, id: &str, cx: &mut Context<Self>) {
        self.forms.page.confirm_delete = None;
        let Some(vault) = self.form_vault(cx) else { return };
        let (removed, text) = match what {
            What::Address => (vault.remove_entry::<Address>(id), "Adresse supprimée."),
            What::Card => (vault.remove_entry::<Card>(id), "Carte supprimée."),
        };
        match removed {
            Ok(()) => self.form_message(false, text, cx),
            Err(error) => self.form_message(true, format!("Non supprimé : {error:#}."), cx),
        }
        self.forms_changed(cx);
    }

    // --- Dessin ---------------------------------------------------------------------------

    pub(super) fn render_forms_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if self.forms.page.inputs.is_none() {
            self.forms.page.inputs = Some(Inputs::new(window, cx));
            cx.spawn(async move |this, cx| {
                let verifies = cx.background_spawn(async { consent::is_available() }).await;
                let _ = this.update(cx, |this, cx| {
                    this.forms.page.verifies = Some(verifies);
                    cx.notify();
                });
            })
            .detach();
        }
        let theme = Theme::get(cx);
        let header = div()
            .w_full()
            .pt(px(28.))
            .pb(px(12.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(div().headline_small().text_color(theme.on_surface).child("Adresses et cartes"))
            .child(text_button("forms-passwords", "Mots de passe", theme.primary).on_click(cx.listener(
                |this, _: &ClickEvent, window, cx| this.show_page(InternalPage::Passwords, window, cx),
            )));

        let page = &self.forms.page;
        let mut body = div().w_full().flex().flex_col().gap(px(12.)).pb(px(32.));
        if let Some((error, text)) = &page.message {
            let (background, content) =
                if *error { (theme.error_container, theme.on_error_container) } else { (theme.secondary_container, theme.on_secondary_container) };
            body = body.child(
                div().w_full().px(px(16.)).py(px(10.)).rounded(shape::MEDIUM).bg(background).text_color(content).body_medium().child(text.clone()),
            );
        }
        if let Some(error) = page.error.clone() {
            body = body.child(
                panel(&theme)
                    .p(px(16.))
                    .gap(px(12.))
                    .child(div().title_medium().text_color(theme.error).child("Le coffre ne s'ouvre pas"))
                    .child(div().body_medium().text_color(theme.on_surface).child(error))
                    .child(div().body_medium().text_color(theme.on_surface_variant).child(
                        "Adresses et cartes sont dans le même coffre que les mots de passe : la page « Mots de passe » permet d'en repartir d'un vide.",
                    )),
            );
        } else {
            if page.damaged > 0 {
                body = body.child(div().body_medium().text_color(theme.error).child(if page.damaged == 1 {
                    "Un enregistrement altéré du coffre est illisible.".to_owned()
                } else {
                    format!("{} enregistrements altérés du coffre sont illisibles.", page.damaged)
                }));
            }
            body = body
                .child(self.render_form_section(What::Address, &theme, cx))
                .child(self.render_form_section(What::Card, &theme, cx))
                .children(self.render_never_forms(&theme, cx))
                .child(div().body_small().text_color(theme.on_surface_variant).child(
                    "Chiffrées sur cet ordinateur, avec la même clé que les mots de passe. Pas encore synchronisées : vos autres appareils ne les \
                     reçoivent pas, même si la synchronisation est active.",
                ));
        }
        div().size_full().flex().justify_center().px(px(24.)).child(
            div()
                .w_full()
                .max_w(px(860.))
                .h_full()
                .flex()
                .flex_col()
                .child(header)
                .child(div().id("forms-scroll").flex_1().min_h_0().overflow_y_scroll().child(body)),
        )
    }

    fn form_switch(&self, id: &'static str, what: What, theme: &Theme, cx: &mut Context<Self>) -> gpui::Stateful<Div> {
        let FormSettings { addresses, cards } = self.settings.settings.forms;
        switch(id, if what == What::Address { addresses } else { cards }, theme).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            this.update_settings(cx, |s| match what {
                What::Address => s.forms.addresses = !s.forms.addresses,
                What::Card => s.forms.cards = !s.forms.cards,
            });
            this.send_form_settings();
        }))
    }

    /// Une section : son interrupteur, sa liste, son bouton « Ajouter ».
    fn render_form_section(&self, what: What, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let page = &self.forms.page;
        let (title, note, lines, glyph, empty) = match what {
            What::Address => (
                "Adresses",
                "Proposées au clic dans les formulaires de livraison, de facturation et de contact.",
                &page.addresses,
                Icon::LocationOn,
                "Aucune adresse : TitanFox proposera d'enregistrer celles que vous envoyez.",
            ),
            What::Card => (
                "Cartes bancaires",
                "Proposées au clic, sur les sites en https seulement. Le cryptogramme n'est jamais enregistré : vous le tapez à chaque achat.",
                &page.cards,
                Icon::CreditCard,
                "Aucune carte : TitanFox proposera d'enregistrer celles que vous utilisez.",
            ),
        };
        let (switch_id, add_id) = if what == What::Address { ("forms-addresses", "forms-add-address") } else { ("forms-cards", "forms-add-card") };
        let mut section = panel(theme).p(px(16.)).gap(px(8.)).child(
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().title_medium().text_color(theme.on_surface).child(title))
                        .child(div().body_small().text_color(theme.on_surface_variant).child(note)),
                )
                .child(self.form_switch(switch_id, what, theme, cx)),
        );
        // Dit clairement quand personne ne vérifie qui est devant l'écran.
        if what == What::Card && !lines.is_empty() && page.verifies == Some(false) {
            section = section.child(div().body_small().text_color(theme.on_surface_variant).child(if cfg!(windows) {
                "Windows Hello n'est pas configuré sur cet ordinateur : remplir une carte ou en montrer le numéro se fait sans confirmation. Pour en \
                 avoir une : Paramètres de Windows › Comptes › Options de connexion."
            } else {
                "Cet ordinateur ne propose pas de confirmation : remplir une carte ou en montrer le numéro se fait sans vérifier que c'est vous."
            }));
        }
        let editing = |id: Option<&str>| page.editor.as_ref().is_some_and(|editor| editor.what == what && editor.id.as_deref() == id);
        if lines.is_empty() && !editing(None) {
            section = section.child(div().py(px(8.)).body_medium().text_color(theme.on_surface_variant).child(empty));
        }
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                section = section.child(divider(theme));
            }
            section = section.child(if editing(Some(&line.id)) {
                self.render_form_editor(theme, cx)
            } else {
                self.render_form_line(what, glyph, index, line, theme, cx)
            });
        }
        if editing(None) {
            return section.child(self.render_form_editor(theme, cx));
        }
        section.child(div().flex().child(
            filled_button(add_id, if what == What::Address { "Ajouter une adresse" } else { "Ajouter une carte" }, theme)
                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.open_form_editor(what, None, window, cx))),
        ))
    }

    fn render_form_line(&self, what: What, glyph: Icon, index: usize, line: &Line, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let page = &self.forms.page;
        // Des identifiants distincts : les deux listes sont dans la même page.
        let slot = index * 2 + usize::from(what == What::Card);
        let number = page.revealed.as_ref().filter(|(id, _)| *id == line.id).map(|(_, number)| grouped(number.expose()));
        let shown = number.is_some();
        let row = div()
            .w_full()
            .py(px(6.))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(icon(glyph, px(20.), theme.on_surface_variant))
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.))
                    .child(div().truncate().body_large().text_color(theme.on_surface).child(line.title.clone()))
                    .child(div().body_medium().text_color(theme.on_surface_variant).child(line.detail.clone())),
            )
            .children(line.expired.then(|| {
                div().px(px(8.)).py(px(2.)).rounded_full().bg(theme.error_container).text_color(theme.on_error_container).label_small().child("Expirée")
            }))
            .children(number.map(|number| div().code().text_color(theme.on_surface).child(number)));
        let (show_id, edit_id, delete_id) = (line.id.clone(), line.id.clone(), line.id.clone());
        if page.confirm_delete.as_ref() == Some(&line.id) {
            return row
                .child(text_button(("form-keep", slot), "Garder", theme.primary).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.forms.page.confirm_delete = None;
                    cx.notify();
                })))
                .child(
                    text_button(("form-delete-sure", slot), "Supprimer", theme.error)
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.delete_form_entry(what, &delete_id, cx))),
                );
        }
        row.child(
            div()
                .flex()
                .flex_none()
                .children((what == What::Card).then(|| {
                    icon_button(("form-show", slot), if shown { Icon::VisibilityOff } else { Icon::Visibility }, theme)
                        .tooltip(tooltip(if shown { "Masquer le numéro" } else { "Afficher le numéro" }))
                        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| this.toggle_card_number(show_id.clone(), window, cx)))
                }))
                .child(icon_button(("form-edit", slot), Icon::Edit, theme).tooltip(tooltip("Modifier")).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| this.open_form_editor(what, Some(edit_id.clone()), window, cx),
                )))
                .child(icon_button(("form-delete", slot), Icon::Delete, theme).tooltip(tooltip("Supprimer")).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        this.forms.page.confirm_delete = Some(delete_id.clone());
                        cx.notify();
                    },
                ))),
        )
    }

    fn render_form_editor(&self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let page = &self.forms.page;
        let (Some(editor), Some(inputs)) = (&page.editor, &page.inputs) else { return div() };
        let adding = editor.id.is_none();
        let title = match (editor.what, adding) {
            (What::Address, true) => "Nouvelle adresse",
            (What::Address, false) => "Modifier l'adresse",
            (What::Card, true) => "Nouvelle carte",
            (What::Card, false) => "Modifier la carte",
        };
        let row = |fields: Vec<Div>| div().flex().flex_wrap().gap(px(12.)).children(fields.into_iter().map(|field| field.flex_1().min_w(px(180.))));
        let mut form = div()
            .w_full()
            .p(px(16.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .rounded(shape::MEDIUM)
            .bg(theme.surface_container)
            .child(div().title_medium().text_color(theme.on_surface).child(title));
        form = match editor.what {
            What::Address => {
                let of = |index: usize| field(theme, Some(ADDRESS_FIELDS[index].0), &inputs.address[index]);
                form.child(row(vec![of(0), of(1)]))
                    .child(row(vec![of(3), of(4)]))
                    .child(row(vec![of(5), of(6)]))
                    .child(row(vec![of(7), of(8)]))
                    .child(row(vec![of(9), of(10)]))
                    .child(row(vec![of(2), field(theme, Some("Surnom"), &inputs.label)]))
            },
            What::Card => {
                let number = if adding { CARD_FIELDS[0].0 } else { "Nouveau numéro (vide : inchangé)" };
                form.child(row(vec![field(theme, Some(number), &inputs.card[0]), field(theme, Some(CARD_FIELDS[1].0), &inputs.card[1])]))
                    .child(row(vec![field(theme, Some(CARD_FIELDS[2].0), &inputs.card[2]), field(theme, Some("Surnom"), &inputs.label)]))
            },
        };
        if let Some(error) = &editor.error {
            form = form.child(div().body_small().text_color(theme.error).child(error.clone()));
        }
        form.child(
            div()
                .flex()
                .justify_end()
                .gap(px(8.))
                .child(
                    text_button("form-editor-cancel", "Annuler", theme.primary)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.close_form_editor(cx))),
                )
                .child(
                    filled_button("form-editor-save", "Enregistrer", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save_form_editor(cx))),
                ),
        )
    }

    fn render_never_forms(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<Div> {
        let page = &self.forms.page;
        let sites: Vec<(What, &String)> =
            page.never_addresses.iter().map(|site| (What::Address, site)).chain(page.never_cards.iter().map(|site| (What::Card, site))).collect();
        if sites.is_empty() {
            return None;
        }
        let mut section = panel(theme).p(px(16.)).gap(px(4.)).child(div().title_medium().text_color(theme.on_surface).child("Jamais enregistrées"));
        for (index, (what, origin)) in sites.into_iter().enumerate() {
            let target = origin.clone();
            let kind = if what == What::Address { "adresses" } else { "cartes" };
            section = section.child(
                div()
                    .flex()
                    .items_center()
                    .child(div().flex_1().min_w_0().truncate().body_medium().text_color(theme.on_surface).child(format!("{} : {kind}", shown_site(origin))))
                    .child(icon_button(("form-never-remove", index), Icon::Close, theme).tooltip(tooltip("Proposer de nouveau")).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            fn again<T: Item>(vault: &Vault, origin: &str) -> anyhow::Result<()> {
                                vault.set_never_entry::<T>(origin, false)
                            }
                            if let Some(vault) = this.form_vault(cx)
                                && let Err(error) = if what == What::Address { again::<Address>(&vault, &target) } else { again::<Card>(&vault, &target) }
                            {
                                this.form_message(true, format!("{error:#}."), cx);
                            }
                            this.forms_changed(cx);
                        },
                    ))),
            );
        }
        Some(section)
    }

    // --- Réglages ---------------------------------------------------------------------------

    pub(super) fn forms_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let aside = match self.password_extension() {
            Some(name) if !self.settings.settings.passwords.beside_extension => Some(format!(
                "En retrait : l'extension « {name} » s'en charge (voir « Rester actif avec une extension de mots de passe », plus haut)."
            )),
            _ if self.settings.settings.engine == EngineKind::Servo => Some("Servo ne sait pas encore remplir les formulaires.".to_owned()),
            _ => None,
        };
        let describe = |text: &str| aside.clone().unwrap_or_else(|| text.to_owned());
        let rows = vec![
            Row::new("Adresses", describe("Propose vos adresses dans les formulaires, au clic, et de garder celles que vous envoyez."))
                .keywords("adresse livraison facturation formulaire remplir remplissage automatique autofill telephone")
                .control(self.form_switch("settings-addresses", What::Address, theme, cx)),
            Row::new(
                "Cartes bancaires",
                describe("Au clic, en https seulement, après confirmation par le système. Le cryptogramme n'est jamais enregistré."),
            )
            .keywords("carte bancaire paiement credit remplir remplissage automatique autofill visa mastercard")
            .control(self.form_switch("settings-cards", What::Card, theme, cx)),
            Row::new("Adresses et cartes enregistrées", "Ajouter, modifier, supprimer. Pas encore synchronisées entre vos appareils.")
                .keywords("adresse carte bancaire gerer")
                .control(text_button("forms-open", "Ouvrir", theme.primary).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| this.show_page(InternalPage::Autofill, window, cx),
                ))),
        ];
        Block { id: "forms", title: "Adresses et cartes", rows, advanced: Vec::new() }
    }
}

/// Numéro écrit par groupes, comme sur la carte.
fn grouped(number: &str) -> String {
    let sizes: &[usize] = if number.len() == 15 { &[4, 6, 5] } else { &[4, 4, 4, 4, 4] };
    let mut rest = number;
    let mut groups = Vec::new();
    for &size in sizes {
        let (group, next) = rest.split_at(size.min(rest.len()));
        if !group.is_empty() {
            groups.push(group);
        }
        rest = next;
    }
    groups.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_grouped_as_on_the_card() {
        assert_eq!(grouped("4242424242424242"), "4242 4242 4242 4242");
        assert_eq!(grouped("378282246310005"), "3782 822463 10005");
        assert_eq!(grouped("6205500000000000004"), "6205 5000 0000 0000 004");
    }

    #[test]
    fn typed_addresses_say_what_is_wrong() {
        let mut fields = <[String; 11]>::default();
        assert!(address_from(fields.clone()).is_err());
        fields[3] = "12 rue des Lilas".into();
        fields[8] = "Belgique".into();
        let address = address_from(fields.clone()).unwrap().cleaned().unwrap();
        assert_eq!(address.country, "BE");
        assert_eq!(address_fields(&address)[8], "Belgique");
        fields[8] = "Atlantide".into();
        assert!(address_from(fields).unwrap_err().to_string().contains("pays inconnu"));
    }
}

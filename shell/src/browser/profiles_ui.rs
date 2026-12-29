//! Profils dans l'interface : pastille de la barre d'outils, menu ⋮ › Profils
//! et bloc des réglages (voir `profiles`).

use gpui::{AnyElement, Anchor, ClickEvent, Context, Entity, SharedString, Subscription, Window, div, point, prelude::*, px, rgb};

use super::Browser;
use super::overlay::{MenuEntry, MenuItem, OverlayKind, Submenu};
use super::settings_page::{Block, PROFILES_CATEGORY, Row};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::profiles::{self, COLORS, Entry};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{filled_button, icon, text_button};

pub(super) struct ProfilesUi {
    /// Lue au lancement et après chaque changement fait ici.
    list: Vec<Entry>,
    name: Entity<TextInput>,
    /// Profil dont le nom se modifie.
    renaming: Option<String>,
    /// Profil dont l'effacement attend une confirmation.
    removing: Option<String>,
    _subscription: Subscription,
}

impl ProfilesUi {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let name = cx.new(|cx| TextInput::new("Nom du profil", window, cx));
        let _subscription = cx.subscribe_in(&name, window, |this, _, event, window, cx| {
            if let TextInputEvent::Submit(_) = event {
                this.submit_profile_name(window, cx);
            }
        });
        Self { list: profiles::all(), name, renaming: None, removing: None, _subscription }
    }
}

/// Pastille ronde : couleur et initiale du profil.
fn badge(entry: &Entry, size: gpui::Pixels) -> gpui::Div {
    div()
        .flex_none()
        .size(size)
        .rounded_full()
        .bg(rgb(entry.color))
        .text_color(gpui::white())
        .flex()
        .items_center()
        .justify_center()
        .label_large()
        .child(SharedString::from(entry.initial()))
}

impl Browser {
    fn current_profile(&self) -> Option<&Entry> {
        self.profiles_ui.list.iter().find(|entry| entry.id == profiles::current_id())
    }

    /// Nom du profil pour le titre des fenêtres ; `None` : le principal.
    pub(super) fn profile_title(&self) -> Option<String> {
        self.current_profile().filter(|entry| !entry.is_main()).map(|entry| entry.name.clone())
    }

    /// Pastille de la barre d'outils, dès qu'il y a deux profils.
    pub(super) fn render_profile_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.profiles_ui.list.len() < 2 || self.is_app() || self.is_private() {
            return None;
        }
        let entry = self.current_profile()?;
        Some(
            div()
                .id("profile")
                .occlude()
                .flex_none()
                .size(sp(40.))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.opacity(0.85))
                .child(badge(entry, ic(26.)))
                .tooltip(crate::ui::tooltip(format!("Profil : {}", entry.name)))
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    let position = event.position();
                    this.toggle_overlay(
                        OverlayKind::AppMenu(Some(Submenu::Profiles)),
                        point(position.x + sp(18.), position.y + sp(20.)),
                        Anchor::TopRight,
                        cx,
                    );
                }))
                .into_any_element(),
        )
    }

    pub(super) fn profiles_submenu(&self) -> Vec<MenuEntry> {
        let mut entries: Vec<MenuEntry> = self
            .profiles_ui
            .list
            .iter()
            .map(|entry| {
                let id = entry.id.clone();
                let current = entry.id == profiles::current_id();
                MenuItem::new(entry.name.clone(), move |this, _, cx| {
                    if !current {
                        this.open_profile(&id, cx);
                    }
                })
                .checked(current)
                .into()
            })
            .collect();
        entries.push(MenuEntry::Separator);
        entries.push(MenuItem::new("Gérer les profils…", |this, window, cx| this.show_profiles(window, cx)).icon(Icon::AccountCircle).into());
        entries
    }

    pub(super) fn show_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_category = PROFILES_CATEGORY;
        self.show_page(InternalPage::Settings, window, cx);
    }

    fn open_profile(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Err(error) = profiles::open(id) {
            self.notice = Some(format!("Ce profil ne s'ouvre pas : {error}"));
            cx.notify();
        }
    }

    /// Le nom écrit vaut pour le profil modifié, ou pour un nouveau.
    fn submit_profile_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.profiles_ui.name.read(cx).text().trim().to_owned();
        if name.is_empty() {
            return;
        }
        let done = match self.profiles_ui.renaming.take() {
            Some(id) => profiles::change(&id, Some(&name), None),
            None => profiles::create(&name).and_then(|entry| profiles::open(&entry.id)),
        };
        self.profiles_ui.name.update(cx, |input, cx| input.set_text(String::new(), cx));
        self.after_profile_change(done, cx);
        self.update_window_title(window);
    }

    fn after_profile_change(&mut self, done: std::io::Result<()>, cx: &mut Context<Self>) {
        self.profiles_ui.list = profiles::all();
        if let Err(error) = done {
            self.notice = Some(format!("Profils : {error}."));
        }
        cx.notify();
    }

    pub(super) fn profiles_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let mut rows = vec![Row::new(
            "Des profils séparés",
            "Travail, personnel… Chaque profil a ses onglets, ses marque-pages, ses mots de passe, ses connexions, ses \
             extensions et ses réglages, dans ses propres fenêtres. Rien ne passe de l'un à l'autre.",
        )
        .keywords("profil compte utilisateur travail perso personnel session")];
        for (index, entry) in self.profiles_ui.list.clone().into_iter().enumerate() {
            rows.push(self.profile_row(index, entry, theme, cx));
        }
        let renaming = self.profiles_ui.renaming.is_some();
        let field = div()
            .h(px(40.))
            .flex_1()
            .px(px(14.))
            .flex()
            .items_center()
            .rounded(shape::SMALL)
            .bg(theme.surface_container_high)
            .text_color(theme.on_surface)
            .child(self.profiles_ui.name.clone());
        let mut form = div().w_full().flex().items_center().gap(px(10.)).child(field).child(
            filled_button("profile-submit", if renaming { "Renommer" } else { "Créer et ouvrir" }, theme)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.submit_profile_name(window, cx))),
        );
        if renaming {
            form = form.child(text_button("profile-cancel", "Annuler", theme.primary).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.profiles_ui.renaming = None;
                this.profiles_ui.name.update(cx, |input, cx| input.set_text(String::new(), cx));
                cx.notify();
            })));
        }
        rows.push(
            Row::new(
                if renaming { "Nouveau nom" } else { "Nouveau profil" },
                if renaming { "" } else { "Il s'ouvre dans sa propre fenêtre, vide, avec les réglages d'origine." },
            )
            .keywords("creer ajouter profil")
            .wide(form),
        );
        Block { id: "profiles", title: "Profils", rows, advanced: vec![] }
    }

    fn profile_row(&self, index: usize, entry: Entry, theme: &Theme, cx: &mut Context<Self>) -> Row {
        let current = entry.id == profiles::current_id();
        let removing = self.profiles_ui.removing.as_ref() == Some(&entry.id);
        let mut colors = div().flex().items_center().gap(px(6.));
        for (rank, color) in COLORS.iter().copied().enumerate() {
            let id = entry.id.clone();
            colors = colors.child(
                div()
                    .id(("profile-color", index * COLORS.len() + rank))
                    .size(px(22.))
                    .rounded_full()
                    .cursor_pointer()
                    .bg(rgb(color))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(entry.color == color, |s| s.child(icon(Icon::Check, px(14.), gpui::white())))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        let done = profiles::change(&id, None, Some(color));
                        this.after_profile_change(done, cx);
                    })),
            );
        }
        let mut actions = div().flex().flex_none().items_center().gap(px(4.));
        if !current {
            let id = entry.id.clone();
            actions = actions.child(
                text_button(("profile-open", index), "Ouvrir", theme.primary)
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.open_profile(&id, cx))),
            );
        }
        let (id, name) = (entry.id.clone(), entry.name.clone());
        actions = actions.child(text_button(("profile-rename", index), "Renommer", theme.primary).on_click(cx.listener(
            move |this, _: &ClickEvent, window, cx| {
                this.profiles_ui.renaming = Some(id.clone());
                let name = name.clone();
                this.profiles_ui.name.update(cx, |input, cx| input.set_text(name, cx));
                window.focus(&gpui::Focusable::focus_handle(this.profiles_ui.name.read(cx), cx), cx);
                cx.notify();
            },
        )));
        if !current && !entry.is_main() {
            let id = entry.id.clone();
            let label = if removing { "Effacer pour toujours" } else { "Effacer…" };
            actions = actions.child(text_button(("profile-remove", index), label, theme.error).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    if this.profiles_ui.removing.as_ref() != Some(&id) {
                        this.profiles_ui.removing = Some(id.clone());
                        cx.notify();
                        return;
                    }
                    this.profiles_ui.removing = None;
                    let done = profiles::remove(&id);
                    #[cfg(target_os = "macos")]
                    if done.is_ok() {
                        crate::webkit::remove_profile_store(&id);
                    }
                    this.after_profile_change(done, cx);
                },
            )));
        }
        let description = match (current, entry.is_main(), removing) {
            (_, _, true) => "Tout sera effacé : marque-pages, historique, mots de passe, connexions, téléchargements en cours.",
            (true, _, _) => "Celui de cette fenêtre.",
            (_, true, _) => "Celui qui s'ouvre au lancement de TitanFox.",
            _ => "",
        };
        Row::new(entry.name.clone(), description).keywords("profil").wide(
            div()
                .w_full()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(14.))
                .child(badge(&entry, px(32.)))
                .child(colors)
                .child(div().flex_1())
                .child(actions),
        )
    }
}

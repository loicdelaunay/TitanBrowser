//! Addons de TitanFox côté navigateur (voir `titanfox-addons` et le dossier
//! `addons/`) : chargement, envoi aux moteurs, réponses aux pages, réglages
//! imposés, menus et réglages.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use gpui::{ClickEvent, Context, Div, Window, div, prelude::*, px};
use serde_json::Value;
use titanfox_addons::{Action, Addon, Context as AddonContext, Registry, SettingKind, Storage};
use titanfox_ipc::{SiteDarkMode, SiteDarkRule, ShellMsg, TabId};

use super::overlay::{MenuEntry, MenuItem};
use super::settings_page::{Block, Row};
use super::{Browser, Mode};
use crate::assets::Icon;
use crate::settings::Settings;
use crate::theme::{Theme, Typography, shape};
use crate::ui::{chip, filled_button, icon, icon_button, switch, text_button};

/// Réglages du navigateur qu'un addon peut imposer : l'apparence et le
/// confort, jamais la sécurité, la recherche ni les mises à jour.
const OVERRIDABLE: &[&str] = &[
    "theme_mode",
    "color",
    "style",
    "contrast",
    "tab_layout",
    "rail_collapsed",
    "density",
    "bookmarks_bar",
    "bookmarks_bar_labels",
    "address_bar_width",
    "tab_theme_color",
    "tab_hover",
    "tab_hover_preview",
    "tab_hover_resources",
    "tab_close_on_hover",
    "side_panel_visibility",
    "side_panel_placement",
    "search_suggestions",
    "inline_autocomplete",
    "default_zoom",
    "home",
    "dark_mode",
];

/// Réponses aux demandes des addons : leur résultat n'attend personne.
const ADDON_REQUEST: u64 = u64::MAX;

#[derive(Default)]
pub(super) struct AddonsState {
    list: Vec<Addon>,
    /// Dossiers illisibles et la raison.
    errors: Vec<(String, String)>,
    registry: Option<Arc<Registry>>,
    /// Réglages dépliés dans la page des réglages.
    expanded: Option<String>,
    message: Option<(bool, String)>,
}

/// Données des addons, communes à toutes les fenêtres.
fn storage(data_dir: &Path) -> Arc<Storage> {
    static STORAGE: OnceLock<Arc<Storage>> = OnceLock::new();
    STORAGE.get_or_init(|| Arc::new(Storage::new(data_dir))).clone()
}

/// `base` avec les réglages imposés `overrides` ; une valeur qui ne convient
/// pas est ignorée.
fn overlay(base: &Settings, overrides: &serde_json::Map<String, Value>) -> Option<Settings> {
    let mut current = base.clone();
    let mut changed = false;
    for (key, value) in overrides.iter().filter(|(key, _)| OVERRIDABLE.contains(&key.as_str())) {
        let Ok(mut all) = serde_json::to_value(&current) else { continue };
        match (&mut all[key.as_str()], value) {
            // Un groupe de réglages : seules les clés données changent.
            (Value::Object(group), Value::Object(new)) => group.extend(new.clone()),
            (slot, new) => *slot = new.clone(),
        }
        match serde_json::from_value::<Settings>(all) {
            Ok(settings) => {
                current = settings;
                changed = true;
            },
            Err(error) => log::warn!("réglage {key} demandé par un addon : {error}"),
        }
    }
    changed.then_some(current)
}

impl Browser {
    /// Relit les addons du disque et les applique (au démarrage, après une
    /// installation, ou sur demande).
    pub(super) fn load_addons(&mut self) {
        let (list, errors) = titanfox_addons::load(&self.profile.data_dir);
        for (folder, error) in &errors {
            log::warn!("addon {folder} : {error}");
        }
        self.addons.list = list;
        self.addons.errors = errors;
        self.rebuild_addons();
    }

    /// Recalcule ce que font les addons, d'après les choix de l'utilisateur.
    fn rebuild_addons(&mut self) {
        let context = AddonContext {
            platform: std::env::consts::OS.into(),
            app: matches!(self.mode, Mode::App(_)),
            private: self.is_private(),
        };
        let registry = Registry::new(&self.addons.list, &self.settings.settings.addons, context, self.addons.registry.as_deref());
        self.addons.registry = Some(Arc::new(registry));
        self.refresh_effective_settings();
    }

    /// Réglages de l'utilisateur, avec ceux que les addons imposent.
    pub(super) fn refresh_effective_settings(&mut self) {
        let overrides = self.addons.registry.as_ref().map(|registry| registry.browser_overrides()).unwrap_or_default();
        self.effective_settings = if overrides.is_empty() { None } else { overlay(&self.settings.settings, &overrides) };
    }

    /// Les choix ou la liste des addons ont changé : tout suit, sans recharger les pages.
    pub(super) fn apply_addons(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let filters = self.addon_filters();
        self.rebuild_addons();
        self.send_addons();
        if filters != self.addon_filters() {
            self.send_adblock_settings();
        }
        self.send_dark_mode_settings();
        self.apply_theme(window, cx);
        cx.notify();
    }

    pub(super) fn send_addons(&self) {
        let Some(registry) = &self.addons.registry else { return };
        self.send(ShellMsg::SetAddons { scripts: registry.scripts(), live: registry.live_script() });
    }

    /// Règles de blocage des addons actifs.
    pub(super) fn addon_filters(&self) -> Vec<String> {
        self.addons.registry.as_ref().map(|registry| registry.filters()).unwrap_or_default()
    }

    pub(super) fn addon_keeps_awake(&self, url: &str) -> bool {
        self.addons.registry.as_ref().is_some_and(|registry| registry.keeps_awake(url))
    }

    /// Choix des addons pour le mode sombre ; ceux de l'utilisateur passent avant.
    pub(super) fn add_addon_dark_rules(&self, sites: &mut std::collections::BTreeMap<String, SiteDarkRule>) {
        let Some(registry) = &self.addons.registry else { return };
        for (host, dark) in registry.dark_mode_sites() {
            let state = if dark { SiteDarkMode::ForceOn } else { SiteDarkMode::ForceOff };
            sites.entry(host).or_insert_with(|| SiteDarkRule { state, ..SiteDarkRule::default() });
        }
    }

    fn run_in_page(&self, id: TabId, script: String) {
        self.send(ShellMsg::EvalJs { id, request: ADDON_REQUEST, script });
    }

    /// Message d'un addon depuis la page de l'onglet `id`.
    pub(super) fn on_addon_message(&mut self, id: TabId, body: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(index), Some(registry)) = (self.index_of(id), self.addons.registry.clone()) else { return };
        let url = self.tabs[index].url.clone();
        match registry.handle(&url, body, &storage(&self.profile.data_dir)) {
            Action::Reply(script) => self.run_in_page(id, script),
            Action::Fetch(request) => {
                cx.spawn(async move |this, cx| {
                    let script = cx.background_executor().spawn(async move { request.run() }).await;
                    let _ = this.update(cx, |this, _| this.run_in_page(id, script));
                })
                .detach();
            },
            Action::SaveSetting { addon, key, value } => self.set_addon_setting(addon, key, value, window, cx),
            Action::OpenTab(url) => self.open_url_in_new_tab(url, window, cx),
            Action::Toast(text) => {
                self.notice = Some(text);
                cx.notify();
            },
            Action::Ignore => {},
        }
    }

    fn set_addon_setting(&mut self, addon: String, key: String, value: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| {
            s.addons.entry(addon).or_default().settings.insert(key, value);
        });
        self.apply_addons(window, cx);
    }

    /// Entrées de menu des addons actifs sur la page affichée.
    pub(super) fn addon_menu(&self) -> Vec<MenuEntry> {
        let (Some(registry), Some(tab)) = (&self.addons.registry, self.tabs.get(self.active)) else { return Vec::new() };
        let id = tab.id;
        registry
            .commands(&tab.url)
            .into_iter()
            .map(|(addon, command, title, shortcut)| {
                let mut item = MenuItem::new(title, move |this: &mut Self, window, cx| {
                    if let Some(script) = this.addons.registry.as_ref().and_then(|registry| registry.command_script(&addon, &command)) {
                        this.run_in_page(id, script);
                        this.focus_content(window, cx);
                    }
                })
                .icon(Icon::Extension);
                if let Some(shortcut) = shortcut {
                    item = item.shortcut(shortcut.replace("Shift", "Maj"));
                }
                item.into()
            })
            .collect()
    }

    // --- Réglages › Addons -------------------------------------------------

    /// Choisit un addon à installer : son archive .zip, ou son dossier.
    fn pick_addon(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        let receiver =
            cx.prompt_for_paths(gpui::PathPromptOptions { files: !folder, directories: folder, multiple: false, prompt: None });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = receiver.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update_in(cx, |this, window, cx| this.install_addon(&path, window, cx));
        })
        .detach();
    }

    fn install_addon(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        match titanfox_addons::install(&self.profile.data_dir, path) {
            Ok(addon) => {
                let manifest = &addon.manifest;
                let text = format!("« {} » {} installé. Rechargez ses sites pour le voir.", manifest.name, manifest.version);
                self.addons.message = Some((true, text));
                self.addons_changed(window, cx);
            },
            Err(error) => {
                self.addons.message = Some((false, format!("Addon refusé : {error:#}")));
                cx.notify();
            },
        }
    }

    /// Les fichiers des addons ont changé : toutes les fenêtres les relisent.
    fn addons_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_addons();
        self.apply_addons(window, cx);
        for other in cx.windows().into_iter().filter_map(|w| w.downcast::<Browser>()) {
            let _ = other.update(cx, |browser, window, cx| {
                browser.load_addons();
                browser.apply_addons(window, cx);
            });
        }
    }

    pub(super) fn addons_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let mut list = div().w_full().flex().flex_col().gap(px(8.));
        if let Some((good, text)) = &self.addons.message {
            let color = if *good { theme.primary } else { theme.error };
            list = list.child(div().body_medium().text_color(color).child(text.clone()));
        }
        for (folder, error) in &self.addons.errors {
            list = list.child(div().body_small().text_color(theme.error).child(format!("Dossier « {folder} » ignoré : {error}")));
        }
        for index in 0..self.addons.list.len() {
            list = list.child(self.render_addon(index, theme, cx));
        }
        let dir: PathBuf = titanfox_addons::user_dir(&self.profile.data_dir);
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(filled_button("addon-install", "Installer un .zip…", theme).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.pick_addon(false, window, cx))))
            .child(text_button("addon-install-folder", "Installer un dossier…", theme.primary).on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.pick_addon(true, window, cx))))
            .child(text_button("addon-open-folder", "Ouvrir le dossier des addons", theme.primary).on_click(move |_, _, _| {
                let _ = std::fs::create_dir_all(&dir);
                crate::platform::open_folder(&dir);
            }))
            .child(text_button("addon-reload", "Relire les addons", theme.primary).on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                this.addons.message = None;
                this.addons_changed(window, cx);
            })));
        Block {
            id: "addons",
            title: "Addons",
            rows: vec![
                Row::new(
                    "Addons de TitanFox",
                    "Ils modifient les sites et le navigateur, dans les onglets comme dans les applications web. Les mêmes \
                     fichiers marchent sur Windows, macOS et Android.",
                )
                .keywords("addon module extension script style site personnaliser youtube music paroles")
                .wide(list),
                Row::new(
                    "Ajouter un addon",
                    "Un addon peut lire et modifier les pages qu'il vise : n'installez que ceux de confiance. Pour en écrire \
                     un : addons/README.md, dans le dépôt de TitanFox.",
                )
                .keywords("installer zip dossier creer developper")
                .wide(actions),
            ],
            advanced: vec![],
        }
    }

    fn render_addon(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let addon = &self.addons.list[index];
        let manifest = &addon.manifest;
        let states = &self.settings.settings.addons;
        let (id, enabled) = (addon.id().to_owned(), addon.enabled(states));
        let expanded = self.addons.expanded.as_deref() == Some(addon.id());
        let supported = manifest.supports(std::env::consts::OS);
        let origin = if addon.builtin { "livré avec TitanFox".to_owned() } else { manifest.author.clone() };
        let mut detail = vec![format!("Version {}", manifest.version)];
        if !origin.is_empty() {
            detail.push(origin);
        }
        if !supported {
            detail.push("pas prévu pour cet ordinateur".into());
        }
        let toggle_id = id.clone();
        let toggle = switch(("addon-enabled", index), enabled && supported, theme).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
            let id = toggle_id.clone();
            this.update_settings(cx, |s| s.addons.entry(id).or_default().enabled = Some(!enabled));
            this.apply_addons(window, cx);
        }));
        let expand_id = id.clone();
        let mut head = div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(icon(Icon::Extension, px(24.), if enabled { theme.primary } else { theme.on_surface_variant }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().body_large().text_color(theme.on_surface).child(manifest.name.clone()))
                    .child(div().body_small().text_color(theme.on_surface_variant).child(detail.join(" · ")))
                    .child(div().body_small().text_color(theme.on_surface_variant).child(manifest.description.clone())),
            );
        if !manifest.settings.is_empty() {
            let glyph = if expanded { Icon::ExpandLess } else { Icon::ExpandMore };
            head = head.child(icon_button(("addon-expand", index), glyph, theme).tooltip(crate::ui::tooltip("Réglages")).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    let same = this.addons.expanded.as_deref() == Some(expand_id.as_str());
                    this.addons.expanded = (!same).then(|| expand_id.clone());
                    cx.notify();
                },
            )));
        }
        if !addon.builtin {
            let removed = addon.clone();
            head = head.child(icon_button(("addon-remove", index), Icon::Delete, theme).tooltip(crate::ui::tooltip("Retirer")).on_click(
                cx.listener(move |this, _: &ClickEvent, window, cx| {
                    let name = &removed.manifest.name;
                    this.addons.message = Some(match titanfox_addons::remove(&this.profile.data_dir, &removed) {
                        Ok(()) => {
                            storage(&this.profile.data_dir).clear(removed.id());
                            (true, format!("« {name} » retiré."))
                        },
                        Err(error) => (false, format!("« {name} » : {error:#}")),
                    });
                    let id = removed.id().to_owned();
                    this.update_settings(cx, |s| {
                        s.addons.remove(&id);
                    });
                    this.addons_changed(window, cx);
                }),
            ));
        }
        let mut card = div().p(px(14.)).rounded(shape::MEDIUM).bg(theme.surface_container_high).flex().flex_col().gap(px(10.)).child(head.child(toggle));
        if expanded {
            card = card.child(self.render_addon_settings(index, theme, cx));
        }
        card
    }

    fn render_addon_settings(&self, index: usize, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let addon = &self.addons.list[index];
        let values = addon.values(&self.settings.settings.addons);
        let mut rows = div().flex().flex_col().gap(px(12.)).pt(px(4.));
        let mut group = "";
        for (position, setting) in addon.manifest.settings.iter().enumerate() {
            if setting.group != group {
                group = &setting.group;
                rows = rows.child(div().pt(px(4.)).label_large().text_color(theme.primary).child(setting.group.clone()));
            }
            let value = values.get(&setting.key).cloned().unwrap_or_default();
            let key = index * 1000 + position;
            let save = {
                let (id, name) = (addon.id().to_owned(), setting.key.clone());
                move |this: &mut Self, value: Value, window: &mut Window, cx: &mut Context<Self>| {
                    this.set_addon_setting(id.clone(), name.clone(), value, window, cx)
                }
            };
            let control = match setting.kind {
                SettingKind::Toggle => {
                    let on = value.as_bool().unwrap_or_default();
                    div().child(switch(("addon-toggle", key), on, theme).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| save(this, Value::Bool(!on), window, cx))))
                },
                SettingKind::Choice => {
                    let mut chips = div().flex().flex_wrap().justify_end().gap(px(6.));
                    for (at, option) in setting.options.iter().enumerate() {
                        let (save, choice) = (save.clone(), Value::String(option.value.clone()));
                        chips = chips.child(chip(("addon-choice", key * 100 + at), option.label.clone(), choice == value, theme).on_click(
                            cx.listener(move |this, _: &ClickEvent, window, cx| save(this, choice.clone(), window, cx)),
                        ));
                    }
                    chips
                },
                SettingKind::Number => {
                    let number = value.as_f64().unwrap_or_default();
                    let step = setting.step.unwrap_or(1.).max(f64::EPSILON);
                    let shown = format!("{} {}", (number * 100.).round() / 100., setting.unit).replace('.', ",");
                    // Arrondi au pas : pas de 0,30000000000000004.
                    let moved = move |by: f64| Value::from(((number + by) / step).round() * step);
                    let (less, more) = (save.clone(), save);
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .child(icon_button(("addon-less", key), Icon::Minimize, theme).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| less(this, moved(-step), window, cx))))
                        .child(div().min_w(px(56.)).text_center().body_medium().text_color(theme.on_surface).child(shown.trim().to_owned()))
                        .child(icon_button(("addon-more", key), Icon::Add, theme).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| more(this, moved(step), window, cx))))
                },
                // Texte et couleur : dans le panneau de la page (menu ⋮).
                SettingKind::Text | SettingKind::Color => div()
                    .body_small()
                    .text_color(theme.on_surface_variant)
                    .child(format!("{} (se change dans la page : menu ⋮ › Réglages)", value.as_str().unwrap_or_default())),
            };
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .child(div().body_medium().text_color(theme.on_surface).child(setting.label.clone()))
                            .children((!setting.description.is_empty()).then(|| {
                                div().body_small().text_color(theme.on_surface_variant).child(setting.description.clone())
                            })),
                    )
                    .child(control),
            );
        }
        rows
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn addons_only_change_allowed_settings() {
        let base = Settings::default();
        let overrides = json!({ "bookmarks_bar_labels": !base.bookmarks_bar_labels, "home": { "show_weather": false }, "mcp_enabled": true, "search_engine": "google", "density": "n'importe quoi" });
        let settings = overlay(&base, overrides.as_object().unwrap()).unwrap();
        assert_ne!(settings.bookmarks_bar_labels, base.bookmarks_bar_labels);
        // Une partie d'un groupe : le reste ne bouge pas.
        assert!(!settings.home.show_weather && settings.home.show_clock);
        assert_eq!((settings.mcp_enabled, settings.search_engine, settings.density), (base.mcp_enabled, base.search_engine, base.density));
        assert!(overlay(&base, json!({ "mcp_enabled": true }).as_object().unwrap()).is_none());
    }

    #[test]
    fn overridable_settings_exist() {
        let all = serde_json::to_value(Settings::default()).unwrap();
        for key in OVERRIDABLE {
            assert!(all.get(key).is_some(), "{key}");
        }
    }
}

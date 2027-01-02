//! Contenu des menus : bouton Réglages, onglets, barre de favoris, menu
//! contextuel des pages, listes `<select>` et panneau du bloqueur.

use gpui::{Anchor, AnyElement, ClipboardItem, Context, Div, Pixels, Point, Window, div, prelude::*, px};
use titanfox_ipc::{PageAction, PageMenuEntry, ShellMsg, Shortcut, TabId};

use super::bookmarks_bar::{BarItem, Slot};
use super::page_capture::Shot;
use super::overlay::{MenuEntry, MenuItem, OverlayKind, Submenu};
use super::settings_page::Section;
use super::{Browser, Mode, TabContent, UpdateStatus, host_of, is_web_url};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::settings::{BarVisibility, EngineKind};
use crate::theme::{Theme, ThemeMode, Typography, ic, shape, sp};
use crate::ui::{icon, icon_button, switch, text_button};

fn page_action_label(action: PageAction) -> (&'static str, Icon) {
    match action {
        PageAction::GoBack => ("Précédente", Icon::ArrowBack),
        PageAction::GoForward => ("Suivante", Icon::ArrowForward),
        PageAction::Reload => ("Actualiser", Icon::Refresh),
        PageAction::CopyLink => ("Copier l'adresse du lien", Icon::Link),
        PageAction::OpenLinkInNewTab => ("Ouvrir le lien dans un nouvel onglet", Icon::OpenInNew),
        PageAction::CopyImageLink => ("Copier l'adresse de l'image", Icon::Image),
        PageAction::OpenImageInNewTab => ("Ouvrir l'image dans un nouvel onglet", Icon::OpenInNew),
        PageAction::Cut => ("Couper", Icon::ContentCut),
        PageAction::Copy => ("Copier", Icon::ContentCopy),
        PageAction::Paste => ("Coller", Icon::ContentPaste),
        PageAction::SelectAll => ("Tout sélectionner", Icon::SelectAll),
    }
}

fn submenu_title(submenu: Submenu) -> &'static str {
    match submenu {
        Submenu::Tabs => "Historique et onglets",
        Submenu::Bookmarks => "Marque-pages",
        Submenu::Extensions => "Extensions et addons",
        Submenu::Page => "Page et outils",
        Submenu::View => "Affichage",
        Submenu::Profiles => "Profils",
    }
}

impl Browser {
    pub(super) fn copy_text(&self, text: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    // --- Menu du bouton Réglages ------------------------------------------

    /// Menu « ⋮ » : l'essentiel à la racine, le reste rangé en sous-menus, qui
    /// prennent sa place (comme les dossiers de favoris).
    pub(super) fn app_menu(&mut self, submenu: Option<Submenu>, _window: &mut Window, cx: &mut Context<Self>) -> Vec<MenuEntry> {
        let Some(submenu) = submenu else { return self.app_menu_root(cx) };
        let mut entries = match submenu {
            Submenu::Tabs => self.tabs_submenu(cx),
            Submenu::Bookmarks => self.bookmarks_submenu(),
            Submenu::Extensions => self.extensions_submenu(),
            Submenu::Page => self.page_submenu(),
            Submenu::View => self.view_submenu(),
            Submenu::Profiles => self.profiles_submenu(),
        };
        // Détachée de la liste : toujours visible, même si elle défile.
        entries.push(
            MenuItem::new(submenu_title(submenu), |this, _, cx| this.show_submenu(None, cx)).icon(Icon::ArrowBack).back().into(),
        );
        entries
    }

    fn show_submenu(&mut self, submenu: Option<Submenu>, cx: &mut Context<Self>) {
        if let Some(overlay) = self.overlay.as_mut() {
            overlay.kind = OverlayKind::AppMenu(submenu);
        }
        cx.notify();
    }

    fn app_menu_root(&mut self, cx: &mut Context<Self>) -> Vec<MenuEntry> {
        let update = matches!(self.update, UpdateStatus::Available(_));
        let submenu = |submenu: Submenu, glyph: Icon| -> MenuEntry {
            MenuItem::new(submenu_title(submenu), move |this, _, cx| this.show_submenu(Some(submenu), cx)).icon(glyph).submenu().into()
        };
        let mut entries: Vec<MenuEntry> = vec![
            MenuItem::new("Nouvel onglet", |this, window, cx| this.new_tab(window, cx)).icon(Icon::Add).keys(self.key_label(Shortcut::NewTab)).into(),
            MenuItem::new("Nouvelle fenêtre", |_, _, cx| crate::open_detached_window(Vec::new(), None, 1.0, cx))
                .icon(Icon::OpenInNew)
                .into(),
            MenuItem::new("Nouvelle fenêtre privée", |_, _, cx| crate::open_private_window(Vec::new(), cx))
                .icon(Icon::Incognito)
                .keys(self.key_label(Shortcut::NewPrivateWindow))
                .into(),
            MenuEntry::Separator,
        ];
        // Boutons sans place dans une barre unique étroite (voir `optional_buttons`).
        let hidden = self.toolbar_hidden.get();
        if hidden >= 3 {
            entries.push(
                MenuItem::new("Accueil", |this, window, cx| this.show_page(InternalPage::NewTab, window, cx)).icon(Icon::Home).into(),
            );
        }
        if hidden >= 4 {
            entries.push(
                MenuItem::new("Panneau latéral", |this, window, cx| this.cycle_side_panel(window, cx)).icon(Icon::DockToLeft).into(),
            );
        }
        entries.extend([
            submenu(Submenu::Tabs, Icon::History),
            submenu(Submenu::Bookmarks, Icon::Bookmarks),
            MenuItem::new("Téléchargements", |this, window, cx| this.show_downloads(window, cx))
                .icon(Icon::Download)
                .keys(self.key_label(Shortcut::ShowDownloads))
                .into(),
            MenuItem::new("Mots de passe", |this, window, cx| this.show_page(InternalPage::Passwords, window, cx))
                .icon(Icon::Key)
                .into(),
            MenuItem::new("Adresses et cartes", |this, window, cx| this.show_page(InternalPage::Autofill, window, cx))
                .icon(Icon::CreditCard)
                .into(),
            submenu(Submenu::Extensions, Icon::Extension),
            MenuEntry::Separator,
        ]);
        if self.tabs[self.active].is_web() {
            entries.push(MenuEntry::Custom(self.zoom_row(cx)));
        }
        entries.push(MenuEntry::Custom(self.theme_row(cx)));
        entries.extend([submenu(Submenu::Page, Icon::Description), submenu(Submenu::View, Icon::DesktopWindows)]);
        if !self.is_private() && !self.is_app() {
            entries.push(submenu(Submenu::Profiles, Icon::AccountCircle));
        }
        entries.push(MenuEntry::Separator);
        entries.push(
            MenuItem::new("Bloqueur de publicités…", |this, window, cx| {
                let position = gpui::point(window.viewport_size().width - sp(8.), sp(92.));
                this.open_overlay(OverlayKind::Adblock, position, gpui::Anchor::TopRight, cx);
            })
            .icon(Icon::ShieldFill)
            .into(),
        );
        entries.extend(self.optimize_menu_item());
        entries.push(MenuEntry::Separator);
        entries.push(
            MenuItem::new(
                if update { "Mise à jour disponible" } else { "Mises à jour et nouveautés" },
                |this, window, cx| this.show_page(InternalPage::Updates, window, cx),
            )
            .icon(if update { Icon::NewReleases } else { Icon::Update })
            .into(),
        );
        entries.push(
            MenuItem::new("Tous les réglages", |this, window, cx| this.show_page(InternalPage::Settings, window, cx))
                .icon(Icon::Settings)
                .keys(self.key_label(Shortcut::ShowSettings))
                .into(),
        );
        entries.push(
            MenuItem::new("Quitter TitanFox", |this, _, cx| this.quit(cx)).icon(Icon::Power).keys(self.key_label(Shortcut::Quit)).into(),
        );
        entries
    }

    fn tabs_submenu(&mut self, cx: &mut Context<Self>) -> Vec<MenuEntry> {
        let mut entries: Vec<MenuEntry> = vec![
            MenuItem::new("Tout l'historique", |this, window, cx| this.show_page(InternalPage::History, window, cx))
                .icon(Icon::History)
                .keys(self.key_label(Shortcut::ShowHistory))
                .into(),
            MenuItem::new("Rouvrir l'onglet fermé", |this, window, cx| this.reopen_closed_tab(window, cx))
                .icon(Icon::Restore)
                .keys(self.key_label(Shortcut::ReopenClosedTab))
                .enabled(!self.closed_tabs.is_empty())
                .into(),
            MenuItem::new("Rouvrir la fenêtre fermée", |_, _, cx| crate::reopen_closed_window(cx))
                .icon(Icon::Restore)
                .enabled(self.has_closed_window())
                .into(),
            // Synchronisation : les onglets des autres appareils, et l'envoi de celui-ci.
            MenuItem::new("Onglets synchronisés", |this, window, cx| this.show_page(InternalPage::SyncedTabs, window, cx))
                .icon(Icon::Cloud)
                .into(),
        ];
        let active_url = self.tabs[self.active].is_web().then(|| self.tabs[self.active].url.clone());
        if let Some(url) = active_url.filter(|url| crate::sync::data::is_syncable_url(url)) {
            for (device, name) in self.sync_targets(cx) {
                let url = url.clone();
                entries.push(
                    MenuItem::new(format!("Envoyer vers {name}"), move |this, _, cx| {
                        this.send_tab_to_device(device.clone(), url.clone(), cx)
                    })
                    .icon(Icon::OpenInNew)
                    .into(),
                );
            }
        }
        entries
    }

    fn bookmarks_submenu(&self) -> Vec<MenuEntry> {
        let bar_shown = self.settings().bookmarks_bar != BarVisibility::Never;
        let web = is_web_url(&self.tabs[self.active].url);
        vec![
            MenuItem::new("Tous les marque-pages", |this, window, cx| this.show_page(InternalPage::Bookmarks, window, cx))
                .icon(Icon::Bookmarks)
                .keys(self.key_label(Shortcut::ShowBookmarks))
                .into(),
            MenuItem::new("Barre de favoris", |this, _, cx| this.toggle_bookmarks_bar(cx))
                .icon(Icon::StarFill)
                .toggled(bar_shown)
                .keys(self.key_label(Shortcut::ToggleBookmarksBar))
                .into(),
            MenuItem::new("Importer des marque-pages…", |this, window, cx| {
                this.show_page(InternalPage::Bookmarks, window, cx);
                if !this.import.detected {
                    this.toggle_import_panel();
                }
            })
            .icon(Icon::Import)
            .into(),
            MenuEntry::Separator,
            MenuItem::new("Lire la page plus tard", |this, _, cx| this.read_active_page_later(cx))
                .icon(Icon::Later)
                .keys(self.key_label(Shortcut::ReadLater))
                .enabled(web)
                .into(),
            MenuItem::new("Liste de lecture", |this, window, cx| this.show_page(InternalPage::ReadingList, window, cx))
                .icon(Icon::List)
                .keys(self.key_label(Shortcut::ShowReadingList))
                .into(),
        ]
    }

    /// Extensions et addons installés : un clic ouvre l'extension, ou les
    /// réglages de l'addon.
    fn extensions_submenu(&self) -> Vec<MenuEntry> {
        let mut entries: Vec<MenuEntry> = Vec::new();
        // Commandes des addons sur la page affichée.
        let commands = self.addon_menu();
        if !commands.is_empty() {
            entries.push(MenuEntry::Header("Sur cette page".into()));
            entries.extend(commands);
            entries.push(MenuEntry::Separator);
        }
        entries.push(MenuEntry::Header("Extensions".into()));
        let usable = self.settings().webview_extensions && self.settings().engine == EngineKind::System;
        for extension in &self.extensions.list {
            let (id, on) = (extension.id.clone(), extension.enabled && usable);
            let image = extension.icon_png.as_deref().and_then(crate::ui::png_image);
            let item = MenuItem::new(extension.name.clone(), move |this, window, cx| {
                if on {
                    let right = window.viewport_size().width - sp(8.);
                    this.trigger_extension(&id, right, false, window, cx);
                } else {
                    this.show_page(InternalPage::Extensions, window, cx);
                }
            })
            .icon(Icon::Extension)
            .image(image);
            entries.push(if on { item } else { item.shortcut("Désactivée") }.into());
        }
        if self.extensions.list.is_empty() {
            entries.push(MenuItem::new("Aucune extension installée", |_, _, _| {}).enabled(false).into());
        }
        entries.push(
            MenuItem::new("Gérer les extensions", |this, window, cx| this.show_page(InternalPage::Extensions, window, cx))
                .icon(Icon::Settings)
                .into(),
        );
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::Header("Addons".into()));
        entries.extend(self.addon_entries());
        entries.push(
            MenuItem::new("Gérer les addons", |this, window, cx| this.open_settings(Section::Addons, window, cx)).icon(Icon::Settings).into(),
        );
        entries
    }

    fn page_submenu(&self) -> Vec<MenuEntry> {
        let tab = &self.tabs[self.active];
        let is_web = tab.is_web();
        let mut entries: Vec<MenuEntry> = vec![self.translate_menu_item().into(), self.automatic_translation_item().into()];
        entries.extend(self.reader_menu_item());
        entries.push(self.aloud_menu_item());
        entries.extend(self.save_page_items());
        if is_web && is_web_url(&tab.url) && self.mode == Mode::Main {
            entries.push(MenuItem::new("Installer cette application…", |this, window, cx| this.start_install(window, cx)).icon(Icon::Install).into());
        }
        entries.push(MenuItem::new("Image dans l'image", |this, _, cx| this.toggle_pip(cx)).icon(Icon::PictureInPicture).enabled(is_web).into());
        entries.extend([
            MenuItem::new("Imprimer…", |this, _, cx| this.print(cx)).icon(Icon::Print).keys(self.key_label(Shortcut::Print)).enabled(is_web).into(),
            MenuItem::new("Ouvrir un fichier…", |this, window, cx| this.open_file(window, cx))
                .icon(Icon::FolderOpen)
                .keys(self.key_label(Shortcut::OpenFile))
                .into(),
            MenuItem::new("Outils de développement", |this, window, cx| this.toggle_inspector(window, cx))
                .icon(Icon::Code)
                .keys(self.key_label(Shortcut::DevTools))
                .enabled(is_web)
                .into(),
        ]);
        entries
    }

    fn view_submenu(&self) -> Vec<MenuEntry> {
        let full = self.fullscreen.is_some();
        let mut entries: Vec<MenuEntry> = vec![
            MenuItem::new(if full { "Quitter le plein écran" } else { "Plein écran" }, |this, window, cx| this.toggle_fullscreen(window, cx))
                .icon(if full { Icon::FullscreenExit } else { Icon::Fullscreen })
                .keys(self.key_label(Shortcut::Fullscreen))
                .into(),
        ];
        if super::edge::supported() && !self.is_app() {
            entries.push(
                MenuItem::new("Bord à bord", |this, _, cx| this.toggle_edge(cx)).icon(Icon::SelectWindow).toggled(self.edge_wanted()).keys(self.key_label(Shortcut::EdgeToEdge)).into(),
            );
        }
        entries.push(
            MenuItem::new("Ouvrir un onglet à côté", |this, window, cx| this.open_beside(None, window, cx))
                .icon(Icon::SplitscreenRight)
                .enabled(self.can_split())
                .into(),
        );
        entries
    }

    /// Ligne « Zoom » : − 100 % + et retour à 100 %.
    fn zoom_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let zoom = self.tabs[self.active].zoom;
        div()
            .h(sp(40.))
            .px(sp(12.))
            .flex()
            .items_center()
            .gap(sp(8.))
            .body_medium()
            .child(icon(Icon::ZoomIn, ic(18.), theme.on_surface_variant))
            .child(div().flex_1().child("Zoom"))
            .child(icon_button("menu-zoom-out", Icon::Minimize, &theme).size(sp(30.)).on_click(cx.listener(|this, _, _, cx| this.zoom(Some(false), cx))))
            .child(
                div()
                    .id("menu-zoom-reset")
                    .w(sp(52.))
                    .text_center()
                    .label_large()
                    .on_click(cx.listener(|this, _, _, cx| this.zoom(None, cx)))
                    .child(format!("{} %", (zoom * 100.0).round() as i32)),
            )
            .child(icon_button("menu-zoom-in", Icon::Add, &theme).size(sp(30.)).on_click(cx.listener(|this, _, _, cx| this.zoom(Some(true), cx))))
            .into_any_element()
    }

    /// Ligne « Thème » : système, clair, sombre.
    fn theme_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let current = self.settings().theme_mode;
        let mut chips = div().flex().gap(sp(4.));
        for (index, (mode, glyph, label)) in [
            (ThemeMode::System, Icon::Contrast, "Système"),
            (ThemeMode::Light, Icon::LightMode, "Clair"),
            (ThemeMode::Dark, Icon::DarkMode, "Sombre"),
        ]
        .into_iter()
        .enumerate()
        {
            let selected = mode == current;
            let (bg, fg) = if selected {
                (theme.secondary_container, theme.on_secondary_container)
            } else {
                (gpui::transparent_black(), theme.on_surface_variant)
            };
            let hover = theme.hover(fg);
            chips = chips.child(
                div()
                    .id(("menu-theme", index))
                    .size(sp(30.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(bg)
                    .hover(move |s| s.bg(hover))
                    .tooltip(crate::ui::tooltip(label))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.update_settings(cx, |s| s.theme_mode = mode);
                        this.apply_theme(window, cx);
                    }))
                    .child(icon(glyph, ic(18.), fg)),
            );
        }
        div()
            .h(sp(40.))
            .px(sp(12.))
            .flex()
            .items_center()
            .gap(sp(8.))
            .body_medium()
            .child(icon(Icon::Palette, ic(18.), theme.on_surface_variant))
            .child(div().flex_1().child("Thème"))
            .child(chips)
            .into_any_element()
    }

    // --- Onglets -----------------------------------------------------------

    pub(super) fn tab_menu(&mut self, id: TabId, cx: &mut Context<Self>) -> Vec<MenuEntry> {
        let Some(index) = self.index_of(id) else { return Vec::new() };
        let selected = self.effective_selected_ids(id);
        let multi = selected.len() > 1;
        let count = selected.len();
        let tab = &self.tabs[index];
        let web = tab.is_web() && is_web_url(&tab.url);
        let can_sleep = tab.is_web() && tab.in_engine && index != self.active && !tab.keep_awake;
        let keep_awake = tab.keep_awake;
        let is_web = tab.is_web();
        let muted = tab.muted;
        let url = tab.url.clone();
        let others = self.tabs.len() > 1;
        let can_detach = count < self.tabs.len();
        let right = index + 1 < self.tabs.len();
        let app = matches!(self.mode, Mode::App(_));
        let anchor_pos = self.overlay.as_ref().map(|o| o.position);
        let any_grouped = selected
            .iter()
            .filter_map(|tid| self.index_of(*tid))
            .any(|i| self.tabs[i].group.is_some());
        let single_group = (!multi).then(|| self.tabs[index].group).flatten();

        let mut entries: Vec<MenuEntry> = Vec::new();
        if !app && !multi {
            entries.push(
                MenuItem::new("Nouvel onglet à droite", move |this, window, cx| {
                    let at = this.index_of(id).map_or(this.tabs.len(), |i| i + 1);
                    let group = this.index_of(id).and_then(|i| this.tabs[i].group);
                    let new_id = this.allocate_tab_id();
                    let mut new_tab = super::Tab::page(new_id, InternalPage::NewTab);
                    new_tab.group = group;
                    this.tabs.insert(at, new_tab);
                    if at <= this.active {
                        this.active += 1;
                    }
                    this.clear_tab_selection();
                    this.activate(at, window, cx);
                })
                .icon(Icon::Add)
                .into(),
            );
        }

        // --- Groupes d'onglets (façon Chrome) ---
        if !app {
            let group_ids = selected.clone();
            let create_label = if multi {
                format!("Ajouter les {count} onglets à un nouveau groupe")
            } else {
                "Ajouter l'onglet à un nouveau groupe".into()
            };
            entries.push(
                MenuItem::new(create_label, move |this, window, cx| {
                    this.create_group_with_tabs(group_ids.clone(), anchor_pos, window, cx);
                })
                .icon(Icon::Folder)
                .submenu()
                .into(),
            );
            let theme = Theme::get(cx);
            let hover = theme.hover(theme.on_surface);
            for group in self.groups.clone() {
                if single_group == Some(group.id) {
                    continue;
                }
                let gid = group.id;
                let add_ids = selected.clone();
                let dot = group.color.swatch(theme.dark);
                let name = if group.title.trim().is_empty() {
                    format!("Groupe {}", group.color.label().to_lowercase())
                } else {
                    group.title.clone()
                };
                entries.push(MenuEntry::Custom(
                    div()
                        .id(("menu-add-to-group", gid))
                        .h(sp(36.))
                        .px(sp(12.))
                        .flex()
                        .items_center()
                        .gap(sp(10.))
                        .body_medium()
                        .text_color(theme.on_surface)
                        .cursor_pointer()
                        .hover(move |s| s.bg(hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.add_tabs_to_group(add_ids.clone(), gid, cx);
                            this.close_overlay(cx);
                        }))
                        .child(div().size(sp(12.)).ml(sp(3.)).mr(sp(3.)).rounded_full().bg(dot).flex_none())
                        .child(div().flex_1().min_w_0().truncate().child(format!("Ajouter à « {name} »")))
                        .into_any_element(),
                ));
            }
            if any_grouped {
                let remove_ids = selected.clone();
                let remove_label = if multi {
                    format!("Retirer les {count} onglets du groupe")
                } else {
                    "Retirer du groupe".into()
                };
                entries.push(
                    MenuItem::new(remove_label, move |this, _, cx| {
                        this.remove_tabs_from_group(remove_ids.clone(), cx);
                    })
                    .icon(Icon::Close)
                    .into(),
                );
            }
            entries.push(MenuEntry::Separator);
        }

        let split = self.split_menu(id, &selected);
        if !split.is_empty() {
            entries.extend(split);
            entries.push(MenuEntry::Separator);
        }

        let reload_ids = selected.clone();
        entries.push(
            MenuItem::new(
                if multi { format!("Actualiser les {count} onglets") } else { "Actualiser".into() },
                move |this, _, cx| {
                    for tid in &reload_ids {
                        this.reload_tab(*tid, cx);
                    }
                },
            )
            .icon(Icon::Refresh)
            .into(),
        );
        if !app {
            let dup_ids = selected.clone();
            entries.push(
                MenuItem::new(
                    if multi { format!("Dupliquer les {count} onglets") } else { "Dupliquer".into() },
                    move |this, window, cx| {
                        for tid in &dup_ids {
                            this.duplicate_tab(*tid, window, cx);
                        }
                    },
                )
                .icon(Icon::Tab)
                .into(),
            );
            let detach_ids = selected.clone();
            entries.push(
                MenuItem::new(
                    if multi {
                        format!("Déplacer les {count} onglets dans une nouvelle fenêtre")
                    } else {
                        "Déplacer dans une nouvelle fenêtre".into()
                    },
                    move |this, window, cx| {
                        this.detach_tabs(detach_ids.clone(), None, window, cx);
                    },
                )
                .icon(Icon::OpenInNew)
                .enabled(can_detach)
                .into(),
            );
        }
        if !multi {
            entries.push(
                MenuItem::new("Mettre en veille", move |this, _, cx| {
                    if let Some(index) = this.index_of(id) {
                        this.hibernate(index, false);
                        cx.notify();
                    }
                })
                .icon(Icon::Bedtime)
                .enabled(can_sleep)
                .into(),
            );
            entries.push(
                MenuItem::new("Ne jamais mettre en veille", move |this, _, cx| {
                    if let Some(index) = this.index_of(id) {
                        let tab = &mut this.tabs[index];
                        tab.keep_awake = !tab.keep_awake;
                        // Endormi, il se réveille aussitôt (chargé en arrière-plan).
                        if tab.keep_awake && tab.hibernated {
                            tab.hibernated = false;
                            this.ensure_in_engine(index);
                        } else {
                            // Le moteur ne le suspend plus (ou de nouveau).
                            this.send_keep_awake(index);
                        }
                        this.save_session(true);
                        cx.notify();
                    }
                })
                .checked(keep_awake)
                .enabled(is_web)
                .into(),
            );
        }
        let mute_ids = selected.clone();
        entries.push(
            MenuItem::new(if muted { "Rétablir le son" } else { "Couper le son" }, move |this, _, cx| {
                for tid in &mute_ids {
                    this.toggle_mute(*tid, cx);
                }
            })
            .icon(if muted { Icon::VolumeUp } else { Icon::VolumeOff })
            .enabled(is_web || multi)
            .into(),
        );
        entries.push(MenuEntry::Separator);
        if web && !multi {
            let (bookmark_url, copy_url) = (url.clone(), url.clone());
            entries.push(
                MenuItem::new("Ajouter aux favoris…", move |this, window, cx| {
                    let title = this.index_of(id).map(|i| this.tabs[i].display_title()).unwrap_or_default();
                    this.bookmark_page(&bookmark_url, &title, Some(window.mouse_position()), window, cx);
                })
                .icon(Icon::BookmarkAdd)
                .into(),
            );
            entries.push(MenuItem::new("Copier l'adresse", move |this, _, cx| this.copy_text(copy_url.clone(), cx)).icon(Icon::Link).into());
        }
        entries.extend(self.read_tabs_later_item(selected.clone()));
        if self.settings().developer_mode && !multi {
            entries.push(MenuItem::new("Copier les logs", move |this, _, cx| this.copy_tab_log(id, cx)).icon(Icon::Code).into());
        }
        if matches!(entries.last(), Some(MenuEntry::Item(_))) {
            entries.push(MenuEntry::Separator);
        }
        let close_ids = selected.clone();
        entries.push(
            MenuItem::new(
                if multi { format!("Fermer les {count} onglets") } else { "Fermer l'onglet".into() },
                move |this, window, cx| {
                    if close_ids.len() > 1 {
                        this.close_tabs_by_ids(&close_ids, window, cx);
                    } else {
                        this.close_tab_id(id, window, cx);
                    }
                },
            )
            .icon(Icon::Close)
            .keys(self.key_label(Shortcut::CloseTab))
            .into(),
        );
        if !multi {
            entries.push(
                MenuItem::new("Fermer les autres onglets", move |this, window, cx| this.close_other_tabs(id, window, cx))
                    .enabled(others)
                    .into(),
            );
            entries.push(
                MenuItem::new("Fermer les onglets à droite", move |this, window, cx| this.close_tabs_right(id, window, cx))
                    .enabled(right)
                    .into(),
            );
        }
        if !app {
            entries.push(MenuEntry::Separator);
            entries.push(
                MenuItem::new("Rouvrir l'onglet fermé", |this, window, cx| this.reopen_closed_tab(window, cx))
                    .keys(self.key_label(Shortcut::ReopenClosedTab))
                    .enabled(!self.closed_tabs.is_empty())
                    .into(),
            );
        }
        entries
    }

    // --- Barre de favoris --------------------------------------------------

    pub(super) fn bookmark_menu(&mut self, id: i64) -> Vec<MenuEntry> {
        let Some(bookmark) = self.bar.bookmarks.iter().find(|b| b.id == id).cloned() else { return Vec::new() };
        let (open, background, copy) = (bookmark.url.clone(), bookmark.url.clone(), bookmark.url.clone());
        vec![
            MenuItem::new("Ouvrir", move |this, window, cx| this.navigate_input(&open, window, cx)).icon(Icon::Public).into(),
            MenuItem::new("Ouvrir dans un nouvel onglet", move |this, _, cx| this.open_url_in_background_tab(background.clone(), cx))
                .icon(Icon::OpenInNew)
                .into(),
            MenuItem::new("Copier l'adresse", move |this, _, cx| this.copy_text(copy.clone(), cx)).icon(Icon::Link).into(),
            MenuEntry::Separator,
            MenuItem::new("Modifier…", move |this, window, cx| {
                let position = window.mouse_position();
                this.edit_bookmark(id, false, Some(position), window, cx);
            })
                .icon(Icon::Edit)
                .into(),
            MenuItem::new("Supprimer", move |this, _, cx| {
                this.with_store(|store| store.remove_bookmark_id(id));
                this.refresh_bar(cx);
            })
            .icon(Icon::Delete)
            .into(),
            MenuEntry::Separator,
            MenuItem::new("Gérer les marque-pages", |this, window, cx| this.show_page(InternalPage::Bookmarks, window, cx))
                .icon(Icon::Bookmarks)
                .into(),
        ]
    }

    pub(super) fn bar_menu(&mut self) -> Vec<MenuEntry> {
        let settings = self.settings();
        let (labels, visibility) = (settings.bookmarks_bar_labels, settings.bookmarks_bar);
        vec![
            MenuItem::new("Afficher les noms", |this, _, cx| this.update_settings(cx, |s| s.bookmarks_bar_labels = !s.bookmarks_bar_labels))
                .checked(labels)
                .into(),
            MenuEntry::Header("Afficher la barre".into()),
            MenuItem::new("Toujours", |this, _, cx| this.update_settings(cx, |s| s.bookmarks_bar = BarVisibility::Always))
                .checked(visibility == BarVisibility::Always)
                .into(),
            MenuItem::new("Sur la page Nouvel onglet", |this, _, cx| this.update_settings(cx, |s| s.bookmarks_bar = BarVisibility::NewTabOnly))
                .checked(visibility == BarVisibility::NewTabOnly)
                .into(),
            MenuItem::new("Jamais", |this, _, cx| this.update_settings(cx, |s| s.bookmarks_bar = BarVisibility::Never))
                .checked(visibility == BarVisibility::Never)
                .into(),
            MenuEntry::Separator,
            MenuItem::new("Réglages de la barre", |this, window, cx| {
                this.open_settings(Section::Bookmarks, window, cx);
            })
            .icon(Icon::Settings)
            .into(),
            MenuItem::new("Gérer les marque-pages", |this, window, cx| this.show_page(InternalPage::Bookmarks, window, cx))
                .icon(Icon::Bookmarks)
                .into(),
        ]
    }

    /// Contenu d'un dossier : sous-dossiers (on y entre sans fermer le menu)
    /// et favoris, puis, tout en bas, le retour au dossier précédent.
    pub(super) fn folder_menu(&mut self, path: &str, root: &str) -> Vec<MenuEntry> {
        let mut entries: Vec<MenuEntry> = Vec::new();
        self.push_bar_items(&mut entries, path, 0, root);
        if entries.is_empty() {
            entries.push(MenuItem::new("(Dossier vide)", |_, _, _| {}).enabled(false).into());
        }
        if path != root {
            let parent = path.rsplit_once('/').map_or(root, |(parent, _)| parent).to_owned();
            let root_owned = root.to_owned();
            let name = path.rsplit('/').next().unwrap_or(path).to_owned();
            let slot = Slot { folder: parent.clone(), index: None, is_folder: true, dragged: None, vertical: true };
            entries.push(MenuEntry::Separator);
            entries.push(
                MenuItem::new(name, move |this, _, cx| {
                    if let Some(overlay) = this.overlay.as_mut() {
                        overlay.kind = OverlayKind::Folder { path: parent.clone(), root: root_owned.clone() };
                    }
                    cx.notify();
                })
                .icon(Icon::ArrowBack)
                .back()
                .slot(slot)
                .into(),
            );
        }
        entries
    }

    pub(super) fn overflow_menu(&mut self, from: usize) -> Vec<MenuEntry> {
        let folder = self.bar_folder();
        let mut entries = Vec::new();
        self.push_bar_items(&mut entries, &folder, from, &folder);
        entries
    }

    /// Ajoute les éléments du dossier `folder`, à partir du rang `from`.
    fn push_bar_items(&mut self, entries: &mut Vec<MenuEntry>, folder: &str, from: usize, root: &str) {
        let mut links = Vec::new();
        let items = super::bookmarks_bar::folder_items(&self.bar.bookmarks, folder);
        for (index, item) in items.into_iter().enumerate().skip(from) {
            let slot = Slot {
                folder: folder.to_owned(),
                index: Some(index),
                is_folder: matches!(item, BarItem::Folder { .. }),
                dragged: Some(self.dragged(&item)),
                vertical: true,
            };
            match item {
                BarItem::Folder { name, path } => {
                    let root = root.to_owned();
                    entries.push(
                        MenuItem::new(name, move |this, _, cx| {
                            if let Some(overlay) = this.overlay.as_mut() {
                                overlay.kind = OverlayKind::Folder { path: path.clone(), root: root.clone() };
                            }
                            cx.notify();
                        })
                        .icon(Icon::Folder)
                        .submenu()
                        .slot(slot)
                        .into(),
                    );
                },
                BarItem::Bookmark(bookmark) => {
                    let image = self.favicon_for(&bookmark.url);
                    let (id, url, bg_url) = (bookmark.id, bookmark.url.clone(), bookmark.url.clone());
                    links.push(url.clone());
                    let title = if bookmark.title.trim().is_empty() { bookmark.url.clone() } else { bookmark.title.clone() };
                    entries.push(
                        MenuItem::new(title, move |this, window, cx| this.navigate_input(&url, window, cx))
                            .background(move |this, _, cx| this.open_url_in_background_tab(bg_url.clone(), cx))
                            .context(move |this, window, cx| {
                                this.open_overlay(OverlayKind::Bookmark(id), window.mouse_position(), Anchor::TopLeft, cx);
                            })
                            .icon(Icon::Public)
                            .image(image)
                            .slot(slot)
                            .into(),
                    );
                },
            }
        }
        if links.len() > 1 {
            entries.push(MenuEntry::Separator);
            entries.push(
                MenuItem::new(format!("Tout ouvrir ({})", links.len()), move |this, _, cx| {
                    for url in &links {
                        this.open_url_in_background_tab(url.clone(), cx);
                    }
                })
                .icon(Icon::OpenInNew)
                .into(),
            );
        }
    }

    // --- Menu contextuel d'une page ------------------------------------------

    pub(super) fn page_menu(
        &mut self,
        tab: TabId,
        items: Vec<PageMenuEntry>,
        link_url: Option<String>,
        image_url: Option<String>,
        x: i32,
        y: i32,
    ) -> Vec<MenuEntry> {
        let mut entries: Vec<MenuEntry> = Vec::new();
        let mut last_separator = true;
        for item in items {
            match item {
                PageMenuEntry::Separator => {
                    if !last_separator {
                        entries.push(MenuEntry::Separator);
                        last_separator = true;
                    }
                },
                PageMenuEntry::Item { action, enabled, .. } => {
                    let (label, glyph) = page_action_label(action);
                    let (link, image) = (link_url.clone(), image_url.clone());
                    entries.push(
                        MenuItem::new(label, move |this, _, cx| match action {
                            // Le shell ouvre les onglets lui-même, en arrière-plan.
                            PageAction::OpenLinkInNewTab | PageAction::OpenImageInNewTab => {
                                this.send(ShellMsg::PageMenuResult { action: None });
                                let url = if action == PageAction::OpenLinkInNewTab { link.clone() } else { image.clone() };
                                if let Some(url) = url {
                                    this.open_url_in_background_tab(url, cx);
                                }
                            },
                            _ => this.send(ShellMsg::PageMenuResult { action: Some(action) }),
                        })
                        .icon(glyph)
                        .enabled(enabled)
                        .into(),
                    );
                    last_separator = false;
                    if action == PageAction::CopyLink
                        && let Some(link) = link_url.clone()
                    {
                        entries.push(
                            MenuItem::new("Ajouter le lien aux favoris…", move |this, window, cx| {
                                this.send(ShellMsg::PageMenuResult { action: None });
                                let title = host_of(&link).unwrap_or_else(|| link.clone());
                                this.bookmark_page(&link, &title, Some(window.mouse_position()), window, cx);
                            })
                            .icon(Icon::BookmarkAdd)
                            .into(),
                        );
                        entries.extend(link_url.clone().map(|link| {
                            MenuItem::new("Lire le lien plus tard", move |this, _, cx| {
                                this.send(ShellMsg::PageMenuResult { action: None });
                                this.read_later(&[(link.clone(), String::new())], cx);
                            })
                            .icon(Icon::Later)
                            .into()
                        }));
                    }
                },
            }
        }
        if !last_separator {
            entries.push(MenuEntry::Separator);
        }
        entries.push(
            MenuItem::new("Lire la page plus tard", |this, _, cx| {
                this.send(ShellMsg::PageMenuResult { action: None });
                this.read_active_page_later(cx);
            })
            .icon(Icon::Later)
            .into(),
        );
        entries.push(
            MenuItem::new("Enregistrer la page…", move |this, _, cx| {
                this.send(ShellMsg::PageMenuResult { action: None });
                this.save_page(tab, super::save_page::Format::Complete, cx);
            })
            .icon(Icon::Save)
            .into(),
        );
        entries.push(MenuItem::new("Capturer la page", |this, _, cx| this.show_capture_menu(true, cx)).icon(Icon::PhotoCamera).submenu().into());
        entries.push(
            MenuItem::new("Inspecter", move |this, window, cx| {
                this.send(ShellMsg::PageMenuResult { action: None });
                this.inspect_point(tab, x, y, window, cx);
            })
            .icon(Icon::Code)
            .into(),
        );
        entries
    }

    fn show_capture_menu(&mut self, shown: bool, cx: &mut Context<Self>) {
        if let Some(super::overlay::Overlay { kind: OverlayKind::Page(menu), .. }) = self.overlay.as_mut() {
            menu.capture = shown;
        }
        cx.notify();
    }

    /// Menu de la page › « Capturer la page ».
    pub(super) fn capture_menu(&self, tab: TabId) -> Vec<MenuEntry> {
        let item = |label: &'static str, glyph: Icon, shot: Shot| -> MenuEntry {
            MenuItem::new(label, move |this, window, cx| {
                this.send(ShellMsg::PageMenuResult { action: None });
                this.capture_page(tab, shot, window, cx);
            })
            .icon(glyph)
            .into()
        };
        vec![
            item("Toute la page", Icon::Description, Shot::Full),
            item("La page visible", Icon::DesktopWindows, Shot::Visible),
            item("Un élément…", Icon::ScreenshotRegion, Shot::Element),
            MenuEntry::Separator,
            MenuItem::new("Capturer la page", |this, _, cx| this.show_capture_menu(false, cx)).icon(Icon::ArrowBack).back().into(),
        ]
    }

    // --- Liste <select> ------------------------------------------------------

    pub(super) fn render_select_popup(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let Some(super::overlay::Overlay { kind: OverlayKind::Select(select), .. }) = self.overlay.as_ref() else {
            return div();
        };
        let mut list = div().id("select-list").flex().flex_col().py(sp(4.)).max_h(px(420.)).overflow_y_scroll();
        let mut group: Option<String> = None;
        for option in &select.options {
            if option.group != group {
                group = option.group.clone();
                if let Some(label) = &group {
                    list = list.child(div().px(sp(12.)).pt(sp(8.)).pb(sp(2.)).label_medium().text_color(theme.primary).child(label.clone()));
                }
            }
            let id = option.id;
            let selected = select.selected.contains(&id);
            let multiple = select.multiple;
            let content = if option.disabled { theme.on_surface.opacity(0.38) } else { theme.on_surface };
            let hover = theme.hover(theme.on_surface);
            let mut row = div()
                .id(("select-option", id))
                .h(sp(32.))
                .px(sp(12.))
                .pl(if option.group.is_some() { sp(24.) } else { sp(12.) })
                .flex()
                .items_center()
                .gap(sp(8.))
                .body_medium()
                .text_color(content)
                .child(if selected {
                    icon(Icon::Check, ic(16.), theme.primary).into_any_element()
                } else {
                    div().size(ic(16.)).into_any_element()
                })
                .child(div().truncate().child(option.label.clone()));
            if selected {
                row = row.bg(theme.secondary_container.opacity(0.6));
            }
            if !option.disabled {
                row = row.hover(move |s| s.bg(hover)).on_click(cx.listener(move |this, _, _, cx| {
                    let Some(super::overlay::Overlay { kind: OverlayKind::Select(select), .. }) = this.overlay.as_mut() else {
                        return;
                    };
                    if multiple {
                        if let Some(pos) = select.selected.iter().position(|s| *s == id) {
                            select.selected.remove(pos);
                        } else {
                            select.selected.push(id);
                        }
                    } else {
                        this.overlay = None;
                        this.overlay_rect.set(None);
                        this.sync_occlusion();
                        this.send(ShellMsg::SelectResult { selected: Some(vec![id]) });
                    }
                    cx.notify();
                }));
            }
            list = list.child(row);
        }
        div().min_w(select.width).max_w(px(560.)).child(list)
    }

    // --- Panneau du bloqueur -------------------------------------------------

    pub(super) fn render_adblock_panel(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let settings = self.settings().clone();
        let tab = &self.tabs[self.active];
        let host = if tab.is_web() { host_of(&tab.url) } else { None };
        let excepted = host.as_ref().is_some_and(|h| settings.adblock_exceptions.iter().any(|e| e == h));
        let active = settings.adblock_enabled && !excepted;
        let blocked = if active { tab.blocked } else { 0 };
        let mut domains = tab.blocked_hosts.clone();
        domains.sort_by_key(|(_, count)| std::cmp::Reverse(*count));

        let status = if !settings.adblock_enabled {
            "Désactivé partout".to_owned()
        } else if excepted {
            "Désactivé sur ce site".to_owned()
        } else {
            match self.adblock_rules {
                Some(rules) => format!("Actif · {} règles", super::pages::thousands(rules)),
                None => "Chargement des listes…".to_owned(),
            }
        };

        let mut panel = div()
            .w(sp(340.))
            .p(sp(16.))
            .flex()
            .flex_col()
            .gap(sp(12.))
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
                            .bg(if active { theme.primary_container } else { theme.surface_container_highest })
                            .child(icon(
                                if active { Icon::ShieldFill } else { Icon::Shield },
                                ic(22.),
                                if active { theme.on_primary_container } else { theme.on_surface_variant },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .child(div().title_medium().child("Bloqueur de publicités"))
                            .child(div().body_small().text_color(theme.on_surface_variant).child(status)),
                    )
                    .child(switch("adblock-panel-global", settings.adblock_enabled, &theme).on_click(cx.listener(|this, _, _, cx| {
                        this.update_settings(cx, |s| s.adblock_enabled = !s.adblock_enabled);
                        this.send_adblock_settings();
                    }))),
            );

        if let Some(host) = host.clone() {
            panel = panel.child(
                div()
                    .p(sp(12.))
                    .flex()
                    .flex_col()
                    .gap(sp(4.))
                    .rounded(shape::MEDIUM)
                    .bg(theme.surface_container_high)
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(sp(8.))
                            .child(div().display_small().text_color(if active { theme.primary } else { theme.on_surface_variant }).child(blocked.to_string()))
                            .child(div().body_medium().text_color(theme.on_surface_variant).child(if blocked == 1 {
                                "élément bloqué sur cette page"
                            } else {
                                "éléments bloqués sur cette page"
                            })),
                    )
                    .children(domains.iter().take(6).map(|(domain, count)| {
                        div()
                            .flex()
                            .gap(sp(8.))
                            .body_small()
                            .child(div().flex_1().min_w_0().truncate().text_color(theme.on_surface).child(domain.clone()))
                            .child(div().text_color(theme.on_surface_variant).child(count.to_string()))
                    }))
                    .children((domains.len() > 6).then(|| {
                        div().body_small().text_color(theme.on_surface_variant).child(format!("et {} autres domaines", domains.len() - 6))
                    })),
            );
            let site = host.clone();
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().body_medium().child("Bloqueur et protections sur ce site"))
                            .child(div().truncate().body_small().text_color(theme.on_surface_variant).child(host)),
                    )
                    .child(switch("adblock-panel-site", !excepted, &theme).on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_adblock_exception(&site, cx);
                    }))),
            );
            panel = panel.children(self.render_blocked_windows(&theme, cx));
            let page = self.tabs[self.active].url.clone();
            let popups = self.popups_allowed(&page);
            let popup_page = page.clone();
            panel = panel.child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().body_medium().child("Autoriser ses fenêtres et onglets"))
                            .child(
                                div()
                                    .body_small()
                                    .text_color(theme.on_surface_variant)
                                    .child("Ceux des listes de publicités restent bloqués"),
                            ),
                    )
                    .child(switch("adblock-panel-popups", popups, &theme).on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_popup_site(&popup_page, cx);
                    }))),
            );
            // Filtrer plus : un élément choisi, cette page seule, ou tout le site.
            let site = host_of(&page).unwrap_or_default();
            let site_blocked = self.is_site_blocked(&site);
            let page_blocked = self.is_page_blocked(&page);
            let site_label = if site_blocked { format!("Débloquer {site}") } else { format!("Bloquer {site}") };
            let blocked_page = page.clone();
            let action = |id: &'static str, glyph: Icon, label: String| {
                let hover = theme.hover(theme.on_surface);
                div()
                    .id(id)
                    .h(sp(36.))
                    .px(sp(8.))
                    .flex()
                    .items_center()
                    .gap(sp(12.))
                    .rounded(shape::SMALL)
                    .body_medium()
                    .hover(move |style| style.bg(hover))
                    .child(icon(glyph, ic(18.), theme.primary))
                    .child(div().flex_1().min_w_0().truncate().child(label))
            };
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        action("adblock-panel-pick", Icon::ArrowSelectorTool, "Masquer un élément de la page…".to_owned())
                            .on_click(cx.listener(|this, _, window, cx| this.start_element_picker(window, cx))),
                    )
                    .children((!site_blocked).then(|| {
                        action(
                            "adblock-panel-page",
                            Icon::Block,
                            if page_blocked { "Débloquer cette page" } else { "Bloquer cette page" }.to_owned(),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.close_overlay(cx);
                            this.toggle_page_block(&blocked_page, cx);
                        }))
                    }))
                    .child(action("adblock-panel-block-site", Icon::Shield, site_label).on_click(cx.listener(move |this, _, _, cx| {
                        this.close_overlay(cx);
                        this.toggle_site_block(&site, cx);
                    }))),
            );
        }

        let list_count = settings.filter_lists.len();
        let lists_label = match list_count {
            0 => "Aucune liste active".to_owned(),
            1 => "1 liste active".to_owned(),
            n => format!("{n} listes actives"),
        };
        panel.child(
            div()
                .pt(sp(4.))
                .flex()
                .justify_between()
                .items_center()
                .child(div().body_small().text_color(theme.on_surface_variant).child(lists_label))
                .child(text_button("adblock-panel-settings", "Réglages", theme.primary).on_click(cx.listener(|this, _, window, cx| {
                    this.close_overlay(cx);
                    this.open_settings(Section::Blocker, window, cx);
                }))),
        )
    }

    /// Active ou coupe le bloqueur sur un site, puis recharge la page.
    pub(super) fn toggle_adblock_exception(&mut self, host: &str, cx: &mut Context<Self>) {
        let host = host.to_owned();
        self.update_settings(cx, |s| {
            if let Some(pos) = s.adblock_exceptions.iter().position(|e| *e == host) {
                s.adblock_exceptions.remove(pos);
            } else {
                s.adblock_exceptions.push(host.clone());
            }
        });
        self.send(ShellMsg::SetAdblockExceptions { hosts: self.settings().adblock_exceptions.clone() });
        self.send_privacy_settings();
        if self.tabs[self.active].content == TabContent::Web {
            self.reload(cx);
        }
    }

    // --- Menu « ⋮ » d'une fenêtre d'application web --------------------------

    /// Clic droit sur Actualiser.
    pub(super) fn reload_menu(&self, confirm: bool, position: Point<Pixels>) -> Vec<MenuEntry> {
        let tab = &self.tabs[self.active];
        let site = super::permissions::origin_of(&tab.url).filter(|origin| origin.starts_with("http"));
        if let (true, Some(origin)) = (confirm, site.clone()) {
            let host = super::host_of(&tab.url).unwrap_or_default();
            return vec![
                MenuEntry::Header(format!("Effacer les données de « {host} » ?").into()),
                MenuItem::new("Effacer (vous serez déconnecté de ce site)", move |this, _, cx| this.clear_site_data(origin.clone(), cx))
                    .icon(Icon::Delete)
                    .into(),
                MenuItem::new("Annuler", |_, _, _| {}).icon(Icon::Close).into(),
            ];
        }
        let mut entries: Vec<MenuEntry> = vec![
            MenuItem::new("Actualiser", |this, _, cx| this.reload(cx)).icon(Icon::Refresh).keys(self.key_label(Shortcut::Reload)).into(),
            MenuItem::new("Actualiser sans le cache", |this, _, cx| this.hard_reload(false, cx))
                .icon(Icon::Refresh)
                .keys(self.key_label(Shortcut::HardReload))
                .into(),
            MenuItem::new("Vider tout le cache et actualiser", |this, _, cx| this.hard_reload(true, cx)).icon(Icon::Delete).into(),
        ];
        if site.is_some() && self.settings().engine == crate::settings::EngineKind::System {
            entries.push(MenuEntry::Separator);
            entries.push(
                MenuItem::new("Effacer les cookies et données du site…", move |this, _, cx| {
                    this.open_overlay(OverlayKind::Reload { confirm: true }, position, gpui::Anchor::TopLeft, cx);
                })
                .icon(Icon::Delete)
                .into(),
            );
        }
        entries
    }

    pub(super) fn app_window_menu(&self, confirm: bool, position: Point<Pixels>) -> Vec<MenuEntry> {
        let Mode::App(app) = &self.mode else { return Vec::new() };
        let name = app.name.clone();
        if confirm {
            return vec![
                MenuEntry::Header(format!("Désinstaller « {name} » ?").into()),
                MenuItem::new("Désinstaller", |this, window, cx| this.uninstall_this_app(window, cx)).icon(Icon::Delete).into(),
                MenuItem::new("Annuler", |_, _, _| {}).icon(Icon::Close).into(),
            ];
        }
        let mut entries: Vec<MenuEntry> = vec![
            MenuItem::new("Ouvrir dans TitanFox", |this, _, cx| {
                let url = this.tabs[this.active].url.clone();
                crate::open_in_main_window(url, cx);
            })
            .icon(Icon::OpenInNew)
            .into(),
            MenuItem::new("Copier l'adresse", |this, _, cx| {
                let url = this.tabs[this.active].url.clone();
                this.copy_text(url, cx);
            })
            .icon(Icon::ContentCopy)
            .into(),
            self.translate_menu_item().into(),
        ];
        if super::edge::supported() {
            entries.push(
                MenuItem::new("Bord à bord", |this, _, cx| this.toggle_edge(cx))
                    .icon(Icon::Fullscreen)
                    .checked(self.edge_wanted())
                    .keys(self.key_label(Shortcut::EdgeToEdge))
                    .into(),
            );
        }
        entries.push(MenuEntry::Separator);
        let addons = self.addon_menu();
        if !addons.is_empty() {
            entries.extend(addons);
            entries.push(MenuEntry::Separator);
        }
        entries.push(
            MenuItem::new(format!("Désinstaller « {name} »…"), move |this, _, cx| {
                this.open_overlay(OverlayKind::AppWindow { confirm: true }, position, gpui::Anchor::TopRight, cx);
            })
            .icon(Icon::Delete)
            .into(),
        );
        entries
    }

    /// Désinstalle l'application de cette fenêtre (raccourcis compris) et ferme la fenêtre.
    fn uninstall_this_app(&mut self, window: &mut Window, _cx: &mut Context<Self>) {
        let Mode::App(app) = &self.mode else { return };
        let (id, name) = (app.id, app.name.clone());
        crate::apps::remove_shortcut(&self.profile.data_dir, id, &name);
        self.with_store(|store| store.remove_app(id));
        window.remove_window();
    }

    // --- Menu contextuel d'une extension épinglée ----------------------------

    pub(super) fn extension_item_menu(&self, id: String) -> Vec<MenuEntry> {
        let pinned = self.is_extension_pinned(&id);
        let (open_id, tab_id, pin_id) = (id.clone(), id.clone(), id);
        vec![
            MenuItem::new("Ouvrir", move |this, window, cx| {
                this.trigger_extension(&open_id, window.viewport_size().width - sp(100.), false, window, cx);
            })
            .icon(Icon::Extension)
            .into(),
            MenuItem::new("Ouvrir dans un onglet", move |this, window, cx| {
                this.trigger_extension(&tab_id, window.viewport_size().width - sp(100.), true, window, cx);
            })
            .icon(Icon::OpenInNew)
            .into(),
            MenuItem::new(if pinned { "Désépingler" } else { "Épingler" }, move |this, _, cx| {
                this.toggle_pin_extension(&pin_id, cx);
            })
            .icon(if pinned { Icon::KeepFill } else { Icon::Keep })
            .into(),
            MenuEntry::Separator,
            MenuItem::new("Gérer les extensions", |this, window, cx| {
                this.show_page(InternalPage::Extensions, window, cx);
            })
            .icon(Icon::Settings)
            .into(),
        ]
    }
}

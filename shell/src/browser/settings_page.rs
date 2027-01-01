//! Page des réglages : catégories dans un menu latéral, recherche, et pour
//! chaque bloc une section « Avancé » repliable.

use gpui::{AnyElement, ClickEvent, Context, Div, Hsla, SharedString, Stateful, Window, div, prelude::*, px, rgb};
use titanfox_ipc::Shortcut;

use super::{Browser, EngineState, UpdateStatus};
use crate::assets::Icon;
use crate::omnibox::InternalPage;
use crate::platform::{self, GpuPreference};
use crate::settings::{
    AddressBarWidth, BarVisibility, DarkModeMode, DarkModeSettings, EngineKind, FILTER_CATALOG,
    AfterClose, FingerprintLevel, SiteDarkMode, TabLayout, TabsSide, TrackingLevel, valid_filter_list_url,
};
use crate::theme::{
    ColorSource, Contrast, Density, SEED_PRESETS, Theme, ThemeMode, ThemeStyle, Typography, shape,
};
use crate::ui::{card, chip, divider, filled_button, icon, icon_button, segmented, setting_row, switch, text_button};

/// Une page de réglages. D'autres écrans ouvrent la leur avec
/// [`Browser::open_settings`].
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) enum Section {
    #[default]
    Startup,
    Search,
    Downloads,
    Shortcuts,
    Appearance,
    DarkMode,
    Bookmarks,
    Tabs,
    Pages,
    Reader,
    Translate,
    Shields,
    Blocker,
    Permissions,
    Network,
    Data,
    Passwords,
    Forms,
    Extensions,
    Addons,
    Apps,
    Memory,
    Rendering,
    Optimize,
    Engine,
    Sync,
    Profiles,
    Updates,
    Developer,
    About,
}

/// Une entrée du menu des réglages ; ses pages s'affichent dessous quand elle
/// est choisie.
struct Group {
    title: &'static str,
    icon: Icon,
    sections: &'static [(Section, &'static str)],
}

const GROUPS: &[Group] = &[
    Group {
        title: "Général",
        icon: Icon::Settings,
        sections: &[
            (Section::Startup, "Démarrage"),
            (Section::Search, "Recherche"),
            (Section::Downloads, "Téléchargements"),
            (Section::Shortcuts, "Raccourcis"),
        ],
    },
    Group {
        title: "Apparence",
        icon: Icon::Palette,
        sections: &[
            (Section::Appearance, "Thème"),
            (Section::DarkMode, "Mode sombre des sites"),
            (Section::Bookmarks, "Marque-pages"),
        ],
    },
    Group { title: "Onglets", icon: Icon::Tab, sections: &[(Section::Tabs, "Onglets")] },
    Group {
        title: "Navigation",
        icon: Icon::SwipeVertical,
        sections: &[(Section::Pages, "Affichage des pages"), (Section::Reader, "Mode lecture"), (Section::Translate, "Traduction")],
    },
    Group {
        title: "Confidentialité",
        icon: Icon::ShieldFill,
        sections: &[
            (Section::Shields, "Protections"),
            (Section::Blocker, "Bloqueur de publicités"),
            (Section::Permissions, "Autorisations des sites"),
            (Section::Network, "Réseau"),
            (Section::Data, "Données et cache"),
        ],
    },
    Group {
        title: "Mots de passe et cartes",
        icon: Icon::Key,
        sections: &[(Section::Passwords, "Mots de passe"), (Section::Forms, "Adresses et cartes")],
    },
    Group {
        title: "Extensions et addons",
        icon: Icon::Extension,
        sections: &[(Section::Extensions, "Extensions"), (Section::Addons, "Addons"), (Section::Apps, "Applications web")],
    },
    Group {
        title: "Performance",
        icon: Icon::Speed,
        sections: &[
            (Section::Memory, "Mémoire et énergie"),
            (Section::Rendering, "Graphismes"),
            (Section::Optimize, "Optimisation réseau"),
            (Section::Engine, "Moteur de rendu"),
        ],
    },
    Group {
        title: "Compte et profils",
        icon: Icon::AccountCircle,
        sections: &[(Section::Sync, "Synchronisation"), (Section::Profiles, "Profils")],
    },
    Group {
        title: "TitanFox",
        icon: Icon::Info,
        sections: &[(Section::Updates, "Mises à jour"), (Section::Developer, "Développeurs"), (Section::About, "À propos")],
    },
];

impl Group {
    fn has(&self, section: Section) -> bool {
        self.sections.iter().any(|(own, _)| *own == section)
    }
}

/// Un réglage : libellé, description et commande.
pub(super) struct Row {
    title: SharedString,
    description: SharedString,
    /// Mots supplémentaires pour la recherche.
    keywords: &'static str,
    control: Option<AnyElement>,
    /// La commande passe sous le libellé, sur toute la largeur.
    wide: bool,
}

/// Réglage « Décharger les onglets inactifs » (voir `sleep`).
#[cfg(target_os = "macos")]
const UNLOAD_DESCRIPTION: &str = "Un onglet déchargé libère sa mémoire et se recharge à la même position quand on y revient, \
    mais perd son historique précédent/suivant. Après ce délai si la mémoire manque, et au plus tôt après 2 heures sinon. \
    Jamais un onglet dont un formulaire est en cours.";
#[cfg(not(target_os = "macos"))]
const UNLOAD_DESCRIPTION: &str = "Un onglet déchargé libère sa mémoire et se recharge à la même position quand on y revient, \
    mais perd son historique précédent/suivant. Seulement quand la mémoire manque, après ce délai, le plus ancien d'abord ; \
    les autres restent suspendus. Jamais un onglet dont un formulaire est en cours.";

/// Réglage « Suspendre les onglets en arrière-plan ».
#[cfg(target_os = "macos")]
const SUSPEND_DESCRIPTION: &str =
    "Met en pause les vidéos et sons muets des onglets non visibles ; ils reprennent quand on y revient. La musique continue.";
#[cfg(not(target_os = "macos"))]
const SUSPEND_DESCRIPTION: &str = "Fige le processeur des onglets non visibles (hors audio) en gardant la page intacte : \
    position, formulaires et historique précédent/suivant.";

impl Row {
    pub(super) fn new(title: impl Into<SharedString>, description: impl Into<SharedString>) -> Self {
        Self { title: title.into(), description: description.into(), keywords: "", control: None, wide: false }
    }

    pub(super) fn keywords(mut self, keywords: &'static str) -> Self {
        self.keywords = keywords;
        self
    }

    pub(super) fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    pub(super) fn wide(mut self, control: impl IntoElement) -> Self {
        self.wide = true;
        self.control(control)
    }

    fn matches(&self, block: &str, query: &[String]) -> bool {
        let haystack = normalize(&format!("{block} {} {} {}", self.title, self.description, self.keywords));
        query.iter().all(|word| haystack.contains(word.as_str()))
    }
}

/// Un groupe de réglages, avec ses réglages détaillés repliés.
pub(super) struct Block {
    pub(super) id: &'static str,
    pub(super) title: &'static str,
    pub(super) rows: Vec<Row>,
    pub(super) advanced: Vec<Row>,
}

/// Minuscules sans accents, pour une recherche tolérante.
fn normalize(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'â' | 'ä' | 'á' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' | 'í' => 'i',
            'ô' | 'ö' | 'ó' => 'o',
            'ù' | 'û' | 'ü' | 'ú' => 'u',
            'ç' => 'c',
            'œ' => 'o',
            other => other,
        })
        .collect()
}

fn query_words(query: &str) -> Vec<String> {
    normalize(query).split_whitespace().map(str::to_owned).collect()
}

/// Taille lisible : « 12,3 Mo ».
pub(super) fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["o", "Ko", "Mo", "Go"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} o")
    } else {
        format!("{:.1} {}", value, UNITS[unit]).replace('.', ",")
    }
}

impl Browser {
    fn swatch(theme: &Theme, id: (&'static str, usize), color: Hsla, label: &'static str, selected: bool) -> Stateful<Div> {
        let ring = if selected { theme.primary } else { theme.surface_container_low };
        div()
            .id(id)
            .w(px(64.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(
                div().size(px(44.)).flex().items_center().justify_center().rounded_full().border_2().border_color(ring).child(
                    div()
                        .size(px(34.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(color)
                        .when(selected, |dot| dot.child(icon(Icon::Check, px(18.), gpui::white()))),
                ),
            )
            .child(div().label_medium().text_color(theme.on_surface_variant).child(label))
    }

    fn info_line(theme: &Theme, label: &'static str, value: String) -> Div {
        div()
            .flex()
            .gap(px(8.))
            .body_medium()
            .child(div().w(px(150.)).flex_none().text_color(theme.on_surface_variant).child(label))
            .child(div().flex_1().min_w_0().text_color(theme.on_surface).child(value))
    }

    /// Ouvre la page des réglages sur `section`.
    pub(super) fn open_settings(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.choose_section(section, window, cx);
        self.show_page(InternalPage::Settings, window, cx);
    }

    /// Affiche `section` et prépare ce qu'elle montre.
    fn choose_section(&mut self, section: Section, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_section = section;
        self.settings_scroll.set_offset(gpui::Point::default());
        self.settings_search.update(cx, |input, cx| input.set_text("", cx));
        match section {
            // Catalogue lu une première fois en ouvrant la page.
            Section::Addons => self.first_catalogue_read(window, cx),
            Section::Extensions => self.refresh_extensions(),
            Section::Sync => {
                if let Some(hub) = crate::sync::hub::hub(cx) {
                    hub.update(cx, |hub, cx| hub.refresh_account(cx));
                }
            },
            _ => {},
        }
        cx.notify();
    }

    fn section_blocks(&mut self, section: Section, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Vec<Block> {
        match section {
            Section::Startup => vec![self.startup_block(theme, cx)],
            Section::Search => vec![self.search_block(theme, cx)],
            Section::Downloads => vec![self.downloads_block(theme, cx)],
            Section::Shortcuts => self.shortcut_blocks(theme, cx),
            Section::Appearance => vec![self.appearance_block(theme, cx)],
            Section::DarkMode => vec![self.features_block(theme, cx)],
            Section::Bookmarks => vec![self.bookmarks_bar_block(theme, cx), self.bookmarks_block(theme, cx)],
            Section::Tabs => vec![self.tabs_block(theme, cx), self.tab_behavior_block(theme, cx)],
            Section::Pages => vec![self.navigation_block(theme, cx)],
            Section::Reader => vec![self.reader_block(theme, cx)],
            Section::Translate => vec![self.translate_block(theme, cx)],
            Section::Shields => vec![self.privacy_shields_block(theme, window, cx)],
            Section::Blocker => vec![self.blocker_block(theme, cx)],
            Section::Permissions => vec![self.permissions_block(theme, cx)],
            Section::Network => vec![self.network_block(theme, cx)],
            Section::Data => vec![self.data_block(theme, cx)],
            Section::Passwords => vec![self.passwords_block(theme, cx)],
            Section::Forms => vec![self.forms_block(theme, cx)],
            Section::Extensions => vec![self.extensions_block(theme, cx)],
            Section::Addons => vec![self.addons_block(theme, cx)],
            Section::Apps => vec![self.apps_block(theme, cx)],
            Section::Memory => vec![self.performance_memory_block(theme, window, cx)],
            Section::Rendering => vec![self.performance_render_block(theme, window, cx)],
            Section::Optimize => vec![self.optimize_block(theme, cx)],
            Section::Engine => vec![self.engine_block(theme, cx)],
            Section::Sync => self.sync_blocks(theme, window, cx),
            Section::Profiles => vec![self.profiles_block(theme, cx)],
            Section::Updates => vec![self.updates_block(theme, window, cx)],
            Section::Developer => self.developer_blocks(theme, cx),
            Section::About => vec![self.about_block(theme, cx)],
        }
    }

    fn appearance_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let mode = segmented(
            "theme-mode",
            &[(ThemeMode::System, "Système"), (ThemeMode::Light, "Clair"), (ThemeMode::Dark, "Sombre")],
            settings.theme_mode,
            theme,
            Self::setter(cx, |this, mode, window, cx| {
                this.update_settings(cx, |settings| settings.theme_mode = mode);
                this.apply_theme(window, cx);
            }),
        );

        let pick_color = Self::setter(cx, |this, color: ColorSource, window, cx| {
            this.update_settings(cx, |settings| settings.color = color);
            this.apply_theme(window, cx);
        });
        let system_accent = platform::accent_color().unwrap_or(crate::theme::BASELINE_SEED);
        let mut swatches = div().flex().flex_wrap().gap(px(4.)).child({
            let pick = pick_color.clone();
            Self::swatch(theme, ("swatch", 0), rgb(system_accent).into(), "Système", settings.color == ColorSource::System)
                .on_click(move |_, window, cx| pick(ColorSource::System, window, cx))
        });
        for (index, (label, seed)) in SEED_PRESETS.iter().copied().enumerate() {
            let pick = pick_color.clone();
            swatches = swatches.child(
                Self::swatch(theme, ("swatch", index + 1), rgb(seed).into(), label, settings.color == ColorSource::Seed(seed))
                    .on_click(move |_, window, cx| pick(ColorSource::Seed(seed), window, cx)),
            );
        }

        let pick_style = Self::setter(cx, |this, style: ThemeStyle, window, cx| {
            this.update_settings(cx, |settings| settings.style = style);
            this.apply_theme(window, cx);
        });
        let mut styles = div().flex().flex_wrap().gap(px(8.));
        for (index, (style, label)) in ThemeStyle::ALL.iter().copied().enumerate() {
            let pick = pick_style.clone();
            styles = styles.child(
                chip(("style", index), label, settings.style == style, theme)
                    .on_click(move |_, window, cx| pick(style, window, cx)),
            );
        }
        let contrast = segmented(
            "contrast",
            &Contrast::ALL,
            settings.contrast,
            theme,
            Self::setter(cx, |this, contrast, window, cx| {
                this.update_settings(cx, |settings| settings.contrast = contrast);
                this.apply_theme(window, cx);
            }),
        );
        let density = segmented(
            "density",
            &Density::ALL,
            settings.density,
            theme,
            Self::setter(cx, |this, density, window, cx| {
                this.update_settings(cx, |settings| settings.density = density);
                this.apply_theme(window, cx);
            }),
        );
        let bar_width = segmented(
            "address-bar-width",
            &AddressBarWidth::ALL,
            settings.address_bar_width,
            theme,
            Self::setter(cx, |this, width, _, cx| {
                this.update_settings(cx, |settings| settings.address_bar_width = width);
            }),
        );
        Block {
            id: "appearance",
            title: "Thème",
            rows: vec![
                Row::new("Thème", "Clair, sombre, ou comme le système.").keywords("mode nuit dark light").control(mode),
                Row::new("Densité", "Espacements et tailles de l'interface.")
                    .keywords("compact large taille espacement ultra")
                    .wide(density),
                Row::new("Largeur de la barre d'adresse", "Largeur maximale de la barre de recherche centrée en haut.")
                    .keywords("barre adresse recherche largeur max width omnibox")
                    .wide(bar_width),
                Row::new(
                    "Colorer les onglets selon la page",
                    "L'onglet actif, la barre d'outils et les favoris prennent une teinte légère du site. Priorité : couleur de la PWA, puis couleur dominante du favicon, puis couleur du site.",
                )
                .keywords("onglet couleur page theme-color teinte tab accent barre outils cadre")
                .control(switch("tab-theme-color", settings.tab_theme_color, theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.update_settings(cx, |s| s.tab_theme_color = !s.tab_theme_color);
                    },
                ))),
                Row::new("Couleur", "« Système » reprend la couleur d'accentuation du système.")
                    .keywords("accent dynamique material you")
                    .wide(swatches),
            ],
            advanced: vec![
                Row::new("Style de palette", "Manière de dériver les teintes de la couleur.").keywords("variante").wide(styles),
                Row::new("Contraste", "Renforce l'écart entre le texte et le fond.").keywords("accessibilite lisibilite").control(contrast),
            ],
        }
    }

    fn tabs_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let layout = segmented(
            "tab-layout",
            &[
                ((TabLayout::Horizontal, false), "En haut"),
                ((TabLayout::Horizontal, true), "Barre unique"),
                ((TabLayout::Vertical, false), "Sur le côté"),
            ],
            (settings.tab_layout, settings.tabs_in_toolbar && settings.tab_layout == TabLayout::Horizontal),
            theme,
            Self::setter(cx, |this, (layout, merged), _, cx| {
                this.update_settings(cx, |s| {
                    s.tab_layout = layout;
                    s.tabs_in_toolbar = merged;
                });
            }),
        );
        let merged = settings.tabs_in_toolbar && settings.tab_layout == TabLayout::Horizontal;
        let side = segmented(
            "tabs-side",
            &[(TabsSide::Left, "À gauche"), (TabsSide::Right, "À droite")],
            settings.tabs_side,
            theme,
            Self::setter(cx, |this, side, _, cx| this.update_settings(cx, |s| s.tabs_side = side)),
        );
        let share = segmented(
            "tabs-share",
            &[(30u8, "30 %"), (45, "45 %"), (60, "60 %"), (75, "75 %")],
            settings.tabs_share,
            theme,
            Self::setter(cx, |this, share, _, cx| this.update_settings(cx, |s| s.tabs_share = share)),
        );
        let hibernate = segmented(
            "hibernate",
            &[(0u32, "Jamais"), (15, "15 min"), (30, "30 min"), (60, "1 h"), (240, "4 h")],
            settings.hibernate_after_minutes,
            theme,
            Self::setter(cx, |this, minutes, _, cx| this.update_settings(cx, |s| s.hibernate_after_minutes = minutes)),
        );
        Block {
            id: "tabs",
            title: "Onglets",
            rows: [
                Some(
                    Row::new("Disposition", "Au-dessus de la barre d'adresse, sur la même ligne qu'elle, ou en colonne sur le côté.")
                        .keywords("vertical horizontal rail barre unique fusion meme ligne compact")
                        .wide(layout),
                ),
                merged.then(|| {
                    Row::new("Barre unique : côté des onglets", "L'adresse et ses boutons occupent l'autre côté.")
                        .keywords("gauche droite")
                        .control(side)
                }),
                merged.then(|| {
                    Row::new("Barre unique : place des onglets", "Se règle aussi en glissant la séparation dans la barre.")
                        .keywords("largeur partage")
                        .control(share)
                }),
                super::edge::supported().then(|| {
                    Row::new(
                        "Bord à bord",
                        "Tout l'écran pour TitanFox : les onglets prennent la place de la barre des menus, autour de l'encoche, avec \
                         l'heure et la batterie (⌃⌘E). L'adresse les y rejoint avec la disposition « Barre unique ».",
                    )
                    .keywords("encoche notch plein ecran hauteur barre des menus dock mac")
                    .control(switch("edge-to-edge", settings.edge_to_edge, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.toggle_edge(cx),
                    )))
                }),
                super::edge::supported().then(|| {
                    Row::new(
                        "Bord à bord : garder le Dock",
                        "La fenêtre s'arrête au bord du Dock. Sinon, il est caché tant que TitanFox est devant, et la page gagne sa place.",
                    )
                    .keywords("barre des applications encoche mac cacher afficher")
                    .control(switch("edge-keep-dock", settings.edge_keep_dock, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.set_edge_dock(!this.settings().edge_keep_dock, cx),
                    )))
                }),
                Some(Row::new("Rouvrir les onglets au démarrage", "Les onglets reviennent en veille et se chargent quand on les affiche.")
                    .keywords("session restaurer")
                    .control(switch("restore-session", settings.restore_session, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.restore_session = !s.restore_session),
                    )))),
            ]
            .into_iter()
            .flatten()
            .collect(),
            advanced: vec![
                Row::new("Décharger les onglets inactifs", UNLOAD_DESCRIPTION)
                    .keywords("hiberner memoire veille decharger")
                    .wide(hibernate),
                Row::new("Rail réduit aux icônes", "Avec les onglets sur le côté.").keywords("compact").control(
                    switch("rail-collapsed", settings.rail_collapsed, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.rail_collapsed = !s.rail_collapsed),
                    )),
                ),
            ],
        }
    }

    /// Ce que font les onglets : au survol, à la fermeture.
    fn tab_behavior_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let tab_hover = segmented(
            "tab-hover",
            &[(crate::settings::TabHover::Card, "Carte d'aperçu"), (crate::settings::TabHover::Tooltip, "Infobulle")],
            settings.tab_hover,
            theme,
            Self::setter(cx, |this, hover, _, cx| this.update_settings(cx, |s| s.tab_hover = hover)),
        );
        let after_close = segmented(
            "tab-after-close",
            &[(AfterClose::LastUsed, "Dernier utilisé"), (AfterClose::Left, "Celui d'avant"), (AfterClose::Right, "Celui d'après")],
            settings.after_close,
            theme,
            Self::setter(cx, |this, after, _, cx| this.update_settings(cx, |s| s.after_close = after)),
        );
        Block {
            id: "tab-behavior",
            title: "Survol et fermeture",
            rows: vec![
                Row::new(
                    "Après la fermeture d'un onglet",
                    "L'onglet affiché ensuite : le dernier que vous regardiez, celui de gauche ou celui de droite (au-dessus ou au-dessous sur le côté).",
                )
                .keywords("fermer fermeture suivant precedent gauche droite retour dernier utilise")
                .wide(after_close),
                Row::new(
                    "Survol des onglets",
                    "Carte d'aperçu tout de suite (page, mémoire, processeur), ou infobulle du titre après un court délai.",
                )
                .keywords("survol infobulle apercu carte onglet memoire processeur cpu ram")
                .control(tab_hover),
                Row::new("Croix des onglets seulement au survol", "Le titre va jusqu'au bout de l'onglet ; la croix apparaît sous la souris.")
                    .keywords("croix fermer onglet survol titre")
                    .control(switch("tab-close-on-hover", settings.tab_close_on_hover, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.tab_close_on_hover = !s.tab_close_on_hover),
                    ))),
            ],
            advanced: vec![
                Row::new("Carte des onglets : aperçu de la page", "Image de la page, prise quand l'onglet est affiché.")
                    .keywords("apercu image miniature onglet")
                    .control(switch("tab-hover-preview", settings.tab_hover_preview, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.tab_hover_preview = !s.tab_hover_preview),
                    ))),
                Row::new(
                    "Carte des onglets : mémoire et processeur",
                    "Ressources du processus de la page (moteur WebView2) ; plusieurs onglets d'un même site peuvent le partager.",
                )
                .keywords("memoire ram processeur cpu onglet")
                .control(switch("tab-hover-resources", settings.tab_hover_resources, theme).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.tab_hover_resources = !s.tab_hover_resources),
                ))),
            ],
        }
    }

    fn engine_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let status = match (&self.engine_state, &self.engine_name) {
            (EngineState::Ready, Some(name)) => format!("En service : {name}."),
            (EngineState::Ready, None) | (EngineState::Starting, _) => "Démarrage du moteur…".to_owned(),
            (EngineState::Failed(reason), _) => format!("Le moteur s'est arrêté : {reason}"),
        };
        let choice = segmented(
            "engine-kind",
            &EngineKind::ALL,
            settings.engine,
            theme,
            Self::setter(cx, |this, kind, window, cx| this.switch_engine(kind, window, cx)),
        );
        let card = |title: &'static str, lines: [&'static str; 4], selected: bool| {
            let mut card = div()
                .flex_1()
                .min_w(px(220.))
                .p(px(14.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(shape::MEDIUM)
                .border_1()
                .border_color(if selected { theme.primary } else { theme.outline_variant })
                .child(div().title_small().text_color(if selected { theme.primary } else { theme.on_surface }).child(title));
            for line in lines {
                card = card.child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .body_small()
                        .text_color(theme.on_surface_variant)
                        .child(div().mt(px(6.)).size(px(4.)).flex_none().rounded_full().bg(theme.outline))
                        .child(div().flex_1().child(line)),
                );
            }
            card
        };
        let comparison = div()
            .flex()
            .flex_wrap()
            .gap(px(12.))
            .child(card(
                "Servo",
                [
                    "Moteur libre en Rust, embarqué avec TitanFox.",
                    "Léger, rapide à démarrer, indépendant du système.",
                    "Encore jeune : certains sites s'affichent mal.",
                    "Menus, listes et inspecteur dessinés par TitanFox.",
                ],
                settings.engine == EngineKind::Servo,
            ))
            .child(card(
                "WebView du système",
                [
                    "WebView2 : le moteur Chromium d'Edge, fourni par Windows.",
                    "Compatible avec quasiment tous les sites (vidéo, visio…).",
                    "Plus gourmand en mémoire ; mis à jour par Windows.",
                    "Outils de développement d'Edge (F12), extensions possibles.",
                ],
                settings.engine == EngineKind::System,
            ));
        let user_agent = self.user_agent_row(&settings, theme, cx);
        Block {
            id: "engine",
            title: "Moteur de rendu",
            rows: vec![
                Row::new("Moteur des pages", status)
                    .keywords("servo webview webview2 edge chromium compatibilite moteur rendu")
                    .wide(choice),
                Row::new("Différences", "Le changement est immédiat : les onglets ouverts se rechargent dans le nouveau moteur.")
                    .keywords("comparaison")
                    .wide(comparison),
                user_agent,
            ],
            advanced: vec![
                Row::new(
                    "Paiements sur le Web (expérimental)",
                    "Active l'API Payment Request de Chromium dans WebView2 (Google Pay…, quand un site le propose). \
                     Microsoft ne la documente pas pour WebView2 : elle peut être présente sans que le paiement \
                     s'ouvre. Redémarre le moteur.",
                )
                .keywords("paiement payment request google pay web payments")
                .control(switch("web-payments", settings.web_payments, theme).on_click(cx.listener(
                    |this, _: &ClickEvent, window, cx| {
                        this.update_settings(cx, |s| s.web_payments = !s.web_payments);
                        if this.settings().engine == EngineKind::System {
                            this.restart_engine(window, cx);
                        }
                    },
                ))),
                Row::new(
                    "Données des sites",
                    "Chaque moteur garde ses propres cookies, connexions et stockage : après un changement, \
                     il faut se reconnecter aux sites. Marque-pages, historique et session sont communs.",
                )
                .keywords("cookies connexion session"),
            ],
        }
    }

    /// Navigateur annoncé aux sites : préréglages et texte personnalisé.
    fn user_agent_row(&mut self, settings: &crate::settings::Settings, theme: &Theme, cx: &mut Context<Self>) -> Row {
        use titanfox_ipc::UserAgentPreset;
        let pick = Self::setter(cx, |this, preset: UserAgentPreset, _, cx| {
            this.update_settings(cx, |s| s.user_agent = preset);
            this.send_user_agent();
        });
        let mut presets = div().flex().flex_wrap().gap(px(8.));
        for (index, preset) in UserAgentPreset::ALL.into_iter().enumerate() {
            let pick = pick.clone();
            presets = presets.child(
                chip(("user-agent", index), preset.label(), settings.user_agent == preset, theme)
                    .on_click(move |_, window, cx| pick(preset, window, cx)),
            );
        }
        let description = match settings.user_agent {
            UserAgentPreset::Chrome | UserAgentPreset::Edge if cfg!(target_os = "macos") => {
                "Déconseillé sur Mac : TitanFox y a le moteur de Safari, et des sites comme Google Drive se figent \
                 quand ils croient parler à Chrome. Pris en compte au prochain chargement des pages."
            },
            UserAgentPreset::Safari if cfg!(target_os = "macos") => {
                "Recommandé sur Mac : c'est le moteur de TitanFox, les sites envoient donc des pages prévues pour lui. \
                 Pris en compte au prochain chargement des pages."
            },
            UserAgentPreset::Chrome => {
                "Les sites voient Google Chrome, le navigateur le plus répandu : le mieux accepté \
                 (connexions, sites « réservés à Chrome »). Pris en compte au prochain chargement des pages."
            },
            UserAgentPreset::Edge => "Les sites voient Microsoft Edge. Pris en compte au prochain chargement des pages.",
            UserAgentPreset::Firefox => {
                "Les sites voient Firefox : certains servent alors des pages prévues pour lui, \
                 qui peuvent moins bien s'afficher. Pris en compte au prochain chargement des pages."
            },
            UserAgentPreset::Safari => {
                "Les sites voient Safari sur Mac : certains servent alors des pages prévues pour lui, \
                 qui peuvent moins bien s'afficher. Pris en compte au prochain chargement des pages."
            },
            UserAgentPreset::Engine => {
                "Les sites voient le moteur tel quel (WebView2, WebKit…) ; certains refusent alors la \
                 connexion (« navigateur non sécurisé »)."
            },
            UserAgentPreset::Custom => "Agent utilisateur complet, envoyé tel quel ; vide : celui du moteur.",
        };
        let mut control = div().w_full().flex().flex_col().gap(px(10.)).child(presets);
        if settings.user_agent == UserAgentPreset::Custom {
            control = control.child(
                div()
                    .h(px(40.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .rounded(shape::SMALL)
                    .bg(theme.surface_container_high)
                    .text_color(theme.on_surface)
                    .child(self.user_agent_input.clone()),
            );
        }
        Row::new("Navigateur annoncé aux sites", description)
            .keywords("user agent useragent agent utilisateur chrome firefox safari edge navigateur simuler")
            .wide(control)
    }

    fn navigation_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let default_zoom = segmented(
            "default-zoom",
            &[(0.75f32, "75 %"), (0.9, "90 %"), (1.0, "100 %"), (1.1, "110 %"), (1.25, "125 %"), (1.5, "150 %")],
            settings.default_zoom,
            theme,
            Self::setter(cx, |this, zoom, _, cx| {
                this.update_settings(cx, |s| s.default_zoom = zoom);
                this.refresh_zooms();
            }),
        );
        let remembered = self.store.as_ref().map_or(0, |store| store.site_zoom_count());
        let forget = text_button("forget-zooms", "Tout oublier", theme.primary).on_click(cx.listener(
            |this, _: &ClickEvent, _, cx| {
                this.with_store(|store| store.clear_site_zooms());
                this.refresh_zooms();
                cx.notify();
            },
        ));
        Block {
            id: "navigation",
            title: "Défilement et affichage des pages",
            rows: vec![
                Row::new("Zoom par défaut", "Taille des pages sans zoom propre. Ctrl+molette zoome aussi la page.")
                    .keywords("zoom taille agrandir texte")
                    .wide(default_zoom),
                Row::new(
                    "Mémoriser le zoom de chaque site",
                    if remembered == 0 {
                        "Un site retrouve le zoom choisi la dernière fois.".to_owned()
                    } else {
                        format!("Un site retrouve le zoom choisi la dernière fois. {remembered} site(s) enregistré(s).")
                    },
                )
                .keywords("zoom site")
                .control(
                    div().flex().items_center().gap(px(8.)).children((remembered > 0).then_some(forget)).child(
                        switch("zoom-per-site", settings.zoom_per_site, theme).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.update_settings(cx, |s| s.zoom_per_site = !s.zoom_per_site);
                                this.refresh_zooms();
                            },
                        )),
                    ),
                ),
                Row::new(
                "Défilement fluide",
                "Un cran de molette fait glisser la page au lieu de la faire sauter.",
            )
            .keywords("smooth scroll molette defilement")
            .control(switch("smooth-scrolling", settings.smooth_scrolling, theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.update_settings(cx, |s| s.smooth_scrolling = !s.smooth_scrolling);
                    let enabled = this.settings().smooth_scrolling;
                    this.send(titanfox_ipc::ShellMsg::SetSmoothScrolling { enabled });
                },
            ))),
            ],
            advanced: vec![Row::new(
                "Corriger la couleur des icônes des sites",
                "Servo dessine les icônes SVG sans les styles de la page : elles peuvent sortir noires \
                 (invisibles sur un thème sombre). Ce correctif recopie leurs couleurs ; il s'applique aux pages ouvertes ensuite.",
            )
            .keywords("svg icone couleur compatibilite youtube")
            .control(switch("svg-color-fix", settings.svg_color_fix, theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| {
                    this.update_settings(cx, |s| s.svg_color_fix = !s.svg_color_fix);
                    let svg_colors = this.settings().svg_color_fix;
                    this.send(titanfox_ipc::ShellMsg::SetCompatFixes { svg_colors });
                },
            )))],
        }
    }

    /// Bloc Boucliers et protections anti-pistage (façon Brave Shields).
    fn privacy_shields_block(&mut self, theme: &Theme, _window: &mut Window, cx: &mut Context<Self>) -> Block {
        const COOKIE_LIST_URL: &str = "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt";
        const ANNOYANCE_LIST_URL: &str = "https://secure.fanboy.co.nz/fanboy-annoyance.txt";
        const UBLOCK_PRIVACY_URL: &str = "https://ublockorigin.github.io/uAssets/filters/privacy.txt";
        const PETER_LOWE_URL: &str =
            "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=1&mimetype=plaintext";

        let settings = self.settings().clone();
        let p = &settings.privacy;
        let cookie_banners_on = settings.filter_lists.iter().any(|u| u == COOKIE_LIST_URL);
        let annoyances_on = settings.filter_lists.iter().any(|u| u == ANNOYANCE_LIST_URL);

        let presets = div()
            .flex()
            .flex_wrap()
            .gap(px(8.))
            .child(
                chip("privacy-preset-std", "Standard", p.tracking_prevention == TrackingLevel::Basic && p.fingerprint_protection == FingerprintLevel::Off, theme)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.update_settings(cx, |s| {
                            s.privacy.tracking_prevention = TrackingLevel::Basic;
                            s.privacy.fingerprint_protection = FingerprintLevel::Off;
                            s.privacy.strip_tracking_params = true;
                            s.privacy.upgrade_https = false;
                            s.privacy.send_gpc = true;
                            s.privacy.send_dnt = false;
                            s.privacy.strict_referrer = false;
                            s.privacy.block_third_party_cookies = false;
                            s.privacy.block_third_party_scripts = false;
                            s.privacy.block_beacons = false;
                        });
                        this.send_privacy_settings();
                        this.notice = Some("Profil de confidentialité « Standard » appliqué.".into());
                    })),
            )
            .child(
                chip(
                    "privacy-preset-bal",
                    "Équilibré (recommandé)",
                    p.tracking_prevention == TrackingLevel::Balanced && p.fingerprint_protection == FingerprintLevel::Standard && !p.block_third_party_scripts,
                    theme,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| {
                        s.adblock_enabled = true;
                        s.privacy.tracking_prevention = TrackingLevel::Balanced;
                        s.privacy.fingerprint_protection = FingerprintLevel::Standard;
                        s.privacy.strip_tracking_params = true;
                        s.privacy.upgrade_https = true;
                        s.privacy.send_gpc = true;
                        s.privacy.send_dnt = true;
                        s.privacy.strict_referrer = true;
                        s.privacy.block_third_party_cookies = false;
                        s.privacy.block_third_party_scripts = false;
                        s.privacy.block_beacons = true;
                        if !s.filter_lists.iter().any(|u| u == COOKIE_LIST_URL) {
                            s.filter_lists.push(COOKIE_LIST_URL.into());
                        }
                    });
                    this.send_privacy_settings();
                    this.send_adblock_settings();
                    this.notice = Some("Profil « Équilibré » appliqué (anti-pistage, HTTPS-First, anti-empreinte, GPC).".into());
                })),
            )
            .child(
                chip(
                    "privacy-preset-strict",
                    "Agressif (style Brave Strict)",
                    p.tracking_prevention == TrackingLevel::Strict && p.fingerprint_protection == FingerprintLevel::Strict,
                    theme,
                )
                .on_click(cx.listener(|this, _, window, cx| {
                    let webrtc_changed = !this.settings().privacy.block_webrtc_leak;
                    this.update_settings(cx, |s| {
                        s.adblock_enabled = true;
                        s.privacy.tracking_prevention = TrackingLevel::Strict;
                        s.privacy.fingerprint_protection = FingerprintLevel::Strict;
                        s.privacy.strip_tracking_params = true;
                        s.privacy.upgrade_https = true;
                        s.privacy.send_gpc = true;
                        s.privacy.send_dnt = true;
                        s.privacy.strict_referrer = true;
                        s.privacy.block_third_party_cookies = true;
                        s.privacy.block_beacons = true;
                        s.privacy.block_webrtc_leak = true;
                        for url in [COOKIE_LIST_URL, ANNOYANCE_LIST_URL, UBLOCK_PRIVACY_URL, PETER_LOWE_URL] {
                            if !s.filter_lists.iter().any(|u| u == url) {
                                s.filter_lists.push(url.into());
                            }
                        }
                    });
                    this.send_privacy_settings();
                    this.send_adblock_settings();
                    if webrtc_changed && this.settings().engine == EngineKind::System {
                        this.restart_engine(window, cx);
                    }
                    this.notice = Some("Protection maximale activée (listes traqueurs/cookies/nuisances, empreinte stricte, WebRTC protégé).".into());
                })),
            );

        let tracking = segmented(
            "tracking-level",
            &[
                (TrackingLevel::Off, "Désactivée"),
                (TrackingLevel::Basic, "Basique"),
                (TrackingLevel::Balanced, "Équilibrée"),
                (TrackingLevel::Strict, "Stricte"),
            ],
            p.tracking_prevention,
            theme,
            Self::setter(cx, |this, level, _, cx| {
                this.update_settings(cx, |s| s.privacy.tracking_prevention = level);
                this.send_privacy_settings();
            }),
        );

        let fingerprint = segmented(
            "fingerprint-level",
            &[
                (FingerprintLevel::Off, "Désactivée"),
                (FingerprintLevel::Standard, "Standard"),
                (FingerprintLevel::Strict, "Stricte"),
            ],
            p.fingerprint_protection,
            theme,
            Self::setter(cx, |this, level, _, cx| {
                this.update_settings(cx, |s| s.privacy.fingerprint_protection = level);
                this.send_privacy_settings();
            }),
        );

        Block {
            id: "privacy-shields",
            title: "Boucliers et anti-pistage (style Brave)",
            rows: vec![
                Row::new("Profil de protection rapide", "Applique en un clic un ensemble cohérent de protections contre les traqueurs.")
                    .keywords("brave shield bouclier strict agressif equilibre protection")
                    .wide(presets),
                Row::new(
                    "Prévention du pistage intégrée",
                    "Bloque les traqueurs connus et le suivi inter-sites directement au niveau du moteur.",
                )
                .keywords("traqueur tracker pistage prevention cookies")
                .wide(tracking),
                Row::new(
                    "Protection contre l'empreinte numérique (Anti-fingerprinting)",
                    "Brouille les empreintes Canvas, WebGL, AudioContext et normalise les informations matérielles (CPU, RAM).",
                )
                .keywords("fingerprint empreinte canvas webgl audio brave vie privee")
                .wide(fingerprint),
                Row::new(
                    "Mise à niveau HTTPS automatique (HTTPS-First)",
                    "Passe automatiquement les liens http:// en https:// (sauf adresses locales) avec repli sécurisé en cas d'échec.",
                )
                .keywords("https chiffrement securite upgrade ssl tls")
                .control(switch("privacy-https", p.upgrade_https, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| s.privacy.upgrade_https = !s.privacy.upgrade_https);
                    this.send_privacy_settings();
                }))),
                Row::new(
                    "Nettoyer les paramètres de suivi dans les URLs",
                    "Retire automatiquement utm_*, fbclid, gclid, si, igshid, mc_eid… lors de l'ouverture des liens.",
                )
                .keywords("utm fbclid gclid url parametres nettoyage query strip")
                .control(switch("privacy-strip-params", p.strip_tracking_params, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.update_settings(cx, |s| s.privacy.strip_tracking_params = !s.privacy.strip_tracking_params);
                        this.send_privacy_settings();
                    },
                ))),
                Row::new(
                    "Global Privacy Control (Sec-GPC) et Ne pas pister (DNT)",
                    "Signale juridiquement aux sites votre refus de vente et de partage de vos données.",
                )
                .keywords("gpc dnt do not track rgpd en-tete header")
                .control(switch("privacy-gpc", p.send_gpc, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| {
                        let next = !s.privacy.send_gpc;
                        s.privacy.send_gpc = next;
                        s.privacy.send_dnt = next;
                    });
                    this.send_privacy_settings();
                }))),
                Row::new(
                    "Bloquer les bandeaux de cookies",
                    "Active la liste EasyList Cookie pour masquer automatiquement les fenêtres de consentement.",
                )
                .keywords("cookies bandeau consentement rgpd popup")
                .control(switch("privacy-cookie-banners", cookie_banners_on, theme).on_click(cx.listener(
                    |this, _, _, cx| this.toggle_filter_list(COOKIE_LIST_URL, cx),
                ))),
                Row::new(
                    "Bloquer les widgets sociaux et nuisances",
                    "Active Fanboy Annoyances (boutons de partage traqueurs, popups d'inscription, widgets tiers).",
                )
                .keywords("social facebook twitter widget popup nuisances fanboy")
                .control(switch("privacy-annoyances", annoyances_on, theme).on_click(cx.listener(
                    |this, _, _, cx| this.toggle_filter_list(ANNOYANCE_LIST_URL, cx),
                ))),
            ],
            advanced: vec![
                Row::new(
                    "Référent strict entre sites",
                    "N'envoie que le nom de domaine (sans le chemin complet de la page) aux requêtes vers d'autres sites.",
                )
                .keywords("referer referent origine inter-sites")
                .control(switch("privacy-referer", p.strict_referrer, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| s.privacy.strict_referrer = !s.privacy.strict_referrer);
                    this.send_privacy_settings();
                }))),
                Row::new(
                    "Bloquer les balises de télémétrie (sendBeacon et ping)",
                    "Coupe les pings silencieux envoyés en arrière-plan lorsque vous quittez une page ou cliquez un lien.",
                )
                .keywords("beacon ping telemetrie analytics")
                .control(switch("privacy-beacons", p.block_beacons, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| s.privacy.block_beacons = !s.privacy.block_beacons);
                    this.send_privacy_settings();
                }))),
                Row::new(
                    "Bloquer les cookies tiers",
                    "Supprime les cookies sur les sous-requêtes inter-sites et renforce la prévention du pistage.",
                )
                .keywords("cookies tiers third-party cross-site")
                .control(switch("privacy-3p-cookies", p.block_third_party_cookies, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.update_settings(cx, |s| s.privacy.block_third_party_cookies = !s.privacy.block_third_party_cookies);
                        this.send_privacy_settings();
                    },
                ))),
                Row::new(
                    "Bloquer les scripts tiers (mode strict)",
                    "Bloque les scripts JavaScript provenant d'autres domaines (sauf sur vos sites autorisés). Peut casser certains lecteurs ou paiements.",
                )
                .keywords("script javascript tiers strict noscript")
                .control(switch("privacy-3p-scripts", p.block_third_party_scripts, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.update_settings(cx, |s| s.privacy.block_third_party_scripts = !s.privacy.block_third_party_scripts);
                        this.send_privacy_settings();
                    },
                ))),
                Row::new(
                    "Protection contre les fuites d'IP WebRTC",
                    "Empêche les sites de découvrir votre adresse IP locale via WebRTC (utile avec un VPN ; redémarre le moteur).",
                )
                .keywords("webrtc ip vpn fuite leak udp")
                .control(switch("privacy-webrtc", p.block_webrtc_leak, theme).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.update_settings(cx, |s| s.privacy.block_webrtc_leak = !s.privacy.block_webrtc_leak);
                        this.send_privacy_settings();
                        if this.settings().engine == EngineKind::System {
                            this.restart_engine(window, cx);
                        }
                    },
                ))),
                Row::new(
                    "Vider le cache des pages à la fermeture",
                    "Efface automatiquement le cache HTTP lorsque vous fermez TitanFox.",
                )
                .keywords("cache fermeture effacer nettoyer")
                .control(switch("privacy-clear-exit", settings.clear_cache_on_exit, theme).on_click(cx.listener(
                    |this, _, _, cx| this.update_settings(cx, |s| s.clear_cache_on_exit = !s.clear_cache_on_exit),
                ))),
            ],
        }
    }

    /// Onglet Features : module Mode sombre intelligent (style Dark Reader) et protection anti-flashs blancs.
    fn features_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let dm = self.settings().dark_mode.clone();
        let now_min = super::dark_mode::current_day_minutes();
        let active_now = dm.is_active_at(now_min);
        let in_schedule = dm.schedule_enabled && dm.is_in_schedule(now_min);

        let master_desc = if dm.enabled {
            format!("Actif en mode {} · {} site(s) mémorisé(s).", dm.mode.label(), dm.sites.len())
        } else if in_schedule {
            format!(
                "Actif automatiquement par horaire ({} – {}) · mode {}.",
                DarkModeSettings::format_time(dm.schedule_start_minutes),
                DarkModeSettings::format_time(dm.schedule_end_minutes),
                dm.mode.label()
            )
        } else if dm.schedule_enabled {
            format!(
                "En veille — s'activera automatiquement à {} (jusqu'à {}).",
                DarkModeSettings::format_time(dm.schedule_start_minutes),
                DarkModeSettings::format_time(dm.schedule_end_minutes)
            )
        } else {
            "Passe automatiquement les sites clairs en thème sombre sans ralentir la navigation. Accessible via l'icône lune à côté du bouclier.".into()
        };

        let mut mode_chips = div().flex().flex_wrap().gap(px(8.));
        for (idx, (mode, label)) in DarkModeMode::ALL.iter().copied().enumerate() {
            mode_chips = mode_chips.child(chip(("dm-cfg-mode", idx), label, dm.mode == mode, theme).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.update_settings(cx, |s| s.dark_mode.mode = mode);
                    this.send_dark_mode_settings();
                },
            )));
        }
        let mode_picker = div()
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(mode_chips)
            .child(div().body_small().text_color(theme.on_surface_variant).child(dm.mode.description()));

        // Sélecteur d'horaire d'auto-activation (début et fin par pas de 30 min).
        let time_stepper = |id: &'static str, label: &'static str, minutes: u16, is_start: bool, cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().body_small().text_color(theme.on_surface_variant).child(label))
                .child(
                    icon_button((id, 0usize), Icon::Minimize, theme).size(px(28.)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.update_settings(cx, |s| {
                                let target = if is_start {
                                    &mut s.dark_mode.schedule_start_minutes
                                } else {
                                    &mut s.dark_mode.schedule_end_minutes
                                };
                                *target = (*target + 1440 - 30) % 1440;
                            });
                            this.send_dark_mode_settings();
                        },
                    )),
                )
                .child(
                    div()
                        .px(px(10.))
                        .h(px(28.))
                        .flex()
                        .items_center()
                        .rounded(shape::SMALL)
                        .bg(theme.surface_container_highest)
                        .label_large()
                        .text_color(theme.on_surface)
                        .child(DarkModeSettings::format_time(minutes)),
                )
                .child(
                    icon_button((id, 1usize), Icon::Add, theme).size(px(28.)).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.update_settings(cx, |s| {
                                let target = if is_start {
                                    &mut s.dark_mode.schedule_start_minutes
                                } else {
                                    &mut s.dark_mode.schedule_end_minutes
                                };
                                *target = (*target + 30) % 1440;
                            });
                            this.send_dark_mode_settings();
                        },
                    )),
                )
        };

        let schedule_controls = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(16.))
            .child(time_stepper("dm-sched-start", "Début :", dm.schedule_start_minutes, true, cx))
            .child(time_stepper("dm-sched-end", "Fin :", dm.schedule_end_minutes, false, cx))
            .child(
                div()
                    .px(px(10.))
                    .h(px(26.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(if active_now && dm.schedule_enabled {
                        theme.secondary_container
                    } else {
                        theme.surface_container_highest
                    })
                    .label_small()
                    .text_color(if active_now && dm.schedule_enabled {
                        theme.on_secondary_container
                    } else {
                        theme.on_surface_variant
                    })
                    .child(if !dm.schedule_enabled {
                        "Horaire inactif"
                    } else if in_schedule {
                        "Actif en ce moment"
                    } else {
                        "Hors plage horaire"
                    }),
            );

        // Steppers visuels globaux (luminosité, contraste, sépia, gris).
        let visual_stepper = |id: &'static str,
                              label: &'static str,
                              value: u8,
                              min: u8,
                              max: u8,
                              step: u8,
                              apply: fn(&mut DarkModeSettings, u8),
                              cx: &mut Context<Self>| {
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.))
                .child(div().body_medium().text_color(theme.on_surface).child(label))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(icon_button((id, 0usize), Icon::Minimize, theme).size(px(28.)).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let next = value.saturating_sub(step).max(min);
                                this.update_settings(cx, |s| apply(&mut s.dark_mode, next));
                                this.send_dark_mode_settings();
                            },
                        )))
                        .child(div().w(px(52.)).text_center().label_large().child(format!("{value} %")))
                        .child(icon_button((id, 1usize), Icon::Add, theme).size(px(28.)).on_click(cx.listener(
                            move |this, _, _, cx| {
                                let next = value.saturating_add(step).min(max);
                                this.update_settings(cx, |s| apply(&mut s.dark_mode, next));
                                this.send_dark_mode_settings();
                            },
                        ))),
                )
        };

        let visuals = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(visual_stepper("dm-g-br", "Luminosité", dm.brightness, 60, 140, 5, |d, v| d.brightness = v, cx))
            .child(visual_stepper("dm-g-ct", "Contraste", dm.contrast, 70, 140, 5, |d, v| d.contrast = v, cx))
            .child(visual_stepper("dm-g-sp", "Sépia (chaleur nocturne)", dm.sepia, 0, 80, 10, |d, v| d.sepia = v, cx))
            .child(visual_stepper("dm-g-gr", "Nuances de gris", dm.grayscale, 0, 100, 10, |d, v| d.grayscale = v, cx))
            .child(
                div().flex().justify_end().child(
                    text_button("dm-g-reset", "Valeurs par défaut", theme.primary).on_click(cx.listener(|this, _, _, cx| {
                        this.update_settings(cx, |s| {
                            s.dark_mode.brightness = 100;
                            s.dark_mode.contrast = 100;
                            s.dark_mode.sepia = 0;
                            s.dark_mode.grayscale = 0;
                        });
                        this.send_dark_mode_settings();
                    })),
                ),
            );

        // Liste des sites mémorisés avec leur mode individuel.
        let mut sites_list = div().flex().flex_col().gap(px(6.));
        if dm.sites.is_empty() {
            sites_list = sites_list.child(div().body_small().text_color(theme.on_surface_variant).child(
                "Aucun site mémorisé pour l'instant. Les sites clairs passés en sombre ou configurés depuis l'icône lune apparaîtront ici.",
            ));
        } else {
            for (index, (host, rule)) in dm.sites.iter().enumerate() {
                let state_txt = match rule.state {
                    SiteDarkMode::Auto => "Auto",
                    SiteDarkMode::ForceOn => "Forcer sombre",
                    SiteDarkMode::ForceOff => "Exclu (clair)",
                };
                let mode_txt = rule.mode.unwrap_or(dm.mode).label();
                let h_cycle = host.clone();
                let h_remove = host.clone();
                let current_mode = rule.mode.unwrap_or(dm.mode);
                sites_list = sites_list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(Icon::DarkMode, px(16.), theme.primary))
                        .child(div().flex_1().min_w_0().truncate().body_medium().child(host.clone()))
                        .child(
                            div()
                                .body_small()
                                .text_color(theme.on_surface_variant)
                                .child(format!("{state_txt} · {mode_txt}")),
                        )
                        .child(
                            text_button(("dm-site-cycle", index), "Mode", theme.primary).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    let next = match current_mode {
                                        DarkModeMode::Dynamic => DarkModeMode::Filter,
                                        DarkModeMode::Filter => DarkModeMode::FilterPlus,
                                        DarkModeMode::FilterPlus => DarkModeMode::Static,
                                        DarkModeMode::Static => DarkModeMode::Dim,
                                        DarkModeMode::Dim => DarkModeMode::Dynamic,
                                    };
                                    this.update_settings(cx, |s| {
                                        if let Some(r) = s.dark_mode.sites.get_mut(&h_cycle) {
                                            r.mode = Some(next);
                                        }
                                    });
                                    this.send_dark_mode_settings();
                                },
                            )),
                        )
                        .child(
                            text_button(("dm-site-del", index), "Retirer", theme.error).on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.update_settings(cx, |s| {
                                        s.dark_mode.sites.remove(&h_remove);
                                    });
                                    this.send_dark_mode_settings();
                                },
                            )),
                        ),
                );
            }
            sites_list = sites_list.child(
                div().flex().justify_end().child(
                    text_button("dm-sites-clear", "Tout oublier", theme.error).on_click(cx.listener(|this, _, _, cx| {
                        this.update_settings(cx, |s| s.dark_mode.sites.clear());
                        this.send_dark_mode_settings();
                    })),
                ),
            );
        }

        Block {
            id: "features-dark-mode",
            title: "Mode sombre intelligent (Dark Reader intégré)",
            rows: vec![
                Row::new("Activer le mode sombre sur les sites clairs", master_desc)
                    .keywords("dark reader sombre nuit fonce blanc theme site")
                    .control(switch("dm-cfg-enabled", dm.enabled, theme).on_click(cx.listener(|this, _, _, cx| {
                        this.update_settings(cx, |s| s.dark_mode.enabled = !s.dark_mode.enabled);
                        this.send_dark_mode_settings();
                    }))),
                Row::new(
                    "Détection automatique des sites déjà sombres",
                    "Ne transforme un site que s'il est clair/blanc, et mémorise son mode pour les visites suivantes.",
                )
                .keywords("auto detection sombre memoriser blanc")
                .control(switch("dm-cfg-autodetect", dm.auto_detect_dark, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.update_settings(cx, |s| s.dark_mode.auto_detect_dark = !s.dark_mode.auto_detect_dark);
                        this.send_dark_mode_settings();
                    },
                ))),
                Row::new(
                    "Protection contre les flashs blancs",
                    "Empêche les flashs blancs lors du chargement et assombrit automatiquement les pages trop blanches pour éviter d'éblouir.",
                )
                .keywords("flash blanc eblouir protection nuit yeux anti-flash")
                .control(switch("dm-cfg-antiflash", dm.anti_white_flash, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.update_settings(cx, |s| s.dark_mode.anti_white_flash = !s.dark_mode.anti_white_flash);
                        this.send_dark_mode_settings();
                    },
                ))),
                Row::new(
                    "Mode de transformation par défaut",
                    "Choisissez comment convertir les pages claires (chaque site peut aussi avoir son propre mode depuis l'icône lune).",
                )
                .keywords("dynamique filtre statique attenue dark reader algorithme")
                .wide(mode_picker),
                Row::new(
                    "Activation automatique selon l'heure",
                    "Active automatiquement le mode sombre pendant la plage horaire choisie, même si le bouton principal est désactivé.",
                )
                .keywords("horaire heure planification nuit automatique schedule")
                .control(switch("dm-cfg-schedule", dm.schedule_enabled, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.update_settings(cx, |s| s.dark_mode.schedule_enabled = !s.dark_mode.schedule_enabled);
                        this.send_dark_mode_settings();
                    },
                ))),
                Row::new("Plage horaire d'auto-activation", "Par pas de 30 minutes (gère les plages de nuit, ex. 20:00 → 07:00).")
                    .keywords("debut fin heure nuit")
                    .wide(schedule_controls),
            ],
            advanced: vec![
                Row::new("Réglages visuels globaux", "Ajuste luminosité, contraste, sépia et niveaux de gris par défaut.")
                    .keywords("luminosite contraste sepia gris")
                    .wide(visuals),
                Row::new("Sites mémorisés", "Chaque site conserve son mode préféré ou son exclusion.")
                    .keywords("sites memorises liste exceptions regles")
                    .wide(sites_list),
            ],
        }
    }

    fn blocker_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let status: SharedString = if !settings.adblock_enabled {
            "Aucune requête n'est filtrée.".into()
        } else {
            match self.adblock_rules {
                Some(rules) => format!("{} règles de filtrage chargées.", super::pages::thousands(rules)).into(),
                None => "Chargement des listes de filtres…".into(),
            }
        };
        // Catalogue : une ligne par liste connue, avec son interrupteur.
        let mut lists = div().flex().flex_col().gap(px(6.));
        for (index, list) in FILTER_CATALOG.iter().enumerate() {
            let enabled = settings.filter_lists.iter().any(|url| url == list.url);
            let url = list.url;
            lists = lists.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().body_medium().text_color(theme.on_surface).child(list.name))
                            .child(div().body_small().text_color(theme.on_surface_variant).child(list.description)),
                    )
                    .child(switch(("filter-list", index), enabled, theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.toggle_filter_list(url, cx),
                    ))),
            );
        }
        // Listes ajoutées à la main.
        let custom: Vec<String> = settings
            .filter_lists
            .iter()
            .filter(|url| !FILTER_CATALOG.iter().any(|list| list.url == url.as_str()))
            .cloned()
            .collect();
        let mut custom_rows = div().flex().flex_col().gap(px(4.));
        for (index, url) in custom.into_iter().enumerate() {
            let remove = url.clone();
            custom_rows = custom_rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(Icon::List, px(18.), theme.on_surface_variant))
                    .child(div().flex_1().min_w_0().truncate().body_medium().child(url))
                    .child(text_button(("filter-list-remove", index), "Retirer", theme.error).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.remove_filter_list(&remove, cx),
                    ))),
            );
        }
        let add_row = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(36.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .bg(theme.surface_container_highest)
                    .child(self.filter_list_input.clone()),
            )
            .child(
                filled_button("filter-list-add", "Ajouter", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.add_filter_list(cx))),
            );
        let custom_lists = custom_rows.child(add_row);
        let mut exceptions = div().flex().flex_col().gap(px(4.));
        if settings.adblock_exceptions.is_empty() {
            exceptions = exceptions.child(div().body_small().text_color(theme.on_surface_variant).child(
                "Aucune. Le panneau du bouclier, dans la barre d'outils, désactive le bloqueur et les protections (empreinte, balises) sur le site affiché.",
            ));
        }
        for (index, host) in settings.adblock_exceptions.iter().enumerate() {
            let host_owned = host.clone();
            exceptions = exceptions.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().body_medium().child(host.clone()))
                    .child(text_button(("adblock-exception", index), "Retirer", theme.error).on_click(cx.listener(
                        move |this, _, _, cx| this.toggle_adblock_exception(&host_owned, cx),
                    ))),
            );
        }
        let mut popup_sites = div().flex().flex_col().gap(px(4.));
        for (index, site) in settings.popup_sites.iter().enumerate() {
            let site_owned = site.clone();
            popup_sites = popup_sites.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().body_medium().child(site.clone()))
                    .child(text_button(("popup-site", index), "Retirer", theme.error).on_click(cx.listener(
                        move |this, _, _, cx| this.toggle_popup_host(site_owned.clone(), cx),
                    ))),
            );
        }
        let user_filters = self.user_filters_editor(&settings, theme, cx);
        Block {
            id: "blocker",
            title: "Bloqueur de publicités",
            rows: vec![
                Row::new("Bloquer les publicités et les traqueurs", status).keywords("adblock pub pistage").control(
                    switch("adblock-switch", settings.adblock_enabled, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.update_settings(cx, |s| s.adblock_enabled = !s.adblock_enabled);
                        this.send_adblock_settings();
                    })),
                ),
                Row::new(
                    "Bloquer les onglets et fenêtres ouverts par les pages",
                    "« Suspectes aussi » : ceux qui s'ouvrent seuls, ou vers un autre site que le lien touché. Un avis \
                     sous le bouclier permet de les ouvrir quand même.",
                )
                .keywords("popup popunder fenetre onglet publicite surgissante")
                .wide(segmented(
                    "popup-level",
                    &super::blocked_windows::LEVELS,
                    settings.popup_level,
                    theme,
                    Self::setter(cx, |this, level, _, cx| {
                        this.update_settings(cx, |s| s.popup_level = level);
                        this.send_popup_policy();
                    }),
                )),
                Row::new("Listes de filtres", "Activez les listes voulues ; elles sont mises à jour tous les quatre jours.")
                    .keywords("easylist easyprivacy ublock adguard liste fr cookies annoyances filtres")
                    .wide(lists),
                Row::new(
                    "Mes filtres",
                    "Vos règles, au format des listes : sites bloqués (« Bloquer ce site », menu du cadenas), éléments \
                     masqués (« Masquer un élément de la page… », ou « site##sélecteur »), adresses à bloquer (« ||domaine^ »).",
                )
                .keywords("filtres personnels regles bloquer site masquer element selecteur picker cosmetique")
                .wide(user_filters),
            ],
            advanced: vec![
                Row::new("Listes personnelles", "Adresse d'une liste au format Adblock Plus / uBlock Origin.")
                    .keywords("ajouter liste filtre personnalisee url")
                    .wide(custom_lists),
                Row::new("Sites autorisés", "Le bloqueur ne bloque rien sur ces sites.")
                    .keywords("exception liste blanche autoriser")
                    .wide(exceptions),
                Row::new(
                    "Sites autorisés à ouvrir des fenêtres",
                    if settings.popup_sites.is_empty() { "Aucun. Se règle depuis le panneau du bouclier." } else { "Leurs fenêtres ne sont plus jugées suspectes." },
                )
                .keywords("popup fenetre autoriser site exception")
                .wide(popup_sites),
                Row::new(
                    "Moteur du bloqueur",
                    "« Intégré au moteur » : WebView2 bloque lui-même, sans interroger TitanFox à chaque requête ; \
                     une page lourde ne ralentit plus les autres onglets. « TitanFox » : chaque requête est jugée \
                     par TitanFox, avec toutes les règles des listes (si un site se comporte mal). Les fenêtres \
                     privées utilisent TitanFox. Redémarre le moteur.",
                )
                .keywords("bloqueur moteur integre rapide declarativenetrequest ublock lite compatibilite lenteur webview2")
                .wide(segmented(
                    "adblock-engine",
                    &crate::settings::AdblockEngine::ALL,
                    settings.adblock_engine,
                    theme,
                    Self::setter(cx, |this, kind, window, cx| this.set_adblock_engine(kind, window, cx)),
                )),
            ],
        }
    }

    /// « Mes filtres » : une règle par ligne, à retirer, et une case pour en ajouter.
    fn user_filters_editor(&mut self, settings: &crate::settings::Settings, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let mut rows = div().w_full().flex().flex_col().gap(px(4.));
        if settings.user_filters.is_empty() {
            rows = rows.child(div().body_small().text_color(theme.on_surface_variant).child(
                "Aucun. Le menu du cadenas, dans la barre d'adresse, bloque un site ou masque un élément de la page.",
            ));
        }
        for (index, rule) in settings.user_filters.iter().enumerate() {
            let glyph = if rule.ends_with("$document") {
                Icon::Shield
            } else if rule.contains("##") {
                Icon::ArrowSelectorTool
            } else {
                Icon::List
            };
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon(glyph, px(18.), theme.on_surface_variant))
                    .child(div().flex_1().min_w_0().truncate().body_medium().child(rule.clone()))
                    .child(text_button(("user-filter-remove", index), "Retirer", theme.error).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.remove_user_filter(index, cx),
                    ))),
            );
        }
        rows.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h(px(36.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .rounded_full()
                        .bg(theme.surface_container_highest)
                        .child(self.user_filter_input.clone()),
                )
                .child(
                    filled_button("user-filter-add", "Ajouter", theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.add_user_filter_from_input(cx))),
                ),
        )
    }

    fn downloads_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let folder = settings.download_dir.clone().unwrap_or_else(|| platform::downloads_dir().display().to_string());
        let custom = settings.download_dir.is_some();
        let segments = segmented(
            "download-segments",
            &[(1u8, "1"), (4, "4"), (8, "8"), (16, "16")],
            settings.download_segments,
            theme,
            Self::setter(cx, |this, segments, _, cx| {
                this.update_settings(cx, |s| s.download_segments = segments);
                let settings = this.settings().clone();
                crate::configure_downloads(&settings, cx);
            }),
        );
        let concurrent = segmented(
            "download-concurrent",
            &[(1u8, "1"), (2, "2"), (3, "3"), (5, "5"), (10, "10")],
            settings.download_concurrent,
            theme,
            Self::setter(cx, |this, concurrent, _, cx| {
                this.update_settings(cx, |s| s.download_concurrent = concurrent);
                let settings = this.settings().clone();
                crate::configure_downloads(&settings, cx);
            }),
        );
        let folder_controls = div()
            .flex()
            .items_center()
            .gap(px(4.))
            .children(custom.then(|| {
                text_button("download-dir-reset", "Par défaut", theme.primary).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.update_settings(cx, |s| s.download_dir = None);
                        let settings = this.settings().clone();
                        crate::configure_downloads(&settings, cx);
                    },
                ))
            }))
            .child(
                filled_button("download-dir-pick", "Changer…", theme)
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.pick_download_dir(cx))),
            );
        Block {
            id: "downloads",
            title: "Téléchargements",
            rows: vec![
                Row::new(
                    "Toujours demander où enregistrer",
                    "Chaque fichier passe par la boîte « Enregistrer sous » ; sinon, il va dans le dossier ci-dessous.",
                )
                .keywords("demander emplacement enregistrer sous dossier")
                .control(switch("download-ask", settings.download_ask, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.update_settings(cx, |s| s.download_ask = !s.download_ask);
                }))),
                Row::new("Téléchargement classique", super::downloads::CLASSIC_HELP)
                    .keywords("chrome simple moteur segments multi parties echec refuse")
                    .control(switch("download-classic", settings.download_classic, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| this.toggle_classic_downloads(cx),
                    ))),
                Row::new("Dossier des téléchargements", folder).keywords("dossier emplacement enregistrer").control(folder_controls),
                Row::new(
                    "Connexions par fichier",
                    "Un fichier est découpé en segments téléchargés en parallèle quand le serveur le permet (reprise possible).",
                )
                .keywords("segments vitesse acceleration fdm")
                .wide(segments),
            ],
            advanced: vec![
                Row::new("Téléchargements simultanés", "Les suivants attendent leur tour.")
                    .keywords("file attente parallele")
                    .wide(concurrent),
                Row::new(
                    "Torrents et liens magnet",
                    "Les liens magnet et les fichiers .torrent sont téléchargés par TitanFox, puis partagés tant qu'ils ne sont \
                     pas mis en pause ou retirés de la liste.",
                )
                .keywords("torrent magnet bittorrent partage seed"),
            ],
        }
    }

    /// Active ou retire une liste du catalogue.
    fn toggle_filter_list(&mut self, url: &str, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| {
            if let Some(position) = s.filter_lists.iter().position(|list| list == url) {
                s.filter_lists.remove(position);
            } else {
                s.filter_lists.push(url.to_owned());
            }
        });
        self.send_adblock_settings();
    }

    fn remove_filter_list(&mut self, url: &str, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| s.filter_lists.retain(|list| list != url));
        self.send_adblock_settings();
    }

    /// Ajoute la liste saisie dans le champ des listes personnelles.
    pub(super) fn add_filter_list(&mut self, cx: &mut Context<Self>) {
        let input = self.filter_list_input.read(cx).text().to_owned();
        let Some(url) = valid_filter_list_url(&input) else {
            self.notice = Some("Adresse de liste invalide : elle doit commencer par https://".into());
            cx.notify();
            return;
        };
        if !self.settings().filter_lists.contains(&url) {
            self.update_settings(cx, |s| s.filter_lists.push(url));
            self.send_adblock_settings();
        }
        self.filter_list_input.update(cx, |input, cx| input.set_text("", cx));
        cx.notify();
    }

    fn permissions_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        use super::permissions::{describe, kind_name, origin_host};
        let decisions = self.store.as_ref().and_then(|store| store.permissions().ok()).unwrap_or_default();
        let mut list = div().flex().flex_col().gap(px(4.));
        if decisions.is_empty() {
            list = list.child(div().body_small().text_color(theme.on_surface_variant).child(
                "Aucune. Quand un site demande la caméra, le micro ou votre position, TitanFox vous demande votre accord.",
            ));
        }
        for (index, decision) in decisions.into_iter().enumerate() {
            let (_, glyph) = describe(&decision.kind);
            let (origin, kind) = (decision.origin.clone(), decision.kind.clone());
            let (toggle_origin, toggle_kind, allow) = (decision.origin.clone(), decision.kind.clone(), decision.allow);
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon(glyph, px(18.), theme.on_surface_variant))
                    .child(div().flex_1().min_w_0().truncate().body_medium().child(origin_host(&decision.origin)))
                    .child(div().w(px(150.)).body_small().text_color(theme.on_surface_variant).child(kind_name(&decision.kind)))
                    .child(
                        text_button(("permission-toggle", index), if allow { "Autorisé" } else { "Bloqué" }, if allow {
                            theme.primary
                        } else {
                            theme.error
                        })
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.with_store(|store| store.set_permission(&toggle_origin, &toggle_kind, !allow, super::now()));
                            this.send_notice_decisions();
                            cx.notify();
                        })),
                    )
                    .child(text_button(("permission-remove", index), "Retirer", theme.on_surface_variant).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            this.with_store(|store| store.remove_permission(&origin, &kind));
                            this.send_notice_decisions();
                            cx.notify();
                        },
                    ))),
            );
        }
        let servo_note = if self.settings().engine == EngineKind::Servo {
            "Avec Servo, la caméra, le micro et la position sont refusés : ce moteur ne sait pas encore les fournir."
        } else {
            "« Autorisé » et « Bloqué » s'inversent d'un clic ; « Retirer » fait reposer la question au site."
        };
        Block {
            id: "permissions",
            title: "Autorisations des sites",
            rows: vec![Row::new("Décisions enregistrées", servo_note)
                .keywords("autorisation permission camera micro microphone position localisation notifications")
                .wide(list)],
            advanced: Vec::new(),
        }
    }

    fn bookmarks_bar_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let visibility = segmented(
            "bar-visibility",
            &BarVisibility::ALL,
            settings.bookmarks_bar,
            theme,
            Self::setter(cx, |this, visibility, _, cx| this.update_settings(cx, |s| s.bookmarks_bar = visibility)),
        );
        let folders = super::bookmarks_bar::top_folders(&self.bar.bookmarks);
        let current = settings.bookmarks_bar_folder.clone();
        let effective = self.bar_folder();
        let pick = Self::setter(cx, |this, folder: Option<String>, _, cx| this.update_settings(cx, |s| s.bookmarks_bar_folder = folder));
        let mut choices = div().flex().flex_wrap().gap(px(8.));
        let auto_label = if effective.is_empty() { "Automatique (racine)".to_owned() } else { format!("Automatique ({effective})") };
        {
            let pick = pick.clone();
            choices = choices.child(chip(("bar-folder", 0usize), auto_label, current.is_none(), theme).on_click(move |_, window, cx| pick(None, window, cx)));
        }
        {
            let pick = pick.clone();
            choices = choices.child(
                chip(("bar-folder", 1usize), "Racine des marque-pages", current.as_deref() == Some(""), theme)
                    .on_click(move |_, window, cx| pick(Some(String::new()), window, cx)),
            );
        }
        for (index, folder) in folders.into_iter().enumerate() {
            let pick = pick.clone();
            let selected = current.as_deref() == Some(folder.as_str());
            let value = folder.clone();
            choices = choices.child(
                chip(("bar-folder", index + 2), folder, selected, theme).on_click(move |_, window, cx| pick(Some(value.clone()), window, cx)),
            );
        }
        Block {
            id: "bookmarks-bar",
            title: "Barre de favoris",
            rows: vec![
                Row::new("Afficher la barre de favoris", self.with_keys("Sous la barre d'adresse", Shortcut::ToggleBookmarksBar) + ".").keywords("barre favoris toolbar").wide(visibility),
                Row::new("Afficher les noms", "Sinon, seules les icônes des sites apparaissent.").keywords("icone label nom").control(
                    switch("bar-labels", settings.bookmarks_bar_labels, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.update_settings(cx, |s| s.bookmarks_bar_labels = !s.bookmarks_bar_labels)
                    })),
                ),
            ],
            advanced: vec![Row::new(
                "Dossier affiché",
                "Les favoris ajoutés avec l'étoile y sont rangés. « Automatique » choisit la barre importée de Chrome ou de Firefox.",
            )
            .keywords("dossier folder")
            .wide(choices)],
        }
    }

    fn bookmarks_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let panel = if self.import.detected {
            self.render_import_panel(cx).into_any_element()
        } else {
            filled_button("detect-browsers", "Chercher les navigateurs installés", theme)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.toggle_import_panel();
                    cx.notify();
                }))
                .into_any_element()
        };
        Block {
            id: "bookmarks",
            title: "Marque-pages",
            rows: vec![
                Row::new("Importer des marque-pages", "Depuis Chrome, Edge, Brave, Vivaldi, Opera ou Firefox, avec leurs dossiers.")
                    .keywords("favoris import chrome firefox edge")
                    .wide(panel),
                Row::new("Gérer les marque-pages", "").control(
                    text_button("open-bookmarks", "Ouvrir", theme.primary)
                        .on_click(cx.listener(|this, _, window, cx| this.show_page(InternalPage::Bookmarks, window, cx))),
                ),
            ],
            advanced: vec![],
        }
    }

    fn data_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let location = if self.profile.portable {
            format!("Mode portable : {}", self.profile.database.display())
        } else {
            self.profile.database.display().to_string()
        };
        let cache = self.page_data.cache;
        let cache_size = segmented(
            "cache-size",
            &[(100u64, "100 Mo"), (250, "250 Mo"), (500, "500 Mo"), (1000, "1 Go")],
            settings.cache_size_mb,
            theme,
            Self::setter(cx, |this, size, _, cx| {
                this.update_settings(cx, |s| s.cache_size_mb = size);
                this.notice = Some("La nouvelle taille du cache s'appliquera au prochain démarrage.".into());
            }),
        );
        let retention = segmented(
            "history-retention",
            &[(90u32, "3 mois"), (180, "6 mois"), (365, "1 an"), (730, "2 ans"), (0, "Toujours")],
            settings.history_retention_days,
            theme,
            Self::setter(cx, |this, days, _, cx| {
                this.update_settings(cx, |s| s.history_retention_days = days);
            }),
        );
        Block {
            id: "data",
            title: "Stockage",
            rows: vec![
                Row::new(
                    "Emplacement des données",
                    format!("{location}\nSession, onglets en veille, marque-pages, historique et cache dans une seule base."),
                )
                .keywords("portable dossier sqlite base"),
                Row::new("Cache des pages", format!("{} utilisés dans la base.", human_size(cache.http_cache_bytes)))
                    .keywords("vider effacer http")
                    .control(text_button("clear-cache", "Vider", theme.error).on_click(cx.listener(|this, _, _, cx| {
                        this.send(titanfox_ipc::ShellMsg::ClearCache);
                        this.notice = Some("Cache vidé.".into());
                        this.refresh_page_data(cx);
                        cx.notify();
                    }))),
            ],
            advanced: vec![
                Row::new("Taille maximale du cache", "Prise en compte au prochain démarrage.").keywords("limite").wide(cache_size),
                Row::new("Listes du bloqueur", format!("{} dans la base.", human_size(cache.filter_lists_bytes))),
                Row::new(
                    "Conserver l'historique",
                    "Les pages plus anciennes sont oubliées chaque jour, aussi sur les appareils synchronisés.",
                )
                .keywords("durée purge ancien historique conservation")
                .wide(retention),
                Row::new("Effacer l'historique", "Toutes les pages visitées.").keywords("vider").control(
                    text_button("clear-history-settings", "Effacer", theme.error).on_click(cx.listener(|this, _, _, cx| {
                        this.with_store_after_writes(|store| store.clear_history());
                        this.notice = Some("Historique effacé.".into());
                        cx.notify();
                    })),
                ),
            ],
        }
    }

    fn apps_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let mut list = div().flex().flex_col().gap(px(4.));
        if self.page_data.apps.is_empty() {
            list = list.child(
                div()
                    .body_medium()
                    .text_color(theme.on_surface_variant)
                    .child("Aucune application. Sur un site, l'icône d'installation de la barre d'adresse en crée une."),
            );
        }
        for app in &self.page_data.apps {
            let (id, name) = (app.id, app.name.clone());
            let gpu = match app.gpu {
                GpuPreference::Auto => "GPU automatique",
                GpuPreference::PowerSaving => "GPU économe",
                GpuPreference::HighPerformance => "GPU performant",
            };
            let image = crate::ui::png_image(&app.icon_png);
            list = list.child(
                div()
                    .h(px(56.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(match image {
                        Some(image) => gpui::img(image).size(px(32.)).flex_none().into_any_element(),
                        None => icon(Icon::Web, px(32.), theme.primary).into_any_element(),
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().body_large().text_color(theme.on_surface).child(app.name.clone()))
                            .child(div().truncate().body_small().text_color(theme.on_surface_variant).child(format!("{} · {gpu}", app.start_url))),
                    )
                    .child(text_button(("app-open", id as u64), "Ouvrir", theme.primary).on_click(move |_, _, cx| {
                        crate::open_app_window(id, cx);
                    }))
                    .child(text_button(("app-remove", id as u64), "Désinstaller", theme.error).on_click(cx.listener(
                        move |this, _, _, cx| {
                            crate::apps::remove_shortcut(&this.profile.data_dir, id, &name);
                            this.with_store(|store| store.remove_app(id));
                            this.refresh_page_data(cx);
                            cx.notify();
                        },
                    ))),
            );
        }
        Block {
            id: "apps",
            title: "Applications installées",
            rows: vec![Row::new("Applications web", "Chacune s'ouvre dans sa fenêtre, avec son raccourci dans le menu Démarrer.")
                .keywords("pwa installer raccourci")
                .wide(list)],
            advanced: vec![],
        }
    }

    fn startup_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let enabled = self.settings().background_mode;
        let is_default = platform::is_default_browser();
        let default_row = if is_default {
            Row::new(
                "Navigateur par défaut",
                "TitanFox est actuellement votre navigateur par défaut pour les liens web.",
            )
            .keywords("defaut default browser http https html pdf")
            .control(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .h(px(32.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .rounded_full()
                            .bg(theme.secondary_container)
                            .text_color(theme.on_secondary_container)
                            .label_medium()
                            .child(icon(Icon::CheckCircle, px(16.), theme.primary))
                            .child("Par défaut"),
                    )
                    .child(
                        text_button(
                            "default-browser-settings",
                            if cfg!(target_os = "macos") { "Réglages du Mac" } else { "Réglages Windows" },
                            theme.primary,
                        )
                        .on_click(
                            cx.listener(|this, _, _, cx| {
                                if let Err(error) = platform::open_default_apps_settings() {
                                    this.notice = Some(format!("Impossible d'ouvrir les réglages du système : {error}"));
                                    cx.notify();
                                }
                            }),
                        ),
                    ),
            )
        } else {
            Row::new(
                "Navigateur par défaut",
                if cfg!(target_os = "macos") {
                    "Les liens des autres applications (Mail, Messages…) s'ouvriront dans TitanFox. macOS vous demandera de confirmer."
                } else {
                    "Ouvrir les liens web et fichiers HTML/PDF avec TitanFox. Enregistre TitanFox puis ouvre les paramètres Windows."
                },
            )
            .keywords("defaut default browser http https html pdf")
            .control(
                filled_button("set-default-browser", "Définir par défaut", theme).on_click(cx.listener(
                    |this, _, _, cx| match platform::open_default_apps_settings() {
                        Ok(()) => {
                            this.notice = Some(
                                if cfg!(target_os = "macos") {
                                    "macOS vous demande de confirmer : choisissez « Utiliser TitanFox »."
                                } else {
                                    "TitanFox est enregistré dans Windows : cliquez sur « Définir par défaut » dans la fenêtre Paramètres qui vient de s'ouvrir."
                                }
                                .into(),
                            );
                            cx.notify();
                        },
                        Err(error) => {
                            log::error!("navigateur par défaut : {error:#}");
                            this.notice = Some(format!("Impossible de définir comme navigateur par défaut : {error}"));
                            cx.notify();
                        },
                    },
                )),
            )
        };
        // Un seul TitanFox démarre avec le système : celui du profil principal.
        if !crate::profiles::is_main() {
            let row = Row::new("Lancer en arrière-plan", "Se règle dans le profil principal.").keywords("demarrage rapide fond");
            return Block { id: "startup", title: "Démarrage et navigateur par défaut", rows: vec![default_row, row], advanced: vec![] };
        }
        let mut rows = vec![
            default_row,
            Row::new(
                "Lancer en arrière-plan avec Windows",
                "La fenêtre s'ouvre instantanément ; la fermer la masque sans quitter TitanFox.",
            )
            .keywords("demarrage rapide fond")
            .control(switch("background-switch", enabled, theme).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| this.set_background_mode(!enabled, cx),
            ))),
        ];
        if enabled {
            rows.push(
                Row::new("Quitter complètement", self.with_keys("Arrête TitanFox jusqu'au prochain démarrage", Shortcut::Quit) + ".")
                    .keywords("fermer arreter")
                    .control(text_button("quit-app", "Quitter", theme.error).on_click(cx.listener(|this, _, _, cx| this.quit(cx)))),
            );
        }
        Block { id: "startup", title: "Démarrage et navigateur par défaut", rows, advanced: vec![] }
    }

    fn performance_memory_block(&mut self, theme: &Theme, _window: &mut Window, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let perf = &settings.performance;
        let loaded_tabs = self.tabs.iter().filter(|t| t.in_engine).count();
        let sleeping_tabs = self.tabs.iter().filter(|t| t.hibernated).count();

        let hibernate = segmented(
            "perf-hibernate",
            &[(0u32, "Jamais"), (5, "5 min"), (15, "15 min"), (30, "30 min"), (60, "1 h"), (240, "4 h")],
            settings.hibernate_after_minutes,
            theme,
            Self::setter(cx, |this, minutes, _, cx| this.update_settings(cx, |s| s.hibernate_after_minutes = minutes)),
        );

        Block {
            id: "perf-memory",
            title: "Mémoire et énergie",
            rows: vec![
                Row::new(
                    "Mode Économie de mémoire",
                    "Demande à WebView2 d'abaisser activement sa consommation de RAM sur l'ensemble des onglets.",
                )
                .keywords("memoire ram economie memory saver webview")
                .control(switch("perf-low-mem", perf.low_memory_mode, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| s.performance.low_memory_mode = !s.performance.low_memory_mode);
                    this.send_performance_settings();
                }))),
                Row::new(
                    "Économie de mémoire automatique",
                    match (perf.auto_memory_saver, self.power_saving) {
                        (true, Some(crate::platform::PowerSaving::Battery)) => {
                            "Active maintenant : l'ordinateur est sur batterie. Mémoire réduite, onglets inactifs déchargés après 10 minutes.".to_owned()
                        },
                        (true, Some(crate::platform::PowerSaving::EnergySaver)) => {
                            format!(
                                "Active maintenant : {}. Mémoire réduite, onglets inactifs déchargés après 10 minutes.",
                                if cfg!(target_os = "macos") { "mode économie d'énergie de macOS" } else { "économiseur d'énergie de Windows" }
                            )
                        },
                        _ => "Sur batterie ou en mode économie d'énergie : mémoire réduite et onglets inactifs déchargés après 10 minutes.".to_owned(),
                    },
                )
                .keywords("memoire batterie economie energie automatique portable memory saver")
                .control(switch("perf-auto-mem", perf.auto_memory_saver, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| s.performance.auto_memory_saver = !s.performance.auto_memory_saver);
                    this.send_performance_settings();
                }))),
                Row::new("Suspendre les onglets en arrière-plan", SUSPEND_DESCRIPTION)
                .keywords("suspendre pause arriere plan cpu batterie economie energie")
                .control(switch("perf-suspend-bg", perf.suspend_background_tabs, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.update_settings(cx, |s| s.performance.suspend_background_tabs = !s.performance.suspend_background_tabs);
                        this.send_performance_settings();
                    },
                ))),
                Row::new(
                    "Décharger les onglets inactifs",
                    format!("{UNLOAD_DESCRIPTION}\n{loaded_tabs} onglet(s) chargé(s) en mémoire · {sleeping_tabs} déchargé(s)."),
                )
                .keywords("hibernation veille onglets inactifs memoire decharger")
                .wide(hibernate),
                Row::new(
                    "Libérer la mémoire maintenant",
                    "Décharge tout de suite les onglets inactifs (sauf ceux à garder éveillés, qui jouent du son ou dont un formulaire est en cours) et suspend les autres.",
                )
                .keywords("nettoyer liberer ram memoire purger")
                .control(filled_button("perf-free-ram", "Libérer maintenant", theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        let hibernated = this.hibernate_all_inactive_tabs();
                        this.send(titanfox_ipc::ShellMsg::SuspendBackgroundTabs);
                        this.notice = Some(if hibernated > 0 {
                            format!("{hibernated} onglet(s) inactif(s) mis en veille ; mémoire libérée.")
                        } else {
                            "Mémoire optimisée : aucun onglet inactif supplémentaire à mettre en veille.".into()
                        });
                        cx.notify();
                    },
                ))),
            ],
            advanced: vec![Row::new(
                "Limitation des timers en arrière-plan",
                "Ralentit les scripts des onglets masqués pour économiser le processeur et la batterie (redémarre le moteur).",
            )
            .keywords("throttling timer cpu batterie arriere plan")
            .control(switch("perf-bg-throttle", perf.background_throttling, theme).on_click(cx.listener(
                |this, _, window, cx| {
                    this.update_settings(cx, |s| s.performance.background_throttling = !s.performance.background_throttling);
                    this.send_performance_settings();
                    if this.settings().engine == EngineKind::System {
                        this.restart_engine(window, cx);
                    }
                },
            )))],
        }
    }

    fn performance_render_block(&mut self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let perf = &settings.performance;
        let gpu = segmented(
            "gpu",
            &[
                (GpuPreference::Auto, "Automatique"),
                (GpuPreference::PowerSaving, "Économie d'énergie"),
                (GpuPreference::HighPerformance, "Hautes performances"),
            ],
            settings.gpu,
            theme,
            Self::setter(cx, |this, preference, _, cx| this.set_gpu_preference(preference, cx)),
        );
        let interface_gpu = window
            .gpu_specs()
            .map(|specs| specs.device_name)
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| "non communiqué".into());
        let pages_gpu = match (&self.engine_gpu, &self.engine_state) {
            (Some(gpu), _) => gpu.clone(),
            (None, EngineState::Ready) => "choisi par le moteur (WebView2 suit la préférence ci-dessus)".into(),
            (None, _) => "moteur non démarré".into(),
        };
        let detected = if self.gpu_names.is_empty() { "aucun GPU détecté".to_owned() } else { self.gpu_names.join(" · ") };
        let loaded_tabs = self.tabs.iter().filter(|t| t.in_engine).count();
        Block {
            id: "graphics",
            title: "Rendu des pages et processeur graphique",
            rows: vec![
                Row::new(
                    "GPU du navigateur",
                    "Préférence transmise au système ; prise en compte au prochain démarrage. Chaque application web peut avoir le sien.",
                )
                .keywords("carte graphique nvidia amd intel gpu graphismes")
                .wide(gpu),
                Row::new(
                    "Accélération matérielle GPU",
                    "Utilise la carte graphique pour le rendu et la vidéo. Désactivez en cas d'artefacts visuels (redémarre le moteur).",
                )
                .keywords("acceleration materielle gpu hardware rendu")
                .control(switch("perf-hw-accel", perf.hardware_acceleration, theme).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.update_settings(cx, |s| s.performance.hardware_acceleration = !s.performance.hardware_acceleration);
                        this.send_performance_settings();
                        if this.settings().engine == EngineKind::System {
                            this.restart_engine(window, cx);
                        }
                    },
                ))),
                Row::new(
                    "Rasterisation GPU et Zero-Copy",
                    "Accélère le défilement et la composition des pages lourdes directement sur le GPU (redémarre le moteur).",
                )
                .keywords("rasterisation zero copy fps fluidite scroll gpu")
                .control(switch("perf-gpu-raster", perf.gpu_rasterization, theme).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.update_settings(cx, |s| s.performance.gpu_rasterization = !s.performance.gpu_rasterization);
                        this.send_performance_settings();
                        if this.settings().engine == EngineKind::System {
                            this.restart_engine(window, cx);
                        }
                    },
                ))),
                Row::new(
                    "Chargement différé des images et cadres (Lazy Loading)",
                    "Retarde le chargement des images et iframes hors de l'écran pour afficher les pages plus rapidement.",
                )
                .keywords("lazy loading images medias vitesse chargement")
                .control(switch("perf-lazy-media", perf.lazy_media, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| s.performance.lazy_media = !s.performance.lazy_media);
                    this.send_performance_settings();
                }))),
                Row::new(
                    "Bouton « Image dans l'image »",
                    "Au survol d'une vidéo, un bouton la détache dans une petite fenêtre qui reste devant les autres. \
                     Aussi dans le menu ⋮ › Page et outils.",
                )
                .keywords("pip video picture detacher fenetre flottante")
                .control(switch("perf-pip", perf.pip_button, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| s.performance.pip_button = !s.performance.pip_button);
                    this.send_performance_settings();
                }))),
                Row::new(
                    "Bloquer la lecture automatique des vidéos",
                    "Empêche les vidéos sonores de démarrer toutes seules avant un clic, économisant CPU et bande passante.",
                )
                .keywords("autoplay lecture automatique video audio media")
                .control(switch("perf-block-autoplay", perf.block_autoplay, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.update_settings(cx, |s| s.performance.block_autoplay = !s.performance.block_autoplay);
                        this.send_performance_settings();
                    },
                ))),
            ],
            advanced: vec![
                Row::new(
                    "Réduire les animations des pages",
                    "Active prefers-reduced-motion et allège les transitions CSS pour un rendu plus réactif.",
                )
                .keywords("animation motion transitions fluidite accessibilite")
                .control(switch("perf-reduced-motion", perf.reduced_motion, theme).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.update_settings(cx, |s| s.performance.reduced_motion = !s.performance.reduced_motion);
                        this.send_performance_settings();
                    },
                ))),
                Row::new(
                    "Préchargement DNS",
                    "Résout les noms de domaine en avance pour réduire la latence lors des clics (redémarre le moteur).",
                )
                .keywords("dns prefetch reseau vitesse latence")
                .control(switch("perf-dns-prefetch", perf.dns_prefetch, theme).on_click(cx.listener(
                    |this, _, window, cx| {
                        this.update_settings(cx, |s| s.performance.dns_prefetch = !s.performance.dns_prefetch);
                        this.send_performance_settings();
                        if this.settings().engine == EngineKind::System {
                            this.restart_engine(window, cx);
                        }
                    },
                ))),
                Row::new("Détails matériels", "").wide(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(Self::info_line(theme, "Interface", interface_gpu))
                        .child(Self::info_line(theme, "Pages web", pages_gpu))
                        .child(Self::info_line(theme, "GPU présents", detected))
                        .child(Self::info_line(theme, "Onglets actifs", format!("{loaded_tabs} / {}", self.tabs.len()))),
                ),
            ],
        }
    }

    fn updates_block(&mut self, theme: &Theme, window: &mut Window, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().clone();
        let status = match &self.update {
            UpdateStatus::Idle => match self.last_update_check() {
                Some(date) => format!("Dernière recherche : {date}. TitanFox {}.", env!("CARGO_PKG_VERSION")),
                None => "Pas encore vérifié.".to_owned(),
            },
            UpdateStatus::Checking => "Recherche en cours…".to_owned(),
            UpdateStatus::UpToDate => format!("TitanFox {} est à jour.", env!("CARGO_PKG_VERSION")),
            UpdateStatus::Available(releases) => {
                format!("Version {} disponible.", releases.first().map(|r| r.version.to_string()).unwrap_or_default())
            },
            UpdateStatus::Downloading { .. } => "Téléchargement en cours…".to_owned(),
            UpdateStatus::Ready => "Mise à jour prête : redémarrez TitanFox.".to_owned(),
            UpdateStatus::Blocked(error) => format!("Installation impossible : {error}"),
            UpdateStatus::Failed(error) => format!("Échec : {error}"),
        };
        let _ = window;
        let interval = super::updates_page::CHECK_INTERVALS
            .iter()
            .find(|(minutes, _)| *minutes == settings.update_check_minutes)
            .map_or_else(|| format!("{} min", settings.update_check_minutes), |(_, label)| (*label).to_owned());
        let frequency = segmented(
            "update-interval",
            &super::updates_page::CHECK_INTERVALS,
            settings.update_check_minutes,
            theme,
            Self::setter(cx, |this, minutes, _, cx| this.update_settings(cx, |s| s.update_check_minutes = minutes)),
        );
        let installable = self.can_self_update();
        let mut rows = vec![
            Row::new(
                "Rechercher automatiquement",
                format!("Au démarrage, puis toutes les {interval} ; une notification annonce les nouveautés."),
            )
            .keywords("auto notification")
            .control(switch("check-updates", settings.check_updates, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.update_settings(cx, |s| s.check_updates = !s.check_updates)
            }))),
        ];
        if settings.check_updates {
            rows.push(Row::new("Fréquence", "Intervalle entre deux recherches.").keywords("intervalle heure frequence").control(frequency));
        }
        rows.push(
            Row::new(
                "Télécharger automatiquement",
                if installable {
                    "La nouvelle version se prépare en arrière-plan et s'installe au redémarrage de TitanFox."
                } else {
                    if cfg!(target_os = "macos") {
                        "Disponible quand TitanFox est rangé dans Applications : ici, la notification propose la page de téléchargement."
                    } else {
                        "Disponible en mode portable : ici, la notification propose la page de téléchargement."
                    }
                },
            )
            .keywords("auto installer telechargement")
            .control(switch("auto-download-updates", settings.auto_download_updates, theme).on_click(cx.listener(
                |this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.auto_download_updates = !s.auto_download_updates),
            ))),
        );
        rows.push(
                Row::new("État", status).keywords("version nouveautes changelog").control(
                    text_button("open-updates", "Voir", theme.primary)
                        .on_click(cx.listener(|this, _, window, cx| this.show_page(InternalPage::Updates, window, cx))),
                ),
        );
        Block {
            id: "updates",
            title: "Mises à jour",
            rows,
            advanced: vec![Row::new("Préversions", "Recevoir aussi les versions de test.").keywords("beta canal").control(
                switch("prereleases", settings.include_prereleases, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.update_settings(cx, |s| s.include_prereleases = !s.include_prereleases)
                })),
            )],
        }
    }

    fn about_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        Block {
            id: "about",
            title: "TitanFox",
            rows: vec![Row::new(
                "Version",
                format!(
                    "TitanFox {} — interface GPUI 0.3, pages : {}",
                    env!("CARGO_PKG_VERSION"),
                    self.engine_name.clone().unwrap_or_else(|| "moteur non démarré".into())
                ),
            )
                .keywords("a propos version")
                .control(
                    text_button("whats-new", "Nouveautés", theme.primary)
                        .on_click(cx.listener(|this, _, window, cx| this.show_page(InternalPage::Updates, window, cx))),
                )],
            advanced: vec![],
        }
    }

    pub(super) fn set_gpu_preference(&mut self, preference: GpuPreference, cx: &mut Context<Self>) {
        let mut executables = Vec::new();
        if let Ok(shell) = std::env::current_exe() {
            let engine = shell.with_file_name(format!("titanfox-engine{}", std::env::consts::EXE_SUFFIX));
            executables.push(shell);
            executables.push(engine);
        }
        match platform::apply_gpu_preference(preference, &executables) {
            Ok(()) => {
                self.update_settings(cx, |settings| settings.gpu = preference);
                self.notice = Some("Choix enregistré : redémarrez TitanFox pour l'appliquer.".into());
            },
            Err(error) => {
                log::error!("préférence de GPU non enregistrée : {error:#}");
                self.notice = Some(format!("Le choix n'a pas pu être enregistré : {error}"));
            },
        }
        cx.notify();
    }

    // --- Dessin -----------------------------------------------------------

    fn render_row(theme: &Theme, row: Row) -> Div {
        let Row { title, description, control, wide, .. } = row;
        // Ligne sans libellé : la commande seule (formulaire, encadré).
        if title.is_empty() && description.is_empty() {
            return div().w_full().px(px(16.)).py(px(12.)).children(control);
        }
        let mut element = setting_row(title, description, theme);
        if let Some(control) = control {
            element = if wide { element.child(div().w_full().child(control)) } else { element.child(control) };
        }
        element
    }

    fn render_block(&self, theme: &Theme, block: Block, force_open: bool, cx: &mut Context<Self>) -> Div {
        let Block { id, title, rows, advanced } = block;
        let open = force_open || self.expanded.contains(id);
        let mut body = card(theme);
        let mut first = true;
        for row in rows {
            if !first {
                body = body.child(divider(theme));
            }
            first = false;
            body = body.child(Self::render_row(theme, row));
        }
        if !advanced.is_empty() {
            let hover = theme.hover(theme.on_surface_variant);
            if !first {
                body = body.child(divider(theme));
            }
            body = body.child(
                div()
                    .id(SharedString::from(format!("advanced-{id}")))
                    .h(px(48.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .label_large()
                    .text_color(theme.on_surface_variant)
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded.remove(id) {
                            this.expanded.insert(id);
                        }
                        cx.notify();
                    }))
                    .child(icon(Icon::Settings, px(18.), theme.on_surface_variant))
                    .child(div().flex_1().child("Avancé"))
                    .child(icon(if open { Icon::ExpandLess } else { Icon::ExpandMore }, px(20.), theme.on_surface_variant)),
            );
            if open {
                let mut details = div().w_full().flex().flex_col().bg(theme.surface_container_lowest);
                for (index, row) in advanced.into_iter().enumerate() {
                    if index > 0 {
                        details = details.child(divider(theme));
                    }
                    details = details.child(Self::render_row(theme, row));
                }
                body = body.child(details);
            }
        }
        div()
            .w_full()
            .flex()
            .flex_col()
            .child(div().pt(px(20.)).pb(px(8.)).px(px(4.)).when(!title.is_empty(), |line| line.title_small().text_color(theme.primary).child(title)))
            .child(body)
    }

    pub(super) fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let theme = Theme::get(cx);
        let query = query_words(self.settings_search.read(cx).text());
        let selected = self.settings_section;

        // Menu : les groupes, et les pages de celui qui est ouvert.
        let mut nav = div()
            .id("settings-nav")
            .overflow_y_scroll()
            .w(px(288.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(2.))
            .p(px(12.))
            .child(div().px(px(12.)).pt(px(12.)).pb(px(16.)).headline_small().text_color(theme.on_surface).child("Réglages"))
            .child(
                div()
                    .h(px(40.))
                    .mb(px(12.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded_full()
                    .bg(theme.surface_container_high)
                    .text_color(theme.on_surface)
                    .child(icon(Icon::Search, px(18.), theme.on_surface_variant))
                    .child(self.settings_search.clone()),
            );
        for (index, group) in GROUPS.iter().enumerate() {
            let open = query.is_empty() && group.has(selected);
            let alone = group.sections.len() == 1;
            let first = group.sections[0].0;
            let content = if open && alone {
                theme.on_secondary_container
            } else if open {
                theme.on_surface
            } else {
                theme.on_surface_variant
            };
            let hover = theme.hover(content);
            let item = div()
                .id(("settings-group", index))
                .h(px(44.))
                .flex_none()
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(12.))
                .rounded_full()
                .label_large()
                .text_color(content)
                .on_click(cx.listener(move |this, _, window, cx| {
                    // Déjà ouvert : la page affichée reste.
                    if !open {
                        this.choose_section(first, window, cx);
                    }
                }))
                .child(icon(group.icon, px(20.), if open && !alone { theme.primary } else { content }))
                .child(div().flex_1().min_w_0().truncate().child(group.title))
                .children((!alone).then(|| icon(if open { Icon::ExpandLess } else { Icon::ExpandMore }, px(18.), theme.on_surface_variant)));
            nav = nav.child(if open && alone { item.bg(theme.secondary_container) } else { item.hover(move |style| style.bg(hover)) });
            if !open || alone {
                continue;
            }
            for (position, (section, title)) in group.sections.iter().copied().enumerate() {
                let active = section == selected;
                let content = if active { theme.on_secondary_container } else { theme.on_surface_variant };
                let hover = theme.hover(content);
                let item = div()
                    .id(("settings-section", position))
                    .h(px(36.))
                    .flex_none()
                    .ml(px(32.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .body_medium()
                    .text_color(content)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_section(section, window, cx)))
                    .child(div().truncate().child(title));
                nav = nav.child(if active { item.bg(theme.secondary_container) } else { item.hover(move |style| style.bg(hover)) });
            }
        }

        // Contenu : la page choisie, ou les résultats de la recherche.
        let mut content = div().w_full().max_w(px(760.)).flex().flex_col().pb(px(40.));
        if let Some(notice) = self.notice.clone() {
            content = content.child(
                div()
                    .mt(px(16.))
                    .p(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(shape::SMALL)
                    .bg(theme.primary_container)
                    .text_color(theme.on_primary_container)
                    .body_medium()
                    .child(icon(Icon::Info, px(18.), theme.on_primary_container))
                    .child(notice),
            );
        }
        if query.is_empty() {
            let title = GROUPS.iter().flat_map(|group| group.sections).find(|(own, _)| *own == selected).map_or("", |(_, title)| *title);
            content = content.child(div().pt(px(24.)).title_large().text_color(theme.on_surface).child(title));
            for mut block in self.section_blocks(selected, &theme, window, cx) {
                // Le titre de la page suffit.
                if block.title == title {
                    block.title = "";
                }
                content = content.child(self.render_block(&theme, block, false, cx));
            }
        } else {
            let mut found = 0usize;
            for group in GROUPS {
                for (section, name) in group.sections.iter().copied() {
                    let blocks = self.section_blocks(section, &theme, window, cx);
                    for block in blocks {
                        let title = format!("{} {name} {}", group.title, block.title);
                        let rows: Vec<Row> = block.rows.into_iter().filter(|row| row.matches(&title, &query)).collect();
                        let advanced: Vec<Row> = block.advanced.into_iter().filter(|row| row.matches(&title, &query)).collect();
                        if rows.is_empty() && advanced.is_empty() {
                            continue;
                        }
                        // Le chemin, pour retrouver le réglage la prochaine fois.
                        let path = if group.sections.len() == 1 { group.title.to_owned() } else { format!("{} › {name}", group.title) };
                        content = content.child(
                            div()
                                .id(("settings-found", found))
                                .pt(px(20.))
                                .px(px(4.))
                                .label_medium()
                                .text_color(theme.on_surface_variant)
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| this.choose_section(section, window, cx)))
                                .child(path),
                        );
                        found += 1;
                        // Les réglages avancés trouvés sont montrés dépliés.
                        content = content.child(self.render_block(&theme, Block { rows, advanced, ..block }, true, cx));
                    }
                }
            }
            if found == 0 {
                content = content.child(Self::empty_state(&theme, Icon::Search, "Aucun réglage ne correspond"));
            }
        }

        div()
            .size_full()
            .flex()
            .child(nav)
            .child(
                div()
                    .id("settings-scroll")
                    .track_scroll(&self.settings_scroll)
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .child(div().w_full().flex().justify_center().px(px(24.)).child(content)),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_section_is_in_the_menu_once() {
        let listed: Vec<Section> = GROUPS.iter().flat_map(|group| group.sections).map(|(section, _)| *section).collect();
        // `About` est la dernière de l'énumération.
        assert_eq!(listed.len(), Section::About as usize + 1);
        for (index, section) in listed.iter().enumerate() {
            assert!(!listed[..index].contains(section), "{section:?} en double");
        }
        assert!(GROUPS.len() <= 10, "le menu doit tenir d'un coup d'œil");
    }

    #[test]
    fn search_ignores_case_and_accents() {
        let row = Row::new("Mettre en veille les onglets", "Libère la mémoire").keywords("hiberner");
        assert!(row.matches("Onglets", &query_words("memoire")));
        assert!(row.matches("Onglets", &query_words("VEILLE onglet")));
        assert!(row.matches("Onglets", &query_words("hibern")));
        assert!(!row.matches("Onglets", &query_words("veille gpu")));
    }

    #[test]
    fn sizes_are_human_readable() {
        assert_eq!(human_size(512), "512 o");
        assert_eq!(human_size(1536), "1,5 Ko");
        assert_eq!(human_size(250 * 1024 * 1024), "250,0 Mo");
        assert_eq!(human_size(3 * 1024 * 1024 * 1024), "3,0 Go");
    }
}

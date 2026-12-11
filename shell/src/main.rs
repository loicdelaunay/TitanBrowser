//! TitanFox — le shell : fenêtre, onglets et réglages, dessinés avec GPUI en
//! Material Design 3. Les pages web sont affichées par un second processus,
//! `titanfox-engine` (Servo), piloté par les messages de `titanfox-ipc`.

// Pas de console derrière la fenêtre dans la version publiée.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod assets;
mod browser;
mod engine;
mod keys;
mod logging;
mod mcp;
mod omnibox;
mod platform;
mod settings;
mod store;
mod text_input;
mod theme;
mod ui;

use gpui::{
    App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size,
};
use gpui_platform::application;

use crate::browser::Browser;
use crate::theme::{BASELINE_SEED, Contrast, Theme, ThemeSpec, ThemeStyle};

fn main() {
    logging::init(&platform::profile_dir());

    application().with_assets(assets::Assets).run(|cx: &mut App| {
        cx.bind_keys(text_input::key_bindings(cx));
        cx.bind_keys(browser::key_bindings(cx));
        // Thème provisoire : la fenêtre installe celui des réglages en s'ouvrant.
        cx.set_global(Theme::new(ThemeSpec {
            seed: BASELINE_SEED,
            dark: false,
            style: ThemeStyle::default(),
            contrast: Contrast::default(),
        }));
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        // Pour les essais automatisés : ouvrir la fenêtre sans prendre le
        // focus de l'application en cours d'utilisation.
        let activate = std::env::var_os("TITANFOX_NO_ACTIVATE").is_none();
        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("TitanFox".into()),
                // La barre d'onglets tient lieu de barre de titre.
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_min_size: Some(size(px(520.), px(360.))),
            focus: activate,
            app_id: Some("TitanFox".into()),
            ..Default::default()
        };
        // Les arguments sont des adresses à ouvrir ; les options (« --… »)
        // ne nous concernent pas.
        let initial: Vec<String> = std::env::args().skip(1).filter(|arg| !arg.starts_with("--")).collect();
        cx.open_window(options, |window, cx| cx.new(|cx| Browser::new(initial, window, cx)))
            .detach_and_log_err(cx);
        if activate {
            cx.activate(true);
        }
    });
}

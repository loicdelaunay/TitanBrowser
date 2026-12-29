//! TitanFox — le shell : fenêtres, onglets et réglages, dessinés avec GPUI en
//! Material Design 3. Les pages web sont affichées par un second processus,
//! `titanfox-engine` (Servo), piloté par les messages de `titanfox-ipc`.

// Jamais de fenêtre de console derrière le navigateur : le journal est
// dans data/logs/shell.log.
#![windows_subsystem = "windows"]

mod app_links;
mod apps;
mod assets;
mod browser;
mod engine;
mod extensions;
mod force_update;
mod import;
mod instance;
mod keys;
mod logging;
mod mcp;
mod network;
mod omnibox;
mod passwords;
mod platform;
mod profile;
mod profiles;
mod search_engines;
mod settings;
#[cfg(any(target_os = "macos", test))]
mod site_certificates;
#[cfg(any(target_os = "macos", test))]
mod site_icon;
mod store;
mod suggest;
mod sync;
mod text_input;
mod theme;
mod ui;
mod update;
#[cfg(target_os = "macos")]
mod webkit;
mod webview_folders;

use futures::StreamExt;
use gpui::{
    App, Bounds, Global, TitlebarOptions, WindowBounds, WindowHandle, WindowOptions, prelude::*, px,
    size,
};
use gpui_platform::application;

use crate::browser::{Browser, Mode, TabTransfer};
use crate::instance::Request;
use crate::profile::Profile;
use crate::store::Store;
use crate::theme::{BASELINE_SEED, Contrast, Theme, ThemeSpec, ThemeStyle};

/// Profil de l'instance, partagé par toutes les fenêtres.
struct AppProfile(Profile);

impl Global for AppProfile {}

/// Gestionnaire de téléchargements, commun à toutes les fenêtres.
pub struct Downloads(pub titanfox_downloads::Manager);

impl Global for Downloads {}

/// Applique les réglages de téléchargement au gestionnaire.
pub fn configure_downloads(settings: &crate::settings::Settings, cx: &mut gpui::App) {
    let manager = &cx.global::<Downloads>().0;
    let dir = settings.download_dir.as_ref().map(std::path::PathBuf::from).unwrap_or_else(platform::downloads_dir);
    manager.set_default_dir(dir);
    manager.set_max_segments(settings.download_segments.clamp(1, 16));
    manager.set_max_concurrent(usize::from(settings.download_concurrent.max(1)));
}

fn main() {
    // Relancé avec les droits d'administrateur pour installer une mise à jour.
    if let Some(parent) = force_update::requested(std::env::args().skip(1)) {
        force_update::run(parent);
        return;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let profile = profiles::choose(&args);
    // Lancé par un assistant : pont vers le serveur MCP, sans fenêtre.
    if std::env::args().nth(1).as_deref() == Some("--mcp") {
        mcp::run_stdio(&profile.data_dir);
        return;
    }
    let request = Request::from_args(args);

    // TitanFox tourne déjà (peut-être en arrière-plan) : il prend la demande.
    if instance::forward(&profile.data_dir, &request) {
        return;
    }

    logging::init(&profile.logs_dir());
    logging::chrono("shell lancé");
    // Dossiers de WebView2 : un seul pour le navigateur (l'ancien, propre au
    // GPU et au défilement, est repris), dossiers privés restés effacés.
    {
        let settings = settings::SettingsFile::load(&profile.data_dir).settings;
        webview_folders::prepare(&profile.data_dir, browser::gpu_name(settings.gpu), settings.smooth_scrolling);
        network::start(&settings.network);
    }
    if let Some(dir) = profile::exe_dir() {
        update::cleanup(&dir);
        // Mise à jour téléchargée en arrière-plan et pas encore installée :
        // aucune autre instance ne tourne (voir `forward`), ses fichiers
        // peuvent prendre la place des anciens, puis la nouvelle version
        // est relancée avec les mêmes arguments.
        // Un autre profil ouvert se sert des fichiers à remplacer : au prochain lancement.
        if let Some(dir) = update::self_update_dir(profile.portable).filter(|_| profiles::others_running().is_empty()) {
            let staging = profiles::base_dir().join(update::STAGING_DIR);
            match update::apply_staged(&staging, &dir, &update::Version::current()) {
                Ok(Some(version)) => {
                    log::info!("mise à jour {version} installée au démarrage");
                    match std::process::Command::new(update::shell_path(&dir)).args(std::env::args_os().skip(1)).spawn() {
                        Ok(_) => return,
                        Err(error) => log::error!("relance après la mise à jour : {error}"),
                    }
                },
                Ok(None) => {},
                Err(error) => log::error!("installation de la mise à jour préparée : {error:#}"),
            }
        }
    }
    let requests = instance::listen(&profile.data_dir)
        .inspect_err(|error| log::warn!("instance unique indisponible : {error}"))
        .ok();

    let app = application().with_assets(assets::Assets);
    // macOS remet ainsi les liens des autres applications et les fichiers
    // déposés sur l'icône, que TitanFox tourne déjà ou vienne d'être lancé
    // pour eux (ils arrivent alors juste avant le démarrage de l'interface).
    let (opened, mut system_urls) = futures::channel::mpsc::unbounded::<Vec<String>>();
    app.on_open_urls(move |urls| drop(opened.unbounded_send(urls)));
    let mut request = request;
    app.run(move |cx: &mut App| {
        logging::chrono("interface prête");
        // Téléchargements : l'état est dans le profil, ceux qui tournaient reprennent.
        let downloads = titanfox_downloads::Manager::new(profile.data_dir.join("downloads"), platform::downloads_dir());
        cx.set_global(Downloads(downloads));
        configure_downloads(&settings::SettingsFile::load(&profile.data_dir).settings, cx);
        // Synchronisation : un seul service pour toutes les fenêtres.
        sync::hub::init(&profile, cx);
        mcp::init(&profile.data_dir, cx);
        cx.set_global(AppProfile(profile));
        cx.bind_keys(text_input::key_bindings(cx));
        #[cfg(target_os = "macos")]
        set_mac_menus(cx);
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
        cx.on_app_quit(|cx| {
            cx.global::<Downloads>().0.shutdown();
            passwords::clipboard::clear_now();
            instance::release(&cx.global::<AppProfile>().0.data_dir);
            async {}
        })
        .detach();

        while let Ok(urls) = system_urls.try_recv() {
            request.urls.extend(urls);
        }
        handle_request(request, cx);
        cx.spawn(async move |cx| {
            while let Some(urls) = system_urls.next().await {
                // Fenêtre principale encore en train de s'ouvrir : une seconde
                // s'ouvrirait à côté.
                for _ in 0..50 {
                    if cx.update(|cx| main_window(cx).is_some()) {
                        break;
                    }
                    cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                }
                cx.update(|cx| handle_request(Request { urls, ..Request::default() }, cx));
            }
        })
        .detach();
        if let Some(mut requests) = requests {
            cx.spawn(async move |cx| {
                while let Some(request) = requests.next().await {
                    cx.update(|cx| handle_request(request, cx));
                }
            })
            .detach();
        }
    });
}

gpui::actions!(titanfox, [Quit]);

/// Menus de macOS : sans menu Édition, ⌘C, ⌘V, ⌘X, ⌘A et ⌘Z ne marchent pas
/// dans les pages (WebKit les reçoit par les menus de l'application).
#[cfg(target_os = "macos")]
fn set_mac_menus(cx: &mut App) {
    use gpui::{Menu, MenuItem, OsAction};
    cx.on_action(|_: &Quit, cx: &mut App| cx.quit());
    cx.bind_keys([gpui::KeyBinding::new("cmd-q", Quit, None)]);
    cx.set_menus(vec![
        Menu { name: "TitanFox".into(), items: vec![MenuItem::action("Quitter TitanFox", Quit)], disabled: false },
        Menu {
            name: "Édition".into(),
            disabled: false,
            items: vec![
                MenuItem::os_action("Annuler", text_input::Undo, OsAction::Undo),
                MenuItem::os_action("Rétablir", text_input::Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Couper", text_input::Cut, OsAction::Cut),
                MenuItem::os_action("Copier", text_input::Copy, OsAction::Copy),
                MenuItem::os_action("Coller", text_input::Paste, OsAction::Paste),
                MenuItem::os_action("Tout sélectionner", text_input::SelectAll, OsAction::SelectAll),
            ],
        },
    ]);
}

/// Fenêtre principale du navigateur, si elle existe.
fn main_window(cx: &mut App) -> Option<WindowHandle<Browser>> {
    cx.windows().into_iter().filter_map(|w| w.downcast::<Browser>()).find(|w| w.read(cx).is_ok_and(Browser::is_main))
}

/// Ouvre une adresse avec le WebView du système (PDF, impression depuis Servo).
pub fn open_viewer_window(url: String, print: bool, cx: &mut gpui::App) {
    cx.defer(move |cx| {
        let profile = cx.global::<AppProfile>().0.clone();
        let options = window_options("TitanFox", true, None, cx);
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| Browser::new(Mode::Viewer { print }, vec![url], true, profile, window, cx))
        })
        .detach_and_log_err(cx);
    });
}

/// Ouvre une fenêtre de navigation privée (Ctrl+Maj+N).
pub fn open_private_window(urls: Vec<String>, cx: &mut gpui::App) {
    cx.defer(move |cx| open_private_window_task(urls, cx).detach_and_log_err(cx));
}

/// La même, pour qui attend la fenêtre (hors de la mise à jour d'une autre).
pub fn open_private_window_task(urls: Vec<String>, cx: &mut App) -> gpui::Task<anyhow::Result<WindowHandle<Browser>>> {
    let profile = cx.global::<AppProfile>().0.clone();
    let options = window_options("Navigation privée — TitanFox", true, None, cx);
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| Browser::new(Mode::Private, urls, true, profile, window, cx))
    })
}

/// Ouvre une nouvelle fenêtre du navigateur avec un onglet détaché (glisser-déposer
/// hors de la barre d'onglets ou menu « Déplacer dans une nouvelle fenêtre »).
pub fn open_detached_window(urls: Vec<String>, origin_px: Option<(i32, i32)>, scale: f32, cx: &mut gpui::App) {
    cx.defer(move |cx| {
        let profile = cx.global::<AppProfile>().0.clone();
        let origin = origin_px.map(|(x, y)| {
            let scale = scale.max(0.5);
            gpui::point(px((x as f32 / scale - 240.).max(0.)), px((y as f32 / scale - 20.).max(0.)))
        });
        let options = window_options("TitanFox", true, origin, cx);
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| Browser::new(Mode::Window, urls, true, profile, window, cx))
        })
        .detach_and_log_err(cx);
    });
}

/// Ouvre une nouvelle fenêtre du navigateur avec un lot d'onglets/groupes transférés.
pub fn open_detached_transfer(
    transfer: TabTransfer,
    origin_px: Option<(i32, i32)>,
    scale: f32,
    private: bool,
    cx: &mut gpui::App,
) {
    cx.defer(move |cx| {
        let profile = cx.global::<AppProfile>().0.clone();
        let origin = origin_px.map(|(x, y)| {
            let scale = scale.max(0.5);
            gpui::point(px((x as f32 / scale - 240.).max(0.)), px((y as f32 / scale - 20.).max(0.)))
        });
        let (title, mode) = if private {
            ("Navigation privée — TitanFox", Mode::Private)
        } else {
            ("TitanFox", Mode::Window)
        };
        let options = window_options(title, true, origin, cx);
        cx.open_window(options, move |window, cx| {
            cx.new(|cx| Browser::new_with_transfer(mode, transfer, true, profile, window, cx))
        })
        .detach_and_log_err(cx);
    });
}

fn handle_request(request: Request, cx: &mut App) {
    if let Some(id) = request.app {
        open_app_window(id, cx);
        return;
    }
    // Passage d'un profil à l'autre : sa fenêtre revient, sans en ouvrir une de plus.
    if request.focus && let Some(window) = main_window(cx) {
        let _ = window.update(cx, |browser, window, cx| browser.reveal(Vec::new(), window, cx));
        cx.activate(true);
        return;
    }
    // Fenêtres du navigateur visibles (principale ou autres).
    let visible = cx
        .windows()
        .into_iter()
        .filter_map(|w| w.downcast::<Browser>())
        .any(|w| w.read(cx).is_ok_and(|b| b.is_visible() && b.session_key().is_some()));
    match main_window(cx) {
        Some(window) => {
            // Nouvelle instance sans adresse alors que TitanFox est ouvert : la
            // dernière fenêtre fermée revient (avec ses onglets), sinon une
            // fenêtre vide, comme Firefox.
            if visible && request.urls.is_empty() && !request.background {
                reopen_closed_window(cx);
                return;
            }
            let hidden = !visible;
            let _ = window.update(cx, |browser, window, cx| browser.reveal(request.urls, window, cx));
            // Mode arrière-plan, tout avait été fermé : les autres fenêtres reviennent aussi.
            if hidden && !request.background {
                restore_other_windows(window, cx);
            }
        },
        None => open_main_window(request.urls, !request.background, cx),
    }
}

/// Rouvre la dernière fenêtre fermée parmi d'autres, sinon une fenêtre vide.
pub fn reopen_closed_window(cx: &mut App) {
    let profile = cx.global::<AppProfile>().0.clone();
    let closed = Store::open(&profile.database)
        .ok()
        .and_then(|store| store.window_sessions().ok())
        .and_then(|sessions| crate::store::last_closed_window(&sessions));
    match closed {
        Some(session) => open_restored_window(session, cx),
        None => open_detached_window(Vec::new(), None, 1.0, cx),
    }
}

/// Rouvre la session `key`. Avec `replaced`, elle prend la place de cette
/// fenêtre, qui se ferme une fois la nouvelle affichée (ses onglets gardés).
pub fn open_closed_window(key: String, replaced: Option<WindowHandle<Browser>>, cx: &mut App) {
    cx.defer(move |cx| {
        let profile = cx.global::<AppProfile>().0.clone();
        let store = Store::open(&profile.database).ok();
        let session = store.and_then(|store| store.window_sessions().ok()).and_then(|list| list.into_iter().find(|s| s.key == key));
        let Some(mut session) = session else { return };
        if let Some(replaced) = replaced
            && let Ok(geometry) = replaced.read(cx).map(Browser::geometry)
        {
            session.geometry = geometry.or(session.geometry);
        }
        let opened = open_session_window(session, cx);
        cx.spawn(async move |cx| match opened.await {
            Ok(_) => {
                if let Some(replaced) = replaced {
                    let _ = replaced.update(cx, |browser, window, cx| browser.close_replaced(window, cx));
                }
            },
            Err(error) => log::error!("fenêtre non rouverte : {error:#}"),
        })
        .detach();
    });
}

/// Ouvre une fenêtre du navigateur avec les onglets d'une session.
pub fn open_restored_window(session: crate::store::WindowSession, cx: &mut App) {
    open_session_window(session, cx).detach_and_log_err(cx);
}

fn open_session_window(session: crate::store::WindowSession, cx: &mut App) -> gpui::Task<anyhow::Result<WindowHandle<Browser>>> {
    let profile = cx.global::<AppProfile>().0.clone();
    let mut options = window_options("TitanFox", true, None, cx);
    if let Some(bounds) = saved_bounds(session.geometry, cx) {
        options.window_bounds = Some(bounds);
    }
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| Browser::new_restored(Mode::Window, session, true, profile, window, cx))
    })
}

/// Après le mode arrière-plan : les fenêtres de la dernière fois autres que la principale.
fn restore_other_windows(main: WindowHandle<Browser>, cx: &mut App) {
    let main_key = main.read(cx).ok().and_then(|b| b.session_key().map(str::to_owned));
    if !main.read(cx).is_ok_and(Browser::restores_sessions) {
        return;
    }
    let profile = cx.global::<AppProfile>().0.clone();
    let Ok(store) = Store::open(&profile.database) else { return };
    for session in crate::browser::windows_to_restore(&store) {
        if Some(&session.key) != main_key.as_ref() {
            open_restored_window(session, cx);
        }
    }
}

/// Place enregistrée d'une fenêtre, si elle tient encore sur un écran
/// branché (sinon, centrée comme une nouvelle) ; agrandie si elle l'était.
fn saved_bounds(geometry: Option<store::WindowGeometry>, cx: &App) -> Option<WindowBounds> {
    let geometry = geometry?;
    if geometry.width < 520. || geometry.height < 360. {
        return None;
    }
    let bounds = Bounds::new(gpui::point(px(geometry.x), px(geometry.y)), size(px(geometry.width), px(geometry.height)));
    // La barre d'onglets doit rester attrapable sur un écran présent.
    let grab = gpui::point(px(geometry.x + 60.), px(geometry.y + 16.));
    let bounds = if geometry.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) };
    cx.displays().iter().any(|display| display.bounds().contains(&grab)).then_some(bounds)
}

/// Place de la fenêtre que la fenêtre principale va reprendre au lancement.
fn main_window_geometry(profile: &profile::Profile) -> Option<store::WindowGeometry> {
    if !settings::SettingsFile::load(&profile.data_dir).settings.restore_session {
        return None;
    }
    let store = Store::open(&profile.database).ok()?;
    crate::browser::windows_to_restore(&store).into_iter().next()?.geometry
}

fn window_options(title: &str, visible: bool, origin: Option<gpui::Point<gpui::Pixels>>, cx: &mut App) -> WindowOptions {
    // Pour les essais automatisés : ne pas prendre le focus de
    // l'application en cours d'utilisation.
    let activate = visible && std::env::var_os("TITANFOX_NO_ACTIVATE").is_none();
    let window_size = size(px(1280.), px(820.));
    let bounds = match origin {
        Some(origin) => Bounds::new(origin, window_size),
        None => Bounds::centered(None, window_size, cx),
    };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(title.to_owned().into()),
            // La barre d'onglets tient lieu de barre de titre.
            appears_transparent: true,
            // macOS : boutons de la fenêtre centrés sur la barre d'onglets ;
            // le navigateur les replace selon la barre qui sert de titre.
            traffic_light_position: Some(gpui::point(px(14.), px(14.))),
        }),
        window_min_size: Some(size(px(520.), px(360.))),
        focus: activate,
        show: visible,
        app_id: Some("TitanFox".into()),
        ..Default::default()
    }
}

fn open_main_window(urls: Vec<String>, visible: bool, cx: &mut App) {
    let profile = cx.global::<AppProfile>().0.clone();
    let mut options = window_options("TitanFox", visible, None, cx);
    // Place de la fenêtre dont elle reprend la session (la première à rouvrir).
    if let Some(bounds) = saved_bounds(main_window_geometry(&profile), cx) {
        options.window_bounds = Some(bounds);
    }
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| Browser::new(Mode::Main, urls, visible, profile, window, cx))
    })
    .detach_and_log_err(cx);
    if visible && std::env::var_os("TITANFOX_NO_ACTIVATE").is_none() {
        cx.activate(true);
    }
}

/// Ouvre (ou montre) la fenêtre d'une application web installée.
pub fn open_app_window(id: i64, cx: &mut App) {
    let existing = cx.windows().into_iter().filter_map(|w| w.downcast::<Browser>()).find(|w| {
        w.read(cx).is_ok_and(|browser| browser.app_id() == Some(id))
    });
    if let Some(window) = existing {
        let _ = window.update(cx, |_, window, _| window.activate_window());
        return;
    }
    let profile = cx.global::<AppProfile>().0.clone();
    let app = Store::open(&profile.database).ok().and_then(|store| store.app(id).ok().flatten());
    let Some(app) = app else {
        log::warn!("application {id} introuvable");
        // Le raccourci pointe vers une application désinstallée : on ouvre
        // le navigateur à la place.
        handle_request(Request::default(), cx);
        return;
    };
    let options = window_options(&app.name, true, None, cx);
    cx.open_window(options, move |window, cx| {
        cx.new(|cx| Browser::new(Mode::App(app), Vec::new(), true, profile, window, cx))
    })
    .detach_and_log_err(cx);
    cx.activate(true);
}

/// Ouvre une adresse dans la fenêtre principale (depuis une application web).
pub fn open_in_main_window(url: String, cx: &mut App) {
    cx.defer(move |cx| handle_request(Request { urls: vec![url], ..Request::default() }, cx));
}

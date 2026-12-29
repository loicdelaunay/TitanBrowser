//! Scripts du mode lecture, en JSON, pour l'essai dans un vrai Chromium
//! (`tests/lecture.mjs`).

use titanfox_ipc::{DarkModeConfig, DarkModeMode, PerformanceConfig, PrivacyConfig};
use titanfox_pages::aloud::{self, Command};
use titanfox_pages::reader::{EnterOptions, ReaderLook, ReaderTheme, check_script, enter_script, exit_script, look_script};

/// Script des pages avec le mode sombre actif, dans chacun de ses modes.
fn dark_script(mode: DarkModeMode) -> String {
    let config = DarkModeConfig { active_now: true, mode, ..DarkModeConfig::default() };
    titanfox_pages::scripts::build_document_script(&PrivacyConfig::default(), &PerformanceConfig::default(), &config)
}

fn main() {
    let enter = |always, manual| {
        enter_script(&EnterOptions { token: "jeton", site: "exemple.fr", always, manual, look: ReaderLook::default() })
    };
    let sepia = ReaderLook { theme: ReaderTheme::Sepia, font_size: 24, serif: false, width: 52, line_height: 195 };
    let dark = [DarkModeMode::Dynamic, DarkModeMode::Filter, DarkModeMode::FilterPlus, DarkModeMode::Static, DarkModeMode::Dim].map(dark_script);
    let aloud = |command| aloud::command_script(&command);
    let voices = [("fr".to_owned(), "voix-paul".to_owned())].into();
    println!(
        "{}",
        serde_json::json!({
            "check": check_script(),
            "enter": enter(Some(false), true),
            "private": enter(None, false),
            "look": look_script(sepia, Some(true)),
            "exit": exit_script(),
            "dark": dark,
            "aloud": {
                "start": aloud::start_script("voix", &aloud::AloudSettings { rate: 1.5, voices }),
                "toggle": aloud(Command::Toggle),
                "next": aloud(Command::Next),
                "previous": aloud(Command::Previous),
                "rate": aloud(Command::Rate(2.0)),
                "voice": aloud(Command::Voice("voix-anne".into())),
                "stop": aloud(Command::Stop),
                "active": aloud::ACTIVE_SCRIPT,
            },
        })
    );
}

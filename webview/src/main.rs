//! Processus moteur de TitanFox basé sur le WebView du système (WebView2
//! sous Windows, c'est-à-dire le moteur Chromium d'Edge).
//!
//! Il remplace `titanfox-engine` (Servo) quand l'utilisateur le choisit : même
//! protocole (`titanfox-ipc`), même intégration dans la fenêtre du shell. Les
//! menus contextuels, listes déroulantes, dialogues et outils de développement
//! sont ceux du WebView.

// Jamais de console : le moteur est lancé par le shell.
#![windows_subsystem = "windows"]

#[cfg(windows)]
mod app;
mod devtools;
#[cfg(windows)]
mod lists;
mod loads;
mod popup;
#[cfg(windows)]
mod scripts;

use std::process::ExitCode;

#[cfg(windows)]
fn run() -> Result<(), String> {
    app::run()
}

#[cfg(not(windows))]
fn run() -> Result<(), String> {
    Err("le WebView du système n'est pas encore pris en charge sur ce système".into())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("titanfox-webview : {error}");
            ExitCode::FAILURE
        },
    }
}

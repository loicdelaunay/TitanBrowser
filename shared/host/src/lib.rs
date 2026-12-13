//! Code commun aux processus moteurs de TitanFox : le moteur Servo
//! (`titanfox-engine`) et le moteur basé sur le WebView du système
//! (`titanfox-webview`). Tous deux affichent les pages dans une fenêtre posée
//! sur celle du shell et obéissent au même protocole (`titanfox-ipc`).

pub use titanfox_pages::blocker;
pub mod config;
pub mod ipc;
pub mod links;
pub mod platform;
pub mod shortcuts;

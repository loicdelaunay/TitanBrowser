//! Contenu des pages, commun à tous les moteurs de TitanFox (WebView2 et
//! Servo sur ordinateur, WebView d'Android) : bloqueur de publicités, scripts
//! injectés dans les pages (mode sombre, anti-flashs blancs, confidentialité,
//! couleur de thème) et catalogue des listes de filtres.

pub mod blocker;
pub mod catalog;
pub mod dark;
pub mod dnr;
pub mod scripts;
pub mod user_agent;

//! Contenu des pages, commun à tous les moteurs de TitanFox (WebView2 et
//! Servo sur ordinateur, WebView d'Android) : bloqueur de publicités, scripts
//! injectés dans les pages (mode sombre, anti-flashs blancs, confidentialité,
//! couleur de thème), catalogue des listes de filtres et conversion des
//! listes pour les bloqueurs intégrés aux moteurs (WebView2, WebKit).

pub mod aloud;
pub mod blocker;
pub mod catalog;
pub mod content_rules;
pub mod dark;
pub mod dnr;
pub mod forms;
pub mod http_login;
pub mod geolocation;
pub mod notifications;
pub mod reader;
pub mod passwords;
pub mod scripts;
pub mod user_agent;

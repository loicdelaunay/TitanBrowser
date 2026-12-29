//! Notifications des sites sur Android : le script des pages et la lecture de
//! ses messages (`titanfox_pages::notifications`), communs avec le Mac.

use std::collections::HashMap;

use titanfox_pages::notifications::{self as notify, Event, PageMessage, Permission};

/// Message du script des pages.
#[derive(Clone, Debug, PartialEq, uniffi::Enum)]
pub enum SiteNotificationMessage {
    /// La page demande l'autorisation : répondre par [`site_notification_permission`].
    Ask,
    Show { notice: SiteNotice },
    Close { id: u64 },
}

/// Notification à montrer.
#[derive(Clone, Debug, PartialEq, uniffi::Record)]
pub struct SiteNotice {
    /// Numéro à rendre à la page ([`site_notification_event`]).
    pub id: u64,
    pub title: String,
    pub body: String,
    /// Remplace la précédente du même site avec la même étiquette ; vide : aucune.
    pub tag: String,
    pub silent: bool,
    /// Se signale de nouveau quand elle en remplace une autre.
    pub renotify: bool,
}

/// Script de chaque document ; `decisions` : sites déjà autorisés ou refusés.
#[uniffi::export]
pub fn site_notification_script(decisions: HashMap<String, bool>, incognito: bool) -> String {
    if incognito { notify::private_script() } else { notify::document_script(decisions.iter().map(|(origin, allow)| (origin.as_str(), *allow))) }
}

/// Lit un message de page (préfixe `__tf_notify:` compris) ; `None` s'il est mal formé.
#[uniffi::export]
pub fn site_notification_message(message: String) -> Option<SiteNotificationMessage> {
    Some(match notify::parse(message.strip_prefix(notify::MESSAGE_PREFIX)?)? {
        PageMessage::Ask => SiteNotificationMessage::Ask,
        PageMessage::Close(id) => SiteNotificationMessage::Close { id },
        PageMessage::Show(n) => SiteNotificationMessage::Show {
            notice: SiteNotice { id: n.id, title: n.title, body: n.body, tag: n.tag, silent: n.silent, renotify: n.renotify },
        },
    })
}

/// Répond à la page ; `allow` absent : question restée sans réponse.
#[uniffi::export]
pub fn site_notification_permission(allow: Option<bool>) -> String {
    notify::permission_script(Permission::from_decision(allow))
}

/// Rapporte à la page ce qui arrive à sa notification : « show », « click »,
/// « close » ou « error ».
#[uniffi::export]
pub fn site_notification_event(id: u64, event: String) -> String {
    Event::from_name(&event).map(|event| notify::event_script(id, event)).unwrap_or_default()
}

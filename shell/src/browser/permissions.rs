//! Autorisations des sites (caméra, micro, position, notifications…) :
//! demande à l'utilisateur, mémorisation par site, panneau du cadenas.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::rc::Rc;

use gpui::{AnyElement, Anchor, ClickEvent, Context, Window, anchored, deferred, div, point, prelude::*, px};
use titanfox_ipc::{Rect, ShellMsg, TabId};

use super::overlay::{MenuEntry, MenuItem};
use super::{Browser, now};
use crate::app_links;
use crate::assets::Icon;
use crate::settings::EngineKind;
use crate::theme::{Theme, Typography, ic, sp};
use crate::ui::{filled_button, icon, text_button};

/// Demande en attente de la réponse de l'utilisateur.
pub(super) struct PermissionPrompt {
    pub tab: TabId,
    pub request: u64,
    pub origin: String,
    pub kind: String,
}

/// Lien qu'aucune application installée n'ouvre : simple information.
const NO_APP: &str = "sans-app:";

/// Le site est autorisé, mais macOS refuse à TitanFox les notifications ou la
/// position : simple information, donnée par le moteur.
const SYSTEM_DENIED: &str = "system_";

/// Libellé et icône d'une autorisation.
pub(super) fn describe(kind: &str) -> (String, Icon) {
    if let Some(scheme) = app_links::scheme_of(kind) {
        let app = crate::platform::app_for_scheme(scheme);
        return (app.map_or_else(|| format!("ouvrir une autre application (liens « {scheme}: »)"), |app| format!("ouvrir {app}")), Icon::OpenInNew);
    }
    let (what, glyph) = match kind {
        "camera" => ("utiliser votre caméra", Icon::Videocam),
        "microphone" => ("utiliser votre micro", Icon::Mic),
        "geolocation" => ("connaître votre position", Icon::LocationOn),
        "notifications" => ("afficher des notifications", Icon::Notifications),
        "clipboard" => ("lire le presse-papiers", Icon::ContentPaste),
        "midi" => ("contrôler vos appareils MIDI", Icon::Sensors),
        "sensors" => ("utiliser les capteurs de mouvement", Icon::Sensors),
        "downloads" => ("télécharger plusieurs fichiers", Icon::Download),
        "window_management" => ("gérer les fenêtres sur vos écrans", Icon::OpenInNew),
        "local_fonts" => ("utiliser les polices de votre ordinateur", Icon::Description),
        "file_access" => ("modifier des fichiers de votre ordinateur", Icon::Folder),
        "bluetooth" => ("utiliser le Bluetooth", Icon::Sensors),
        _ => ("utiliser une fonction de votre appareil", Icon::Info),
    };
    (what.to_owned(), glyph)
}

/// Nom court d'une autorisation (réglages, panneau du cadenas).
pub(super) fn kind_name(kind: &str) -> String {
    if let Some(scheme) = app_links::scheme_of(kind) {
        return format!("Liens {scheme}:");
    }
    match kind {
        "camera" => "Caméra",
        "microphone" => "Micro",
        "geolocation" => "Position",
        "notifications" => "Notifications",
        "clipboard" => "Presse-papiers",
        "midi" => "Appareils MIDI",
        "sensors" => "Capteurs",
        "downloads" => "Téléchargements multiples",
        "window_management" => "Gestion des fenêtres",
        "local_fonts" => "Polices de l'ordinateur",
        "file_access" => "Fichiers",
        "bluetooth" => "Bluetooth",
        _ => "Autre",
    }
    .to_owned()
}

/// Réponse immédiate, sans demander : `Some(autorisé)`.
fn automatic_answer(kind: &str, engine: EngineKind) -> Option<bool> {
    match kind {
        // Sans risque : lecture automatique des médias, stockage durable,
        // manettes, écran allumé.
        "autoplay" | "storage" | "gamepad" | "wake_lock" => Some(true),
        // Servo ne sait pas encore fournir caméra, micro ni position : refus.
        _ if engine == EngineKind::Servo => Some(false),
        _ if app_links::scheme_of(kind).is_some() => None,
        "camera" | "microphone" | "geolocation" | "notifications" | "clipboard" | "midi" | "sensors"
        | "downloads" | "window_management" | "local_fonts" | "file_access" => None,
        _ => Some(false),
    }
}

/// Nom affiché d'une origine : son hôte.
pub(super) fn origin_host(origin: &str) -> String {
    url::Url::parse(origin).ok().and_then(|url| url.host_str().map(str::to_owned)).unwrap_or_else(|| origin.to_owned())
}

/// Origine d'une adresse : « https://exemple.fr ».
pub(super) fn origin_of(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| url.origin().ascii_serialization())
}

impl Browser {
    /// Demande d'autorisation d'une page.
    pub(super) fn on_permission_request(&mut self, tab: TabId, request: u64, origin: String, kind: String, cx: &mut Context<Self>) {
        if kind.starts_with(SYSTEM_DENIED) {
            self.permission_prompts.push(PermissionPrompt { tab, request, origin, kind });
            cx.notify();
            return;
        }
        let engine = self.settings().engine;
        if let Some(allow) = automatic_answer(&kind, engine) {
            self.send(ShellMsg::PermissionResult { request, allow });
            return;
        }
        // Rien à autoriser si aucune application n'ouvre ce lien.
        if let Some(scheme) = app_links::scheme_of(&kind)
            && cfg!(target_os = "macos")
            && crate::platform::app_for_scheme(scheme).is_none()
        {
            let kind = format!("{NO_APP}{scheme}");
            self.permission_prompts.push(PermissionPrompt { tab, request, origin, kind });
            cx.notify();
            return;
        }
        let remembered = if self.is_private() {
            self.private_permissions.get(&(origin.clone(), kind.clone())).copied()
        } else {
            self.store.as_ref().and_then(|store| store.permission(&origin, &kind).ok().flatten())
        };
        if let Some(allow) = remembered {
            self.send(ShellMsg::PermissionResult { request, allow });
            return;
        }
        self.permission_prompts.push(PermissionPrompt { tab, request, origin, kind });
        cx.notify();
    }

    /// Réponse de l'utilisateur ; `remember` : enregistrée pour le site.
    pub(super) fn answer_permission(&mut self, request: u64, allow: bool, remember: bool, cx: &mut Context<Self>) {
        let Some(position) = self.permission_prompts.iter().position(|p| p.request == request) else { return };
        let prompt = self.permission_prompts.remove(position);
        self.send(ShellMsg::PermissionResult { request, allow });
        if remember && self.is_private() {
            // Rien sur le disque : la décision dure le temps de la fenêtre.
            self.private_permissions.insert((prompt.origin.clone(), prompt.kind.clone()), allow);
        } else if remember {
            self.with_store(|store| store.set_permission(&prompt.origin, &prompt.kind, allow, now()));
            self.send_notice_decisions();
        }
        // La même demande, en double (caméra puis micro d'une visio…), reçoit
        // la même réponse.
        let same: Vec<u64> = self
            .permission_prompts
            .iter()
            .filter(|p| p.tab == prompt.tab && p.origin == prompt.origin && p.kind == prompt.kind)
            .map(|p| p.request)
            .collect();
        for other in same {
            self.permission_prompts.retain(|p| p.request != other);
            self.send(ShellMsg::PermissionResult { request: other, allow });
        }
        self.permission_rect.set(None);
        self.sync_occlusion();
        cx.notify();
    }

    /// WebKit n'a pas de notifications : TitanFox les fournit aux pages, qui
    /// doivent savoir d'avance si leur site est autorisé. Rien n'est envoyé
    /// si rien n'a changé.
    pub(super) fn send_notice_decisions(&mut self) {
        if !cfg!(target_os = "macos") || self.is_private() {
            return;
        }
        let Some(all) = self.store.as_ref().and_then(|store| store.permissions().ok()) else { return };
        let decisions: BTreeMap<String, bool> = all
            .into_iter()
            .filter(|p| p.kind == titanfox_pages::notifications::PERMISSION)
            .map(|p| (p.origin, p.allow))
            .collect();
        if self.sent_notice_decisions.as_ref() != Some(&decisions) {
            self.sent_notice_decisions = Some(decisions.clone());
            self.send(ShellMsg::SetNotificationDecisions { decisions });
        }
    }

    /// L'onglet a fermé ou changé de site : ses demandes sont refusées.
    pub(super) fn drop_permission_prompts(&mut self, tab: TabId) {
        let dropped: Vec<u64> = self.permission_prompts.iter().filter(|p| p.tab == tab).map(|p| p.request).collect();
        if dropped.is_empty() {
            return;
        }
        self.permission_prompts.retain(|p| p.tab != tab);
        for request in dropped {
            self.send(ShellMsg::PermissionResult { request, allow: false });
        }
        self.permission_rect.set(None);
        self.sync_occlusion();
    }

    /// Demande de l'onglet affiché, sous la barre d'adresse.
    pub(super) fn render_permission_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let tab = self.tabs.get(self.active)?.id;
        let Some(prompt) = self.permission_prompts.iter().find(|p| p.tab == tab) else {
            if self.permission_rect.get().is_some() {
                self.permission_rect.set(None);
                self.sync_occlusion();
            }
            return None;
        };
        let theme = Theme::get(cx);
        let request = prompt.request;
        let missing = prompt.kind.strip_prefix(NO_APP).map(str::to_owned);
        // Page sans adresse (fenêtre vide) : rien à retenir pour elle.
        let nameless = prompt.origin.is_empty();
        let system = prompt.kind.starts_with(SYSTEM_DENIED);
        let (what, glyph) = match &missing {
            None if prompt.kind == "system_geolocation" => (
                "peut connaître votre position, mais macOS la refuse à TitanFox. Autorisez-la dans Réglages Système › Confidentialité et sécurité › Service de localisation.".to_owned(),
                Icon::LocationOn,
            ),
            None if system => (
                "peut afficher des notifications, mais macOS les refuse à TitanFox. Autorisez-les dans Réglages Système › Notifications › TitanFox.".to_owned(),
                Icon::Notifications,
            ),
            Some(scheme) => (format!("Aucune application de cet ordinateur n'ouvre les liens « {scheme}: »."), Icon::OpenInNew),
            None => {
                let (what, glyph) = describe(&prompt.kind);
                (format!("souhaite {what}"), glyph)
            },
        };
        let host = if nameless { "Cette page".to_owned() } else { origin_host(&prompt.origin) };
        let buttons = div().flex().justify_end().gap(sp(8.));
        let buttons = if missing.is_some() || system {
            buttons.child(filled_button("permission-close", "Fermer", &theme).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| this.answer_permission(request, false, false, cx),
            )))
        } else {
            buttons
                .child(text_button("permission-block", "Bloquer", theme.primary).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| this.answer_permission(request, false, !nameless, cx),
                )))
                .child(text_button("permission-once", "Autoriser cette fois", theme.primary).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| this.answer_permission(request, true, false, cx),
                )))
                .children((!nameless).then(|| {
                    filled_button("permission-allow", "Toujours", &theme).on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| this.answer_permission(request, true, true, cx),
                    ))
                }))
        };
        let panel = div()
            .w(px(380.))
            .p(sp(16.))
            .flex()
            .flex_col()
            .gap(sp(12.))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(sp(12.))
                    .child(icon(glyph, ic(24.), theme.primary))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(sp(2.))
                            .child(div().title_small().child(host))
                            .child(div().body_medium().text_color(theme.on_surface_variant).child(what)),
                    ),
            )
            .child(buttons);
        let slot: Rc<Cell<Option<Rect>>> = self.permission_rect.clone();
        let panel = self.floating(panel, slot, window, cx);
        // Sous le cadenas de la barre d'adresse.
        let position = self.suggest.bar_bounds.get().map_or(point(sp(120.), sp(92.)), |bar| {
            point(bar.origin.x, bar.origin.y + bar.size.height + sp(4.))
        });
        Some(
            deferred(anchored().position(position).anchor(Anchor::TopLeft).snap_to_window_with_margin(px(8.)).child(panel))
                .with_priority(1)
                .into_any_element(),
        )
    }

    /// Panneau du cadenas : connexion et autorisations du site affiché.
    pub(super) fn site_menu(&mut self) -> Vec<MenuEntry> {
        let Some(tab) = self.tabs.get(self.active) else { return Vec::new() };
        let url = tab.url.clone();
        let (secure, accepted) = (url.starts_with("https://") && !tab.certificate_accepted, tab.certificate_accepted);
        let mut entries: Vec<MenuEntry> = Vec::new();
        let Some(origin) = origin_of(&url) else { return entries };
        entries.push(MenuEntry::Header(origin_host(&origin).into()));
        entries.push(
            MenuItem::new(
                match (secure, accepted) {
                    (true, _) => "Connexion sécurisée",
                    (_, true) => "Certificat non reconnu, accepté par vous",
                    _ => "Connexion non sécurisée",
                },
                |_, _, _| {},
            )
                .icon(if secure { Icon::Lock } else { Icon::NoEncryption })
                .enabled(false)
                .into(),
        );
        // WebView2 garde lui-même ses exceptions, jusqu'à sa fermeture.
        if accepted && cfg!(target_os = "macos") {
            let url = url.clone();
            entries.push(
                MenuItem::new("Ne plus accepter ce certificat", move |this, _, cx| {
                    this.send(ShellMsg::ForgetCertificate { url: url.clone() });
                    this.reload(cx);
                })
                .icon(Icon::Delete)
                .into(),
            );
        }
        let decisions: Vec<(String, bool)> = self
            .store
            .as_ref()
            .and_then(|store| store.permissions().ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|p| p.origin == origin)
            .map(|p| (p.kind, p.allow))
            .collect();
        entries.push(MenuEntry::Separator);
        if decisions.is_empty() {
            entries.push(MenuEntry::Header("Aucune autorisation enregistrée pour ce site".into()));
        }
        for (kind, allow) in decisions {
            let (_, glyph) = describe(&kind);
            let label = format!("{} : {}", kind_name(&kind), if allow { "autorisé" } else { "bloqué" });
            let (origin, kind_owned) = (origin.clone(), kind.clone());
            entries.push(
                MenuItem::new(label, move |this, _, cx| {
                    this.with_store(|store| store.set_permission(&origin, &kind_owned, !allow, now()));
                    this.send_notice_decisions();
                    cx.notify();
                })
                .icon(glyph)
                .into(),
            );
        }
        let forget_origin = origin.clone();
        entries.push(MenuEntry::Separator);
        entries.push(
            MenuItem::new("Oublier les autorisations de ce site", move |this, _, cx| {
                let kinds: Vec<String> = this
                    .store
                    .as_ref()
                    .and_then(|store| store.permissions().ok())
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|p| p.origin == forget_origin)
                    .map(|p| p.kind)
                    .collect();
                for kind in kinds {
                    this.with_store(|store| store.remove_permission(&forget_origin, &kind));
                }
                this.send_notice_decisions();
                cx.notify();
            })
            .icon(Icon::Delete)
            .into(),
        );
        // Bloqueur : masquer un élément, bloquer tout le site.
        if let Some(host) = super::host_of(&url) {
            entries.push(MenuEntry::Separator);
            entries.push(
                MenuItem::new("Masquer un élément de la page…", |this, window, cx| this.start_element_picker(window, cx))
                    .icon(Icon::ArrowSelectorTool)
                    .into(),
            );
            let blocked = self.is_site_blocked(&host);
            entries.push(
                MenuItem::new(if blocked { "Débloquer ce site" } else { "Bloquer ce site" }, move |this, _, cx| {
                    this.toggle_site_block(&host, cx);
                })
                .icon(Icon::Shield)
                .into(),
            );
        }
        entries.push(
            MenuItem::new("Paramètres des autorisations…", |this, window, cx| {
                this.settings_category = super::settings_page::PRIVACY_CATEGORY;
                this.show_page(crate::omnibox::InternalPage::Settings, window, cx);
            })
            .icon(Icon::Settings)
            .into(),
        );
        entries
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn servo_refuses_device_permissions_without_asking() {
        assert_eq!(automatic_answer("camera", EngineKind::Servo), Some(false));
        assert_eq!(automatic_answer("geolocation", EngineKind::Servo), Some(false));
        assert_eq!(automatic_answer("camera", EngineKind::System), None);
        assert_eq!(automatic_answer("autoplay", EngineKind::System), Some(true));
        assert_eq!(automatic_answer("bluetooth", EngineKind::System), Some(false));
        assert_eq!(automatic_answer("app:claude", EngineKind::System), None);
        assert_eq!(kind_name("app:claude"), "Liens claude:");
    }

    #[test]
    fn origins_are_normalised() {
        assert_eq!(origin_of("https://www.exemple.fr/page?x=1").as_deref(), Some("https://www.exemple.fr"));
        assert_eq!(origin_of("http://localhost:3000/").as_deref(), Some("http://localhost:3000"));
        assert_eq!(origin_of("titanfox://settings"), None);
        assert_eq!(origin_host("https://meet.exemple.fr"), "meet.exemple.fr");
    }
}

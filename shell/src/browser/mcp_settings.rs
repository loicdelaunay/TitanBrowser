//! Réglages › Développeurs : serveur MCP (état, réseau local, clés d'accès,
//! configurations à copier) et débogage distant.

use gpui::{ClickEvent, ClipboardItem, Context, Div, Entity, SharedString, Window, div, prelude::*, px};
use titanfox_mcp::Access;

use super::settings_page::{Block, Row};
use super::{Browser, now_secs};
use crate::mcp::{McpHub, setup};
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography};
use crate::ui::{chip, filled_button, switch, text_button};

pub(super) struct McpSettings {
    name: Entity<TextInput>,
    port: Entity<TextInput>,
    /// Droits de la prochaine clé.
    access: Access,
}

/// Un des droits d'une clé.
#[derive(Clone, Copy)]
enum Right {
    Control,
    Files,
    Lan,
}

const RIGHTS: [(Right, &str); 3] = [(Right::Control, "Agir"), (Right::Files, "Fichiers du PC"), (Right::Lan, "Réseau local")];

impl Right {
    fn of(self, access: &mut Access) -> &mut bool {
        match self {
            Self::Control => &mut access.control,
            Self::Files => &mut access.files,
            Self::Lan => &mut access.lan,
        }
    }
}

impl McpSettings {
    pub(super) fn new(port: u16, window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let name = cx.new(|cx| TextInput::new("Nom de l'assistant (Claude, PC portable…)", window, cx));
        let port = cx.new(|cx| {
            let mut input = TextInput::new("47800", window, cx);
            input.set_text(port.to_string(), cx);
            input
        });
        cx.subscribe_in(&name, window, |this, _, event, _, cx| {
            if let TextInputEvent::Submit(_) = event {
                this.create_mcp_key(cx);
            }
        })
        .detach();
        cx.subscribe_in(&port, window, |this, _, event, _, cx| {
            if let TextInputEvent::Submit(_) = event {
                this.save_mcp_port(cx);
            }
        })
        .detach();
        Self { name, port, access: Access::default() }
    }
}

/// « il y a 5 min », pour le dernier usage d'une clé.
fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => "à l'instant".into(),
        60..3600 => format!("il y a {} min", seconds / 60),
        3600..86400 => format!("il y a {} h", seconds / 3600),
        _ => format!("il y a {} j", seconds / 86400),
    }
}

/// Port saisi, s'il est utilisable sans droits particuliers.
fn parse_port(text: &str) -> Option<u16> {
    text.trim().parse().ok().filter(|port| *port >= 1024)
}

impl Browser {
    fn create_mcp_key(&mut self, cx: &mut Context<Self>) {
        let name = self.mcp_settings.name.read(cx).text().to_owned();
        let access = self.mcp_settings.access;
        let Some(keys) = cx.global::<McpHub>().keys.clone() else { return };
        match keys.create(&name, access) {
            Ok((key, secret)) => {
                cx.global_mut::<McpHub>().revealed = Some((key.name, secret));
                self.mcp_settings.name.update(cx, |input, cx| input.set_text("", cx));
                self.mcp_settings.access = Access::default();
            },
            Err(error) => self.notice = Some(format!("Clé non créée : {error}")),
        }
        cx.notify();
    }

    fn save_mcp_port(&mut self, cx: &mut Context<Self>) {
        let text = self.mcp_settings.port.read(cx).text().to_owned();
        match parse_port(&text) {
            Some(port) => self.update_settings(cx, |s| s.mcp_port = port),
            None => {
                self.notice = Some("Le port doit être un nombre entre 1024 et 65535.".into());
                cx.notify();
            },
        }
    }

    fn copy_button(&self, id: &'static str, label: &'static str, text: String, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        text_button(id, label, theme.primary).on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            this.notice = Some("Copié.".into());
            cx.notify();
        }))
    }

    /// Champ de saisie arrondi, comme dans les autres réglages.
    fn mcp_field(input: &Entity<TextInput>, theme: &Theme) -> Div {
        div()
            .min_w_0()
            .h(px(36.))
            .px(px(12.))
            .flex()
            .items_center()
            .rounded_full()
            .bg(theme.surface_container_highest)
            .child(input.clone())
    }

    /// Clés existantes, clé tout juste créée, et de quoi en créer une.
    fn mcp_keys_editor(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let hub = cx.global::<McpHub>();
        let (keys, revealed) = (hub.keys.clone(), hub.revealed.clone());
        let (local_url, lan_url) = (hub.local_url(), hub.lan_url());
        let port = self.settings().mcp_port;
        let mut column = div().w_full().flex().flex_col().gap(px(10.));

        for (index, key) in keys.iter().flat_map(|keys| keys.list()).enumerate() {
            let used = match (key.last_used, &key.last_from) {
                (Some(at), Some(from)) => format!("dernier usage {} depuis {from}", ago((now_secs() as u64).saturating_sub(at))),
                _ => "jamais utilisée".to_owned(),
            };
            let mut rights = div().flex().flex_wrap().items_center().gap(px(8.));
            for (which, (right, label)) in RIGHTS.into_iter().enumerate() {
                let (id, mut access) = (key.id.clone(), key.access);
                let on = *right.of(&mut access);
                rights = rights.child(chip(("mcp-right", index * 8 + which), label, on, theme).on_click(cx.listener(
                    move |this, _: &ClickEvent, _, cx| {
                        let mut access = access;
                        *right.of(&mut access) = !on;
                        this.change_mcp_keys(cx, |keys| keys.set_access(&id, access));
                    },
                )));
            }
            let id = key.id.clone();
            rights = rights.child(text_button(("mcp-revoke", index), "Révoquer", theme.error).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| this.change_mcp_keys(cx, |keys| keys.revoke(&id)),
            )));
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().body_large().child(key.name.clone()))
                    .child(div().body_medium().text_color(theme.on_surface_variant).child(format!("tfx_…{} · {used}", key.hint)))
                    .child(rights),
            );
        }

        if let Some((name, secret)) = revealed {
            let url = lan_url.or(local_url).unwrap_or_else(|| format!("http://127.0.0.1:{port}/mcp"));
            column = column.child(
                div()
                    .p(px(14.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .rounded(crate::theme::shape::MEDIUM)
                    .bg(theme.secondary_container)
                    .text_color(theme.on_secondary_container)
                    .child(div().body_large().child(format!("Clé de « {name} » : copiez-la maintenant, elle ne sera plus affichée.")))
                    .child(div().body_medium().child(SharedString::from(secret.clone())))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(4.))
                            .child(self.copy_button("mcp-copy-key", "Copier la clé", secret.clone(), theme, cx))
                            .child(self.copy_button("mcp-copy-code", "Commande Claude Code", setup::claude_code(&url, &secret), theme, cx))
                            .child(self.copy_button("mcp-copy-json", "Configuration JSON", setup::http_json(&url, &secret), theme, cx))
                            .child(text_button("mcp-key-done", "Terminé", theme.primary).on_click(cx.listener(|_, _: &ClickEvent, _, cx| {
                                cx.global_mut::<McpHub>().revealed = None;
                                cx.notify();
                            }))),
                    ),
            );
        }

        let mut rights = div().flex().flex_wrap().items_center().gap(px(8.));
        for (which, (right, label)) in RIGHTS.into_iter().enumerate() {
            let on = *right.of(&mut self.mcp_settings.access);
            rights = rights.child(chip(("mcp-new-right", which), label, on, theme).on_click(cx.listener(
                move |this, _: &ClickEvent, _, cx| {
                    *right.of(&mut this.mcp_settings.access) = !on;
                    cx.notify();
                },
            )));
        }
        column
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(Self::mcp_field(&self.mcp_settings.name, theme).flex_1())
                    .child(
                        filled_button("mcp-key-add", "Créer une clé", theme)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.create_mcp_key(cx))),
                    ),
            )
            .child(rights)
    }

    fn change_mcp_keys(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&titanfox_mcp::KeyStore) -> std::io::Result<()>) {
        if let Some(keys) = cx.global::<McpHub>().keys.clone()
            && let Err(error) = change(&keys)
        {
            self.notice = Some(format!("Clés non enregistrées : {error}"));
        }
        cx.notify();
    }

    pub(super) fn developer_blocks(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Vec<Block> {
        let settings = self.settings().clone();
        let hub = cx.global::<McpHub>();
        let (local_url, lan_url) = (hub.local_url(), hub.lan_url());
        let status = match (&local_url, hub.error()) {
            (Some(url), _) => format!("Actif sur ce PC : {url}"),
            (None, Some(error)) => format!("Arrêté : {error}."),
            (None, None) => "Un assistant (Claude, ou tout client MCP) peut voir et piloter vos onglets, avec les mêmes outils que pour Chrome. \
                Désactivé par défaut."
                .to_owned(),
        };
        let lan = match lan_url {
            Some(url) => format!("Les autres appareils se connectent à {url}, avec une clé qui a le droit « Réseau local »."),
            None if settings.mcp_lan && local_url.is_some() => "Ouvert, mais aucun réseau local n'est connecté.".to_owned(),
            None => "Pour un assistant qui tourne sur un autre appareil de la maison. Windows demandera d'autoriser TitanFox sur les \
                réseaux privés. Les échanges ne sont pas chiffrés : seulement sur un réseau de confiance."
                .to_owned(),
        };
        let port_changed = parse_port(self.mcp_settings.port.read(cx).text()) != Some(settings.mcp_port);
        let keys = self.mcp_keys_editor(theme, cx);
        let mcp = Block {
            id: "developer",
            title: "Pilotage par MCP",
            rows: vec![
                Row::new("Autoriser le contrôle par un assistant", status).keywords("mcp debug api automatisation claude ia").control(
                    switch("mcp-switch", settings.mcp_enabled, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.update_settings(cx, |s| s.mcp_enabled = !s.mcp_enabled)
                    })),
                ),
                Row::new(
                    "Assistant sur ce PC",
                    "Le plus simple : il lance TitanFox lui-même, sans clé à copier. À coller dans la configuration de Claude Desktop, Cursor…",
                )
                .keywords("mcp stdio configuration claude desktop cursor")
                .control(self.copy_button("mcp-copy-stdio", "Copier la configuration", setup::stdio_json(), theme, cx)),
                Row::new(
                    "Clés d'accès",
                    "Une clé par assistant, à lui donner avec l'adresse. « Agir » : cliquer, écrire, naviguer ; sans lui, il ne fait que lire. \
                     « Fichiers du PC » : envoyer et enregistrer des fichiers. Il voit les sites où vous êtes connecté.",
                )
                .keywords("mcp cle jeton token acces droit revoquer")
                .wide(keys),
                Row::new("Ouvrir au réseau local", lan).keywords("mcp lan reseau wifi distance").control(
                    switch("mcp-lan", settings.mcp_lan, theme)
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.update_settings(cx, |s| s.mcp_lan = !s.mcp_lan))),
                ),
            ],
            advanced: vec![
                Row::new("Port", "Entre 1024 et 65535. Pris en compte tout de suite.").keywords("mcp port").control(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(Self::mcp_field(&self.mcp_settings.port, theme).w(px(96.)))
                        .children(port_changed.then(|| {
                            text_button("mcp-port-save", "Appliquer", theme.primary)
                                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.save_mcp_port(cx)))
                        })),
                ),
                Row::new("Prévenir quand un assistant arrive", "Un message s'affiche quand un assistant se met à piloter TitanFox.")
                    .keywords("mcp notification")
                    .control(switch("mcp-notice", settings.mcp_notice, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.update_settings(cx, |s| s.mcp_notice = !s.mcp_notice)
                    }))),
                Row::new(
                    "Clé de ce PC",
                    format!(
                        "Pour les programmes de votre compte, sur ce PC seulement, avec tous les droits : {}",
                        self.profile.data_dir.join("mcp-token").display()
                    ),
                )
                .keywords("jeton token")
                .control(text_button("mcp-local-renew", "Renouveler", theme.primary).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.change_mcp_keys(cx, |keys| keys.renew_local().map(drop));
                        this.notice = Some("Clé de ce PC renouvelée : l'ancienne ne marche plus.".into());
                    },
                ))),
            ],
        };
        let port = settings.remote_devtools_port;
        let description = if cfg!(windows) && settings.engine == crate::settings::EngineKind::System {
            format!(
                "Ouvre le protocole DevTools sur 127.0.0.1:{port}, pour Playwright, chrome://inspect ou « chrome-devtools-mcp --browserUrl \
                 http://127.0.0.1:{port} ». Sans clé : tout programme de ce PC pourra lire vos pages. Laissez-le éteint pour le pilotage \
                 par MCP, qui n'en a pas besoin. Les pages se rechargent."
            )
        } else {
            format!(
                "Ouvre le serveur de débogage de Servo sur 127.0.0.1:{port} : dans Firefox, about:debugging › Configurer, ajoutez cette \
                 adresse. Les pages se rechargent."
            )
        };
        let debugging = Block {
            id: "remote-debugging",
            title: "Débogage distant",
            rows: vec![
                Row::new("Ouvrir le port de débogage", description)
                    .keywords("devtools firefox chrome playwright remote debugging inspecteur debogueur")
                    .control(switch("remote-devtools", settings.remote_devtools, theme).on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.update_settings(cx, |s| s.remote_devtools = !s.remote_devtools);
                            // Option de lancement du moteur ; les autres fenêtres
                            // redémarrent le leur en reprenant le réglage.
                            this.restart_engine(window, cx);
                        },
                    ))),
            ],
            advanced: vec![],
        };
        vec![self.dev_block(theme, cx), mcp, debugging]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ports_and_dates_are_read_and_said() {
        assert_eq!(parse_port(" 47800 "), Some(47800));
        for wrong in ["80", "70000", "", "abc"] {
            assert_eq!(parse_port(wrong), None, "{wrong}");
        }
        assert_eq!(ago(5), "à l'instant");
        assert_eq!(ago(7300), "il y a 2 h");
    }
}

//! Réglages › Confidentialité : DNS chiffré et proxy (voir `network`).

use std::time::Duration;

use gpui::{Context, Entity, Subscription, Window, div, prelude::*, px};
use titanfox_relay::{DnsMode, UpstreamKind};

use super::Browser;
use super::settings_page::{Block, Row};
use crate::network::{self, NetworkSettings, PROVIDERS, ProxyMode};
use crate::settings::Settings;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, shape};
use crate::ui::{chip, segmented, text_button};

/// Résultat du dernier essai du DNS, avec l'adresse essayée.
type Tested = (String, Option<Result<Duration, String>>);

pub(super) struct NetworkUi {
    doh: Entity<TextInput>,
    proxy: Entity<TextInput>,
    bypass: Entity<TextInput>,
    /// « Autre… » choisi, avant que l'adresse ne soit écrite.
    custom: bool,
    tested: Option<Tested>,
    _subscriptions: [Subscription; 3],
}

impl NetworkUi {
    pub(super) fn new(settings: &NetworkSettings, window: &mut Window, cx: &mut Context<Browser>) -> Self {
        let mut input = |hint: &'static str, text: &str| {
            let text = text.to_owned();
            cx.new(|cx| {
                let mut input = TextInput::new(hint, window, cx);
                input.set_text(text, cx);
                input
            })
        };
        let known = PROVIDERS.iter().any(|(_, url, _)| *url == settings.doh_url);
        let doh = input("https://…/dns-query", if known { "" } else { &settings.doh_url });
        let proxy = input("proxy.exemple.fr:3128", &settings.proxy_address);
        let bypass = input("exemple.fr, autre.fr", &settings.proxy_bypass);
        // Appliqués à la validation : chaque frappe relancerait le moteur.
        let mut follow = |input: &Entity<TextInput>, set: fn(&mut NetworkSettings, String)| {
            cx.subscribe_in(input, window, move |this: &mut Browser, _, event, window, cx| {
                if let TextInputEvent::Submit(text) = event {
                    let text = text.trim().to_owned();
                    this.change_network(window, cx, |network| set(network, text));
                }
            })
        };
        let _subscriptions = [
            follow(&doh, |network, text| network.doh_url = text),
            follow(&proxy, |network, text| network.proxy_address = text),
            follow(&bypass, |network, text| network.proxy_bypass = text),
        ];
        Self { doh, proxy, bypass, custom: !known, tested: None, _subscriptions }
    }
}

impl Browser {
    /// Change les réglages du réseau. Le moteur ne redémarre que pour entrer
    /// dans le relais ou en sortir.
    fn change_network(&mut self, window: &mut Window, cx: &mut Context<Self>, change: impl FnOnce(&mut NetworkSettings)) {
        let before = self.settings().network.active();
        self.update_settings(cx, |settings: &mut Settings| change(&mut settings.network));
        if self.settings().network.active() != before {
            self.restart_engine(window, cx);
        }
    }

    fn test_dns(&mut self, cx: &mut Context<Self>) {
        let url = self.settings().network.doh_url.clone();
        self.network_ui.tested = Some((url.clone(), None));
        cx.notify();
        let asked = url.clone();
        let work = cx.background_executor().spawn(async move { titanfox_relay::check_dns(&asked) });
        cx.spawn(async move |this, cx| {
            let result = work.await;
            let _ = this.update(cx, |this, cx| {
                this.network_ui.tested = Some((url, Some(result)));
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn network_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let network = self.settings().network.clone();
        let field = |input: &Entity<TextInput>| {
            div()
                .h(px(40.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(shape::SMALL)
                .bg(theme.surface_container_high)
                .text_color(theme.on_surface)
                .child(input.clone())
        };

        let mode = segmented(
            "dns-mode",
            &[(DnsMode::Off, "Système"), (DnsMode::Auto, "Chiffré"), (DnsMode::Strict, "Chiffré, strict")],
            network.dns,
            theme,
            Self::setter(cx, |this, mode: DnsMode, window, cx| this.change_network(window, cx, |network| network.dns = mode)),
        );
        let mut rows = vec![
            Row::new(
                "DNS sécurisé",
                match network.dns {
                    DnsMode::Off => "Votre opérateur, ou le réseau où vous êtes, voit le nom des sites que vous ouvrez.",
                    DnsMode::Auto => {
                        "Les noms des sites sont demandés à un service chiffré, sans passer par votre opérateur. S'il est \
                         en panne, ou ne connaît pas un nom, le DNS du système prend le relais."
                    },
                    DnsMode::Strict => {
                        "Les noms des sites sont demandés au service chiffré, et à lui seul : s'il est en panne, plus \
                         aucun site ne s'ouvre. Les appareils de votre réseau restent accessibles."
                    },
                },
            )
            .keywords("dns doh https chiffre securise cloudflare quad9 adguard operateur confidentialite")
            .wide(mode),
        ];
        if network.dns != DnsMode::Off {
            let known = PROVIDERS.iter().position(|(_, url, _)| *url == network.doh_url);
            let custom = self.network_ui.custom || known.is_none();
            let mut choices = div().flex().flex_wrap().items_center().gap(px(8.));
            for (index, (name, url, _)) in PROVIDERS.iter().enumerate() {
                choices = choices.child(chip(("dns-provider", index), *name, !custom && known == Some(index), theme).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.network_ui.custom = false;
                        this.change_network(window, cx, |network| network.doh_url = (*url).to_owned());
                    },
                )));
            }
            choices = choices.child(chip(("dns-provider", PROVIDERS.len()), "Autre…", custom, theme).on_click(cx.listener(|this, _, _, cx| {
                this.network_ui.custom = true;
                cx.notify();
            })));
            choices = choices.child(text_button("dns-test", "Essayer", theme.primary).on_click(cx.listener(|this, _, _, cx| this.test_dns(cx))));
            let mut control = div().w_full().flex().flex_col().gap(px(10.)).child(choices);
            if custom {
                control = control.child(field(&self.network_ui.doh));
            }
            if let Some((_, result)) = self.network_ui.tested.as_ref().filter(|(url, _)| *url == network.doh_url) {
                let (text, color) = match result {
                    None => ("Essai en cours…".to_owned(), theme.on_surface_variant),
                    Some(Ok(time)) => (format!("Le service répond en {} ms.", time.as_millis()), theme.primary),
                    Some(Err(error)) => (format!("Le service ne répond pas : {error}"), theme.error),
                };
                control = control.child(div().body_medium().text_color(color).child(text));
            }
            let about = match known.filter(|_| !custom) {
                Some(index) => PROVIDERS[index].2,
                None if !network::valid_doh(&network.doh_url) => "Écrivez une adresse en https, puis validez avec Entrée.",
                None => "Service que vous avez choisi. Validez une nouvelle adresse avec Entrée.",
            };
            rows.push(Row::new("Service de DNS", about).keywords("dns fournisseur cloudflare quad9 fdn adguard google").wide(control));
        }

        let proxy = segmented(
            "proxy-mode",
            &[(ProxyMode::System, "Celui du système"), (ProxyMode::Manual, "Manuel")],
            network.proxy,
            theme,
            Self::setter(cx, |this, mode: ProxyMode, window, cx| this.change_network(window, cx, |network| network.proxy = mode)),
        );
        rows.push(
            Row::new("Proxy", "Serveur par lequel passe toute la navigation (entreprise, école, VPN).")
                .keywords("proxy mandataire socks http vpn reseau")
                .control(proxy),
        );
        if network.proxy == ProxyMode::Manual {
            let kind = segmented(
                "proxy-kind",
                &[(UpstreamKind::Http, "HTTP"), (UpstreamKind::Socks5, "SOCKS 5")],
                network.proxy_kind,
                theme,
                Self::setter(cx, |this, kind: UpstreamKind, window, cx| this.change_network(window, cx, |network| network.proxy_kind = kind)),
            );
            let missing = network::parse_address(&network.proxy_address, network.proxy_kind).is_none();
            rows.push(
                Row::new(
                    "Adresse du proxy",
                    if missing {
                        "Pas encore utilisé : écrivez l'adresse et le port, puis validez avec Entrée."
                    } else {
                        "Validez une nouvelle adresse avec Entrée. Si le proxy demande un mot de passe, le navigateur \
                         vous le demandera (HTTP seulement). C'est lui qui trouve l'adresse des sites."
                    },
                )
                .keywords("proxy adresse port")
                .wide(div().w_full().flex().items_center().gap(px(10.)).child(kind).child(field(&self.network_ui.proxy).flex_1())),
            );
            rows.push(
                Row::new("Sites sans proxy", "Séparés par des virgules, sous-domaines compris. Le réseau local n'y passe jamais. Validez avec Entrée.")
                    .keywords("proxy exceptions")
                    .wide(field(&self.network_ui.bypass)),
            );
        }
        if network.active() {
            rows.push(Row::new(
                "À savoir",
                if cfg!(target_os = "macos") {
                    "Les pages suivent tout de suite (macOS 14 au moins) ; les téléchargements et les mises à jour de \
                     TitanFox, au prochain lancement. Les torrents n'y passent pas."
                } else {
                    "Les pages suivent tout de suite ; les téléchargements et les mises à jour de TitanFox, au prochain \
                     lancement. Les torrents n'y passent pas."
                },
            ));
        }
        Block { id: "network", title: "Réseau", rows, advanced: vec![] }
    }
}

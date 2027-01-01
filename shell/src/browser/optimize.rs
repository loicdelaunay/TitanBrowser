//! « Optimisation réseau » : réglage rapide du menu, carte des réglages et
//! économies. Le travail est fait par le moteur (`webview/src/app/optimize.rs`)
//! et par le serveur de synchronisation.

use gpui::{Context, prelude::*};
use titanfox_ipc::{OptimizeConfig, ShellMsg};

use super::Browser;
use super::overlay::{MenuEntry, MenuItem};
use super::settings_page::{Block, Row, Section, human_size};
use crate::assets::Icon;
use crate::settings::{EngineKind, OptimizeLevel};
use crate::sync::account;
use crate::theme::Theme;
use crate::ui::{segmented, switch, text_button};

#[derive(Default)]
pub(super) struct Optimizing {
    /// Jeton du compte à la dernière configuration envoyée au moteur.
    token: Option<String>,
    trouble: Option<String>,
}

/// Le moteur laisse-t-il répondre à la place d'un site ?
fn supported(engine: EngineKind) -> bool {
    cfg!(windows) && engine == EngineKind::System
}

/// Ce que l'utilisateur doit savoir quand l'optimisation est à l'arrêt.
fn trouble_text(trouble: &str) -> &'static str {
    match trouble {
        "unreachable" => "En pause : le serveur ne répond pas. Les pages se chargent en direct ; nouvel essai dans une minute.",
        "unsupported" => "À l'arrêt : le serveur est trop ancien. Installez titanfox-sync 0.5.23 ou plus récent.",
        "disabled" => "À l'arrêt : l'administrateur du serveur n'a pas activé cette fonction (« optimize » dans sa configuration).",
        "quota" => "En pause : le volume du jour est atteint sur le serveur.",
        "signed_out" => "À l'arrêt : cet appareil n'est plus connecté au serveur.",
        _ => "En pause : les pages se chargent en direct.",
    }
}

/// Économies : « 12,3 Mo économisés sur 30,1 Mo (41 %) ».
fn savings_text(original: u64, received: u64) -> String {
    let saved = original.saturating_sub(received);
    if saved == 0 {
        return "Rien d'économisé pour l'instant.".into();
    }
    format!("{} économisés sur {} ({} %).", human_size(saved), human_size(original), saved * 100 / original)
}

impl Browser {
    /// Compte connecté ou déconnecté : le moteur change de serveur.
    pub(super) fn on_hub_changed(&mut self, cx: &mut Context<Self>) {
        let token = crate::sync::hub::hub(cx).and_then(|hub| hub.read(cx).credentials().map(|c| c.token.clone()));
        if self.settings().optimize.enabled && token != self.optimizing.token {
            self.send_optimize_settings();
        }
        cx.notify();
    }

    /// Serveur et niveau pour le moteur. Jamais en navigation privée : les
    /// adresses visitées ne doivent aller qu'aux sites.
    pub(super) fn send_optimize_settings(&mut self) {
        let settings = self.settings();
        let active = settings.optimize.enabled && supported(settings.engine) && !self.is_private();
        let (quality, max_width) = settings.optimize.level.images();
        let documents = settings.optimize.pages;
        let credentials = active.then(|| account::load(&self.profile.data_dir)).flatten();
        self.optimizing.token = credentials.as_ref().map(|credentials| credentials.token.clone());
        self.optimizing.trouble = None;
        let config = credentials.map(|credentials| OptimizeConfig {
            server: credentials.server,
            token: credentials.token,
            quality,
            max_width,
            documents,
        });
        self.send(ShellMsg::SetOptimize { config });
    }

    pub(super) fn on_optimize_report(&mut self, original: u64, received: u64, trouble: Option<String>, cx: &mut Context<Self>) {
        let totals = &mut self.settings.settings.optimize;
        let before = totals.original_bytes >> 20;
        totals.original_bytes = totals.original_bytes.saturating_add(original);
        totals.received_bytes = totals.received_bytes.saturating_add(received);
        // Une écriture par mégaoctet, pas à chaque page.
        if totals.original_bytes >> 20 != before {
            self.settings.save();
        }
        self.optimizing.trouble = trouble;
        cx.notify();
    }

    fn toggle_optimize(&mut self, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| s.optimize.enabled = !s.optimize.enabled);
        self.send_optimize_settings();
    }

    fn sync_signed_in(cx: &Context<Self>) -> bool {
        crate::sync::hub::hub(cx).is_some_and(|hub| hub.read(cx).signed_in())
    }

    /// Réglage rapide du menu principal.
    pub(super) fn optimize_menu_item(&self) -> Option<MenuEntry> {
        if !supported(self.settings().engine) || self.is_private() {
            return None;
        }
        let enabled = self.settings().optimize.enabled;
        Some(
            MenuItem::new("Optimisation réseau", move |this, window, cx| {
                // Sans serveur, rien à activer : les réglages disent quoi faire.
                if !enabled && !Self::sync_signed_in(cx) {
                    this.notice = Some(
                        "L'optimisation réseau passe par votre serveur TitanFox : connectez-vous d'abord dans Réglages › Compte et profils › Synchronisation.".into(),
                    );
                    this.open_settings(Section::Sync, window, cx);
                    return;
                }
                this.toggle_optimize(cx);
            })
            .icon(Icon::Speed)
            .toggled(enabled)
            .into(),
        )
    }

    pub(super) fn optimize_block(&mut self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let settings = self.settings().optimize.clone();
        let mut block = Block { id: "optimize", title: "Optimisation réseau", rows: vec![], advanced: vec![] };
        const WORDS: &str = "reseau connexion lente donnees compression images economie bande passante serveur optimisation";
        if !supported(self.settings().engine) {
            block.rows.push(
                Row::new(
                    "Activer l'optimisation réseau",
                    if cfg!(target_os = "macos") {
                        "Pas disponible sur Mac : le moteur d'Apple ne permet pas à TitanFox de remplacer les images des sites sécurisés."
                    } else {
                        "Demande le moteur du système (WebView2)."
                    },
                )
                .keywords(WORDS),
            );
            return block;
        }
        let state = if !Self::sync_signed_in(cx) {
            "Demande un compte sur votre serveur TitanFox (Réglages › Compte et profils › Synchronisation).".to_owned()
        } else if let Some(trouble) = self.optimizing.trouble.as_deref().filter(|_| settings.enabled) {
            trouble_text(trouble).to_owned()
        } else {
            savings_text(settings.original_bytes, settings.received_bytes)
        };
        block.rows.push(
            Row::new(
                "Activer l'optimisation réseau",
                format!(
                    "Pour les connexions lentes : votre serveur télécharge les images et les pages, les réduit, puis les envoie ici. \
                     Il voit donc leurs adresses et leur contenu, mais jamais vos cookies : ce qui demande un compte se charge en direct. \
                     Inactif en navigation privée.\n{state}"
                ),
            )
            .keywords(WORDS)
            .control(switch("optimize-enabled", settings.enabled, theme).on_click(cx.listener(|this, _, _, cx| this.toggle_optimize(cx)))),
        );
        if !settings.enabled {
            return block;
        }
        block.rows.push(
            Row::new(
                "Niveau",
                "Équilibré : images deux fois plus légères, sans différence visible ou presque. Maximum : détails perdus, grandes images rapetissées.",
            )
            .keywords(WORDS)
            .wide(segmented(
                "optimize-level",
                &[(OptimizeLevel::Balanced, "Équilibré"), (OptimizeLevel::Maximum, "Maximum")],
                settings.level,
                theme,
                Self::setter(cx, |this, level, _, cx| {
                    this.update_settings(cx, |s| s.optimize.level = level);
                    this.send_optimize_settings();
                }),
            )),
        );
        block.advanced.push(
            Row::new("Réduire aussi les pages", "Seulement celles des sites qui n'ont pas de cookie ici. Coupé : seules les images passent par le serveur.")
                .keywords(WORDS)
                .control(switch("optimize-pages", settings.pages, theme).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| s.optimize.pages = !s.optimize.pages);
                    this.send_optimize_settings();
                }))),
        );
        block.advanced.push(
            Row::new("Remettre le compteur à zéro", "Données économisées depuis l'activation.").keywords(WORDS).control(
                text_button("optimize-reset", "Remettre à zéro", theme.primary).on_click(cx.listener(|this, _, _, cx| {
                    this.update_settings(cx, |s| (s.optimize.original_bytes, s.optimize.received_bytes) = (0, 0));
                })),
            ),
        );
        block
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn savings_are_readable() {
        assert_eq!(savings_text(0, 0), "Rien d'économisé pour l'instant.");
        assert_eq!(savings_text(100, 120), "Rien d'économisé pour l'instant.");
        assert_eq!(savings_text(4 << 20, 1 << 20), "3,0 Mo économisés sur 4,0 Mo (75 %).");
    }

    #[test]
    fn every_engine_trouble_has_its_explanation() {
        let fallback = trouble_text("inconnu");
        for name in ["unreachable", "unsupported", "disabled", "quota", "signed_out"] {
            assert_ne!(trouble_text(name), fallback, "{name}");
        }
    }
}

//! « Mes filtres » : règles du bloqueur choisies par l'utilisateur, au format
//! des listes (Adblock Plus) : sites bloqués (« Bloquer ce site »), éléments
//! masqués avec le sélecteur d'éléments ou écrits à la main, et toute autre
//! règle réseau.

use gpui::{Context, Window};
use titanfox_ipc::{ShellMsg, TabId};

use super::{Browser, TabContent, host_of};

/// Règle qui bloque tout le site `host` (et ses sous-domaines).
pub(super) fn site_block_rule(host: &str) -> String {
    format!("||{host}^$document")
}

/// Règle qui bloque la page `url` seule (ni le reste du site, ni les pages
/// dont l'adresse commence pareil).
pub(super) fn page_block_rule(url: &str) -> String {
    format!("|{}|$document", url.split('#').next().unwrap_or(url))
}

/// Règles cosmétiques (`domaines##sélecteur`), appliquées par le script des
/// pages ; les règles réseau vont au moteur de filtrage.
pub(super) fn cosmetic_rules(filters: &[String]) -> Vec<String> {
    filters.iter().filter(|rule| !rule.starts_with('!') && rule.contains("##")).cloned().collect()
}

/// Règle saisie, nettoyée ; `None` si vide ou commentaire.
pub(super) fn normalize_rule(input: &str) -> Option<String> {
    let rule = input.trim();
    (!rule.is_empty() && !rule.starts_with('!') && !rule.starts_with('[')).then(|| rule.to_owned())
}

impl Browser {
    /// Le site `host` est-il bloqué par « Mes filtres » ?
    pub(super) fn is_site_blocked(&self, host: &str) -> bool {
        let rule = site_block_rule(host);
        self.settings().user_filters.contains(&rule)
    }

    /// La page `url` est-elle bloquée, elle seule ?
    pub(super) fn is_page_blocked(&self, url: &str) -> bool {
        self.settings().user_filters.contains(&page_block_rule(url))
    }

    /// Bloque ou débloque le site `host`, puis recharge la page affichée.
    pub(super) fn toggle_site_block(&mut self, host: &str, cx: &mut Context<Self>) {
        if !host.is_empty() {
            self.toggle_rule(site_block_rule(host), cx);
        }
    }

    /// Bloque ou débloque la page `url` seule.
    pub(super) fn toggle_page_block(&mut self, url: &str, cx: &mut Context<Self>) {
        self.toggle_rule(page_block_rule(url), cx);
    }

    fn toggle_rule(&mut self, rule: String, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| {
            if let Some(pos) = s.user_filters.iter().position(|r| *r == rule) {
                s.user_filters.remove(pos);
            } else {
                s.user_filters.push(rule.clone());
            }
        });
        self.apply_user_filters();
        if self.tabs[self.active].content == TabContent::Web {
            self.reload(cx);
        }
    }

    /// Ajoute une règle ; faux si elle est vide ou déjà là.
    pub(super) fn add_user_filter(&mut self, input: &str, cx: &mut Context<Self>) -> bool {
        let Some(rule) = normalize_rule(input) else { return false };
        if self.settings().user_filters.contains(&rule) {
            return false;
        }
        self.update_settings(cx, |s| s.user_filters.push(rule));
        self.apply_user_filters();
        true
    }

    /// Règle tapée dans « Mes filtres ».
    pub(super) fn add_user_filter_from_input(&mut self, cx: &mut Context<Self>) {
        let input = self.user_filter_input.read(cx).text().to_owned();
        if self.add_user_filter(&input, cx) || normalize_rule(&input).is_none() {
            self.user_filter_input.update(cx, |input, cx| input.set_text("", cx));
        }
        cx.notify();
    }

    pub(super) fn remove_user_filter(&mut self, index: usize, cx: &mut Context<Self>) {
        if index >= self.settings().user_filters.len() {
            return;
        }
        self.update_settings(cx, |s| {
            s.user_filters.remove(index);
        });
        self.apply_user_filters();
    }

    /// « Mes filtres », suivis des règles des addons actifs.
    pub(super) fn all_user_filters(&self) -> Vec<String> {
        self.settings().user_filters.iter().cloned().chain(self.addon_filters()).collect()
    }

    /// Les moteurs reçoivent les règles réseau (bloqueur) et cosmétiques (script des pages).
    pub(super) fn apply_user_filters(&mut self) {
        self.send_adblock_settings();
    }

    /// Lance le sélecteur d'éléments dans la page affichée.
    pub(super) fn start_element_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| tab.content == TabContent::Web) else { return };
        let id = tab.id;
        self.close_overlay(cx);
        self.picking = Some(id);
        self.send(ShellMsg::PickElement { id, capture: false });
        self.focus_content(window, cx);
    }

    /// Élément choisi : masqué sur ce site (règle `hôte##sélecteur`). Seul le
    /// choix demandé par l'utilisateur est accepté, et l'hôte est celui de
    /// l'onglet (pas celui que dirait la page).
    pub(super) fn on_element_picked(&mut self, id: TabId, selector: String, cx: &mut Context<Self>) {
        if self.on_capture_picked(id, &selector, cx) || self.picking != Some(id) {
            return;
        }
        self.picking = None;
        let selector = selector.trim();
        if selector.is_empty() || selector.len() > 500 || selector.contains('\n') {
            return;
        }
        let Some(host) = self.index_of(id).and_then(|index| host_of(&self.tabs[index].url)) else { return };
        if self.add_user_filter(&format!("{host}##{selector}"), cx) {
            self.notice = Some(format!(
                "Élément masqué sur {host}. Pour l'afficher de nouveau : Réglages › Confidentialité › Bloqueur de publicités › Mes filtres."
            ));
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_are_cleaned_and_sorted_by_kind() {
        assert_eq!(normalize_rule("  ||pub.example^  ").as_deref(), Some("||pub.example^"));
        assert_eq!(normalize_rule("! commentaire"), None);
        assert_eq!(normalize_rule("   "), None);
        let filters = vec![site_block_rule("bloque.example"), "site.test##.pub".to_owned(), "!x##y".to_owned()];
        assert_eq!(cosmetic_rules(&filters), vec!["site.test##.pub".to_owned()]);
        assert_eq!(filters[0], "||bloque.example^$document");
        assert_eq!(page_block_rule("https://site.test/a?b=1#haut"), "|https://site.test/a?b=1|$document");
    }
}

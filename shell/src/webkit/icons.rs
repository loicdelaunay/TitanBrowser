//! Icônes des sites. WebKit ne les donne pas aux applications : la page
//! annonce les siennes, TitanFox les télécharge hors du fil principal (voir
//! `site_icon`). Un site qui les réserve à ses visiteurs connectés, ou dont
//! TitanFox refuse le certificat, les donne par la page elle-même.

use std::collections::HashMap;

use base64::Engine as _;
use titanfox_ipc::{EngineMsg, TabId};
use wry::WebViewExtMacOS as _;

use super::{State, later, page_url};
use crate::site_icon;

/// Préfixe des messages de la page (voir `PAGE_BRIDGE_JS`).
pub(super) const LINKS_PREFIX: &str = "__tf_icons:";
const DATA_PREFIX: &str = "__tf_icon_data:";
const MAX_MESSAGE: usize = 3 * 1024 * 1024;
/// Icônes gardées en mémoire, et téléchargements en même temps.
const MAX_KEPT: usize = 200;
const MAX_LOADING: usize = 12;

#[derive(Default)]
pub(super) struct Icons {
    /// Dernière liste demandée par chaque onglet.
    asked: HashMap<TabId, Vec<String>>,
    /// Icônes déjà prêtes (PNG en base64), par liste d'adresses.
    ready: HashMap<Vec<String>, String>,
    loading: usize,
}

/// Lit l'image dans la page (avec ses cookies), si TitanFox n'a rien obtenu.
const PAGE_FETCH_JS: &str = r#"(async (urls) => {
  for (const url of urls) {
    try {
      const reply = await fetch(url);
      const blob = reply.ok ? await reply.blob() : null;
      if (!blob || !blob.size || blob.size > 1500000 || /html|json/.test(blob.type)) continue;
      const reader = new FileReader();
      reader.onload = () => { try { window.ipc.postMessage('__tf_icon_data:' + reader.result); } catch (_) {} };
      reader.readAsDataURL(blob);
      return;
    } catch (_) {}
  }
})"#;

/// Message de la page `source` (adresse donnée par WebKit) ; `false` : pas
/// pour ce module.
pub(super) fn on_message(key: u64, id: TabId, source: &str, body: &str) -> bool {
    if body.len() > MAX_MESSAGE {
        return body.starts_with(LINKS_PREFIX) || body.starts_with(DATA_PREFIX);
    }
    if let Some(links) = body.strip_prefix(LINKS_PREFIX) {
        if let Ok(links) = serde_json::from_str::<Vec<site_icon::Link>>(links) {
            let (source, urls) = (source.to_owned(), site_icon::candidates(source, &links));
            later(key, move |state| state.load_icon(id, source, urls));
        }
        true
    } else if let Some(data) = body.strip_prefix(DATA_PREFIX) {
        let (source, data) = (source.to_owned(), data.to_owned());
        later(key, move |state| state.read_icon(id, source, vec![data], None));
        true
    } else {
        false
    }
}

fn host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_owned)
}

impl State {
    fn load_icon(&mut self, id: TabId, source: String, urls: Vec<String>) {
        if urls.is_empty() || !self.pages.contains_key(&id) || self.icons.asked.get(&id) == Some(&urls) {
            return;
        }
        self.icons.asked.insert(id, urls.clone());
        if let Some(png) = self.icons.ready.get(&urls) {
            self.emit(EngineMsg::Favicon { id, png: Some(png.clone()) });
            return;
        }
        self.read_icon(id, source, urls.clone(), Some(urls));
    }

    /// Télécharge et prépare l'icône ; `asked` : la liste demandée, absente
    /// quand la page a donné l'image elle-même.
    fn read_icon(&mut self, id: TabId, source: String, urls: Vec<String>, asked: Option<Vec<String>>) {
        if self.icons.loading >= MAX_LOADING {
            self.icons.asked.remove(&id);
            return;
        }
        self.icons.loading += 1;
        let key = self.shared.key;
        let agent = self.user_agent_string().unwrap_or_else(|| {
            "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15".into()
        });
        std::thread::spawn(move || {
            let png = std::panic::catch_unwind(|| site_icon::load(&urls, &agent)).ok().flatten();
            let png = png.map(|png| base64::engine::general_purpose::STANDARD.encode(png));
            later(key, move |state| state.icon_read(id, &source, asked, png));
        });
    }

    fn icon_read(&mut self, id: TabId, source: &str, asked: Option<Vec<String>>, png: Option<String>) {
        self.icons.loading -= 1;
        if let (Some(urls), Some(png)) = (&asked, &png)
            && !self.private
            // Pas les images écrites dans la page elle-même.
            && !urls.iter().any(|url| url.starts_with("data:"))
        {
            if self.icons.ready.len() >= MAX_KEPT {
                self.icons.ready.clear();
            }
            self.icons.ready.insert(urls.clone(), png.clone());
        }
        // L'onglet a pu changer de site, ou la page d'icône, entre-temps.
        let Some(page) = self.pages.get(&id) else { return };
        if host(&page_url(&page.view.webview())) != host(source) || asked.as_ref().is_some_and(|urls| self.icons.asked.get(&id) != Some(urls)) {
            return;
        }
        match (png, asked) {
            (Some(png), _) => self.emit(EngineMsg::Favicon { id, png: Some(png) }),
            (None, Some(urls)) => {
                let urls: Vec<&String> = urls.iter().filter(|url| !url.starts_with("data:")).collect();
                let urls = serde_json::to_string(&urls).unwrap_or_default();
                let _ = page.view.evaluate_script(&format!("{PAGE_FETCH_JS}({urls})"));
            },
            (None, None) => {},
        }
    }

    pub(super) fn forget_icon(&mut self, id: TabId) {
        self.icons.asked.remove(&id);
    }
}

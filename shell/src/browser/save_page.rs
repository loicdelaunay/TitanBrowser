//! « Enregistrer la page » : complète en un seul fichier (MHTML avec WebView2,
//! .webarchive avec WebKit), ou son HTML seul. Elle suit les réglages des
//! téléchargements et apparaît dans leur liste.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui::{AsyncApp, Context, WeakEntity};
use serde_json::{Value, json};
use titanfox_ipc::{ShellMsg, Shortcut, TabId};

use super::overlay::{Handler, MenuEntry, MenuItem};
use super::tools::Pending;
use super::{Browser, host_of};
use crate::assets::Icon;
use crate::platform;
use crate::settings::EngineKind;

/// Une grosse page prend son temps : le moteur relit toutes ses ressources.
const ANSWER: Duration = Duration::from_secs(90);

/// Le HTML tel que la page est affichée. Copié dans un document inerte :
/// rien n'y est exécuté ni rechargé. Adresse de base et encodage ajoutés, pour
/// que le fichier s'ouvre correctement hors du site.
const HTML: &str = "(() => { const copy = document.implementation.createHTMLDocument(''); \
    const root = copy.importNode(document.documentElement, true); \
    root.querySelectorAll('[data-titanfox-reader]').forEach((e) => e.remove()); \
    let head = root.querySelector('head'); if (!head) root.prepend(head = copy.createElement('head')); \
    head.querySelectorAll('meta[charset], meta[http-equiv=\"content-type\" i], meta[http-equiv=\"content-security-policy\" i]').forEach((e) => e.remove()); \
    if (!root.querySelector('base[href]')) { const base = copy.createElement('base'); base.setAttribute('href', document.baseURI); head.prepend(base); } \
    const charset = copy.createElement('meta'); charset.setAttribute('charset', 'utf-8'); head.prepend(charset); \
    const type = document.doctype; const id = (name, value) => (value ? name + ' \"' + value + '\"' : ''); \
    return (type ? '<!DOCTYPE ' + type.name + (type.publicId ? id(' PUBLIC', type.publicId) + (type.systemId ? ' \"' + type.systemId + '\"' : '') : id(' SYSTEM', type.systemId)) + '>\\n' : '') + root.outerHTML; })()";

/// Image, PDF ou texte ouvert dans un onglet : c'est ce fichier qu'on veut. Il
/// est demandé par la page elle-même, avec sa connexion au site.
const DOWNLOAD_ITSELF: &str = "(() => { if (/^(text\\/html|application\\/xhtml)/.test(document.contentType)) return false; \
    const link = document.createElement('a'); link.href = location.href; link.download = ''; link.click(); return true; })()";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Format {
    /// Tout dans un fichier : images, styles…
    Complete,
    Html,
}

impl Format {
    fn extension(self) -> &'static str {
        match self {
            Self::Html => "html",
            Self::Complete if cfg!(target_os = "macos") => "webarchive",
            Self::Complete => "mhtml",
        }
    }
}

/// Nom du fichier d'après le titre de la page, ou à défaut son site.
fn file_name(title: &str, url: &str, format: Format) -> String {
    let title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let title = title.trim_matches(|c: char| c == '.' || c.is_whitespace());
    let name = if title.is_empty() { host_of(url).unwrap_or_else(|| "page".into()) } else { title.to_owned() };
    // Les chemins de Windows restent courts.
    let name: String = name.chars().take(120).collect();
    titanfox_downloads::safe_file_name(&format!("{}.{}", name.trim_end(), format.extension()))
}

/// Une page enregistrée « en .html » dans la boîte du système l'est sans le reste.
fn format_of(path: &Path, wanted: Format) -> Format {
    let html = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("html") || extension.eq_ignore_ascii_case("htm"));
    if html { Format::Html } else { wanted }
}

async fn ask(this: &WeakEntity<Browser>, cx: &mut AsyncApp, build: impl FnOnce(u64) -> ShellMsg) -> Result<String, String> {
    let (sender, receiver) = oneshot::channel();
    this.update(cx, |this, _| this.request(Pending::Answer(sender), build)).map_err(|_| "fenêtre fermée")?;
    match select(receiver, Box::pin(cx.background_executor().timer(ANSWER))).await {
        Either::Left((Ok(result), _)) => result,
        Either::Left((Err(_), _)) => Err("le moteur s'est arrêté".into()),
        Either::Right(_) => Err("la page ne répond pas".into()),
    }
}

/// Écrit la page dans `path`.
async fn write_page(this: &WeakEntity<Browser>, cx: &mut AsyncApp, id: TabId, format: Format, path: PathBuf) -> Result<(), String> {
    let content = match format {
        Format::Html => {
            let answer = ask(this, cx, |request| ShellMsg::EvalJs { id, request, script: HTML.into() }).await?;
            serde_json::from_str::<String>(&answer).map_err(|_| "la page n'a pas donné son contenu")?
        },
        // WebKit écrit lui-même son archive.
        Format::Complete if cfg!(target_os = "macos") => {
            let path = path.to_string_lossy().into_owned();
            return ask(this, cx, |request| ShellMsg::SaveArchive { id, request, path }).await.map(drop);
        },
        Format::Complete => {
            let params = json!({ "format": "mhtml" }).to_string();
            let answer = ask(this, cx, |request| ShellMsg::Cdp { id, request, session: None, method: "Page.captureSnapshot".into(), params }).await?;
            match serde_json::from_str::<Value>(&answer).map_err(|error| error.to_string())?["data"].take() {
                Value::String(data) if !data.is_empty() => data,
                _ => return Err("la page n'a pas donné son contenu".into()),
            }
        },
    };
    cx.background_executor().spawn(async move { std::fs::write(&path, content).map_err(|error| error.to_string()) }).await
}

impl Browser {
    /// Menus, Ctrl+S.
    pub(super) fn save_page(&mut self, id: TabId, format: Format, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id).filter(|index| self.tabs[*index].is_web() && self.tabs[*index].in_engine) else { return };
        // Sur Mac, ⌘S laissé par la page peut arriver deux fois (page, puis fenêtre).
        if self.saved_page_at.replace(Instant::now()).is_some_and(|at| at.elapsed() < Duration::from_millis(700)) {
            return;
        }
        // Servo ne sait pas mettre une page entière dans un fichier.
        let format = if self.settings().engine == EngineKind::System { format } else { Format::Html };
        let (url, title) = (self.tabs[index].url.clone(), self.tabs[index].title.clone());
        let name = file_name(&title, &url, format);
        let ask_where = self.settings().download_ask;
        let folder = self.settings().download_dir.as_ref().map(PathBuf::from).unwrap_or_else(platform::downloads_dir);
        cx.spawn(async move |this, cx| {
            let itself = ask(&this, cx, |request| ShellMsg::EvalJs { id, request, script: DOWNLOAD_ITSELF.into() }).await;
            if itself.as_deref() == Ok("true") {
                return;
            }
            let mut target = None;
            if ask_where {
                let Ok(receiver) = this.update(cx, |_, cx| cx.prompt_for_new_path(&folder, Some(&name))) else { return };
                let Ok(Ok(Some(path))) = receiver.await else { return };
                target = Some(path);
            }
            let format = target.as_deref().map_or(format, |path| format_of(path, format));
            let Ok(manager) = this.update(cx, |this, cx| {
                this.downloads_seen = true;
                cx.global::<crate::Downloads>().0.clone()
            }) else {
                return;
            };
            let result = match manager.add_browser(&url, &name, None, target) {
                Ok((download, path)) => {
                    let result = write_page(&this, cx, id, format, path.clone()).await;
                    manager.browser_ended(download, result.clone().err());
                    result.map(|()| path)
                },
                Err(error) => Err(error.to_string()),
            };
            let _ = this.update(cx, |this, cx| match result {
                Ok(path) => {
                    let shown = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let reveal: Handler = Rc::new(move |_, _, _| platform::reveal_file(&path));
                    this.show_toast(format!("Page enregistrée : {shown}"), Some(("Afficher", reveal)), cx);
                },
                Err(error) => {
                    log::warn!("enregistrement de la page : {error}");
                    this.show_toast(format!("Page non enregistrée : {error}."), None, cx);
                },
            });
        })
        .detach();
    }

    pub(super) fn save_active_page(&mut self, format: Format, cx: &mut Context<Self>) {
        if let Some(id) = self.active_web_tab().map(|tab| tab.id) {
            self.save_page(id, format, cx);
        }
    }

    pub(super) fn save_page_items(&self) -> [MenuEntry; 2] {
        let enabled = self.active_web_tab().is_some();
        [
            MenuItem::new("Enregistrer la page…", |this, _, cx| this.save_active_page(Format::Complete, cx))
                .icon(Icon::Save)
                .keys(self.key_label(Shortcut::SavePage))
                .enabled(enabled)
                .into(),
            MenuItem::new("Enregistrer en HTML seul…", |this, _, cx| this.save_active_page(Format::Html, cx)).enabled(enabled).into(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_named_after_the_page() {
        let extension = Format::Complete.extension();
        let name = |title: &str| file_name(title, "https://www.exemple.fr/a", Format::Complete);
        assert_eq!(name("Le Monde : \"à la une\" / 24 h ?"), format!("Le Monde _ _à la une_ _ 24 h _.{extension}"));
        assert_eq!(name("  Fin de\n partie...  "), format!("Fin de partie.{extension}"));
        assert_eq!(name(""), format!("exemple.fr.{extension}"));
        assert_eq!(name("con"), format!("_con.{extension}"), "nom réservé de Windows");
        assert_eq!(file_name("Node.js", "", Format::Html), "Node.js.html");
        assert!(name(&"é".repeat(500)).chars().count() <= 132);
    }

    #[test]
    fn the_extension_typed_by_the_user_decides() {
        assert_eq!(format_of(Path::new("a/page.HTML"), Format::Complete), Format::Html);
        assert_eq!(format_of(Path::new("a/page.mhtml"), Format::Complete), Format::Complete);
        assert_eq!(format_of(Path::new("a/page"), Format::Html), Format::Html);
    }
}

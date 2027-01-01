//! Mode développeur : journal de chaque onglet, et rapports à copier pour
//! signaler un problème (« Copier les logs », « Copier le debug du navigateur »).
//!
//! Le journal ne vit qu'en mémoire, et seulement quand le mode est activé. Les
//! rapports sont faits pour être collés à quelqu'un : adresses sans leurs
//! paramètres, pas d'adresse de courriel ni de jeton, ni cookies ni saisie.

use std::collections::{HashMap, VecDeque};
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use gpui::{ClickEvent, Context, prelude::*};
use serde_json::Value;
use titanfox_ipc::{EngineMsg, LoadState, ShellMsg, TabId};

use super::settings_page::{Block, Row};
use super::tools::Pending;
use super::{Browser, Frozen, Mode, host_of};
use crate::theme::Theme;
use crate::ui::{switch, text_button};

/// Lignes gardées par onglet.
const KEPT: usize = 300;
const MAX_LINE: usize = 600;
/// Attente de la réponse de la page ; figée, elle n'en donnera pas.
const ANSWER: Duration = Duration::from_millis(1500);
/// Messages du script ci-dessous, parmi ceux des addons.
const PREFIX: &str = "dev:";

/// Erreurs de la page : exceptions, console, ressources refusées ou absentes.
const PAGE_SCRIPT: &str = r#"(() => {
  // Pas dans les cadres : un captcha y refuserait une console retouchée.
  if (window.top !== window || window.__titanfoxDev) return;
  Object.defineProperty(window, '__titanfoxDev', { value: true });
  let left = 150;
  const say = (kind, text) => {
    if (left-- <= 0) return;
    try { window.ipc.postMessage('__tf_addon:dev:' + kind + '|' + String(text).slice(0, 600)); } catch (_) {}
  };
  const show = (v) => {
    if (v instanceof Error) return v.name + ': ' + v.message + ' ' + String(v.stack || '').split('\n').slice(0, 4).join(' < ');
    if (typeof v === 'object' && v) { try { return JSON.stringify(v).slice(0, 300); } catch (_) { return String(v); } }
    return String(v);
  };
  addEventListener('error', (e) => {
    const t = e.target;
    if (t && t !== window && t.localName) say('ressource', t.localName + ' ' + (t.src || t.href || ''));
    else say('exception', (e.error ? show(e.error) : e.message) + ' @ ' + e.filename + ':' + e.lineno);
  }, true);
  addEventListener('unhandledrejection', (e) => say('promesse', show(e.reason)));
  addEventListener('securitypolicyviolation', (e) => say('csp', e.violatedDirective + ' ' + e.blockedURI));
  for (const kind of ['error', 'warn']) {
    const real = console[kind];
    console[kind] = function (...args) { say('console.' + kind, args.map(show).join(' ')); return real.apply(this, args); };
  }
})();"#;

/// Ce que la page dit d'elle-même au moment de la copie.
const PAGE_STATE: &str = r#"(() => {
  const nav = performance.getEntriesByType('navigation')[0] || {};
  const count = (s) => document.querySelectorAll(s).length;
  return [
    'état : ' + document.readyState + ', ' + document.visibilityState + (document.hasFocus() ? ', au clavier' : ''),
    'agent : ' + navigator.userAgent,
    'langue : ' + navigator.language + ' ; écran ' + innerWidth + '×' + innerHeight + ' à ' + devicePixelRatio,
    'éléments : ' + count('*') + ' ; scripts ' + count('script') + ' ; cadres ' + count('iframe') + ' ; vidéos ' + count('video'),
    'chargement : ' + Math.round(nav.domContentLoadedEventEnd || 0) + ' ms, complet ' + Math.round(nav.loadEventEnd || 0) + ' ms ; ressources ' + performance.getEntriesByType('resource').length,
    'service worker : ' + (navigator.serviceWorker && navigator.serviceWorker.controller ? 'oui' : 'non'),
  ].join('\n');
})()"#;

#[derive(Default)]
pub(super) struct DevLog {
    tabs: HashMap<TabId, VecDeque<String>>,
    /// Onglet dont on attend la page, et numéro de cette demande.
    waiting: Option<(TabId, u64)>,
    requests: u64,
}

impl DevLog {
    fn push(&mut self, id: TabId, text: &str) {
        let line = format!("{}  {}", jiff::ZonedDateTime::now().strftime("%H:%M:%S%.3f"), shorten(&mask(text), MAX_LINE));
        let lines = self.tabs.entry(id).or_default();
        // La même erreur en boucle ne chasse pas le reste.
        if lines.back().is_some_and(|last| last.get(14..) == line.get(14..)) {
            return;
        }
        if lines.len() == KEPT {
            lines.pop_front();
        }
        lines.push_back(line);
    }
}

/// Script des pages en mode développeur.
pub(super) fn page_script() -> String {
    PAGE_SCRIPT.to_owned()
}

fn shorten(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).map(|c| if c.is_control() { ' ' } else { c }).collect();
    if text.chars().nth(max).is_some() {
        out.push('…');
    }
    out
}

/// Retire ce qui identifie ou donne un accès : paramètres et fragments des
/// adresses, courriels, longs jetons, dossier personnel.
fn mask(text: &str) -> String {
    let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap_or_default();
    let text = if home.len() > 3 { text.replace(&home, "~") } else { text.to_owned() };
    let separator = |c: char| c.is_whitespace() || "\"'`()<>[]{},;|".contains(c);
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while !rest.is_empty() {
        let end = rest.find(separator).unwrap_or(rest.len());
        out.push_str(&mask_word(&rest[..end]));
        rest = &rest[end..];
        if let Some(c) = rest.chars().next() {
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

fn mask_word(word: &str) -> String {
    let Some((scheme, after)) = word.split_once("://") else {
        if let Some((name, domain)) = word.split_once('@')
            && !name.is_empty()
            && domain.contains('.')
        {
            return "<courriel>".into();
        }
        // `clé=valeur`, ou un seul morceau : un long jeton ne se lit pas.
        return word.split('=').map(mask_token).collect::<Vec<_>>().join("=");
    };
    let (address, fragment) = after.split_once('#').map_or((after, false), |(address, _)| (address, true));
    let (path, query) = address.split_once('?').map_or((address, None), |(path, query)| (path, Some(query)));
    let mut parts = path.split('/');
    let host = parts.next().unwrap_or_default();
    let host = host.rsplit_once('@').map_or(host, |(_, host)| host);
    let mut out = format!("{scheme}://{host}");
    for part in parts {
        out.push('/');
        out.push_str(&if part.contains('@') || part.contains("%40") { "…".into() } else { mask_token(part) });
    }
    if let Some(query) = query {
        let names: Vec<&str> = query.split('&').map(|pair| pair.split('=').next().unwrap_or_default()).filter(|name| name.len() < 40).collect();
        let _ = write!(out, "?{}", names.iter().map(|name| format!("{name}=…")).collect::<Vec<_>>().join("&"));
    }
    if fragment {
        out.push_str("#…");
    }
    out
}

/// Longue suite de lettres et de chiffres mêlés : clé, jeton, identifiant.
fn mask_token(word: &str) -> String {
    let long = word.len() >= 32 && word.is_ascii() && !word.contains(['/', '\\']) && !word.contains("::");
    if long && word.bytes().any(|b| b.is_ascii_digit()) && word.bytes().any(|b| b.is_ascii_alphabetic()) {
        return format!("{}…", &word[..4]);
    }
    word.to_owned()
}

/// Réglages sans rien de personnel : les textes libres et les listes sont
/// remplacés par leur taille.
fn plain_settings(value: &Value, path: &str, out: &mut String) {
    let secret = ["key", "token", "secret", "password", "account", "email", "server", "device", "city"];
    match value {
        // Rangé par site ou par adresse.
        Value::Object(map) if map.keys().any(|name| name.contains(['.', '/'])) => {
            let _ = writeln!(out, "{path} : {} éléments", map.len());
        },
        Value::Object(map) => {
            for (name, value) in map {
                let path = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
                if !secret.iter().any(|word| name.contains(word)) {
                    plain_settings(value, &path, out);
                }
            }
        },
        Value::Array(list) if !list.is_empty() => {
            let _ = writeln!(out, "{path} : {} éléments", list.len());
        },
        Value::String(text) if text.is_empty() => {},
        Value::String(text) if text.len() > 24 || !text.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b)) => {
            let _ = writeln!(out, "{path} : (texte)");
        },
        Value::Array(_) | Value::Null => {},
        value => {
            let _ = writeln!(out, "{path} : {value}");
        },
    }
}

fn tail(path: &Path, lines: usize) -> Option<String> {
    let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
    let all: Vec<&str> = text.lines().collect();
    let kept = &all[all.len().saturating_sub(lines)..];
    (!kept.is_empty()).then(|| kept.iter().map(|line| shorten(&mask(line), MAX_LINE)).collect::<Vec<_>>().join("\n"))
}

/// Un rapport de plantage de macOS (`.ips`) en quelques lignes.
fn crash_summary(report: &str) -> Option<String> {
    let crash: Value = serde_json::from_str(report.split_once('\n')?.1).ok()?;
    let mut out = format!("{} : {} {}", crash["procName"].as_str()?, crash["exception"], crash["termination"]);
    let frames = crash["threads"].get(crash["faultingThread"].as_u64()? as usize)?["frames"].as_array()?;
    for frame in frames.iter().take(16) {
        let image = frame["imageIndex"].as_u64().and_then(|index| crash["usedImages"].get(index as usize)).map(|image| &image["name"]);
        let name = image.and_then(Value::as_str).unwrap_or("?");
        let _ = write!(out, "\n    {name} {}", frame["symbol"].as_str().map_or_else(|| frame["imageOffset"].to_string(), str::to_owned));
    }
    Some(mask(&out))
}

/// Plantages récents de TitanFox et de ses pages, notés par macOS.
fn system_crashes() -> Vec<String> {
    let Some(folder) = std::env::home_dir().filter(|_| cfg!(target_os = "macos")) else { return Vec::new() };
    let Ok(files) = std::fs::read_dir(folder.join("Library/Logs/DiagnosticReports")) else { return Vec::new() };
    let week = Duration::from_secs(7 * 24 * 3600);
    let mut found: Vec<(std::time::SystemTime, String)> = files
        .flatten()
        .filter(|file| file.path().extension().is_some_and(|extension| extension == "ips"))
        .filter_map(|file| {
            let when = file.metadata().ok()?.modified().ok()?;
            let recent = when.elapsed().is_ok_and(|age| age < week);
            let name = file.file_name().to_string_lossy().to_lowercase();
            if !recent || !(name.contains("titanfox") || name.contains("webkit")) {
                return None;
            }
            let text = std::fs::read_to_string(file.path()).ok()?;
            // Les processus de WebKit servent aussi à d'autres applications.
            text.to_lowercase().contains("titanfox").then_some((when, text))
        })
        .collect();
    found.sort_by_key(|(when, _)| std::cmp::Reverse(*when));
    found
        .into_iter()
        .take(4)
        .filter_map(|(when, text)| Some(format!("il y a {} min : {}", when.elapsed().ok()?.as_secs() / 60, crash_summary(&text)?)))
        .collect()
}

/// Journaux du dossier `logs`, le plus récent en entier ou presque.
fn log_files(folder: &Path, out: &mut String) {
    let Ok(files) = std::fs::read_dir(folder) else { return };
    let mut files: Vec<_> = files.flatten().map(|file| file.path()).filter(|path| path.is_file()).collect();
    files.sort();
    for path in files {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if let Some(text) = tail(&path, if name == "shell.log" { 300 } else { 120 }) {
            let _ = writeln!(out, "\n--- {name} (fin) ---\n{text}");
        }
    }
    for crash in system_crashes() {
        let _ = writeln!(out, "\n--- plantage noté par macOS ---\n{crash}");
    }
}

impl Browser {
    /// Note ce que le moteur dit d'un onglet.
    pub(super) fn dev_note(&mut self, msg: &EngineMsg) {
        if !self.settings().developer_mode {
            return;
        }
        let (id, text) = match msg {
            EngineMsg::UrlChanged { id, url } => (*id, format!("adresse {url}")),
            EngineMsg::TitleChanged { id, title } => (*id, format!("titre {}", title.as_deref().unwrap_or("(aucun)"))),
            EngineMsg::LoadStateChanged { id, state } => (
                *id,
                match state {
                    LoadState::Started => "chargement commencé".into(),
                    LoadState::HeadParsed => "page reçue".into(),
                    LoadState::Complete => "chargement terminé".into(),
                },
            ),
            EngineMsg::TabOpened { id, opener, .. } => (*id, format!("ouvert par l'onglet {opener}")),
            EngineMsg::WindowBlocked { id, url, .. } => (*id, format!("fenêtre bloquée {url}")),
            EngineMsg::Crashed { id, reason } => (*id, format!("PLANTAGE {reason}")),
            EngineMsg::PageFrozen { id, frozen, .. } => (*id, if *frozen { "PAGE FIGÉE".into() } else { "la page répond de nouveau".into() }),
            EngineMsg::Console { id, level, message } => (*id, format!("console.{level} {message}")),
            EngineMsg::PermissionRequest { id, origin, kind, .. } => (*id, format!("autorisation demandée : {kind} par {origin}")),
            EngineMsg::PageFullscreen { id, fullscreen } => (*id, format!("plein écran : {fullscreen}")),
            EngineMsg::Download { id, url, .. } => (*id, format!("téléchargement {url}")),
            EngineMsg::Login { id, .. } => (*id, "identifiants demandés par le serveur".into()),
            EngineMsg::Dialog { id, .. } => (*id, "dialogue de la page".into()),
            EngineMsg::TabClosed { id } => {
                self.dev_log.tabs.remove(id);
                return;
            },
            _ => return,
        };
        self.dev_log.push(id, &text);
    }

    /// Message du script des pages ; faux : c'est celui d'un addon.
    pub(super) fn dev_page_message(&mut self, id: TabId, body: &str) -> bool {
        let Some(text) = body.strip_prefix(PREFIX) else { return false };
        if self.settings().developer_mode {
            let (kind, text) = text.split_once('|').unwrap_or(("page", text));
            self.dev_log.push(id, &format!("{} {text}", shorten(kind, 20)));
        }
        true
    }

    /// Entêtes communs aux deux rapports.
    fn dev_header(&self, title: &str) -> String {
        let mode = match &self.mode {
            Mode::Main => "fenêtre principale".to_owned(),
            Mode::Window => "fenêtre".into(),
            Mode::App(app) => format!("application {}", app.name),
            Mode::Private => "navigation privée".into(),
            Mode::Viewer { .. } => "lecteur".into(),
        };
        let s = self.settings();
        format!(
            "=== TitanFox {} : {title} ===\n{}\nsystème : {} {} ({})\nmoteur : {} ; carte graphique : {}\n{mode} ; {} onglets ; agent {:?} ; \
             bloqueur {} ; extensions {} ; mode sombre {} ; bord à bord {} (Dock gardé : {}) ; énergie {:?}\n",
            env!("CARGO_PKG_VERSION"),
            jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H:%M:%S %:z"),
            std::env::consts::OS,
            crate::platform::os_version(),
            std::env::consts::ARCH,
            self.engine_name.as_deref().unwrap_or("?"),
            self.engine_gpu.as_deref().unwrap_or("?"),
            self.tabs.len(),
            s.user_agent,
            s.adblock_enabled,
            s.webview_extensions,
            s.dark_mode.enabled,
            self.edge.shown,
            s.edge_keep_dock,
            self.power_saving,
        )
    }

    fn dev_tab_line(&self, index: usize) -> String {
        let tab = &self.tabs[index];
        let mut states: Vec<String> = Vec::new();
        for (on, name) in [
            (index == self.active, "affiché"),
            (tab.loading, "en chargement"),
            (tab.hibernated, "en veille"),
            (!tab.in_engine && tab.is_web(), "absent du moteur"),
            (tab.keep_awake, "jamais en veille"),
            (tab.audible, "son"),
            (tab.muted, "muet"),
            (tab.frozen != Frozen::No, "FIGÉ"),
        ] {
            if on {
                states.push(name.into());
            }
        }
        if let Some(reason) = &tab.crashed {
            states.push(format!("PLANTÉ ({reason})"));
        }
        if let Some(stat) = self.hover_cards.stats.get(&tab.id) {
            states.push(format!("{} Mo, {:.1} % du processeur", stat.memory_kb / 1024, stat.cpu_percent));
        }
        format!("{} [{}] zoom {:.2}, {} bloqués", mask(&tab.url), states.join(", "), tab.zoom, tab.blocked)
    }

    /// Clic droit sur un onglet › « Copier les logs ».
    pub(super) fn copy_tab_log(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id) else { return };
        let tab = &self.tabs[index];
        let answers = tab.is_web() && tab.in_engine && tab.crashed.is_none() && tab.frozen == Frozen::No;
        self.dev_log.requests += 1;
        let number = self.dev_log.requests;
        self.dev_log.waiting = Some((id, number));
        if !answers {
            self.finish_tab_log(id, None, cx);
            return;
        }
        self.request(Pending::DevLog(id), |request| ShellMsg::EvalJs { id, request, script: PAGE_STATE.into() });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ANSWER).await;
            let _ = this.update(cx, |this, cx| {
                if this.dev_log.waiting == Some((id, number)) {
                    this.finish_tab_log(id, Some("la page n'a pas répondu".into()), cx);
                }
            });
        })
        .detach();
    }

    /// La page a répondu, ou ne le fera pas : le rapport est copié.
    pub(super) fn finish_tab_log(&mut self, id: TabId, page: Option<String>, cx: &mut Context<Self>) {
        if self.dev_log.waiting.take_if(|(tab, _)| *tab == id).is_none() {
            return;
        }
        let Some(index) = self.index_of(id) else { return };
        let page = page.map(|text| serde_json::from_str::<String>(&text).unwrap_or(text));
        let tab = &self.tabs[index];
        let mut out = self.dev_header("logs d'un onglet");
        let _ = writeln!(out, "\n--- onglet ---\n{}", self.dev_tab_line(index));
        let _ = writeln!(out, "titre : {}", shorten(&mask(&tab.title), 200));
        if let Some(page) = page {
            for line in page.lines() {
                let _ = writeln!(out, "{}", shorten(&mask(line), MAX_LINE));
            }
        }
        if !tab.blocked_hosts.is_empty() {
            let hosts: Vec<String> = tab.blocked_hosts.iter().take(40).map(|(host, count)| format!("{} ({count})", mask(host))).collect();
            let _ = writeln!(out, "domaines bloqués : {}", hosts.join(", "));
        }
        for url in &tab.blocked_windows {
            let _ = writeln!(out, "fenêtre bloquée : {}", mask(url));
        }
        let _ = writeln!(out, "\n--- journal de l'onglet ---");
        match self.dev_log.tabs.get(&id) {
            Some(lines) => {
                for line in lines {
                    let _ = writeln!(out, "{line}");
                }
            },
            None => out.push_str("(vide : rechargez la page, puis recommencez)\n"),
        }
        let host = host_of(&tab.url).unwrap_or_default();
        self.copy_report(out, 80, format!("Logs de {} copiés.", if host.is_empty() { "l'onglet" } else { &host }), cx);
    }

    /// Réglages › Développeurs › « Copier le debug du navigateur ».
    fn copy_debug(&mut self, cx: &mut Context<Self>) {
        let mut out = self.dev_header("debug du navigateur");
        out.push_str("\n--- onglets ---\n");
        for index in 0..self.tabs.len().min(80) {
            let _ = writeln!(out, "{}", self.dev_tab_line(index));
        }
        out.push_str("\n--- extensions ---\n");
        for extension in crate::extensions::list(&self.profile.data_dir) {
            let _ = writeln!(out, "{} {} ({}){}", extension.name, extension.version, extension.id, if extension.enabled { "" } else { ", désactivée" });
        }
        out.push_str("\n--- réglages ---\n");
        if let Ok(value) = serde_json::to_value(self.settings()) {
            plain_settings(&value, "", &mut out);
        }
        self.copy_report(out, usize::MAX, "Debug du navigateur copié.".into(), cx);
    }

    /// Ajoute les fichiers de journal (lus hors de l'interface) et copie ;
    /// `shell_lines` : seulement la fin du journal de TitanFox.
    fn copy_report(&mut self, mut out: String, shell_lines: usize, done: String, cx: &mut Context<Self>) {
        let folder = self.profile.logs_dir();
        cx.spawn(async move |this, cx| {
            let text = cx
                .background_executor()
                .spawn(async move {
                    if shell_lines == usize::MAX {
                        log_files(&folder, &mut out);
                    } else if let Some(text) = tail(&folder.join("shell.log"), shell_lines) {
                        let _ = writeln!(out, "\n--- shell.log (fin) ---\n{text}");
                    }
                    out
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.copy_text(text, cx);
                this.notice = Some(format!("{done} À coller où vous voulez : relisez avant de l'envoyer."));
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn dev_block(&self, theme: &Theme, cx: &mut Context<Self>) -> Block {
        let on = self.settings().developer_mode;
        Block {
            id: "dev-mode",
            title: "Signaler un problème",
            rows: vec![
                Row::new(
                    "Mode développeur",
                    "Note ce qui se passe dans chaque onglet (chargements, erreurs, plantages), en mémoire seulement. Le clic droit sur un \
                     onglet propose alors « Copier les logs ». Rechargez la page pour en avoir les erreurs.",
                )
                .keywords("dev debug logs journal erreurs console onglet copier")
                .control(switch("developer-mode", on, theme).on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.update_settings(cx, |s| s.developer_mode = !s.developer_mode);
                    this.dev_log = DevLog::default();
                    this.send_addons();
                }))),
                Row::new(
                    "Copier le debug du navigateur",
                    "Versions, réglages, extensions, onglets, journaux et derniers plantages. Sans mots de passe, cookies, courriels ni \
                     paramètres des adresses ; les sites ouverts y figurent.",
                )
                .keywords("dev debug logs journal rapport copier plantage diagnostic")
                .control(
                    text_button("copy-debug", "Copier", theme.primary).on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.copy_debug(cx))),
                ),
            ],
            advanced: vec![],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_hide_what_identifies_or_opens_doors() {
        assert_eq!(
            mask("GET https://moi:mdp@a.test/x/y?code=4%2Fabc&state=z#jeton (index):1"),
            "GET https://a.test/x/y?code=…&state=…#… (index):1"
        );
        assert_eq!(mask("compte renard@exemple.fr, ok"), "compte <courriel>, ok");
        assert_eq!(mask("Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9abcd"), "Bearer eyJh…");
        assert_eq!(mask("https://a.test/u/renard%40exemple.fr/AF1QipN0123456789abcdefghijklmnop0"), "https://a.test/u/…/AF1Q…");
        // Ce qui aide à comprendre reste lisible.
        let line = "TypeError: undefined is not a function (evaluating 'a.b()') @ https://a.test/app.js:12";
        assert_eq!(mask(line), line);
        assert_eq!(mask("libsystem_kernel.dylib __pthread_kill été"), "libsystem_kernel.dylib __pthread_kill été");
    }

    #[test]
    fn settings_are_listed_without_free_text() {
        let value = serde_json::json!({ "theme": "dark", "zoom": 1.5, "home_url": "https://a.test/", "sync_token": "abc", "list": ["a", "b"],
            "privacy": { "send_gpc": true, "server_url": "x" }, "vide": [], "sites": { "b.test": { "on": true } } });
        let mut out = String::new();
        plain_settings(&value, "", &mut out);
        assert!(out.contains("theme : \"dark\"") && out.contains("privacy.send_gpc : true") && out.contains("list : 2 éléments"));
        assert!(!out.contains("a.test") && !out.contains("abc") && !out.contains("server") && !out.contains("b.test"), "{out}");
    }

    #[test]
    fn journal_is_bounded_and_skips_repeats() {
        let mut log = DevLog::default();
        for index in 0..KEPT + 20 {
            log.push(1, &format!("ligne {index}"));
            log.push(1, &format!("ligne {index}"));
        }
        assert_eq!(log.tabs[&1].len(), KEPT);
        assert!(log.tabs[&1].back().unwrap().ends_with(&format!("ligne {}", KEPT + 19)));
    }

    #[test]
    fn mac_crash_reports_are_summed_up() {
        let report = "{\"app_name\":\"titanfox\"}\n{\"procName\":\"titanfox\",\"exception\":{\"type\":\"EXC_BAD_ACCESS\"},\"termination\":null,\
            \"faultingThread\":0,\"threads\":[{\"frames\":[{\"imageIndex\":0,\"symbol\":\"objc_msgSend\",\"imageOffset\":4}]}],\"usedImages\":[{\"name\":\"libobjc\"}]}";
        let text = crash_summary(report).unwrap();
        assert!(text.contains("EXC_BAD_ACCESS") && text.contains("libobjc objc_msgSend"), "{text}");
        assert_eq!(crash_summary("illisible"), None);
    }
}

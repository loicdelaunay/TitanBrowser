//! Pilotage par MCP, et requêtes au moteur dont la réponse arrive plus tard
//! (exécution de JavaScript, capture d'écran).

use std::sync::mpsc::Sender;

use futures::StreamExt;
use gpui::{Context, Window};
use serde_json::{Value, json};
use titanfox_ipc::{ShellMsg, TabId};

use super::{Browser, EngineState};
use crate::mcp::{self, McpCall};
use crate::omnibox::{self, Destination};
use crate::theme::Theme;

/// Réponse attendue du moteur.
pub(super) enum Pending {
    /// Résultat d'un outil MCP.
    Mcp { reply: Sender<Result<Value, String>>, screenshot: bool },
    /// Informations de la page pour l'installation d'une application.
    PageInfo,
    /// Requête de l'inspecteur.
    Inspector(super::inspector::Query),
    /// Recherche dans la page.
    Find,
    /// Mode lecture.
    Reader(super::reader::Query),
}

impl Browser {
    /// Démarre le serveur MCP s'il est activé dans les réglages, ou si
    /// `TITANFOX_MCP_PORT` est définie (développement).
    pub(super) fn start_mcp(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let forced = std::env::var("TITANFOX_MCP_PORT").ok().and_then(|port| port.parse::<u16>().ok());
        let Some(port) = forced.or(self.settings().mcp_enabled.then_some(self.settings().mcp_port)) else {
            return;
        };
        let started = mcp::load_or_create_token(&self.profile.data_dir).and_then(|token| mcp::start(port, token));
        match started {
            Ok((address, mut calls)) => {
                log::info!("serveur MCP : http://{address}/mcp");
                self.mcp_address = Some(address);
                self.mcp_task = Some(cx.spawn_in(window, async move |this, cx| {
                    while let Some(call) = calls.next().await {
                        let alive = this.update_in(cx, |this, window, cx| this.mcp_call(call, window, cx));
                        if alive.is_err() {
                            break;
                        }
                    }
                }));
            },
            Err(error) => log::error!("serveur MCP non démarré sur le port {port} : {error}"),
        }
    }

    /// Envoie une requête au moteur et note qui attend la réponse.
    pub(super) fn request(&mut self, pending: Pending, build: impl FnOnce(u64) -> ShellMsg) -> u64 {
        let request = self.next_request;
        self.next_request += 1;
        self.pending.insert(request, pending);
        self.send(build(request));
        request
    }

    pub(super) fn on_engine_result(
        &mut self,
        request: u64,
        result: Result<String, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.pending.remove(&request) {
            Some(Pending::Mcp { reply, screenshot }) => {
                let value = result.and_then(|text| {
                    if screenshot {
                        Ok(json!({ "image_png": text }))
                    } else {
                        serde_json::from_str::<Value>(&text).map_err(|error| error.to_string())
                    }
                });
                let _ = reply.send(value);
            },
            Some(Pending::PageInfo) => self.on_page_info(result, window, cx),
            Some(Pending::Inspector(query)) => self.on_inspector_result(query, result, cx),
            Some(Pending::Find) => self.on_find_result(result, cx),
            Some(Pending::Reader(query)) => self.on_reader_result(query, result, cx),
            None => {},
        }
    }

    /// Le moteur ne répondra plus : chacun reçoit une erreur.
    pub(super) fn fail_pending(&mut self, reason: &str, cx: &mut Context<Self>) {
        for (_, pending) in self.pending.drain() {
            match pending {
                Pending::Mcp { reply, .. } => drop(reply.send(Err(reason.to_owned()))),
                Pending::PageInfo => {
                    if let Some(dialog) = self.install.as_mut() {
                        dialog.fail(reason.to_owned());
                    }
                },
                Pending::Inspector(_) | Pending::Find | Pending::Reader(_) => {},
            }
        }
        cx.notify();
    }

    fn tab_json(&self, index: usize) -> Value {
        let tab = &self.tabs[index];
        json!({
            "id": tab.id,
            "index": index,
            "active": index == self.active,
            "kind": if tab.is_web() { "web" } else { "internal" },
            "url": tab.url,
            "title": tab.display_title(),
            "loading": tab.loading,
            "hibernated": tab.hibernated,
            "keep_awake": tab.keep_awake,
            "audible": tab.audible,
            "muted": tab.muted,
            "can_go_back": tab.can_go_back,
            "can_go_forward": tab.can_go_forward,
            "blocked_requests": tab.blocked,
            "zoom": tab.zoom,
            "crashed": tab.crashed,
        })
    }

    /// Onglet visé par l'argument « id », ou l'onglet actif.
    fn target_tab(&self, args: &Value) -> Result<usize, String> {
        match args.get("id") {
            None | Some(Value::Null) => Ok(self.active),
            Some(id) => {
                let id = id.as_u64().ok_or("« id » doit être un entier")?;
                self.index_of(id).ok_or_else(|| format!("onglet {id} introuvable"))
            },
        }
    }

    /// Onglet web chargé dans le moteur, cible d'une requête de page.
    fn loaded_tab(&self, args: &Value) -> Result<TabId, String> {
        let index = self.target_tab(args)?;
        let tab = &self.tabs[index];
        if !tab.is_web() {
            return Err("l'onglet n'affiche pas une page web".into());
        }
        if !tab.in_engine {
            return Err("l'onglet est en veille : activez-le d'abord".into());
        }
        Ok(tab.id)
    }

    fn mcp_call(&mut self, call: McpCall, window: &mut Window, cx: &mut Context<Self>) {
        let McpCall { tool, args, reply } = call;
        // Outils dont la réponse vient du moteur.
        match tool.as_str() {
            "eval_js" | "screenshot" => {
                let screenshot = tool == "screenshot";
                let target = self.loaded_tab(&args);
                let script = args.get("script").and_then(Value::as_str).map(str::to_owned);
                match (target, script) {
                    (Err(error), _) => drop(reply.send(Err(error))),
                    (Ok(_), None) if !screenshot => drop(reply.send(Err("paramètre « script » manquant".into()))),
                    (Ok(id), script) => {
                        self.request(Pending::Mcp { reply, screenshot }, |request| {
                            if screenshot {
                                ShellMsg::Screenshot { id, request }
                            } else {
                                ShellMsg::EvalJs { id, request, script: script.unwrap_or_default() }
                            }
                        });
                    },
                }
                return;
            },
            _ => {},
        }
        let result = self.mcp_call_now(&tool, &args, window, cx);
        let _ = reply.send(result);
    }

    fn mcp_call_now(&mut self, tool: &str, args: &Value, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        match tool {
            "get_state" => {
                return Ok(json!({
                    "engine": match &self.engine_state {
                        EngineState::Starting => "starting".to_owned(),
                        EngineState::Ready => "ready".to_owned(),
                        EngineState::Failed(reason) => format!("failed: {reason}"),
                    },
                    "pages_gpu": self.engine_gpu,
                    "engine_name": self.engine_name,
                    "native_ui": self.native_ui,
                    "visible": self.visible,
                    "adblock_enabled": self.settings().adblock_enabled,
                    "adblock_rules": self.adblock_rules,
                    "tab_layout": self.settings().tab_layout,
                    "beside": self.beside_index().map(|index| self.tabs[index].id),
                    "dark": Theme::get(cx).dark,
                    "tab_count": self.tabs.len(),
                    "active_tab": self.tab_json(self.active),
                    "database": self.profile.database,
                    "portable": self.profile.portable,
                    "version": env!("CARGO_PKG_VERSION"),
                }));
            },
            "list_tabs" => {
                return Ok(Value::Array((0..self.tabs.len()).map(|i| self.tab_json(i)).collect()));
            },
            "open_tab" => match args.get("url").and_then(Value::as_str) {
                Some(input) => match omnibox::resolve(input, self.settings().search_engine) {
                    Some(Destination::Url(url)) => self.open_url_in_new_tab(url, window, cx),
                    Some(Destination::Internal(page)) => self.show_page(page, window, cx),
                    None => return Err("url vide".into()),
                },
                None => self.new_tab(window, cx),
            },
            "close_tab" => {
                let index = self.target_tab(args)?;
                self.close_tab(index, window, cx);
            },
            "activate_tab" => {
                let index = self.target_tab(args)?;
                self.activate(index, window, cx);
            },
            "move_tab" => {
                let from = self.target_tab(args)?;
                let to = args.get("index").and_then(Value::as_u64).ok_or("paramètre « index » manquant")? as usize;
                if to >= self.tabs.len() {
                    return Err(format!("index hors limites (0 à {})", self.tabs.len() - 1));
                }
                self.move_tab(from, to, window, cx);
                return Ok(Value::Array((0..self.tabs.len()).map(|i| self.tab_json(i)).collect()));
            },
            "set_engine" => {
                let kind = match args.get("engine").and_then(Value::as_str) {
                    Some("servo") => crate::settings::EngineKind::Servo,
                    Some("system") => crate::settings::EngineKind::System,
                    _ => return Err("« engine » doit valoir « servo » ou « system »".into()),
                };
                self.switch_engine(kind, window, cx);
                return Ok(json!({ "engine": kind }));
            },
            "hibernate_tab" => {
                let index = self.target_tab(args)?;
                if self.tabs[index].keep_awake {
                    return Err("cet onglet est réglé pour ne jamais être mis en veille".into());
                }
                if !self.hibernate(index, false) {
                    return Err("seul un onglet web chargé et non affiché peut être mis en veille".into());
                }
                cx.notify();
                return Ok(self.tab_json(index));
            },
            "navigate" => {
                let input = args.get("url").and_then(Value::as_str).ok_or("paramètre « url » manquant")?;
                if args.get("id").is_some() {
                    let index = self.target_tab(args)?;
                    self.activate(index, window, cx);
                }
                let destination = omnibox::resolve(input, self.settings().search_engine).ok_or("url vide")?;
                self.navigate(destination, window, cx);
            },
            "reload" => self.reload(cx),
            "go_back" => self.go_back(cx),
            "go_forward" => self.go_forward(cx),
            "open_private_window" => {
                let urls = args.get("url").and_then(Value::as_str).map(|url| vec![url.to_owned()]).unwrap_or_default();
                crate::open_private_window(urls, cx);
            },
            "split_tab" => {
                let active = self.tabs[self.active].id;
                match args.get("id").and_then(Value::as_u64) {
                    Some(id) => self.split_tabs(active, id, active, window, cx),
                    None => self.unsplit(active, cx),
                }
            },
            "translate_page" => {
                let index = self.target_tab(args)?;
                let id = self.tabs[index].id;
                self.translate_from_tool(id, args.get("original").and_then(Value::as_bool).unwrap_or(false), cx)?;
            },
            "shortcut" => {
                let name = args.get("name").cloned().ok_or("paramètre « name » manquant")?;
                let shortcut: titanfox_ipc::Shortcut =
                    serde_json::from_value(name).map_err(|error| format!("raccourci inconnu : {error}"))?;
                self.on_shortcut(shortcut, window, cx);
            },
            _ => return Err(format!("outil inconnu : {tool}")),
        }
        Ok(self.tab_json(self.active))
    }
}

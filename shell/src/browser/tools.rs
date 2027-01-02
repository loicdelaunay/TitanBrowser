//! Pilotage par MCP, et requêtes au moteur dont la réponse arrive plus tard
//! (exécution de JavaScript, capture d'écran).

use std::time::{Duration, Instant};

use gpui::{Context, Window, px, size};
use serde_json::{Value, json};
use titanfox_ipc::{ShellMsg, TabId};

use super::{Browser, EngineState};
use crate::mcp::Reply;
use crate::omnibox::{self, Destination};
use crate::theme::Theme;

/// Un onglet reste éveillé ce temps-là après la dernière commande d'un assistant.
const DRIVEN_FOR: Duration = Duration::from_secs(600);

/// Réponse attendue du moteur.
pub(super) enum Pending {
    /// Résultat d'un outil MCP.
    Mcp { reply: Reply, screenshot: bool },
    /// Informations de la page pour l'installation d'une application.
    PageInfo,
    /// Requête de l'inspecteur.
    Inspector(super::inspector::Query),
    /// Recherche dans la page.
    Find,
    /// Mode lecture.
    Reader(super::reader::Query),
    /// Lecture à voix haute de l'onglet.
    Aloud(TabId),
    /// État de la page, pour les logs de l'onglet.
    DevLog(TabId),
    /// Tâche qui attend la réponse (capture de la page).
    Answer(futures::channel::oneshot::Sender<Result<String, String>>),
}

impl Browser {
    /// Menu › « Image dans l'image » : la plus grande vidéo de la page.
    pub(super) fn toggle_pip(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active).filter(|tab| tab.is_web()) else { return };
        let id = tab.id;
        let script = titanfox_pages::scripts::pip_toggle_script();
        let (sender, receiver) = futures::channel::oneshot::channel();
        // Chromium n'accepte que depuis un geste de l'utilisateur, ce que dit
        // `userGesture` ; WebKit considère ainsi tout script de l'application.
        self.request(Pending::Answer(sender), |request| {
            if cfg!(windows) {
                let params = json!({ "expression": script, "userGesture": true, "returnByValue": true }).to_string();
                ShellMsg::Cdp { id, request, session: None, method: "Runtime.evaluate".into(), params }
            } else {
                ShellMsg::EvalJs { id, request, script }
            }
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(answer)) = receiver.await else { return };
            let notice = if answer.contains("cadre") {
                "La vidéo est dans un lecteur intégré : survolez-la et utilisez son bouton « Image dans l'image »."
            } else if answer.contains("aucune") {
                "Aucune vidéo à détacher dans cette page. Lancez-la d'abord."
            } else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                this.show_toast(notice, None, cx);
            });
        })
        .detach();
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
            Some(Pending::Aloud(id)) => self.on_aloud_result(id, result, cx),
            Some(Pending::DevLog(id)) => self.finish_tab_log(id, Some(result.unwrap_or_else(|error| error)), cx),
            Some(Pending::Answer(sender)) => drop(sender.send(result)),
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
                Pending::Inspector(_) | Pending::Find | Pending::Reader(_) | Pending::Aloud(_) | Pending::DevLog(_) | Pending::Answer(_) => {},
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

    /// Le moteur connaît-il le protocole DevTools de Chromium (WebView2) ?
    pub fn has_devtools_protocol(&self) -> bool {
        cfg!(windows) && (self.is_private() || self.settings().engine == crate::settings::EngineKind::System)
    }

    pub fn has_tab(&self, id: TabId) -> bool {
        self.index_of(id).is_some()
    }

    /// Onglets de la fenêtre, au format des pages du serveur MCP.
    pub fn mcp_pages(&self) -> Vec<Value> {
        let page = |(index, tab): (usize, &super::Tab)| {
            json!({
                "id": tab.id,
                "url": tab.url,
                "title": tab.display_title(),
                "selected": index == self.active,
                "loading": tab.loading,
                "web": tab.is_web(),
            })
        };
        self.tabs.iter().enumerate().map(page).collect()
    }

    /// Dit à l'utilisateur qu'un assistant pilote le navigateur.
    pub fn announce_assistant(&mut self, cx: &mut Context<Self>) {
        if self.settings().mcp_notice {
            self.notice = Some("Un assistant pilote TitanFox. Pour l'arrêter : Réglages › TitanFox › Développeurs › Pilotage par MCP.".into());
            cx.notify();
        }
    }

    /// Un onglet piloté ne se met ni en veille ni en pause.
    fn mcp_touch(&mut self, id: TabId) {
        let first = self.mcp_driven.insert(id, Instant::now()).is_none_or(|last| last.elapsed() > DRIVEN_FOR);
        if first && let Some(index) = self.index_of(id) {
            self.send_keep_awake(index);
        }
    }

    /// Onglet piloté il y a peu par un assistant.
    pub(super) fn is_driven(&self, id: TabId) -> bool {
        self.mcp_driven.get(&id).is_some_and(|last| last.elapsed() < DRIVEN_FOR)
    }

    /// Rend au rythme normal les onglets que plus aucun assistant ne pilote.
    pub(super) fn release_driven_tabs(&mut self) {
        let done: Vec<TabId> = self.mcp_driven.iter().filter(|(_, last)| last.elapsed() >= DRIVEN_FOR).map(|(id, _)| *id).collect();
        for id in done {
            self.mcp_driven.remove(&id);
            if let Some(index) = self.index_of(id) {
                self.send_keep_awake(index);
            }
        }
    }

    /// L'onglet a-t-il été recréé dans le moteur depuis la dernière question ?
    pub fn take_renewed(&mut self, id: TabId) -> bool {
        self.mcp_renewed.remove(&id)
    }

    /// Commande DevTools d'un assistant.
    pub fn mcp_cdp(&mut self, id: TabId, session: Option<String>, method: String, params: &Value, reply: Reply) {
        if let Err(error) = self.loaded_tab(&json!({ "id": id })) {
            return drop(reply.send(Err(error)));
        }
        self.mcp_touch(id);
        let params = params.to_string();
        self.request(Pending::Mcp { reply, screenshot: false }, |request| ShellMsg::Cdp { id, request, session, method, params });
    }

    pub fn mcp_watch(&mut self, id: TabId, events: Vec<String>) {
        self.send(ShellMsg::CdpWatch { id, events });
    }

    /// Commande du serveur MCP pour l'onglet `id` de cette fenêtre (l'onglet
    /// visé, ou celui qui était sélectionné). `number` : numéro de page d'un
    /// onglet.
    #[allow(clippy::too_many_arguments)]
    pub fn mcp_browser(&mut self, command: &str, id: TabId, mut args: Value, number: &dyn Fn(TabId) -> u64, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        // Les anciens outils prennent l'onglet affiché quand « id » manque.
        if args.get("id").is_some_and(|id| !id.is_null()) {
            args["id"] = json!(id);
        }
        self.mcp_touch(id);
        match command {
            "eval" | "eval_js" | "screenshot" => {
                let screenshot = command == "screenshot";
                let script = args.get("script").and_then(Value::as_str).map(str::to_owned);
                match (self.loaded_tab(&json!({ "id": id })), script) {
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
            },
            "wake_page" => self.wake_for_assistant(id, reply, window, cx),
            _ => {
                let result = self.mcp_now(command, id, &args, window, cx).map(|mut value| {
                    // Une page rendue porte son numéro parmi toutes les fenêtres.
                    if command == "new_page" {
                        value["id"] = json!(number(value["id"].as_u64().unwrap_or_default()));
                    }
                    value
                });
                let _ = reply.send(result);
            },
        }
    }

    /// Charge une page en veille, et répond quand le moteur l'a.
    fn wake_for_assistant(&mut self, id: TabId, reply: Reply, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            let limit = Instant::now() + Duration::from_secs(14);
            loop {
                let ready = this.update_in(cx, |this, window, cx| {
                    let index = this.index_of(id).ok_or("l'onglet a été fermé")?;
                    if let EngineState::Failed(reason) = &this.engine_state {
                        return Err(format!("le moteur ne marche pas : {reason}"));
                    }
                    if !this.tabs[index].in_engine {
                        this.tabs[index].hibernated = false;
                        this.ensure_in_engine(index);
                        cx.notify();
                    }
                    let ready = this.tabs[index].in_engine && this.engine_ready();
                    if ready && this.take_renewed(id) {
                        crate::mcp::forget(window.window_handle().window_id(), id, cx);
                    }
                    Ok(ready)
                });
                let result = match ready {
                    Ok(Ok(true)) => Ok(Value::Null),
                    Ok(Ok(false)) if Instant::now() < limit => {
                        cx.background_executor().timer(Duration::from_millis(100)).await;
                        continue;
                    },
                    Ok(Ok(false)) => Err("la page ne se charge pas : le moteur démarre encore".to_owned()),
                    Ok(Err(error)) => Err(error),
                    Err(_) => Err("la fenêtre a été fermée".to_owned()),
                };
                let _ = reply.send(result);
                return;
            }
        })
        .detach();
    }

    /// Commandes communes aux navigateurs (voir `titanfox_mcp::Backend`),
    /// sinon outils propres à TitanFox.
    fn mcp_now(&mut self, command: &str, id: TabId, args: &Value, window: &mut Window, cx: &mut Context<Self>) -> Result<Value, String> {
        let index = self.index_of(id).ok_or("onglet introuvable")?;
        match command {
            "new_page" => {
                let input = args.get("url").and_then(Value::as_str).unwrap_or("about:blank");
                let destination = omnibox::resolve(input, &self.settings().engines()).ok_or("url vide")?;
                let background = args["background"] == true;
                if !self.visible && !background {
                    self.reveal(Vec::new(), window, cx);
                }
                let before = self.next_tab_id;
                match destination {
                    Destination::Url(url) if background => self.open_url_in_background_tab(url, cx),
                    Destination::Url(url) => self.open_url_in_new_tab(url, window, cx),
                    Destination::Internal(page) => self.show_page(page, window, cx),
                }
                let opened = self.index_of(before).unwrap_or(self.active);
                return Ok(self.mcp_pages().swap_remove(opened));
            },
            "close_page" => self.close_tab(index, window, cx),
            "select_page" => {
                if args["front"] == true {
                    if !self.visible {
                        self.reveal(Vec::new(), window, cx);
                    }
                    self.activate(index, window, cx);
                    if !window.is_window_active() {
                        window.activate_window();
                    }
                }
            },
            // Ces commandes de l'interface visent l'onglet affiché : dans un
            // autre, la page s'en charge elle-même.
            "navigate" | "reload" | "back" | "forward" if index != self.active && args.get("id").is_some() => {
                let script = match command {
                    "navigate" => {
                        let input = args.get("url").and_then(Value::as_str).ok_or("paramètre « url » manquant")?;
                        match omnibox::resolve(input, &self.settings().engines()) {
                            Some(Destination::Url(url)) => {
                                self.send(ShellMsg::Navigate { id, url });
                                return Ok(Value::Null);
                            },
                            _ => return Err("adresse web attendue pour un onglet en arrière-plan".into()),
                        }
                    },
                    "reload" => "location.reload()",
                    "back" => "history.back()",
                    _ => "history.forward()",
                };
                self.send(ShellMsg::EvalJs { id, request: 0, script: script.into() });
            },
            "back" => self.go_back(cx),
            "forward" => self.go_forward(cx),
            "resize_page" => {
                let side = |name: &str| args.get(name).and_then(Value::as_f64).filter(|side| (1.0..=10000.0).contains(side));
                let (Some(width), Some(height)) = (side("width"), side("height")) else {
                    return Err("« width » et « height » attendus, en pixels".into());
                };
                // La fenêtre grandit ou rétrécit d'autant que la page.
                let (page, scale, now) = (self.active_page_rect(), window.scale_factor(), window.viewport_size());
                let grow = |side: gpui::Pixels, wanted: f64, current: i32| side + px(wanted as f32 - current as f32 / scale);
                window.resize(size(grow(now.width, width, page.width as i32), grow(now.height, height, page.height as i32)));
            },
            "open_devtools" => {
                self.activate(index, window, cx);
                self.send(ShellMsg::OpenDevTools { id });
            },
            _ => return self.mcp_call_now(command, args, window, cx),
        }
        Ok(Value::Null)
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
                    "edge_to_edge": self.edge.shown,
                    "window_size": [f32::from(window.viewport_size().width), f32::from(window.viewport_size().height)],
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
                Some(input) => match omnibox::resolve(input, &self.settings().engines()) {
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
                let destination = omnibox::resolve(input, &self.settings().engines()).ok_or("url vide")?;
                self.navigate(destination, window, cx);
            },
            "reload" => self.reload(cx),
            "go_back" => self.go_back(cx),
            "go_forward" => self.go_forward(cx),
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
                let flag = |name: &str| args.get(name).and_then(Value::as_bool);
                self.translate_from_tool(id, flag("original").unwrap_or(false), flag("automatic"), cx)?;
            },
            // Menu de la page › « Capturer la page » (essais).
            "capture_page" => {
                use super::page_capture::Shot;
                let shot = match args.get("area").and_then(Value::as_str) {
                    Some("full") => Shot::Full,
                    Some("visible") => Shot::Visible,
                    Some("element") => Shot::Element,
                    _ => return Err("« area » doit valoir « full », « visible » ou « element »".into()),
                };
                let id = self.active_web_tab().ok_or("aucune page affichée")?.id;
                self.capture_page(id, shot, window, cx);
            },
            "shortcut" => {
                let name = args.get("name").cloned().ok_or("paramètre « name » manquant")?;
                let shortcut: titanfox_ipc::Shortcut =
                    serde_json::from_value(name).map_err(|error| format!("raccourci inconnu : {error}"))?;
                // Un assistant ne ferme pas le navigateur de l'utilisateur.
                if shortcut == titanfox_ipc::Shortcut::Quit {
                    return Err("ce raccourci est réservé à l'utilisateur".into());
                }
                self.on_shortcut(shortcut, window, cx);
            },
            _ => return Err(format!("outil inconnu : {tool}")),
        }
        Ok(self.tab_json(self.active))
    }
}

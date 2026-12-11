//! Inspecteur de page, ancré sous la page : éléments, console, réseau,
//! stockage, sources et performances.
//!
//! Il interroge la page en y exécutant du JavaScript (voir `inspector_js`).
//! Pour un débogage complet (points d'arrêt, profilage), le moteur peut
//! aussi ouvrir le serveur de débogage distant de Servo, auquel se
//! connectent les outils de développement de Firefox.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, Div, Entity, MouseButton, MouseMoveEvent, Pixels, SharedString,
    Subscription, Window, div, prelude::*, px, uniform_list,
};
use serde_json::Value;
use titanfox_ipc::{ShellMsg, TabId};

use super::inspector_js::{self, PICK_PREFIX};
use super::tools::Pending;
use super::{Browser, TabContent};
use crate::assets::Icon;
use crate::text_input::{TextInput, TextInputEvent};
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{chip, icon, icon_button, text_button};

/// Lignes de console gardées par onglet.
const CONSOLE_LIMIT: usize = 2000;
/// Requêtes réseau gardées.
const NETWORK_LIMIT: usize = 5000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Panel {
    Elements,
    Console,
    Network,
    Storage,
    Sources,
    Performance,
}

impl Panel {
    const ALL: [(Panel, &'static str, Icon); 6] = [
        (Panel::Elements, "Éléments", Icon::Code),
        (Panel::Console, "Console", Icon::Terminal),
        (Panel::Network, "Réseau", Icon::Lan),
        (Panel::Storage, "Stockage", Icon::Storage),
        (Panel::Sources, "Sources", Icon::Description),
        (Panel::Performance, "Performances", Icon::Memory),
    ];
}

/// Requêtes de l'inspecteur au moteur.
#[derive(Clone, Debug)]
pub(super) enum Query {
    Root,
    Children(u64),
    Details(u64),
    Reveal,
    Storage,
    Sources,
    SourceText(String),
    Perf,
    Eval,
    Ignore,
}

#[derive(Clone, Debug)]
struct Node {
    kind: u64,
    tag: String,
    attrs: Vec<(String, String)>,
    text: String,
    count: u64,
    children: Option<Vec<u64>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum LineKind {
    Log,
    Info,
    Warn,
    Error,
    Debug,
    Input,
    Result,
    ResultError,
}

#[derive(Clone, Debug)]
pub(super) struct ConsoleLine {
    pub kind: LineKind,
    pub text: SharedString,
}

#[derive(Clone, Debug)]
pub(super) struct NetRow {
    pub method: String,
    pub kind: String,
    pub url: String,
    pub blocked: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConsoleFilter {
    All,
    Errors,
    Warnings,
    Logs,
}

pub(super) struct Inspector {
    pub tab: TabId,
    pub panel: Panel,
    nodes: HashMap<u64, Node>,
    root: Option<u64>,
    expanded: HashSet<u64>,
    selected: Option<u64>,
    details: Option<Value>,
    pub picking: bool,
    console_input: Entity<TextInput>,
    console_filter: ConsoleFilter,
    selected_request: Option<usize>,
    storage: Option<Value>,
    sources: Option<Value>,
    source_view: Option<(String, Rc<Vec<SharedString>>)>,
    perf: Option<Value>,
    _subscription: Subscription,
}

fn as_u64(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_f64().map(|f| f as u64))
}

fn parse_node(value: &Value) -> Option<(u64, Node)> {
    let id = as_u64(value.get("id")?)?;
    let attrs = value
        .get("attrs")
        .and_then(Value::as_array)
        .map(|attrs| {
            attrs
                .iter()
                .filter_map(|pair| Some((pair.get(0)?.as_str()?.to_owned(), pair.get(1)?.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default();
    Some((
        id,
        Node {
            kind: value.get("type").and_then(as_u64).unwrap_or(1),
            tag: value.get("tag").and_then(Value::as_str).unwrap_or_default().to_owned(),
            attrs,
            text: value.get("text").and_then(Value::as_str).unwrap_or_default().to_owned(),
            count: value.get("count").and_then(as_u64).unwrap_or(0),
            children: None,
        },
    ))
}

/// Lignes de code à afficher : les très longues lignes (code minifié) sont
/// coupées en morceaux.
fn code_lines(text: &str) -> Vec<SharedString> {
    const WIDTH: usize = 220;
    let mut lines = Vec::new();
    for line in text.lines() {
        let line = line.replace('\t', "    ");
        if line.chars().count() <= WIDTH {
            lines.push(line.into());
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        for chunk in chars.chunks(WIDTH) {
            lines.push(chunk.iter().collect::<String>().into());
        }
    }
    if lines.is_empty() {
        lines.push("(vide)".into());
    }
    lines
}

/// Rangée de l'arbre des éléments.
#[derive(Clone)]
struct TreeRow {
    id: u64,
    depth: usize,
}

impl Inspector {
    /// Rangées visibles de l'arbre (nœuds dépliés seulement).
    fn rows(&self) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        let Some(root) = self.root else { return rows };
        let mut stack = vec![(root, 0usize)];
        while let Some((id, depth)) = stack.pop() {
            rows.push(TreeRow { id, depth });
            if self.expanded.contains(&id)
                && let Some(children) = self.nodes.get(&id).and_then(|n| n.children.as_ref())
            {
                for child in children.iter().rev() {
                    stack.push((*child, depth + 1));
                }
            }
        }
        rows
    }
}

impl Browser {
    // --- Ouverture, fermeture ----------------------------------------------

    pub(super) fn toggle_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.native_ui {
            // WebView du système : ses propres outils de développement (ceux d'Edge).
            if let Some(tab) = self.active_web_tab() {
                let id = tab.id;
                self.send(ShellMsg::OpenDevTools { id });
            }
            return;
        }
        if self.inspector.is_some() {
            self.close_inspector(cx);
        } else {
            self.open_inspector(Panel::Elements, window, cx);
        }
    }

    pub(super) fn open_inspector(&mut self, panel: Panel, window: &mut Window, cx: &mut Context<Self>) {
        let tab = &self.tabs[self.active];
        if tab.content != TabContent::Web {
            return;
        }
        let id = tab.id;
        if let Some(inspector) = self.inspector.as_mut()
            && inspector.tab == id
        {
            inspector.panel = panel;
            cx.notify();
            return;
        }
        let input = cx.new(|cx| TextInput::new("Expression JavaScript (Entrée pour exécuter)", window, cx));
        let subscription = cx.subscribe_in(&input, window, |this, input, event, _, cx| {
            if let TextInputEvent::Submit(text) = event {
                let text = text.clone();
                input.update(cx, |input, cx| input.set_text("", cx));
                this.console_eval(text, cx);
            }
        });
        self.inspector = Some(Inspector {
            tab: id,
            panel,
            nodes: HashMap::new(),
            root: None,
            expanded: HashSet::new(),
            selected: None,
            details: None,
            picking: false,
            console_input: input,
            console_filter: ConsoleFilter::All,
            selected_request: None,
            storage: None,
            sources: None,
            source_view: None,
            perf: None,
            _subscription: subscription,
        });
        self.network.clear();
        self.send(ShellMsg::SetNetworkCapture { id: Some(id) });
        self.inspector_query(Query::Root, "__tfi.root()".into());
        cx.notify();
    }

    pub(super) fn close_inspector(&mut self, cx: &mut Context<Self>) {
        if self.inspector.take().is_some() {
            self.send(ShellMsg::SetNetworkCapture { id: None });
            self.send_page_js("__tfi.highlight(0)");
            cx.notify();
        }
    }

    /// L'inspecteur suit l'onglet affiché.
    pub(super) fn retarget_inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(inspector) = self.inspector.as_ref() else { return };
        let tab = &self.tabs[self.active];
        if tab.id == inspector.tab {
            return;
        }
        let panel = inspector.panel;
        self.inspector = None;
        if tab.content == TabContent::Web {
            self.open_inspector(panel, window, cx);
        } else {
            self.send(ShellMsg::SetNetworkCapture { id: None });
        }
    }

    /// Ouvre l'inspecteur sur l'élément sous un point de la page (menu « Inspecter »).
    pub(super) fn inspect_point(&mut self, tab: TabId, x: i32, y: i32, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs[self.active].id != tab {
            return;
        }
        self.open_inspector(Panel::Elements, window, cx);
        // Pixels physiques → pixels CSS.
        let ratio = window.scale_factor() * self.tabs[self.active].zoom;
        let (cx_px, cy_px) = (x as f32 / ratio, y as f32 / ratio);
        self.inspector_query(Query::Reveal, format!("__tfi.at({cx_px}, {cy_px})"));
    }

    // --- Échanges avec la page ---------------------------------------------

    fn inspector_query(&mut self, query: Query, call: String) {
        let Some(tab) = self.inspector.as_ref().map(|i| i.tab) else { return };
        let script = inspector_js::script(&call);
        self.request(Pending::Inspector(query), |request| ShellMsg::EvalJs { id: tab, request, script });
    }

    fn send_page_js(&mut self, call: &str) {
        let Some(tab) = self.inspector.as_ref().map(|i| i.tab).or(Some(self.tabs[self.active].id)) else { return };
        let script = inspector_js::script(call);
        self.request(Pending::Inspector(Query::Ignore), |request| ShellMsg::EvalJs { id: tab, request, script });
    }

    pub(super) fn on_inspector_result(&mut self, query: Query, result: Result<String, String>, cx: &mut Context<Self>) {
        let value = result.and_then(|text| serde_json::from_str::<Value>(&text).map_err(|e| e.to_string()));
        if let Query::Eval = query {
            let line = match value {
                Ok(value) => ConsoleLine { kind: LineKind::Result, text: pretty(&value).into() },
                Err(error) => ConsoleLine { kind: LineKind::ResultError, text: error.into() },
            };
            if let Some(tab) = self.inspector.as_ref().map(|i| i.tab) {
                self.push_console(tab, line);
            }
            cx.notify();
            return;
        }
        let Some(inspector) = self.inspector.as_mut() else { return };
        let Ok(value) = value else {
            if let Err(error) = value {
                log::debug!("inspecteur : {error}");
            }
            return;
        };
        match query {
            Query::Root => {
                if let Some((id, node)) = value.get("root").and_then(parse_node) {
                    inspector.nodes.insert(id, node);
                    inspector.root = Some(id);
                    inspector.expanded.insert(id);
                    set_children(inspector, id, value.get("children"));
                }
            },
            Query::Children(id) => set_children(inspector, id, Some(&value)),
            // Réponse pour un élément qui n'est plus sélectionné : ignorée.
            Query::Details(id) if inspector.selected != Some(id) => {},
            Query::Details(_) => inspector.details = Some(value),
            Query::Reveal => {
                apply_reveal(inspector, &value);
                if let Some(target) = inspector.selected {
                    self.inspector_query(Query::Details(target), format!("__tfi.details({target})"));
                }
            },
            Query::Storage => inspector.storage = Some(value),
            Query::Sources => inspector.sources = Some(value),
            Query::SourceText(title) => {
                let text = value.as_str().unwrap_or_default().to_owned();
                inspector.source_view = Some((title, Rc::new(code_lines(&text))));
            },
            Query::Perf => inspector.perf = Some(value),
            Query::Eval | Query::Ignore => {},
        }
        cx.notify();
    }

    /// Message de console venu de la page.
    pub(super) fn on_console_message(&mut self, tab: TabId, level: &str, message: String, cx: &mut Context<Self>) {
        if let Some(json) = message.strip_prefix(PICK_PREFIX) {
            if let Some(inspector) = self.inspector.as_mut()
                && inspector.tab == tab
                && let Ok(value) = serde_json::from_str::<Value>(json)
            {
                inspector.picking = false;
                inspector.panel = Panel::Elements;
                apply_reveal(inspector, &value);
                if let Some(target) = inspector.selected {
                    self.inspector_query(Query::Details(target), format!("__tfi.details({target})"));
                }
                cx.notify();
            }
            return;
        }
        let kind = match level {
            "error" => LineKind::Error,
            "warn" => LineKind::Warn,
            "info" => LineKind::Info,
            "debug" | "trace" => LineKind::Debug,
            _ => LineKind::Log,
        };
        self.push_console(tab, ConsoleLine { kind, text: message.into() });
        if self.inspector.as_ref().is_some_and(|i| i.tab == tab && i.panel == Panel::Console) {
            cx.notify();
        }
    }

    fn push_console(&mut self, tab: TabId, line: ConsoleLine) {
        let lines = self.console.entry(tab).or_default();
        lines.push(line);
        if lines.len() > CONSOLE_LIMIT {
            lines.drain(..lines.len() - CONSOLE_LIMIT);
        }
    }

    pub(super) fn on_network_request(&mut self, tab: TabId, row: NetRow, main_frame: bool, cx: &mut Context<Self>) {
        if !self.inspector.as_ref().is_some_and(|i| i.tab == tab) {
            return;
        }
        if main_frame {
            // Nouvelle page : la liste repart de zéro, comme dans les autres navigateurs.
            self.network.clear();
            if let Some(inspector) = self.inspector.as_mut() {
                inspector.selected_request = None;
            }
        }
        self.network.push(row);
        if self.network.len() > NETWORK_LIMIT {
            self.network.remove(0);
        }
        if self.inspector.as_ref().is_some_and(|i| i.panel == Panel::Network) {
            cx.notify();
        }
    }

    fn console_eval(&mut self, expression: String, cx: &mut Context<Self>) {
        let expression = expression.trim().to_owned();
        let Some(tab) = self.inspector.as_ref().map(|i| i.tab) else { return };
        if expression.is_empty() {
            return;
        }
        self.push_console(tab, ConsoleLine { kind: LineKind::Input, text: expression.clone().into() });
        self.request(Pending::Inspector(Query::Eval), |request| ShellMsg::EvalJs { id: tab, request, script: expression });
        cx.notify();
    }

    fn select_node(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(inspector) = self.inspector.as_mut() {
            inspector.selected = Some(id);
            inspector.details = None;
        }
        self.inspector_query(Query::Details(id), format!("__tfi.details({id})"));
        cx.notify();
    }

    fn toggle_node(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(inspector) = self.inspector.as_mut() else { return };
        if !inspector.expanded.remove(&id) {
            inspector.expanded.insert(id);
            if inspector.nodes.get(&id).is_some_and(|n| n.children.is_none()) {
                self.inspector_query(Query::Children(id), format!("__tfi.children({id})"));
            }
        }
        cx.notify();
    }

    fn switch_panel(&mut self, panel: Panel, cx: &mut Context<Self>) {
        let Some(inspector) = self.inspector.as_mut() else { return };
        inspector.panel = panel;
        match panel {
            Panel::Storage if inspector.storage.is_none() => self.inspector_query(Query::Storage, "__tfi.storage()".into()),
            Panel::Sources if inspector.sources.is_none() => self.inspector_query(Query::Sources, "__tfi.sources()".into()),
            Panel::Performance if inspector.perf.is_none() => self.inspector_query(Query::Perf, "__tfi.perf()".into()),
            _ => {},
        }
        cx.notify();
    }

    fn open_source(&mut self, kind: &'static str, index: u64, src: String, cx: &mut Context<Self>) {
        let title = if src.is_empty() { format!("{kind} intégré n°{}", index + 1) } else { src.clone() };
        if let Some(inspector) = self.inspector.as_mut() {
            inspector.source_view = Some((title.clone(), Rc::new(vec!["Chargement…".into()])));
        }
        if src.is_empty() {
            self.inspector_query(Query::SourceText(title), format!("__tfi.sourceText({kind:?}, {index})"));
        } else {
            // Fichier externe : téléchargé directement par le shell.
            let job = cx.background_executor().spawn(async move {
                let agent: ureq::Agent = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(20)))
                    .build()
                    .into();
                agent
                    .get(&src)
                    .call()
                    .map_err(|e| e.to_string())
                    .and_then(|mut r| r.body_mut().with_config().limit(4 * 1024 * 1024).read_to_string().map_err(|e| e.to_string()))
            });
            cx.spawn(async move |this, cx| {
                let text = job.await.unwrap_or_else(|error| format!("Téléchargement impossible : {error}"));
                let _ = this.update(cx, |this, cx| {
                    if let Some(inspector) = this.inspector.as_mut()
                        && inspector.source_view.as_ref().is_some_and(|(t, _)| *t == title)
                    {
                        inspector.source_view = Some((title, Rc::new(code_lines(&text))));
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    // --- Dessin --------------------------------------------------------------

    /// Poignée de redimensionnement et panneau, sous la page.
    pub(super) fn render_inspector(&mut self, area_height: Pixels, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let theme = Theme::get(cx);
        let inspector = self.inspector.as_ref()?;
        let fraction = self.settings().inspector_height.clamp(0.15, 0.85);
        let height = (area_height * fraction).max(px(160.));
        let panel = inspector.panel;
        let picking = inspector.picking;

        let mut tabs = div().flex().items_center().gap(sp(2.)).flex_1().min_w_0();
        for (index, (candidate, label, glyph)) in Panel::ALL.iter().copied().enumerate() {
            let active = candidate == panel;
            let fg = if active { theme.primary } else { theme.on_surface_variant };
            let hover = theme.hover(theme.on_surface);
            let count = match candidate {
                Panel::Console => self.console.get(&inspector.tab).map(|l| l.iter().filter(|l| l.kind == LineKind::Error).count()).filter(|n| *n > 0),
                Panel::Network => Some(self.network.len()).filter(|n| *n > 0),
                _ => None,
            };
            tabs = tabs.child(
                div()
                    .id(("inspector-tab", index))
                    .h(sp(32.))
                    .px(sp(10.))
                    .flex()
                    .items_center()
                    .gap(sp(6.))
                    .label_medium()
                    .text_color(fg)
                    .border_b_2()
                    .border_color(if active { theme.primary } else { gpui::transparent_black() })
                    .hover(move |s| s.bg(hover))
                    .on_click(cx.listener(move |this, _, _, cx| this.switch_panel(candidate, cx)))
                    .child(icon(glyph, ic(16.), fg))
                    .child(label)
                    .children(count.map(|n| {
                        let color = if candidate == Panel::Console { theme.error } else { theme.on_surface_variant };
                        div().label_small().text_color(color).child(n.to_string())
                    })),
            );
        }
        let pick_bg = if picking { theme.secondary_container } else { gpui::transparent_black() };
        let header = div()
            .h(sp(36.))
            .px(sp(6.))
            .flex()
            .items_center()
            .gap(sp(4.))
            .border_b_1()
            .border_color(theme.outline_variant)
            .child(
                icon_button("inspector-pick", Icon::ArrowSelectorTool, &theme)
                    .size(sp(30.))
                    .bg(pick_bg)
                    .tooltip(crate::ui::tooltip("Choisir un élément dans la page"))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(inspector) = this.inspector.as_mut() {
                            inspector.picking = true;
                            inspector.panel = Panel::Elements;
                        }
                        this.send_page_js("__tfi.pick()");
                        this.focus_page_after_pick();
                        cx.notify();
                    })),
            )
            .child(div().w(px(1.)).h(sp(20.)).bg(theme.outline_variant))
            .child(tabs)
            .child(
                icon_button("inspector-close", Icon::Close, &theme)
                    .size(sp(30.))
                    .tooltip(crate::ui::tooltip("Fermer (F12)"))
                    .on_click(cx.listener(|this, _, _, cx| this.close_inspector(cx))),
            );

        let body = match panel {
            Panel::Elements => self.render_elements(cx),
            Panel::Console => self.render_console(cx),
            Panel::Network => self.render_network(cx),
            Panel::Storage => self.render_storage(cx),
            Panel::Sources => self.render_sources(cx),
            Panel::Performance => self.render_performance(cx),
        };

        let handle = div()
            .id("inspector-resize")
            .h(px(6.))
            .w_full()
            .flex_none()
            .cursor_row_resize()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.inspector_drag = true;
                    cx.notify();
                }),
            );
        let _ = window;
        Some(
            div()
                .w_full()
                .flex_none()
                .flex()
                .flex_col()
                .child(handle)
                .child(
                    div()
                        .h(height)
                        .w_full()
                        .flex()
                        .flex_col()
                        .rounded(shape::SMALL)
                        .bg(theme.surface)
                        .overflow_hidden()
                        .child(header)
                        .child(div().flex_1().min_h_0().child(body)),
                ),
        )
    }

    /// Glissement de la poignée : nouvelle hauteur de l'inspecteur.
    pub(super) fn drag_inspector(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.inspector_drag {
            return;
        }
        if !event.dragging() {
            self.inspector_drag = false;
            self.settings.save();
            return;
        }
        let Some(area) = self.content_area.get() else { return };
        let from_bottom = area.bottom() - event.position.y;
        let fraction = (f32::from(from_bottom) / f32::from(area.size.height)).clamp(0.15, 0.85);
        self.settings.settings.inspector_height = fraction;
        cx.notify();
    }

    fn render_elements(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let Some(inspector) = self.inspector.as_ref() else { return div().into_any_element() };
        if inspector.root.is_none() {
            return Self::inspector_empty(&theme, "Chargement de l'arbre de la page…");
        }
        let rows = Rc::new(inspector.rows());
        let nodes = Rc::new(inspector.nodes.clone());
        let expanded = Rc::new(inspector.expanded.clone());
        let selected = inspector.selected;
        let browser = cx.entity().downgrade();
        let count = rows.len();
        let tree = uniform_list("dom-tree", count, move |range, _window, _cx| {
            range
                .filter_map(|index| {
                    let row = rows.get(index)?;
                    let node = nodes.get(&row.id)?;
                    let id = row.id;
                    let is_selected = selected == Some(id);
                    let has_children = node.kind == 1 && node.count > 0;
                    let open = expanded.contains(&id);
                    let toggle = browser.clone();
                    let select = browser.clone();
                    let arrow = div()
                        .id(("dom-arrow", id))
                        .w(px(14.))
                        .flex_none()
                        .text_color(theme.on_surface_variant)
                        .child(if has_children { if open { "▾" } else { "▸" } } else { "" })
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            let _ = toggle.update(cx, |this, cx| this.toggle_node(id, cx));
                        });
                    let mut line = div()
                        .id(("dom-row", id))
                        .h(px(20.))
                        .pl(px(8. + row.depth as f32 * 14.))
                        .flex()
                        .items_center()
                        .code()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .on_click(move |_, _, cx| {
                            let _ = select.update(cx, |this, cx| this.select_node(id, cx));
                        })
                        .child(arrow)
                        .child(node_label(node, &theme));
                    if is_selected {
                        line = line.bg(theme.secondary_container);
                    }
                    Some(line)
                })
                .collect()
        })
        .size_full();

        div()
            .size_full()
            .flex()
            .child(div().flex_1().min_w_0().h_full().py(px(4.)).child(tree))
            .child(
                div()
                    .w(px(360.))
                    .h_full()
                    .border_l_1()
                    .border_color(theme.outline_variant)
                    .child(self.render_node_details(&theme)),
            )
            .into_any_element()
    }

    fn render_node_details(&self, theme: &Theme) -> AnyElement {
        let Some(details) = self.inspector.as_ref().and_then(|i| i.details.clone()) else {
            return Self::inspector_empty(theme, "Choisissez un élément.");
        };
        let mut pane = div().id("dom-details").size_full().overflow_y_scroll().p(px(10.)).flex().flex_col().gap(px(10.));
        if let Some(b) = details.get("box") {
            let num = |k: &str| b.get(k).and_then(Value::as_f64).unwrap_or(0.0).round();
            pane = pane.child(section(theme, "Boîte")).child(
                div()
                    .code()
                    .text_color(theme.on_surface)
                    .child(format!("{} × {} px  à ({}, {})", num("w"), num("h"), num("x"), num("y"))),
            );
        }
        if let Some(attrs) = details.get("attrs").and_then(Value::as_array).filter(|a| !a.is_empty()) {
            pane = pane.child(section(theme, "Attributs"));
            for pair in attrs {
                pane = pane.child(key_value(theme, pair.get(0), pair.get(1)));
            }
        }
        if let Some(styles) = details.get("styles").and_then(Value::as_array) {
            pane = pane.child(section(theme, "Styles calculés"));
            for pair in styles {
                pane = pane.child(key_value(theme, pair.get(0), pair.get(1)));
            }
        }
        if let Some(html) = details.get("html").and_then(Value::as_str) {
            pane = pane.child(section(theme, "HTML")).child(div().code().text_color(theme.on_surface_variant).child(html.to_owned()));
        }
        pane.into_any_element()
    }

    fn render_console(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let Some(inspector) = self.inspector.as_ref() else { return div().into_any_element() };
        let filter = inspector.console_filter;
        let lines: Vec<ConsoleLine> = self
            .console
            .get(&inspector.tab)
            .map(|lines| {
                lines
                    .iter()
                    .filter(|line| match filter {
                        ConsoleFilter::All => true,
                        ConsoleFilter::Errors => matches!(line.kind, LineKind::Error | LineKind::ResultError),
                        ConsoleFilter::Warnings => line.kind == LineKind::Warn,
                        ConsoleFilter::Logs => matches!(line.kind, LineKind::Log | LineKind::Info | LineKind::Debug),
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();
        let mut filters = div().flex().gap(px(6.));
        for (index, (value, label)) in [
            (ConsoleFilter::All, "Tout"),
            (ConsoleFilter::Errors, "Erreurs"),
            (ConsoleFilter::Warnings, "Avertissements"),
            (ConsoleFilter::Logs, "Journal"),
        ]
        .into_iter()
        .enumerate()
        {
            filters = filters.child(chip(("console-filter", index), label, filter == value, &theme).h(px(26.)).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(inspector) = this.inspector.as_mut() {
                        inspector.console_filter = value;
                    }
                    cx.notify();
                },
            )));
        }
        let toolbar = div()
            .h(px(36.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(theme.outline_variant)
            .child(filters)
            .child(div().flex_1())
            .child(text_button("console-clear", "Effacer", theme.primary).h(px(28.)).on_click(cx.listener(|this, _, _, cx| {
                if let Some(tab) = this.inspector.as_ref().map(|i| i.tab) {
                    this.console.remove(&tab);
                }
                cx.notify();
            })));

        let lines = Rc::new(lines);
        let count = lines.len();
        let list = uniform_list("console-lines", count, move |range, _, _| {
            range
                .filter_map(|index| {
                    let line = lines.get(index)?;
                    let (color, bg, prefix) = match line.kind {
                        LineKind::Error | LineKind::ResultError => (theme.error, theme.error_container.opacity(0.35), "✖ "),
                        LineKind::Warn => (theme.tertiary, theme.tertiary.opacity(0.08), "⚠ "),
                        LineKind::Input => (theme.primary, gpui::transparent_black(), "› "),
                        LineKind::Result => (theme.on_surface_variant, gpui::transparent_black(), "← "),
                        LineKind::Debug => (theme.on_surface_variant, gpui::transparent_black(), ""),
                        LineKind::Log | LineKind::Info => (theme.on_surface, gpui::transparent_black(), ""),
                    };
                    let text: String = line.text.chars().take(600).collect::<String>().replace('\n', " ⏎ ");
                    Some(
                        div()
                            .h(px(22.))
                            .px(px(10.))
                            .flex()
                            .items_center()
                            .bg(bg)
                            .border_b_1()
                            .border_color(theme.outline_variant.opacity(0.4))
                            .code()
                            .text_color(color)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .child(format!("{prefix}{text}")),
                    )
                })
                .collect()
        })
        .size_full();
        let input = div()
            .h(px(34.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_t_1()
            .border_color(theme.outline_variant)
            .code()
            .child(div().text_color(theme.primary).child("›"))
            .child(inspector.console_input.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(div().flex_1().min_h_0().child(if count == 0 {
                Self::inspector_empty(&theme, "Aucun message.")
            } else {
                list.into_any_element()
            }))
            .child(input)
            .into_any_element()
    }

    fn render_network(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let Some(inspector) = self.inspector.as_ref() else { return div().into_any_element() };
        let rows = Rc::new(self.network.clone());
        let blocked = rows.iter().filter(|r| r.blocked).count();
        let selected = inspector.selected_request;
        let browser = cx.entity().downgrade();
        let count = rows.len();
        let header = |cells: [&'static str; 4]| {
            div()
                .h(px(26.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .label_small()
                .text_color(theme.on_surface_variant)
                .border_b_1()
                .border_color(theme.outline_variant)
                .child(div().w(px(60.)).child(cells[0]))
                .child(div().w(px(110.)).child(cells[1]))
                .child(div().w(px(220.)).child(cells[2]))
                .child(div().flex_1().child(cells[3]))
        };
        let list_rows = rows.clone();
        let list = uniform_list("network-rows", count, move |range, _, _| {
            range
                .filter_map(|index| {
                    let row = list_rows.get(index)?;
                    let parsed = url::Url::parse(&row.url).ok();
                    let host = parsed.as_ref().and_then(|u| u.host_str()).unwrap_or_default().to_owned();
                    let path = parsed.as_ref().map(|u| u.path().to_owned()).unwrap_or_else(|| row.url.clone());
                    let color = if row.blocked { theme.error } else { theme.on_surface };
                    let pick = browser.clone();
                    let mut line = div()
                        .id(("network-row", index))
                        .h(px(22.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .code()
                        .text_color(color)
                        .whitespace_nowrap()
                        .on_click(move |_, _, cx| {
                            let _ = pick.update(cx, |this, cx| {
                                if let Some(inspector) = this.inspector.as_mut() {
                                    inspector.selected_request = Some(index);
                                }
                                cx.notify();
                            });
                        })
                        .child(div().w(px(60.)).child(row.method.clone()))
                        .child(div().w(px(110.)).overflow_hidden().child(if row.blocked { "bloquée".to_owned() } else { row.kind.clone() }))
                        .child(div().w(px(220.)).overflow_hidden().child(host))
                        .child(div().flex_1().min_w_0().overflow_hidden().child(path));
                    if selected == Some(index) {
                        line = line.bg(theme.secondary_container);
                    }
                    Some(line)
                })
                .collect()
        })
        .size_full();
        let detail = selected.and_then(|i| rows.get(i).cloned()).map(|row| {
            let url = row.url.clone();
            div()
                .p(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .border_t_1()
                .border_color(theme.outline_variant)
                .child(div().flex_1().min_w_0().code().text_color(theme.on_surface).overflow_hidden().child(row.url.clone()))
                .child(text_button("network-copy", "Copier l'adresse", theme.primary).h(px(28.)).on_click(cx.listener(
                    move |this, _, _, cx| this.copy_text(url.clone(), cx),
                )))
        });
        let toolbar = div()
            .h(px(36.))
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(theme.outline_variant)
            .body_small()
            .text_color(theme.on_surface_variant)
            .child(format!("{count} requêtes · {blocked} bloquées"))
            .child(div().flex_1())
            .child(text_button("network-reload", "Recharger la page", theme.primary).h(px(28.)).on_click(cx.listener(|this, _, _, cx| {
                this.network.clear();
                this.reload(cx);
            })))
            .child(text_button("network-clear", "Effacer", theme.primary).h(px(28.)).on_click(cx.listener(|this, _, _, cx| {
                this.network.clear();
                cx.notify();
            })));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(header(["Méthode", "Type", "Domaine", "Chemin"]))
            .child(div().flex_1().min_h_0().child(if count == 0 {
                Self::inspector_empty(&theme, "Aucune requête enregistrée : rechargez la page pour les voir toutes.")
            } else {
                list.into_any_element()
            }))
            .children(detail)
            .into_any_element()
    }

    fn render_storage(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let Some(storage) = self.inspector.as_ref().and_then(|i| i.storage.clone()) else {
            return Self::inspector_empty(&theme, "Lecture du stockage…");
        };
        let mut pane = div().id("storage").size_full().overflow_y_scroll().p(px(10.)).flex().flex_col().gap(px(6.));
        pane = pane.child(
            div().flex().gap(px(8.)).child(text_button("storage-refresh", "Actualiser", theme.primary).h(px(28.)).on_click(cx.listener(
                |this, _, _, cx| {
                    this.inspector_query(Query::Storage, "__tfi.storage()".into());
                    cx.notify();
                },
            ))),
        );
        for (key, title, kind) in [
            ("local", "Stockage local (localStorage)", "local"),
            ("session", "Stockage de session (sessionStorage)", "session"),
            ("cookies", "Cookies accessibles au script", "cookies"),
        ] {
            let entries = storage.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
            pane = pane.child(
                div()
                    .pt(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(section(&theme, title))
                    .child(div().label_small().text_color(theme.on_surface_variant).child(format!("{} entrées", entries.len())))
                    .child(div().flex_1())
                    .children((!entries.is_empty()).then(|| {
                        text_button(("storage-clear", kind.len()), "Tout effacer", theme.error).h(px(26.)).on_click(cx.listener(move |this, _, _, cx| {
                            this.send_page_js(&format!("__tfi.clearStorage({kind:?})"));
                            this.inspector_query(Query::Storage, "__tfi.storage()".into());
                            cx.notify();
                        }))
                    })),
            );
            for pair in &entries {
                pane = pane.child(key_value(&theme, pair.get(0), pair.get(1)));
            }
        }
        pane.into_any_element()
    }

    fn render_sources(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let Some(inspector) = self.inspector.as_ref() else { return div().into_any_element() };
        let Some(sources) = inspector.sources.clone() else {
            return Self::inspector_empty(&theme, "Lecture des sources…");
        };
        let mut list = div().id("sources-list").w(px(300.)).h_full().overflow_y_scroll().border_r_1().border_color(theme.outline_variant).py(px(4.));
        for (key, kind, title) in [("scripts", "script", "Scripts"), ("styles", "style", "Feuilles de style")] {
            list = list.child(div().px(px(10.)).pt(px(8.)).pb(px(2.)).child(section(&theme, title)));
            for entry in sources.get(key).and_then(Value::as_array).cloned().unwrap_or_default() {
                let index = entry.get("i").and_then(as_u64).unwrap_or(0);
                let src = entry.get("src").and_then(Value::as_str).unwrap_or_default().to_owned();
                let size = entry.get("size").and_then(as_u64).unwrap_or(0);
                let label = if src.is_empty() {
                    format!("(intégré) {} caractères", size)
                } else {
                    src.rsplit('/').find(|p| !p.is_empty()).unwrap_or(&src).chars().take(60).collect()
                };
                let hover = theme.hover(theme.on_surface);
                let open_src = src.clone();
                list = list.child(
                    div()
                        .id(SharedString::from(format!("source-{kind}-{index}")))
                        .h(px(24.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .code()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_color(theme.on_surface)
                        .hover(move |s| s.bg(hover))
                        .tooltip(crate::ui::tooltip(if src.is_empty() { "Script intégré à la page".to_owned() } else { src.clone() }))
                        .on_click(cx.listener(move |this, _, _, cx| this.open_source(kind, index, open_src.clone(), cx)))
                        .child(label),
                );
            }
        }
        let viewer = match inspector.source_view.clone() {
            None => Self::inspector_empty(&theme, "Choisissez un fichier."),
            Some((title, lines)) => {
                let count = lines.len();
                let code = uniform_list("source-lines", count, move |range, _, _| {
                    range
                        .filter_map(|index| {
                            let line = lines.get(index)?.clone();
                            Some(
                                div()
                                    .h(px(18.))
                                    .flex()
                                    .code()
                                    .whitespace_nowrap()
                                    .child(div().w(px(56.)).pr(px(10.)).flex().justify_end().text_color(theme.outline).child((index + 1).to_string()))
                                    .child(div().text_color(theme.on_surface).child(line)),
                            )
                        })
                        .collect()
                })
                .size_full();
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(div().h(px(28.)).px(px(10.)).flex().items_center().border_b_1().border_color(theme.outline_variant).truncate().label_medium().child(title))
                    .child(div().flex_1().min_h_0().child(code))
                    .into_any_element()
            },
        };
        div().size_full().flex().child(list).child(div().flex_1().min_w_0().h_full().child(viewer)).into_any_element()
    }

    fn render_performance(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::get(cx);
        let Some(perf) = self.inspector.as_ref().and_then(|i| i.perf.clone()) else {
            return Self::inspector_empty(&theme, "Mesure en cours…");
        };
        let num = |k: &str| perf.get(k).and_then(Value::as_f64).unwrap_or(0.0);
        let card = |label: &'static str, value: String| {
            div()
                .w(px(170.))
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .rounded(shape::SMALL)
                .bg(theme.surface_container_high)
                .child(div().label_medium().text_color(theme.on_surface_variant).child(label))
                .child(div().title_large().text_color(theme.on_surface).child(value))
        };
        let ms = |v: f64| if v > 0.0 { format!("{} ms", v.round()) } else { "—".into() };
        let mut slow = div().flex().flex_col();
        for entry in perf.get("slowest").and_then(Value::as_array).cloned().unwrap_or_default() {
            let name = entry.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
            let duration = entry.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
            let kind = entry.get("type").and_then(Value::as_str).unwrap_or_default().to_owned();
            slow = slow.child(
                div()
                    .h(px(22.))
                    .flex()
                    .gap(px(10.))
                    .code()
                    .whitespace_nowrap()
                    .child(div().w(px(70.)).text_color(theme.primary).child(ms(duration)))
                    .child(div().w(px(80.)).text_color(theme.on_surface_variant).child(kind))
                    .child(div().flex_1().min_w_0().overflow_hidden().text_color(theme.on_surface).child(name)),
            );
        }
        div()
            .id("performance")
            .size_full()
            .overflow_y_scroll()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                div().flex().items_center().gap(px(8.)).child(section(&theme, "Chargement de la page")).child(div().flex_1()).child(
                    text_button("perf-refresh", "Mesurer à nouveau", theme.primary).h(px(28.)).on_click(cx.listener(|this, _, _, cx| {
                        this.inspector_query(Query::Perf, "__tfi.perf()".into());
                        cx.notify();
                    })),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(10.))
                    .child(card("DOMContentLoaded", ms(num("domContentLoaded"))))
                    .child(card("Chargement complet", ms(num("load"))))
                    .child(card("Éléments", format!("{}", num("nodes") as u64)))
                    .child(card("Ressources", format!("{}", num("resources") as u64)))
                    .child(card("Transféré", super::settings_page::human_size(num("transfer") as u64)))
                    .child(card("Scripts / styles", format!("{} / {}", num("scripts") as u64, num("stylesheets") as u64))),
            )
            .child(section(&theme, "Ressources les plus lentes"))
            .child(slow)
            .into_any_element()
    }

    fn inspector_empty(theme: &Theme, text: &'static str) -> AnyElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .body_medium()
            .text_color(theme.on_surface_variant)
            .child(text)
            .into_any_element()
    }

    /// Après « Choisir un élément » : le clavier et la souris vont à la page.
    fn focus_page_after_pick(&mut self) {
        self.send(ShellMsg::FocusContent);
    }
}

fn set_children(inspector: &mut Inspector, parent: u64, children: Option<&Value>) {
    let mut ids = Vec::new();
    for child in children.and_then(Value::as_array).cloned().unwrap_or_default() {
        if let Some((id, node)) = parse_node(&child) {
            let existing = inspector.nodes.get(&id).and_then(|n| n.children.clone());
            inspector.nodes.insert(id, Node { children: existing, ..node });
            ids.push(id);
        }
    }
    if let Some(node) = inspector.nodes.get_mut(&parent) {
        node.children = Some(ids);
    }
}

/// Déplie l'arbre jusqu'à l'élément désigné et le sélectionne.
fn apply_reveal(inspector: &mut Inspector, value: &Value) {
    if let Some((id, node)) = value.get("root").and_then(parse_node) {
        inspector.nodes.entry(id).or_insert(node);
        inspector.root = Some(id);
    }
    for level in value.get("levels").and_then(Value::as_array).cloned().unwrap_or_default() {
        if let Some(id) = level.get("id").and_then(as_u64) {
            set_children(inspector, id, level.get("children"));
            inspector.expanded.insert(id);
        }
    }
    if let Some(target) = value.get("target").and_then(as_u64) {
        inspector.selected = Some(target);
        inspector.details = None;
    }
}

fn pretty(value: &Value) -> String {
    match value {
        Value::String(s) => format!("{s:?}"),
        other => serde_json::to_string(other).unwrap_or_default(),
    }
}

fn section(theme: &Theme, title: &'static str) -> Div {
    div().label_medium().text_color(theme.primary).child(title)
}

fn key_value(theme: &Theme, key: Option<&Value>, value: Option<&Value>) -> Div {
    let text = |v: Option<&Value>| v.and_then(Value::as_str).unwrap_or_default().to_owned();
    div()
        .flex()
        .gap(px(8.))
        .code()
        .child(div().w(px(150.)).flex_none().overflow_hidden().text_color(theme.tertiary).child(text(key)))
        .child(div().flex_1().min_w_0().text_color(theme.on_surface).child(text(value)))
}

/// Ouverture d'une balise, colorée : `<div id="x" class="y">`.
fn node_label(node: &Node, theme: &Theme) -> AnyElement {
    match node.kind {
        1 => {
            let mut parts = div().flex().whitespace_nowrap().child(div().text_color(theme.primary).child(format!("<{}", node.tag)));
            for (name, value) in node.attrs.iter().take(6) {
                let value: String = value.chars().take(60).collect();
                parts = parts
                    .child(div().text_color(theme.tertiary).child(format!(" {name}")))
                    .child(div().text_color(theme.on_surface_variant).child(format!("=\"{value}\"")));
            }
            parts = parts.child(div().text_color(theme.primary).child(">"));
            if node.count > 0 && node.children.is_none() {
                parts = parts.child(div().text_color(theme.outline).child("…"));
            }
            parts.into_any_element()
        },
        8 => div().text_color(theme.outline).child(format!("<!-- {} -->", node.text.chars().take(80).collect::<String>())).into_any_element(),
        _ => div().text_color(theme.on_surface).child(format!("\"{}\"", node.text.chars().take(120).collect::<String>())).into_any_element(),
    }
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn long_lines_are_split_and_tabs_expanded() {
        let lines = code_lines(&format!("a\tb\n{}", "x".repeat(500)));
        assert_eq!(lines[0].as_ref(), "a    b");
        assert_eq!(lines.len(), 1 + 3);
        assert!(code_lines("").len() == 1);
    }

    #[test]
    fn nodes_parse_from_page_values() {
        let (id, node) = parse_node(&json!({ "id": 4.0, "type": 1, "tag": "div", "attrs": [["class", "x"]], "count": 2 })).unwrap();
        assert_eq!((id, node.tag.as_str(), node.count), (4, "div", 2));
        assert_eq!(node.attrs, [("class".to_owned(), "x".to_owned())]);
        assert!(parse_node(&json!({ "type": 3 })).is_none());
    }
}

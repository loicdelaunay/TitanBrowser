//! Instantané de la page : son arbre d'accessibilité, réduit à ce qui compte
//! (mêmes règles que Puppeteer) et écrit comme par Chrome DevTools MCP.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};

use super::element::Node;
use super::page::{Frame, Page, Stop};
use super::screenshot::save;
use crate::ctx::{Ctx, Output, flag, lock};

/// Numéro du prochain instantané, unique entre toutes les pages : un uid d'une
/// autre page n'est jamais pris pour un uid de celle-ci.
static NEXT: AtomicU64 = AtomicU64::new(1);

const TREE_TIMEOUT: Duration = Duration::from_secs(10);

/// Longueur gardée des adresses « data: ».
const DATA_URL: usize = 255;

pub fn take_snapshot(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let file = args.get("filePath").and_then(Value::as_str).map(|path| ctx.file(path)).transpose()?;
    let page = Page::open(ctx, args)?;
    let text = take(&page, flag(args, "verbose") == Some(true)).map_err(|stop| page.explain(stop))?;
    let content = match file {
        Some(path) => format!("Saved snapshot to {}.", save(path, "txt", text.as_bytes())?),
        None => format!("## Latest page snapshot\n{text}"),
    };
    page.reply("").content(content).done()
}

/// Nœud d'un document et place de ce document.
type Key = (String, i64);

/// Arbre d'accessibilité d'un cadre ; le premier nœud est sa racine.
struct Tree {
    nodes: Vec<Ax>,
    loader: String,
    /// Cadre d'un autre site qui pilote ces nœuds (`None` : la page).
    owner: Option<String>,
}

struct Ax {
    role: String,
    name: String,
    ignored: bool,
    backend: Option<i64>,
    properties: BTreeMap<String, Value>,
    children: Vec<usize>,
    /// Document du cadre que porte ce nœud.
    content: Option<Tree>,
}

/// Nœud écrit dans l'instantané.
struct Item {
    uid: String,
    key: Option<Key>,
    owner: Option<String>,
    role: String,
    name: String,
    attributes: BTreeMap<String, Value>,
    children: Vec<Item>,
}

/// Prend l'instantané et retient ses uid pour les outils suivants.
pub fn take(page: &Page, verbose: bool) -> Result<String, Stop> {
    let frames = page.frames()?;
    let main = frames.first().ok_or("la page n'a pas de document")?;
    let tree = load(page, &frames, main)?.ok_or("la page n'a pas d'arbre d'accessibilité")?;
    let mut root = tree.root(verbose);

    let mut state = lock(&page.state.interact);
    let known = std::mem::take(&mut state.uids);
    state.nodes.clear();
    let (snapshot, mut count) = (NEXT.fetch_add(1, Ordering::Relaxed), 0);
    root.each(&mut |item| {
        let Some(key) = item.key.take() else { return };
        // Un élément déjà vu garde son uid.
        item.uid = known.get(&key).cloned().unwrap_or_else(|| {
            count += 1;
            format!("{snapshot}_{}", count - 1)
        });
        state.nodes.insert(item.uid.clone(), Node { frame: item.owner.take(), backend: key.1, role: item.role.clone() });
        state.uids.insert(key, item.uid.clone());
    });
    drop(state);

    let mut text = String::new();
    root.write(0, verbose, &mut text);
    Ok(text)
}

/// Charge l'arbre d'un cadre et ceux des cadres qu'il contient.
fn load(page: &Page, frames: &[Frame], frame: &Frame) -> Result<Option<Tree>, Stop> {
    let session = frame.session.as_deref();
    let reply = page.cdp_for(session, "Accessibility.getFullAXTree", json!({ "frameId": frame.id }), TREE_TIMEOUT)?;
    let list = reply["nodes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let places: HashMap<&str, usize> = list.iter().enumerate().filter_map(|(index, node)| Some((node["nodeId"].as_str()?, index))).collect();
    let mut nodes: Vec<Ax> = list.iter().map(|node| Ax::new(node, &places)).collect();
    for node in &mut nodes {
        let Some(backend) = node.backend.filter(|_| matches!(node.role.as_str(), "Iframe" | "IframePresentational")) else { continue };
        // Un cadre peut disparaître pendant la lecture : il reste alors vide.
        let content = page.cdp(session, "DOM.describeNode", json!({ "backendNodeId": backend })).and_then(|described| {
            let id = described["node"]["frameId"].as_str().unwrap_or_default();
            let inner = frames.iter().find(|frame| frame.id == id);
            inner.map_or(Ok(None), |inner| load(page, frames, inner))
        });
        node.content = match content {
            Ok(content) => content,
            Err(Stop::Failed(_)) => None,
            Err(stop) => return Err(stop),
        };
    }
    let owner = session.and_then(|session| page.frame_of(session)).map(|(frame, _)| frame);
    Ok((!nodes.is_empty()).then(|| Tree { nodes, loader: frame.loader.clone(), owner }))
}

/// Propriétés écrites telles quelles si elles existent.
const PLAIN: &[&str] = &["value", "description", "keyshortcuts", "roledescription", "valuetext", "url", "level", "valuemax", "valuemin"];
/// Propriétés vraies ou fausses.
const BOOLEANS: &[&str] =
    &["disabled", "expanded", "focused", "modal", "multiline", "multiselectable", "readonly", "required", "selected", "busy", "atomic"];
/// Propriétés à trois états.
const TRISTATES: &[&str] = &["checked", "pressed"];
/// Propriétés passées sous silence quand elles valent « false ».
const TOKENS: &[&str] = &["autocomplete", "haspopup", "invalid", "orientation", "live", "relevant", "errormessage", "details"];

/// Une propriété fausse dit quand même que l'état existe.
fn ability(attribute: &str) -> Option<&'static str> {
    Some(match attribute {
        "disabled" => "disableable",
        "expanded" => "expandable",
        "focused" => "focusable",
        "selected" => "selectable",
        _ => return None,
    })
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => value.as_f64() != Some(0.),
        Value::String(value) => !value.is_empty(),
        _ => true,
    }
}

impl Ax {
    fn new(node: &Value, places: &HashMap<&str, usize>) -> Self {
        let text = |field: &str| node[field]["value"].as_str().unwrap_or_default().to_owned();
        let mut properties: BTreeMap<String, Value> = node["properties"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|property| Some((property["name"].as_str()?.to_lowercase(), property["value"]["value"].clone())))
            .collect();
        for field in ["value", "description"] {
            if let Some(value) = node[field].get("value") {
                properties.insert(field.into(), value.clone());
            }
        }
        Self {
            role: node["role"]["value"].as_str().unwrap_or("Unknown").to_owned(),
            name: text("name"),
            ignored: node["ignored"] == true,
            backend: node["backendDOMNodeId"].as_i64(),
            properties,
            children: node["childIds"].as_array().into_iter().flatten().filter_map(|id| places.get(id.as_str()?).copied()).collect(),
            content: None,
        }
    }

    fn is(&self, property: &str) -> bool {
        self.properties.get(property).is_some_and(truthy)
    }

    fn rich_text(&self) -> bool {
        self.properties.get("editable").is_some_and(|value| value == "richtext")
    }

    fn control(&self) -> bool {
        matches!(
            self.role.as_str(),
            "button"
                | "checkbox"
                | "ColorWell"
                | "combobox"
                | "DisclosureTriangle"
                | "listbox"
                | "menu"
                | "menubar"
                | "menuitem"
                | "menuitemcheckbox"
                | "menuitemradio"
                | "radio"
                | "scrollbar"
                | "searchbox"
                | "slider"
                | "spinbutton"
                | "switch"
                | "tab"
                | "textbox"
                | "tree"
                | "treeitem"
        )
    }

    fn landmark(&self) -> bool {
        matches!(self.role.as_str(), "banner" | "complementary" | "contentinfo" | "form" | "main" | "navigation" | "region" | "search")
    }

    fn attributes(&self) -> BTreeMap<String, Value> {
        let mut attributes = BTreeMap::new();
        for (name, value) in &self.properties {
            let value = match name.as_str() {
                // La racine a toujours le focus : inutile de le dire.
                "focused" if self.role == "RootWebArea" => continue,
                known if PLAIN.contains(&known) => value.clone(),
                known if BOOLEANS.contains(&known) => json!(truthy(value)),
                known if TRISTATES.contains(&known) => match value.as_str() {
                    Some("mixed") => json!("mixed"),
                    state => json!(state == Some("true")),
                },
                known if TOKENS.contains(&known) && truthy(value) && value != "false" => value.clone(),
                _ => continue,
            };
            attributes.insert(name.clone(), value);
        }
        // Le nom d'une option est aussi sa valeur.
        if self.role == "option" {
            attributes.remove("value");
        }
        attributes
    }
}

impl Tree {
    /// Nœuds à écrire, à partir de la racine.
    fn root(self, verbose: bool) -> Item {
        let kept = (!verbose).then(|| {
            let mut kept = vec![false; self.nodes.len()];
            self.keep(0, false, &mut kept);
            kept
        });
        let mut nodes: Vec<Option<Ax>> = Vec::new();
        let (loader, owner) = (self.loader, self.owner);
        nodes.extend(self.nodes.into_iter().map(Some));
        let mut writer = Writer { nodes, kept, loader, owner, verbose };
        let mut items = writer.items(0);
        if items.len() == 1 {
            return items.remove(0);
        }
        // Racine sans intérêt : elle porte quand même ses enfants.
        Item {
            uid: String::new(),
            key: None,
            owner: None,
            role: "RootWebArea".into(),
            name: String::new(),
            attributes: BTreeMap::new(),
            children: items,
        }
    }

    /// Marque les nœuds intéressants : commandes, repères, textes…
    fn keep(&self, index: usize, in_control: bool, kept: &mut [bool]) {
        let node = &self.nodes[index];
        let leaf = self.leaf(index);
        let hidden = node.role == "Ignored" || node.ignored || node.is("hidden");
        let live = node.properties.get("live").is_some_and(|value| truthy(value) && value != "off");
        let marked = ["focusable", "busy", "modal", "roledescription"].iter().any(|property| node.is(property))
            || node.properties.contains_key("errormessage")
            || node.properties.contains_key("details");
        let interesting = !hidden
            && (node.landmark()
                || marked
                || live
                || node.rich_text()
                || node.control()
                || !in_control && leaf && (!node.name.is_empty() || node.is("description")));
        kept[index] = interesting || node.content.is_some();
        if !leaf {
            for &child in &node.children {
                self.keep(child, in_control || node.control(), kept);
            }
        }
    }

    /// Nœud dont le contenu n'apprend rien de plus.
    fn leaf(&self, index: usize) -> bool {
        let node = &self.nodes[index];
        let plain_text = !node.rich_text() && (node.properties.contains_key("editable") || matches!(node.role.as_str(), "textbox" | "searchbox"));
        if node.children.is_empty() || plain_text || matches!(node.role.as_str(), "LineBreak" | "text" | "InlineTextBox" | "StaticText") {
            return true;
        }
        match node.role.as_str() {
            "doc-cover" | "graphics-symbol" | "img" | "image" | "Meter" | "scrollbar" | "slider" | "separator" | "progressbar" => true,
            "heading" => !node.name.is_empty() && !self.holds_focusable(index),
            _ => false,
        }
    }

    fn holds_focusable(&self, index: usize) -> bool {
        self.nodes[index].children.iter().any(|&child| self.nodes[child].is("focusable") || self.holds_focusable(child))
    }
}

struct Writer {
    nodes: Vec<Option<Ax>>,
    kept: Option<Vec<bool>>,
    loader: String,
    owner: Option<String>,
    verbose: bool,
}

impl Writer {
    /// Le nœud avec ses descendants, ou ses seuls descendants s'il est omis.
    fn items(&mut self, index: usize) -> Vec<Item> {
        let Some(node) = self.nodes[index].take() else { return Vec::new() };
        let mut children: Vec<Item> = node.children.iter().flat_map(|&child| self.items(child)).collect();
        if self.kept.as_ref().is_some_and(|kept| !kept[index]) {
            return children;
        }
        let attributes = node.attributes();
        if let Some(content) = node.content {
            children.push(content.root(self.verbose));
        }
        // Une ligne de texte répète son parent, et aucun outil ne peut la viser.
        children.retain(|child| child.role != "InlineTextBox");
        vec![Item {
            uid: String::new(),
            key: node.backend.map(|backend| (self.loader.clone(), backend)),
            owner: self.owner.clone(),
            role: node.role,
            name: node.name,
            attributes,
            children,
        }]
    }
}

impl Item {
    fn each(&mut self, action: &mut impl FnMut(&mut Item)) {
        action(self);
        self.children.iter_mut().for_each(|child| child.each(action));
    }

    fn write(&self, depth: usize, verbose: bool, text: &mut String) {
        let mut line: Vec<String> = Vec::new();
        if !self.uid.is_empty() {
            line.push(format!("uid={}", self.uid));
        }
        match self.role.as_str() {
            "StaticText" => {},
            "none" => line.push("ignored".into()),
            role => line.push(role.into()),
        }
        if !self.name.is_empty() {
            line.push(format!("\"{}\"", self.name));
        }
        for (name, value) in &self.attributes {
            if let Some(able) = ability(name)
                && value.is_boolean()
                && (self.role != "option" || able != "selectable")
            {
                line.push(able.into());
            }
            match value {
                Value::Bool(true) => line.push(name.clone()),
                Value::String(value) if name == "url" && value.starts_with("data:") && value.len() > DATA_URL => {
                    line.push(format!("{name}=\"{}... <truncated>\"", value.chars().take(DATA_URL).collect::<String>()));
                },
                Value::String(value) => line.push(format!("{name}=\"{value}\"")),
                Value::Number(value) => line.push(format!("{name}=\"{value}\"")),
                _ => {},
            }
        }
        text.push_str(&" ".repeat(depth * 2));
        text.push_str(&line.join(" "));
        text.push('\n');
        if verbose || !self.repeats_its_name() {
            self.children.iter().for_each(|child| child.write(depth + 1, verbose, text));
        }
    }

    /// Les enfants ne sont-ils que le texte déjà donné par le nom ?
    fn repeats_its_name(&self) -> bool {
        if self.name.is_empty() || self.children.is_empty() {
            return false;
        }
        let texts = self.children.iter().all(|child| child.role == "StaticText" && child.children.is_empty());
        let letters = |text: &str| text.chars().filter(|letter| !letter.is_whitespace()).collect::<String>();
        texts && letters(&self.children.iter().map(|child| child.name.as_str()).collect::<String>()) == letters(&self.name)
    }
}

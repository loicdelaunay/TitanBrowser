//! Styles d'un élément : valeurs calculées, puis règles CSS de la plus forte à
//! la plus faible, ce que l'élément hérite et ses pseudo-éléments.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

use super::css_names::{is_inherited, longhands};
use super::{nodes, paginate, target, texts};
use crate::ctx::{CDP_TIMEOUT, Ctx, Output, PageId, lock, text};
use crate::tools::{Tool, page_id};

const MAX_SHEETS: usize = 3000;
const PAGE_SIZE: usize = 10;
const OBJECTS: &str = "titanfox-mcp-css";

/// Origine des feuilles de styles, annoncées par le moteur : fichier et
/// première ligne.
#[derive(Default)]
pub struct Sheets(HashMap<String, Sheet>);

#[derive(Clone)]
struct Sheet {
    url: String,
    line: i64,
    constructed: bool,
}

impl Sheets {
    pub fn add(&mut self, header: &Value) {
        if self.0.len() >= MAX_SHEETS {
            self.0.clear();
        }
        let Some(id) = header["styleSheetId"].as_str() else { return };
        let sheet = Sheet {
            url: header["sourceURL"].as_str().unwrap_or_default().chars().take(2000).collect(),
            line: header["startLine"].as_f64().unwrap_or(0.) as i64,
            constructed: header["isConstructed"] == true,
        };
        self.0.insert(id.to_owned(), sheet);
    }

    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Origine d'une règle, comme `style.css:12`.
    fn source(&self, rule: &Value) -> String {
        match rule["origin"].as_str() {
            Some("user-agent") => return "user agent stylesheet".into(),
            Some("injected") => return "injected stylesheet".into(),
            Some("inspector") => return "via inspector".into(),
            _ => {},
        }
        let sheet = rule["styleSheetId"].as_str().or(rule["style"]["styleSheetId"].as_str()).and_then(|id| self.0.get(id));
        let start = rule["selectorList"]["selectors"][0]["range"]["startLine"].as_i64().or(rule["style"]["range"]["startLine"].as_i64());
        let line = start.map(|line| format!(":{}", line + sheet.map_or(0, |sheet| sheet.line) + 1)).unwrap_or_default();
        match sheet {
            Some(sheet) if sheet.url.is_empty() && sheet.constructed => "constructed stylesheet".into(),
            Some(sheet) if !sheet.url.is_empty() => format!("{}{line}", file_name(&sheet.url)),
            _ => format!("<style>{line}"),
        }
    }
}

fn file_name(url: &str) -> &str {
    for scheme in ["data", "blob"] {
        if url.starts_with(&format!("{scheme}:")) {
            return if scheme == "data" { "data-uri" } else { "blob" };
        }
    }
    let path = url.split(['?', '#']).next().unwrap_or_default();
    let path = path.split_once("://").map_or(path, |(_, rest)| rest.split_once('/').map_or("", |(_, path)| path));
    path.rsplit('/').next().filter(|name| !name.is_empty()).unwrap_or("index")
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Status {
    Active,
    Overloaded,
    Invalid,
    Disabled,
}

/// Déclaration telle qu'écrite dans la règle.
struct Declaration {
    name: String,
    value: String,
    important: bool,
    status: Status,
    longhands: Vec<String>,
}

/// Déclarations d'un bloc (`CSS.CSSStyle`) : celles de la source ou, si le
/// moteur n'en connaît pas le texte, ses propriétés regroupées en raccourcis.
fn declarations(style: &Value) -> Vec<Declaration> {
    let properties = style["cssProperties"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mut found: Vec<&Value> = Vec::new();
    if style["range"].is_object() {
        found.extend(properties.iter().filter(|property| property["range"].is_object()));
    } else {
        let shorthands = style["shorthandEntries"].as_array().map(Vec::as_slice).unwrap_or_default();
        let covered: HashSet<String> = shorthands.iter().filter_map(|entry| entry["name"].as_str()).flat_map(longhands).collect();
        found.extend(shorthands);
        found.extend(properties.iter().filter(|property| !covered.contains(property["name"].as_str().unwrap_or_default())));
    }
    found
        .into_iter()
        .map(|property| {
            let name = property["name"].as_str().unwrap_or_default().to_owned();
            let value = property["value"].as_str().unwrap_or_default().trim();
            let (value, marked) = match value.to_ascii_lowercase().rfind("important") {
                Some(at) if at + 9 == value.len() && value[..at].trim_end().ends_with('!') => (value[..at].trim_end().trim_end_matches('!').trim_end(), true),
                _ => (value, false),
            };
            let mut covers: Vec<String> = property["longhandProperties"]
                .as_array()
                .map(|list| list.iter().filter_map(|item| item["name"].as_str().map(str::to_owned)).collect())
                .unwrap_or_default();
            if covers.is_empty() {
                covers = longhands(&name);
            }
            if covers.is_empty() {
                covers.push(name.clone());
            }
            let status = if property["parsedOk"] == false {
                Status::Invalid
            } else if property["disabled"] == true {
                Status::Disabled
            } else {
                Status::Active
            };
            Declaration { value: value.to_owned(), important: marked || property["important"] == true, status, longhands: covers, name }
        })
        .collect()
}

/// Bloc de la cascade. `level` : 0 pour l'élément, puis 1 pour son parent…
struct Block<'a> {
    level: usize,
    header: String,
    rule: Option<&'a Value>,
    /// Transition en cours : l'emporte même sur `!important`.
    transition: bool,
    declarations: Vec<Declaration>,
}

impl Block<'_> {
    fn style(level: usize, header: impl Into<String>, style: &Value) -> Self {
        Self { level, header: header.into(), rule: None, transition: false, declarations: declarations(style) }
    }

    fn is_builtin(&self) -> bool {
        self.rule.is_some_and(|rule| matches!(rule["origin"].as_str(), Some("user-agent" | "injected")))
    }
}

/// Règles d'une liste de `CSS.RuleMatch`, de la plus forte à la plus faible.
/// Celles du navigateur sont abrégées : leurs sélecteurs visent des dizaines
/// d'éléments, seuls ceux qui comptent ici restent, et les voisines se fondent.
fn rules(level: usize, matches: &Value) -> Vec<Block<'_>> {
    let mut blocks: Vec<Block> = Vec::new();
    for item in matches.as_array().into_iter().flatten().rev() {
        let rule = &item["rule"];
        let selectors: Vec<&str> =
            rule["selectorList"]["selectors"].as_array().into_iter().flatten().filter_map(|selector| selector["text"].as_str()).collect();
        let mut block = Block { rule: Some(rule), ..Block::style(level, selectors.join(", "), &rule["style"]) };
        if block.is_builtin() {
            let indexes = item["matchingSelectors"].as_array().map(Vec::as_slice).unwrap_or_default();
            let kept: Vec<&str> = indexes.iter().filter_map(|index| selectors.get(index.as_u64()? as usize).copied()).collect();
            if !kept.is_empty() {
                block.header = kept.join(", ");
            }
            if let Some(stronger) = blocks.last_mut().filter(|last| last.is_builtin() && last.header == block.header) {
                stronger.declarations.splice(0..0, block.declarations);
                continue;
            }
        }
        blocks.push(block);
    }
    blocks
}

/// Marque les déclarations battues par une plus forte. `blocks` va de la plus
/// forte à la plus faible ; dans un bloc, la dernière l'emporte.
fn cascade(blocks: &mut [Block]) {
    let mut taken: HashSet<String> = HashSet::new();
    let levels: Vec<usize> = blocks.iter().map(|block| block.level).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    for level in levels {
        // Passes : transitions, puis `!important`, puis le reste.
        for pass in 0..3 {
            for block in blocks.iter_mut().filter(|block| block.level == level) {
                let transition = block.transition;
                for declaration in block.declarations.iter_mut().rev() {
                    let turn = if transition { 0 } else if declaration.important { 1 } else { 2 };
                    if turn != pass || declaration.status != Status::Active {
                        continue;
                    }
                    if declaration.longhands.iter().all(|name| taken.contains(name)) {
                        declaration.status = Status::Overloaded;
                    }
                    taken.extend(declaration.longhands.iter().cloned());
                }
            }
        }
    }
}

/// Remplace les `var(--x)` d'une valeur. `None` si l'un d'eux est inconnu.
fn substitute(value: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let Some(start) = value.find("var(") else { return Some(value.to_owned()) };
    let inside = &value[start + 4..];
    let mut depth = 1;
    let end = inside.char_indices().find_map(|(at, c)| {
        depth += match c {
            '(' => 1,
            ')' => -1,
            _ => 0,
        };
        (depth == 0).then_some(at)
    })?;
    let (name, fallback) = match inside[..end].split_once(',') {
        Some((name, fallback)) => (name.trim(), Some(fallback.trim())),
        None => (inside[..end].trim(), None),
    };
    let found = match lookup(name) {
        Some(found) => found,
        None => substitute(fallback?, lookup)?,
    };
    Some(format!("{}{found}{}", &value[..start], substitute(&inside[end + 1..], lookup)?))
}

fn property_line(declaration: &Declaration, resolved: Option<String>) -> String {
    let status = match declaration.status {
        Status::Active => "",
        Status::Overloaded => "[overloaded] ",
        Status::Invalid => "[invalid] ",
        Status::Disabled => "[disabled] ",
    };
    let important = if declaration.important { " !important" } else { "" };
    let resolved = resolved.map(|value| format!(" /* {} */", value.replace("*/", "*\\/"))).unwrap_or_default();
    format!("{status}{}: {}{important};{resolved}", declaration.name, declaration.value)
}

/// Écrit des blocs imbriqués, décalés de deux espaces par niveau.
struct Writer {
    text: String,
    indent: usize,
}

impl Writer {
    fn new() -> Self {
        Self { text: String::new(), indent: 1 }
    }

    fn line(&mut self, line: &str) {
        self.text.push('\n');
        self.text.push_str(&"  ".repeat(self.indent));
        self.text.push_str(line);
    }

    fn open(&mut self, header: &str) {
        self.line(&format!("{header} {{"));
        self.indent += 1;
    }

    fn close(&mut self) {
        self.indent -= 1;
        self.line("}");
    }
}

/// Élément tel que `h1#titre` ou `.carte.grande`.
fn selector(node: &Value) -> String {
    let name = node["localName"].as_str().filter(|name| !name.is_empty()).or(node["nodeName"].as_str()).unwrap_or_default().to_lowercase();
    let attributes = node["attributes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let attribute = |wanted: &str| {
        attributes.chunks(2).find(|pair| pair[0] == wanted).and_then(|pair| pair.get(1)?.as_str()).map(str::trim).filter(|value| !value.is_empty())
    };
    match (attribute("id"), attribute("class"), attribute("type")) {
        (Some(id), ..) => format!("{name}#{id}"),
        (None, Some(classes), _) => {
            let classes = classes.split_whitespace().collect::<Vec<_>>().join(".");
            if name == "div" { format!(".{classes}") } else { format!("{name}.{classes}") }
        },
        (None, None, Some(kind)) if name == "input" => format!("input[type=\"{kind}\"]"),
        _ => name,
    }
}

/// Élément nommé dans la réponse, avec son uid s'il est connu.
struct Named {
    selector: String,
    uid: Option<String>,
}

/// L'élément examiné et sa page.
struct Node<'a> {
    ctx: &'a Ctx<'a>,
    page: PageId,
    session: Option<String>,
    id: Value,
}

impl Node<'_> {
    fn call(&self, method: &str, params: Value) -> Result<Value, String> {
        self.ctx.cdp_in(self.page, self.session.as_deref(), method, params, CDP_TIMEOUT)
    }

    fn named(&self, node: &Value) -> Named {
        let uid = node["backendNodeId"].as_u64().and_then(|id| nodes::uid_of(self.ctx, self.page, id, self.session.as_deref()));
        Named { selector: selector(node), uid }
    }

    /// Parents de l'élément, du plus proche à la racine, à travers les arbres
    /// fantômes : ceux dont il hérite.
    fn ancestors(&self, backend: u64) -> Result<Vec<Named>, String> {
        const WALK: &str = "function () {
            const list = []
            const parent = node => node.assignedSlot || node.parentElement || node.getRootNode().host
            for (let node = parent(this); node; node = parent(node)) list.push(node)
            return list
        }";
        let object = self.call("DOM.resolveNode", json!({ "backendNodeId": backend, "objectGroup": OBJECTS }))?;
        let params = json!({ "objectId": object["object"]["objectId"], "functionDeclaration": WALK, "objectGroup": OBJECTS });
        let list = self.call("Runtime.callFunctionOn", params)?;
        let list = self.call("Runtime.getProperties", json!({ "objectId": list["result"]["objectId"], "ownProperties": true }))?;
        let mut found = Vec::new();
        for item in list["result"].as_array().into_iter().flatten() {
            if item["name"].as_str().is_some_and(|name| name.parse::<usize>().is_ok()) {
                let node = self.call("DOM.describeNode", json!({ "objectId": item["value"]["objectId"] }))?;
                found.push(self.named(&node["node"]));
            }
        }
        let _ = self.call("Runtime.releaseObjectGroup", json!({ "objectGroup": OBJECTS }));
        Ok(found)
    }

    /// Conteneur que mesure une requête `@container`.
    fn container(&self, query: &Value) -> Option<Named> {
        let mut params = json!({ "nodeId": self.id });
        for (from, to) in [("name", "containerName"), ("physicalAxes", "physicalAxes"), ("logicalAxes", "logicalAxes"), ("queriesScrollState", "queriesScrollState")] {
            if let Some(value) = query.get(from) {
                params[to] = value.clone();
            }
        }
        let container = self.call("DOM.getContainerForNode", params).ok()?;
        let node = self.call("DOM.describeNode", json!({ "nodeId": container.get("nodeId")? })).ok()?;
        Some(self.named(&node["node"]))
    }

    /// Règles qui entourent celle-ci (`@media`, `@layer`, imbrication…), de
    /// l'extérieur vers l'intérieur : commentaire et en-tête.
    fn wrappers(&self, rule: &Value) -> Vec<(Option<String>, String)> {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        let mut next = |list: &'static str| {
            let index = seen.entry(list).or_default();
            *index += 1;
            &rule[list][*index - 1]
        };
        let mut found = Vec::new();
        for kind in rule["ruleTypes"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            let mut simple = |name: &str, list: &'static str| {
                let query = next(list)["text"].as_str().unwrap_or_default().trim();
                if query.is_empty() { format!("@{name}") } else { format!("@{name} {query}") }
            };
            found.push(match kind {
                "MediaRule" => (None, simple("media", "media")),
                "SupportsRule" => (None, simple("supports", "supports")),
                "LayerRule" => (None, simple("layer", "layers")),
                "ScopeRule" => (None, simple("scope", "scopes")),
                "NavigationRule" => (None, simple("navigation", "navigations")),
                "StartingStyleRule" => (None, "@starting-style".into()),
                "ContainerRule" => {
                    let query = next("containerQueries");
                    let text = query["text"].as_str().unwrap_or_default();
                    let name = query["name"].as_str().filter(|name| !text.starts_with(*name)).map(|name| format!("{name} ")).unwrap_or_default();
                    let comment = self.container(query).map(|found| format!("/* container: {}{} */", found.selector, uid_note(&found, " ")));
                    (comment, format!("@container {name}{text}"))
                },
                "StyleRule" => match next("nestingSelectors").as_str() {
                    Some(selector) => (None, selector.to_owned()),
                    None => continue,
                },
                _ => continue,
            });
        }
        found.reverse();
        found
    }
}

fn uid_note(node: &Named, before: &str) -> String {
    node.uid.as_ref().map(|uid| format!("{before}(uid: \"{uid}\")")).unwrap_or_default()
}

pub const GET: Tool = Tool {
    name: "get_css_styles",
    description: "Donne les styles d'un élément désigné par son uid (take_snapshot) : d'abord les valeurs calculées (display, width, \
                  height et les propriétés citées par une règle ; computedProperties en ajoute), puis les règles CSS qui le visent, \
                  de la plus forte à la plus faible, avec leur fichier et leur ligne, leurs enveloppes (@media, @layer, @container…), \
                  les styles hérités et les pseudo-éléments. [overloaded] marque une déclaration battue par une autre ; la valeur \
                  des var() suit en commentaire. Résultat paginé, 10 règles par page.",
    read_only: true,
    concurrent: false,
    params: || {
        vec![
            page_id(),
            ("uid*", json!({ "type": "string", "description": "uid de l'élément dans l'instantané de la page." })),
            ("pageSize", json!({ "type": "integer", "minimum": 1, "default": PAGE_SIZE, "description": "Nombre maximal de règles à renvoyer." })),
            ("pageIdx", json!({ "type": "integer", "minimum": 0, "default": 0, "description": "Numéro de la page de résultats, à partir de 0." })),
            (
                "computedProperties",
                json!({
                    "type": "array",
                    "items": { "type": "string" },
                    "description": "Propriétés à ajouter aux valeurs calculées même si aucune règle ne les cite, par exemple \"position\" ou \"z-index\".",
                }),
            ),
        ]
    },
    run: get,
};

fn get(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let uid = text(args, "uid")?;
    let extra = texts(args, "computedProperties")?;
    let page = target(ctx, args)?;
    let (backend, session) = nodes::resolve(ctx, page, uid)?;
    let mut node = Node { ctx, page, session, id: Value::Null };

    node.call("DOM.enable", json!({}))?;
    node.call("CSS.enable", json!({}))?;
    // Le moteur ne numérote les nœuds qu'une fois le document demandé.
    node.call("DOM.getDocument", json!({ "depth": 0 }))?;
    let gone = || format!("l'élément « {uid} » n'est plus dans la page : prendre un nouvel instantané (take_snapshot)");
    let described = node.call("DOM.describeNode", json!({ "backendNodeId": backend })).map_err(|_| gone())?;
    let described = &described["node"];
    if described["nodeType"] != 1 {
        return Err(format!("« {uid} » n'est pas un élément (texte ou document) : choisir celui qui le contient"));
    }
    let pushed = node.call("DOM.pushNodesByBackendIdsToFrontend", json!({ "backendNodeIds": [backend] })).map_err(|_| gone())?;
    node.id = pushed["nodeIds"][0].clone();

    let matched = node.call("CSS.getMatchedStylesForNode", json!({ "nodeId": node.id }))?;
    // Absent des moteurs anciens.
    let animated = node.call("CSS.getAnimatedStylesForNode", json!({ "nodeId": node.id })).unwrap_or(Value::Null);
    let computed = node.call("CSS.getComputedStyleForNode", json!({ "nodeId": node.id }))?;
    let computed: BTreeMap<&str, &str> = computed["computedStyle"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|property| Some((property["name"].as_str()?, property["value"].as_str()?)))
        .collect();
    let ancestors = node.ancestors(backend)?;

    let sections = sections(&node, described, &matched, &animated, &computed, &ancestors, &extra);
    let mut out = Output::default();
    let shown = paginate(&mut out, sections.len(), args, Some(PAGE_SIZE))?;
    out.push(format!("Styles for {} (uid: \"{uid}\"):", selector(described)));
    if sections.is_empty() {
        out.push("\n  (no styles)");
    }
    for section in &sections[shown] {
        out.push(section);
    }
    Ok(out)
}

/// Les parties de la réponse, dans l'ordre : valeurs calculées, règles de
/// l'élément, héritage, pseudo-éléments, puis règles `@` employées.
fn sections(
    node: &Node,
    described: &Value,
    matched: &Value,
    animated: &Value,
    computed: &BTreeMap<&str, &str>,
    ancestors: &[Named],
    extra: &[String],
) -> Vec<String> {
    let sheets = {
        let state = node.ctx.sessions.page(node.page);
        let state = lock(&state.collect);
        Sheets(state.sheets.0.clone())
    };
    // Propriétés personnalisées déclarées non héritables.
    let list = |name: &str| matched[name].as_array().into_iter().flatten();
    let registered = list("cssPropertyRegistrations").filter(|item| item["inherits"] == false).filter_map(|item| item["propertyName"].as_str());
    let declared = list("cssPropertyRules")
        .filter(|rule| declarations(&rule["style"]).iter().any(|declaration| declaration.name == "inherits" && declaration.value == "false"))
        .filter_map(|rule| rule["propertyName"]["text"].as_str());
    let kept: HashSet<&str> = registered.chain(declared).collect();
    let passes_on = |declaration: &Declaration| is_inherited(&declaration.name) && !kept.contains(declaration.name.as_str());

    let mut blocks = main_blocks(described, matched, animated);
    for block in &mut blocks {
        if block.level > 0 {
            block.declarations.retain(passes_on);
        }
    }
    cascade(&mut blocks);

    let mut sections = Vec::new();
    sections.extend(computed_section(&blocks, computed, extra));
    let write = |blocks: &[Block], heading: &dyn Fn(&mut Writer, &Block)| -> Vec<String> {
        blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| !block.declarations.is_empty())
            .map(|(index, block)| {
                // La valeur calculée d'une variable est celle de l'élément : elle ne
                // vaut pas pour un ancêtre si elle est redéfinie plus près.
                let lookup = |name: &str| {
                    let redefined = blocks[..index]
                        .iter()
                        .filter(|other| other.level < block.level)
                        .any(|other| other.declarations.iter().any(|declaration| declaration.name == name));
                    computed.get(name).filter(|_| !redefined).map(|value| (*value).to_owned())
                };
                let mut writer = Writer::new();
                heading(&mut writer, block);
                write_block(&mut writer, node, &sheets, block, &lookup);
                writer.text
            })
            .collect()
    };
    sections.extend(write(&blocks, &|writer, block| {
        if let Some(parent) = block.level.checked_sub(1).and_then(|index| ancestors.get(index)) {
            writer.line(&format!("Inherited from {}{}:", parent.selector, uid_note(parent, " ")));
            writer.indent += 1;
        }
    }));

    for (kind, mut blocks) in pseudo_blocks(matched) {
        for block in &mut blocks {
            if block.level > 0 {
                // Les surlignages s'héritent en entier, sauf leurs variables.
                block.declarations.retain(|declaration| !declaration.name.starts_with("--"));
            }
        }
        cascade(&mut blocks);
        sections.extend(write(&blocks, &|writer, block| {
            let from = block.level.checked_sub(1).and_then(|index| ancestors.get(index)).map(|parent| {
                let uid = parent.uid.as_ref().map(|uid| format!(", uid: \"{uid}\"")).unwrap_or_default();
                format!(" (inherited from {}{uid})", parent.selector)
            });
            writer.line(&format!("/* Pseudo ::{kind} element{} */", from.unwrap_or_default()));
        }));
    }
    sections.extend(at_rules(matched, &sheets));
    sections
}

/// Blocs qui visent l'élément puis ses ancêtres, du plus fort au plus faible.
fn main_blocks<'a>(described: &Value, matched: &'a Value, animated: &Value) -> Vec<Block<'a>> {
    let mut blocks = Vec::new();
    if animated["transitionsStyle"].is_object() {
        blocks.push(Block { transition: true, ..Block::style(0, "transitions style", &animated["transitionsStyle"]) });
    }
    for animation in animated["animationStyles"].as_array().into_iter().flatten() {
        let header = animation["name"].as_str().map_or("animation style".into(), |name| format!("{name} animation"));
        blocks.push(Block::style(0, header, &animation["style"]));
    }
    if matched["inlineStyle"].is_object() {
        blocks.push(Block::style(0, "element.style", &matched["inlineStyle"]));
    }
    // Les attributs de présentation (width, align…) battent les styles du navigateur.
    let mut attributes = matched["attributesStyle"].is_object().then(|| {
        let name = described["localName"].as_str().unwrap_or_default();
        Block::style(0, format!("{name}[attributes style]"), &matched["attributesStyle"])
    });
    for block in rules(0, &matched["matchedCSSRules"]) {
        if block.is_builtin() {
            blocks.extend(attributes.take());
        }
        blocks.push(block);
    }
    blocks.extend(attributes);
    for (index, parent) in matched["inherited"].as_array().into_iter().flatten().enumerate() {
        if parent["inlineStyle"].is_object() {
            blocks.push(Block::style(index + 1, "element.style", &parent["inlineStyle"]));
        }
        blocks.extend(rules(index + 1, &parent["matchedCSSRules"]));
    }
    blocks
}

/// Blocs de chaque pseudo-élément ; les surlignages, qui s'héritent, d'abord.
fn pseudo_blocks(matched: &Value) -> Vec<(String, Vec<Block<'_>>)> {
    let name = |pseudo: &Value| {
        let kind = pseudo["pseudoType"].as_str().unwrap_or_default();
        pseudo["pseudoIdentifier"].as_str().map_or(kind.to_owned(), |identifier| format!("{kind}({identifier})"))
    };
    let own = matched["pseudoElements"].as_array().into_iter().flatten().map(|pseudo| (0, pseudo));
    let inherited = matched["inheritedPseudoElements"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .flat_map(|(index, parent)| parent["pseudoElements"].as_array().into_iter().flatten().map(move |pseudo| (index + 1, pseudo)));
    let mut found: Vec<(String, Vec<Block>)> = Vec::new();
    for (level, pseudo) in own.chain(inherited) {
        let name = name(pseudo);
        let blocks = rules(level, &pseudo["matches"]);
        match found.iter_mut().find(|(known, _)| *known == name) {
            Some((_, list)) => list.extend(blocks),
            None => found.push((name, blocks)),
        }
    }
    found.sort_by_key(|(name, _)| !name.starts_with("highlight("));
    found
}

fn computed_section(blocks: &[Block], computed: &BTreeMap<&str, &str>, extra: &[String]) -> Option<String> {
    let mut wanted: HashSet<String> = ["display", "width", "height"].map(str::to_owned).into();
    for declaration in blocks.iter().flat_map(|block| &block.declarations) {
        // Les variables sont trop nombreuses pour être toutes montrées.
        if !declaration.name.starts_with("--") && matches!(declaration.status, Status::Active | Status::Overloaded) {
            wanted.insert(declaration.name.clone());
            wanted.extend(declaration.longhands.iter().cloned());
        }
    }
    for name in extra.iter().map(|name| name.trim()) {
        let name = if name.starts_with("--") { name.to_owned() } else { name.to_lowercase() };
        wanted.extend(longhands(&name));
        wanted.insert(name);
    }
    let mut found: Vec<(&&str, &&str)> = computed.iter().filter(|(name, _)| wanted.contains(**name)).collect();
    found.sort_by_key(|(name, _)| (name.starts_with("--"), name.starts_with("-webkit"), **name));
    if found.is_empty() {
        return None;
    }
    let mut writer = Writer::new();
    writer.line("Computed styles:");
    writer.indent += 1;
    found.iter().for_each(|(name, value)| writer.line(&format!("{name}: {value};")));
    Some(writer.text)
}

fn write_block(writer: &mut Writer, node: &Node, sheets: &Sheets, block: &Block, lookup: &dyn Fn(&str) -> Option<String>) {
    let wrappers = block.rule.map(|rule| node.wrappers(rule)).unwrap_or_default();
    for (comment, header) in &wrappers {
        if let Some(comment) = comment {
            writer.line(comment);
        }
        writer.open(header);
    }
    match block.rule {
        Some(rule) => writer.open(&format!("{} ({})", block.header, sheets.source(rule))),
        None => writer.open(&block.header),
    }
    for declaration in &block.declarations {
        let resolved = declaration.value.contains("var(").then(|| substitute(&declaration.value, lookup)).flatten();
        writer.line(&property_line(declaration, resolved));
    }
    writer.close();
    wrappers.iter().for_each(|_| writer.close());
}

/// Règles `@` dont dépend l'élément : animations, polices, positions de
/// secours, propriétés déclarées.
fn at_rules(matched: &Value, sheets: &Sheets) -> Vec<String> {
    let list = |name: &str| matched[name].as_array().map(Vec::as_slice).unwrap_or_default().iter();
    let mut found = Vec::new();
    let write = |writer: &mut Writer, header: &str, style: &Value| {
        writer.open(header);
        declarations(style).iter().for_each(|declaration| writer.line(&property_line(declaration, None)));
        writer.close();
    };
    for rule in list("cssKeyframesRules") {
        let steps: Vec<&Value> = rule["keyframes"].as_array().into_iter().flatten().collect();
        let source = steps.first().map(|step| format!(" ({})", sheets.source(step))).unwrap_or_default();
        let mut writer = Writer::new();
        writer.open(&format!("@keyframes {}{source}", rule["animationName"]["text"].as_str().unwrap_or_default()));
        steps.iter().for_each(|step| write(&mut writer, step["keyText"]["text"].as_str().unwrap_or_default(), &step["style"]));
        writer.close();
        found.push(writer.text);
    }
    for rule in list("cssAtRules") {
        let name = rule["name"]["text"].as_str().map(|name| format!(" {name}")).unwrap_or_default();
        let kind = format!("@{}{name}", rule["type"].as_str().unwrap_or_default());
        let mut writer = Writer::new();
        match rule["subsection"].as_str() {
            Some(subsection) => {
                writer.open(&kind);
                write(&mut writer, &format!("@{subsection} ({})", sheets.source(rule)), &rule["style"]);
                writer.close();
            },
            None => write(&mut writer, &format!("{kind} ({})", sheets.source(rule)), &rule["style"]),
        }
        found.push(writer.text);
    }
    for rule in list("cssPositionTryRules") {
        let inactive = if rule["active"] == true { "" } else { "[inactive] " };
        let mut writer = Writer::new();
        let name = rule["name"]["text"].as_str().unwrap_or_default();
        write(&mut writer, &format!("{inactive}@position-try {name} ({})", sheets.source(rule)), &rule["style"]);
        found.push(writer.text);
    }
    for rule in list("cssPropertyRules") {
        let mut writer = Writer::new();
        let name = rule["propertyName"]["text"].as_str().unwrap_or_default();
        write(&mut writer, &format!("@property {name} ({})", sheets.source(rule)), &rule["style"]);
        found.push(writer.text);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(level: usize, declarations: &[(&str, &str)]) -> Block<'static> {
        let list: Vec<Value> = declarations.iter().map(|(name, value)| json!({ "name": name, "value": value, "range": {} })).collect();
        Block::style(level, "x", &json!({ "range": {}, "cssProperties": list }))
    }

    fn statuses(blocks: &[Block]) -> Vec<Status> {
        blocks.iter().flat_map(|block| block.declarations.iter().map(|declaration| declaration.status)).collect()
    }

    #[test]
    fn the_strongest_declaration_wins() {
        use Status::{Active, Overloaded};
        let mut blocks = [
            block(0, &[("margin-top", "1px"), ("color", "red"), ("color", "blue")]),
            block(0, &[("margin", "2px"), ("color", "green !important")]),
            block(1, &[("color", "black !important"), ("cursor", "help")]),
        ];
        cascade(&mut blocks);
        assert_eq!(statuses(&blocks), [Active, Overloaded, Overloaded, Active, Active, Overloaded, Active]);
        assert!(blocks[1].declarations[1].important);
        assert_eq!(blocks[1].declarations[1].value, "green");
    }

    #[test]
    fn variables_are_replaced() {
        let lookup = |name: &str| (name == "--a").then(|| "red".to_owned());
        assert_eq!(substitute("1px solid var(--a)", &lookup).unwrap(), "1px solid red");
        assert_eq!(substitute("f(var(--b, var( --a )), 2)", &lookup).unwrap(), "f(red, 2)");
        assert_eq!(substitute("var(--b)", &lookup), None);
    }

    #[test]
    fn elements_and_files_are_named() {
        let node = |attributes: Value| json!({ "localName": "div", "attributes": attributes });
        assert_eq!(selector(&node(json!(["class", " a  b "]))), ".a.b");
        assert_eq!(selector(&node(json!(["class", "a", "id", "x"]))), "div#x");
        assert_eq!(selector(&json!({ "localName": "input", "attributes": ["type", "text"] })), "input[type=\"text\"]");
        assert_eq!(file_name("http://a/b/c.css?x=/y"), "c.css");
        assert_eq!(file_name("http://a/"), "index");
        assert_eq!(file_name("http://a"), "index");
    }
}

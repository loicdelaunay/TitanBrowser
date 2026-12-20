//! Bloqueur intégré au moteur WebKit (macOS) : les listes de filtres au
//! format Adblock Plus / uBlock Origin deviennent des listes de règles de
//! blocage de contenu (le format des bloqueurs de contenu de Safari), que
//! WebKit compile (`WKContentRuleListStore`) puis applique lui-même à chaque
//! chargement, sans demander l'avis de TitanFox.
//!
//! La lecture des règles est celle du bloqueur intégré de WebView2
//! ([`crate::dnr`]) ; seule la traduction change :
//! - motif d'adresse → expression régulière de `url-filter`, dans le
//!   sous-ensemble de WebKit (`.`, `*`, `+`, `?`, classes `[…]`, groupes,
//!   `^` et `$` aux extrémités, pas d'alternative `|`) ;
//! - `domain=` → `if-domain` ou `unless-domain` (domaine de la page) ;
//! - `third-party` / `first-party` → `load-type` ;
//! - types de ressource → `resource-type` ;
//! - exceptions `@@` → `ignore-previous-rules`, placées après les blocages :
//!   WebKit applique les règles d'une liste dans l'ordre.
//!
//! WebKit ne connaît ni priorités, ni domaines de la requête (`to=`,
//! `denyallow=`), ni méthodes (`method=`) : ces règles sont ignorées, comme
//! les expressions régulières. Les pages entières (`$document`, « Bloquer ce
//! site ») et les fenêtres (`$popup`) restent jugées par TitanFox, comme avec
//! WebView2.
//!
//! Ordre de chaque liste : blocages, exceptions, blocages `$important`,
//! exceptions `$important`, puis pages principales (qu'une règle sans
//! `$document` ne bloque pas, voir [`top_documents_rule`]). Une exception ne
//! vaut que dans sa propre liste : chaque liste reprend donc toutes les
//! exceptions.
//!
//! Les sites autorisés par l'utilisateur n'y figurent pas : le moteur retire
//! les listes des pages de ces sites. Ainsi, autoriser un site ne fait pas
//! recompiler des listes de plusieurs mégaoctets, et chaque liste garde le
//! même identifiant (WebKit la retrouve compilée d'un lancement à l'autre).

use std::collections::HashSet;

use serde::Serialize;
use titanfox_ipc::PrivacyConfig;

use crate::blocker::BUILTIN_FILTERS;
use crate::dnr::{self, Parsed, Skip, Stats};

/// Début de l'identifiant des listes de TitanFox dans le magasin de WebKit
/// (les autres listes du magasin ne sont jamais touchées).
pub const IDENTIFIER_PREFIX: &str = "titanfox-";

/// Règles par liste. WebKit en accepte 150 000 depuis macOS 13, mais
/// seulement 50 000 avant : les listes sont découpées à cette taille.
pub const MAX_RULES_PER_LIST: usize = 50_000;

/// Listes du bloqueur au plus (au-delà, les dernières règles sont écartées).
pub const MAX_LISTS: usize = 8;

/// Début de l'adresse avant le nom d'hôte (`||` des listes) : schéma, `//`
/// facultatif et sous-domaines éventuels.
const HOST_START: &str = "^[^:]+:(//)?([^/]+\\.)?";

/// Séparateur (`^` des listes) au milieu d'un motif : tout sauf lettre,
/// chiffre et `_ - . %`.
const SEPARATOR: &str = "[^a-zA-Z0-9_.%-]";

/// Types de ressource de WebKit, hors fenêtres (`popup`, jugées par TitanFox).
const ALL_TYPES: [&str; 8] = ["document", "image", "style-sheet", "script", "font", "raw", "svg-document", "media"];

/// Règle de blocage de contenu (format JSON de WebKit).
#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
pub struct Rule {
    pub trigger: Trigger,
    pub action: Action,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
pub struct Action {
    #[serde(rename = "type")]
    pub kind: ActionKind,
    /// Sélecteur CSS des éléments à masquer (`css-display-none`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector: Option<String>,
}

impl Action {
    fn of(kind: ActionKind) -> Self {
        Self { kind, selector: None }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ActionKind {
    Block,
    /// Annule les règles précédentes de la même liste (exceptions).
    IgnorePreviousRules,
    /// Masque les éléments désignés par `selector`.
    CssDisplayNone,
}

#[derive(Clone, Debug, Default, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub struct Trigger {
    /// Expression régulière comparée à l'adresse de la ressource.
    pub url_filter: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url_filter_is_case_sensitive: Option<bool>,
    /// Domaines de la page (`*` : sous-domaines compris).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub if_domain: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unless_domain: Vec<String>,
    /// Absent : tous les types.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resource_type: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub load_type: Vec<&'static str>,
}

/// Règles traduites, par rang dans les listes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conversion {
    pub block: Vec<Rule>,
    /// Exceptions (`@@`) et pages sans blocage (`@@…$document`).
    pub allow: Vec<Rule>,
    pub important_block: Vec<Rule>,
    pub important_allow: Vec<Rule>,
    pub stats: Stats,
}

/// Rang d'une règle dans les listes.
#[derive(Clone, Copy)]
enum Section {
    Block,
    Allow,
    ImportantBlock,
    ImportantAllow,
}

/// Convertit les règles intégrées et les listes données (dans l'ordre de
/// préférence : si les règles dépassent la capacité des listes, les
/// dernières sont écartées).
pub fn convert<'a>(lists: impl IntoIterator<Item = &'a str>) -> Conversion {
    let texts: Vec<&str> = std::iter::once(BUILTIN_FILTERS).chain(lists).collect();
    let badfilters: HashSet<String> = texts
        .iter()
        .flat_map(|text| text.lines())
        .filter_map(|line| dnr::badfilter_target(line.trim()))
        .collect();
    let mut conversion = Conversion::default();
    // Les listes se recoupent beaucoup (EasyList, uBlock…) : une règle déjà
    // écrite ne l'est pas deux fois.
    let mut seen: HashSet<Rule> = HashSet::new();
    for line in texts.iter().flat_map(|text| text.lines()) {
        let line = line.trim();
        if !dnr::is_network_filter(line) {
            continue;
        }
        conversion.stats.filters += 1;
        if badfilters.contains(line) || dnr::badfilter_target(line).is_some() {
            conversion.stats.unsupported += 1;
            continue;
        }
        let rules = match dnr::parse(line).and_then(|parsed| translate(&parsed)) {
            Ok(rules) => rules,
            Err(Skip::HostOnly) => {
                conversion.stats.host_only += 1;
                continue;
            },
            Err(Skip::Unsupported) => {
                conversion.stats.unsupported += 1;
                continue;
            },
        };
        conversion.stats.converted += 1;
        for (section, rule) in rules {
            if !seen.insert(rule.clone()) {
                continue;
            }
            match section {
                Section::Block => conversion.block.push(rule),
                Section::Allow => conversion.allow.push(rule),
                Section::ImportantBlock => conversion.important_block.push(rule),
                Section::ImportantAllow => conversion.important_allow.push(rule),
            }
        }
    }
    conversion
}

/// Règles WebKit d'une règle lue (deux pour `@@…$document,script`).
fn translate(parsed: &Parsed) -> Result<Vec<(Section, Rule)>, Skip> {
    let allow_section = if parsed.important { Section::ImportantAllow } else { Section::Allow };
    let mut rules = Vec::new();
    if parsed.allow_document {
        rules.push((allow_section, page_exception(parsed)?));
        if !parsed.has_types {
            return Ok(rules);
        }
    }
    let (section, kind) = match (parsed.allow, parsed.important) {
        (false, false) => (Section::Block, ActionKind::Block),
        (false, true) => (Section::ImportantBlock, ActionKind::Block),
        (true, _) => (allow_section, ActionKind::IgnorePreviousRules),
    };
    rules.push((section, Rule { trigger: trigger(parsed)?, action: Action::of(kind) }));
    Ok(rules)
}

/// `@@||site^$document` : rien n'est bloqué sur les pages du site.
fn page_exception(parsed: &Parsed) -> Result<Rule, Skip> {
    let c = &parsed.condition;
    let plain = c.url_filter.is_none()
        && c.initiator_domains.is_empty()
        && c.excluded_initiator_domains.is_empty()
        && c.request_domains.is_empty()
        && c.excluded_request_domains.is_empty();
    match &parsed.host {
        Some(host) if plain => Ok(Rule {
            trigger: Trigger { url_filter: ".*".into(), if_domain: vec![format!("*{host}")], ..Trigger::default() },
            action: Action::of(ActionKind::IgnorePreviousRules),
        }),
        _ => Err(Skip::Unsupported),
    }
}

fn trigger(parsed: &Parsed) -> Result<Trigger, Skip> {
    let c = &parsed.condition;
    // Ni domaine de la requête, ni méthode dans le format de WebKit.
    if !c.request_domains.is_empty()
        || !c.excluded_request_domains.is_empty()
        || !c.request_methods.is_empty()
        || !c.excluded_request_methods.is_empty()
    {
        return Err(Skip::Unsupported);
    }
    // `if-domain` et `unless-domain` ne vont pas ensemble.
    if !c.initiator_domains.is_empty() && !c.excluded_initiator_domains.is_empty() {
        return Err(Skip::Unsupported);
    }
    let url_filter = match (&parsed.host, &c.url_filter) {
        (Some(host), _) => host_regex(host),
        (None, Some(pattern)) => pattern_regex(pattern).ok_or(Skip::Unsupported)?,
        (None, None) => ".*".to_owned(),
    };
    Ok(Trigger {
        url_filter,
        url_filter_is_case_sensitive: c.is_url_filter_case_sensitive.filter(|sensitive| *sensitive),
        if_domain: c.initiator_domains.iter().map(|domain| format!("*{domain}")).collect(),
        unless_domain: c.excluded_initiator_domains.iter().map(|domain| format!("*{domain}")).collect(),
        resource_type: resource_types(&c.resource_types, &c.excluded_resource_types)?,
        load_type: match c.domain_type {
            Some("thirdParty") => vec!["third-party"],
            Some("firstParty") => vec!["first-party"],
            _ => Vec::new(),
        },
    })
}

/// `||hôte^` : l'hôte ou un de ses sous-domaines, suivi du port ou du chemin
/// (WebKit écrit toujours au moins « / » après l'hôte d'une adresse web).
fn host_regex(host: &str) -> String {
    format!("{HOST_START}{}[:/]", escape(host))
}

/// Motif d'adresse des listes (`||`, `|`, `*`, `^`) → expression de WebKit.
fn pattern_regex(pattern: &str) -> Option<String> {
    let mut rest = pattern;
    let mut out = String::with_capacity(pattern.len() + HOST_START.len() + 8);
    let host_anchor = rest.starts_with("||");
    let start_anchor = !host_anchor && rest.starts_with('|');
    if host_anchor {
        out.push_str(HOST_START);
        rest = &rest[2..];
    } else if start_anchor {
        out.push('^');
        rest = &rest[1..];
    }
    let end_anchor = rest.ends_with('|');
    if end_anchor {
        rest = &rest[..rest.len() - 1];
    }
    // `*` aux extrémités d'un motif non ancré : sans effet.
    if !host_anchor && !start_anchor {
        rest = rest.trim_start_matches('*');
    }
    if !end_anchor {
        rest = rest.trim_end_matches('*');
    }
    // `^` final : séparateur ou fin de l'adresse, ce que WebKit ne sait pas
    // dire sans alternative. Juste après un nom d'hôte, l'adresse continue
    // toujours par « / » ou « : » ; ailleurs il est omis (la règle vise un
    // peu plus large, comme dans le bloqueur de Brave sur iOS).
    let mut trailing = "";
    if let Some(stripped) = rest.strip_suffix('^') {
        rest = stripped;
        if host_anchor && !rest.contains('/') {
            trailing = "[:/]";
        }
    }
    if !rest.is_ascii() || rest.contains('|') {
        return None;
    }
    for c in rest.chars() {
        match c {
            '*' => out.push_str(".*"),
            '^' => out.push_str(SEPARATOR),
            _ => push_escaped(&mut out, c),
        }
    }
    out.push_str(trailing);
    if end_anchor {
        out.push('$');
    }
    if out.is_empty() {
        out.push_str(".*");
    }
    Some(out)
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 4);
    for c in text.chars() {
        push_escaped(&mut out, c);
    }
    out
}

fn push_escaped(out: &mut String, c: char) {
    if matches!(c, '.' | '+' | '?' | '$' | '{' | '}' | '(' | ')' | '[' | ']' | '\\' | '|' | '^' | '*') {
        out.push('\\');
    }
    out.push(c);
}

/// Type de ressource DNR → type WebKit.
fn webkit_type(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "main_frame" | "sub_frame" => "document",
        "stylesheet" => "style-sheet",
        "script" => "script",
        "image" => "image",
        "font" => "font",
        "media" => "media",
        // Requêtes sans type propre (XHR, fetch, WebSocket, balises, objets) :
        // « raw », que toutes les versions de WebKit connaissent.
        "xmlhttprequest" | "websocket" | "webtransport" | "ping" | "csp_report" | "object" | "other" => "raw",
        _ => return None,
    })
}

/// Types visés. Aucun type : tous (pages principales comprises, voir
/// [`top_documents_rule`]). Types exclus : tous les autres ; un type WebKit
/// qui en regroupe plusieurs (`raw`) est retiré dès qu'un d'eux est exclu
/// (la règle bloque moins plutôt que trop).
fn resource_types(included: &[&str], excluded: &[&str]) -> Result<Vec<&'static str>, Skip> {
    let mut types: Vec<&'static str> = if !included.is_empty() {
        included.iter().filter_map(|kind| webkit_type(kind)).collect()
    } else if !excluded.is_empty() {
        let removed: Vec<&str> = excluded
            .iter()
            // Pages principales : déjà épargnées par `top_documents_rule`.
            .filter(|kind| **kind != "main_frame")
            .filter_map(|kind| webkit_type(kind))
            .collect();
        ALL_TYPES
            .iter()
            .copied()
            .filter(|kind| !removed.contains(kind) && !(*kind == "svg-document" && removed.contains(&"document")))
            .collect()
    } else {
        return Ok(Vec::new());
    };
    types.sort_unstable();
    types.dedup();
    if types.is_empty() {
        return Err(Skip::Unsupported);
    }
    Ok(types)
}

/// Une règle sans `$document` ne bloque pas la page principale (comme
/// Chromium et adblock-rust) ; WebKit n'a pas d'exclusion de type, donc les
/// pages du site de la page (toujours le cas de la page principale) sont
/// rétablies après les blocages, comme dans le bloqueur de Brave sur iOS.
pub fn top_documents_rule() -> Rule {
    Rule {
        trigger: Trigger {
            url_filter: ".*".into(),
            resource_type: vec!["document"],
            load_type: vec!["first-party"],
            ..Trigger::default()
        },
        action: Action::of(ActionKind::IgnorePreviousRules),
    }
}

/// Listes du bloqueur, en JSON.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Encoded {
    /// Identifiant (d'après le contenu, pour retrouver une liste déjà
    /// compilée) et JSON de chaque liste.
    lists: Vec<(String, String)>,
    pub stats: Stats,
}

impl Conversion {
    /// Découpe en listes d'au plus [`MAX_RULES_PER_LIST`] règles.
    pub fn encode(mut self) -> Encoded {
        let mut stats = self.stats;
        if self.block.is_empty() && self.important_block.is_empty() {
            return Encoded { lists: Vec::new(), stats };
        }
        // Fin commune à toutes les listes : exceptions, règles importantes,
        // pages principales.
        let fixed = self.important_block.len() + self.important_allow.len() + 1;
        let max_allow = (MAX_RULES_PER_LIST / 2).saturating_sub(fixed);
        if self.allow.len() > max_allow {
            stats.truncated += (self.allow.len() - max_allow) as u32;
            self.allow.truncate(max_allow);
        }
        let tail_rules: Vec<Rule> = self
            .allow
            .into_iter()
            .chain(self.important_block)
            .chain(self.important_allow)
            .chain([top_documents_rule()])
            .collect();
        let tail = join(&tail_rules);
        let chunk = MAX_RULES_PER_LIST - tail_rules.len();
        let mut lists = Vec::new();
        if self.block.is_empty() {
            lists.push(identified(format!("[{tail}]")));
        }
        for (index, rules) in self.block.chunks(chunk).enumerate() {
            if index >= MAX_LISTS {
                stats.truncated += rules.len() as u32;
                continue;
            }
            lists.push(identified(format!("[{},{tail}]", join(rules))));
        }
        Encoded { lists, stats }
    }
}

impl Encoded {
    /// Identifiant et JSON de chaque liste.
    pub fn lists(&self) -> &[(String, String)] {
        &self.lists
    }

    /// Nombre de listes.
    pub fn len(&self) -> usize {
        self.lists.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lists.is_empty()
    }
}

/// Protections qui ne dépendent pas des listes de filtres : scripts tiers
/// bloqués (mode strict) et éléments masqués par l'utilisateur (« Mes
/// filtres », sélecteur d'éléments). Listes à part : les exceptions des
/// listes de filtres ne les annulent pas (comme avec WebView2) ; sur les
/// sites autorisés, le moteur les retire comme les autres. Une liste par
/// protection : un sélecteur que WebKit refuserait ne coûte pas le blocage
/// des scripts tiers. Vide : rien à appliquer.
///
/// Les éléments masqués le sont aussi par le script des pages ; ici, ils
/// disparaissent dès le premier affichage, cadres compris. Les règles que
/// WebKit ne sait pas dire (domaines génériques `exemple.*`, domaines inclus
/// et exclus ensemble) restent au seul script.
pub fn privacy_lists(privacy: &PrivacyConfig) -> Vec<(String, String)> {
    let mut lists = Vec::new();
    if privacy.block_third_party_scripts {
        let scripts = Rule {
            trigger: Trigger {
                url_filter: ".*".into(),
                resource_type: vec!["script"],
                load_type: vec!["third-party"],
                ..Trigger::default()
            },
            action: Action::of(ActionKind::Block),
        };
        lists.push(identified(format!("[{}]", json(&scripts))));
    }
    let hidden: Vec<Rule> = privacy.hidden_elements.iter().filter_map(|rule| hiding_rule(rule)).collect();
    if !hidden.is_empty() {
        lists.push(identified(format!("[{}]", join(&hidden))));
    }
    lists
}

/// `domaines##sélecteur` → `css-display-none`.
fn hiding_rule(rule: &str) -> Option<Rule> {
    let (domains, selector) = rule.split_once("##")?;
    let selector = selector.trim();
    if selector.is_empty() || !selector.is_ascii() {
        return None;
    }
    let (mut included, mut excluded) = (Vec::new(), Vec::new());
    for domain in domains.split(',').map(str::trim).filter(|domain| !domain.is_empty()) {
        match domain.strip_prefix('~') {
            Some(domain) => excluded.push(format!("*{}", dnr::normalize_domain(domain)?)),
            None => included.push(format!("*{}", dnr::normalize_domain(domain)?)),
        }
    }
    if !included.is_empty() && !excluded.is_empty() {
        return None;
    }
    Some(Rule {
        trigger: Trigger { url_filter: ".*".into(), if_domain: included, unless_domain: excluded, ..Trigger::default() },
        action: Action { kind: ActionKind::CssDisplayNone, selector: Some(selector.to_owned()) },
    })
}

fn identified(json: String) -> (String, String) {
    (format!("{IDENTIFIER_PREFIX}{}", dnr::fingerprint([json.as_bytes()])), json)
}

fn json(rule: &Rule) -> String {
    serde_json::to_string(rule).unwrap_or_default()
}

fn join(rules: &[Rule]) -> String {
    let mut out = String::with_capacity(rules.len() * 96);
    for (index, rule) in rules.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(&json(rule));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Règles de `list` seules, sans les règles intégrées.
    fn one(list: &str) -> Conversion {
        let mut conversion = convert([list]);
        let builtin = convert(std::iter::empty::<&str>());
        conversion.block.retain(|rule| !builtin.block.contains(rule));
        conversion.important_block.retain(|rule| !builtin.important_block.contains(rule));
        conversion
    }

    fn value(rule: &Rule) -> serde_json::Value {
        serde_json::to_value(rule).unwrap()
    }

    /// `url-filter` de WebKit, rejoué avec une expression régulière ordinaire
    /// (le sous-ensemble de WebKit en fait partie), insensible à la casse
    /// comme WebKit par défaut.
    fn matches(filter: &str, url: &str) -> bool {
        regex::RegexBuilder::new(filter).case_insensitive(true).build().unwrap().is_match(url)
    }

    #[test]
    fn host_rules_match_the_host_and_its_subdomains_only() {
        let conversion = one("||ads.example^\n");
        let filter = &conversion.block[0].trigger.url_filter;
        assert_eq!(filter, "^[^:]+:(//)?([^/]+\\.)?ads\\.example[:/]");
        assert!(matches(filter, "https://ads.example/pub.js"));
        assert!(matches(filter, "https://cdn.ads.example:8443/x"));
        assert!(matches(filter, "wss://ads.example/socket"));
        assert!(!matches(filter, "https://notads.example/"));
        assert!(!matches(filter, "https://ads.example.org/"));
        assert!(!matches(filter, "https://site.test/?u=ads.example"));
        // Sans type : toutes les ressources (popups comprises).
        assert!(conversion.block[0].trigger.resource_type.is_empty());
    }

    #[test]
    fn url_patterns_become_webkit_expressions() {
        assert_eq!(pattern_regex("/banner/*/ad-").unwrap(), "/banner/.*/ad-");
        assert_eq!(pattern_regex("|https://cdn.example/a.js|").unwrap(), "^https://cdn\\.example/a\\.js$");
        assert_eq!(pattern_regex("||cdn.example/ads^").unwrap(), format!("{HOST_START}cdn\\.example/ads"));
        assert_eq!(pattern_regex("||ads.*.example^").unwrap(), format!("{HOST_START}ads\\..*\\.example[:/]"));
        assert_eq!(pattern_regex("*/pub^ads?id=(1)*").unwrap(), format!("/pub{SEPARATOR}ads\\?id=\\(1\\)"));
        let filter = pattern_regex("||cdn.example/ads^").unwrap();
        assert!(matches(&filter, "https://www.cdn.example/ads/x.png"));
        assert!(!matches(&filter, "https://cdn.example/news"));
        let separator = pattern_regex("/ad^300x250").unwrap();
        assert!(matches(&separator, "https://site.test/ad/300x250.png"));
        assert!(!matches(&separator, "https://site.test/ad_300x250.png"));
    }

    #[test]
    fn options_are_translated() {
        let conversion = one("/banner/*/ad-$script,image,domain=a.fr|b.fr,third-party,match-case\n");
        assert_eq!(
            value(&conversion.block[0]),
            serde_json::json!({
                "trigger": {
                    "url-filter": "/banner/.*/ad-",
                    "url-filter-is-case-sensitive": true,
                    "if-domain": ["*a.fr", "*b.fr"],
                    "resource-type": ["image", "script"],
                    "load-type": ["third-party"]
                },
                "action": { "type": "block" }
            })
        );
        let excluded = one("||pub.example^$domain=~site.fr,xmlhttprequest,subdocument\n");
        let trigger = &excluded.block[0].trigger;
        assert_eq!(trigger.unless_domain, ["*site.fr"]);
        assert_eq!(trigger.resource_type, ["document", "raw"]);
    }

    #[test]
    fn excluded_types_become_the_other_types() {
        let conversion = one("||ads.example/x^$~script,~xmlhttprequest\n");
        assert_eq!(
            conversion.block[0].trigger.resource_type,
            ["document", "font", "image", "media", "style-sheet", "svg-document"]
        );
        // Pages principales exclues (ajouté par la lecture) : sans effet ici.
        let frames = one("||ads.example/y^$~image\n");
        assert!(frames.block[0].trigger.resource_type.contains(&"document"));
        assert!(!frames.block[0].trigger.resource_type.contains(&"image"));
    }

    #[test]
    fn exceptions_and_important_rules_are_ordered() {
        let conversion = one(
            "@@||cdn.example/lib.js$script\n||tracker.example^$important\n@@||site.example^$document\n\
             @@||tracker.example/ok.js$important\n||cdn.example^\n",
        );
        assert_eq!(conversion.allow.len(), 2);
        assert!(conversion.allow.iter().all(|rule| rule.action.kind == ActionKind::IgnorePreviousRules));
        let page = conversion.allow.iter().find(|rule| !rule.trigger.if_domain.is_empty()).unwrap();
        assert_eq!(page.trigger.if_domain, ["*site.example"]);
        assert_eq!(page.trigger.url_filter, ".*");
        assert_eq!(conversion.important_block.len(), 1);
        assert_eq!(conversion.important_allow.len(), 1);
        let encoded = conversion.encode();
        let (_, json) = &encoded.lists()[0];
        let rules: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
        let position = |needle: &str| rules.iter().position(|rule| rule.to_string().contains(needle)).unwrap();
        // Blocages, exceptions, importants, exceptions importantes, pages.
        assert!(position("cdn\\\\.example[:/]") < position("lib\\\\.js"));
        assert!(position("lib\\\\.js") < position("tracker\\\\.example[:/]"));
        assert!(position("tracker\\\\.example[:/]") < position("ok\\\\.js"));
        assert_eq!(rules.last().unwrap(), &value(&top_documents_rule()));
    }

    #[test]
    fn unsupported_and_host_only_rules_are_counted() {
        let list = "! commentaire\nexample.org##.pub\n||bloque.example^$document\n||popunder.example^$popup\n\
                    /^https?:\\/\\/ads\\./$script\n||x.example^$csp=script-src 'none'\n||y.example^$domain=google.*\n\
                    ||z.example^$removeparam=utm_source\n||to.example^$to=a.fr\n/pub$domain=a.fr|~b.a.fr\n\
                    ||m.example^$method=post\n||ok.example^\n";
        let stats = convert([list]).stats;
        let builtin = convert(std::iter::empty::<&str>()).stats;
        assert_eq!(stats.filters - builtin.filters, 10);
        assert_eq!(stats.host_only, 2);
        assert_eq!(stats.unsupported, 7);
        assert_eq!(stats.converted - builtin.converted, 1);
    }

    #[test]
    fn badfilter_and_duplicates() {
        let conversion = one("||gone.example^$third-party\n||gone.example^$third-party,badfilter\n||kept.example^\n||kept.example^\n");
        assert_eq!(conversion.block.len(), 1);
        assert!(conversion.block[0].trigger.url_filter.contains("kept"));
    }

    #[test]
    fn exceptions_are_repeated_in_every_list() {
        let mut list = String::new();
        for index in 0..(MAX_RULES_PER_LIST + 10) {
            list.push_str(&format!("||pub{index}.example^\n"));
        }
        list.push_str("@@||pub1.example/ok^\n");
        let encoded = convert([list.as_str()]).encode();
        let lists = encoded.lists();
        assert_eq!(lists.len(), 2);
        for (identifier, json) in lists {
            assert!(identifier.starts_with(IDENTIFIER_PREFIX));
            let rules: Vec<serde_json::Value> = serde_json::from_str(json).unwrap();
            assert!(rules.len() <= MAX_RULES_PER_LIST);
            assert_eq!(rules.last().unwrap(), &value(&top_documents_rule()));
            // L'exception des listes est reprise dans chaque liste.
            assert!(json.contains("pub1\\\\.example/ok"));
        }
        // Même contenu, mêmes identifiants (liste retrouvée déjà compilée).
        assert_eq!(convert([list.as_str()]).encode().lists(), lists);
        assert_ne!(lists[0].0, lists[1].0);
    }

    #[test]
    fn lists_are_capped() {
        let conversion = Conversion {
            block: (0..(MAX_RULES_PER_LIST * (MAX_LISTS + 1)))
                .map(|index| Rule {
                    trigger: Trigger { url_filter: format!("/p{index}"), ..Trigger::default() },
                    action: Action::of(ActionKind::Block),
                })
                .collect(),
            ..Conversion::default()
        };
        let encoded = conversion.encode();
        assert_eq!(encoded.len(), MAX_LISTS);
        assert!(encoded.stats.truncated as usize > MAX_RULES_PER_LIST);
        assert!(Conversion::default().encode().is_empty());
    }

    #[test]
    fn privacy_lists_follow_the_settings() {
        assert!(privacy_lists(&PrivacyConfig::default()).is_empty());
        let privacy = PrivacyConfig {
            block_third_party_scripts: true,
            hidden_elements: vec![
                "##.banniere".into(),
                "exemple.fr,~news.exemple.fr##.pub".into(),
                "~autre.fr##div[id^=\"ad\"]".into(),
                "exemple.*##.generique".into(),
            ],
            ..PrivacyConfig::default()
        };
        let lists = privacy_lists(&privacy);
        assert_eq!(lists.len(), 2);
        assert!(lists.iter().all(|(identifier, _)| identifier.starts_with(IDENTIFIER_PREFIX)));
        let scripts: Vec<serde_json::Value> = serde_json::from_str(&lists[0].1).unwrap();
        assert_eq!(scripts.len(), 1);
        assert_eq!(scripts[0]["trigger"]["load-type"], serde_json::json!(["third-party"]));
        assert_eq!(scripts[0]["trigger"]["resource-type"], serde_json::json!(["script"]));
        let hidden: Vec<serde_json::Value> = serde_json::from_str(&lists[1].1).unwrap();
        assert_eq!(hidden.len(), 2);
        assert_eq!(hidden[0], serde_json::json!({
            "trigger": { "url-filter": ".*" },
            "action": { "type": "css-display-none", "selector": ".banniere" }
        }));
        assert_eq!(hidden[1]["trigger"]["unless-domain"], serde_json::json!(["*autre.fr"]));
        assert_eq!(hidden[1]["action"]["selector"], "div[id^=\"ad\"]");
        // Sites autorisés : retirés par le moteur, pas dans les listes.
        let exempt = PrivacyConfig { exempt_hosts: vec!["sans-blocage.fr".into()], ..privacy.clone() };
        assert_eq!(privacy_lists(&exempt), lists);
    }

    #[test]
    fn default_lists_shape() {
        // Les règles intégrées seules tiennent dans une liste et se terminent
        // par l'exception des pages principales.
        let encoded = convert(std::iter::empty::<&str>()).encode();
        let lists = encoded.lists();
        assert_eq!(lists.len(), 1);
        let rules: Vec<serde_json::Value> = serde_json::from_str(&lists[0].1).unwrap();
        assert_eq!(rules.last().unwrap(), &value(&top_documents_rule()));
        assert!(rules.iter().all(|rule| rule["trigger"]["url-filter"].as_str().is_some_and(str::is_ascii)));
    }
}

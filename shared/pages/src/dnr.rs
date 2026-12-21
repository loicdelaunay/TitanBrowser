//! Bloqueur intégré au moteur (WebView2) : les listes de filtres au format
//! Adblock Plus / uBlock Origin deviennent des règles `declarativeNetRequest`
//! (DNR) de Chromium, portées par une petite extension Manifest V3 que
//! TitanFox écrit dans le profil et installe dans WebView2.
//!
//! Chromium applique alors lui-même ces règles, dans son processus réseau,
//! sans demander l'avis de TitanFox pour chaque requête : une page lourde ne
//! met plus en file d'attente les requêtes des autres onglets sur le thread
//! du moteur. C'est le principe d'uBlock Origin Lite.
//!
//! Ce qui est converti : les règles réseau courantes (`||domaine^`, motifs
//! d'adresse avec `*`, `^` et `|`, exceptions `@@`, options de type de
//! ressource, `third-party`, `domain=`, `to=`, `denyallow=`, `method=`,
//! `match-case`, `important`, `badfilter`, `@@…$document`). Les règles
//! `||domaine^` aux mêmes options sont regroupées en une seule règle DNR
//! (`requestDomains`), ce qui garde le nombre de règles sous les limites de
//! Chromium. Le reste (expressions régulières, `$csp`, `$removeparam`,
//! `$redirect-rule`, domaines génériques `exemple.*`…) est compté et ignoré.
//!
//! Ce qui reste à TitanFox : les pages entières (`$document`, « Bloquer ce
//! site ») et les fenêtres publicitaires (`$popup`), jugées par adblock-rust
//! à l'ouverture de la page ou de la fenêtre ; les éléments masqués (règles
//! `##`, script des pages).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use titanfox_ipc::PrivacyConfig;

use crate::blocker::BUILTIN_FILTERS;

/// Identifiant de l'extension dans Chromium : il découle de la clé publique
/// du manifeste (`key`), donc reste le même quel que soit son dossier.
pub const EXTENSION_ID: &str = "anbibnbcbclflnngccoobipabaidface";
/// Clé publique (DER en base 64) qui fixe [`EXTENSION_ID`]. La clé privée
/// correspondante ne sert à rien (extension jamais empaquetée) et n'est pas
/// conservée.
const EXTENSION_KEY: &str = "MIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEApDf7LW+gKY2MT4bqf8tNBnCWX6h6pwWfxmm/CQCC3ha/tAF+3NUvaJuceKAsAfZGqsyiJ8FcFhYT6umxAwlPwftgPBxjWilNLsiAb15qCMokTQqWGOqjCEJ+46gLiRG1GNsE/9QgZCw5Zl1vxqsMuqA1f25W1eg4oxsS+16Kx1Fg5QnbCw2OPfs8X1Q0iYx/gDy8gzbxUG3V9NBcunaiSUd5SJnbAp9H+HFm3hOY0okDqEiDZN5kEZbH3KguWM6SVOLeEY8oeU1DwCF7p+rnQnXfnUbZClSH1bnCZ4a3ND+9LBag+PDDvCcqjzAkPmLwQmJkR9eXJ85P4qVGpmHwLQIDAQAB";
/// Nom de l'extension (jamais affiché dans la page Extensions de TitanFox,
/// qui ne liste que le dossier `extensions` du profil).
pub const EXTENSION_NAME: &str = "TitanFox — bloqueur intégré";
/// Page de l'extension qui applique les règles dynamiques (voir [`sync_url`]).
pub const SYNC_PAGE: &str = "sync.html";
/// Titre que prend la page de synchronisation une fois les règles appliquées ;
/// en cas d'échec : `titanfox:erreur:<message>`.
pub const SYNC_OK: &str = "titanfox:ok";
pub const SYNC_ERROR_PREFIX: &str = "titanfox:erreur:";

/// Ensemble statique des règles de blocage des listes.
pub const BLOCK_RULESET: &str = "blocage";
/// Ensemble statique des exceptions des listes (`@@`).
pub const ALLOW_RULESET: &str = "exceptions";

/// Nombre maximal de règles statiques écrites. Chromium en garantit 30 000
/// à chaque extension (`GUARANTEED_MINIMUM_STATIC_RULES`) ; au-delà, il
/// puise dans une réserve commune à toutes les extensions, qui peut manquer.
/// Grâce au regroupement des domaines, les listes par défaut tiennent
/// largement dans cette limite.
pub const MAX_STATIC_RULES: usize = 30_000;
/// Domaines par règle regroupée (`requestDomains`).
const DOMAINS_PER_RULE: usize = 2_000;

// Priorités des règles (la plus haute l'emporte ; à égalité, une exception
// l'emporte sur un blocage).
const PRIORITY_BLOCK: u32 = 1;
const PRIORITY_ALLOW: u32 = 2;
const PRIORITY_IMPORTANT: u32 = 3;
const PRIORITY_IMPORTANT_ALLOW: u32 = 4;
/// Scripts tiers (mode strict) : au-dessus des exceptions des listes, sous
/// les sites autorisés, comme dans `Shared::on_request`.
const PRIORITY_THIRD_PARTY_SCRIPTS: u32 = 5;
/// Sites autorisés par l'utilisateur : rien n'y est bloqué par les listes.
const PRIORITY_SITE_EXCEPTION: u32 = 10;
/// Balises de télémétrie : bloquées même sur les sites autorisés, comme
/// dans `Shared::on_request`.
const PRIORITY_BEACONS: u32 = 20;
/// En-têtes de confidentialité : Chromium n'applique une règle
/// `modifyHeaders` que si sa priorité dépasse celle des exceptions.
const PRIORITY_HEADERS: u32 = 30;
// Ordre des priorités, vérifié à la compilation.
const _: () = assert!(
    PRIORITY_ALLOW > PRIORITY_BLOCK
        && PRIORITY_IMPORTANT > PRIORITY_ALLOW
        && PRIORITY_THIRD_PARTY_SCRIPTS > PRIORITY_IMPORTANT_ALLOW
        && PRIORITY_SITE_EXCEPTION > PRIORITY_THIRD_PARTY_SCRIPTS
        && PRIORITY_BEACONS > PRIORITY_SITE_EXCEPTION
        && PRIORITY_HEADERS > PRIORITY_BEACONS
);

/// Identifiants des règles dynamiques. Les règles de blocage ont un
/// identifiant entre [`DYNAMIC_BLOCK_IDS`] (compteur du bouclier, voir le
/// script de l'extension).
/// En-têtes de confidentialité (`Sec-GPC`, `DNT`), en une seule règle : elle
/// s'applique à chaque requête.
const ID_HEADERS: u32 = 1;
const ID_THIRD_PARTY_COOKIES: u32 = 3;
const ID_REFERRER: u32 = 4;
const ID_BEACONS: u32 = 100;
const ID_THIRD_PARTY_SCRIPTS: u32 = 101;
pub const DYNAMIC_BLOCK_IDS: std::ops::Range<u32> = 100..200;
const ID_SITE_EXCEPTIONS: u32 = 1_000;

/// Tous les types de ressource de DNR, pages principales comprises.
const ALL_RESOURCE_TYPES: [&str; 14] = [
    "main_frame",
    "sub_frame",
    "stylesheet",
    "script",
    "image",
    "font",
    "object",
    "xmlhttprequest",
    "ping",
    "csp_report",
    "media",
    "websocket",
    "webtransport",
    "other",
];

/// Règle `declarativeNetRequest` (format JSON de Chromium).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Rule {
    pub id: u32,
    pub priority: u32,
    pub action: Action,
    pub condition: Condition,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Action {
    #[serde(rename = "type")]
    pub kind: ActionKind,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub request_headers: Vec<HeaderOp>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub response_headers: Vec<HeaderOp>,
}

impl Action {
    fn of(kind: ActionKind) -> Self {
        Self { kind, request_headers: Vec::new(), response_headers: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionKind {
    Block,
    Allow,
    AllowAllRequests,
    ModifyHeaders,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct HeaderOp {
    pub header: &'static str,
    pub operation: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<&'static str>,
}

#[derive(Clone, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Condition {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url_filter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_url_filter_case_sensitive: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub request_domains: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded_request_domains: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub initiator_domains: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded_initiator_domains: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub domain_type: Option<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub resource_types: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded_resource_types: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub request_methods: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub excluded_request_methods: Vec<&'static str>,
}

/// Bilan d'une conversion.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
pub struct Stats {
    /// Règles réseau lues (hors commentaires et règles cosmétiques).
    pub filters: u32,
    /// Règles traduites en DNR.
    pub converted: u32,
    /// Règles que DNR ne sait pas exprimer, ignorées.
    pub unsupported: u32,
    /// Règles laissées à TitanFox : pages entières (`$document`) et
    /// fenêtres publicitaires (`$popup`).
    pub host_only: u32,
    /// Règles DNR écartées pour rester sous [`MAX_STATIC_RULES`].
    pub truncated: u32,
}

/// Règles statiques de l'extension.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Conversion {
    pub block: Vec<Rule>,
    pub allow: Vec<Rule>,
    pub stats: Stats,
}

impl Conversion {
    pub fn rule_count(&self) -> usize {
        self.block.len() + self.allow.len()
    }
}

/// Pourquoi une règle n'est pas convertie (aussi pour WebKit, voir
/// [`crate::content_rules`]).
#[derive(Debug, Eq, PartialEq)]
pub(crate) enum Skip {
    Unsupported,
    HostOnly,
}

/// Règle réseau lue.
#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub(crate) allow: bool,
    pub(crate) important: bool,
    /// Hôte d'un motif `||hôte^`, regroupé avec d'autres dans `requestDomains`.
    pub(crate) host: Option<String>,
    pub(crate) condition: Condition,
    /// `@@…$document` : rien n'est bloqué sur les pages visées.
    pub(crate) allow_document: bool,
    /// Le filtre vise d'autres types que la page (`@@…$document,script`).
    pub(crate) has_types: bool,
}

impl Parsed {
    fn priority(&self) -> u32 {
        match (self.allow, self.important) {
            (false, false) => PRIORITY_BLOCK,
            (true, false) => PRIORITY_ALLOW,
            (false, true) => PRIORITY_IMPORTANT,
            (true, true) => PRIORITY_IMPORTANT_ALLOW,
        }
    }
}

/// Convertit les règles intégrées et les listes données (dans l'ordre de
/// préférence : si les règles dépassent [`MAX_STATIC_RULES`], les
/// dernières sont écartées).
pub fn convert<'a>(lists: impl IntoIterator<Item = &'a str>) -> Conversion {
    let texts: Vec<&str> = std::iter::once(BUILTIN_FILTERS).chain(lists).collect();
    let badfilters: HashSet<String> = texts
        .iter()
        .flat_map(|text| text.lines())
        .filter_map(|line| badfilter_target(line.trim()))
        .collect();

    let mut stats = Stats::default();
    // Règles dans l'ordre de première apparition : regroupements de domaines
    // (clé : action, priorité, condition sans domaines) et règles seules.
    let mut groups: HashMap<(ActionKind, u32, Condition), usize> = HashMap::new();
    let mut singles: HashSet<(ActionKind, u32, Condition)> = HashSet::new();
    let mut pending: Vec<Pending> = Vec::new();

    for line in texts.iter().flat_map(|text| text.lines()) {
        let line = line.trim();
        if !is_network_filter(line) {
            continue;
        }
        stats.filters += 1;
        if badfilters.contains(line) || badfilter_target(line).is_some() {
            stats.unsupported += 1;
            continue;
        }
        let parsed = match parse(line) {
            Ok(parsed) => parsed,
            Err(Skip::HostOnly) => {
                stats.host_only += 1;
                continue;
            },
            Err(Skip::Unsupported) => {
                stats.unsupported += 1;
                continue;
            },
        };
        stats.converted += 1;
        let priority = parsed.priority();
        if parsed.allow_document {
            let mut condition = parsed.condition.clone();
            condition.resource_types = vec!["main_frame", "sub_frame"];
            condition.excluded_resource_types.clear();
            add_single(&mut pending, &mut singles, ActionKind::AllowAllRequests, priority, condition, parsed.host.clone());
            if !parsed.has_types {
                continue;
            }
        }
        let kind = if parsed.allow { ActionKind::Allow } else { ActionKind::Block };
        match parsed.host {
            Some(host) => {
                let key = (kind, priority, parsed.condition);
                match groups.get(&key) {
                    Some(&index) => {
                        if let Pending::Group { hosts, .. } = &mut pending[index] {
                            hosts.insert(host);
                        }
                    },
                    None => {
                        groups.insert(key.clone(), pending.len());
                        pending.push(Pending::Group { kind, priority, condition: key.2, hosts: BTreeSet::from([host]) });
                    },
                }
            },
            None => add_single(&mut pending, &mut singles, kind, priority, parsed.condition, None),
        }
    }

    let mut conversion = Conversion { stats, ..Conversion::default() };
    let mut budget = MAX_STATIC_RULES;
    // Les exceptions d'abord : sans elles, des sites cassent.
    for allow_pass in [true, false] {
        for item in &pending {
            for (kind, priority, condition) in item.rules() {
                let allow = kind != ActionKind::Block;
                if allow != allow_pass {
                    continue;
                }
                if budget == 0 {
                    conversion.stats.truncated += 1;
                    continue;
                }
                budget -= 1;
                let target = if allow { &mut conversion.allow } else { &mut conversion.block };
                let id = target.len() as u32 + 1;
                target.push(Rule { id, priority, action: Action::of(kind), condition });
            }
        }
    }
    conversion
}

/// Règle en attente de numérotation.
enum Pending {
    Group { kind: ActionKind, priority: u32, condition: Condition, hosts: BTreeSet<String> },
    Single { kind: ActionKind, priority: u32, condition: Condition },
}

impl Pending {
    fn rules(&self) -> Vec<(ActionKind, u32, Condition)> {
        match self {
            Self::Single { kind, priority, condition } => vec![(*kind, *priority, condition.clone())],
            Self::Group { kind, priority, condition, hosts } => {
                let hosts: Vec<&String> = hosts.iter().collect();
                hosts
                    .chunks(DOMAINS_PER_RULE)
                    .map(|chunk| {
                        let mut condition = condition.clone();
                        condition.request_domains = chunk.iter().map(|host| (*host).clone()).collect();
                        (*kind, *priority, condition)
                    })
                    .collect()
            },
        }
    }
}

fn add_single(
    pending: &mut Vec<Pending>,
    singles: &mut HashSet<(ActionKind, u32, Condition)>,
    kind: ActionKind,
    priority: u32,
    mut condition: Condition,
    host: Option<String>,
) {
    if let Some(host) = host {
        condition.request_domains = vec![host];
    }
    if singles.insert((kind, priority, condition.clone())) {
        pending.push(Pending::Single { kind, priority, condition });
    }
}

/// Ligne d'une liste qui est une règle réseau (ni commentaire, ni en-tête,
/// ni règle cosmétique ou de filtrage HTML).
pub(crate) fn is_network_filter(line: &str) -> bool {
    !line.is_empty()
        && !line.starts_with('!')
        && !line.starts_with('[')
        && !line.starts_with('#')
        && !["##", "#@#", "#?#", "#$#", "#%#", "#@$#", "#@?#", "#@%#", "$$", "$@$", "#^#"].iter().any(|m| line.contains(m))
}

/// Règle visée par une règle `$badfilter` (elle-même, sans cette option).
pub(crate) fn badfilter_target(line: &str) -> Option<String> {
    let (pattern, options) = line.rsplit_once('$')?;
    let mut found = false;
    let kept: Vec<&str> = options
        .split(',')
        .filter(|option| {
            let bad = option.trim().eq_ignore_ascii_case("badfilter");
            found |= bad;
            !bad
        })
        .collect();
    if !found {
        return None;
    }
    Some(if kept.is_empty() { pattern.to_owned() } else { format!("{pattern}${}", kept.join(",")) })
}

/// Lit une règle réseau.
pub(crate) fn parse(line: &str) -> Result<Parsed, Skip> {
    let mut parsed = Parsed::default();
    let mut rest = line;
    if let Some(stripped) = rest.strip_prefix("@@") {
        parsed.allow = true;
        rest = stripped;
    }
    // Expression régulière (`/…/` ou `/…/$options`) : non prise en charge
    // (RE2, limite de 1 000 règles par extension).
    if rest.starts_with('/') && (rest.ends_with('/') || rest.contains("/$")) && rest.len() > 1 {
        return Err(Skip::Unsupported);
    }
    let (pattern, options) = match rest.rsplit_once('$') {
        Some((pattern, options)) if !options.is_empty() => (pattern, Some(options)),
        _ => (rest, None),
    };
    // Format « fichier hosts » : `0.0.0.0 domaine`.
    let pattern_owned;
    let pattern = match pattern.split_once(char::is_whitespace) {
        Some((ip, host)) if options.is_none() && matches!(ip, "0.0.0.0" | "127.0.0.1" | "::" | "::1") => {
            pattern_owned = format!("||{}^", host.trim());
            pattern_owned.as_str()
        },
        _ => pattern,
    };
    if let Some(options) = options {
        parse_options(options, &mut parsed)?;
    }
    parse_pattern(pattern, &mut parsed)?;
    // Une règle sans motif ni restriction viserait toutes les requêtes.
    let c = &parsed.condition;
    if parsed.host.is_none()
        && c.url_filter.is_none()
        && c.request_domains.is_empty()
        && c.initiator_domains.is_empty()
        && !parsed.allow
    {
        return Err(Skip::Unsupported);
    }
    Ok(parsed)
}

fn parse_pattern(pattern: &str, parsed: &mut Parsed) -> Result<(), Skip> {
    if !pattern.is_ascii() || pattern.contains(char::is_whitespace) {
        return Err(Skip::Unsupported);
    }
    let trimmed = pattern.trim_matches('*');
    if trimmed.is_empty() {
        return Ok(());
    }
    // `|` n'est permis qu'en début ou en fin de motif.
    let inner = trimmed.trim_start_matches('|').trim_end_matches('|');
    if inner.is_empty() || inner.contains('|') || pattern.starts_with("||*") {
        return Err(Skip::Unsupported);
    }
    if let Some(host) = trimmed.strip_prefix("||").and_then(plain_host)
        && parsed.condition.request_domains.is_empty()
        && parsed.condition.excluded_request_domains.is_empty()
    {
        parsed.host = Some(host);
        return Ok(());
    }
    parsed.condition.url_filter = Some(if parsed.condition.is_url_filter_case_sensitive == Some(true) {
        pattern.to_owned()
    } else {
        pattern.to_ascii_lowercase()
    });
    Ok(())
}

/// `hôte^` ou `hôte^|` : nom d'hôte seul, regroupable dans `requestDomains`.
fn plain_host(rest: &str) -> Option<String> {
    let host = rest.strip_suffix("^|").or_else(|| rest.strip_suffix('^'))?;
    let valid = !host.is_empty()
        && host.contains('.')
        && !host.starts_with('.')
        && !host.ends_with('.')
        && host.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_');
    valid.then(|| host.to_ascii_lowercase())
}

fn parse_options(options: &str, parsed: &mut Parsed) -> Result<(), Skip> {
    let mut types: Vec<&'static str> = Vec::new();
    let mut excluded_types: Vec<&'static str> = Vec::new();
    let mut document = false;
    let mut popup = false;
    let c = &mut parsed.condition;
    for raw in options.split(',') {
        let raw = raw.trim();
        if raw.is_empty() {
            continue;
        }
        let (name, value) = match raw.split_once('=') {
            Some((name, value)) => (name, Some(value)),
            None => (raw, None),
        };
        let (negated, name) = match name.strip_prefix('~') {
            Some(name) => (true, name),
            None => (false, name),
        };
        let name = name.to_ascii_lowercase();
        match (name.as_str(), value) {
            ("third-party" | "3p", None) => c.domain_type = Some(if negated { "firstParty" } else { "thirdParty" }),
            ("first-party" | "1p", None) => c.domain_type = Some(if negated { "thirdParty" } else { "firstParty" }),
            // Hôte différent : approché par « autre site » (bloque moins).
            ("strict3p" | "strict-third-party", None) if !negated => c.domain_type = Some("thirdParty"),
            ("match-case", None) if !negated => c.is_url_filter_case_sensitive = Some(true),
            ("important", None) if !negated => parsed.important = true,
            ("domain" | "from", Some(list)) if !negated => {
                domain_list(list, &mut c.initiator_domains, &mut c.excluded_initiator_domains)?
            },
            ("to", Some(list)) if !negated => domain_list(list, &mut c.request_domains, &mut c.excluded_request_domains)?,
            ("denyallow", Some(list)) if !negated => {
                for entry in list.split('|').filter(|e| !e.is_empty()) {
                    c.excluded_request_domains.push(normalize_domain(entry).ok_or(Skip::Unsupported)?);
                }
            },
            ("method", Some(list)) if !negated => {
                for entry in list.split('|').filter(|e| !e.is_empty()) {
                    let (excluded, method) = match entry.strip_prefix('~') {
                        Some(method) => (true, method),
                        None => (false, entry),
                    };
                    let method = request_method(method).ok_or(Skip::Unsupported)?;
                    if excluded {
                        c.excluded_request_methods.push(method);
                    } else {
                        c.request_methods.push(method);
                    }
                }
            },
            // uBlock Origin bloque puis sert un substitut : ici, le blocage seul.
            ("redirect", Some(_)) if !negated => {},
            ("document" | "doc", None) => document |= !negated,
            ("popup", None) => popup |= !negated,
            ("all", None) if !negated => {
                types.extend(ALL_RESOURCE_TYPES.iter().filter(|t| **t != "main_frame"));
                document = true;
                popup = true;
            },
            // Option neutre de uBlock Origin (`_`, `__`…).
            (name, None) if name.bytes().all(|b| b == b'_') => {},
            (name, None) => match resource_type(name) {
                Some(kind) if negated => excluded_types.push(kind),
                Some(kind) => types.push(kind),
                None => return Err(Skip::Unsupported),
            },
            _ => return Err(Skip::Unsupported),
        }
    }
    types.sort_unstable();
    types.dedup();
    excluded_types.sort_unstable();
    excluded_types.dedup();
    if parsed.allow && document {
        parsed.allow_document = true;
        parsed.has_types = !types.is_empty();
    } else if !types.is_empty() {
        // `$document` ou `$popup` en plus d'autres types : ces derniers seuls.
    } else if document || popup {
        // Page entière ou fenêtre : jugées par TitanFox (adblock-rust).
        return Err(Skip::HostOnly);
    }
    if !types.is_empty() {
        c.resource_types = types;
    } else if !excluded_types.is_empty() {
        // Sans liste positive, DNR inclut les pages principales : TitanFox
        // les juge lui-même.
        excluded_types.push("main_frame");
        excluded_types.sort_unstable();
        excluded_types.dedup();
        c.excluded_resource_types = excluded_types;
    }
    Ok(())
}

/// `a.fr|~b.fr` : domaines inclus et exclus. Un domaine générique
/// (`exemple.*`) ou une expression régulière font écarter la règle.
fn domain_list(list: &str, included: &mut Vec<String>, excluded: &mut Vec<String>) -> Result<(), Skip> {
    for entry in list.split('|').map(str::trim).filter(|e| !e.is_empty()) {
        let (negated, entry) = match entry.strip_prefix('~') {
            Some(entry) => (true, entry),
            None => (false, entry),
        };
        let domain = normalize_domain(entry).ok_or(Skip::Unsupported)?;
        if negated {
            excluded.push(domain);
        } else {
            included.push(domain);
        }
    }
    included.sort();
    included.dedup();
    excluded.sort();
    excluded.dedup();
    Ok(())
}

/// Domaine en minuscules et en ASCII (punycode), sans « www. » implicite.
pub(crate) fn normalize_domain(entry: &str) -> Option<String> {
    if entry.contains('*') || entry.starts_with('/') || entry.contains('/') {
        return None;
    }
    let lower = entry.trim_end_matches('.').to_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.is_ascii() {
        return lower.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.' || b == b'_').then_some(lower);
    }
    match url::Host::parse(&lower).ok()? {
        url::Host::Domain(domain) => Some(domain),
        _ => None,
    }
}

/// Type de ressource des listes → type DNR.
fn resource_type(name: &str) -> Option<&'static str> {
    Some(match name {
        "script" => "script",
        "image" => "image",
        "stylesheet" | "css" => "stylesheet",
        "object" | "object-subrequest" => "object",
        "xmlhttprequest" | "xhr" => "xmlhttprequest",
        "subdocument" | "frame" => "sub_frame",
        "ping" | "beacon" => "ping",
        "media" => "media",
        "font" => "font",
        "websocket" => "websocket",
        "other" => "other",
        _ => return None,
    })
}

fn request_method(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_lowercase().as_str() {
        "connect" => "connect",
        "delete" => "delete",
        "get" => "get",
        "head" => "head",
        "options" => "options",
        "patch" => "patch",
        "post" => "post",
        "put" => "put",
        _ => return None,
    })
}

// --- Règles dynamiques : sites autorisés et protections ---------------------

/// Règles dynamiques : sites autorisés (rien n'y est bloqué par les listes)
/// et protections de confidentialité, appliquées par TitanFox à chaque
/// requête dans le mode « TitanFox » (`Shared::on_request`).
///
/// Écart connu : le « référent strict » réduisait le `Referer` des requêtes
/// tierces à l'origine de la page. DNR ne sait pas calculer une origine : la
/// politique `strict-origin-when-cross-origin` est imposée aux pages (en-tête
/// `Referrer-Policy`), ce qui donne le même résultat sauf si la page la
/// change elle-même (balise `<meta name="referrer">`, attribut
/// `referrerpolicy`).
pub fn dynamic_rules(exceptions: &[String], privacy: &PrivacyConfig) -> Vec<Rule> {
    let mut rules = Vec::new();
    let headers: Vec<HeaderOp> = [(privacy.send_gpc, "Sec-GPC"), (privacy.send_dnt, "DNT")]
        .into_iter()
        .filter(|(wanted, _)| *wanted)
        .map(|(_, header)| HeaderOp { header, operation: "set", value: Some("1") })
        .collect();
    if !headers.is_empty() {
        rules.push(Rule {
            id: ID_HEADERS,
            priority: PRIORITY_HEADERS,
            action: Action { request_headers: headers, ..Action::of(ActionKind::ModifyHeaders) },
            condition: Condition { resource_types: ALL_RESOURCE_TYPES.to_vec(), ..Condition::default() },
        });
    }
    if privacy.block_third_party_cookies {
        rules.push(Rule {
            id: ID_THIRD_PARTY_COOKIES,
            priority: PRIORITY_HEADERS,
            action: Action {
                request_headers: vec![HeaderOp { header: "Cookie", operation: "remove", value: None }],
                ..Action::of(ActionKind::ModifyHeaders)
            },
            // Pas les pages principales : arriver sur un site depuis un autre
            // (lien, retour d'une connexion Google, fenêtre de connexion)
            // doit garder ses cookies, sinon on y paraît déconnecté. Comme le
            // mode TitanFox, qui ne juge tiers que les sous-ressources.
            condition: Condition {
                domain_type: Some("thirdParty"),
                resource_types: ALL_RESOURCE_TYPES.iter().copied().filter(|kind| *kind != "main_frame").collect(),
                ..Condition::default()
            },
        });
    }
    if privacy.strict_referrer {
        rules.push(Rule {
            id: ID_REFERRER,
            priority: PRIORITY_HEADERS,
            action: Action {
                response_headers: vec![HeaderOp {
                    header: "Referrer-Policy",
                    operation: "set",
                    value: Some("strict-origin-when-cross-origin"),
                }],
                ..Action::of(ActionKind::ModifyHeaders)
            },
            condition: Condition { resource_types: vec!["main_frame", "sub_frame"], ..Condition::default() },
        });
    }
    if privacy.block_beacons {
        rules.push(Rule {
            id: ID_BEACONS,
            priority: PRIORITY_BEACONS,
            action: Action::of(ActionKind::Block),
            condition: Condition { resource_types: vec!["ping", "csp_report"], ..Condition::default() },
        });
    }
    if privacy.block_third_party_scripts {
        rules.push(Rule {
            id: ID_THIRD_PARTY_SCRIPTS,
            priority: PRIORITY_THIRD_PARTY_SCRIPTS,
            action: Action::of(ActionKind::Block),
            condition: Condition { domain_type: Some("thirdParty"), resource_types: vec!["script"], ..Condition::default() },
        });
    }
    // Sites autorisés : la page principale autorise tout ce qu'elle charge,
    // ses cadres compris (comme `Blocker::is_excepted` sur la page affichée).
    let mut hosts: Vec<String> = exceptions
        .iter()
        .filter_map(|host| normalize_domain(host.trim().trim_start_matches("www.")))
        .collect();
    hosts.sort();
    hosts.dedup();
    for (index, chunk) in hosts.chunks(DOMAINS_PER_RULE).enumerate() {
        rules.push(Rule {
            id: ID_SITE_EXCEPTIONS + index as u32,
            priority: PRIORITY_SITE_EXCEPTION,
            action: Action::of(ActionKind::AllowAllRequests),
            condition: Condition {
                request_domains: chunk.to_vec(),
                resource_types: vec!["main_frame"],
                ..Condition::default()
            },
        });
    }
    rules
}

/// Réglages envoyés à la page de synchronisation de l'extension : règles
/// dynamiques, et listes (ensembles statiques) actives ou non.
#[derive(Serialize)]
struct Payload<'a> {
    regles: &'a [Rule],
    listes: bool,
}

/// JSON des réglages dynamiques ; son empreinte dit s'ils ont changé.
pub fn payload(rules: &[Rule], lists_enabled: bool) -> String {
    serde_json::to_string(&Payload { regles: rules, listes: lists_enabled }).unwrap_or_else(|_| "{}".into())
}

/// Adresse de la page de synchronisation, avec les réglages dans le
/// fragment (`#…`, jamais envoyé sur le réseau).
pub fn sync_url(payload: &str) -> String {
    let mut url = format!("chrome-extension://{EXTENSION_ID}/{SYNC_PAGE}#");
    for byte in payload.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            url.push(byte as char);
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}

// --- Extension ---------------------------------------------------------------

/// Script ajouté aux pages (monde de la page) : transmet à TitanFox les
/// requêtes bloquées que lui signale le script de contenu de l'extension
/// (compteur du bouclier).
pub const PAGE_COUNTER_SCRIPT: &str = r#"(() => {
  if (window.__titanfoxBloques) return;
  window.__titanfoxBloques = true;
  document.addEventListener('titanfox-bloques', (event) => {
    if (typeof event.detail === 'string' && window.ipc && typeof window.ipc.postMessage === 'function') {
      window.ipc.postMessage('__tf_blocked:' + event.detail);
    }
  });
})();"#;

/// Préfixe du message des pages qui annonce des requêtes bloquées (noms
/// d'hôte séparés par des espaces).
pub const BLOCKED_MESSAGE_PREFIX: &str = "__tf_blocked:";

const BACKGROUND_JS: &str = r#"// TitanFox — bloqueur intégré au moteur.
// Chromium bloque lui-même les requêtes d'après les règles declarativeNetRequest
// de cette extension, sans passer par ce script. Celui-ci ne sert qu'au compteur
// du bouclier : les requêtes bloquées sont signalées, par lots, au script de
// contenu de leur onglet, qui les transmet à TitanFox.
const attente = new Map();
let minuteur = 0;

function estBlocage(regle) {
  return regle.rulesetId === 'blocage'
    || (regle.rulesetId === '_dynamic' && regle.ruleId >= 100 && regle.ruleId < 200);
}

function envoyer() {
  minuteur = 0;
  for (const [onglet, hotes] of attente) {
    try {
      const envoi = chrome.tabs.sendMessage(onglet, { titanfoxBloques: hotes }, { frameId: 0 });
      if (envoi && envoi.catch) envoi.catch(() => {});
    } catch (_) {}
  }
  attente.clear();
}

function noter(onglet, url) {
  if (onglet < 0) return;
  let hote = '';
  try { hote = new URL(url).hostname; } catch (_) {}
  const hotes = attente.get(onglet) || [];
  if (hotes.length < 500) hotes.push(hote);
  attente.set(onglet, hotes);
  if (!minuteur) minuteur = setTimeout(envoyer, 300);
}

// `onErrorOccurred` n'est émis que pour les requêtes en échec. À défaut,
// `onRuleMatchedDebug`, émis pour chaque règle appliquée : l'en-tête Sec-GPC
// en fait un message par requête de chaque page, bien plus coûteux.
const echecs = chrome.webRequest && chrome.webRequest.onErrorOccurred;
const debogage = chrome.declarativeNetRequest && chrome.declarativeNetRequest.onRuleMatchedDebug;
if (echecs) {
  echecs.addListener(({ tabId, url, error }) => {
    if (error === 'net::ERR_BLOCKED_BY_CLIENT') noter(tabId, url);
  }, { urls: ['<all_urls>'] });
} else if (debogage) {
  debogage.addListener(({ request, rule }) => {
    if (estBlocage(rule)) noter(request.tabId, request.url);
  });
}
"#;

const CONTENT_JS: &str = r#"// TitanFox — bloqueur intégré : relaie à la page les requêtes bloquées
// (compteur du bouclier).
chrome.runtime.onMessage.addListener((message) => {
  const hotes = message && message.titanfoxBloques;
  if (Array.isArray(hotes)) {
    document.dispatchEvent(new CustomEvent('titanfox-bloques', { detail: hotes.join(' ') }));
  }
});
"#;

const SYNC_HTML: &str = r#"<!doctype html><meta charset="utf-8"><title>TitanFox</title><script src="sync.js"></script>
"#;

const SYNC_JS: &str = r#"// TitanFox — applique les règles dynamiques (sites autorisés, protections de
// confidentialité) et active ou coupe les listes. TitanFox ouvre cette page,
// invisible, avec les réglages dans l'adresse (#…), et lit le résultat dans
// son titre.
(async () => {
  try {
    const reglages = JSON.parse(decodeURIComponent(location.hash.slice(1)));
    const dnr = chrome.declarativeNetRequest;
    const actuelles = await dnr.getDynamicRules();
    const ids = new Set(actuelles.map((regle) => regle.id));
    for (const regle of reglages.regles) ids.add(regle.id);
    await dnr.updateDynamicRules({ removeRuleIds: [...ids], addRules: reglages.regles });
    const listes = ['blocage', 'exceptions'];
    await dnr.updateEnabledRulesets(reglages.listes ? { enableRulesetIds: listes } : { disableRulesetIds: listes });
    document.title = 'titanfox:ok';
  } catch (erreur) {
    document.title = 'titanfox:erreur:' + ((erreur && erreur.message) || erreur);
  }
})();
"#;

fn manifest() -> String {
    let manifest = serde_json::json!({
        "manifest_version": 3,
        "name": EXTENSION_NAME,
        "version": "1.0",
        "description": "Bloqueur de publicités de TitanFox, appliqué par le moteur (declarativeNetRequest).",
        "key": EXTENSION_KEY,
        "permissions": ["declarativeNetRequest", "declarativeNetRequestFeedback", "webRequest"],
        "host_permissions": ["<all_urls>"],
        "background": { "service_worker": "background.js" },
        "content_scripts": [{
            "matches": ["<all_urls>"],
            "js": ["content.js"],
            "run_at": "document_start"
        }],
        "declarative_net_request": {
            "rule_resources": [
                { "id": BLOCK_RULESET, "enabled": true, "path": "regles/blocage.json" },
                { "id": ALLOW_RULESET, "enabled": true, "path": "regles/exceptions.json" }
            ]
        }
    });
    serde_json::to_string_pretty(&manifest).unwrap_or_default()
}

/// Fichiers de l'extension (chemin relatif, contenu).
pub fn extension_files(conversion: &Conversion) -> Vec<(&'static str, String)> {
    let json = |rules: &[Rule]| serde_json::to_string(rules).unwrap_or_else(|_| "[]".into());
    vec![
        ("manifest.json", manifest()),
        ("background.js", BACKGROUND_JS.to_owned()),
        ("content.js", CONTENT_JS.to_owned()),
        (SYNC_PAGE, SYNC_HTML.to_owned()),
        ("sync.js", SYNC_JS.to_owned()),
        ("regles/blocage.json", json(&conversion.block)),
        ("regles/exceptions.json", json(&conversion.allow)),
    ]
}

/// Empreinte (FNV-1a 64 bits) : nomme le dossier d'une version de
/// l'extension et dit si les réglages dynamiques ont changé.
pub fn fingerprint<'a>(parts: impl IntoIterator<Item = &'a [u8]>) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for byte in part.iter().chain(&[0xff]) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

fn files_fingerprint(files: &[(&str, String)]) -> String {
    fingerprint(files.iter().flat_map(|(path, content)| [path.as_bytes(), content.as_bytes()]))
}

/// Empreinte de l'extension sans liste (bloqueur coupé) : celle-ci ne doit
/// pas rester en place quand le bloqueur est réactivé.
pub fn empty_extension_fingerprint() -> String {
    files_fingerprint(&extension_files(&Conversion::default()))
}

/// Écrit l'extension dans `base/<empreinte>/` (rien à faire si ce dossier
/// existe déjà) et renvoie le dossier et l'empreinte.
///
/// Chaque version a son propre dossier : WebView2 retire du profil une
/// extension dont les fichiers changent après l'installation, et plusieurs
/// fenêtres peuvent partager le même profil. Le dossier est écrit à côté
/// puis renommé, pour n'être jamais vu à moitié écrit.
pub fn write_extension(base: &Path, conversion: &Conversion) -> io::Result<(PathBuf, String)> {
    let files = extension_files(conversion);
    let hash = files_fingerprint(&files);
    let folder = base.join(&hash);
    if folder.join("manifest.json").is_file() {
        return Ok((folder, hash));
    }
    // Nom propre à cet appel : deux conversions peuvent se croiser (fenêtres,
    // ou listes rechargées coup sur coup).
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let temporary = base.join(format!("{hash}.ecriture-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let _ = fs::remove_dir_all(&temporary);
    for (path, content) in &files {
        let target = temporary.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(target, content)?;
    }
    match fs::rename(&temporary, &folder) {
        Ok(()) => Ok((folder, hash)),
        // Une autre fenêtre l'a écrit entre-temps : le sien est identique.
        Err(_) if folder.join("manifest.json").is_file() => {
            let _ = fs::remove_dir_all(&temporary);
            Ok((folder, hash))
        },
        Err(error) => {
            let _ = fs::remove_dir_all(&temporary);
            Err(error)
        },
    }
}

/// Dernière conversion des listes : elle n'est pas refaite (plus d'une
/// seconde de calcul) tant que les listes et le programme sont les mêmes.
#[derive(Deserialize, Serialize)]
struct LastConversion {
    cle: String,
    empreinte: String,
    bilan: Stats,
}

const LAST_CONVERSION: &str = "derniere-conversion.json";

/// Comme [`convert`] puis [`write_extension`], sauf si `lists` a déjà été
/// converti par ce programme (`build` : ce qui l'identifie) et que
/// l'extension est toujours là.
pub fn convert_and_write(base: &Path, build: &str, lists: &[&str]) -> io::Result<(PathBuf, String, Stats)> {
    let key = fingerprint([build.as_bytes()].into_iter().chain(lists.iter().map(|list| list.as_bytes())));
    let memo = base.join(LAST_CONVERSION);
    if let Some(last) = fs::read_to_string(&memo).ok().and_then(|text| serde_json::from_str::<LastConversion>(&text).ok())
        && last.cle == key
    {
        let folder = base.join(&last.empreinte);
        if folder.join("manifest.json").is_file() {
            return Ok((folder, last.empreinte, last.bilan));
        }
    }
    let conversion = convert(lists.iter().copied());
    let (folder, hash) = write_extension(base, &conversion)?;
    let last = LastConversion { cle: key, empreinte: hash.clone(), bilan: conversion.stats };
    // Sans ce fichier, la conversion est seulement refaite au prochain lancement.
    let _ = fs::write(&memo, serde_json::to_string(&last).unwrap_or_default());
    Ok((folder, hash, conversion.stats))
}

/// Supprime les anciennes versions de l'extension (dossiers de `base` autres
/// que `keep`), sauf celles écrites depuis moins de `min_age` : une autre
/// fenêtre du même profil peut être en train de les installer.
pub fn remove_old_versions(base: &Path, keep: &str, min_age: Duration) {
    let Ok(entries) = fs::read_dir(base) else { return };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() || entry.file_name().to_string_lossy() == keep {
            continue;
        }
        let old = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .is_some_and(|age| age >= min_age);
        if old {
            let _ = fs::remove_dir_all(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Conversion {
        // Sans les règles intégrées : on ne regarde que `line`.
        let mut conversion = convert([line]);
        let builtin = convert(std::iter::empty::<&str>());
        conversion.block.retain(|rule| !builtin.block.iter().any(|b| b.condition == rule.condition));
        conversion
    }

    fn json(rule: &Rule) -> serde_json::Value {
        serde_json::to_value(rule).unwrap()
    }

    #[test]
    fn plain_domain_rules_are_grouped() {
        let conversion = convert(["||ads.example^\n||track.example^\n||cdn.example^$third-party\n||pub.example^$third-party\n"]);
        let first_party_agnostic = conversion
            .block
            .iter()
            .find(|rule| rule.condition.request_domains.contains(&"ads.example".to_owned()))
            .unwrap();
        assert!(first_party_agnostic.condition.request_domains.contains(&"track.example".to_owned()));
        assert_eq!(first_party_agnostic.condition.domain_type, None);
        let third_party = conversion
            .block
            .iter()
            .find(|rule| rule.condition.request_domains.contains(&"cdn.example".to_owned()))
            .unwrap();
        assert!(third_party.condition.request_domains.contains(&"pub.example".to_owned()));
        assert_eq!(third_party.condition.domain_type, Some("thirdParty"));
        // Règles intégrées et listes : quelques règles DNR seulement.
        assert!(conversion.block.len() <= 4, "{:#?}", conversion.block);
    }

    #[test]
    fn url_patterns_and_options_are_translated() {
        let conversion = one("/banner/*/ad-$script,image,domain=a.fr|~b.a.fr,match-case");
        let rule = json(&conversion.block[0]);
        assert_eq!(
            rule["condition"],
            serde_json::json!({
                "urlFilter": "/banner/*/ad-",
                "isUrlFilterCaseSensitive": true,
                "initiatorDomains": ["a.fr"],
                "excludedInitiatorDomains": ["b.a.fr"],
                "resourceTypes": ["image", "script"]
            })
        );
        assert_eq!(rule["action"], serde_json::json!({ "type": "block" }));
        assert_eq!(rule["priority"], 1);
    }

    #[test]
    fn exceptions_and_important_rules_get_priorities() {
        let conversion = one("@@||cdn.example/lib.js$script\n||tracker.example^$important\n@@||site.example^$document\n");
        assert_eq!(conversion.allow.len(), 2);
        let allow = conversion.allow.iter().find(|r| r.action.kind == ActionKind::Allow).unwrap();
        assert_eq!(allow.condition.url_filter.as_deref(), Some("||cdn.example/lib.js"));
        assert_eq!(allow.priority, PRIORITY_ALLOW);
        let page = conversion.allow.iter().find(|r| r.action.kind == ActionKind::AllowAllRequests).unwrap();
        assert_eq!(page.condition.request_domains, ["site.example"]);
        assert_eq!(page.condition.resource_types, ["main_frame", "sub_frame"]);
        let important = conversion.block.iter().find(|r| r.priority == PRIORITY_IMPORTANT).unwrap();
        assert_eq!(important.condition.request_domains, ["tracker.example"]);
    }

    #[test]
    fn unsupported_and_host_only_rules_are_counted() {
        let list = "! commentaire\nexample.org##.pub\n||bloque.example^$document\n||popunder.example^$popup\n\
                    /^https?:\\/\\/ads\\./$script\n||x.example^$csp=script-src 'none'\n||y.example^$domain=google.*\n\
                    ||z.example^$removeparam=utm_source\n$websocket\n||ok.example^\n";
        let stats = convert([list]).stats;
        let builtin = convert(std::iter::empty::<&str>()).stats;
        assert_eq!(stats.filters - builtin.filters, 8);
        assert_eq!(stats.host_only, 2);
        assert_eq!(stats.unsupported, 5);
        assert_eq!(stats.converted - builtin.converted, 1);
    }

    #[test]
    fn badfilter_cancels_its_target() {
        let conversion = one("||gone.example^$third-party\n||gone.example^$third-party,badfilter\n||kept.example^\n");
        let domains: Vec<&String> = conversion.block.iter().flat_map(|r| &r.condition.request_domains).collect();
        assert!(domains.contains(&&"kept.example".to_owned()));
        assert!(!domains.contains(&&"gone.example".to_owned()));
    }

    #[test]
    fn excluded_types_keep_main_frames_out() {
        let conversion = one("||ads.example/x^$~script");
        assert_eq!(conversion.block[0].condition.excluded_resource_types, ["main_frame", "script"]);
        assert!(conversion.block[0].condition.resource_types.is_empty());
    }

    #[test]
    fn hosts_format_and_unicode_domains() {
        let conversion = one("0.0.0.0 ads.hosts.example\n||pub.example^$domain=exämple.fr\n");
        assert!(conversion.block.iter().any(|r| r.condition.request_domains.contains(&"ads.hosts.example".to_owned())));
        assert!(conversion.block.iter().any(|r| r.condition.initiator_domains == ["xn--exmple-cua.fr"]));
    }

    #[test]
    fn static_rules_stay_under_the_limit() {
        let mut list = String::new();
        for index in 0..(MAX_STATIC_RULES + 50) {
            list.push_str(&format!("/pub{index}/*\n"));
        }
        list.push_str("@@/pub1/*$image\n");
        let conversion = convert([list.as_str()]);
        assert_eq!(conversion.rule_count(), MAX_STATIC_RULES);
        assert!(conversion.stats.truncated > 50);
        // Les exceptions passent avant les blocages.
        assert_eq!(conversion.allow.len(), 1);
        let ids: HashSet<u32> = conversion.block.iter().map(|r| r.id).collect();
        assert_eq!(ids.len(), conversion.block.len());
    }

    #[test]
    fn dynamic_rules_follow_the_privacy_settings() {
        let privacy = PrivacyConfig { block_third_party_cookies: true, block_third_party_scripts: true, ..PrivacyConfig::default() };
        let rules = dynamic_rules(&["www.Exemple.fr".into(), "autre.fr".into()], &privacy);
        let ids: Vec<u32> = rules.iter().map(|r| r.id).collect();
        assert_eq!(ids, [ID_HEADERS, ID_THIRD_PARTY_COOKIES, ID_REFERRER, ID_BEACONS, ID_THIRD_PARTY_SCRIPTS, ID_SITE_EXCEPTIONS]);
        let exception = rules.last().unwrap();
        assert_eq!(exception.condition.request_domains, ["autre.fr", "exemple.fr"]);
        assert_eq!(json(exception)["action"], serde_json::json!({ "type": "allowAllRequests" }));
        assert_eq!(
            json(&rules[0])["action"],
            serde_json::json!({ "type": "modifyHeaders", "requestHeaders": [
                { "header": "Sec-GPC", "operation": "set", "value": "1" },
                { "header": "DNT", "operation": "set", "value": "1" }
            ] })
        );
        assert!(DYNAMIC_BLOCK_IDS.contains(&ID_BEACONS) && !DYNAMIC_BLOCK_IDS.contains(&ID_SITE_EXCEPTIONS));
        // Cookies tiers : jamais retirés d'une page principale (arrivée sur
        // un site depuis un autre, retour d'une connexion).
        let cookies = rules.iter().find(|r| r.id == ID_THIRD_PARTY_COOKIES).unwrap();
        assert!(!cookies.condition.resource_types.contains(&"main_frame"));
        assert!(cookies.condition.resource_types.contains(&"sub_frame"));
        let none = dynamic_rules(&[], &PrivacyConfig { send_gpc: false, send_dnt: false, strict_referrer: false, block_beacons: false, ..PrivacyConfig::default() });
        assert!(none.is_empty());
    }

    #[test]
    fn sync_url_escapes_the_payload() {
        let url = sync_url(&payload(&[], true));
        assert_eq!(url, format!("chrome-extension://{EXTENSION_ID}/sync.html#%7B%22regles%22%3A%5B%5D%2C%22listes%22%3Atrue%7D"));
    }

    #[test]
    fn extension_id_comes_from_the_key() {
        use base64::Engine as _;
        use sha2::Digest as _;
        let der = base64::engine::general_purpose::STANDARD.decode(EXTENSION_KEY).unwrap();
        let digest = sha2::Sha256::digest(&der);
        let id: String = digest[..16]
            .iter()
            .flat_map(|byte| [byte >> 4, byte & 0x0f])
            .map(|nibble| char::from(b'a' + nibble))
            .collect();
        assert_eq!(id, EXTENSION_ID);
    }

    #[test]
    fn unchanged_lists_are_not_converted_again() {
        let base = std::env::temp_dir().join(format!("titanfox-conversion-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let first = convert_and_write(&base, "v1", &["", "||pub.example^"]).unwrap();
        // Le bilan vient du fichier : la conversion n'a pas été refaite.
        let memo = base.join(LAST_CONVERSION);
        let marked = fs::read_to_string(&memo).unwrap().replace("\"unsupported\":0", "\"unsupported\":77");
        fs::write(&memo, marked).unwrap();
        let again = convert_and_write(&base, "v1", &["", "||pub.example^"]).unwrap();
        assert_eq!((&again.0, &again.1, again.2.unsupported), (&first.0, &first.1, 77));
        // Autre programme, autres listes ou dossier disparu : refaite.
        assert_eq!(convert_and_write(&base, "v2", &["", "||pub.example^"]).unwrap().2.unsupported, 0);
        assert_ne!(convert_and_write(&base, "v2", &["", "||autre.example^"]).unwrap().1, first.1);
        let last = convert_and_write(&base, "v2", &["", "||pub.example^"]).unwrap();
        fs::remove_dir_all(&last.0).unwrap();
        assert!(convert_and_write(&base, "v2", &["", "||pub.example^"]).unwrap().0.join("manifest.json").is_file());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn extension_is_written_once_per_version() {
        let base = std::env::temp_dir().join(format!("titanfox-dnr-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let conversion = convert(["||ads.example^\n"]);
        let (folder, hash) = write_extension(&base, &conversion).unwrap();
        assert_eq!(folder, base.join(&hash));
        let manifest: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(folder.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["manifest_version"], 3);
        assert_eq!(manifest["declarative_net_request"]["rule_resources"][0]["id"], BLOCK_RULESET);
        let rules: Vec<serde_json::Value> =
            serde_json::from_str(&fs::read_to_string(folder.join("regles/blocage.json")).unwrap()).unwrap();
        assert_eq!(rules.len(), conversion.block.len());
        // Même contenu : même dossier ; contenu différent : autre dossier.
        assert_eq!(write_extension(&base, &conversion).unwrap().1, hash);
        assert_eq!(write_extension(&base, &Conversion::default()).unwrap().1, empty_extension_fingerprint());
        let (other, other_hash) = write_extension(&base, &convert(["||pub.example^\n"])).unwrap();
        assert_ne!(other_hash, hash);
        remove_old_versions(&base, &other_hash, Duration::ZERO);
        assert!(!folder.exists() && other.exists());
        // Aucun nom de fichier ne commence par « _ » (réservé par Chromium).
        assert!(extension_files(&conversion).iter().all(|(path, _)| !path.split('/').any(|part| part.starts_with('_'))));
        fs::remove_dir_all(base).unwrap();
    }
}

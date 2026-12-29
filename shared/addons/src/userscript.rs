//! Scripts utilisateur (`.user.js`, Greasemonkey et Tampermonkey), changés en
//! addons de TitanFox.
//!
//! [`prepare`] lit les métadonnées, télécharge les bibliothèques (`@require`)
//! et donne de quoi montrer à l'utilisateur ce que le script demande
//! ([`Draft`]) ; [`Draft::install`] ne fait que poser les fichiers. Les
//! bibliothèques sont donc figées : ce qui a été montré est ce qui tourne, et
//! leur empreinte est gardée dans `userscript.json`.
//!
//! Ce que le script reçoit (`assets/userscript.js`) passe par l'objet `titan` :
//! mêmes limites et mêmes contrôles que pour un addon. Ce qui n'est pas pris
//! en charge est dit dans [`Draft::warnings`], jamais ignoré en silence.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use url::Url;

use crate::{Addon, install, js, pattern, user_dir};

const PRELUDE: &str = include_str!("../assets/userscript.js");
/// Script d'origine, gardé tel quel dans le dossier de l'addon.
const SOURCE_FILE: &str = "script.user.js";
/// D'où vient le script, et l'empreinte de chacun de ses fichiers.
const RECORD_FILE: &str = "userscript.json";
/// Fichier exécuté : fonctions de l'API, bibliothèques, puis le script.
const PAGE_FILE: &str = "page.js";

const MAX_SCRIPT: u64 = 2 * 1024 * 1024;
/// Script et bibliothèques ensemble.
const MAX_TOTAL: usize = 4 * 1024 * 1024 - 64 * 1024;
const MAX_REQUIRES: usize = 20;
const MAX_LIST: usize = 200;

/// Fichier téléchargé, avec son empreinte.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Library {
    pub url: String,
    pub sha256: String,
    pub bytes: usize,
}

/// Provenance d'un script installé.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Record {
    /// Adresse d'où il a été installé ; vide : un fichier.
    pub source: String,
    pub sha256: String,
    pub requires: Vec<Library>,
}

/// Script prêt à être installé : ce que l'utilisateur doit voir avant.
#[derive(Clone, Debug)]
pub struct Draft {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub author: String,
    pub homepage: String,
    /// Sites visés et exclus, au format des addons.
    pub matches: Vec<String>,
    pub exclude: Vec<String>,
    /// Il vise tout le web.
    pub all_sites: bool,
    /// Domaines que `GM_xmlhttpRequest` pourra joindre (sous-domaines compris).
    pub connect: Vec<String>,
    /// Fonctions demandées, à dire en clair à l'utilisateur.
    pub storage: bool,
    pub styles: bool,
    /// Il agit aussi dans les cadres des pages.
    pub frames: bool,
    pub record: Record,
    /// Ce qui ne marchera pas comme dans Tampermonkey.
    pub warnings: Vec<String>,
    /// Le script tel quel.
    pub code: String,
    manifest: String,
    page: String,
}

impl Draft {
    /// Version déjà installée du même script, que celle-ci remplacera.
    pub fn replaces(&self, data_dir: &Path) -> Option<String> {
        Addon::read(&user_dir(data_dir).join(&self.id)).ok().map(|addon| addon.manifest.version)
    }

    /// Pose les fichiers dans le profil. Les données déjà gardées par le même
    /// script (`GM_setValue`) restent.
    pub fn install(&self, data_dir: &Path) -> Result<Addon> {
        let files = vec![
            (PathBuf::from("addon.json"), self.manifest.clone().into_bytes()),
            (PathBuf::from(PAGE_FILE), self.page.clone().into_bytes()),
            (PathBuf::from(SOURCE_FILE), self.code.clone().into_bytes()),
            (PathBuf::from(RECORD_FILE), serde_json::to_vec_pretty(&self.record)?),
        ];
        install::place_user(data_dir, files)
    }
}

/// Provenance de l'addon s'il vient d'un script utilisateur.
pub fn record(addon: &Addon) -> Option<Record> {
    let text = fs::read_to_string(addon.folder.as_ref()?.join(RECORD_FILE)).ok()?;
    serde_json::from_str(&text).ok()
}

/// L'adresse est-elle celle d'un script à installer ? (Une page qui en
/// affiche le code peut finir pareil : voir [`is_script`].)
pub fn is_script_url(url: &str) -> bool {
    Url::parse(url).is_ok_and(|url| matches!(url.scheme(), "https" | "http") && url.path().ends_with(".user.js"))
}

/// Le texte est-il un script utilisateur, et non une page web qui le montre ?
pub fn is_script(text: &str) -> bool {
    !text.trim_start().starts_with('<') && header(text).is_some()
}

/// Télécharge un script (bloquant). En https, sauf sur cet appareil.
pub fn download(url: &str) -> Result<String> {
    let bytes = fetch(url, MAX_SCRIPT)?;
    String::from_utf8(bytes).context("le script n'est pas un texte UTF-8")
}

fn fetch(address: &str, limit: u64) -> Result<Vec<u8>> {
    let url = Url::parse(address).with_context(|| format!("adresse illisible : {address}"))?;
    let local = url.scheme() == "http" && matches!(url.host_str(), Some("localhost" | "127.0.0.1"));
    if url.scheme() != "https" && !local {
        bail!("{address} : https obligatoire");
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(30)))
        // Redirections comprises.
        .https_only(!local)
        .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent.get(url.as_str()).call().with_context(|| format!("{address} injoignable"))?;
    response.body_mut().with_config().limit(limit).read_to_vec().with_context(|| format!("{address} illisible ou trop volumineux"))
}

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Lignes `// @clé valeur` du bloc `==UserScript==`.
fn header(text: &str) -> Option<Vec<(String, String)>> {
    let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim);
    let comment = |line: &str| line.strip_prefix("//").map(|rest| rest.trim().to_owned());
    lines.find(|line| comment(line).is_some_and(|text| text == "==UserScript=="))?;
    let mut found = Vec::new();
    for line in lines {
        let Some(line) = comment(line) else { continue };
        if line == "==/UserScript==" {
            return Some(found);
        }
        if let Some(entry) = line.strip_prefix('@') {
            let (key, value) = entry.split_once(char::is_whitespace).unwrap_or((entry, ""));
            found.push((key.to_owned(), value.trim().to_owned()));
        }
    }
    None
}

struct Metadata(Vec<(String, String)>);

impl Metadata {
    fn all<'a>(&'a self, keys: &'a [&str]) -> impl Iterator<Item = &'a str> {
        self.0.iter().filter(move |(key, value)| keys.contains(&key.as_str()) && !value.is_empty()).map(|(_, value)| value.as_str())
    }

    fn first(&self, keys: &[&str]) -> &str {
        keys.iter().find_map(|key| self.0.iter().find(|(name, value)| name == key && !value.is_empty())).map_or("", |(_, value)| value)
    }

    fn has(&self, key: &str) -> bool {
        self.0.iter().any(|(name, _)| name == key)
    }
}

/// Texte affichable d'une métadonnée : une ligne, bornée, sans marque de
/// direction qui en déguiserait la lecture.
fn shown(text: &str, max: usize) -> String {
    let hidden = |c: &char| c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}');
    text.chars().filter(|c| !hidden(c)).take(max).collect::<String>().trim().to_owned()
}

/// Adresse de `@match`, écrite comme celles des addons ; `None` : pas une
/// adresse web, ou une forme qui n'existe pas ici.
fn from_match(text: &str) -> Option<String> {
    if text == "<all_urls>" || text == "*" {
        return Some("<all_urls>".into());
    }
    let (scheme, rest) = text.split_once("://")?;
    let scheme = match scheme {
        "http*" | "*" => "*",
        "http" | "https" => scheme,
        _ => return None,
    };
    let at = rest.find('/')?;
    let (host, path) = rest.split_at(at);
    let pattern = format!("{scheme}://{}{path}", host.to_ascii_lowercase());
    if matches!(pattern.as_str(), "*://*/*") {
        return Some("<all_urls>".into());
    }
    pattern::check(&pattern).ok().map(|()| pattern)
}

/// `@include` et `@exclude` : les formes simples, qui disent clairement un
/// domaine. Ni expression régulière, ni étoile au milieu du domaine : elles
/// toucheraient d'autres sites que ceux qu'on montrerait.
fn from_include(text: &str) -> Option<String> {
    if text.starts_with('/') && text.len() > 1 {
        return None;
    }
    if matches!(text, "*" | "http://*" | "https://*" | "http*://*" | "*://*" | "http*") {
        return Some(match text {
            "http://*" => "http://*/*".into(),
            "https://*" => "https://*/*".into(),
            _ => "<all_urls>".into(),
        });
    }
    // « *.exemple.fr/* » : tous les protocoles.
    let text = if text.contains("://") { text.to_owned() } else { format!("*://{text}") };
    // « https://exemple.fr* » désignerait aussi « exemple.fr.ailleurs.com ».
    let (scheme, rest) = text.split_once("://")?;
    let text = match rest.strip_suffix('*') {
        Some(host) if !rest.contains('/') && !host.is_empty() => format!("{scheme}://{host}/*"),
        _ if !rest.contains('/') => format!("{scheme}://{rest}/"),
        _ => text.clone(),
    };
    from_match(&text)
}

/// Domaine de `@connect`, à donner à `hosts` ; `None` : refusé.
fn from_connect(text: &str) -> Option<String> {
    let host = text.trim_start_matches("*.").to_ascii_lowercase();
    // Ni adresse IP, ni nom du réseau local : une page y atteindrait la box.
    let named = host.rsplit('.').next().is_some_and(|last| last.len() >= 2 && last.chars().all(|c| c.is_ascii_alphabetic()));
    let valid = host.contains('.') && named && !host.ends_with(".local") && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));
    valid.then(|| format!("*.{host}"))
}

/// Identifiant de l'addon : stable d'une version à l'autre du même script
/// (nom et espace de noms, comme dans Tampermonkey).
fn identifier(name: &str, namespace: &str) -> String {
    let mut slug = String::new();
    for c in name.to_lowercase().chars() {
        match c {
            c if c.is_ascii_alphanumeric() => slug.push(c),
            _ if !slug.ends_with('-') && !slug.is_empty() => slug.push('-'),
            _ => {},
        }
    }
    let slug: String = slug.chars().take(40).collect();
    let slug = slug.trim_matches('-');
    let mark = &digest(format!("{namespace}\n{name}").as_bytes())[..10];
    if slug.is_empty() { format!("script-{mark}") } else { format!("script-{slug}-{mark}") }
}

fn storage_grant(name: &str) -> bool {
    ["getValue", "setValue", "deleteValue", "listValues"].contains(&name)
}

/// Fichier exécuté. Le modèle est découpé une fois : une marque dans le nom du
/// script ou dans son code n'est pas remplacée.
fn assemble(info: &str, stored: bool, body: &str) -> Result<String> {
    let (start, rest) = PRELUDE.split_once("__INFO__").context("modèle abîmé")?;
    let (middle, rest) = rest.split_once("__STORED__").context("modèle abîmé")?;
    let (before, after) = rest.split_once("/* __SCRIPT__ */").context("modèle abîmé")?;
    Ok(format!("{start}{info}{middle}{stored}{before}\n{body}\n{after}"))
}

/// Prépare l'installation (bloquant : télécharge les `@require`). `source` :
/// adresse du script, vide pour un fichier.
pub fn prepare(code: &str, source: &str) -> Result<Draft> {
    prepare_with(code, source, |url| fetch(url, MAX_TOTAL as u64))
}

fn prepare_with(code: &str, source: &str, fetch: impl Fn(&str) -> Result<Vec<u8>>) -> Result<Draft> {
    if code.len() as u64 > MAX_SCRIPT {
        bail!("script trop volumineux");
    }
    if !is_script(code) {
        bail!("ce n'est pas un script utilisateur (bloc « ==UserScript== » absent)");
    }
    let code = code.trim_start_matches('\u{feff}');
    let meta = Metadata(header(code).unwrap_or_default());
    let mut warnings = Vec::new();

    let raw_name = meta.first(&["name"]);
    let name = shown(meta.first(&["name:fr", "name:fr-FR", "name"]), 100);
    if name.is_empty() || raw_name.is_empty() {
        bail!("le script n'a pas de nom (« @name »)");
    }
    let version: String = meta.first(&["version"]).chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')).take(40).collect();

    // --- Sites -------------------------------------------------------------
    let mut convert = |keys: &[&str], excluded: bool| {
        let mut found: Vec<String> = Vec::new();
        for (key, value) in meta.0.iter().filter(|(key, value)| keys.contains(&key.as_str()) && !value.is_empty()) {
            let pattern = if key.ends_with("match") { from_match(value) } else { from_include(value) };
            match pattern {
                Some(pattern) if !found.contains(&pattern) => found.push(pattern),
                Some(_) => {},
                None if excluded => warnings.push(format!("Exclusion ignorée, forme non prise en charge : {}. Le script agira aussi là.", shown(value, 200))),
                None => warnings.push(format!("Adresse ignorée, forme non prise en charge : {}", shown(value, 200))),
            }
        }
        found
    };
    let matches = convert(&["match", "include"], false);
    let exclude = convert(&["exclude", "exclude-match"], true);
    if matches.is_empty() {
        if meta.has("match") || meta.has("include") {
            bail!("aucune adresse visée par ce script n'est prise en charge (expressions régulières, domaines à étoile)");
        }
        bail!("le script ne dit pas sur quels sites il agit (« @match »)");
    }
    if matches.len() > MAX_LIST || exclude.len() > MAX_LIST {
        bail!("trop d'adresses ({MAX_LIST} au plus)");
    }
    let all_sites = matches.iter().any(|text| text == "<all_urls>" || pattern::host_of(text).is_none());

    // --- Moment ------------------------------------------------------------
    let run_at = match meta.first(&["run-at"]) {
        "document-start" => "start",
        // Greasemonkey et Tampermonkey n'attendent pas les images.
        "" | "document-idle" | "document-end" | "document-body" => "ready",
        other => bail!("« @run-at {} » n'est pas pris en charge", shown(other, 40)),
    };

    // --- Permissions -------------------------------------------------------
    let (mut storage, mut sync_storage, mut request, mut styles) = (false, false, false, false);
    let mut unknown = Vec::new();
    for grant in meta.all(&["grant"]) {
        let function = grant.strip_prefix("GM_").or_else(|| grant.strip_prefix("GM."));
        match function {
            _ if matches!(grant, "none" | "unsafeWindow" | "GM_info" | "GM.info" | "GM_log" | "GM.log") => {},
            Some("addStyle") => styles = true,
            Some("xmlhttpRequest" | "xmlHttpRequest") => request = true,
            Some(name) if storage_grant(name) => {
                storage = true;
                sync_storage |= grant.starts_with("GM_");
            },
            _ => unknown.push(shown(grant, 60)),
        }
    }
    if !unknown.is_empty() {
        warnings.push(format!("Fonctions absentes de TitanFox : {}. Le script risque de ne pas marcher.", unknown.join(", ")));
    }
    let mut connect: Vec<String> = Vec::new();
    for value in meta.all(&["connect"]).filter(|_| request) {
        let hosts = match value {
            // « self » : les sites visés.
            "self" => matches.iter().filter_map(|text| pattern::host_of(text)).collect(),
            value => vec![value.to_owned()],
        };
        for host in hosts {
            match from_connect(&host) {
                Some(host) if !connect.contains(&host) => connect.push(host),
                Some(_) => {},
                None => warnings.push(format!("« @connect {} » ignoré : seuls des noms de domaine sont acceptés.", shown(value, 80))),
            }
        }
    }
    if request && connect.is_empty() {
        warnings.push("GM_xmlhttpRequest sera toujours refusé : le script ne nomme aucun domaine à joindre (« @connect »).".into());
    }
    if meta.has("resource") {
        warnings.push("« @resource » n'est pas pris en charge.".into());
    }
    // Dans un cadre, un addon ne parle pas au navigateur.
    let frames = !meta.has("noframes") && !storage && !request;

    // --- Bibliothèques -----------------------------------------------------
    let requires: Vec<&str> = meta.all(&["require"]).collect();
    if requires.len() > MAX_REQUIRES {
        bail!("trop de bibliothèques (« @require », {MAX_REQUIRES} au plus)");
    }
    let (mut libraries, mut bodies, mut total) = (Vec::new(), Vec::new(), code.len());
    for address in requires {
        let url = Url::parse(address).ok().or_else(|| Url::parse(source).ok()?.join(address).ok()).with_context(|| format!("« @require » illisible : {}", shown(address, 200)))?;
        if url.scheme() != "https" {
            bail!("« @require {} » : https obligatoire", shown(address, 200));
        }
        let bytes = fetch(url.as_str())?;
        total += bytes.len();
        if total > MAX_TOTAL {
            bail!("script et bibliothèques trop volumineux (4 Mo au plus)");
        }
        let sha256 = digest(&bytes);
        // « #sha256=… » : empreinte voulue par l'auteur du script.
        if let Some(wanted) = url.fragment().and_then(|f| f.split([',', ';', '&']).find_map(|part| part.trim().strip_prefix("sha256=").or_else(|| part.trim().strip_prefix("sha256-")))) {
            let hexadecimal = wanted.len() == 64 && wanted.chars().all(|c| c.is_ascii_hexdigit());
            if hexadecimal && !wanted.eq_ignore_ascii_case(&sha256) {
                bail!("{} ne correspond pas à l'empreinte donnée par le script", shown(address, 200));
            }
        }
        let text = String::from_utf8(bytes).with_context(|| format!("{} n'est pas un texte UTF-8", shown(address, 200)))?;
        libraries.push(Library { url: url.to_string(), sha256, bytes: text.len() });
        bodies.push(text);
    }

    // --- Addon -------------------------------------------------------------
    let id = identifier(raw_name, meta.first(&["namespace"]));
    let version = if version.is_empty() { "0".to_owned() } else { version };
    let description = shown(meta.first(&["description:fr", "description:fr-FR", "description"]), 500);
    let author = shown(meta.first(&["author"]), 100);
    let homepage = Some(meta.first(&["homepageURL", "homepage", "website", "namespace"])).filter(|url| url.starts_with("https://") || url.starts_with("http://")).unwrap_or_default().to_owned();
    let manifest = serde_json::to_string_pretty(&json!({
        "id": id, "name": name, "version": version, "description": description, "author": author, "homepage": homepage,
        "hosts": connect,
        "pages": [{ "matches": matches, "exclude": exclude, "js": [PAGE_FILE], "run_at": run_at, "frames": frames }],
    }))?;
    // Mêmes contrôles que pour un addon écrit à la main.
    crate::Manifest::parse(&manifest)?;
    let info = json!({
        "script": { "name": name, "version": version, "description": description, "author": author, "namespace": meta.first(&["namespace"]), "matches": matches, "excludes": exclude, "runAt": meta.first(&["run-at"]) },
        "scriptHandler": "TitanFox", "scriptWillUpdate": false,
    });
    // Tout partage la même portée : une bibliothèque définit `$` pour le script.
    let body = bodies.iter().map(String::as_str).chain([code]).collect::<Vec<_>>().join("\n;\n");
    let page = assemble(&js(&info), sync_storage, &body)?;

    Ok(Draft {
        id,
        name,
        version,
        description,
        author,
        homepage,
        matches,
        exclude,
        all_sites,
        connect,
        storage,
        styles,
        frames,
        record: Record { source: source.to_owned(), sha256: digest(code.as_bytes()), requires: libraries },
        warnings,
        code: code.to_owned(),
        manifest,
        page,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(lines: &str) -> String {
        let lines: Vec<String> = lines.lines().map(|line| format!("// @{}", line.trim())).filter(|line| line != "// @").collect();
        format!("// ==UserScript==\n{}\n// ==/UserScript==\nconsole.log('code du script');\n", lines.join("\n"))
    }

    fn none(_: &str) -> Result<Vec<u8>> {
        bail!("rien à télécharger")
    }

    fn draft(lines: &str) -> Result<Draft> {
        prepare_with(&script(lines), "https://scripts.test/a.user.js", none)
    }

    #[test]
    fn metadata_become_an_addon() {
        let draft = draft(
            "name        Sombre partout
             name:fr     Sombre partout !
             namespace   https://auteur.test
             version     1.2-beta (essai)
             description Essai
             author      Camille
             match       https://*.Exemple.fr/articles/*
             match       https://*.exemple.fr/articles/*
             exclude     https://exemple.fr/articles/prive*
             run-at      document-start
             grant       GM_addStyle
             grant       GM_getValue
             grant       GM_xmlhttpRequest
             connect     api.exemple.fr
             connect     192.168.1.1
             connect     *",
        )
        .unwrap();
        assert_eq!(draft.name, "Sombre partout !");
        assert_eq!(draft.version, "1.2-betaessai");
        assert!(draft.id.starts_with("script-sombre-partout-"), "{}", draft.id);
        assert_eq!(draft.matches, ["https://*.exemple.fr/articles/*"]);
        assert_eq!(draft.exclude, ["https://exemple.fr/articles/prive*"]);
        assert_eq!(draft.connect, ["*.api.exemple.fr"]);
        assert_eq!(draft.homepage, "https://auteur.test");
        assert!(!draft.all_sites && draft.storage && draft.styles && !draft.frames);
        // Une adresse IP et « tous les sites » : dits, pas accordés.
        assert_eq!(draft.warnings.iter().filter(|w| w.contains("@connect")).count(), 2, "{:?}", draft.warnings);
        let manifest = crate::Manifest::parse(&draft.manifest).unwrap();
        assert_eq!(manifest.pages[0].run_at.name(), "start");
        assert!(manifest.runs_on("https://www.exemple.fr/articles/1") && !manifest.runs_on("https://exemple.fr/articles/prive-2"));
        assert!(manifest.allows_host("api.exemple.fr") && !manifest.allows_host("exemple.fr") && !manifest.allows_host("192.168.1.1"));
        assert!(draft.page.contains("code du script") && draft.page.contains("const stored = true"));
        assert!(!draft.page.contains("__INFO__") && !draft.page.contains("__SCRIPT__"));
    }

    #[test]
    fn addresses_are_converted_without_widening() {
        for (text, expected) in [
            ("https://a.fr/*", Some("https://a.fr/*")),
            ("http*://*.a.fr/x", Some("*://*.a.fr/x")),
            ("*://*/*", Some("<all_urls>")),
            ("https://*/*", Some("https://*/*")),
            ("https://a.*/*", None),
            ("https://a.fr:8080/*", None),
            ("file:///*", None),
            ("https://a.fr", None),
        ] {
            assert_eq!(from_match(text).as_deref(), expected, "@match {text}");
        }
        for (text, expected) in [
            ("*", Some("<all_urls>")),
            ("http://*", Some("http://*/*")),
            ("https://a.fr/*", Some("https://a.fr/*")),
            // « a.fr.pirate.test » n'en est pas.
            ("https://a.fr*", Some("https://a.fr/*")),
            ("*.a.fr/*", Some("*://*.a.fr/*")),
            ("*a.fr/*", None),
            ("https://www.google.*/search*", None),
            ("/^https:\\/\\/a\\.fr/", None),
            ("https://a.tld/*", Some("https://a.tld/*")),
        ] {
            assert_eq!(from_include(text).as_deref(), expected, "@include {text}");
        }
    }

    #[test]
    fn what_is_missing_is_said() {
        assert!(draft("name X\nmatch https://a.fr/*").unwrap().warnings.is_empty());
        assert!(draft("match https://a.fr/*").is_err(), "sans nom");
        assert!(draft("name X").unwrap_err().to_string().contains("@match"));
        assert!(draft("name X\ninclude /.*/").is_err());
        assert!(draft("name X\nmatch https://a.fr/*\nrun-at context-menu").is_err());
        let warned = draft("name X\nmatch https://a.fr/*\ninclude /b/\nexclude /c/\ngrant GM_download\ngrant GM_xmlhttpRequest\nresource a b").unwrap();
        for word in ["/b/", "agira aussi là", "GM_download", "@connect", "@resource"] {
            assert!(warned.warnings.iter().any(|w| w.contains(word)), "{word} : {:?}", warned.warnings);
        }
        assert!(draft("name X\nmatch *://*/*").unwrap().all_sites);
        // Une page web qui montre le code n'est pas le script.
        assert!(!is_script("<!doctype html><pre>// ==UserScript==\n// @name X\n// ==/UserScript==</pre>"));
        assert!(is_script_url("https://a.fr/x/y.user.js?v=2") && !is_script_url("https://a.fr/y.js") && !is_script_url("file:///y.user.js"));
    }

    #[test]
    fn names_cannot_disguise_themselves() {
        let draft = draft("name Banque\u{202E}elliec\u{200B}\nmatch https://a.fr/*").unwrap();
        assert_eq!(draft.name, "Banqueelliec");
        // Même nom, autre auteur : un autre script.
        assert_ne!(identifier("X", "a"), identifier("X", "b"));
        assert_eq!(identifier("Écran", "a"), identifier("Écran", "a"));
        assert!(crate::Manifest::parse(&self::draft("name 日本語\nmatch https://a.fr/*").unwrap().manifest).is_ok());
    }

    #[test]
    fn libraries_are_pinned() {
        let library = b"window.lib = 1;".to_vec();
        let print = digest(&library);
        let fetch = |url: &str| if url.starts_with("https://cdn.test/lib.js") { Ok(library.clone()) } else { bail!("absent") };
        let with = |require: &str| prepare_with(&script(&format!("name X\nmatch https://a.fr/*\nrequire {require}")), "https://scripts.test/a.user.js", fetch);
        let draft = with("https://cdn.test/lib.js").unwrap();
        assert_eq!(draft.record.requires, [Library { url: "https://cdn.test/lib.js".into(), sha256: print.clone(), bytes: 15 }]);
        assert!(draft.page.find("window.lib").unwrap() < draft.page.find("code du script").unwrap());
        assert!(with(&format!("https://cdn.test/lib.js#sha256={print}")).is_ok());
        assert!(with(&format!("https://cdn.test/lib.js#sha256={}", "0".repeat(64))).is_err());
        assert!(with("http://cdn.test/lib.js").is_err());
        assert!(with("https://cdn.test/autre.js").is_err());
    }

    #[test]
    fn a_draft_installs_as_an_addon_and_keeps_its_data() {
        let data = std::env::temp_dir().join(format!("titanfox-userscript-{}", crate::secret()));
        let first = draft("name X\nversion 1\nmatch https://a.fr/*").unwrap();
        assert_eq!(first.replaces(&data), None);
        let addon = first.install(&data).unwrap();
        assert_eq!(addon.origin, crate::Origin::User);
        assert!(addon.removable());
        assert_eq!(record(&addon).unwrap().source, "https://scripts.test/a.user.js");
        crate::Storage::new(&data).set(addon.id(), "a", json!(1)).unwrap();
        let second = draft("name X\nversion 2\nmatch https://a.fr/*").unwrap();
        assert_eq!(second.replaces(&data).as_deref(), Some("1"));
        let addon = second.install(&data).unwrap();
        assert_eq!(addon.manifest.version, "2");
        assert_eq!(crate::Storage::new(&data).get(addon.id(), "a"), json!(1));
        assert!(crate::load(&data).0.iter().any(|other| other.id() == addon.id()));
        fs::remove_dir_all(data).unwrap();
    }
}

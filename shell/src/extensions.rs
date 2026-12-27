//! Extensions des moteurs WebView2 et WebKit (macOS 15.4) : installation depuis le Chrome Web Store ou
//! depuis un fichier/dossier local, liste, activation et suppression.
//!
//! Le moteur charge les extensions décompressées de `<profil>/extensions/<id>/`
//! (un `manifest.json` par sous-dossier). Les extensions désactivées sont
//! rangées dans `<profil>/extensions-disabled/<id>/`. Les installations sont
//! préparées dans `<profil>/extensions-staging/` (jamais lu par le moteur),
//! puis mises en place par renommage.

use std::collections::HashMap;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use base64::Engine as _;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Extensions actives, chargées par le moteur.
const ENABLED_DIR: &str = "extensions";
/// Extensions désactivées, ignorées par le moteur.
const DISABLED_DIR: &str = "extensions-disabled";
/// Dossiers de travail des installations et suppressions.
const STAGING_DIR: &str = "extensions-staging";
/// Version de Chromium annoncée au Chrome Web Store.
const CHROME_VERSION: &str = "145.0.0.0";
const CHROME_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
     (KHTML, like Gecko) Chrome/145.0.0.0 Safari/537.36";
/// Taille maximale d'un CRX téléchargé.
const MAX_CRX_BYTES: u64 = 256 * 1024 * 1024;
/// Taille maximale d'une extension décompressée (protection « zip bomb »).
const MAX_UNPACKED_BYTES: u64 = 1024 * 1024 * 1024;
/// Nombre maximal d'entrées d'une archive.
const MAX_ENTRIES: usize = 100_000;
/// Taille maximale d'un fichier d'icône lu.
const MAX_ICON_FILE_BYTES: u64 = 8 * 1024 * 1024;
/// Côté maximal de l'icône renvoyée, en pixels.
const MAX_ICON_SIZE: u32 = 128;
/// Longueur maximale d'un nom de dossier d'extension.
const MAX_NAME_LEN: usize = 64;

/// Une extension installée dans le profil.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionInfo {
    /// Nom du dossier : identifiant du Chrome Web Store (32 lettres a-p) ou
    /// nom libre pour une extension installée depuis un dossier local.
    pub id: String,
    /// Nom affiché (messages `__MSG_…__` résolus).
    pub name: String,
    pub version: String,
    /// Description (messages `__MSG_…__` résolus).
    pub description: String,
    /// `true` si l'extension est dans `extensions/`, `false` dans `extensions-disabled/`.
    pub enabled: bool,
    /// Plus grande icône du manifest d'au plus 128 px, en PNG.
    pub icon_png: Option<Vec<u8>>,
    /// Version du format de manifest (2 ou 3 ; 0 si absente).
    pub manifest_version: u32,
    /// Dossier de l'extension.
    pub path: PathBuf,
    /// Page du Chrome Web Store, si l'identifiant en vient.
    pub store_url: Option<String>,
    /// Chemin relatif du popup (`action.default_popup` / `browser_action.default_popup`), s'il existe.
    pub popup_path: Option<String>,
    /// Chemin relatif de la page d'options (`options_ui.page` / `options_page`), s'il existe.
    pub options_path: Option<String>,
}

/// Schéma des pages d'extension annoncé au shell (comme Chrome et WebView2).
const CHROME_EXTENSION_SCHEME: &str = "chrome-extension://";
/// Schéma des pages d'extension de WebKit (macOS).
const WEBKIT_EXTENSION_SCHEME: &str = "webkit-extension://";

/// Identifiant d'exécution d'une extension avec WebKit (macOS) : celui du
/// Chrome Web Store tel quel, sinon un identifiant de même forme tiré du nom
/// du dossier. Il ne change pas d'un lancement à l'autre (les données de
/// l'extension sont rangées sous ce nom) et sert d'hôte à ses pages.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn runtime_id(folder: &str) -> String {
    if is_store_id(folder) { folder.to_owned() } else { id_from_hash(&Sha256::digest(folder.as_bytes())) }
}

/// Adresse d'une page d'extension pour WebKit : `chrome-extension://<id>/…`
/// (adresses construites par le shell) devient `webkit-extension://<id>/…`.
/// `None` pour toute autre adresse.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn webkit_extension_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix(CHROME_EXTENSION_SCHEME)?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (!host.is_empty() && host.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()))
        .then(|| format!("{WEBKIT_EXTENSION_SCHEME}{rest}"))
}

/// Complément ajouté aux extensions pour WebKit, dans leur dossier.
const COMPAT_FILE: &str = "titanfox-compat.js";

/// Nouveautés de Chrome que WebKit n'a pas encore et dont se servent les
/// extensions du Chrome Web Store : sans `Symbol.dispose` (Chrome 134),
/// Bitwarden ne propose jamais le mot de passe. Sans effet si le moteur les a.
const COMPAT_JS: &str = "/* titanfox-compat */ for (const name of [\"dispose\", \"asyncDispose\"]) \
     if (!Symbol[name]) Object.defineProperty(Symbol, name, { value: Symbol(\"Symbol.\" + name) });\n";

/// Prépare une extension pour WebKit : [`COMPAT_JS`] passe avant son propre
/// code dans son fond, ses pages et ses scripts de contenu. Sans effet sur
/// une extension déjà préparée ; à refaire quand elle change de version.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn prepare_for_webkit(dir: &Path) -> Result<()> {
    let write = |path: &Path, content: &[u8]| {
        fs::write(path, content).with_context(|| format!("{} : écriture impossible", path.display()))
    };
    write(&dir.join(COMPAT_FILE), COMPAT_JS.as_bytes())?;
    for page in html_files(dir) {
        // Page dans un autre codage : laissée telle quelle.
        let Ok(html) = fs::read_to_string(&page) else { continue };
        if let Some(html) = compat_html(&html) {
            write(&page, html.as_bytes())?;
        }
    }

    let path = dir.join("manifest.json");
    let mut manifest = parse_json_lenient(&fs::read(&path).context("manifest.json illisible")?)?;
    let mut changed = false;
    if let Some(background) = manifest.get_mut("background") {
        let module = background.get("type").and_then(Value::as_str) == Some("module");
        if let Some(worker) = background.get("service_worker").and_then(Value::as_str) {
            let worker = dir.join(worker.trim_start_matches('/'));
            // Chemin du manifeste : il ne sort pas du dossier de l'extension.
            if worker.components().all(|part| part != std::path::Component::ParentDir)
                && let Ok(script) = fs::read_to_string(&worker)
                && let Some(script) = compat_worker(&script, module)
            {
                write(&worker, script.as_bytes())?;
            }
        }
        changed |= compat_first(background.get_mut("scripts"));
    }
    for script in manifest.get_mut("content_scripts").and_then(Value::as_array_mut).into_iter().flatten() {
        // Dans le monde de la page, ce serait le site qu'on modifierait.
        if script.get("world").and_then(Value::as_str) != Some("MAIN") {
            changed |= compat_first(script.get_mut("js"));
        }
    }
    if changed {
        write(&path, &serde_json::to_vec_pretty(&manifest)?)?;
    }
    Ok(())
}

/// Place [`COMPAT_FILE`] en tête d'une liste de scripts du manifeste ; vrai si
/// la liste a changé.
fn compat_first(scripts: Option<&mut Value>) -> bool {
    let Some(scripts) = scripts.and_then(Value::as_array_mut) else { return false };
    if scripts.is_empty() || scripts.iter().any(|script| script == COMPAT_FILE) {
        return false;
    }
    scripts.insert(0, COMPAT_FILE.into());
    true
}

/// Script de fond avec le complément en tête ; `None` s'il y est déjà.
fn compat_worker(script: &str, module: bool) -> Option<String> {
    let script = script.trim_start_matches('\u{feff}');
    if script.contains("titanfox-compat") {
        return None;
    }
    if module {
        // Les modules importés s'exécutent d'abord : le complément doit en être le premier.
        return Some(format!("import \"/{COMPAT_FILE}\";\n{script}"));
    }
    // Un script en mode strict le reste : la directive doit venir en premier.
    let strict = ["\"use strict\"", "'use strict'"].iter().any(|directive| script.trim_start().starts_with(directive));
    Some(format!("{}{COMPAT_JS}{script}", if strict { "\"use strict\";" } else { "" }))
}

/// Page avec le complément avant ses scripts ; `None` s'il y est déjà.
fn compat_html(html: &str) -> Option<String> {
    if html.contains(COMPAT_FILE) {
        return None;
    }
    let lower = html.to_ascii_lowercase();
    // Fin de la première balise `name` (`<head>`, et non `<header>`).
    let after = |name: &str| {
        let start = lower.match_indices(name).map(|(at, _)| at + name.len()).find(|&end| {
            lower[end..].starts_with(|c: char| c == '>' || c.is_ascii_whitespace())
        })?;
        Some(start + lower[start..].find('>')? + 1)
    };
    let at = after("<head").or_else(|| after("<html")).or_else(|| after("<!doctype")).unwrap_or(0);
    Some(format!("{}<script src=\"/{COMPAT_FILE}\"></script>{}", &html[..at], &html[at..]))
}

/// Pages HTML d'une extension (sans suivre les liens symboliques).
fn html_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else { continue };
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
            } else if kind.is_file()
                && path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
            {
                found.push(path);
            }
        }
    }
    found
}

/// Identifiant d'exécution d'une adresse de page d'extension (l'un ou
/// l'autre schéma).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn extension_url_id(url: &str) -> Option<&str> {
    let rest = url.strip_prefix(CHROME_EXTENSION_SCHEME).or_else(|| url.strip_prefix(WEBKIT_EXTENSION_SCHEME))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    (!host.is_empty()).then_some(host)
}

/// Vrai pour un identifiant du Chrome Web Store : exactement 32 lettres de `a` à `p`.
pub(crate) fn is_store_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| (b'a'..=b'p').contains(&b))
}

/// Identifiant d'une page du Chrome Web Store :
/// `https://chromewebstore.google.com/detail/<slug>/<id>`,
/// `https://chromewebstore.google.com/detail/<id>`, ancienne forme
/// `https://chrome.google.com/webstore/detail/<slug>/<id>` (avec ou sans
/// `?hl=…` ou `#…`, schéma facultatif), ou l'identifiant seul (32 caractères a-p).
pub fn store_id(input: &str) -> Option<String> {
    let input = input.trim();
    if is_store_id(input) {
        return Some(input.to_owned());
    }
    let with_scheme = if input.contains("://") { input.to_owned() } else { format!("https://{input}") };
    let url = url::Url::parse(&with_scheme).ok()?;
    if !matches!(url.scheme(), "https" | "http") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    let segments: Vec<&str> = url.path_segments()?.filter(|segment| !segment.is_empty()).collect();
    let rest = match (host.as_str(), segments.as_slice()) {
        ("chromewebstore.google.com", ["detail", rest @ ..]) => rest,
        ("chrome.google.com", ["webstore", "detail", rest @ ..]) => rest,
        _ => return None,
    };
    match rest {
        [id] | [_, id] if is_store_id(id) => Some((*id).to_owned()),
        _ => None,
    }
}

/// Identifiant d'extension tiré d'une URL de téléchargement CRX interceptée
/// par WebView2 (ex. quand on clique le bouton « Ajouter à Chrome » du Store,
/// que WebView2 redirige vers `permanently-removed.invalid` ou `clients2.google.com`).
pub fn store_id_from_crx_download_url(input: &str) -> Option<String> {
    let url = url::Url::parse(input.trim()).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    if host != "permanently-removed.invalid" && host != "clients2.google.com" {
        return None;
    }
    for (key, value) in url.query_pairs() {
        if key == "id" && is_store_id(&value) {
            return Some(value.into_owned());
        }
        if key == "x" {
            for part in value.split('&') {
                if let Some(id) = part.strip_prefix("id=")
                    && is_store_id(id)
                {
                    return Some(id.to_owned());
                }
            }
        }
    }
    None
}

/// Adresse de téléchargement du CRX d'une extension du Chrome Web Store
/// (`id` doit déjà être validé).
pub fn crx_url(id: &str) -> String {
    debug_assert!(is_store_id(id), "identifiant non validé : {id}");
    format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion={CHROME_VERSION}\
         &acceptformat=crx2,crx3&x=id%3D{id}%26installsource%3Dondemand%26uc"
    )
}

/// Contenu d'un CRX : l'archive zip et l'identifiant calculé depuis la clé publique.
struct Crx<'a> {
    zip: &'a [u8],
    id: Option<String>,
}

fn read_u32(bytes: &[u8], offset: usize) -> Option<u32> {
    let raw = bytes.get(offset..offset.checked_add(4)?)?;
    Some(u32::from_le_bytes(raw.try_into().ok()?))
}

fn slice(bytes: &[u8], start: usize, len: usize) -> Option<&[u8]> {
    bytes.get(start..start.checked_add(len)?)
}

fn parse_crx(bytes: &[u8]) -> Result<Crx<'_>> {
    if bytes.starts_with(b"PK\x03\x04") {
        return Ok(Crx { zip: bytes, id: None });
    }
    if !bytes.starts_with(b"Cr24") {
        bail!("ni CRX ni zip : en-tête de fichier inconnu");
    }
    let version = read_u32(bytes, 4).context("fichier CRX tronqué")?;
    let (zip, id) = match version {
        3 => {
            let header_len = read_u32(bytes, 8).context("fichier CRX3 tronqué")? as usize;
            let header = slice(bytes, 12, header_len).context("en-tête CRX3 tronqué")?;
            (&bytes[12 + header_len..], crx3_id(header))
        }
        2 => {
            let key_len = read_u32(bytes, 8).context("fichier CRX2 tronqué")? as usize;
            let signature_len = read_u32(bytes, 12).context("fichier CRX2 tronqué")? as usize;
            let key = slice(bytes, 16, key_len).context("clé publique CRX2 tronquée")?;
            let start = 16usize
                .checked_add(key_len)
                .and_then(|n| n.checked_add(signature_len))
                .filter(|&n| n <= bytes.len())
                .context("signature CRX2 tronquée")?;
            (&bytes[start..], (!key.is_empty()).then(|| id_from_public_key(key)))
        }
        other => bail!("version de CRX non prise en charge : {other}"),
    };
    if !zip.starts_with(b"PK") {
        bail!("le fichier CRX ne contient pas d'archive zip");
    }
    Ok(Crx { zip, id })
}

/// Extrait l'archive zip d'un fichier CRX (CRX3 ou CRX2). Un zip est
/// accepté tel quel.
#[cfg(test)]
pub fn crx_zip(bytes: &[u8]) -> Result<&[u8]> {
    Ok(parse_crx(bytes)?.zip)
}

/// Identifiant façon Chrome : 16 premiers octets d'un SHA-256, chaque
/// quartet devenant une lettre de `a` à `p`.
fn id_from_hash(hash: &[u8]) -> String {
    hash.iter()
        .take(16)
        .flat_map(|byte| [byte >> 4, byte & 0x0f])
        .map(|nibble| char::from(b'a' + nibble))
        .collect()
}

/// Identifiant Chrome d'une extension à partir de sa clé publique (DER).
fn id_from_public_key(key: &[u8]) -> String {
    id_from_hash(&Sha256::digest(key))
}

/// Identifiant qu'un moteur Chromium (WebView2) donne à une extension
/// décompressée du dossier `dir` : celui de la clé de son manifest, sinon
/// celui de son chemin absolu (`GenerateIdForPath` de Chromium : SHA-256 du
/// chemin en UTF-16, lettre de lecteur en majuscule). Sert de repli quand
/// le moteur n'a pas annoncé l'identifiant ; il peut être faux si WebView2
/// a reçu le chemin sous une autre forme.
pub fn chromium_unpacked_id(dir: &Path) -> String {
    if let Some(id) = manifest_key_id(dir) {
        return id;
    }
    let mut units: Vec<u16> = dir.as_os_str().to_string_lossy().encode_utf16().collect();
    if units.len() >= 2 && units[1] == u16::from(b':') && (u16::from(b'a')..=u16::from(b'z')).contains(&units[0]) {
        units[0] -= u16::from(b'a' - b'A');
    }
    let bytes: Vec<u8> = units.iter().flat_map(|unit| unit.to_le_bytes()).collect();
    id_from_hash(&Sha256::digest(&bytes))
}

fn read_varint(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *data.get(*pos)?;
        *pos += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Champs « longueur délimitée » d'un message protobuf : (numéro, contenu).
fn proto_bytes_fields(data: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    let mut pos = 0;
    let mut fields = Vec::new();
    while pos < data.len() {
        let tag = read_varint(data, &mut pos)?;
        match tag & 7 {
            0 => {
                read_varint(data, &mut pos)?;
            }
            1 => pos = pos.checked_add(8)?,
            5 => pos = pos.checked_add(4)?,
            2 => {
                let len = usize::try_from(read_varint(data, &mut pos)?).ok()?;
                fields.push((tag >> 3, slice(data, pos, len)?));
                pos += len;
            }
            _ => return None,
        }
        if pos > data.len() {
            return None;
        }
    }
    Some(fields)
}

/// Identifiant d'un CRX3 : `CrxFileHeader.signed_header_data.crx_id`, s'il
/// correspond à l'une des clés publiques, sinon celui de la première clé.
fn crx3_id(header: &[u8]) -> Option<String> {
    let fields = proto_bytes_fields(header)?;
    // signed_header_data (10000) → SignedData.crx_id (1) : 16 octets.
    let declared = fields.iter().filter(|(number, _)| *number == 10000).find_map(|(_, data)| {
        proto_bytes_fields(data)?
            .into_iter()
            .find(|(number, value)| *number == 1 && value.len() == 16)
            .map(|(_, value)| id_from_hash(value))
    });
    // sha256_with_rsa (2) et sha256_with_ecdsa (3) → AsymmetricKeyProof.public_key (1).
    let key_ids: Vec<String> = fields
        .iter()
        .filter(|(number, _)| *number == 2 || *number == 3)
        .filter_map(|(_, proof)| {
            proto_bytes_fields(proof)?
                .into_iter()
                .find(|(number, value)| *number == 1 && !value.is_empty())
                .map(|(_, key)| id_from_public_key(key))
        })
        .collect();
    match declared {
        Some(id) if key_ids.contains(&id) || key_ids.is_empty() => Some(id),
        _ => key_ids.into_iter().next(),
    }
}

/// Télécharge (ureq, suit les redirections, User-Agent de Chrome) et installe
/// une extension du Chrome Web Store dans `<profile_dir>/extensions/<id>`. Une
/// version existante est remplacée (préparation à part, puis renommage).
pub fn install_from_store(profile_dir: &Path, input: &str) -> Result<ExtensionInfo> {
    let id = store_id(input)
        .with_context(|| format!("adresse ou identifiant du Chrome Web Store non reconnu : {input}"))?;
    let bytes = download_crx(&id)?;
    let crx = parse_crx(&bytes).with_context(|| format!("le fichier téléchargé pour {id} n'est pas une extension valide"))?;
    if let Some(found) = &crx.id
        && *found != id
    {
        bail!("le fichier téléchargé appartient à l'extension {found}, pas à {id}");
    }
    let staging = Staging::new(profile_dir)?;
    extract_zip(crx.zip, &staging.path)?;
    let root = manifest_root(&staging.path)?;
    place(profile_dir, &root, &id)
}

fn download_crx(id: &str) -> Result<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent(CHROME_USER_AGENT)
        .max_redirects(10)
        .build()
        .into();
    let mut response = agent
        .get(&crx_url(id))
        .call()
        .with_context(|| format!("téléchargement de l'extension {id} impossible"))?;
    let bytes = response
        .body_mut()
        .with_config()
        .limit(MAX_CRX_BYTES)
        .read_to_vec()
        .with_context(|| format!("téléchargement de l'extension {id} interrompu"))?;
    if bytes.is_empty() {
        bail!("le Chrome Web Store n'a pas fourni l'extension {id} (introuvable ou incompatible)");
    }
    Ok(bytes)
}

/// Installe depuis un fichier `.crx` ou `.zip` local, ou un dossier décompressé
/// (copié). L'identifiant est calculé comme Chrome à partir de la clé publique
/// du CRX (ou de la clé `key` du manifest), sinon c'est le nom du fichier ou
/// du dossier, nettoyé.
pub fn install_from_path(profile_dir: &Path, path: &Path) -> Result<ExtensionInfo> {
    let path = fs::canonicalize(path).with_context(|| format!("{} introuvable", path.display()))?;
    let is_dir = path.is_dir();
    let raw_name = if is_dir { path.file_name() } else { path.file_stem() };
    let fallback = sanitize_name(&raw_name.map(|name| name.to_string_lossy()).unwrap_or_default());

    let staging = Staging::new(profile_dir)?;
    let (root, crx_id) = if is_dir {
        if !path.join("manifest.json").is_file() {
            bail!("le dossier {} ne contient pas de manifest.json", path.display());
        }
        let mut copied = 0;
        copy_dir(&path, &staging.path, &mut copied)?;
        (staging.path.clone(), None)
    } else {
        let bytes = fs::read(&path).with_context(|| format!("lecture de {} impossible", path.display()))?;
        let crx = parse_crx(&bytes).with_context(|| format!("{} n'est pas une extension (.crx ou .zip)", path.display()))?;
        extract_zip(crx.zip, &staging.path)?;
        (manifest_root(&staging.path)?, crx.id)
    };
    let id = crx_id.or_else(|| manifest_key_id(&root)).unwrap_or(fallback);
    place(profile_dir, &root, &id)
}

/// Extensions du profil : activées puis désactivées, chaque groupe trié par nom.
pub fn list(profile_dir: &Path) -> Vec<ExtensionInfo> {
    let mut all = read_all(&profile_dir.join(ENABLED_DIR), true);
    all.extend(read_all(&profile_dir.join(DISABLED_DIR), false));
    all
}

fn read_all(dir: &Path, enabled: bool) -> Vec<ExtensionInfo> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut extensions: Vec<ExtensionInfo> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| {
            read_extension(&entry.path(), enabled)
                .inspect_err(|error| log::warn!("extension {} ignorée : {error:#}", entry.path().display()))
                .ok()
        })
        .collect();
    extensions.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
    extensions
}

/// Active ou désactive une extension (déplacement entre `extensions/` et
/// `extensions-disabled/`). Sans effet si elle est déjà dans l'état voulu.
pub fn set_enabled(profile_dir: &Path, id: &str, enabled: bool) -> Result<()> {
    check_id(id)?;
    let (from_dir, to_dir) = if enabled { (DISABLED_DIR, ENABLED_DIR) } else { (ENABLED_DIR, DISABLED_DIR) };
    let from = profile_dir.join(from_dir).join(id);
    let to = profile_dir.join(to_dir).join(id);
    if !from.is_dir() {
        if to.is_dir() {
            return Ok(());
        }
        bail!("extension {id} introuvable");
    }
    if to.exists() {
        bail!("l'extension {id} est présente à la fois activée et désactivée : supprimez-la puis réinstallez-la");
    }
    fs::create_dir_all(profile_dir.join(to_dir)).with_context(|| format!("création de {to_dir} impossible"))?;
    let action = if enabled { "activer" } else { "désactiver" };
    fs::rename(&from, &to).with_context(|| format!("impossible de {action} l'extension {id} (fichiers utilisés ?)"))
}

/// Supprime une extension, activée ou désactivée.
pub fn remove(profile_dir: &Path, id: &str) -> Result<()> {
    check_id(id)?;
    let mut found = false;
    for dir in [ENABLED_DIR, DISABLED_DIR] {
        let path = profile_dir.join(dir).join(id);
        if !path.is_dir() {
            continue;
        }
        found = true;
        // Mise à l'écart d'abord (atomique), puis suppression : jamais
        // d'extension à moitié effacée dans le dossier lu par le moteur.
        let trash = profile_dir.join(STAGING_DIR).join(unique_name("removed"));
        fs::create_dir_all(profile_dir.join(STAGING_DIR)).context("création du dossier de travail impossible")?;
        fs::rename(&path, &trash).with_context(|| format!("suppression de l'extension {id} impossible (fichiers utilisés ?)"))?;
        if let Err(error) = fs::remove_dir_all(&trash) {
            log::warn!("{} non supprimé : {error}", trash.display());
        }
        let _ = fs::remove_dir(profile_dir.join(STAGING_DIR));
    }
    if !found {
        bail!("extension {id} introuvable");
    }
    Ok(())
}

/// Lit un dossier d'extension : `manifest.json` (marque BOM et commentaires
/// tolérés), messages `__MSG_…__` résolus avec `_locales/` (en préférant le
/// français, puis `default_locale`, puis l'anglais ; clés insensibles à la
/// casse) et icône.
pub fn read_extension(dir: &Path, enabled: bool) -> Result<ExtensionInfo> {
    let bytes =
        fs::read(dir.join("manifest.json")).with_context(|| format!("manifest.json illisible dans {}", dir.display()))?;
    let manifest = parse_json_lenient(&bytes).with_context(|| format!("manifest.json invalide dans {}", dir.display()))?;
    if !manifest.is_object() {
        bail!("manifest.json invalide dans {} : objet JSON attendu", dir.display());
    }
    let id = dir.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let text = |key: &str| manifest.get(key).and_then(Value::as_str).unwrap_or("").trim().to_owned();
    let mut name = text("name");
    let mut description = text("description");
    if name.contains("__MSG_") || description.contains("__MSG_") {
        let messages = load_messages(dir, manifest.get("default_locale").and_then(Value::as_str));
        name = localize(&name, &messages).trim().to_owned();
        description = localize(&description, &messages).trim().to_owned();
    }
    if name.is_empty() {
        name = id.clone();
    }
    let manifest_version = manifest
        .get("manifest_version")
        .and_then(Value::as_u64)
        .and_then(|version| u32::try_from(version).ok())
        .unwrap_or(0);
    let store_url = is_store_id(&id).then(|| format!("https://chromewebstore.google.com/detail/{id}"));
    let popup_path = manifest_page(
        dir,
        ["action", "browser_action", "page_action"]
            .into_iter()
            .filter_map(|key| manifest.get(key)?.get("default_popup")?.as_str()),
    );
    let options_path = manifest_page(
        dir,
        [
            manifest.get("options_ui").and_then(|o| o.get("page")).and_then(Value::as_str),
            manifest.get("options_page").and_then(Value::as_str),
        ]
        .into_iter()
        .flatten(),
    );
    Ok(ExtensionInfo {
        name,
        version: text("version"),
        description,
        enabled,
        icon_png: icon(dir, &manifest),
        manifest_version,
        path: dir.to_path_buf(),
        store_url,
        popup_path,
        options_path,
        id,
    })
}

/// Premier chemin de page HTML valide du manifest (popup ou options), normalisé
/// pour `chrome-extension://<id>/<chemin>`.
fn manifest_page<'a>(dir: &Path, candidates: impl IntoIterator<Item = &'a str>) -> Option<String> {
    for raw in candidates {
        let trimmed = raw.trim().trim_start_matches(['/', '\\']);
        if trimmed.is_empty() {
            continue;
        }
        // Ignore une éventuelle chaîne de requête ou ancre pour vérifier le fichier.
        let file_part = trimmed.split(['?', '#']).next().unwrap_or(trimmed);
        if safe_join(dir, file_part).is_some_and(|p| p.is_file()) {
            return Some(trimmed.replace('\\', "/"));
        }
    }
    None
}

/// JSON tolérant : marque BOM et commentaires `//` ou `/* */` hors chaînes.
fn parse_json_lenient(bytes: &[u8]) -> Result<Value> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    Ok(serde_json::from_str(&strip_json_comments(text))?)
}

fn strip_json_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                if let Some(next) = chars.next() {
                    out.push(next);
                }
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
            }
            '/' if chars.peek() == Some(&'/') => {
                while chars.peek().is_some_and(|&next| next != '\n') {
                    chars.next();
                }
            }
            '/' if chars.peek() == Some(&'*') => {
                chars.next();
                let mut previous = '\0';
                for next in chars.by_ref() {
                    if previous == '*' && next == '/' {
                        break;
                    }
                    previous = next;
                }
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// Nom de locale sûr pour un chemin (`en`, `pt_BR`…).
fn valid_locale(locale: &str) -> bool {
    !locale.is_empty() && locale.len() <= 16 && locale.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Tables de messages, par ordre de préférence ; clés en minuscules.
fn load_messages(dir: &Path, default_locale: Option<&str>) -> Vec<HashMap<String, String>> {
    let mut locales = vec!["fr", "fr_FR"];
    locales.extend(default_locale);
    locales.extend(["en", "en_US"]);
    let mut seen = Vec::new();
    let mut tables = Vec::new();
    for locale in locales {
        if !valid_locale(locale) || seen.contains(&locale) {
            continue;
        }
        seen.push(locale);
        let path = dir.join("_locales").join(locale).join("messages.json");
        let Some(Value::Object(entries)) = fs::read(&path).ok().and_then(|bytes| parse_json_lenient(&bytes).ok()) else {
            continue;
        };
        let table = entries
            .iter()
            .filter_map(|(key, entry)| {
                let message = entry.get("message")?.as_str()?;
                Some((key.to_lowercase(), message.replace("$$", "$")))
            })
            .collect();
        tables.push(table);
    }
    tables
}

/// Remplace les `__MSG_clé__` par leur message (vide si introuvable, comme Chrome).
fn localize(text: &str, messages: &[HashMap<String, String>]) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("__MSG_") {
        let after = &rest[start + "__MSG_".len()..];
        let Some(end) = after.find("__") else {
            break;
        };
        out.push_str(&rest[..start]);
        let key = after[..end].to_lowercase();
        if let Some(message) = messages.iter().find_map(|table| table.get(&key)) {
            out.push_str(message);
        }
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    out
}

/// Plus grande icône d'au plus 128 px (sinon la plus petite), en PNG.
fn icon(dir: &Path, manifest: &Value) -> Option<Vec<u8>> {
    fn collect<'a>(candidates: &mut Vec<(u32, &'a str)>, value: Option<&'a Value>) {
        match value {
            Some(Value::Object(map)) => {
                for (size, path) in map {
                    if let (Ok(size), Some(path)) = (size.parse::<u32>(), path.as_str()) {
                        candidates.push((size, path));
                    }
                }
            }
            // Taille inconnue : dernier recours.
            Some(Value::String(path)) => candidates.push((0, path)),
            _ => {}
        }
    }
    let mut candidates: Vec<(u32, &str)> = Vec::new();
    collect(&mut candidates, manifest.get("icons"));
    for key in ["action", "browser_action", "page_action"] {
        collect(&mut candidates, manifest.get(key).and_then(|action| action.get("default_icon")));
    }
    candidates.sort_by_key(|&(size, _)| if size <= MAX_ICON_SIZE { (0, MAX_ICON_SIZE - size) } else { (1, size) });
    candidates.into_iter().find_map(|(_, relative)| {
        let path = safe_join(dir, relative)?;
        if fs::metadata(&path).ok()?.len() > MAX_ICON_FILE_BYTES {
            return None;
        }
        icon_to_png(&fs::read(path).ok()?)
    })
}

fn icon_to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let image = image::load_from_memory(bytes).ok()?;
    let fits = image.width() <= MAX_ICON_SIZE && image.height() <= MAX_ICON_SIZE;
    if fits && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(bytes.to_vec());
    }
    let image =
        if fits { image } else { image.resize(MAX_ICON_SIZE, MAX_ICON_SIZE, image::imageops::FilterType::Lanczos3) };
    let mut png = Vec::new();
    image.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
    Some(png)
}

/// `base` + chemin relatif du manifest, sans jamais en sortir.
fn safe_join(base: &Path, relative: &str) -> Option<PathBuf> {
    let relative = relative.trim_start_matches(['/', '\\']);
    let mut path = base.to_path_buf();
    let mut any = false;
    for component in Path::new(relative).components() {
        match component {
            Component::Normal(part) => {
                path.push(part);
                any = true;
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    any.then_some(path)
}

fn is_reserved_windows_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.len() == 4
            && upper.as_bytes()[3].is_ascii_digit())
}

/// Nom de dossier d'extension acceptable : lettres ASCII, chiffres, `_` et `-`.
fn valid_folder_name(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_NAME_LEN
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
        && !is_reserved_windows_name(id)
}

fn check_id(id: &str) -> Result<()> {
    if !valid_folder_name(id) {
        bail!("identifiant d'extension invalide : {id:?}");
    }
    Ok(())
}

/// Nom de dossier tiré d'un nom de fichier : caractères sûrs uniquement.
fn sanitize_name(raw: &str) -> String {
    let mut name = String::new();
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
            name.push(c);
        } else if !name.ends_with('-') {
            name.push('-');
        }
    }
    let mut name = name.trim_matches('-').to_owned();
    name.truncate(MAX_NAME_LEN);
    let name = name.trim_end_matches('-');
    if name.is_empty() {
        "extension".to_owned()
    } else if is_reserved_windows_name(name) {
        format!("{name}-extension")
    } else {
        name.to_owned()
    }
}

/// Identifiant calculé depuis la clé `key` (base64) du manifest, s'il y en a une.
fn manifest_key_id(dir: &Path) -> Option<String> {
    let manifest = parse_json_lenient(&fs::read(dir.join("manifest.json")).ok()?).ok()?;
    let key: String = manifest.get("key")?.as_str()?.chars().filter(|c| !c.is_whitespace()).collect();
    let der = base64::engine::general_purpose::STANDARD.decode(key).ok()?;
    (!der.is_empty()).then(|| id_from_public_key(&der))
}

fn unique_name(prefix: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{prefix}-{}-{nanos}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::Relaxed))
}

/// Dossier de préparation, supprimé à la fin quoi qu'il arrive.
struct Staging {
    path: PathBuf,
}

impl Staging {
    fn new(profile_dir: &Path) -> Result<Self> {
        let path = profile_dir.join(STAGING_DIR).join(unique_name("install"));
        fs::create_dir_all(&path).with_context(|| format!("création de {} impossible", path.display()))?;
        Ok(Self { path })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
        // Seulement s'il est vide (pas d'autre installation en cours).
        if let Some(parent) = self.path.parent() {
            let _ = fs::remove_dir(parent);
        }
    }
}

/// Décompresse `zip` dans `dest`. Tout chemin qui sortirait de `dest`
/// (« zip slip ») fait échouer l'installation ; les liens symboliques sont ignorés.
fn extract_zip(zip: &[u8], dest: &Path) -> Result<()> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip)).context("archive de l'extension illisible")?;
    if archive.len() > MAX_ENTRIES {
        bail!("archive de l'extension trop volumineuse ({} entrées)", archive.len());
    }
    let mut total = 0u64;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).context("archive de l'extension corrompue")?;
        let raw = entry.name().map(|name| name.into_owned()).unwrap_or_default();
        let Some(relative) = entry.enclosed_name() else {
            bail!("chemin dangereux dans l'archive de l'extension : {raw:?}");
        };
        if relative.components().any(|component| !matches!(component, Component::Normal(_))) {
            bail!("chemin dangereux dans l'archive de l'extension : {raw:?}");
        }
        if relative.as_os_str().is_empty() || entry.is_symlink() {
            continue;
        }
        let out = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&out).with_context(|| format!("création de {} impossible", out.display()))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).with_context(|| format!("création de {} impossible", parent.display()))?;
        }
        let mut file = fs::File::create(&out).with_context(|| format!("écriture de {} impossible", out.display()))?;
        let budget = MAX_UNPACKED_BYTES - total + 1;
        total += std::io::copy(&mut (&mut entry).take(budget), &mut file)
            .with_context(|| format!("décompression de {raw} impossible"))?;
        if total > MAX_UNPACKED_BYTES {
            bail!("extension décompressée trop volumineuse");
        }
    }
    Ok(())
}

/// Dossier qui contient `manifest.json` : la racine de l'archive, ou son
/// unique sous-dossier (archives zip faites à la main).
fn manifest_root(dir: &Path) -> Result<PathBuf> {
    if dir.join("manifest.json").is_file() {
        return Ok(dir.to_path_buf());
    }
    let subdirs: Vec<PathBuf> = fs::read_dir(dir)
        .with_context(|| format!("lecture de {} impossible", dir.display()))?
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()) && entry.file_name() != "__MACOSX")
        .map(|entry| entry.path())
        .collect();
    if let [single] = subdirs.as_slice()
        && single.join("manifest.json").is_file()
    {
        return Ok(single.clone());
    }
    bail!("l'archive ne contient pas de manifest.json")
}

/// Copie récursive (liens symboliques ignorés), taille totale bornée.
fn copy_dir(source: &Path, dest: &Path, copied: &mut u64) -> Result<()> {
    fs::create_dir_all(dest).with_context(|| format!("création de {} impossible", dest.display()))?;
    for entry in fs::read_dir(source).with_context(|| format!("lecture de {} impossible", source.display()))? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = dest.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target, copied)?;
        } else if kind.is_file() {
            *copied += fs::copy(entry.path(), &target)
                .with_context(|| format!("copie de {} impossible", entry.path().display()))?;
            if *copied > MAX_UNPACKED_BYTES {
                bail!("dossier d'extension trop volumineux");
            }
        }
    }
    Ok(())
}

/// Met le dossier préparé `source` en place dans `extensions/<id>` (en
/// remplaçant une version existante) et retire une éventuelle copie désactivée.
fn place(profile_dir: &Path, source: &Path, id: &str) -> Result<ExtensionInfo> {
    check_id(id)?;
    read_extension(source, true).context("l'extension à installer est invalide")?;
    let enabled_dir = profile_dir.join(ENABLED_DIR);
    fs::create_dir_all(&enabled_dir).with_context(|| format!("création de {} impossible", enabled_dir.display()))?;
    let target = enabled_dir.join(id);
    let backup = if target.exists() {
        let backup = profile_dir.join(STAGING_DIR).join(unique_name("previous"));
        fs::rename(&target, &backup).with_context(|| {
            format!("l'ancienne version de l'extension {id} n'a pas pu être remplacée (fichiers utilisés ?)")
        })?;
        Some(backup)
    } else {
        None
    };
    if let Err(error) = fs::rename(source, &target) {
        if let Some(backup) = &backup {
            let _ = fs::rename(backup, &target);
        }
        return Err(error).with_context(|| format!("installation de l'extension {id} impossible"));
    }
    if let Some(backup) = backup
        && let Err(error) = fs::remove_dir_all(&backup)
    {
        log::warn!("{} non supprimé : {error}", backup.display());
    }
    let disabled = profile_dir.join(DISABLED_DIR).join(id);
    if disabled.exists()
        && let Err(error) = fs::remove_dir_all(&disabled)
    {
        log::warn!("ancienne copie désactivée de l'extension {id} non supprimée : {error}");
    }
    read_extension(&target, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const UBLOCK: &str = "cjpalhdlnbpafiamejdnhcphjbkeiagm";

    #[test]
    fn identifiant_chromium_d_un_dossier() {
        // Même dossier, lettre de lecteur en minuscule ou en majuscule : même identifiant.
        let a = chromium_unpacked_id(Path::new(r"c:\TitanFox\data\extensions\bitwarden"));
        let b = chromium_unpacked_id(Path::new(r"C:\TitanFox\data\extensions\bitwarden"));
        assert_eq!(a, b);
        assert!(is_store_id(&a));
        assert_ne!(a, chromium_unpacked_id(Path::new(r"C:\TitanFox\data\extensions\autre")));
    }

    #[test]
    fn extensions_identifiant_et_adresses_webkit() {
        // Extension du Chrome Web Store : son identifiant ; dossier libre :
        // identifiant de même forme, toujours le même.
        assert_eq!(runtime_id(UBLOCK), UBLOCK);
        let local = runtime_id("Mon extension");
        assert!(is_store_id(&local));
        assert_eq!(local, runtime_id("Mon extension"));
        assert_ne!(local, runtime_id("Autre extension"));
        assert_eq!(
            webkit_extension_url(&format!("chrome-extension://{UBLOCK}/popup/index.html?uilocation=popout#/vault")),
            Some(format!("webkit-extension://{UBLOCK}/popup/index.html?uilocation=popout#/vault"))
        );
        assert_eq!(webkit_extension_url("https://example.org/"), None);
        assert_eq!(webkit_extension_url("chrome-extension:///page.html"), None);
        assert_eq!(webkit_extension_url("chrome-extension://Majuscules/page.html"), None);
        assert_eq!(extension_url_id(&format!("webkit-extension://{UBLOCK}/options.html")), Some(UBLOCK));
        assert_eq!(extension_url_id(&format!("chrome-extension://{UBLOCK}")), Some(UBLOCK));
        assert_eq!(extension_url_id("https://example.org/"), None);
    }

    #[test]
    fn webkit_gets_the_missing_features_first() {
        // Pages : avant tout autre script, où que soit la tête.
        let tag = "<script src=\"/titanfox-compat.js\"></script>";
        let page = compat_html("<!doctype html><html><HEAD lang=fr><script src=a.js></script></HEAD><header>").unwrap();
        assert_eq!(page, format!("<!doctype html><html><HEAD lang=fr>{tag}<script src=a.js></script></HEAD><header>"));
        assert_eq!(compat_html(&page), None, "une seule fois");
        assert_eq!(compat_html("<!DOCTYPE html><header>é").unwrap(), format!("<!DOCTYPE html>{tag}<header>é"));
        assert_eq!(compat_html("<p>").unwrap(), format!("{tag}<p>"));
        // Fond : le mode strict et l'ordre des modules sont gardés.
        let strict = compat_worker("\"use strict\";let a", false).unwrap();
        assert!(strict.starts_with("\"use strict\";/* titanfox-compat */") && strict.ends_with("\"use strict\";let a"));
        assert_eq!(compat_worker(&strict, false), None);
        assert_eq!(compat_worker("import './b.js'", true).unwrap(), "import \"/titanfox-compat.js\";\nimport './b.js'");

        let dir = TempDir::new();
        let write = |name: &str, text: &str| {
            let path = dir.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        };
        write("fond.js", "fond()");
        write("popup/index.html", "<head></head>");
        write(
            "manifest.json",
            r#"{"name": "Essai", "version": "1", "manifest_version": 3, "background": {"service_worker": "fond.js"},
                "content_scripts": [{"js": ["a.js"]}, {"js": ["b.js"], "world": "MAIN"}, {"css": ["c.css"]}]}"#,
        );
        prepare_for_webkit(&dir.0).unwrap();
        let read = |name: &str| fs::read_to_string(dir.0.join(name)).unwrap();
        let once = [read("fond.js"), read("popup/index.html"), read("manifest.json")];
        assert_eq!(once[0], format!("{COMPAT_JS}fond()"));
        assert_eq!(once[1], format!("<head>{tag}</head>"));
        let manifest: Value = serde_json::from_str(&once[2]).unwrap();
        assert_eq!(manifest["content_scripts"][0]["js"], serde_json::json!(["titanfox-compat.js", "a.js"]));
        assert_eq!(manifest["content_scripts"][1]["js"], serde_json::json!(["b.js"]));
        assert_eq!(read_extension(&dir.0, true).unwrap().name, "Essai");
        prepare_for_webkit(&dir.0).unwrap();
        assert_eq!(once, [read("fond.js"), read("popup/index.html"), read("manifest.json")], "rien de plus la seconde fois");
    }

    /// Dossier temporaire supprimé en fin de test.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let path = std::env::temp_dir().join(unique_name("titanfox-extensions-test"));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in entries {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn varint(mut value: u64) -> Vec<u8> {
        let mut out = Vec::new();
        loop {
            let byte = (value & 0x7f) as u8;
            value >>= 7;
            if value == 0 {
                out.push(byte);
                return out;
            }
            out.push(byte | 0x80);
        }
    }

    /// Champ protobuf « longueur délimitée ».
    fn proto(field: u64, data: &[u8]) -> Vec<u8> {
        let mut out = varint(field << 3 | 2);
        out.extend(varint(data.len() as u64));
        out.extend_from_slice(data);
        out
    }

    fn crx3(zip: &[u8], key: &[u8]) -> Vec<u8> {
        let mut proof = proto(1, key);
        proof.extend(proto(2, b"signature"));
        let crx_id = &Sha256::digest(key)[..16];
        let mut header = proto(2, &proof);
        header.extend(proto(10000, &proto(1, crx_id)));
        let mut out = b"Cr24".to_vec();
        out.extend(3u32.to_le_bytes());
        out.extend((header.len() as u32).to_le_bytes());
        out.extend(header);
        out.extend_from_slice(zip);
        out
    }

    fn crx2(zip: &[u8], key: &[u8]) -> Vec<u8> {
        let signature = b"signature-crx2";
        let mut out = b"Cr24".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend((key.len() as u32).to_le_bytes());
        out.extend((signature.len() as u32).to_le_bytes());
        out.extend_from_slice(key);
        out.extend_from_slice(signature);
        out.extend_from_slice(zip);
        out
    }

    fn png(size: u32) -> Vec<u8> {
        let image = image::RgbaImage::from_pixel(size, size, image::Rgba([200, 30, 30, 255]));
        let mut out = Vec::new();
        image::DynamicImage::ImageRgba8(image).write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
        out
    }

    fn simple_manifest(name: &str, version: &str) -> Vec<u8> {
        format!(r#"{{"manifest_version": 3, "name": "{name}", "version": "{version}"}}"#).into_bytes()
    }

    #[test]
    fn extensions_store_id_formes_acceptees() {
        let forms = [
            UBLOCK.to_owned(),
            format!("  {UBLOCK}  "),
            format!("https://chromewebstore.google.com/detail/ublock-origin/{UBLOCK}"),
            format!("https://chromewebstore.google.com/detail/ublock-origin/{UBLOCK}?hl=fr"),
            format!("https://chromewebstore.google.com/detail/ublock-origin/{UBLOCK}/"),
            format!("https://chromewebstore.google.com/detail/{UBLOCK}"),
            format!("https://chromewebstore.google.com/detail/{UBLOCK}#reviews"),
            format!("https://chrome.google.com/webstore/detail/ublock-origin/{UBLOCK}"),
            format!("https://chrome.google.com/webstore/detail/ublock-origin/{UBLOCK}?hl=en-US#x"),
            format!("https://chrome.google.com/webstore/detail/{UBLOCK}"),
            format!("chromewebstore.google.com/detail/ublock-origin/{UBLOCK}"),
            format!("HTTPS://ChromeWebStore.Google.com/detail/ublock-origin/{UBLOCK}"),
        ];
        for form in forms {
            assert_eq!(store_id(&form).as_deref(), Some(UBLOCK), "{form}");
        }
    }

    #[test]
    fn extensions_store_id_rejets() {
        let rejected = [
            String::new(),
            "abc".to_owned(),
            "cjpalhdlnbpafiamejdnhcphjbkeiag".to_owned(),    // 31 caractères
            "cjpalhdlnbpafiamejdnhcphjbkeiagmm".to_owned(),  // 33 caractères
            "cjpalhdlnbpafiamejdnhcphjbkeiagz".to_owned(),   // lettre hors a-p
            "CJPALHDLNBPAFIAMEJDNHCPHJBKEIAGM".to_owned(),   // majuscules
            format!("../{UBLOCK}"),
            format!("https://example.com/detail/ublock-origin/{UBLOCK}"),
            format!("https://chromewebstore.google.com.evil.com/detail/x/{UBLOCK}"),
            format!("https://chromewebstore.google.com/search/{UBLOCK}"),
            format!("https://chromewebstore.google.com/detail/a/b/{UBLOCK}"),
            format!("https://chromewebstore.google.com/detail/ublock-origin/{UBLOCK}x"),
            format!("https://chrome.google.com/detail/ublock-origin/{UBLOCK}"),
            format!("ftp://chromewebstore.google.com/detail/ublock-origin/{UBLOCK}"),
            format!("file:///C:/{UBLOCK}"),
            "https://chromewebstore.google.com/detail/ublock-origin".to_owned(),
        ];
        for form in rejected {
            assert_eq!(store_id(&form), None, "{form}");
        }
    }

    #[test]
    fn extensions_crx_url() {
        assert_eq!(
            crx_url(UBLOCK),
            format!(
                "https://clients2.google.com/service/update2/crx?response=redirect&prodversion=145.0.0.0\
                 &acceptformat=crx2,crx3&x=id%3D{UBLOCK}%26installsource%3Dondemand%26uc"
            )
        );
    }

    #[test]
    fn extensions_crx_download_url_extraction() {
        let bitwarden = "nngceckbapebfimnlniiiahkandclblb";
        let removed = format!(
            "https://permanently-removed.invalid/?response=redirect&os=win&arch=x64&prod=chromiumcrx&prodchannel=&prodversion=145.0&x=id%3D{bitwarden}%26installsource%3Dondemand%26uc"
        );
        assert_eq!(store_id_from_crx_download_url(&removed).as_deref(), Some(bitwarden));
        assert_eq!(store_id_from_crx_download_url(&crx_url(UBLOCK)).as_deref(), Some(UBLOCK));
        assert_eq!(store_id_from_crx_download_url("https://example.org/file.crx?id=nngceckbapebfimnlniiiahkandclblb"), None);
    }

    #[test]
    fn extensions_manifest_popup_and_options_are_detected() {
        let dir = TempDir::new();
        let ext = dir.0.join("demo");
        fs::create_dir_all(ext.join("popup")).unwrap();
        fs::write(ext.join("popup/index.html"), "<!doctype html><p>ok</p>").unwrap();
        fs::write(ext.join("options.html"), "<!doctype html><p>opt</p>").unwrap();
        fs::write(
            ext.join("manifest.json"),
            r#"{"manifest_version":3,"name":"Demo","version":"1.0","action":{"default_popup":"/popup/index.html?v=1"},"options_ui":{"page":"options.html"}}"#,
        )
        .unwrap();
        let info = read_extension(&ext, true).unwrap();
        assert_eq!(info.popup_path.as_deref(), Some("popup/index.html?v=1"));
        assert_eq!(info.options_path.as_deref(), Some("options.html"));
    }

    #[test]
    fn extensions_crx_zip_crx3_crx2_et_zip() {
        let zip = make_zip(&[("manifest.json", &simple_manifest("A", "1"))]);
        let key = b"cle-publique-de-test";
        let expected_id = id_from_public_key(key);
        assert!(is_store_id(&expected_id));

        let crx = crx3(&zip, key);
        assert_eq!(crx_zip(&crx).unwrap(), zip.as_slice());
        assert_eq!(parse_crx(&crx).unwrap().id.as_deref(), Some(expected_id.as_str()));

        let crx = crx2(&zip, key);
        assert_eq!(crx_zip(&crx).unwrap(), zip.as_slice());
        assert_eq!(parse_crx(&crx).unwrap().id.as_deref(), Some(expected_id.as_str()));

        assert_eq!(crx_zip(&zip).unwrap(), zip.as_slice());
        assert_eq!(parse_crx(&zip).unwrap().id, None);

        // Rejets.
        assert!(crx_zip(b"").is_err());
        assert!(crx_zip(b"n'importe quoi").is_err());
        let mut bad_version = crx3(&zip, key);
        bad_version[4] = 4;
        assert!(crx_zip(&bad_version).is_err());
        let mut truncated = b"Cr24".to_vec();
        truncated.extend(3u32.to_le_bytes());
        truncated.extend(1000u32.to_le_bytes());
        truncated.extend(b"court");
        assert!(crx_zip(&truncated).is_err());
        let mut no_zip = b"Cr24".to_vec();
        no_zip.extend(3u32.to_le_bytes());
        no_zip.extend(0u32.to_le_bytes());
        no_zip.extend(b"pas un zip");
        assert!(crx_zip(&no_zip).is_err());
    }

    #[test]
    fn extensions_identifiant_chrome_connu() {
        // Calcul de référence : SHA-256 de la clé, quartets → a-p.
        let id = id_from_hash(&[0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0, 0, 0, 0, 0, 0, 0, 0xff]);
        assert_eq!(id, "abcdefghijklmnopaaaaaaaaaaaaaapp");
    }

    fn localized_extension_files(icon16: &[u8], icon48: &[u8], icon256: &[u8]) -> Vec<(String, Vec<u8>)> {
        let manifest = "\u{feff}{\n  // commentaire simple\n  \"manifest_version\": 3,\n  \"name\": \"__MSG_appName__\",\n  \
                        \"description\": \"__MSG_appDesc__\",\n  \"version\": \"1.2.3\",\n  \"default_locale\": \"en\",\n  \
                        \"homepage_url\": \"https://exemple.org/a//b\",\n  \
                        \"icons\": {\"16\": \"icons/16.png\", \"48\": \"/icons/48.png\", \"256\": \"icons/256.png\"}\n}\n";
        vec![
            ("manifest.json".into(), manifest.as_bytes().to_vec()),
            (
                "_locales/en/messages.json".into(),
                br#"{"appName": {"message": "Hello"}, "appDesc": {"message": "English description"}}"#.to_vec(),
            ),
            ("_locales/fr/messages.json".into(), br#"{"APPNAME": {"message": "Bonjour", "description": "x"}}"#.to_vec()),
            ("icons/16.png".into(), icon16.to_vec()),
            ("icons/48.png".into(), icon48.to_vec()),
            ("icons/256.png".into(), icon256.to_vec()),
            ("js/background.js".into(), b"console.log(1);".to_vec()),
        ]
    }

    #[test]
    fn extensions_install_depuis_zip_avec_locales() {
        let temp = TempDir::new();
        let profile = temp.0.join("profil");
        let files = localized_extension_files(&png(16), &png(48), &png(256));
        // Archive faite à la main : tout est dans un sous-dossier.
        let entries: Vec<(String, Vec<u8>)> =
            files.into_iter().map(|(name, data)| (format!("mon-extension/{name}"), data)).collect();
        let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        let zip_path = temp.0.join("Mon extension (test).zip");
        fs::write(&zip_path, make_zip(&refs)).unwrap();

        let info = install_from_path(&profile, &zip_path).unwrap();
        assert_eq!(info.id, "Mon-extension-test");
        assert_eq!(info.name, "Bonjour");
        assert_eq!(info.description, "English description");
        assert_eq!(info.version, "1.2.3");
        assert_eq!(info.manifest_version, 3);
        assert!(info.enabled);
        assert_eq!(info.store_url, None);
        assert_eq!(info.path, profile.join("extensions").join("Mon-extension-test"));
        assert!(info.path.join("js/background.js").is_file());
        let icon = image::load_from_memory(info.icon_png.as_deref().unwrap()).unwrap();
        assert_eq!((icon.width(), icon.height()), (48, 48));
        // Le dossier de préparation a disparu.
        assert!(!profile.join(STAGING_DIR).exists());
    }

    #[test]
    fn extensions_install_depuis_crx_et_remplacement() {
        let temp = TempDir::new();
        let profile = temp.0.join("profil");
        let key = b"cle-publique-crx";
        let expected_id = id_from_public_key(key);
        // Seule icône plus grande que 128 px : réduite à 128.
        let manifest = br#"{"manifest_version": 2, "name": "Ext CRX", "version": "1.0", "icons": {"256": "big.png"}}"#;
        let zip = make_zip(&[("manifest.json", manifest), ("big.png", &png(256))]);
        let crx_path = temp.0.join("extension.crx");
        fs::write(&crx_path, crx3(&zip, key)).unwrap();

        let info = install_from_path(&profile, &crx_path).unwrap();
        assert_eq!(info.id, expected_id);
        assert_eq!(info.store_url, Some(format!("https://chromewebstore.google.com/detail/{expected_id}")));
        assert_eq!(info.manifest_version, 2);
        let icon = image::load_from_memory(info.icon_png.as_deref().unwrap()).unwrap();
        assert_eq!((icon.width(), icon.height()), (128, 128));

        // Nouvelle version (CRX2) : remplace l'ancienne, même désactivée.
        set_enabled(&profile, &expected_id, false).unwrap();
        let zip = make_zip(&[("manifest.json", &simple_manifest("Ext CRX", "2.0"))]);
        fs::write(&crx_path, crx2(&zip, key)).unwrap();
        let info = install_from_path(&profile, &crx_path).unwrap();
        assert_eq!(info.version, "2.0");
        assert!(info.enabled);
        assert!(!info.path.join("big.png").exists());
        assert!(!profile.join("extensions-disabled").join(&expected_id).exists());
        let listed = list(&profile);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].version, "2.0");
    }

    #[test]
    fn extensions_install_depuis_dossier_et_cle_du_manifest() {
        let temp = TempDir::new();
        let profile = temp.0.join("profil");
        let source = temp.0.join("mon dossier");
        fs::create_dir_all(source.join("sub")).unwrap();
        fs::write(source.join("manifest.json"), simple_manifest("Dossier", "0.1")).unwrap();
        fs::write(source.join("sub/a.txt"), "a").unwrap();
        let info = install_from_path(&profile, &source).unwrap();
        assert_eq!(info.id, "mon-dossier");
        assert!(info.path.join("sub/a.txt").is_file());
        assert!(source.join("manifest.json").is_file(), "la source est copiée, pas déplacée");

        // Clé publique dans le manifest : identifiant calculé comme Chrome.
        let key = b"cle-du-manifest";
        let encoded = base64::engine::general_purpose::STANDARD.encode(key);
        let manifest = format!(r#"{{"manifest_version": 3, "name": "Avec clé", "version": "1", "key": "{encoded}"}}"#);
        let zip_path = temp.0.join("avec-cle.zip");
        fs::write(&zip_path, make_zip(&[("manifest.json", manifest.as_bytes())])).unwrap();
        let info = install_from_path(&profile, &zip_path).unwrap();
        assert_eq!(info.id, id_from_public_key(key));

        // Pas de manifest : refus.
        let empty = temp.0.join("vide");
        fs::create_dir_all(&empty).unwrap();
        assert!(install_from_path(&profile, &empty).is_err());
        let zip_path = temp.0.join("sans-manifest.zip");
        fs::write(&zip_path, make_zip(&[("readme.txt", b"x")])).unwrap();
        assert!(install_from_path(&profile, &zip_path).is_err());
    }

    #[test]
    fn extensions_list_set_enabled_remove() {
        let temp = TempDir::new();
        let profile = temp.0.join("profil");
        assert!(list(&profile).is_empty());
        for (file, name) in [("zeta.zip", "Zêta"), ("alpha.zip", "alpha"), ("beta.zip", "Beta")] {
            let path = temp.0.join(file);
            fs::write(&path, make_zip(&[("manifest.json", &simple_manifest(name, "1"))])).unwrap();
            install_from_path(&profile, &path).unwrap();
        }
        // Un dossier sans manifest est ignoré.
        fs::create_dir_all(profile.join("extensions/cassé")).unwrap();
        let names = |profile: &Path| list(profile).into_iter().map(|e| (e.name, e.enabled)).collect::<Vec<_>>();
        assert_eq!(
            names(&profile),
            [("alpha".to_owned(), true), ("Beta".to_owned(), true), ("Zêta".to_owned(), true)]
        );

        set_enabled(&profile, "alpha", false).unwrap();
        set_enabled(&profile, "alpha", false).unwrap(); // déjà désactivée : sans effet
        assert!(profile.join("extensions-disabled/alpha/manifest.json").is_file());
        assert!(!profile.join("extensions/alpha").exists());
        assert_eq!(
            names(&profile),
            [("Beta".to_owned(), true), ("Zêta".to_owned(), true), ("alpha".to_owned(), false)]
        );
        set_enabled(&profile, "alpha", true).unwrap();
        assert!(profile.join("extensions/alpha/manifest.json").is_file());

        set_enabled(&profile, "beta", false).unwrap();
        remove(&profile, "beta").unwrap();
        remove(&profile, "alpha").unwrap();
        assert!(remove(&profile, "alpha").is_err());
        assert!(set_enabled(&profile, "alpha", true).is_err());
        assert_eq!(names(&profile), [("Zêta".to_owned(), true)]);
        assert!(!profile.join(STAGING_DIR).exists());

        // Identifiants dangereux refusés sans toucher au disque.
        for bad in ["", "..", "../zeta", "a/b", "a\\b", "C:", "con", "x.y"] {
            assert!(set_enabled(&profile, bad, false).is_err(), "{bad}");
            assert!(remove(&profile, bad).is_err(), "{bad}");
        }
        assert!(profile.join("extensions/zeta").is_dir());
    }

    #[test]
    fn extensions_zip_slip_refuse() {
        let temp = TempDir::new();
        let profile = temp.0.join("profil");
        let zip = make_zip(&[("manifest.json", &simple_manifest("Piège", "1")), ("../evil.txt", b"x")]);
        let zip_path = temp.0.join("piege.zip");
        fs::write(&zip_path, &zip).unwrap();
        assert!(install_from_path(&profile, &zip_path).is_err());
        assert!(!profile.join("extensions/piege").exists());
        assert!(!profile.join(STAGING_DIR).exists());

        // Décompression directe : rien n'est écrit hors du dossier.
        let dest = temp.0.join("a/b");
        fs::create_dir_all(&dest).unwrap();
        assert!(extract_zip(&zip, &dest).is_err());
        assert!(!temp.0.join("a/evil.txt").exists());
        for evil in ["/absolu.txt", "a/../../evil.txt", "C:/evil.txt"] {
            let zip = make_zip(&[(evil, b"x")]);
            let dest = temp.0.join(unique_name("dest"));
            fs::create_dir_all(&dest).unwrap();
            let _ = extract_zip(&zip, &dest);
            assert!(!temp.0.join("evil.txt").exists(), "{evil}");
            assert!(!temp.0.join("absolu.txt").exists(), "{evil}");
        }
        assert!(walk(&temp.0).iter().all(|p| !p.ends_with("evil.txt") || p.starts_with(&temp.0)));
    }

    fn walk(dir: &Path) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                out.extend(walk(&path));
            }
            out.push(path);
        }
        out
    }

    #[test]
    fn extensions_json_tolerant_et_messages() {
        let value = parse_json_lenient(
            "\u{feff}{\"a\": \"http://x//y\", /* bloc */ \"b\": \"\\\"//\" // fin\n}".as_bytes(),
        )
        .unwrap();
        assert_eq!(value["a"], "http://x//y");
        assert_eq!(value["b"], "\"//");
        let table: HashMap<String, String> = [("name".to_owned(), "Nom".to_owned())].into();
        assert_eq!(localize("__MSG_Name__", std::slice::from_ref(&table)), "Nom");
        assert_eq!(localize("A __MSG_NAME__ B __MSG_inconnu__!", &[table]), "A Nom B !");
        assert_eq!(sanitize_name("  Mon ext (v1.2)  "), "Mon-ext-v1-2");
        assert_eq!(sanitize_name("../.."), "extension");
        assert_eq!(sanitize_name("CON"), "CON-extension");
        assert_eq!(safe_join(Path::new("x"), "../a.png"), None);
        assert_eq!(safe_join(Path::new("x"), "/img/a.png"), Some(Path::new("x").join("img").join("a.png")));
    }
}

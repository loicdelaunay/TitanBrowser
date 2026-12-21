//! Mises à jour : versions publiées sur GitHub, journal des modifications et
//! remplacement des exécutables.
//!
//! Les notes de version suivent la forme du fichier `CHANGELOG.md` : un
//! paragraphe de résumé, puis des sections `###` et des listes à puces.

use std::fmt;
use std::fs;
use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;
use sha2::{Digest, Sha256};

pub const REPOSITORY: &str = "loicdelaunay/TitanBrowser";
/// Journal embarqué : les nouveautés de la version installée restent
/// consultables hors connexion.
pub const CHANGELOG: &str = include_str!("../../CHANGELOG.md");
const MAX_DOWNLOAD_BYTES: u64 = 512 * 1024 * 1024;

/// Archive publiée pour ce système.
pub fn platform_asset_name() -> Option<&'static str> {
    if cfg!(all(windows, target_arch = "x86_64")) {
        Some("TitanFox-windows-x64.zip")
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some("TitanFox-macos-arm64.zip")
    } else {
        None
    }
}

/// Paquet d'application dans l'archive macOS.
const APP_BUNDLE: &str = "TitanFox.app";

/// Dossier d'installation que TitanFox met à jour lui-même : celui de
/// l'exécutable d'une installation portable (Windows), ou `Contents/MacOS`
/// d'un paquet TitanFox.app rangé dans un dossier modifiable (macOS :
/// `/Applications` pour un administrateur ; pas une copie en quarantaine
/// lancée depuis un emplacement temporaire). Calculé une fois.
pub fn self_update_dir(portable: bool) -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = crate::profile::exe_dir()?;
        match crate::profile::app_bundle(&dir) {
            Some(bundle) => bundle.parent().is_some_and(crate::profile::is_writable).then_some(dir),
            None => portable.then_some(dir),
        }
    })
    .clone()
}

// --- Versions ---------------------------------------------------------------

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    /// « beta.2 » dans « 1.0.0-beta.2 ».
    pub pre: Option<String>,
}

impl Version {
    /// Accepte « v1.2.3 », « 1.2 », « 1.2.3-beta.1 ».
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim().trim_start_matches(['v', 'V']);
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre.to_owned())),
            None => (text, None),
        };
        let mut numbers = core.split('.').map(|n| n.parse::<u64>());
        let major = numbers.next()?.ok()?;
        let minor = numbers.next().unwrap_or(Ok(0)).ok()?;
        let patch = numbers.next().unwrap_or(Ok(0)).ok()?;
        if numbers.next().is_some() {
            return None;
        }
        Some(Self { major, minor, patch, pre })
    }

    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).expect("version du paquet valide")
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(other.major, other.minor, other.patch))
            // Une préversion précède la version finale.
            .then_with(|| match (&self.pre, &other.pre) {
                (None, None) => std::cmp::Ordering::Equal,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (Some(_), None) => std::cmp::Ordering::Less,
                (Some(a), Some(b)) => compare_pre(a, b),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// « beta.10 » après « beta.2 » : les parties numériques se comparent en nombres.
fn compare_pre(a: &str, b: &str) -> std::cmp::Ordering {
    let mut left = a.split('.');
    let mut right = b.split('.');
    loop {
        match (left.next(), right.next()) {
            (None, None) => return std::cmp::Ordering::Equal,
            (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) => {
                let order = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(x), Ok(y)) => x.cmp(&y),
                    _ => x.cmp(y),
                };
                if order != std::cmp::Ordering::Equal {
                    return order;
                }
            },
        }
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.pre {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

// --- Versions publiées ------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
    /// « sha256:… », fourni par GitHub.
    pub digest: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: Version,
    pub name: String,
    pub body: String,
    /// Date de publication, « 2026-12-11 ».
    pub date: String,
    pub prerelease: bool,
    pub page_url: String,
    pub asset: Option<Asset>,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    name: Option<String>,
    body: Option<String>,
    published_at: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    html_url: String,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    digest: Option<String>,
}

/// Lit la réponse de l'API « releases » de GitHub. Les brouillons et les
/// étiquettes qui ne sont pas des versions sont ignorés.
pub fn parse_releases(json: &str) -> Result<Vec<Release>> {
    let releases: Vec<ApiRelease> = serde_json::from_str(json).context("réponse de GitHub illisible")?;
    let asset_name = platform_asset_name();
    Ok(releases
        .into_iter()
        .filter(|release| !release.draft)
        .filter_map(|release| {
            let version = Version::parse(&release.tag_name)?;
            let asset = release.assets.into_iter().find(|asset| Some(asset.name.as_str()) == asset_name).map(|asset| {
                Asset { name: asset.name, url: asset.browser_download_url, size: asset.size, digest: asset.digest }
            });
            Some(Release {
                name: release.name.filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("TitanFox {version}")),
                version,
                body: release.body.unwrap_or_default(),
                date: release.published_at.unwrap_or_default().chars().take(10).collect(),
                prerelease: release.prerelease,
                page_url: release.html_url,
                asset,
            })
        })
        .collect())
}

/// Versions plus récentes que `current`, la plus récente d'abord.
pub fn newer_releases(mut releases: Vec<Release>, current: &Version, include_prereleases: bool) -> Vec<Release> {
    releases.retain(|release| &release.version > current && (include_prereleases || !release.prerelease));
    releases.sort_by(|a, b| b.version.cmp(&a.version));
    if platform_asset_name().is_some() {
        keep_installable(&mut releases);
    }
    releases
}

/// Versions pas encore construites pour ce système (macOS ne l'est que sur
/// demande) : on attend la plus récente qui a son archive, et les notes des
/// versions sautées restent affichées avec elle. `releases` est trié de la
/// plus récente à la plus ancienne.
fn keep_installable(releases: &mut Vec<Release>) {
    match releases.iter().position(|release| release.asset.is_some()) {
        Some(first) => drop(releases.drain(..first)),
        None => releases.clear(),
    }
}

/// Variable d'environnement : fichier JSON (même format que l'API GitHub)
/// lu à la place de GitHub, pour essayer la page des mises à jour.
pub const ENV_FEED: &str = "TITANFOX_UPDATE_FEED";

pub fn fetch_releases() -> Result<Vec<Release>> {
    if let Some(feed) = std::env::var_os(ENV_FEED).filter(|f| !f.is_empty()) {
        let text = fs::read_to_string(&feed).with_context(|| format!("lecture de {}", feed.to_string_lossy()))?;
        return parse_releases(&text);
    }
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let url = format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page=30");
    let body = agent
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .context("GitHub injoignable")?
        .body_mut()
        .with_config()
        .limit(8 * 1024 * 1024)
        .read_to_string()?;
    parse_releases(&body)
}

// --- Journal des modifications ----------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading(String),
    Bullet(String),
    Paragraph(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Notes {
    /// Premier paragraphe, avant toute section ou liste.
    pub summary: String,
    /// La suite.
    pub blocks: Vec<Block>,
}

/// Découpe des notes Markdown simples : titres, listes, paragraphes.
pub fn parse_notes(body: &str) -> Notes {
    let mut notes = Notes::default();
    let mut paragraph = String::new();
    let mut seen_structure = false;

    fn flush(paragraph: &mut String, notes: &mut Notes, seen_structure: bool) {
        let text = paragraph.trim().to_owned();
        paragraph.clear();
        if text.is_empty() {
            return;
        }
        if !seen_structure && notes.summary.is_empty() {
            notes.summary = text;
        } else {
            notes.blocks.push(Block::Paragraph(text));
        }
    }

    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush(&mut paragraph, &mut notes, seen_structure);
        } else if let Some(heading) = trimmed.strip_prefix('#') {
            flush(&mut paragraph, &mut notes, seen_structure);
            seen_structure = true;
            notes.blocks.push(Block::Heading(heading.trim_start_matches('#').trim().to_owned()));
        } else if let Some(item) = trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")) {
            flush(&mut paragraph, &mut notes, seen_structure);
            seen_structure = true;
            notes.blocks.push(Block::Bullet(item.trim().to_owned()));
        } else if line.starts_with("  ") && matches!(notes.blocks.last(), Some(Block::Bullet(_))) && paragraph.is_empty() {
            // Suite d'une puce sur plusieurs lignes.
            if let Some(Block::Bullet(text)) = notes.blocks.last_mut() {
                text.push(' ');
                text.push_str(trimmed);
            }
        } else {
            if !paragraph.is_empty() {
                paragraph.push(' ');
            }
            paragraph.push_str(trimmed);
        }
    }
    flush(&mut paragraph, &mut notes, seen_structure);
    notes
}

/// Mise en forme dans le texte : `**gras**`, `*italique*` et `` `code` ``.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Emphasis {
    Strong,
    Italic,
    Code,
}

/// Retire les marques et renvoie les plages mises en forme (en octets).
pub fn inline_spans(text: &str) -> (String, Vec<(std::ops::Range<usize>, Emphasis)>) {
    let mut out = String::with_capacity(text.len());
    let mut spans = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        // La marque qui commence le plus tôt ; à égalité, la plus longue
        // (« ** » avant « * »).
        let next = [("**", Emphasis::Strong), ("`", Emphasis::Code), ("*", Emphasis::Italic)]
            .into_iter()
            .filter_map(|(mark, kind)| {
                let start = rest.find(mark)?;
                let end = rest[start + mark.len()..].find(mark)? + start + mark.len();
                (end > start + mark.len()).then_some((start, end, mark.len(), kind))
            })
            .min_by_key(|(start, _, len, _)| (*start, std::cmp::Reverse(*len)));
        let Some((start, end, mark_len, kind)) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let inner = &rest[start + mark_len..end];
        spans.push((out.len()..out.len() + inner.len(), kind));
        out.push_str(inner);
        rest = &rest[end + mark_len..];
    }
    (out, spans)
}

/// Section d'une version dans `CHANGELOG.md` (« ## 0.2.0 — 2026-12-11 »),
/// sans son titre.
pub fn changelog_section(changelog: &str, version: &Version) -> Option<String> {
    let mut section: Option<Vec<&str>> = None;
    for line in changelog.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            if section.is_some() {
                break;
            }
            let tag = title.split_whitespace().next().unwrap_or_default();
            if Version::parse(tag).as_ref() == Some(version) {
                section = Some(Vec::new());
            }
        } else if let Some(lines) = section.as_mut() {
            lines.push(line);
        }
    }
    section.map(|lines| lines.join("\n").trim().to_owned())
}

// --- Installation -----------------------------------------------------------

pub fn verify_digest(bytes: &[u8], digest: &str) -> Result<()> {
    let Some(expected) = digest.strip_prefix("sha256:") else {
        bail!("empreinte d'un type inconnu : {digest}");
    };
    let actual: String = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    if !actual.eq_ignore_ascii_case(expected) {
        bail!("l'archive téléchargée est corrompue (empreinte différente)");
    }
    Ok(())
}

/// Seuls ces fichiers de l'archive sont installés (les exécutables sans
/// extension hors de Windows compris).
fn installable(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".exe", ".dll", ".md", ".txt"].iter().any(|ext| lower.ends_with(ext))
        || (!cfg!(windows) && ["titanfox", "titanfox-engine"].contains(&lower.as_str()))
}

/// Télécharge l'archive et la décompresse dans `staging`. `progress` reçoit
/// les octets reçus.
pub fn download(asset: &Asset, staging: &Path, mut progress: impl FnMut(u64)) -> Result<Vec<PathBuf>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(600)))
        .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let mut response = agent.get(&asset.url).call().context("téléchargement impossible")?;
    let mut reader = response.body_mut().with_config().limit(MAX_DOWNLOAD_BYTES).reader();
    let mut bytes = Vec::with_capacity(asset.size as usize);
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        bytes.extend_from_slice(&buffer[..read]);
        progress(bytes.len() as u64);
    }
    if let Some(digest) = &asset.digest {
        verify_digest(&bytes, digest)?;
    } else if bytes.len() as u64 != asset.size {
        bail!("téléchargement incomplet");
    }
    extract(&bytes, staging)
}

/// Décompresse les fichiers installables de l'archive à plat dans `dest`
/// (sous macOS : le paquet TitanFox.app entier).
pub fn extract(zip_bytes: &[u8], dest: &Path) -> Result<Vec<PathBuf>> {
    if cfg!(target_os = "macos") {
        return extract_app_bundle(zip_bytes, dest);
    }
    let _ = fs::remove_dir_all(dest);
    fs::create_dir_all(dest)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).context("archive illisible")?;
    let mut files = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        if entry.is_dir() {
            continue;
        }
        // `enclosed_name` refuse les chemins qui sortiraient du dossier.
        let Some(name) = entry.enclosed_name().and_then(|p| p.file_name().map(PathBuf::from)) else {
            continue;
        };
        if !installable(&name.to_string_lossy()) {
            continue;
        }
        let path = dest.join(&name);
        let mut out = fs::File::create(&path)?;
        std::io::copy(&mut entry, &mut out)?;
        files.push(path);
    }
    let shell = format!("titanfox{}", std::env::consts::EXE_SUFFIX);
    if !files.iter().any(|f| f.file_name().is_some_and(|n| n == shell.as_str())) {
        bail!("l'archive ne contient pas {shell}");
    }
    Ok(files)
}

/// macOS : décompresse le paquet `TitanFox.app` de l'archive dans `dest`,
/// avec son arborescence et ses droits d'exécution.
pub fn extract_app_bundle(zip_bytes: &[u8], dest: &Path) -> Result<Vec<PathBuf>> {
    let _ = fs::remove_dir_all(dest);
    fs::create_dir_all(dest)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).context("archive illisible")?;
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index)?;
        // `enclosed_name` refuse les chemins qui sortiraient du dossier ;
        // seul le paquet est extrait (pas « __MACOSX/ » ni les « ._* »).
        let Some(relative) = entry.enclosed_name() else { continue };
        let in_bundle = relative.components().next().is_some_and(|part| part.as_os_str() == APP_BUNDLE);
        let resource_fork = relative.file_name().is_some_and(|name| name.to_string_lossy().starts_with("._"));
        if !in_bundle || resource_fork {
            continue;
        }
        let path = dest.join(&relative);
        if entry.is_dir() {
            fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        if entry.is_symlink() {
            // Lien relatif interne au paquet (cadres d'application) ; un lien
            // absolu ou qui remonte hors du paquet est ignoré.
            let mut target = String::new();
            entry.read_to_string(&mut target)?;
            let inside = !target.starts_with('/') && relative.parent().is_some_and(|dir| {
                let depth = dir.components().count() as isize;
                let ups = target.split('/').filter(|part| *part == "..").count() as isize;
                ups < depth
            });
            #[cfg(unix)]
            if inside {
                std::os::unix::fs::symlink(&target, &path)?;
            }
            #[cfg(not(unix))]
            let _ = inside;
            continue;
        }
        let mut out = fs::File::create(&path)?;
        std::io::copy(&mut entry, &mut out)?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(mode & 0o777))?;
        }
    }
    let bundle = dest.join(APP_BUNDLE);
    // Exécutable macOS, sans extension (quel que soit le système qui teste).
    if !bundle.join("Contents/MacOS/titanfox").is_file() {
        bail!("l'archive ne contient pas {APP_BUNDLE}");
    }
    Ok(vec![bundle])
}

/// Met les fichiers préparés à la place des anciens. Un exécutable en cours
/// d'utilisation ne peut pas être remplacé sous Windows, mais il peut être
/// renommé : l'ancien devient `*.old`, supprimé au démarrage suivant. Sous
/// macOS, c'est le paquet TitanFox.app entier qui est remplacé.
///
/// En cas d'échec, tout revient à sa place, fichiers préparés compris : un
/// nouvel essai n'a rien à télécharger.
pub fn apply(staged: &[PathBuf], install_dir: &Path) -> Result<()> {
    if let [bundle] = staged
        && bundle.is_dir()
    {
        let target = crate::profile::app_bundle(install_dir).context("paquet TitanFox.app introuvable")?;
        return replace_bundle(bundle, &target);
    }
    // Fichier préparé, sa destination, et l'ancien mis de côté.
    let mut done: Vec<(&PathBuf, PathBuf, Option<PathBuf>)> = Vec::new();
    let result = (|| -> Result<()> {
        for file in staged {
            let name = file.file_name().context("fichier sans nom")?;
            let target = install_dir.join(name);
            let backup = if target.exists() {
                let old = free_old_path(&target);
                rename_with_retries(&target, &old).with_context(|| format!("{} n'a pas pu être remplacé", target.display()))?;
                Some(old)
            } else {
                None
            };
            done.push((file, target.clone(), backup));
            fs::rename(file, &target).or_else(|_| fs::copy(file, &target).map(|_| ()))?;
        }
        Ok(())
    })();
    if result.is_err() {
        // Retour à l'état précédent.
        for (file, target, backup) in done.into_iter().rev() {
            if file.exists() || fs::rename(&target, file).is_err() {
                let _ = fs::remove_file(&target);
            }
            if let Some(backup) = backup {
                let _ = fs::rename(&backup, &target);
            }
        }
    }
    result
}

/// macOS : met le nouveau paquet à la place de l'ancien. Une application
/// en service peut être déplacée : l'ancien paquet est gardé de côté
/// (caché, voir [`bundle_backup`]) jusqu'au démarrage suivant.
fn replace_bundle(new: &Path, target: &Path) -> Result<()> {
    let backup = bundle_backup(target).context("paquet sans nom")?;
    let _ = fs::remove_dir_all(&backup);
    fs::rename(target, &backup).with_context(|| format!("{} n'a pas pu être remplacé", target.display()))?;
    // Même volume en général ; sinon, copie.
    let moved = fs::rename(new, target).or_else(|_| copy_dir(new, target));
    if let Err(error) = moved {
        let _ = fs::remove_dir_all(target);
        let _ = fs::rename(&backup, target);
        return Err(error).context("installation du nouveau paquet TitanFox.app");
    }
    Ok(())
}

/// Ancien paquet gardé à côté du nouveau : `.TitanFox.app.old` (caché).
fn bundle_backup(bundle: &Path) -> Option<PathBuf> {
    let name = bundle.file_name()?.to_string_lossy().into_owned();
    Some(bundle.with_file_name(format!(".{name}.old")))
}

/// Copie récursive (droits compris), liens symboliques recopiés tels quels.
fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_dir() {
            copy_dir(&source, &target)?;
        } else if kind.is_symlink() {
            #[cfg(unix)]
            std::os::unix::fs::symlink(fs::read_link(&source)?, &target)?;
        } else {
            fs::copy(&source, &target)?;
        }
    }
    Ok(())
}

/// Où mettre de côté l'ancien `path` : `*.old`, sinon `*.1.old`, `*.2.old`…
/// Un processus resté en route depuis la mise à jour précédente tient encore
/// son `*.old` : Windows refuse alors de l'effacer, et de l'écraser.
fn free_old_path(path: &Path) -> PathBuf {
    let candidate = |index: u32| {
        let mut name = path.as_os_str().to_owned();
        name.push(if index == 0 { ".old".to_owned() } else { format!(".{index}.old") });
        PathBuf::from(name)
    };
    (0..50)
        .map(candidate)
        .find(|old| {
            let _ = fs::remove_file(old);
            !old.exists()
        })
        .unwrap_or_else(|| candidate(0))
}

/// Renomme, avec quelques essais : un antivirus peut tenir un exécutable
/// quelques instants.
fn rename_with_retries(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..4 {
        match fs::rename(from, to) {
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(150));
            },
            result => return result,
        }
    }
    fs::rename(from, to)
}

/// Supprime les anciens exécutables (ou l'ancien paquet macOS) laissés par
/// une mise à jour précédente.
pub fn cleanup(install_dir: &Path) {
    if let Some(backup) = crate::profile::app_bundle(install_dir).and_then(|bundle| bundle_backup(&bundle)) {
        let _ = fs::remove_dir_all(backup);
    }
    let Ok(entries) = fs::read_dir(install_dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "old") {
            let _ = fs::remove_file(path);
        }
    }
}

// --- Mise à jour préparée ---------------------------------------------------
//
// La nouvelle version est téléchargée et décompressée en arrière-plan dans
// le dossier de préparation, sans toucher aux exécutables en service : une
// fenêtre ouverte entre-temps lance encore un moteur de la même version que
// le shell. Les fichiers sont mis en place au redémarrage (bouton
// « Redémarrer ») ou, à défaut, au lancement suivant de TitanFox.

/// Dossier de préparation, dans le dossier de données du profil.
pub const STAGING_DIR: &str = "update";
/// Fichier du dossier de préparation qui donne la version prête.
const STAGED_MARKER: &str = "version.txt";

/// Note que le dossier de préparation contient `version`, complète.
pub fn mark_staged(staging: &Path, version: &Version) -> Result<()> {
    fs::write(staging.join(STAGED_MARKER), version.to_string()).context("préparation de la mise à jour")
}

/// Version prête dans le dossier de préparation, avec ses fichiers.
pub fn staged(staging: &Path) -> Option<(Version, Vec<PathBuf>)> {
    let version = Version::parse(&fs::read_to_string(staging.join(STAGED_MARKER)).ok()?)?;
    let mut files: Vec<PathBuf> = fs::read_dir(staging)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        // Des fichiers, ou le paquet TitanFox.app (macOS).
        .filter(|path| path.file_name().is_some_and(|name| name != STAGED_MARKER))
        .collect();
    files.sort();
    Some((version, files))
}

/// Met en place la version préparée si elle est plus récente que `current`
/// et renvoie cette version. Le dossier de préparation est ensuite vidé,
/// sauf si l'installation a échoué : elle peut être retentée.
pub fn apply_staged(staging: &Path, install_dir: &Path, current: &Version) -> Result<Option<Version>> {
    let ready = staged(staging).filter(|(version, files)| version > current && !files.is_empty());
    let result = match ready {
        Some((version, files)) => apply(&files, install_dir).map(|()| Some(version)),
        None => Ok(None),
    };
    if result.is_ok() {
        let _ = fs::remove_dir_all(staging);
    }
    result
}

/// Chemin du shell dans le dossier d'installation (celui de la nouvelle
/// version une fois les fichiers en place).
pub fn shell_path(install_dir: &Path) -> PathBuf {
    install_dir.join(format!("titanfox{}", std::env::consts::EXE_SUFFIX))
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_parse_and_order() {
        assert_eq!(v("v1.2.3"), Version { major: 1, minor: 2, patch: 3, pre: None });
        assert_eq!(v("0.3"), v("0.3.0"));
        assert!(Version::parse("1.x").is_none());
        assert!(Version::parse("1.2.3.4").is_none());
        assert!(Version::parse("nightly").is_none());
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("1.0.0-rc.1"));
        assert!(v("1.0.0-beta.10") > v("1.0.0-beta.2"));
        assert!(v("1.0.0-beta") > v("1.0.0-alpha.5"));
        assert_eq!(v("2.0.0-rc.1").to_string(), "2.0.0-rc.1");
        assert_eq!(Version::current().to_string(), env!("CARGO_PKG_VERSION"));
    }

    const RELEASES: &str = r#"[
      { "tag_name": "v0.4.0-beta.1", "name": "", "body": "Bêta.", "published_at": "2026-12-20T10:00:00Z",
        "prerelease": true, "draft": false, "html_url": "https://example.test/b", "assets": [] },
      { "tag_name": "v0.3.0", "name": "TitanFox 0.3", "body": "Résumé.\n\n### Nouveautés\n- A", "published_at": "2026-12-15T10:00:00Z",
        "prerelease": false, "draft": false, "html_url": "https://example.test/3",
        "assets": [ { "name": "TitanFox-windows-x64.zip", "browser_download_url": "https://example.test/3.zip", "size": 10, "digest": "sha256:ab" },
                    { "name": "autre.zip", "browser_download_url": "https://example.test/x.zip", "size": 1, "digest": null } ] },
      { "tag_name": "v9.9.9", "body": "", "draft": true, "html_url": "https://example.test/d", "assets": [] },
      { "tag_name": "nightly", "body": "", "html_url": "https://example.test/n", "assets": [] },
      { "tag_name": "v0.1.0", "body": null, "published_at": null, "html_url": "https://example.test/1", "assets": [] }
    ]"#;

    #[test]
    fn releases_are_parsed_and_filtered() {
        let releases = parse_releases(RELEASES).unwrap();
        assert_eq!(releases.len(), 3, "brouillon et étiquette « nightly » ignorés");
        let stable = &releases[1];
        assert_eq!(stable.name, "TitanFox 0.3");
        assert_eq!(stable.date, "2026-12-15");
        if cfg!(all(windows, target_arch = "x86_64")) {
            assert_eq!(stable.asset.as_ref().unwrap().url, "https://example.test/3.zip");
        }
        assert_eq!(releases[0].name, "TitanFox 0.4.0-beta.1");

        let newer = newer_releases(releases.clone(), &v("0.2.0"), false);
        assert_eq!(newer.iter().map(|r| r.version.to_string()).collect::<Vec<_>>(), ["0.3.0"]);
        let with_beta = newer_releases(releases.clone(), &v("0.2.0"), true);
        // Système avec archive publiée : la bêta, sans archive, est sautée.
        let first = if platform_asset_name().is_some() { v("0.3.0") } else { v("0.4.0-beta.1") };
        assert_eq!(with_beta[0].version, first);
        assert!(newer_releases(releases, &v("0.4.0"), true).is_empty());
    }

    #[test]
    fn notes_have_a_summary_then_details() {
        let notes = parse_notes(
            "Une version **rapide** et plus\nsûre.\n\n### Nouveautés\n- Onglets en veille\n- Import des `marque-pages`\n  depuis Chrome\n\nAutre paragraphe.\n\n## Corrections\n* Plantage au démarrage",
        );
        assert_eq!(notes.summary, "Une version **rapide** et plus sûre.");
        assert_eq!(
            notes.blocks,
            [
                Block::Heading("Nouveautés".into()),
                Block::Bullet("Onglets en veille".into()),
                Block::Bullet("Import des `marque-pages` depuis Chrome".into()),
                Block::Paragraph("Autre paragraphe.".into()),
                Block::Heading("Corrections".into()),
                Block::Bullet("Plantage au démarrage".into()),
            ]
        );
        let without_summary = parse_notes("### Nouveautés\n- A\n\nFin.");
        assert_eq!(without_summary.summary, "");
        assert_eq!(without_summary.blocks.last(), Some(&Block::Paragraph("Fin.".into())));
    }

    #[test]
    fn inline_marks_become_spans() {
        let (text, spans) = inline_spans("Un **mot** et `du_code` puis **fin**");
        assert_eq!(text, "Un mot et du_code puis fin");
        assert_eq!(spans, [(3..6, Emphasis::Strong), (10..17, Emphasis::Code), (23..26, Emphasis::Strong)]);
        let (text, spans) = inline_spans("pas de **fermeture");
        assert_eq!((text.as_str(), spans.len()), ("pas de **fermeture", 0));
        let (text, _) = inline_spans("é **à** ü");
        assert_eq!(text, "é à ü");
        let (text, spans) = inline_spans("Cliquez sur *Redémarrer* puis **ok** (*Réglages › Mises à jour*)");
        assert_eq!(text, "Cliquez sur Redémarrer puis ok (Réglages › Mises à jour)");
        assert_eq!(spans.iter().map(|(_, kind)| *kind).collect::<Vec<_>>(), [Emphasis::Italic, Emphasis::Strong, Emphasis::Italic]);
        assert_eq!(&text[spans[0].0.clone()], "Redémarrer");
        let (text, spans) = inline_spans("5 * 3 = 15");
        assert_eq!((text.as_str(), spans.len()), ("5 * 3 = 15", 0));
    }

    #[test]
    fn changelog_sections_are_found_by_version() {
        let changelog = "# Journal\n\n## 0.2.0 — 2026-12-11\n\nRésumé deux.\n\n### Nouveautés\n- X\n\n## 0.1.0 — 2026-12-10\n\nRésumé un.\n";
        assert_eq!(changelog_section(changelog, &v("0.2.0")).unwrap(), "Résumé deux.\n\n### Nouveautés\n- X");
        assert_eq!(changelog_section(changelog, &v("0.1.0")).unwrap(), "Résumé un.");
        assert!(changelog_section(changelog, &v("0.3.0")).is_none());
        // Le journal embarqué décrit la version compilée.
        assert!(changelog_section(CHANGELOG, &Version::current()).is_some());
    }

    #[test]
    fn digests_are_checked() {
        let digest = "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        assert!(verify_digest(b"hello", digest).is_ok());
        assert!(verify_digest(b"hellO", digest).is_err());
        assert!(verify_digest(b"hello", "md5:x").is_err());
    }

    fn zip_with(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, data) in files {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("titanfox-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn archives_are_extracted_flat_and_safely() {
        let shell = format!("titanfox{}", std::env::consts::EXE_SUFFIX);
        let bytes = zip_with(&[
            (&format!("TitanFox/{shell}"), b"new shell"),
            ("TitanFox/README.md", b"doc"),
            ("../../evil.exe", b"x"),
            ("TitanFox/script.ps1", b"x"),
        ]);
        let dir = temp("extract");
        let files = extract(&bytes, &dir.join("staging")).unwrap();
        let mut names: Vec<_> = files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, ["README.md".to_owned(), shell]);
        assert!(!dir.join("evil.exe").exists());
        assert!(extract(&zip_with(&[("README.md", b"x")]), &dir.join("s2")).is_err(), "archive sans le shell");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn apply_swaps_files_and_cleanup_removes_old_ones() {
        let dir = temp("apply");
        let install = dir.join("app");
        let staging = dir.join("staging");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(install.join("titanfox.exe"), b"old").unwrap();
        fs::write(staging.join("titanfox.exe"), b"new").unwrap();
        fs::write(staging.join("README.md"), b"doc").unwrap();

        apply(&[staging.join("titanfox.exe"), staging.join("README.md")], &install).unwrap();
        assert_eq!(fs::read(install.join("titanfox.exe")).unwrap(), b"new");
        assert_eq!(fs::read(install.join("titanfox.exe.old")).unwrap(), b"old");
        assert!(install.join("README.md").exists());

        cleanup(&install);
        assert!(!install.join("titanfox.exe.old").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_install_changes_nothing_and_can_be_retried() {
        let dir = temp("retry");
        let install = dir.join("app");
        let staging = dir.join("data").join(STAGING_DIR);
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::write(install.join("a.exe"), b"old").unwrap();
        fs::write(staging.join("a.exe"), b"new").unwrap();
        fs::write(staging.join("b.exe"), b"new").unwrap();
        mark_staged(&staging, &v("0.4.1")).unwrap();
        // Un dossier à la place de « b.exe » et de toutes ses sauvegardes.
        for name in std::iter::once("b.exe".to_owned())
            .chain(std::iter::once("b.exe.old".to_owned()))
            .chain((1..50).map(|index| format!("b.exe.{index}.old")))
        {
            fs::create_dir_all(install.join(name).join("plein")).unwrap();
        }
        assert!(apply_staged(&staging, &install, &v("0.4.0")).is_err());
        assert_eq!(fs::read(install.join("a.exe")).unwrap(), b"old");
        assert_eq!(staged(&staging).unwrap().1.len(), 2, "rien à télécharger de nouveau");

        fs::remove_dir_all(install.join("b.exe.old")).unwrap();
        assert_eq!(apply_staged(&staging, &install, &v("0.4.0")).unwrap(), Some(v("0.4.1")));
        assert_eq!(fs::read(install.join("b.exe")).unwrap(), b"new");
        fs::remove_dir_all(dir).unwrap();
    }

    /// Panne de la 0.5.14 : un moteur de la mise à jour précédente tournait
    /// encore depuis son `.old`.
    #[cfg(windows)]
    #[test]
    fn an_old_engine_still_running_does_not_block_the_update() {
        let dir = temp("running");
        let install = dir.join("app");
        let staging = dir.join("staging");
        fs::create_dir_all(&install).unwrap();
        fs::create_dir_all(&staging).unwrap();
        let system = std::env::var("SystemRoot").unwrap();
        let ping = Path::new(&system).join("System32").join("PING.EXE");
        let (target, old) = (install.join("titanfox-webview.exe"), install.join("titanfox-webview.exe.old"));
        fs::copy(&ping, &old).unwrap();
        fs::copy(&ping, &target).unwrap();
        let run = |path: &Path| {
            std::process::Command::new(path).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()
        };
        let (mut stale, mut current) = (run(&old), run(&target));
        fs::write(staging.join("titanfox-webview.exe"), b"new").unwrap();

        // Ce que faisait la version précédente : « Accès refusé ».
        assert!(fs::remove_file(&old).is_err());
        assert_eq!(fs::rename(&target, &old).unwrap_err().raw_os_error(), Some(5));

        let result = apply(&[staging.join("titanfox-webview.exe")], &install);
        let _ = (stale.kill(), current.kill(), stale.wait(), current.wait());
        result.unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn staged_updates_are_applied_once_and_only_when_newer() {
        let dir = temp("staged");
        let install = dir.join("app");
        let staging = dir.join("data").join(STAGING_DIR);
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("titanfox.exe"), b"old").unwrap();

        // Rien de préparé : rien ne change.
        assert_eq!(apply_staged(&staging, &install, &v("0.4.0")).unwrap(), None);

        // Téléchargement interrompu (pas de marque) : ignoré et effacé.
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("titanfox.exe"), b"partial").unwrap();
        assert!(staged(&staging).is_none());
        assert_eq!(apply_staged(&staging, &install, &v("0.4.0")).unwrap(), None);
        assert!(!staging.exists());
        assert_eq!(fs::read(install.join("titanfox.exe")).unwrap(), b"old");

        // Version préparée, plus récente : mise en place, dossier vidé.
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("titanfox.exe"), b"new").unwrap();
        mark_staged(&staging, &v("0.4.1")).unwrap();
        let (version, files) = staged(&staging).unwrap();
        assert_eq!((version, files.len()), (v("0.4.1"), 1), "la marque n'est pas un fichier à installer");
        assert_eq!(apply_staged(&staging, &install, &v("0.4.0")).unwrap(), Some(v("0.4.1")));
        assert_eq!(fs::read(install.join("titanfox.exe")).unwrap(), b"new");
        assert!(!staging.exists());

        // Version préparée mais déjà installée : effacée sans rien toucher.
        fs::create_dir_all(&staging).unwrap();
        fs::write(staging.join("titanfox.exe"), b"same").unwrap();
        mark_staged(&staging, &v("0.4.1")).unwrap();
        assert_eq!(apply_staged(&staging, &install, &v("0.4.1")).unwrap(), None);
        assert_eq!(fs::read(install.join("titanfox.exe")).unwrap(), b"new");
        assert!(!staging.exists());
        assert_eq!(shell_path(&install), install.join(format!("titanfox{}", std::env::consts::EXE_SUFFIX)));
        fs::remove_dir_all(dir).unwrap();
    }

    fn release(version: &str, with_asset: bool) -> Release {
        Release {
            version: v(version),
            name: format!("TitanFox {version}"),
            body: String::new(),
            date: String::new(),
            prerelease: false,
            page_url: String::new(),
            asset: with_asset.then(|| Asset {
                name: "TitanFox-macos-arm64.zip".into(),
                url: format!("https://example.test/{version}.zip"),
                size: 1,
                digest: None,
            }),
        }
    }

    #[test]
    fn versions_not_built_for_this_system_wait() {
        // 0.6.0 n'a pas (encore) d'archive pour ce système : la proposition
        // est 0.5.10, et les notes de 0.5.9 (sautée) restent avec elle.
        let mut releases = vec![release("0.6.0", false), release("0.5.10", true), release("0.5.9", false)];
        keep_installable(&mut releases);
        let versions: Vec<_> = releases.iter().map(|r| r.version.to_string()).collect();
        assert_eq!(versions, ["0.5.10", "0.5.9"]);

        let mut none = vec![release("0.6.0", false)];
        keep_installable(&mut none);
        assert!(none.is_empty(), "rien à installer : pas de proposition");
    }

    /// Archive comme celle de `ditto -c -k --keepParent TitanFox.app`.
    fn mac_zip() -> Vec<u8> {
        use zip::write::SimpleFileOptions;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let exec = SimpleFileOptions::default().unix_permissions(0o755);
        let plain = SimpleFileOptions::default().unix_permissions(0o644);
        writer.add_directory("TitanFox.app/Contents/MacOS/", plain).unwrap();
        writer.start_file("TitanFox.app/Contents/MacOS/titanfox", exec).unwrap();
        writer.write_all(b"new shell").unwrap();
        writer.start_file("TitanFox.app/Contents/Info.plist", plain).unwrap();
        writer.write_all(b"<plist/>").unwrap();
        writer.start_file("TitanFox.app/Contents/Resources/._TitanFox.icns", plain).unwrap();
        writer.write_all(b"fork").unwrap();
        writer.start_file("__MACOSX/TitanFox.app/._Info.plist", plain).unwrap();
        writer.write_all(b"fork").unwrap();
        writer.add_symlink("TitanFox.app/Contents/Current", "MacOS", plain).unwrap();
        writer.add_symlink("TitanFox.app/Contents/Escape", "../../../etc", plain).unwrap();
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn mac_bundle_is_extracted_whole() {
        let dir = temp("mac-extract");
        let staging = dir.join("staging");
        let files = extract_app_bundle(&mac_zip(), &staging).unwrap();
        let bundle = staging.join("TitanFox.app");
        assert_eq!(files, std::slice::from_ref(&bundle));
        assert_eq!(fs::read(bundle.join("Contents/MacOS/titanfox")).unwrap(), b"new shell");
        assert!(bundle.join("Contents/Info.plist").is_file());
        assert!(!bundle.join("Contents/Resources/._TitanFox.icns").exists(), "pas de fourches de ressources");
        assert!(!staging.join("__MACOSX").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(bundle.join("Contents/MacOS/titanfox")).unwrap().permissions().mode();
            assert_eq!(mode & 0o111, 0o111, "le shell reste exécutable");
            assert_eq!(fs::read_link(bundle.join("Contents/Current")).unwrap(), Path::new("MacOS"));
            assert!(fs::symlink_metadata(bundle.join("Contents/Escape")).is_err(), "lien vers l'extérieur ignoré");
        }
        assert!(extract_app_bundle(&zip_with(&[("TitanFox.app/Contents/Info.plist", b"x")]), &dir.join("s2")).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn mac_bundle_is_replaced_and_old_one_cleaned_up() {
        let dir = temp("mac-apply");
        let install = dir.join("Applications/TitanFox.app/Contents/MacOS");
        fs::create_dir_all(&install).unwrap();
        fs::write(install.join("titanfox"), b"old").unwrap();
        let staging = dir.join("staging");
        extract_app_bundle(&mac_zip(), &staging).unwrap();
        mark_staged(&staging, &v("0.6.0")).unwrap();

        assert_eq!(apply_staged(&staging, &install, &v("0.5.9")).unwrap(), Some(v("0.6.0")));
        assert_eq!(fs::read(install.join("titanfox")).unwrap(), b"new shell");
        let backup = dir.join("Applications/.TitanFox.app.old");
        assert_eq!(fs::read(backup.join("Contents/MacOS/titanfox")).unwrap(), b"old");
        assert!(!staging.exists());

        cleanup(&install);
        assert!(!backup.exists());
        assert!(install.join("titanfox").is_file());
        fs::remove_dir_all(dir).unwrap();
    }
}

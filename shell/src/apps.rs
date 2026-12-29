//! Applications web (PWA) : lecture du manifeste, choix et préparation de
//! l'icône, raccourci dans le menu Démarrer.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use serde::Deserialize;
use url::Url;

/// Taille de l'icône conservée (aperçu, base, raccourci).
pub const ICON_SIZE: u32 = 256;
const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_ICON_BYTES: u64 = 5 * 1024 * 1024;

/// Script exécuté dans la page pour trouver son manifeste et ses icônes.
pub const PAGE_INFO_SCRIPT: &str = r#"(() => {
  const abs = (href) => { try { return new URL(href, document.baseURI).href; } catch (e) { return null; } };
  const manifest = document.querySelector('link[rel~="manifest"]');
  const icons = Array.from(document.querySelectorAll(
      'link[rel~="icon"], link[rel="apple-touch-icon"], link[rel="apple-touch-icon-precomposed"]'))
    .map((link) => ({ src: abs(link.getAttribute('href')), sizes: link.getAttribute('sizes') || '', type: link.getAttribute('type') || '' }))
    .filter((icon) => icon.src);
  const theme = document.querySelector('meta[name="theme-color"]');
  return JSON.stringify({
    url: location.href,
    title: document.title,
    manifest: manifest ? abs(manifest.getAttribute('href')) : null,
    icons: icons,
    theme_color: theme ? theme.getAttribute('content') : null,
  });
})()"#;

/// Ce que la page dit d'elle-même (résultat de [`PAGE_INFO_SCRIPT`]).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct PageInfo {
    pub url: String,
    #[serde(default)]
    pub title: String,
    pub manifest: Option<String>,
    #[serde(default)]
    pub icons: Vec<IconRef>,
    pub theme_color: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct IconRef {
    pub src: String,
    #[serde(default)]
    pub sizes: String,
    #[serde(default, rename = "type")]
    pub mime: String,
    #[serde(default)]
    pub purpose: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Manifest {
    pub name: Option<String>,
    pub short_name: Option<String>,
    pub start_url: Option<String>,
    #[serde(default)]
    pub icons: Vec<IconRef>,
    pub theme_color: Option<String>,
    pub background_color: Option<String>,
}

/// Application prête à être installée, affichée dans la boîte de dialogue.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub name: String,
    pub start_url: String,
    pub theme_color: Option<u32>,
    /// Icône carrée de [`ICON_SIZE`] pixels, en PNG.
    pub icon_png: Option<Vec<u8>>,
    /// Le site déclare un manifeste d'application.
    pub has_manifest: bool,
}

/// Lit le résultat du script : une chaîne JSON, elle-même encodée en JSON
/// par le moteur.
pub fn parse_page_info(eval_result: &str) -> Result<PageInfo> {
    let inner: String = serde_json::from_str(eval_result).context("réponse du script inattendue")?;
    serde_json::from_str(&inner).context("informations de la page illisibles")
}

pub fn parse_manifest(json: &str, manifest_url: &Url) -> Result<Manifest> {
    let mut manifest: Manifest = serde_json::from_str(json).context("manifeste illisible")?;
    // Les adresses du manifeste sont relatives à lui.
    manifest.start_url = manifest.start_url.as_deref().and_then(|u| manifest_url.join(u).ok()).map(String::from);
    for icon in &mut manifest.icons {
        if let Ok(url) = manifest_url.join(&icon.src) {
            icon.src = url.into();
        }
    }
    Ok(manifest)
}

/// « #rgb », « #rrggbb » ou « #rrggbbaa » (l'opacité est ignorée).
pub fn parse_color(text: &str) -> Option<u32> {
    let hex = text.trim().strip_prefix('#')?;
    let expanded: String = match hex.len() {
        3 | 4 => hex.chars().take(3).flat_map(|c| [c, c]).collect(),
        6 | 8 => hex[..6].to_owned(),
        _ => return None,
    };
    u32::from_str_radix(&expanded, 16).ok()
}

/// Plus grand côté annoncé (« 192x192 512x512 », « any » pour une icône
/// vectorielle).
fn declared_size(icon: &IconRef) -> u32 {
    icon.sizes
        .split_whitespace()
        .filter_map(|size| {
            if size.eq_ignore_ascii_case("any") {
                return Some(1024);
            }
            let (w, h) = size.to_ascii_lowercase().split_once('x').map(|(w, h)| (w.to_owned(), h.to_owned()))?;
            Some(w.parse::<u32>().ok()?.max(h.parse::<u32>().ok()?))
        })
        .max()
        .unwrap_or(0)
}

/// Le format peut-il être décodé ? (Les icônes SVG ne le sont pas.)
fn decodable(icon: &IconRef) -> bool {
    let src = icon.src.to_ascii_lowercase();
    !(icon.mime.contains("svg") || src.split(['?', '#']).next().unwrap_or_default().ends_with(".svg"))
}

/// Icônes à essayer, la meilleure d'abord : les icônes « masquables » sont
/// rognées par le système et passent après les autres ; on préfère la plus
/// petite qui atteint [`ICON_SIZE`], sinon la plus grande.
pub fn rank_icons(icons: &[IconRef]) -> Vec<IconRef> {
    let mut ranked: Vec<IconRef> = icons.iter().filter(|icon| decodable(icon)).cloned().collect();
    ranked.sort_by_key(|icon| {
        let maskable_only = !icon.purpose.is_empty()
            && !icon.purpose.split_whitespace().any(|p| p == "any");
        let size = declared_size(icon);
        let fits = size >= ICON_SIZE;
        (maskable_only, !fits, if fits { size } else { u32::MAX - size })
    });
    ranked
}

/// Met l'image au carré (centrée sur fond transparent) et à la taille voulue.
pub fn normalize_icon(bytes: &[u8]) -> Result<Vec<u8>> {
    let image = image::load_from_memory(bytes).context("image illisible")?;
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 {
        bail!("image vide");
    }
    let side = w.max(h);
    let mut square = RgbaImage::from_pixel(side, side, Rgba([0, 0, 0, 0]));
    image::imageops::overlay(&mut square, &image.to_rgba8(), ((side - w) / 2) as i64, ((side - h) / 2) as i64);
    let resized = DynamicImage::ImageRgba8(square).resize_exact(ICON_SIZE, ICON_SIZE, FilterType::Lanczos3);
    encode(&resized, ImageFormat::Png)
}

/// Icône de secours : un disque de la couleur du site.
pub fn placeholder_icon(color: u32) -> Vec<u8> {
    let rgba = Rgba([(color >> 16) as u8, (color >> 8) as u8, color as u8, 255]);
    let center = ICON_SIZE as f32 / 2.0;
    let image = RgbaImage::from_fn(ICON_SIZE, ICON_SIZE, |x, y| {
        let distance = ((x as f32 + 0.5 - center).powi(2) + (y as f32 + 0.5 - center).powi(2)).sqrt();
        if distance <= center - 8.0 { rgba } else { Rgba([0, 0, 0, 0]) }
    });
    encode(&DynamicImage::ImageRgba8(image), ImageFormat::Png).unwrap_or_default()
}

fn encode(image: &DynamicImage, format: ImageFormat) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    image.write_to(&mut out, format)?;
    Ok(out.into_inner())
}

/// Icône Windows (.ico) à plusieurs tailles, à partir du PNG conservé.
pub fn ico_from_png(png: &[u8]) -> Result<Vec<u8>> {
    use image::codecs::ico::{IcoEncoder, IcoFrame};
    let image = image::load_from_memory(png)?;
    let frames = [16u32, 24, 32, 48, 64, 256]
        .into_iter()
        .map(|size| {
            let rgba = image.resize_exact(size, size, FilterType::Lanczos3).to_rgba8();
            IcoFrame::as_png(rgba.as_raw(), size, size, image::ExtendedColorType::Rgba8)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut out = Vec::new();
    IcoEncoder::new(&mut out).encode_images(&frames)?;
    Ok(out)
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(concat!("TitanFox/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

fn fetch(url: &str, limit: u64) -> Result<Vec<u8>> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        bail!("adresse non prise en charge : {url}");
    }
    Ok(agent().get(url).call()?.body_mut().with_config().limit(limit).read_to_vec()?)
}

/// Prépare l'installation de la page (réseau : à appeler hors de l'interface).
pub fn prepare(info: &PageInfo) -> Candidate {
    let manifest = info.manifest.as_deref().and_then(|url| {
        let manifest_url = Url::parse(url).ok()?;
        let bytes = fetch(url, MAX_MANIFEST_BYTES)
            .inspect_err(|error| log::warn!("manifeste {url} : {error:#}"))
            .ok()?;
        parse_manifest(&String::from_utf8_lossy(&bytes), &manifest_url)
            .inspect_err(|error| log::warn!("manifeste {url} : {error:#}"))
            .ok()
    });

    let page_title = info.title.trim();
    let host = Url::parse(&info.url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_owned()));
    let name = manifest
        .as_ref()
        .and_then(|m| m.name.clone().or_else(|| m.short_name.clone()))
        .filter(|n| !n.trim().is_empty())
        .or_else(|| (!page_title.is_empty()).then(|| page_title.to_owned()))
        .or(host)
        .unwrap_or_else(|| "Application".into());
    let start_url = manifest
        .as_ref()
        .and_then(|m| m.start_url.clone())
        // Le manifeste ne doit pas envoyer vers un autre site.
        .filter(|start| same_origin(start, &info.url))
        .unwrap_or_else(|| info.url.clone());
    let theme_color = manifest
        .as_ref()
        .and_then(|m| m.theme_color.as_deref().or(m.background_color.as_deref()))
        .or(info.theme_color.as_deref())
        .and_then(parse_color);

    let mut icons = manifest.as_ref().map(|m| rank_icons(&m.icons)).unwrap_or_default();
    icons.extend(rank_icons(&info.icons));
    if let Ok(origin) = Url::parse(&info.url).and_then(|u| u.join("/favicon.ico")) {
        icons.push(IconRef { src: origin.into(), ..IconRef::default() });
    }
    let icon_png = icons.iter().find_map(|icon| {
        let bytes = fetch(&icon.src, MAX_ICON_BYTES).ok()?;
        normalize_icon(&bytes).inspect_err(|error| log::debug!("icône {} : {error:#}", icon.src)).ok()
    });

    Candidate { name, start_url, theme_color, icon_png, has_manifest: manifest.is_some() }
}

fn same_origin(a: &str, b: &str) -> bool {
    match (Url::parse(a), Url::parse(b)) {
        (Ok(a), Ok(b)) => a.origin() == b.origin(),
        _ => false,
    }
}

/// Nom de fichier sûr pour le raccourci.
pub fn shortcut_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { ' ' } else { c })
        .collect();
    let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let cleaned = cleaned.trim_matches('.').chars().take(80).collect::<String>();
    let stem = if cleaned.is_empty() { "Application".to_owned() } else { cleaned };
    format!("{stem}.lnk")
}

/// Dossier des raccourcis des applications dans le menu Démarrer.
pub fn start_menu_dir() -> Option<PathBuf> {
    let roaming = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(roaming).join(r"Microsoft\Windows\Start Menu\Programs\TitanFox"))
}

/// Écrit l'icône de l'application et son raccourci. Renvoie le raccourci.
pub fn write_shortcut(data_dir: &Path, app_id: i64, name: &str, icon_png: &[u8]) -> Result<PathBuf> {
    let icons = data_dir.join("apps");
    fs::create_dir_all(&icons)?;
    let icon = icons.join(format!("{app_id}.ico"));
    fs::write(&icon, ico_from_png(icon_png)?)?;

    let dir = start_menu_dir().context("menu Démarrer introuvable")?;
    fs::create_dir_all(&dir)?;
    let shortcut = dir.join(shortcut_file_name(name));
    let exe = std::env::current_exe()?;
    crate::platform::create_shortcut(&shortcut, &exe, &launch_arguments(app_id), &icon, name, Some(&app_user_model_id(app_id)))?;
    Ok(shortcut)
}

/// Identité d'une application dans la barre des tâches de Windows : chaque
/// application web a son propre bouton, séparé de celui du navigateur.
pub fn app_user_model_id(app_id: i64) -> String {
    format!("TitanFox.App.{app_id}{}", crate::profiles::suffix())
}

/// Arguments qui ouvrent l'application, dans le profil où elle est installée.
fn launch_arguments(app_id: i64) -> String {
    match crate::profiles::argument() {
        Some(profile) => format!("{profile} --app={app_id}"),
        None => format!("--app={app_id}"),
    }
}

/// Donne à la fenêtre d'une application son icône et sa propre place dans
/// la barre des tâches ; épinglée, elle relance directement l'application.
pub fn apply_taskbar_identity(data_dir: &Path, app: &crate::store::InstalledApp, window: isize) -> Result<()> {
    let icons = data_dir.join("apps");
    fs::create_dir_all(&icons)?;
    let icon = icons.join(format!("{}.ico", app.id));
    if !icon.exists() {
        fs::write(&icon, ico_from_png(&app.icon_png)?)?;
    }
    let exe = std::env::current_exe()?;
    let relaunch = format!("\"{}\" {}", exe.display(), launch_arguments(app.id));
    crate::platform::set_app_identity(window, &app_user_model_id(app.id), &relaunch, &app.name, &icon, &app.icon_png)
}

pub fn remove_shortcut(data_dir: &Path, app_id: i64, name: &str) {
    let _ = fs::remove_file(data_dir.join("apps").join(format!("{app_id}.ico")));
    if let Some(dir) = start_menu_dir() {
        let _ = fs::remove_file(dir.join(shortcut_file_name(name)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_info_is_double_encoded_json() {
        let inner = r##"{"url":"https://app.test/","title":"App","manifest":"https://app.test/m.json","icons":[{"src":"https://app.test/i.png","sizes":"32x32","type":"image/png"}],"theme_color":"#336699"}"##;
        let outer = serde_json::to_string(inner).unwrap();
        let info = parse_page_info(&outer).unwrap();
        assert_eq!(info.title, "App");
        assert_eq!(info.manifest.as_deref(), Some("https://app.test/m.json"));
        assert_eq!(info.icons[0].sizes, "32x32");
        assert!(parse_page_info("null").is_err());
    }

    #[test]
    fn manifest_urls_are_resolved() {
        let base = Url::parse("https://app.test/static/manifest.json").unwrap();
        let manifest = parse_manifest(
            r##"{ "name": "Notes", "start_url": "../?source=pwa", "icons": [{ "src": "icon-512.png", "sizes": "512x512" }], "theme_color": "#fff" }"##,
            &base,
        )
        .unwrap();
        assert_eq!(manifest.start_url.as_deref(), Some("https://app.test/?source=pwa"));
        assert_eq!(manifest.icons[0].src, "https://app.test/static/icon-512.png");
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#336699"), Some(0x336699));
        assert_eq!(parse_color(" #fff "), Some(0xffffff));
        assert_eq!(parse_color("#11223380"), Some(0x112233));
        assert_eq!(parse_color("rebeccapurple"), None);
        assert_eq!(parse_color("#12345"), None);
    }

    #[test]
    fn icons_are_ranked() {
        let icon = |src: &str, sizes: &str, purpose: &str| IconRef {
            src: src.into(),
            sizes: sizes.into(),
            mime: String::new(),
            purpose: purpose.into(),
        };
        let ranked = rank_icons(&[
            icon("a.png", "48x48", ""),
            icon("b.svg", "any", ""),
            icon("c.png", "512x512", ""),
            icon("d.png", "256x256", "maskable"),
            icon("e.png", "192x192", ""),
            icon("f.png", "384x384", "any maskable"),
        ]);
        let order: Vec<_> = ranked.iter().map(|i| i.src.as_str()).collect();
        assert_eq!(order, ["f.png", "c.png", "e.png", "a.png", "d.png"]);
    }

    #[test]
    fn icons_are_squared_and_resized() {
        let wide = DynamicImage::ImageRgba8(RgbaImage::from_pixel(64, 32, Rgba([255, 0, 0, 255])));
        let png = encode(&wide, ImageFormat::Png).unwrap();
        let normalized = image::load_from_memory(&normalize_icon(&png).unwrap()).unwrap().to_rgba8();
        assert_eq!(normalized.dimensions(), (ICON_SIZE, ICON_SIZE));
        assert_eq!(normalized.get_pixel(128, 128)[0], 255, "centre rouge");
        assert_eq!(normalized.get_pixel(128, 5)[3], 0, "bandes transparentes");
        assert!(normalize_icon(b"pas une image").is_err());
    }

    #[test]
    fn ico_has_several_sizes() {
        let ico = ico_from_png(&placeholder_icon(0x336699)).unwrap();
        // En-tête ICO : réservé 0, type 1, nombre d'images.
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 6);
        let decoded = image::load_from_memory_with_format(&ico, ImageFormat::Ico).unwrap();
        assert_eq!(decoded.width(), 256);
    }

    #[test]
    fn shortcut_names_are_safe() {
        assert_eq!(shortcut_file_name("Notes: perso/pro?"), "Notes perso pro.lnk");
        assert_eq!(shortcut_file_name("..."), "Application.lnk");
        assert_eq!(shortcut_file_name("Mail"), "Mail.lnk");
    }

    #[test]
    fn origins() {
        assert!(same_origin("https://a.test/x", "https://a.test/y?z"));
        assert!(!same_origin("https://evil.test/", "https://a.test/"));
        assert!(!same_origin("http://a.test/", "https://a.test/"));
    }
}

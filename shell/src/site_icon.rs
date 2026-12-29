//! Icône d'un site : choix parmi celles que sa page annonce, téléchargement et
//! mise au format de TitanFox (petit PNG).
//!
//! WebView2 donne l'icône toute prête ; WebKit n'en dit rien aux applications :
//! sous macOS, la page annonce ses liens (voir `webkit::icons`) et ce module
//! va chercher l'image, sans cookies, comme n'importe quel visiteur.

use std::io::Cursor;
use std::time::Duration;

use base64::Engine as _;
use image::imageops::FilterType;
use image::{DynamicImage, ImageFormat, ImageReader, Limits, RgbaImage};
use serde::Deserialize;

/// Côté de l'icône conservée : 32 points sur un écran Retina.
const SIZE: u32 = 64;
const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// Côté maximal d'une image décodée.
const MAX_SIDE: u32 = 4096;
/// Images essayées avant de renoncer.
const MAX_TRIES: usize = 6;

/// Icône annoncée par la page (`<link rel="icon">`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Link {
    pub src: String,
    #[serde(default)]
    pub sizes: String,
    #[serde(default, rename = "type")]
    pub mime: String,
    /// Icône d'écran d'accueil (`apple-touch-icon`) : souvent sur fond plein.
    #[serde(default)]
    pub touch: bool,
}

impl Link {
    fn vector(&self) -> bool {
        let src = self.src.to_ascii_lowercase();
        self.mime.contains("svg")
            || src.starts_with("data:image/svg")
            || src.split(['?', '#']).next().unwrap_or_default().ends_with(".svg")
    }

    fn side(&self) -> u32 {
        let sizes = self.sizes.to_ascii_lowercase();
        sizes.split_whitespace().filter_map(|size| size.split_once('x')?.0.parse().ok()).max().unwrap_or(0)
    }
}

/// Adresses à essayer, la meilleure d'abord : l'image vectorielle, la plus
/// petite qui suffit, la plus grande des autres, l'icône d'écran d'accueil,
/// puis `/favicon.ico`, que beaucoup de sites n'annoncent pas.
pub fn candidates(page: &str, links: &[Link]) -> Vec<String> {
    let mut ranked: Vec<&Link> = links.iter().collect();
    ranked.sort_by_key(|link| {
        let side = link.side();
        let rank = if link.vector() { (0, 0) } else if side >= SIZE { (1, side) } else { (2, u32::MAX - side) };
        (link.touch, rank)
    });
    let mut urls: Vec<String> = ranked.into_iter().map(|link| link.src.clone()).take(MAX_TRIES - 1).collect();
    if let Ok(page) = url::Url::parse(page)
        && matches!(page.scheme(), "http" | "https")
        && let Ok(default) = page.join("/favicon.ico")
    {
        urls.push(default.into());
    }
    let mut seen = std::collections::HashSet::new();
    urls.retain(|url| seen.insert(url.clone()));
    urls
}

/// Première image lisible, en PNG (réseau : hors de l'interface).
pub fn load(urls: &[String], user_agent: &str) -> Option<Vec<u8>> {
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(12))).build().into();
    urls.iter().find_map(|url| {
        let bytes = if url.starts_with("data:") { from_data_url(url)? } else { fetch(&agent, url, user_agent)? };
        to_png(&bytes)
    })
}

fn fetch(agent: &ureq::Agent, url: &str, user_agent: &str) -> Option<Vec<u8>> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return None;
    }
    let request = agent
        .get(url)
        .header("User-Agent", user_agent)
        .header("Accept", "image/png,image/svg+xml,image/*;q=0.8,*/*;q=0.5");
    let result = request.call().and_then(|mut reply| reply.body_mut().with_config().limit(MAX_BYTES).read_to_vec());
    result.inspect_err(|error| log::debug!("icône {url} : {error}")).ok()
}

/// Contenu d'une adresse `data:` (base64 ou texte échappé).
pub fn from_data_url(url: &str) -> Option<Vec<u8>> {
    let (header, data) = url.strip_prefix("data:")?.split_once(',')?;
    let mut plain = Vec::with_capacity(data.len());
    let mut rest = data.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let escaped = (byte == b'%').then(|| tail.get(..2)).flatten();
        let escaped = escaped.and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        plain.push(escaped.unwrap_or(byte));
        rest = if escaped.is_some() { &tail[2..] } else { tail };
    }
    if !header.trim_end().to_ascii_lowercase().ends_with(";base64") {
        return Some(plain);
    }
    plain.retain(|byte| !byte.is_ascii_whitespace() && *byte != b'=');
    base64::engine::general_purpose::STANDARD_NO_PAD.decode(plain).ok()
}

/// Image du site ramenée à [`SIZE`] pixels au plus, en PNG.
pub fn to_png(bytes: &[u8]) -> Option<Vec<u8>> {
    let image = decode(bytes).or_else(|| draw_svg(bytes))?;
    let image = if image.width() > SIZE || image.height() > SIZE { image.resize(SIZE, SIZE, FilterType::Lanczos3) } else { image };
    // Entièrement transparente (image d'attente) : autant dire pas d'icône.
    let image = image.to_rgba8();
    if image.pixels().all(|pixel| pixel.0[3] == 0) {
        return None;
    }
    let mut out = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(image).write_to(&mut out, ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn decode(bytes: &[u8]) -> Option<DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    reader.limits(limits);
    reader.decode().ok()
}

fn draw_svg(bytes: &[u8]) -> Option<DynamicImage> {
    use resvg::{tiny_skia, usvg};
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).into_owned();
    if !start.contains("<svg") {
        return None;
    }
    let mut options = usvg::Options::default();
    // Une image du Web ne lit pas les fichiers de l'ordinateur.
    options.image_href_resolver.resolve_string = Box::new(|_, _| None);
    let tree = usvg::Tree::from_data(bytes, &options).ok()?;
    let size = tree.size();
    let scale = SIZE as f32 / size.width().max(size.height());
    let mut canvas = tiny_skia::Pixmap::new(SIZE, SIZE)?;
    // Centrée dans un carré.
    let (left, top) = ((SIZE as f32 - size.width() * scale) / 2.0, (SIZE as f32 - size.height() * scale) / 2.0);
    resvg::render(&tree, tiny_skia::Transform::from_scale(scale, scale).post_translate(left, top), &mut canvas.as_mut());
    let pixels = canvas.pixels().iter().flat_map(|pixel| {
        let color = pixel.demultiply();
        [color.red(), color.green(), color.blue(), color.alpha()]
    });
    Some(DynamicImage::ImageRgba8(RgbaImage::from_raw(SIZE, SIZE, pixels.collect())?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(src: &str, sizes: &str, touch: bool) -> Link {
        Link { src: src.into(), sizes: sizes.into(), mime: String::new(), touch }
    }

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255])).write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn sharpest_small_icon_comes_first() {
        let links = [
            link("https://a.test/180.png", "180x180", true),
            link("https://a.test/16.png", "16x16", false),
            link("https://a.test/512.png", "512x512", false),
            link("https://a.test/96.png", "96x96", false),
            link("https://a.test/32.png", "32x32", false),
            link("https://a.test/logo.svg?v=2", "any", false),
        ];
        let order = candidates("https://a.test/page?x=1", &links);
        let names: Vec<&str> = order.iter().map(|url| url.rsplit('/').next().unwrap()).collect();
        assert_eq!(names, ["logo.svg?v=2", "96.png", "512.png", "32.png", "16.png", "favicon.ico"]);
        // Sans annonce : l'icône par défaut ; aucune hors du Web ; pas de doublon.
        assert_eq!(candidates("http://a.test:8080/x/y", &[]), ["http://a.test:8080/favicon.ico"]);
        assert!(candidates("file:///tmp/a.html", &[]).is_empty());
        assert_eq!(candidates("https://a.test/", &[link("https://a.test/favicon.ico", "", false)]).len(), 1);
    }

    #[test]
    fn images_become_small_pngs() {
        let icon = image::load_from_memory(&to_png(&png(300, 150)).unwrap()).unwrap();
        assert_eq!((icon.width(), icon.height()), (64, 32));
        let icon = image::load_from_memory(&to_png(&png(16, 16)).unwrap()).unwrap();
        assert_eq!((icon.width(), icon.height()), (16, 16));
        assert_eq!(to_png(b"<!doctype html><title>404</title>"), None);
        let mut empty = Cursor::new(Vec::new());
        RgbaImage::new(16, 16).write_to(&mut empty, ImageFormat::Png).unwrap();
        assert_eq!(to_png(&empty.into_inner()), None, "image transparente");
    }

    #[test]
    fn vector_icons_are_drawn() {
        let svg = br##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 20 10"><rect width="20" height="10" fill="#00f"/><image href="/etc/hostname" width="5" height="5"/></svg>"##;
        let icon = image::load_from_memory(&to_png(svg).unwrap()).unwrap().to_rgba8();
        assert_eq!((icon.width(), icon.height()), (64, 64));
        assert_eq!(icon.get_pixel(32, 32).0, [0, 0, 255, 255]);
        assert_eq!(icon.get_pixel(32, 2).0[3], 0, "centrée, sans déformation");
    }

    #[test]
    fn data_urls_are_read() {
        assert_eq!(from_data_url("data:image/svg+xml,%3Csvg%3E a%").unwrap(), b"<svg> a%");
        assert_eq!(from_data_url("data:image/png;base64,AQID").unwrap(), [1, 2, 3]);
        assert_eq!(from_data_url("data:image/png;base64,AQI%3D").unwrap(), [1, 2]);
        assert_eq!(from_data_url("https://a.test/"), None);
    }

    /// Vraies icônes de vrais sites : `ICONES=liste.json cargo test -- --ignored vrais_sites`.
    #[test]
    #[ignore = "réseau"]
    fn vrais_sites() {
        let list: Vec<(String, Vec<Link>)> = serde_json::from_slice(&std::fs::read(std::env::var("ICONES").unwrap()).unwrap()).unwrap();
        let out = std::path::PathBuf::from(std::env::var("SORTIE").unwrap());
        for (index, (page, links)) in list.iter().enumerate() {
            let urls = candidates(page, links);
            let png = load(&urls, "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15");
            println!("{} {page} ({} annoncées) {:.90}", if png.is_some() { "ok   " } else { "ÉCHEC" }, links.len(), urls.first().map_or("", |u| u));
            if let Some(png) = png {
                std::fs::write(out.join(format!("{index:02}.png")), png).unwrap();
            }
        }
    }
}

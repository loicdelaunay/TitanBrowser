//! Prépare l'icône de TitanFox à partir d'une image (PNG, JPEG, WebP ou SVG) :
//! PNG à plusieurs tailles et ICO Windows.
//!
//! Une image matricielle sur fond clair (logo rond) est recadrée sur son
//! disque et le fond devient transparent, avec un bord adouci.
//!
//! Usage : icongen <image> <dossier de sortie>

use std::path::PathBuf;

use image::codecs::ico::{IcoEncoder, IcoFrame};
use image::imageops::FilterType;
use image::{Rgba, RgbaImage};

/// Tailles de l'ICO (Windows choisit la plus proche : barre des tâches,
/// Alt+Tab, Explorateur…).
const ICO_SIZES: [u32; 9] = [16, 20, 24, 32, 40, 48, 64, 128, 256];

fn render_svg(data: &[u8], size: u32) -> RgbaImage {
    let tree = resvg::usvg::Tree::from_data(data, &resvg::usvg::Options::default()).expect("SVG illisible");
    let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).unwrap();
    let scale = size as f32 / tree.size().width();
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pixmap.as_mut());
    // tiny-skia stocke des couleurs prémultipliées.
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for px in pixmap.pixels() {
        let c = px.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    RgbaImage::from_raw(size, size, rgba).unwrap()
}

/// Pixel du fond : presque blanc (ou déjà transparent).
fn is_background(px: &Rgba<u8>) -> bool {
    px[3] < 16 || (px[0] > 236 && px[1] > 236 && px[2] > 236)
}

/// Recadre l'image sur le disque du logo et rend l'extérieur transparent.
fn cut_disc(image: &RgbaImage) -> RgbaImage {
    let (w, h) = image.dimensions();
    let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
    for (x, y, px) in image.enumerate_pixels() {
        if !is_background(px) {
            left = left.min(x);
            top = top.min(y);
            right = right.max(x);
            bottom = bottom.max(y);
        }
    }
    assert!(left < right && top < bottom, "image vide");
    let side = (right - left).max(bottom - top) + 1;
    let (cx, cy) = ((left + right) as f32 / 2.0 + 0.5, (top + bottom) as f32 / 2.0 + 0.5);
    let radius = side as f32 / 2.0;
    let mut out = RgbaImage::from_pixel(side, side, Rgba([0, 0, 0, 0]));
    let origin_x = cx - radius;
    let origin_y = cy - radius;
    for (x, y, px) in out.enumerate_pixels_mut() {
        let sx = origin_x + x as f32 + 0.5;
        let sy = origin_y + y as f32 + 0.5;
        let distance = ((sx - cx).powi(2) + (sy - cy).powi(2)).sqrt();
        // Bord adouci sur un pixel.
        let coverage = (radius - distance + 0.5).clamp(0.0, 1.0);
        if coverage <= 0.0 || sx < 0.0 || sy < 0.0 || sx >= w as f32 || sy >= h as f32 {
            continue;
        }
        let source = image.get_pixel(sx as u32, sy as u32);
        *px = Rgba([source[0], source[1], source[2], (source[3] as f32 * coverage).round() as u8]);
    }
    out
}

fn main() {
    let mut args = std::env::args().skip(1);
    let input = PathBuf::from(args.next().expect("image source"));
    let out = PathBuf::from(args.next().expect("dossier de sortie"));
    std::fs::create_dir_all(&out).unwrap();
    let data = std::fs::read(&input).unwrap();

    let is_svg = input.extension().is_some_and(|e| e.eq_ignore_ascii_case("svg"));
    let master = if is_svg {
        render_svg(&data, 1024)
    } else {
        let image = image::load_from_memory(&data).expect("image illisible").to_rgba8();
        let disc = cut_disc(&image);
        image::imageops::resize(&disc, 1024, 1024, FilterType::Lanczos3)
    };
    master.save(out.join("titanfox-1024.png")).unwrap();

    let mut frames = Vec::new();
    for size in ICO_SIZES.into_iter().chain([512]) {
        let small = image::imageops::resize(&master, size, size, FilterType::Lanczos3);
        small.save(out.join(format!("titanfox-{size}.png"))).unwrap();
        if ICO_SIZES.contains(&size) {
            frames.push(IcoFrame::as_png(small.as_raw(), size, size, image::ExtendedColorType::Rgba8).unwrap());
        }
    }
    let file = std::fs::File::create(out.join("titanfox.ico")).unwrap();
    IcoEncoder::new(file).encode_images(&frames).unwrap();
    println!("icônes écrites dans {}", out.display());
}

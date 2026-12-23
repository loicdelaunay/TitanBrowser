//! Captures : le moteur ne rend que la partie visible, en PNG ; le reste est
//! une affaire de découpe et d'assemblage.

use std::io::Cursor;
use std::thread::sleep;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, GenericImage, ImageFormat, RgbaImage};
use serde_json::{Value, json};

use super::page::call;
use crate::ctx::{CDP_TIMEOUT, Ctx, Output, PageId, flag, number};

/// Une page sans fin ne doit pas donner une image sans fin.
const MAX_HEIGHT: f64 = 16_384.;
/// Au-delà, l'image est écrite dans un fichier (comme Chrome).
const MAX_INLINE: usize = 2_000_000;
/// Le temps que la page se dessine après un défilement.
const PAINT: Duration = Duration::from_millis(150);

pub fn take_screenshot(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let uid = args.get("uid").and_then(Value::as_str);
    let full = flag(args, "fullPage").unwrap_or(false);
    if uid.is_some() && full {
        return Err("Providing both \"uid\" and \"fullPage\" is not allowed.".into());
    }
    if flag(args, "omitBackground") == Some(true) {
        return Err("« omitBackground » demande le protocole DevTools : ce moteur ne l'a pas".into());
    }
    let format = args.get("format").and_then(Value::as_str).unwrap_or("png");
    if !["png", "jpeg", "webp"].contains(&format) {
        return Err(format!("format inconnu : {format}"));
    }
    let path = args.get("filePath").and_then(Value::as_str).map(|path| ctx.file(path)).transpose()?;
    let page = ctx.web_page(args)?.id;

    let (bytes, done) = match uid {
        None if !full => (capture(ctx, page)?, "Took a screenshot of the current page's viewport.".to_owned()),
        None => (png(&full_page(ctx, page)?)?, "Took a screenshot of the full current page.".to_owned()),
        Some(uid) => (png(&element(ctx, page, uid)?)?, format!("Took a screenshot of node with uid \"{uid}\".")),
    };
    let bytes = encode(bytes, format, args.get("quality").and_then(number))?;
    let mut output = Output::text(done);
    let path = path.or_else(|| {
        let name = format!("titanfox-capture-{}.{format}", std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_millis()));
        // Sans accès aux fichiers, l'assistant n'aurait que faire d'un chemin.
        ctx.file(&std::env::temp_dir().join(name).to_string_lossy()).ok().filter(|_| bytes.len() >= MAX_INLINE)
    });
    match path {
        Some(path) => {
            std::fs::write(&path, &bytes).map_err(|error| format!("{} : {error}", path.display()))?;
            output.push(format!("Saved screenshot to {}.", path.display()));
        },
        None => output.images.push((format!("image/{format}"), STANDARD.encode(&bytes))),
    }
    Ok(output)
}

/// Partie visible de la page, en PNG.
fn capture(ctx: &Ctx, page: PageId) -> Result<Vec<u8>, String> {
    let shot = ctx.backend.browser("screenshot", json!({ "id": page }), CDP_TIMEOUT)?;
    let png = shot.get("image_png").and_then(Value::as_str).ok_or("le moteur n'a pas rendu d'image")?;
    STANDARD.decode(png).map_err(|error| error.to_string())
}

fn decode(bytes: &[u8]) -> Result<RgbaImage, String> {
    image::load_from_memory_with_format(bytes, ImageFormat::Png).map(DynamicImage::into_rgba8).map_err(|error| error.to_string())
}

fn png(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut bytes = Cursor::new(Vec::new());
    image.write_to(&mut bytes, ImageFormat::Png).map_err(|error| error.to_string())?;
    Ok(bytes.into_inner())
}

fn encode(png: Vec<u8>, format: &str, quality: Option<u64>) -> Result<Vec<u8>, String> {
    let mut bytes = Cursor::new(Vec::new());
    match format {
        "jpeg" => {
            let quality = quality.unwrap_or(80).clamp(1, 100) as u8;
            let image = DynamicImage::ImageRgba8(decode(&png)?).into_rgb8();
            JpegEncoder::new_with_quality(&mut bytes, quality).encode_image(&image).map_err(|error| error.to_string())?;
        },
        "webp" => decode(&png)?.write_to(&mut bytes, ImageFormat::WebP).map_err(|error| error.to_string())?,
        _ => return Ok(png),
    }
    Ok(bytes.into_inner())
}

fn measure(value: &Value, name: &str) -> f64 {
    value[name].as_f64().unwrap_or(0.)
}

/// L'élément, amené à l'écran puis découpé dans la capture.
fn element(ctx: &Ctx, page: PageId, uid: &str) -> Result<RgbaImage, String> {
    let place = call(ctx, page, "box", json!({ "uid": uid }))?;
    sleep(PAINT);
    let mut image = decode(&capture(ctx, page)?)?;
    let scale = f64::from(image.width()) / measure(&place, "view").max(1.);
    let side = |start: &str, size: &str, limit: u32| {
        let from = (measure(&place, start) * scale).floor().clamp(0., f64::from(limit));
        let to = ((measure(&place, start) + measure(&place, size)) * scale).ceil().clamp(0., f64::from(limit));
        (from as u32, (to - from) as u32)
    };
    let (x, width) = side("left", "width", image.width());
    let (y, height) = side("top", "height", image.height());
    if width == 0 || height == 0 {
        return Err(format!("l'élément {uid} n'a pas de surface visible"));
    }
    Ok(image::imageops::crop(&mut image, x, y, width, height).to_image())
}

/// Toute la page, écran par écran.
fn full_page(ctx: &Ctx, page: PageId) -> Result<RgbaImage, String> {
    let size = call(ctx, page, "size", Value::Null)?;
    let result = assemble(ctx, page, &size);
    // Dans tous les cas, la page revient où elle était.
    let _ = call(ctx, page, "pin", json!({ "hide": false }));
    let _ = call(ctx, page, "scroll", json!({ "top": size["top"] }));
    result
}

fn assemble(ctx: &Ctx, page: PageId, size: &Value) -> Result<RgbaImage, String> {
    let (total, view) = (measure(size, "height").min(MAX_HEIGHT), measure(size, "view").max(1.));
    let mut whole = RgbaImage::default();
    let mut top = 0.;
    while top < total {
        // En bas de la page, le défilement s'arrête avant : l'image recouvre la précédente.
        let at = call(ctx, page, "scroll", json!({ "top": top }))?.as_f64().unwrap_or(top);
        sleep(PAINT);
        let part = decode(&capture(ctx, page)?)?;
        let scale = f64::from(part.width()) / measure(size, "width").max(1.);
        if top == 0. {
            whole = RgbaImage::new(part.width(), ((total * scale).round() as u32).max(1));
            // Les barres fixes restent sur la première image seulement.
            call(ctx, page, "pin", json!({ "hide": true }))?;
        }
        let y = (at * scale).round() as u32;
        if part.width() != whole.width() || y >= whole.height() {
            return Err("la page a changé de taille pendant la capture".into());
        }
        let height = part.height().min(whole.height() - y);
        let part = image::imageops::crop_imm(&part, 0, 0, part.width(), height).to_image();
        whole.copy_from(&part, 0, y).map_err(|error| error.to_string())?;
        top += view;
    }
    Ok(whole)
}

//! Captures d'écran, et enregistrement des fichiers demandés.

use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::element::Point;
use super::page::{Page, Stop};
use crate::ctx::{Ctx, Output, flag};

/// Côté au-delà duquel le moteur répète ou abîme l'image.
const LARGEST: f64 = 16384.;
/// Taille au-delà de laquelle une image est enregistrée et non jointe.
const HEAVY: usize = 2_000_000;

/// Enregistre un fichier, en lui donnant l'extension voulue ; rend son chemin.
pub fn save(path: PathBuf, extension: &str, data: &[u8]) -> Result<String, String> {
    let path = path.with_extension(extension);
    let written = path.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&path, data));
    written.map_err(|error| format!("{} : {error}", path.display()))?;
    Ok(path.display().to_string())
}

pub fn take_screenshot(ctx: &Ctx, args: &Value) -> Result<Output, String> {
    let uid = args.get("uid").and_then(Value::as_str);
    let full = flag(args, "fullPage") == Some(true);
    if uid.is_some() && full {
        return Err("Providing both \"uid\" and \"fullPage\" is not allowed.".into());
    }
    let format = match args.get("format").and_then(Value::as_str) {
        None => "png",
        Some(format @ ("png" | "jpeg" | "webp")) => format,
        Some(other) => return Err(format!("format inconnu : {other} (png, jpeg ou webp)")),
    };
    let file = args.get("filePath").and_then(Value::as_str).map(|path| ctx.file(path)).transpose()?;
    let page = Page::open(ctx, args)?;
    let transparent = flag(args, "omitBackground") == Some(true) && format != "jpeg";

    let shot = (|| {
        let clip = match uid {
            Some(uid) => Some(element_clip(&page, uid)?),
            None if full => Some(page_clip(&page)?),
            None => None,
        };
        let mut params = json!({ "format": format, "optimizeForSpeed": true, "captureBeyondViewport": clip.is_some() });
        if let Some(quality) = args.get("quality").and_then(Value::as_f64).filter(|_| format != "png") {
            params["quality"] = json!(quality.clamp(0., 100.).round() as u32);
        }
        if let Some((corner, width, height)) = clip {
            params["clip"] = json!({ "x": corner.x, "y": corner.y, "width": width, "height": height, "scale": 1 });
        }
        if transparent {
            page.cdp(None, "Emulation.setDefaultBackgroundColorOverride", json!({ "color": { "r": 0, "g": 0, "b": 0, "a": 0 } }))?;
        }
        let shot = page.cdp(None, "Page.captureScreenshot", params);
        if transparent {
            page.cdp(None, "Emulation.setDefaultBackgroundColorOverride", json!({}))?;
        }
        let data = shot?["data"].as_str().ok_or("capture vide")?.to_owned();
        let ratio = page.evaluate("devicePixelRatio", crate::ctx::CDP_TIMEOUT)?.as_f64().unwrap_or(1.);
        let too_big = clip.is_some_and(|(_, width, height)| width.max(height) * ratio > LARGEST);
        Ok((data, too_big))
    })();
    let (data, too_big) = shot.map_err(|stop| page.explain(stop))?;

    let mut reply = page.reply(match uid {
        Some(uid) => format!("Took a screenshot of node with uid \"{uid}\"."),
        None if full => "Took a screenshot of the full current page.".into(),
        None => "Took a screenshot of the current page's viewport.".into(),
    });
    // Une image lourde encombre l'assistant : elle va dans un fichier, si la
    // clé a le droit d'en lire.
    let file = file.or_else(|| {
        let heavy = data.len() / 4 * 3 >= HEAVY && ctx.access.files;
        let time = std::time::UNIX_EPOCH.elapsed().map_or(0, |time| time.as_millis());
        heavy.then(|| std::env::temp_dir().join("titanfox-mcp").join(format!("capture-{time}.{format}")))
    });
    match file {
        Some(path) => {
            let data = STANDARD.decode(&data).map_err(|error| error.to_string())?;
            reply.output.push(format!("Saved screenshot to {}.", save(path, format, &data)?));
        },
        None => reply.output.images.push((format!("image/{format}"), data)),
    }
    if too_big {
        reply.output.push(format!("Warning: Screenshot dimensions exceed the maximum capturable dimension of {LARGEST}px. Content beyond {LARGEST}px may repeat or be corrupted due to browser texture limits."));
    }
    reply.done()
}

/// Rectangle d'un élément dans la page entière.
fn element_clip(page: &Page, uid: &str) -> Result<(Point, f64, f64), Stop> {
    let (corner, width, height) = page.element(uid)?.bounds()?.ok_or("The element is not visible.")?;
    let scroll = page.evaluate("[visualViewport.pageLeft, visualViewport.pageTop]", crate::ctx::CDP_TIMEOUT)?;
    let at = |index: usize| scroll[index].as_f64().unwrap_or_default();
    Ok((Point { x: corner.x + at(0), y: corner.y + at(1) }, width, height))
}

/// La page entière.
fn page_clip(page: &Page) -> Result<(Point, f64, f64), Stop> {
    let size = page.evaluate(
        "(({ documentElement: root, body }) => [Math.max(root.scrollWidth, body?.scrollWidth ?? 0), Math.max(root.scrollHeight, body?.scrollHeight ?? 0)])(document)",
        crate::ctx::CDP_TIMEOUT,
    )?;
    let side = |index: usize| size[index].as_f64().filter(|side| *side > 0.).ok_or("la page est vide");
    Ok((Point { x: 0., y: 0. }, side(0)?, side(1)?))
}

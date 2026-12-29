//! « Capturer la page » (menu de la page) : la page entière, sa partie
//! visible ou un élément, copié dans le presse-papiers. Un aperçu s'affiche
//! sur le côté, avec de quoi l'enregistrer.
//!
//! Le moteur ne rend que la partie visible. Au-delà, WebView2 sait capturer
//! une zone de la page (`Page.captureScreenshot`) ; ailleurs, la page défile
//! écran par écran et les images sont assemblées, puis elle revient en place.

use std::cell::Cell;
use std::io::Cursor;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use futures::channel::oneshot;
use futures::future::{Either, select};
use gpui::{
    Anchor, Animation, AnimationExt, AnyElement, AsyncApp, Context, Image, ImageFormat, WeakEntity, Window, anchored, deferred, div, img, point,
    prelude::*, px,
};
use image::{DynamicImage, RgbaImage, imageops};
use serde::Deserialize;
use serde_json::{Value, json};
use titanfox_ipc::{PageCommand, Rect, ShellMsg, TabId};

use super::tools::Pending;
use super::{Browser, host_of};
use crate::assets::Icon;
use crate::platform;
use crate::settings::EngineKind;
use crate::theme::{Theme, Typography, ic, shape, sp};
use crate::ui::{icon, text_button};

const ANSWER: Duration = Duration::from_secs(20);
/// Le temps que la page se dessine après un défilement.
const PAINT: Duration = Duration::from_millis(150);
/// Durée de l'aperçu.
const PREVIEW: Duration = Duration::from_secs(8);
const PREVIEW_SIZE: (u32, u32) = (264, 160);
/// Au-delà, l'image est réduite, puis coupée : une page sans fin ne doit pas
/// donner une image sans fin.
const MAX_PIXELS: f64 = 80_000_000.;
const MIN_SHRINK: f64 = 0.4;
/// Côté maximal d'une image rendue d'un coup par Chromium.
const MAX_SIDE: f64 = 16_000.;

/// Taille de la page et place de sa partie visible, en pixels CSS.
const MEASURE: &str = "(() => { const r = document.scrollingElement || document.documentElement, b = document.body; \
    return JSON.stringify({ x: scrollX, y: scrollY, view_width: innerWidth, view_height: innerHeight, \
    width: Math.max(r.scrollWidth, innerWidth), height: Math.max(r.scrollHeight, b ? b.scrollHeight : 0, innerHeight), ratio: devicePixelRatio }); })()";

/// Barres qui suivent le défilement : elles se répéteraient sur chaque image.
/// Une barre collante reprend sa place dans la page ; une barre fixe est cachée.
const UNPIN: &str = "(() => { if (window.__tfUnpinned) return; const kept = window.__tfUnpinned = []; \
    for (const e of Array.prototype.slice.call(document.querySelectorAll('body *'), 0, 30000)) { \
      const p = getComputedStyle(e).position; if (p !== 'fixed' && p !== 'sticky') continue; \
      kept.push([e, e.getAttribute('style')]); \
      if (p === 'fixed') e.style.setProperty('visibility', 'hidden', 'important'); \
      else { e.style.setProperty('position', 'relative', 'important'); e.style.setProperty('inset', 'auto', 'important'); } } })()";
const PIN: &str = "(() => { for (const [e, style] of window.__tfUnpinned || []) { \
    if (style === null) e.removeAttribute('style'); else e.setAttribute('style', style); } delete window.__tfUnpinned; })()";

/// Images de l'écran chargées ?
const LOADED: &str = "Array.from(document.images).every((i) => { const r = i.getBoundingClientRect(); \
    return i.complete || r.bottom < 0 || r.top > innerHeight; })";

/// Éclair, comme un appareil photo.
const FLASH: &str = "(() => { if (matchMedia('(prefers-reduced-motion: reduce)').matches) return; const d = document.createElement('div'); \
    d.style.cssText = 'position:fixed;inset:0;z-index:2147483647;background:#fff;opacity:.7;pointer-events:none'; \
    document.documentElement.append(d); const end = () => d.remove(); \
    d.animate([{ opacity: .7 }, { opacity: 0 }], { duration: 280, easing: 'ease-out' }).onfinish = end; setTimeout(end, 600); })()";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Shot {
    Full,
    Visible,
    Element,
}

/// Zone de la page, en pixels CSS.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
struct Area {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
}

#[derive(Clone, Copy, Debug, Deserialize)]
struct Page {
    x: f64,
    y: f64,
    view_width: f64,
    view_height: f64,
    width: f64,
    height: f64,
    ratio: f64,
}

impl Page {
    fn shows(&self, area: Area) -> bool {
        area.x >= self.x - 0.5
            && area.y >= self.y - 0.5
            && area.x + area.width <= self.x + self.view_width + 0.5
            && area.y + area.height <= self.y + self.view_height + 0.5
    }

    /// Partie de la zone qui est dans la page.
    fn clip(&self, area: Area) -> Option<Area> {
        let (left, top) = (area.x.max(0.), area.y.max(0.));
        let (right, bottom) = ((area.x + area.width).min(self.width), (area.y + area.height).min(self.height));
        (right - left >= 1. && bottom - top >= 1.).then_some(Area { x: left, y: top, width: right - left, height: bottom - top })
    }
}

/// Réduction de l'image, et hauteur gardée, pour rester sous [`MAX_PIXELS`].
fn fit(area: Area, scale: f64) -> (f64, f64) {
    let pixels = area.width * area.height * scale * scale;
    if pixels <= MAX_PIXELS {
        return (1., area.height);
    }
    let shrink = (MAX_PIXELS / pixels).sqrt().max(MIN_SHRINK);
    (shrink, area.height.min(MAX_PIXELS / (area.width * (scale * shrink).powi(2))))
}

/// Image assemblée au fil du défilement.
struct Canvas {
    image: RgbaImage,
    area: Area,
    /// Pixels de l'image finale par pixel CSS.
    scale: f64,
}

impl Canvas {
    fn new(area: Area, scale: f64) -> Self {
        let side = |length: f64| ((length * scale).round() as u32).max(1);
        Self { image: RgbaImage::new(side(area.width), side(area.height)), area, scale }
    }

    /// Pose un écran pris alors que la page était défilée à `(x, y)`.
    fn paste(&mut self, screen: &RgbaImage, view_width: f64, x: f64, y: f64) {
        let factor = self.scale * view_width / f64::from(screen.width().max(1));
        let resized;
        let screen = if (factor - 1.).abs() < 0.001 {
            screen
        } else {
            let side = |length: u32| ((f64::from(length) * factor).round() as u32).max(1);
            resized = imageops::resize(screen, side(screen.width()), side(screen.height()), imageops::FilterType::Triangle);
            &resized
        };
        // Coin de l'écran dans l'image finale : négatif, le début est hors de la zone.
        let at = |screen: f64, area: f64| ((screen - area) * self.scale).round() as i64;
        imageops::replace(&mut self.image, screen, at(x, self.area.x), at(y, self.area.y));
    }
}

pub(super) struct Captured {
    /// Vide : capture en cours.
    png: Arc<Vec<u8>>,
    preview: Option<Arc<Image>>,
    text: String,
    site: String,
    saved: bool,
}

#[derive(Default)]
pub(super) struct PageCapture {
    /// Onglet où l'utilisateur choisit un élément.
    picking: Option<TabId>,
    running: bool,
    shown: Option<Captured>,
    serial: u64,
    pub(super) rect: Rc<Cell<Option<Rect>>>,
}

fn decode(base64: &str) -> Result<RgbaImage, String> {
    let png = base64::engine::general_purpose::STANDARD.decode(base64).map_err(|error| error.to_string())?;
    image::load_from_memory(&png).map(DynamicImage::into_rgba8).map_err(|error| error.to_string())
}

fn encode(image: &RgbaImage) -> Result<Vec<u8>, String> {
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).map_err(|error| error.to_string())?;
    Ok(png.into_inner())
}

/// Aperçu : la largeur de l'image, le haut seulement si elle est longue.
fn preview(image: &RgbaImage) -> Result<Vec<u8>, String> {
    // Deux fois la taille affichée, pour les écrans denses.
    let (width, height) = (PREVIEW_SIZE.0 * 2, PREVIEW_SIZE.1 * 2);
    let tallest = (u64::from(image.width()) * u64::from(height) / u64::from(width)).max(1) as u32;
    let top = imageops::crop_imm(image, 0, 0, image.width(), image.height().min(tallest)).to_image();
    let small = if top.width() > width { DynamicImage::ImageRgba8(top).resize(width, height, imageops::FilterType::Triangle).into_rgba8() } else { top };
    encode(&small)
}

/// Question au moteur ; la réponse arrive par [`Pending::Answer`].
async fn ask(this: &WeakEntity<Browser>, cx: &mut AsyncApp, build: impl FnOnce(u64) -> ShellMsg) -> Result<String, String> {
    let (sender, receiver) = oneshot::channel();
    this.update(cx, |this, _| this.request(Pending::Answer(sender), build)).map_err(|_| "fenêtre fermée")?;
    match select(receiver, Box::pin(cx.background_executor().timer(ANSWER))).await {
        Either::Left((Ok(result), _)) => result,
        Either::Left((Err(_), _)) => Err("le moteur s'est arrêté".into()),
        Either::Right(_) => Err("la page ne répond pas".into()),
    }
}

async fn eval(this: &WeakEntity<Browser>, cx: &mut AsyncApp, id: TabId, script: String) -> Result<Value, String> {
    let text = ask(this, cx, |request| ShellMsg::EvalJs { id, request, script }).await?;
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

async fn screen(this: &WeakEntity<Browser>, cx: &mut AsyncApp, id: TabId) -> Result<RgbaImage, String> {
    let shot = ask(this, cx, |request| ShellMsg::Screenshot { id, request }).await?;
    cx.background_executor().spawn(async move { decode(&shot) }).await
}

async fn scroll(this: &WeakEntity<Browser>, cx: &mut AsyncApp, id: TabId, x: f64, y: f64) -> Result<(f64, f64), String> {
    let script = format!("(() => {{ scrollTo({{ left: {x}, top: {y}, behavior: 'instant' }}); return [scrollX, scrollY]; }})()");
    let at = eval(this, cx, id, script).await?;
    Ok((at[0].as_f64().unwrap_or(x), at[1].as_f64().unwrap_or(y)))
}

/// Laisse la page se dessiner, et les images de l'écran arriver (1,2 s au plus).
async fn settle(this: &WeakEntity<Browser>, cx: &mut AsyncApp, id: TabId) -> Result<(), String> {
    for _ in 0..8 {
        cx.background_executor().timer(PAINT).await;
        if eval(this, cx, id, LOADED.into()).await? != Value::Bool(false) {
            break;
        }
    }
    Ok(())
}

/// Zone de la page, qui dépasse de l'écran. Vrai : l'image est coupée.
async fn capture_area(this: &WeakEntity<Browser>, cx: &mut AsyncApp, id: TabId, page: Page, area: Area, chromium: bool) -> Result<(RgbaImage, bool), String> {
    // Un tour de la page : elle charge ses images en approchant du bas.
    if chromium {
        let mut top = area.y;
        for _ in 0..40 {
            if top >= area.y + area.height {
                break;
            }
            scroll(this, cx, id, area.x, top).await?;
            cx.background_executor().timer(Duration::from_millis(60)).await;
            top += page.view_height;
        }
        scroll(this, cx, id, area.x, area.y).await?;
        settle(this, cx, id).await?;
        let (shrink, height) = fit(area, page.ratio);
        let scale = page.ratio * shrink;
        let step = (MAX_SIDE / scale).floor().max(1.);
        let mut canvas = Canvas::new(Area { height, ..area }, scale);
        let mut done = 0.;
        while done < height {
            let clip = json!({ "x": area.x, "y": area.y + done, "width": area.width, "height": step.min(height - done), "scale": shrink });
            let params = json!({ "format": "png", "captureBeyondViewport": true, "optimizeForSpeed": true, "clip": clip }).to_string();
            let shot = ask(this, cx, |request| ShellMsg::Cdp { id, request, session: None, method: "Page.captureScreenshot".into(), params }).await?;
            let y = area.y + done;
            canvas = cx
                .background_executor()
                .spawn(async move {
                    let shot: Value = serde_json::from_str(&shot).map_err(|error| error.to_string())?;
                    canvas.paste(&decode(shot["data"].as_str().ok_or("capture vide")?)?, area.width, area.x, y);
                    Ok::<_, String>(canvas)
                })
                .await?;
            if done == 0. && step < height {
                eval(this, cx, id, UNPIN.into()).await?;
            }
            done += step;
        }
        return Ok((canvas.image, height < area.height));
    }
    let mut canvas: Option<Canvas> = None;
    let (mut top, mut end) = (area.y, area.y + area.height);
    while top < end {
        let (x, y) = scroll(this, cx, id, area.x, top).await?;
        settle(this, cx, id).await?;
        let part = screen(this, cx, id).await?;
        let mut whole = match canvas.take() {
            Some(whole) => whole,
            None => {
                let scale = f64::from(part.width()) / page.view_width.max(1.);
                let (shrink, height) = fit(area, scale);
                end = area.y + height;
                Canvas::new(Area { height, ..area }, scale * shrink)
            },
        };
        let first = top == area.y;
        canvas = Some(
            cx.background_executor()
                .spawn(async move {
                    whole.paste(&part, page.view_width, x, y);
                    whole
                })
                .await,
        );
        if first {
            eval(this, cx, id, UNPIN.into()).await?;
        }
        if y + page.view_height <= top {
            break; // La page ne défile pas plus loin.
        }
        top = y + page.view_height;
    }
    let canvas = canvas.ok_or("zone vide")?;
    Ok((canvas.image, end < area.y + area.height))
}

async fn capture(this: &WeakEntity<Browser>, cx: &mut AsyncApp, id: TabId, shot: Shot, area: Option<Area>, chromium: bool) -> Result<(RgbaImage, bool), String> {
    if shot == Shot::Visible {
        return Ok((screen(this, cx, id).await?, false));
    }
    let measured = eval(this, cx, id, MEASURE.into()).await?;
    let page: Page = serde_json::from_str(measured.as_str().unwrap_or_default()).map_err(|_| "la page ne se laisse pas mesurer")?;
    let area = match (shot, area) {
        (Shot::Element, Some(area)) => page.clip(area).ok_or("l'élément n'a pas de surface visible")?,
        // Sans CDP, la page ne défile que de haut en bas.
        _ => Area { x: 0., y: 0., width: if chromium { page.width } else { page.view_width }, height: page.height },
    };
    if page.shows(area) {
        let screen = screen(this, cx, id).await?;
        let scale = f64::from(screen.width()) / page.view_width.max(1.);
        let image = cx
            .background_executor()
            .spawn(async move {
                let mut canvas = Canvas::new(area, scale);
                canvas.paste(&screen, page.view_width, page.x, page.y);
                canvas.image
            })
            .await;
        return Ok((image, false));
    }
    let result = capture_area(this, cx, id, page, area, chromium).await;
    // Dans tous les cas, la page revient où elle était.
    let _ = eval(this, cx, id, PIN.into()).await;
    let _ = scroll(this, cx, id, page.x, page.y).await;
    result
}

impl Browser {
    /// Entrée de TitanFox choisie dans le menu du moteur.
    pub(super) fn on_page_command(&mut self, id: TabId, command: PageCommand, window: &mut Window, cx: &mut Context<Self>) {
        let shot = match command {
            PageCommand::ReadLater { link: Some(link), title } => return self.read_later(&[(link, title)], cx),
            PageCommand::ReadLater { link: None, .. } => {
                let page = self.index_of(id).map(|index| (self.tabs[index].url.clone(), self.tabs[index].title.clone()));
                return self.read_later(&page.into_iter().collect::<Vec<_>>(), cx);
            },
            PageCommand::SavePage => return self.save_page(id, super::save_page::Format::Complete, cx),
            PageCommand::CaptureFull => Shot::Full,
            PageCommand::CaptureVisible => Shot::Visible,
            PageCommand::CaptureElement => Shot::Element,
        };
        self.capture_page(id, shot, window, cx);
    }

    /// Menu de la page › « Capturer la page ».
    pub(super) fn capture_page(&mut self, id: TabId, shot: Shot, window: &mut Window, cx: &mut Context<Self>) {
        if shot == Shot::Element {
            self.page_capture.picking = Some(id);
            self.send(ShellMsg::PickElement { id, capture: true });
            self.focus_content(window, cx);
        } else {
            self.start_capture(id, shot, None, cx);
        }
    }

    /// Réponse du sélecteur d'éléments ; faux : elle n'est pas pour une capture.
    pub(super) fn on_capture_picked(&mut self, id: TabId, answer: &str, cx: &mut Context<Self>) -> bool {
        if self.page_capture.picking != Some(id) {
            return false;
        }
        self.page_capture.picking = None;
        // Vide : choix annulé.
        if let Ok(area) = serde_json::from_str::<Area>(answer)
            && [area.x, area.y, area.width, area.height].iter().all(|side| side.is_finite())
        {
            self.start_capture(id, Shot::Element, Some(area), cx);
        }
        true
    }

    fn start_capture(&mut self, id: TabId, shot: Shot, area: Option<Area>, cx: &mut Context<Self>) {
        let Some(index) = self.index_of(id).filter(|_| !self.page_capture.running) else { return };
        let site = host_of(&self.tabs[index].url).unwrap_or_else(|| "page".into());
        let chromium = cfg!(windows) && self.settings().engine == EngineKind::System;
        self.page_capture.running = true;
        if shot == Shot::Full {
            let text = "Capture de la page…".into();
            self.show_capture(Captured { png: Arc::default(), preview: None, text, site: site.clone(), saved: false }, cx);
        }
        cx.spawn(async move |this, cx| {
            let result = capture(&this, cx, id, shot, area, chromium).await;
            let result = match result {
                Ok((image, cut)) => cx
                    .background_executor()
                    .spawn(async move { Ok((encode(&image)?, preview(&image)?, image, cut)) })
                    .await,
                Err(error) => Err(error),
            };
            let _ = this.update(cx, |this, cx| {
                this.page_capture.running = false;
                match result {
                    Ok((png, small, image, cut)) => {
                        platform::copy_image(&png, &image, cx);
                        this.run_in_page(id, FLASH.into());
                        let size = format!("{} × {}", image.width(), image.height());
                        this.show_capture(
                            Captured {
                                png: Arc::new(png),
                                preview: Some(Arc::new(Image::from_bytes(ImageFormat::Png, small))),
                                text: if cut { format!("Copiée, {size} (page trop longue : le début)") } else { format!("Copiée, {size}") },
                                site,
                                saved: false,
                            },
                            cx,
                        );
                    },
                    Err(error) => {
                        log::warn!("capture de la page : {error}");
                        this.close_capture(cx);
                        this.show_toast(format!("Capture impossible : {error}."), None, cx);
                    },
                }
            });
        })
        .detach();
    }

    fn show_capture(&mut self, captured: Captured, cx: &mut Context<Self>) {
        let done = captured.preview.is_some();
        self.page_capture.shown = Some(captured);
        self.page_capture.serial += 1;
        let serial = self.page_capture.serial;
        if done {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(PREVIEW).await;
                let _ = this.update(cx, |this, cx| {
                    if this.page_capture.serial == serial {
                        this.close_capture(cx);
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    fn close_capture(&mut self, cx: &mut Context<Self>) {
        self.page_capture.shown = None;
        self.page_capture.rect.set(None);
        self.sync_occlusion();
        cx.notify();
    }

    /// Enregistre l'image dans le dossier des téléchargements.
    fn save_capture(&mut self, cx: &mut Context<Self>) {
        let folder = self.settings().download_dir.as_ref().map(PathBuf::from).unwrap_or_else(platform::downloads_dir);
        let Some(shown) = self.page_capture.shown.as_mut() else { return };
        let site: String = shown.site.chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
        let file = folder.join(format!("Capture {site} {}.png", jiff::ZonedDateTime::now().strftime("%Y-%m-%d %H.%M.%S")));
        match std::fs::create_dir_all(&folder).and_then(|()| std::fs::write(&file, shown.png.as_slice())) {
            Ok(()) => {
                shown.saved = true;
                shown.text = format!("Enregistrée dans {}", folder.file_name().unwrap_or_default().to_string_lossy());
            },
            Err(error) => self.show_toast(format!("Enregistrement impossible : {error}."), None, cx),
        }
        cx.notify();
    }

    /// L'aperçu, en bas à droite de la page.
    pub(super) fn render_capture(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let Some(shown) = self.page_capture.shown.as_ref().filter(|_| self.fullscreen.is_none()) else {
            if self.page_capture.rect.replace(None).is_some() {
                self.sync_occlusion();
            }
            return None;
        };
        let theme = Theme::get(cx);
        let hover = theme.hover(theme.on_surface_variant);
        let (done, saved) = (shown.preview.is_some(), shown.saved);
        let serial = self.page_capture.serial;
        let card = div()
            .w(sp(PREVIEW_SIZE.0 as f32 + 24.))
            .p(sp(12.))
            .flex()
            .flex_col()
            .gap(sp(8.))
            .children(shown.preview.clone().map(|image| {
                div()
                    .w_full()
                    .max_h(sp(PREVIEW_SIZE.1 as f32))
                    .flex()
                    .justify_center()
                    .overflow_hidden()
                    .rounded(shape::SMALL)
                    .bg(theme.surface_container_highest)
                    .child(img(image).max_w_full().max_h(sp(PREVIEW_SIZE.1 as f32)).object_fit(gpui::ObjectFit::Contain))
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(sp(8.))
                    .child(icon(if done { Icon::Check } else { Icon::PhotoCamera }, ic(18.), theme.primary))
                    .child(div().flex_1().min_w_0().truncate().body_small().child(shown.text.clone()))
                    .children((done && !saved).then(|| {
                        text_button("capture-save", "Enregistrer", theme.primary)
                            .h(sp(28.))
                            .px(sp(8.))
                            .on_click(cx.listener(|this, _, _, cx| this.save_capture(cx)))
                    }))
                    .children(done.then(|| {
                        div()
                            .id("capture-close")
                            .size(sp(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(move |style| style.bg(hover))
                            .on_click(cx.listener(|this, _, _, cx| this.close_capture(cx)))
                            .child(icon(Icon::Close, ic(16.), theme.on_surface_variant))
                    })),
            );
        let card = self.floating(card, self.page_capture.rect.clone(), window, cx).bg(theme.surface_container_high).shadow_xl().with_animation(
            ("page-capture", serial as usize),
            Animation::new(Duration::from_millis(200)).with_easing(gpui::ease_out_quint()),
            |card, delta| card.opacity(delta),
        );
        let size = window.viewport_size();
        let position = point(size.width - sp(20.), size.height - sp(20.));
        Some(
            deferred(anchored().position(position).anchor(Anchor::BottomRight).snap_to_window_with_margin(px(8.)).child(card))
                .with_priority(1)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: Page = Page { x: 0., y: 100., view_width: 100., view_height: 50., width: 100., height: 400., ratio: 1. };

    fn area(x: f64, y: f64, width: f64, height: f64) -> Area {
        Area { x, y, width, height }
    }

    /// Page dont chaque ligne a sa couleur : un défaut d'assemblage se voit.
    fn line(y: u32) -> image::Rgba<u8> {
        image::Rgba([(y % 251) as u8, (y / 251) as u8, 7, 255])
    }

    fn screen_at(y: u32, ratio: u32) -> RgbaImage {
        RgbaImage::from_fn(100 * ratio, 50 * ratio, |_, row| line(y + row / ratio))
    }

    #[test]
    fn screens_are_assembled_without_seams() {
        let whole = area(0., 0., 100., 130.);
        let mut canvas = Canvas::new(whole, 2.);
        // Le dernier défilement s'arrête plus tôt : l'image recouvre la précédente.
        for y in [0, 50, 80] {
            canvas.paste(&screen_at(y, 2), 100., 0., f64::from(y));
        }
        assert_eq!(canvas.image.dimensions(), (200, 260));
        assert!((0..260).all(|row| *canvas.image.get_pixel(99, row) == line(row / 2)));
    }

    #[test]
    fn an_element_is_cut_out_of_the_screen() {
        let element = area(10., 120., 30., 20.);
        assert!(PAGE.shows(element) && !PAGE.shows(area(0., 90., 10., 10.)) && !PAGE.shows(area(0., 120., 10., 60.)));
        let mut canvas = Canvas::new(element, 2.);
        canvas.paste(&screen_at(100, 2), 100., 0., 100.);
        assert_eq!(canvas.image.dimensions(), (60, 40));
        assert_eq!((*canvas.image.get_pixel(0, 0), *canvas.image.get_pixel(59, 39)), (line(120), line(139)));
        // Hors de la page : rogné, ou refusé.
        assert_eq!(PAGE.clip(area(-5., 390., 20., 30.)), Some(area(0., 390., 15., 10.)));
        assert_eq!(PAGE.clip(area(200., 0., 10., 10.)), None);
    }

    #[test]
    fn endless_pages_give_bounded_images() {
        assert_eq!(fit(area(0., 0., 1500., 3000.), 2.), (1., 3000.));
        let (shrink, height) = fit(area(0., 0., 1500., 20_000.), 2.);
        assert!(shrink > 0.7 && shrink < 0.9 && (height - 20_000.).abs() < 1.);
        let (shrink, height) = fit(area(0., 0., 1500., 1_000_000.), 2.);
        assert_eq!(shrink, MIN_SHRINK);
        assert!(1500. * height * (2. * shrink).powi(2) <= MAX_PIXELS * 1.001);
    }

    #[test]
    fn long_captures_have_a_short_preview() {
        let small = image::load_from_memory(&preview(&RgbaImage::new(1000, 9000)).unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (528, 320));
        let small = image::load_from_memory(&preview(&RgbaImage::new(40, 20)).unwrap()).unwrap();
        assert_eq!((small.width(), small.height()), (40, 20));
    }
}

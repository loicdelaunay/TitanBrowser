//! Retrouver un élément par son uid, et le point de la page où l'atteindre.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::page::{Page, Stop, value_of};
use crate::ctx::lock;

/// Groupe des objets JavaScript retenus par les outils, rendu à la fin de chacun.
pub const GROUP: &str = "titanfox-mcp";

/// Élément d'un instantané.
#[derive(Clone)]
pub struct Node {
    /// Cadre d'un autre site qui pilote l'élément (`None` : la page).
    pub frame: Option<String>,
    /// Numéro du nœud pour le protocole DevTools.
    pub backend: i64,
    pub role: String,
}

/// Élément de la page, prêt à servir.
pub struct Element<'a> {
    page: &'a Page<'a>,
    pub session: Option<String>,
    pub object: String,
    pub role: String,
}

/// Point de la page, en pixels CSS.
#[derive(Clone, Copy)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// Peut-on agir sur l'élément ? Rend le point à viser, dans son cadre, ou ce
/// qui en empêche (`problem`).
const LOCATE: &str = r##"async function(enabled) {
  const el = this, view = el.ownerDocument.defaultView;
  const rects = () => {
    let list = [...el.getClientRects()];
    if (!list.length) {
      const range = el.ownerDocument.createRange();
      range.selectNodeContents(el);
      list = [...range.getClientRects()];
    }
    return list.filter(rect => rect.width > 0 && rect.height > 0);
  };
  if (!rects().length || getComputedStyle(el).visibility !== "visible") return { problem: "hidden" };
  if (enabled && el.matches(":disabled")) return { problem: "disabled" };
  el.scrollIntoViewIfNeeded(true);
  const place = () => { const rect = rects()[0]; return rect ? rect.left + "," + rect.top + "," + rect.width + "," + rect.height : ""; };
  const before = place();
  await new Promise(done => { requestAnimationFrame(() => requestAnimationFrame(done)); setTimeout(done, 100); });
  if (place() !== before) return { problem: "moving" };

  const deepest = (doc, x, y) => {
    let hit = doc.elementFromPoint(x, y);
    while (hit?.shadowRoot) {
      const inner = hit.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === hit) break;
      hit = inner;
    }
    return hit;
  };
  const inside = (node, box) => {
    for (; node; node = node.assignedSlot ?? node.parentElement ?? node.getRootNode().host) if (node === box) return true;
    return false;
  };
  const name = node => {
    const classes = [...node.classList].slice(0, 2).map(name => "." + name).join("");
    return "<" + node.localName + (node.id ? "#" + node.id : "") + classes + ">";
  };
  // Cadres du même site au-dessus de celui-ci : rien ne doit les recouvrir.
  const above = (x, y) => {
    for (let current = view; current !== current.parent; current = current.parent) {
      let frame;
      try { frame = current.frameElement; } catch {}
      if (!frame) return null;
      const rect = frame.getBoundingClientRect();
      x += rect.left + frame.clientLeft;
      y += rect.top + frame.clientTop;
      const hit = deepest(frame.ownerDocument, x, y);
      if (hit && hit !== frame) return hit;
    }
    return null;
  };

  let around, cover;
  for (const rect of rects().slice(0, 5)) {
    const left = Math.max(rect.left, 0), right = Math.min(rect.right, view.innerWidth);
    const top = Math.max(rect.top, 0), bottom = Math.min(rect.bottom, view.innerHeight);
    if (right <= left || bottom <= top) continue;
    for (const [h, v] of [[.5, .5], [.2, .5], [.8, .5], [.5, .2], [.5, .8], [.05, .05], [.95, .95]]) {
      const x = left + (right - left) * h, y = top + (bottom - top) * v;
      const hit = deepest(el.ownerDocument, x, y);
      if (!hit) continue;
      const over = above(x, y);
      if (over) { cover ??= over; continue; }
      const point = { x, y, left: rects()[0].left, top: rects()[0].top };
      if (inside(hit, el) || hit.closest("label")?.control === el) return point;
      // Un parent reçoit le clic : l'élément laisse passer la souris.
      if (inside(el, hit)) around ??= point; else cover ??= hit;
    }
  }
  if (around && !cover) return around;
  return cover ? { problem: "covered", by: name(cover) } : { problem: "offscreen" };
}"##;

impl<'a> Page<'a> {
    /// Élément désigné par un uid du dernier instantané.
    pub fn element(&'a self, uid: &str) -> Result<Element<'a>, Stop> {
        let node = {
            let state = lock(&self.state.interact);
            match state.nodes.get(uid) {
                Some(node) => node.clone(),
                None if state.nodes.is_empty() => {
                    return Err(Stop::Failed(format!("No snapshot found for page {}. Use take_snapshot to capture one.", self.id)));
                },
                None => {
                    return Err(Stop::Failed(format!(
                        "Element uid \"{uid}\" not found on page {}. Use take_snapshot to capture a new one.",
                        self.id
                    )));
                },
            }
        };
        let gone = || Stop::Failed(format!("Element with uid {uid} no longer exists on the page. Use take_snapshot to capture a new one."));
        let session = match &node.frame {
            Some(frame) => Some(self.session_of(frame).ok_or_else(gone)?),
            None => None,
        };
        let resolve = json!({ "backendNodeId": node.backend, "objectGroup": GROUP });
        let object = match self.cdp(session.as_deref(), "DOM.resolveNode", resolve) {
            Ok(reply) => reply["object"]["objectId"].as_str().ok_or_else(gone)?.to_owned(),
            Err(Stop::Dialog) => return Err(Stop::Dialog),
            Err(Stop::Failed(_)) => return Err(gone()),
        };
        let found = Element { page: self, session, object, role: node.role };
        // Un texte vaut pour l'élément qui le contient, le document pour sa racine.
        let element = found.handle(
            "function() {
                const element = this.nodeType === 9 ? this.documentElement : this.nodeType === 1 ? this : this.parentElement ?? this.parentNode?.host;
                return element?.isConnected ? element : null;
            }",
        )?;
        element.ok_or_else(gone)
    }
}

impl<'a> Element<'a> {
    fn call_raw(&self, function: &str, arguments: Value, by_value: bool) -> Result<Value, Stop> {
        let params = json!({
            "objectId": self.object,
            "functionDeclaration": function,
            "arguments": arguments,
            "returnByValue": by_value,
            "awaitPromise": true,
            "userGesture": true,
            "objectGroup": GROUP,
        });
        self.page.cdp(self.session.as_deref(), "Runtime.callFunctionOn", params)
    }

    /// Appelle une fonction dont `this` est l'élément.
    pub fn call(&self, function: &str, arguments: &[Value]) -> Result<Value, Stop> {
        let arguments = arguments.iter().map(|value| json!({ "value": value })).collect();
        value_of(self.call_raw(function, arguments, true)?)
    }

    /// Élément rendu par la fonction, s'il y en a un.
    pub fn handle(&self, function: &str) -> Result<Option<Element<'a>>, Stop> {
        let reply = self.call_raw(function, json!([]), false)?;
        Ok(reply["result"]["objectId"].as_str().map(|object| Element {
            page: self.page,
            session: self.session.clone(),
            object: object.to_owned(),
            role: self.role.clone(),
        }))
    }

    /// Amène l'élément à l'écran et rend le point où l'atteindre, quand il est
    /// visible, immobile, actif et que rien ne le recouvre.
    pub fn reach(&self, enabled: bool) -> Result<Point, Stop> {
        // Une case cachée au profit d'un dessin s'atteint par son libellé.
        let label = self.handle(
            "function() {
                const shown = element => element.getClientRects().length > 0 && element.checkVisibility({ visibilityProperty: true });
                return !shown(this) && this.labels ? [...this.labels].find(shown) ?? null : null;
            }",
        )?;
        let target = label.as_ref().unwrap_or(self);
        let limit = Instant::now() + self.page.patience();
        loop {
            let found = target.call(LOCATE, &[json!(enabled)])?;
            let problem = match (found["x"].as_f64(), found["y"].as_f64()) {
                (Some(x), Some(y)) => {
                    let shift = target.shift(&found)?;
                    let point = Point { x: x + shift.x, y: y + shift.y };
                    match self.page.to_page(target.session.as_deref(), point)? {
                        Ok(point) => return Ok(point),
                        Err(problem) => {
                            // Visible dans son cadre, mais pas dans la page :
                            // les cadres du dessus doivent défiler aussi.
                            target.call("function() { this.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' }) }", &[])?;
                            problem
                        },
                    }
                },
                _ => match found["problem"].as_str().unwrap_or_default() {
                    "hidden" => "The element is not visible.".into(),
                    "disabled" => "The element is disabled.".into(),
                    "moving" => "The element keeps moving.".into(),
                    "covered" => format!("The element is covered by {} at the click point.", found["by"].as_str().unwrap_or_default()),
                    _ => "The element stays outside of the viewport.".to_owned(),
                },
            };
            if Instant::now() >= limit {
                return Err(Stop::Failed(problem));
            }
            self.page.sleep(Duration::from_millis(100))?;
        }
    }

    /// Décalage entre les coordonnées du cadre de l'élément et celles de sa
    /// session : un cadre du même site partage celle de la page.
    fn shift(&self, found: &Value) -> Result<Point, Stop> {
        let quads = match self.page.cdp(self.session.as_deref(), "DOM.getContentQuads", json!({ "objectId": self.object })) {
            Ok(quads) => quads,
            Err(Stop::Dialog) => return Err(Stop::Dialog),
            // Élément sans boîte à lui (« display: contents »).
            Err(Stop::Failed(_)) => return Ok(Point { x: 0., y: 0. }),
        };
        let quad: Vec<f64> = quads["quads"][0].as_array().into_iter().flatten().filter_map(Value::as_f64).collect();
        let least = |start: usize| quad.iter().skip(start).step_by(2).copied().fold(f64::INFINITY, f64::min);
        let from = |least: f64, local: &Value| if least.is_finite() { least - local.as_f64().unwrap_or(least) } else { 0. };
        Ok(Point { x: from(least(0), &found["left"]), y: from(least(1), &found["top"]) })
    }

    /// Rectangle de l'élément dans la page visible : x, y, largeur, hauteur.
    pub fn bounds(&self) -> Result<Option<(Point, f64, f64)>, Stop> {
        let rect = self.call(
            "async function() {
                this.scrollIntoViewIfNeeded(true);
                await new Promise(done => { requestAnimationFrame(() => requestAnimationFrame(done)); setTimeout(done, 100); });
                const rect = this.getBoundingClientRect(), first = this.getClientRects()[0] ?? rect;
                return { x: rect.x, y: rect.y, width: rect.width, height: rect.height, left: first.left, top: first.top };
            }",
            &[],
        )?;
        let number = |name: &str| rect[name].as_f64().unwrap_or_default();
        if number("width") <= 0. || number("height") <= 0. {
            return Ok(None);
        }
        let shift = self.shift(&rect)?;
        let point = Point { x: number("x") + shift.x, y: number("y") + shift.y };
        let origin = self.page.origin(self.session.as_deref())?.0;
        Ok(Some((Point { x: point.x + origin.x, y: point.y + origin.y }, number("width"), number("height"))))
    }

    pub fn backend(&self) -> Result<i64, Stop> {
        let node = self.page.cdp(self.session.as_deref(), "DOM.describeNode", json!({ "objectId": self.object }))?;
        node["node"]["backendNodeId"].as_i64().ok_or_else(|| "The element no longer exists.".into())
    }
}

impl Page<'_> {
    /// Coin d'un cadre d'un autre site dans la page, et le nœud qui le porte
    /// dans le document principal.
    fn origin(&self, session: Option<&str>) -> Result<(Point, Option<i64>), Stop> {
        let (mut origin, mut owner) = (Point { x: 0., y: 0. }, None);
        let mut current = session.map(str::to_owned);
        while let Some(session) = current {
            let (frame, parent) =
                self.frame_of(&session).ok_or("The frame of the element no longer exists. Use take_snapshot to capture a new one.")?;
            let holder = self.cdp(parent.as_deref(), "DOM.getFrameOwner", json!({ "frameId": frame }))?["backendNodeId"].clone();
            let model = self.cdp(parent.as_deref(), "DOM.getBoxModel", json!({ "backendNodeId": holder }))?;
            origin.x += model["model"]["content"][0].as_f64().unwrap_or_default();
            origin.y += model["model"]["content"][1].as_f64().unwrap_or_default();
            owner = holder.as_i64();
            current = parent;
        }
        Ok((origin, owner))
    }

    /// Point d'un cadre ramené dans la page ; l'erreur intérieure dit pourquoi
    /// il n'y est pas atteignable.
    fn to_page(&self, session: Option<&str>, point: Point) -> Result<Result<Point, String>, Stop> {
        let (origin, owner) = self.origin(session)?;
        let point = Point { x: point.x + origin.x, y: point.y + origin.y };
        let Some(owner) = owner else { return Ok(Ok(point)) };
        let owner = self.cdp(None, "DOM.resolveNode", json!({ "backendNodeId": owner, "objectGroup": GROUP }))?;
        let hit = json!({
            "objectId": owner["object"]["objectId"],
            "functionDeclaration": "function(x, y) { const hit = this.getRootNode().elementFromPoint(x, y); return hit && (hit === this ? 'reached' : 'covered') }",
            "arguments": [{ "value": point.x }, { "value": point.y }],
            "returnByValue": true,
        });
        Ok(match value_of(self.cdp(None, "Runtime.callFunctionOn", hit)?)?.as_str() {
            Some("reached") => Ok(point),
            Some(_) => Err("The frame of the element is covered at the click point.".into()),
            None => Err("The element stays outside of the viewport.".into()),
        })
    }
}

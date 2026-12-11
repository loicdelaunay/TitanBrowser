//! Script injecté dans la page par l'inspecteur. Il définit une fois
//! `window.__tfi`, puis exécute l'appel demandé (à la place de `CALL`).
//!
//! Les nœuds sont désignés par un numéro attribué à leur première
//! apparition ; le dernier élément choisi au pointeur est annoncé par un
//! message de console spécial, que le shell intercepte.

pub const PICK_PREFIX: &str = "__titanfox_pick__:";

const HELPER: &str = r#"(function () {
if (!window.__tfi) {
  const ids = new WeakMap();
  const nodes = new Map();
  let next = 1;
  let overlay = null;
  const idOf = (n) => {
    let id = ids.get(n);
    if (!id) { id = next++; ids.set(n, id); nodes.set(id, n); }
    return id;
  };
  const visible = (c) => c !== overlay && (c.nodeType === 1 || c.nodeType === 8 || (c.nodeType === 3 && c.data.trim()));
  const clip = (s, n) => (s.length > n ? s.slice(0, n) + '…' : s);
  const summary = (n) => {
    const s = { id: idOf(n), type: n.nodeType };
    if (n.nodeType === 1) {
      s.tag = n.localName;
      s.attrs = Array.from(n.attributes).slice(0, 40).map((a) => [a.name, clip(a.value, 240)]);
      s.count = Array.from(n.childNodes).filter(visible).length;
    } else {
      s.text = clip(n.data.trim(), 400);
    }
    return s;
  };
  const children = (n) => (n ? Array.from(n.childNodes).filter(visible).slice(0, 1000).map(summary) : []);
  const highlight = (n) => {
    if (!overlay) {
      overlay = document.createElement('div');
      overlay.style.cssText = 'position:fixed;pointer-events:none;z-index:2147483647;' +
        'background:rgba(111,168,220,.35);outline:1px solid rgba(40,110,200,.9);display:none';
    }
    if (!n || n.nodeType !== 1) { overlay.style.display = 'none'; return; }
    if (!overlay.isConnected) document.documentElement.appendChild(overlay);
    const r = n.getBoundingClientRect();
    Object.assign(overlay.style, { display: 'block', left: r.left + 'px', top: r.top + 'px', width: r.width + 'px', height: r.height + 'px' });
  };
  const path = (n) => {
    const out = [];
    while (n && n.nodeType === 1) { out.unshift(n); n = n.parentElement; }
    return out;
  };
  const reveal = (n) => {
    const chain = path(n);
    return {
      root: chain.length ? summary(chain[0]) : null,
      levels: chain.slice(0, -1).map((a) => ({ id: idOf(a), children: children(a) })),
      target: n ? idOf(n) : null,
    };
  };
  window.__tfi = {
    root: () => ({ root: summary(document.documentElement), children: children(document.documentElement) }),
    children: (id) => children(nodes.get(id)),
    details: (id) => {
      const n = nodes.get(id);
      if (!n || n.nodeType !== 1) return null;
      highlight(n);
      const r = n.getBoundingClientRect();
      const cs = getComputedStyle(n);
      const props = ['display', 'position', 'box-sizing', 'width', 'height', 'margin-top', 'margin-right',
        'margin-bottom', 'margin-left', 'padding-top', 'padding-right', 'padding-bottom', 'padding-left',
        'border-top-width', 'border-right-width', 'border-bottom-width', 'border-left-width', 'color',
        'background-color', 'font-family', 'font-size', 'font-weight', 'line-height', 'text-align',
        'flex-direction', 'flex-wrap', 'justify-content', 'align-items', 'gap', 'grid-template-columns',
        'overflow', 'opacity', 'z-index', 'visibility', 'transform', 'cursor'];
      const styles = [];
      for (const p of props) { const v = cs.getPropertyValue(p); if (v) styles.push([p, v]); }
      return {
        tag: n.localName,
        attrs: Array.from(n.attributes).map((a) => [a.name, clip(a.value, 2000)]),
        box: { x: r.left, y: r.top, w: r.width, h: r.height },
        styles,
        html: clip(n.outerHTML, 4000),
      };
    },
    highlight: (id) => { highlight(id ? nodes.get(id) : null); return true; },
    at: (x, y) => reveal(document.elementFromPoint(x, y)),
    pick: () => {
      const move = (e) => highlight(e.target);
      const click = (e) => {
        e.preventDefault();
        e.stopPropagation();
        document.removeEventListener('mousemove', move, true);
        document.removeEventListener('click', click, true);
        console.log(PICK + JSON.stringify(reveal(e.target)));
      };
      document.addEventListener('mousemove', move, true);
      document.addEventListener('click', click, true);
      return true;
    },
    storage: () => {
      const dump = (s) => {
        const out = [];
        try { for (let i = 0; i < s.length; i++) { const k = s.key(i); out.push([k, clip(String(s.getItem(k)), 2000)]); } } catch (e) {}
        return out;
      };
      const cookies = document.cookie.split(';').map((c) => c.trim()).filter(Boolean)
        .map((c) => { const i = c.indexOf('='); return i < 0 ? [c, ''] : [c.slice(0, i), c.slice(i + 1)]; });
      return { local: dump(localStorage), session: dump(sessionStorage), cookies };
    },
    clearStorage: (kind) => {
      if (kind === 'local') localStorage.clear();
      if (kind === 'session') sessionStorage.clear();
      if (kind === 'cookies') {
        for (const c of document.cookie.split(';')) {
          const name = c.split('=')[0].trim();
          if (name) document.cookie = name + '=; expires=Thu, 01 Jan 1970 00:00:00 GMT; path=/';
        }
      }
      return true;
    },
    sources: () => ({
      scripts: Array.from(document.scripts).map((s, i) => ({ i, src: s.src || '', size: s.src ? 0 : s.text.length, type: s.type || '' })),
      styles: Array.from(document.querySelectorAll('link[rel~=stylesheet], style')).map((s, i) => ({ i, src: s.href || '', size: s.localName === 'style' ? s.textContent.length : 0 })),
    }),
    sourceText: (kind, i) => {
      if (kind === 'script') { const s = document.scripts[i]; return s ? s.text.slice(0, 600000) : ''; }
      const s = document.querySelectorAll('link[rel~=stylesheet], style')[i];
      return s && s.localName === 'style' ? s.textContent.slice(0, 600000) : '';
    },
    perf: () => {
      const entries = (type) => (performance.getEntriesByType ? performance.getEntriesByType(type) : []);
      const nav = entries('navigation')[0];
      const t = performance.timing || {};
      const res = entries('resource');
      return {
        url: location.href,
        title: document.title,
        nodes: document.getElementsByTagName('*').length,
        scripts: document.scripts.length,
        images: document.images.length,
        stylesheets: document.styleSheets.length,
        resources: res.length,
        transfer: res.reduce((a, r) => a + (r.transferSize || 0), 0),
        domContentLoaded: nav ? nav.domContentLoadedEventEnd : (t.domContentLoadedEventEnd - t.navigationStart) || 0,
        load: nav ? nav.loadEventEnd : (t.loadEventEnd - t.navigationStart) || 0,
        slowest: res.slice().sort((a, b) => b.duration - a.duration).slice(0, 10)
          .map((r) => ({ name: r.name, type: r.initiatorType, duration: r.duration, size: r.transferSize || 0 })),
      };
    },
  };
}
return CALL;
})()"#;

/// Script complet pour l'appel `call` (par exemple `__tfi.children(12)`).
pub fn script(call: &str) -> String {
    HELPER.replace("PICK", &format!("{PICK_PREFIX:?}")).replace("CALL", call)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_embeds_the_call_and_the_pick_marker() {
        let js = script("__tfi.children(3)");
        assert!(js.contains("return __tfi.children(3);"));
        assert!(js.contains("console.log(\"__titanfox_pick__:\" + JSON.stringify"));
        assert!(!js.contains("CALL"));
    }
}

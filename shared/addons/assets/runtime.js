// Côté page des addons de TitanFox : décide si l'addon agit sur ce document,
// puis lui donne l'objet `titan` (référence : addons/README-IA.md).
// `D` : l'addon et ses réglages ; `code` : ses fichiers, un tableau par règle.
function titanfoxAddon(D, code, makeTools) {
  'use strict';
  const url = location.href;

  // --- Adresses (mêmes règles que `pattern.rs`) ---------------------------
  function split(text) {
    const at = text.search(/[/?]/);
    return at < 0 ? [text, '/'] : [text.slice(0, at), text.slice(at)];
  }
  function glob(pattern, text) {
    const parts = pattern.split('*');
    const first = parts.shift();
    if (!text.startsWith(first)) return false;
    let rest = text.slice(first.length);
    if (!parts.length) return rest === '';
    const last = parts.pop();
    for (const part of parts) {
      const at = rest.indexOf(part);
      if (at < 0) return false;
      rest = rest.slice(at + part.length);
    }
    return rest.endsWith(last);
  }
  function matches(pattern, address) {
    const cut = address.indexOf('://');
    if (cut < 0) return false;
    const scheme = address.slice(0, cut);
    if (scheme !== 'http' && scheme !== 'https') return false;
    if (pattern === '<all_urls>') return true;
    const wanted = pattern.slice(0, pattern.indexOf('://'));
    if (wanted !== '*' && wanted !== scheme) return false;
    const [hostPattern, pathPattern] = split(pattern.slice(wanted.length + 3));
    const [authority, path] = split(address.slice(cut + 3).split('#')[0]);
    const host = authority.split('@').pop().split(':')[0].toLowerCase();
    const base = hostPattern.startsWith('*.') ? hostPattern.slice(2) : null;
    const hostOk = hostPattern === '*' || (base === null ? host === hostPattern : host === base || host.endsWith('.' + base));
    return hostOk && glob(pathPattern, path);
  }
  if (D.test) return matches;

  const top = (() => { try { return window.top === window; } catch (_) { return false; } })();
  const active = D.pages.map((page, index) => ({ page, index })).filter(({ page }) =>
    (top || page.frames)
    && (page.window === 'any' || (page.window === 'app') === D.app)
    && page.matches.some((text) => matches(text, url))
    && !page.exclude.some((text) => matches(text, url)));
  if (!active.length) return;

  // Fonctions du navigateur gardées avant que la page puisse les remplacer.
  const native = {
    fetch: window.fetch, parse: JSON.parse, stringify: JSON.stringify,
    setTimeout: window.setTimeout.bind(window), Response: window.Response,
  };
  const log = (...args) => console.log(`%c${D.name}`, 'color:#e8710a;font-weight:600', ...args);
  const guard = (fn, ...args) => {
    try {
      const result = fn(...args);
      if (result && typeof result.catch === 'function') result.catch((error) => console.error(`${D.name} :`, error));
      return result;
    } catch (error) { console.error(`${D.name} :`, error); }
  };

  // --- Échanges avec le navigateur -----------------------------------------
  let requests = 0;
  const waiting = new Map();
  // Prise avant les scripts de la page : elle pourrait sinon lire le secret
  // de l'addon au passage, et parler à sa place.
  const channel = window.ipc;
  const post = channel && typeof channel.postMessage === 'function' ? channel.postMessage.bind(channel) : null;
  function send(message) {
    if (!post) return false;
    post('__tf_addon:' + native.stringify({ a: D.id, t: D.token, ...message }));
    return true;
  }
  function ask(message, seconds = 30) {
    return new Promise((resolve, reject) => {
      if (!top) return reject(new Error('indisponible dans un cadre'));
      const n = ++requests;
      waiting.set(n, { resolve, reject });
      if (!send({ ...message, n })) { waiting.delete(n); return reject(new Error('navigateur injoignable')); }
      native.setTimeout(() => { if (waiting.delete(n)) reject(new Error('délai dépassé')); }, seconds * 1000);
    });
  }

  // --- Réglages --------------------------------------------------------------
  let values = { ...D.values };
  const settingListeners = new Set();
  function applySettings(next, key) {
    const before = values;
    values = { ...next };
    const changed = Object.keys(values).filter((name) => values[name] !== before[name]);
    if (!changed.length) return;
    for (const page of active) syncPage(page);
    for (const fn of settingListeners) guard(fn, { ...values }, key ? [key] : changed);
    if (panel) panel.refresh();
  }
  const settings = {
    get: (key) => values[key],
    all: () => ({ ...values }),
    set(key, value) {
      if (!(key in values)) throw new Error(`réglage inconnu : ${key}`);
      send({ m: 'setting', key, value });
      applySettings({ ...values, [key]: value }, key);
    },
    onChange(fn) { settingListeners.add(fn); return () => settingListeners.delete(fn); },
  };

  // --- Styles : insensibles à la politique de sécurité du site ---------------
  const sheets = new Set();
  function keepSheets() {
    const missing = [...sheets].filter((sheet) => !document.adoptedStyleSheets.includes(sheet));
    if (missing.length) document.adoptedStyleSheets = [...document.adoptedStyleSheets, ...missing];
  }
  function css(text) {
    const sheet = new CSSStyleSheet();
    sheet.replaceSync(text);
    sheets.add(sheet);
    keepSheets();
    return {
      replace: (next) => { sheet.replaceSync(next); keepSheets(); },
      remove: () => { sheets.delete(sheet); document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet); },
    };
  }
  // Un site qui pose ses propres feuilles retire parfois les nôtres.
  for (const name of ['DOMContentLoaded', 'load']) window.addEventListener(name, keepSheets, { once: true });

  // --- Page -------------------------------------------------------------------
  const ready = () => new Promise((resolve) => {
    if (document.readyState !== 'loading') resolve();
    else document.addEventListener('DOMContentLoaded', () => resolve(), { once: true });
  });
  const idle = () => new Promise((resolve) => {
    if (document.readyState === 'complete') resolve();
    else window.addEventListener('load', () => resolve(), { once: true });
  });
  const watchers = new Set();
  let observer = null;
  function watch(check) {
    watchers.add(check);
    if (!observer) {
      let planned = false;
      observer = new MutationObserver(() => {
        if (planned) return;
        planned = true;
        // Une seule passe par image, quel que soit le nombre de changements.
        native.setTimeout(() => { planned = false; for (const one of [...watchers]) guard(one); }, 50);
      });
      observer.observe(document, { childList: true, subtree: true });
    }
    guard(check);
    return () => {
      watchers.delete(check);
      if (!watchers.size && observer) { observer.disconnect(); observer = null; }
    };
  }
  const dom = {
    ready,
    idle,
    /** Premier élément qui correspond, dès qu'il existe. */
    wait(selector, seconds = 30) {
      return new Promise((resolve, reject) => {
        let stop = null;
        let done = false;
        const timer = native.setTimeout(() => { done = true; if (stop) stop(); reject(new Error(`introuvable : ${selector}`)); }, seconds * 1000);
        stop = watch(() => {
          const found = !done && document.querySelector(selector);
          if (!found) return;
          done = true;
          clearTimeout(timer);
          if (stop) stop(); else native.setTimeout(() => stop(), 0);
          resolve(found);
        });
      });
    },
    /** `fn` une fois par élément, présent ou à venir. */
    each(selector, fn) {
      const seen = new WeakSet();
      return watch(() => {
        for (const element of document.querySelectorAll(selector)) {
          if (seen.has(element)) continue;
          seen.add(element);
          guard(fn, element);
        }
      });
    },
    /** Crée un élément sans HTML (permis par tous les sites). */
    create(tag, attributes = {}, ...children) {
      const svg = ['svg', 'path', 'circle', 'g', 'rect'].includes(tag);
      const element = svg ? document.createElementNS('http://www.w3.org/2000/svg', tag) : document.createElement(tag);
      for (const [name, value] of Object.entries(attributes)) {
        if (name.startsWith('on') && typeof value === 'function') element.addEventListener(name.slice(2), value);
        else if (name === 'style' && typeof value === 'object') Object.assign(element.style, value);
        else if (name === 'text') element.textContent = value;
        else if (value === true) element.setAttribute(name, '');
        else if (value !== false && value !== null && value !== undefined) element.setAttribute(name, value);
      }
      element.append(...children.flat().filter((child) => child !== null && child !== undefined && child !== false));
      return element;
    },
  };

  // Sites d'une seule page : l'adresse change sans rechargement.
  const navigateListeners = new Set();
  let lastUrl = url;
  function checkUrl() {
    if (location.href === lastUrl) return;
    const from = lastUrl;
    lastUrl = location.href;
    for (const fn of navigateListeners) guard(fn, lastUrl, from);
  }
  function onNavigate(fn) {
    if (!navigateListeners.size) {
      for (const name of ['pushState', 'replaceState']) {
        const original = history[name];
        history[name] = function () { const result = original.apply(this, arguments); native.setTimeout(checkUrl, 0); return result; };
      }
      window.addEventListener('popstate', () => native.setTimeout(checkUrl, 0));
      window.addEventListener('hashchange', checkUrl);
    }
    navigateListeners.add(fn);
    return () => navigateListeners.delete(fn);
  }

  // --- Réseau de la page -----------------------------------------------------
  const jsonRules = [];
  const absolute = (address) => { try { return new URL(address, location.href).href; } catch (_) { return ''; } };
  const rulesFor = (address) => { const full = absolute(address); return jsonRules.filter((rule) => matches(rule.pattern, full)).map((rule) => (data) => rule.fn(data, full)); };
  function rewrite(text, rules) {
    let data;
    try { data = native.parse(text); } catch (_) { return text; }
    for (const rule of rules) {
      try { const next = rule(data); if (next !== undefined) data = next; } catch (error) { console.error(`${D.name} :`, error); }
    }
    return native.stringify(data);
  }
  function hookNetwork() {
    const pageFetch = window.fetch;
    window.fetch = async function fetch(input) {
      const response = await pageFetch.apply(this, arguments);
      const rules = rulesFor(response.url || (input && input.url) || String(input));
      if (!rules.length) return response;
      try {
        const text = await response.clone().text();
        const next = new native.Response(rewrite(text, rules), { status: response.status, statusText: response.statusText, headers: response.headers });
        Object.defineProperty(next, 'url', { value: response.url });
        return next;
      } catch (_) { return response; }
    };
    const proto = XMLHttpRequest.prototype;
    const cache = new WeakMap();
    for (const name of ['responseText', 'response']) {
      const own = Object.getOwnPropertyDescriptor(proto, name);
      if (!own || !own.get) continue;
      Object.defineProperty(proto, name, {
        ...own,
        get() {
          const value = own.get.call(this);
          if (this.readyState !== 4 || !value) return value;
          const rules = rulesFor(this.responseURL);
          if (!rules.length) return value;
          const kept = cache.get(this);
          if (kept && kept.value === value) return kept.next;
          let next = value;
          if (typeof value === 'string') next = rewrite(value, rules);
          else if (this.responseType === 'json') next = native.parse(rewrite(native.stringify(value), rules));
          cache.set(this, { value, next });
          return next;
        },
      });
    }
  }
  const net = {
    /** Modifie les réponses JSON reçues par la page. */
    json(pattern, fn) {
      if (!jsonRules.length) hookNetwork();
      const rule = { pattern, fn };
      jsonRules.push(rule);
      return () => { const at = jsonRules.indexOf(rule); if (at >= 0) jsonRules.splice(at, 1); };
    },
  };

  // --- Commandes et raccourcis -------------------------------------------------
  const handlers = new Map();
  const run = (id) => { if (id === '__settings') return ui.openSettings(); const fn = handlers.get(id); if (fn) guard(fn); };
  function shortcutOf(event) {
    const parts = [];
    if (event.ctrlKey || event.metaKey) parts.push('Ctrl');
    if (event.altKey) parts.push('Alt');
    if (event.shiftKey) parts.push('Shift');
    parts.push(event.key.length === 1 ? event.key.toUpperCase() : event.key);
    return parts.join('+');
  }
  if (top && D.commands.some((command) => command.shortcut)) {
    window.addEventListener('keydown', (event) => {
      if (!event.isTrusted || event.repeat) return;
      const typed = shortcutOf(event);
      const command = D.commands.find((one) => one.shortcut === typed && handlers.has(one.id));
      if (!command) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      run(command.id);
    }, true);
  }

  // --- Panneau de réglages dans la page ------------------------------------------
  let panel = null;
  const PANEL_CSS = `
    :host{all:initial}
    .back{position:fixed;inset:0;z-index:2147483646;background:rgba(0,0,0,.5);display:flex;align-items:center;justify-content:center;font:14px/1.45 system-ui,"Segoe UI",Roboto,sans-serif;color:#e8e8ec}
    .box{width:min(520px,calc(100vw - 24px));max-height:min(760px,calc(100vh - 32px));display:flex;flex-direction:column;background:#1b1c20;border:1px solid rgba(255,255,255,.1);border-radius:18px;box-shadow:0 24px 80px rgba(0,0,0,.55);overflow:hidden}
    header{display:flex;align-items:center;gap:12px;padding:16px 18px;border-bottom:1px solid rgba(255,255,255,.08)}
    header div{flex:1;min-width:0}h2{margin:0;font-size:16px;font-weight:650}small{color:#a5a6ae;font-size:12px}
    main{overflow:auto;padding:4px 18px 14px}h3{margin:18px 0 2px;font-size:12px;font-weight:650;color:#ff9d5c}
    .row{display:flex;align-items:center;gap:16px;padding:10px 0;border-bottom:1px solid rgba(255,255,255,.05)}
    .row>div{flex:1;min-width:0}.row b{display:block;font-weight:500}.row small{display:block;margin-top:1px}
    button{font:inherit;color:inherit;background:rgba(255,255,255,.08);border:0;border-radius:10px;padding:8px 14px;cursor:pointer}button:hover{background:rgba(255,255,255,.15)}
    :focus-visible{outline:2px solid #ff9d5c;outline-offset:2px}
    select,input[type=text]{font:inherit;color:inherit;background:#2a2b31;border:1px solid rgba(255,255,255,.12);border-radius:9px;padding:7px 9px;max-width:200px}
    input[type=range]{width:130px;accent-color:#ff8a3d}input[type=color]{width:44px;height:30px;padding:0;border:0;background:none}
    .range{display:flex;align-items:center;gap:10px}.range span{min-width:52px;text-align:right;font-variant-numeric:tabular-nums;color:#c9cad1}
    .switch{appearance:none;flex:none;width:42px;height:24px;border-radius:12px;background:#45464e;position:relative;cursor:pointer;transition:background .15s;margin:0}
    .switch::after{content:"";position:absolute;top:3px;left:3px;width:18px;height:18px;border-radius:50%;background:#fff;transition:transform .15s}
    .switch:checked{background:#ff8a3d}.switch:checked::after{transform:translateX(18px)}
    footer{display:flex;justify-content:space-between;padding:12px 18px;border-top:1px solid rgba(255,255,255,.08)}
    @media (prefers-reduced-motion:reduce){*{transition:none!important}}`;
  function control(def) {
    const el = dom.create;
    const set = (value) => {
      // Une page ne peut que retirer cet accord : TitanFox ignorerait le reste.
      if (def.key === 'session_always' && value) {
        send({ m: 'toast', text: `« ${def.label} » s'active dans les réglages de TitanFox, rubrique Addons.` });
        return panel && panel.refresh();
      }
      settings.set(def.key, value);
    };
    if (def.type === 'toggle') {
      const input = el('input', { type: 'checkbox', class: 'switch', role: 'switch', 'aria-label': def.label, onchange: () => set(input.checked) });
      return [input, () => { input.checked = values[def.key]; }];
    }
    if (def.type === 'choice') {
      const input = el('select', { 'aria-label': def.label, onchange: () => set(input.value) }, def.options.map((o) => el('option', { value: o.value, text: o.label })));
      return [input, () => { input.value = values[def.key]; }];
    }
    if (def.type === 'number') {
      const shown = el('span');
      const show = (value) => { shown.textContent = `${Math.round(value * 100) / 100}${def.unit ? ' ' + def.unit : ''}`; };
      const input = el('input', { type: 'range', min: def.min ?? 0, max: def.max ?? 100, step: def.step ?? 1, 'aria-label': def.label, oninput: () => show(+input.value), onchange: () => set(+input.value) });
      return [el('div', { class: 'range', style: { flex: 'none' } }, input, shown), () => { input.value = values[def.key]; show(values[def.key]); }];
    }
    const input = el('input', { type: def.type === 'color' ? 'color' : 'text', 'aria-label': def.label, onchange: () => set(input.value) });
    return [input, () => { input.value = values[def.key]; }];
  }
  const ui = {
    /** Réglages de l'addon, dessinés d'après `addon.json`. */
    openSettings() {
      if (panel || !top) return;
      const el = dom.create;
      const host = el('div');
      const root = host.attachShadow({ mode: 'closed' });
      const style = new CSSStyleSheet();
      style.replaceSync(PANEL_CSS);
      root.adoptedStyleSheets = [style];
      const refreshers = [];
      const main = el('main');
      let group = null;
      for (const def of D.settings) {
        if (def.group && def.group !== group) main.append(el('h3', { text: def.group }));
        group = def.group;
        const [input, refresh] = control(def);
        refreshers.push(refresh);
        main.append(el('div', { class: 'row' }, el('div', {}, el('b', { text: def.label }), def.description ? el('small', { text: def.description }) : null), input));
      }
      if (!D.settings.length) main.append(el('p', { text: 'Cet addon n\'a pas de réglages.' }));
      const close = () => { host.remove(); window.removeEventListener('keydown', onKey, true); panel = null; };
      const onKey = (event) => { if (event.key === 'Escape') { event.stopImmediatePropagation(); close(); } else if (panel) event.stopPropagation(); };
      const closeButton = el('button', { text: 'Fermer', onclick: close });
      root.append(el('div', { class: 'back', onclick: (event) => { if (event.target === event.currentTarget) close(); } },
        el('div', { class: 'box', role: 'dialog', 'aria-modal': 'true', 'aria-label': D.name },
          el('header', {}, el('div', {}, el('h2', { text: D.name }), el('small', { text: `Addon TitanFox ${D.version}` }))),
          main,
          el('footer', {}, el('button', { text: 'Valeurs par défaut', onclick: () => { for (const def of D.settings) if (values[def.key] !== def.default) settings.set(def.key, def.default); } }), closeButton))));
      panel = { refresh: () => refreshers.forEach((fn) => fn()) };
      panel.refresh();
      document.documentElement.append(host);
      window.addEventListener('keydown', onKey, true);
      closeButton.focus();
    },
  };

  // --- Objet donné à l'addon -----------------------------------------------------
  const titan = {
    id: D.id, name: D.name, version: D.version, platform: D.platform, app: D.app, private: D.private,
    settings: Object.freeze(settings), dom: Object.freeze(dom), net: Object.freeze(net), ui: Object.freeze(ui),
    css, log, onNavigate, matches,
    storage: Object.freeze({
      get: (key) => ask({ m: 'get', key }),
      set: (key, value) => ask({ m: 'set', key, value: value === undefined ? null : value }),
      remove: (key) => ask({ m: 'set', key, value: null }),
      all: () => ask({ m: 'all' }),
    }),
    /** Requête faite par le navigateur : ni cookies, ni limites du site ; domaines de `hosts` seulement. */
    async fetch(address, options = {}) {
      const answer = await ask({ m: 'fetch', url: String(address), method: options.method || 'GET', headers: options.headers || {}, body: options.body ?? null }, 40);
      return { ok: answer.status >= 200 && answer.status < 300, status: answer.status, url: answer.url, text: async () => answer.body, json: async () => native.parse(answer.body) };
    },
    /** Vidéos des sites de l'addon, sur ordinateur (`"permissions": ["media"]`). */
    media: Object.freeze({
      available: !!D.media && top,
      /** `{ ready, received, total }` : outils prêts, ou avancement de leur installation. */
      status: () => ask({ m: 'media_status' }),
      /** Qualités proposées ; installe les outils la première fois (≈ 100 Mo). `session` : au nom du compte de l'utilisateur, que TitanFox interroge. */
      info: (address, { session = false } = {}) => ask({ m: 'media_info', url: absolute(address), ...(session ? { value: { session: true } } : {}) }, 1800),
      /** Ajoute aux téléchargements : `{ title, output, session }`, voir README-IA.md. */
      download: (address, { title = '', output, session = false }) => ask({ m: 'media_download', url: absolute(address), value: { title, output, ...(session ? { session: true } : {}) } }, 600),
    }),
    commands: Object.freeze({ on(id, fn) { handlers.set(id, fn); return () => handlers.delete(id); } }),
    browser: Object.freeze({
      openTab: (address) => { send({ m: 'tab', url: absolute(address) }); },
      toast: (text) => { send({ m: 'toast', text: String(text) }); },
      live: (card = null) => {
        if (top && !D.app && !D.private && D.platform !== 'android') send({ m: 'live', value: card });
      },
      status: (text = '', step = 0) => {
        if (top && !D.app && D.platform !== 'android') send({ m: 'status', text: String(text), value: step });
      },
      /** Couleur de l'onglet et de la barre de titre (`#rrggbb`, vide : celle du site). */
      setColor: (hex) => {
        const color = /^#[0-9a-f]{6}$/i.test(hex || '') ? hex.slice(1) : '';
        if (!window.ipc) return;
        window.ipc.postMessage('__tf_theme_color:' + color);
        window.ipc.postMessage('__tf_pwa_color:' + color);
      },
    }),
  };
  if (makeTools) titan.tools = Object.freeze(makeTools(titan));
  Object.freeze(titan);

  if (top) {
    Object.defineProperty(window, D.door, {
      value: (message) => {
        if (message.settings) return applySettings(message.settings);
        if (message.command) return run(message.command);
        const one = waiting.get(message.n);
        if (!one) return;
        waiting.delete(message.n);
        if (message.error) one.reject(Object.assign(new Error(message.error), message.code ? { code: message.code } : {})); else one.resolve(message.value);
      },
    });
  }

  // --- Démarrage -------------------------------------------------------------------
  function syncPage(entry) {
    const { page, index } = entry;
    const wanted = !page.when || values[page.when] === true;
    if (wanted && !entry.style && page.css) entry.style = css(page.css);
    if (!wanted && entry.style) { entry.style.remove(); entry.style = null; }
    if (!wanted || entry.started) return;
    entry.started = true;
    const start = () => { for (const fn of code[index] || []) guard(fn, titan); };
    if (page.run_at === 'start') start();
    else (page.run_at === 'ready' ? ready() : idle()).then(start);
  }
  for (const entry of active) syncPage(entry);
}

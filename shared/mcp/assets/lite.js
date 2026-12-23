// Pilotage d'une page sans protocole DevTools (WebKit, Servo).
//
// Posé une fois par document sous `window.__tfMcp` ; `lite/mod.rs` appelle
// ses fonctions par `call(nom, arguments)`, qui répond toujours aussitôt par
// une chaîne JSON : `{ok}`, `{error}` ou `{job}` pour un travail à relire
// avec `poll` (une promesse, ou un geste qui peut ouvrir un dialogue ou
// changer de page).
(() => {
  if (window.__tfMcp) return;

  const clean = (text) => (text || '').replace(/\s+/g, ' ').trim();
  const cut = (text, size) => (text.length > size ? text.slice(0, size) + '... <truncated>' : text);

  // --- Suivi : console, requêtes, activité de la page ---------------------------

  const messages = [];
  const requests = [];
  /** Le suivi a commencé après les premiers scripts de la page. */
  const late = document.readyState !== 'loading';
  let lastChange = Date.now();
  let leaving = false;

  addEventListener('beforeunload', () => { leaving = true; });
  addEventListener('pagehide', () => { leaving = true; });
  addEventListener('pageshow', () => { leaving = false; });
  new MutationObserver(() => { lastChange = Date.now(); })
    .observe(document, { subtree: true, childList: true, attributes: true, characterData: true });

  const describe = (value) => {
    if (value === null || value === undefined) return String(value);
    if (typeof value === 'function') return cut(String(value), 200);
    if (typeof value !== 'object') return String(value);
    if (value instanceof Error) return String(value.stack || '').includes(value.message) ? value.stack : `${value.name}: ${value.message}`;
    if (value instanceof Node) return value.nodeType === 1 ? cut(value.outerHTML, 200) : String(value.nodeName);
    try {
      return JSON.stringify(value) ?? String(value);
    } catch {
      return Object.prototype.toString.call(value);
    }
  };

  /** Pile d'appel au format de Chrome, sans les `skip` premières lignes. */
  const frames = (stack, skip = 0) => String(stack || '').split('\n').flatMap((line) => {
    const v8 = line.match(/^\s*at (?:(.*?) \()?(.*:\d+:\d+)\)?$/);
    if (v8) return [[v8[1], v8[2]]];
    const other = line.match(/^(.*?)@(.*:\d+:\d+)$/);
    return other ? [[other[1], other[2]]] : [];
  }).slice(skip).map(([name, where]) => `at ${name || '<anonymous>'} (${where})`);

  function log(type, args, stack) {
    messages.push({
      id: messages.length + 1,
      type,
      text: args.map((arg) => (typeof arg === 'object' && arg !== null && !(arg instanceof Error) && !(arg instanceof Node) ? cut(describe(arg), 1000) : describe(arg))).join(' '),
      args: args.map((arg) => cut(describe(arg), 5000)),
      plain: args.every((arg) => arg === null || typeof arg !== 'object'),
      stack,
    });
    if (messages.length > 1000) messages.shift();
  }

  const names = { group: 'startGroup', groupCollapsed: 'startGroupCollapsed', groupEnd: 'endGroup' };
  for (const method of ['log', 'debug', 'info', 'error', 'warn', 'dir', 'dirxml', 'table', 'trace', 'clear', 'group', 'groupCollapsed', 'groupEnd']) {
    const original = console[method];
    if (typeof original !== 'function') continue;
    console[method] = function (...args) {
      try { log(names[method] || method, args, frames(new Error().stack, 1)); } catch {}
      return original.apply(this, args);
    };
  }
  const assert = console.assert;
  console.assert = function (condition, ...args) {
    if (!condition) log('assert', args.length ? args : ['console.assert'], frames(new Error().stack, 1));
    return assert.call(this, condition, ...args);
  };
  function uncaught(error, prefix, message) {
    const text = error instanceof Error ? `${error.name}: ${error.message}` : message ?? describe(error);
    messages.push({ id: messages.length + 1, type: 'error', text: `Uncaught ${prefix}${text}`, args: [], plain: false, stack: frames(error?.stack) });
  }
  addEventListener('error', (event) => {
    if (event.target !== window) return;
    uncaught(event.error, '', String(event.message || '').replace(/^Uncaught /, ''));
  }, true);
  addEventListener('unhandledrejection', (event) => uncaught(event.reason, '(in promise) '));

  const newRequest = (method, url, type) => {
    const request = { id: requests.length + 1, method, url, type, status: 'pending', hooked: true };
    requests.push(request);
    return request;
  };
  const absolute = (url) => { try { return new URL(url, document.baseURI).href; } catch { return String(url); } };

  if (typeof window.fetch === 'function') {
    const original = window.fetch;
    window.fetch = function (input, init) {
      const asked = typeof Request === 'function' && input instanceof Request ? input : null;
      const request = newRequest(String(init?.method || asked?.method || 'GET').toUpperCase(), absolute(asked ? asked.url : input), 'fetch');
      const answer = original.apply(this, arguments);
      answer.then(
        (response) => { request.status = response.status ? String(response.status) : 'opaque'; },
        (error) => { request.status = error?.name === 'AbortError' ? 'net::ERR_ABORTED' : 'net::ERR_FAILED'; },
      );
      return answer;
    };
  }
  if (typeof XMLHttpRequest === 'function') {
    const { open, send } = XMLHttpRequest.prototype;
    const asked = new WeakMap();
    XMLHttpRequest.prototype.open = function (method, url) {
      asked.set(this, [String(method).toUpperCase(), absolute(url)]);
      return open.apply(this, arguments);
    };
    XMLHttpRequest.prototype.send = function () {
      const [method, url] = asked.get(this) || ['GET', ''];
      const request = newRequest(method, url, 'xhr');
      this.addEventListener('loadend', () => { request.status = this.status ? String(this.status) : 'net::ERR_FAILED'; });
      return send.apply(this, arguments);
    };
  }

  function resourceType(entry) {
    const file = entry.name.split(/[?#]/)[0].toLowerCase();
    if (/\.(woff2?|ttf|otf|eot)$/.test(file)) return 'font';
    if (/\.css$/.test(file)) return 'stylesheet';
    if (/\.(png|jpe?g|gif|webp|avif|svg|ico)$/.test(file)) return 'image';
    if (/\.webmanifest$/.test(file)) return 'manifest';
    return {
      script: 'script', link: 'stylesheet', img: 'image', image: 'image', video: 'media', audio: 'media', track: 'texttrack',
      iframe: 'document', frame: 'document', xmlhttprequest: 'xhr', fetch: 'fetch', beacon: 'ping', eventsource: 'eventsource',
    }[entry.initiatorType] || 'other';
  }
  function measured(entry) {
    const type = entry.entryType === 'navigation' ? 'document' : resourceType(entry);
    const status = entry.responseStatus ? String(entry.responseStatus) : 'unknown';
    // Déjà vue par l'accroche de fetch ou de XMLHttpRequest.
    const known = (type === 'fetch' || type === 'xhr') && requests.find((request) => request.hooked && !request.measured && request.url === entry.name);
    if (known) known.measured = true;
    else requests.push({ id: requests.length + 1, method: 'GET', url: entry.name, type, status });
  }
  try {
    const [navigation] = performance.getEntriesByType('navigation');
    if (navigation) measured(navigation);
    else if (/^http/.test(location.href)) requests.push({ id: 1, method: 'GET', url: location.href, type: 'document', status: 'unknown' });
    new PerformanceObserver((list) => list.getEntries().forEach(measured)).observe({ type: 'resource', buffered: true });
  } catch {}

  // --- Rôles et noms accessibles, approchés ----------------------------------------

  const INPUT_ROLES = { button: 'button', submit: 'button', reset: 'button', image: 'button', file: 'button', checkbox: 'checkbox', radio: 'radio', range: 'slider', number: 'spinbutton', search: 'searchbox', color: 'ColorWell', date: 'Date', time: 'InputTime', 'datetime-local': 'DateTime' };
  const TAG_ROLES = {
    article: 'article', aside: 'complementary', blockquote: 'blockquote', button: 'button', code: 'code', dd: 'definition', dialog: 'dialog',
    dt: 'term', em: 'emphasis', fieldset: 'group', figure: 'figure', form: 'form', h1: 'heading', h2: 'heading', h3: 'heading', h4: 'heading',
    h5: 'heading', h6: 'heading', hr: 'separator', iframe: 'Iframe', frame: 'Iframe', img: 'image', li: 'listitem', main: 'main', math: 'math', menu: 'list',
    meter: 'meter', nav: 'navigation', ol: 'list', optgroup: 'group', option: 'option', output: 'status', p: 'paragraph', progress: 'progressbar',
    search: 'search', strong: 'strong', summary: 'DisclosureTriangle', table: 'table', tbody: 'rowgroup', td: 'cell', textarea: 'textbox', tfoot: 'rowgroup',
    th: 'columnheader', thead: 'rowgroup', time: 'time', tr: 'row', ul: 'list', video: 'Video', audio: 'Audio', canvas: 'Canvas', label: 'LabelText',
  };
  const CONTROLS = new Set(['button', 'checkbox', 'ColorWell', 'combobox', 'DisclosureTriangle', 'listbox', 'menu', 'menubar', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'option', 'radio', 'scrollbar', 'searchbox', 'slider', 'spinbutton', 'switch', 'tab', 'textbox', 'tree', 'treeitem', 'Date', 'InputTime', 'DateTime']);
  const SHOWN = new Set(['heading', 'image', 'Iframe', 'link', 'dialog', 'alertdialog', 'alert', 'status', 'progressbar', 'meter', 'banner', 'complementary', 'contentinfo', 'form', 'main', 'navigation', 'region', 'search', 'Video', 'Audio', 'Canvas']);
  const NAMED_BY_CONTENT = new Set(['button', 'cell', 'checkbox', 'columnheader', 'DisclosureTriangle', 'gridcell', 'heading', 'link', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'option', 'radio', 'row', 'rowheader', 'switch', 'tab', 'tooltip', 'treeitem']);

  const tag = (el) => el.localName;
  /** Dialogue ouvert par `showModal` ; Servo ne connaît pas ce sélecteur. */
  const isModal = (el) => { try { return tag(el) === 'dialog' && el.matches(':modal'); } catch { return false; } };
  const isText = (el) => tag(el) === 'textarea' || (tag(el) === 'input' && !['button', 'submit', 'reset', 'image', 'file', 'checkbox', 'radio', 'range', 'color', 'hidden'].includes(el.type));

  function roleOf(el) {
    const explicit = clean(el.getAttribute('role')).split(' ')[0];
    if (explicit) return explicit === 'presentation' ? 'none' : explicit === 'img' ? 'image' : explicit;
    const name = tag(el);
    if (name === 'a' || name === 'area') return el.hasAttribute('href') ? 'link' : 'generic';
    if (name === 'input') return el.list ? 'combobox' : INPUT_ROLES[el.type] || 'textbox';
    if (name === 'select') return el.multiple || el.size > 1 ? 'listbox' : 'combobox';
    if (name === 'img' && el.getAttribute('alt') === '') return 'none';
    if (name === 'svg') return el.hasAttribute('aria-label') || el.querySelector('title') ? 'image' : 'none';
    if (name === 'header' || name === 'footer') return el.closest('article,aside,main,nav,section') ? 'generic' : name === 'header' ? 'banner' : 'contentinfo';
    if (name === 'section') return el.hasAttribute('aria-label') || el.hasAttribute('aria-labelledby') ? 'region' : 'generic';
    return TAG_ROLES[name] || 'generic';
  }

  function hidden(el) {
    if (el.getAttribute('aria-hidden') === 'true' || ['script', 'style', 'noscript', 'template', 'head', 'meta', 'link', 'title', 'datalist'].includes(tag(el))) return true;
    if (tag(el) === 'option' || tag(el) === 'optgroup') return el.hidden;
    if (tag(el) === 'input' && el.type === 'hidden') return true;
    return view(el).getComputedStyle(el).display === 'none';
  }
  const view = (el) => el.ownerDocument.defaultView || window;
  const invisible = (el) => view(el).getComputedStyle(el).visibility !== 'visible';

  /** Enfants affichés : arbre fantôme ouvert, éléments placés dans un `slot`. */
  function childrenOf(el) {
    if (el.shadowRoot) return [...el.shadowRoot.childNodes];
    if (tag(el) === 'slot') {
      const placed = el.assignedNodes({ flatten: true });
      return placed.length ? placed : [...el.childNodes];
    }
    if (tag(el) === 'details' && !el.open) return [...el.children].filter((child) => tag(child) === 'summary').slice(0, 1);
    return [...el.childNodes];
  }

  /** Contenu d'un champ. Comme Chrome : celui d'un champ secret reste des points. */
  const valueOf = (el) => (/^pass/.test(el.type) ? '•'.repeat(el.value.length) : el.value);

  /** Texte affiché dans un élément, sans celui de `skip` (champ placé dans son étiquette). */
  function contentText(el, skip) {
    let text = '';
    for (const child of childrenOf(el)) {
      if (child.nodeType === 3) text += child.data;
      if (child.nodeType !== 1 || child === skip || hidden(child)) continue;
      const inner = child.getAttribute('aria-label') || (tag(child) === 'img' ? child.alt : isText(child) ? valueOf(child) : contentText(child, skip));
      const inline = view(child).getComputedStyle(child).display.startsWith('inline');
      text += inline ? inner : ` ${inner} `;
    }
    return text;
  }

  function nameOf(el, role = roleOf(el)) {
    const ids = clean(el.getAttribute('aria-labelledby'));
    if (ids) {
      const text = clean(ids.split(' ').map((id) => { const by = el.getRootNode().getElementById?.(id); return by ? by.getAttribute('aria-label') || contentText(by) : ''; }).join(' '));
      if (text) return text;
    }
    const label = clean(el.getAttribute('aria-label'));
    if (label) return label;
    const name = tag(el);
    if (name === 'img' || name === 'area') { if (el.alt) return clean(el.alt); }
    if (name === 'svg') return clean(el.querySelector('title')?.textContent);
    if (name === 'optgroup') return clean(el.label);
    if (name === 'option') return clean(el.label || el.text);
    if (name === 'fieldset') { const legend = el.querySelector('legend'); if (legend) return clean(contentText(legend)); }
    if (name === 'table') { if (el.caption) return clean(contentText(el.caption)); }
    if (name === 'iframe') return clean(el.title);
    if (name === 'input' && ['submit', 'reset', 'button'].includes(el.type)) return clean(el.value) || { submit: 'Submit', reset: 'Reset' }[el.type] || '';
    if (name === 'input' && el.type === 'image') return clean(el.alt) || 'Submit';
    if (el.labels?.length) {
      const text = clean([...el.labels].map((by) => contentText(by, el)).join(' '));
      if (text) return text;
    }
    if (NAMED_BY_CONTENT.has(role)) { const text = clean(contentText(el)); if (text) return text; }
    return clean(el.title) || clean(el.placeholder) || clean(el.getAttribute('aria-placeholder'));
  }

  const isDisabled = (el) => el.matches(':disabled') || el.getAttribute('aria-disabled') === 'true';
  const isFocusable = (el) => el.tabIndex >= 0 && !el.matches(':disabled') && tag(el) !== 'iframe';
  function deepActive(doc = document) {
    let el = doc.activeElement;
    while (el) {
      let inner = null;
      try { inner = el.shadowRoot?.activeElement || el.contentDocument?.activeElement; } catch {}
      if (!inner || inner === el || (tag(inner) === 'body' && tag(el) !== 'iframe')) break;
      el = inner;
    }
    return el;
  }

  /** Attributs d'une ligne d'instantané, dans l'ordre et avec les noms de Chrome. */
  function attributes(el, role, name) {
    const is = (attribute) => el.getAttribute(attribute) === 'true';
    const found = {};
    if (['checkbox', 'radio', 'switch', 'menuitemcheckbox', 'menuitemradio'].includes(role)) {
      const mixed = el.indeterminate || el.getAttribute('aria-checked') === 'mixed';
      found.checked = mixed ? 'mixed' : 'checked' in el && tag(el) === 'input' ? el.checked : is('aria-checked');
    }
    const about = clean(el.getAttribute('aria-describedby')).split(' ').map((id) => id && el.getRootNode().getElementById?.(id)).filter(Boolean);
    found.description = clean(about.map((by) => by.textContent).join(' ')) || (el.title && clean(el.title) !== name ? clean(el.title) : '');
    if (isDisabled(el)) { found.disableable = true; found.disabled = true; }
    const expanded = el.getAttribute('aria-expanded') ?? (tag(el) === 'summary' ? String(!!el.parentElement?.open) : tag(el) === 'select' && role === 'combobox' ? 'false' : null);
    if (expanded !== null) { found.expandable = true; found.expanded = expanded === 'true'; }
    if (el === focused) { found.focusable = true; found.focused = true; }
    found.haspopup = el.getAttribute('aria-haspopup') || (tag(el) === 'select' && role === 'combobox' ? 'menu' : '');
    if (is('aria-invalid')) found.invalid = 'true';
    if (role === 'heading') found.level = Number(el.getAttribute('aria-level')) || Number(tag(el)[1]) || 2;
    if (is('aria-modal') || isModal(el)) found.modal = true;
    if (tag(el) === 'textarea' || is('aria-multiline')) found.multiline = true;
    if (role === 'listbox' && el.multiple) found.multiselectable = true;
    if (is('aria-pressed')) found.pressed = true;
    if (el.readOnly && isText(el)) found.readonly = true;
    if (el.required || is('aria-required')) found.required = true;
    if (tag(el) === 'option' ? el.selected : is('aria-selected')) { if (role !== 'option') found.selectable = true; found.selected = true; }
    if (role === 'link' && el.href) found.url = el.href.startsWith?.('data:') ? cut(el.href, 255) : String(el.href);
    if (role === 'Iframe' && el.src) found.url = el.src;
    if (tag(el) === 'select') found.value = el.selectedOptions[0]?.label || '';
    else if (isText(el)) found.value = valueOf(el);
    else if (['slider', 'spinbutton', 'progressbar', 'meter'].includes(role)) {
      found.value = String(el.getAttribute('aria-valuenow') ?? el.value ?? '');
      const [min, max] = [el.getAttribute('aria-valuemin') ?? el.min, el.getAttribute('aria-valuemax') ?? el.max];
      if (max !== undefined && max !== '') found.valuemax = Number(max);
      if (min !== undefined && min !== '') found.valuemin = Number(min);
    } else if (el.isContentEditable && (role === 'textbox' || el.getAttribute('contenteditable') !== null)) found.value = clean(el.textContent);
    return Object.entries(found)
      .filter(([, value]) => value !== false && value !== '' && value !== undefined)
      .map(([key, value]) => (value === true ? key : `${key}="${value}"`));
  }

  // --- Instantané ---------------------------------------------------------------------

  const uids = new WeakMap();
  let known = new Map();
  let focused = null;

  function snapshot({ number, verbose }) {
    known = new Map();
    focused = deepActive();
    if (focused && tag(focused) === 'body') focused = null;
    let next = 0;
    const uid = (node) => {
      if (!uids.has(node)) uids.set(node, `${number}_${next++}`);
      known.set(uids.get(node), node);
      return uids.get(node);
    };

    /** Nœuds à montrer sous `node`. `quiet` : dans une commande déjà nommée. */
    const walk = (node, quiet) => {
      if (node.nodeType === 3) {
        const text = clean(node.data);
        if (!text || quiet || (node.parentElement && invisible(node.parentElement))) return [];
        return [{ node, name: text, children: [] }];
      }
      if (node.nodeType !== 1 || hidden(node)) return [];
      const role = roleOf(node);
      if (tag(node) === 'iframe' || tag(node) === 'frame') {
        let inner = null;
        try { inner = node.contentDocument; } catch {}
        return [{ node, role, name: nameOf(node, role), children: inner?.documentElement ? [root(inner)] : [] }];
      }
      const name = nameOf(node, role);
      const control = CONTROLS.has(role) || node.isContentEditable && node.getAttribute('contenteditable') !== null;
      const seen = !invisible(node);
      const alone = role === 'heading' && name && !node.querySelector('a[href],button,input,select,textarea,[tabindex]');
      const inside = isText(node) || role === 'image' ? [] : childrenOf(node).flatMap((child) => walk(child, quiet || (!verbose && ((control && tag(node) !== 'select') || !!alone))));
      const shown = seen && (verbose ? role !== 'none' : control || (!quiet && SHOWN.has(role) && (role !== 'image' || name)) || isFocusable(node));
      return shown ? [{ node, role, name: role === 'generic' && !isFocusable(node) ? '' : name, children: inside }] : inside;
    };
    const root = (doc) => ({ node: doc.documentElement, role: 'RootWebArea', name: clean(doc.title), url: doc.URL, children: doc.body ? walk(doc.body, false) : [] });

    const lines = [];
    const print = (item, depth) => {
      const parts = [`uid=${uid(item.node)}`];
      if (item.role) parts.push(item.role);
      if (item.name) parts.push(`"${item.name}"`);
      if (item.url) parts.push(`url="${item.url}"`);
      else if (item.role) parts.push(...attributes(item.node, item.role, item.name));
      lines.push('  '.repeat(depth) + parts.join(' '));
      const texts = !item.children.some((child) => child.role || child.children.length);
      const same = item.children.map((child) => child.name).join('').replace(/\s/g, '') === (item.name || '').replace(/\s/g, '');
      if (verbose || !item.name || !texts || !same) item.children.forEach((child) => print(child, depth + 1));
    };
    print(root(document), 0);
    return lines.join('\n') + '\n';
  }

  function element(uid) {
    if (!known.size) throw new Error('No snapshot found for this page. Use take_snapshot to capture one.');
    const node = known.get(uid);
    if (!node) throw new Error(`Element uid "${uid}" not found on this page.`);
    if (!node.isConnected) throw new Error(`Element with uid ${uid} no longer exists on the page.`);
    return node.nodeType === 3 ? node.parentElement : node;
  }

  // --- Souris et clavier simulés --------------------------------------------------------

  function center(el) {
    el.scrollIntoView({ block: 'center', inline: 'center', behavior: 'instant' });
    const box = el.getBoundingClientRect();
    return { clientX: box.left + box.width / 2, clientY: box.top + box.height / 2 };
  }

  function mouse(target, type, at, more = {}) {
    const options = { bubbles: !/enter$|leave$/.test(type), cancelable: true, composed: true, view: view(target), ...at, button: 0, ...more };
    const Event = type.startsWith('pointer') && view(target).PointerEvent ? view(target).PointerEvent : view(target).MouseEvent;
    return target.dispatchEvent(new Event(type, Event.name === 'PointerEvent' ? { pointerId: 1, pointerType: 'mouse', isPrimary: true, ...options } : options));
  }

  function hover(el) {
    const at = center(el);
    for (const type of ['pointerover', 'pointerenter', 'mouseover', 'mouseenter', 'pointermove', 'mousemove']) mouse(el, type, at);
    return at;
  }

  function click(uid, double) {
    const el = element(uid);
    if (tag(el) === 'option') {
      const select = el.closest('select');
      if (select && !select.multiple && !select.disabled && !el.disabled) return choose(select, el);
    }
    if (el.matches(':disabled')) throw new Error(`Failed to interact with the element with uid ${uid}. The element is disabled.`);
    const box = el.getBoundingClientRect();
    if (!box.width && !box.height) throw new Error(`Failed to interact with the element with uid ${uid}. The element has no size: it is not visible.`);
    const at = hover(el);
    // Un élément posé dans la cible (icône d'un bouton) reçoit le clic à sa place.
    const hit = el.getRootNode().elementFromPoint?.(at.clientX, at.clientY);
    const target = hit && el.contains(hit) ? hit : el;
    for (let detail = 1; detail <= (double ? 2 : 1); detail++) {
      mouse(target, 'pointerdown', at, { buttons: 1, detail });
      if (mouse(target, 'mousedown', at, { buttons: 1, detail })) focusFrom(target);
      mouse(target, 'pointerup', at, { detail });
      mouse(target, 'mouseup', at, { detail });
      mouse(target, 'click', at, { detail });
    }
    if (double) mouse(target, 'dblclick', at, { detail: 2 });
  }

  function focusFrom(target) {
    for (let el = target; el; el = el.parentElement) if (isFocusable(el) || el.isContentEditable) return el.focus();
    const active = deepActive(target.ownerDocument);
    if (active && tag(active) !== 'body') active.blur();
  }

  const changed = (el, inputType, data) => el.dispatchEvent(new (view(el).InputEvent)('input', { bubbles: true, composed: true, inputType, data }));

  /** Écrit la valeur sans passer par les accesseurs que React et d'autres posent. */
  function setValue(el, value) {
    const proto = { textarea: view(el).HTMLTextAreaElement, select: view(el).HTMLSelectElement }[tag(el)] || view(el).HTMLInputElement;
    Object.getOwnPropertyDescriptor(proto.prototype, 'value').set.call(el, value);
  }

  function choose(select, option) {
    select.focus();
    if (select.multiple) option.selected = true;
    else select.selectedIndex = option.index;
    select.dispatchEvent(new Event('input', { bubbles: true, composed: true }));
    select.dispatchEvent(new Event('change', { bubbles: true }));
  }

  function fill(uid, value) {
    const el = element(uid);
    const role = el.getAttribute('role');
    if ((tag(el) === 'input' && (el.type === 'checkbox' || el.type === 'radio')) || ['checkbox', 'radio', 'switch'].includes(role)) {
      if (value !== 'true' && value !== 'false') throw new Error(`Checkboxes, radio boxes and toggles require "true" or "false" value, but ${value} was used`);
      const checked = tag(el) === 'input' ? el.checked : el.getAttribute('aria-checked') === 'true';
      if (checked !== (value === 'true')) click(uid);
      return;
    }
    if (isDisabled(el) || el.readOnly) throw new Error(`Failed to interact with the element with uid ${uid}. The element is not editable.`);
    if (tag(el) === 'select') {
      const option = [...el.options].find((option) => clean(option.label || option.text) === clean(value)) || [...el.options].find((option) => option.value === value);
      if (!option) throw new Error(`Could not find option with text "${value}"`);
      return choose(el, option);
    }
    center(el);
    el.focus();
    if (el.isContentEditable) {
      const range = document.createRange();
      range.selectNodeContents(el);
      view(el).getSelection().removeAllRanges();
      view(el).getSelection().addRange(range);
      return insert(el, value);
    }
    if (!['input', 'textarea'].includes(tag(el)) || el.type === 'file') throw new Error(`Failed to interact with the element with uid ${uid}. Element is not a text field, a list or a checkbox.`);
    setValue(el, value);
    changed(el, 'insertText', value);
    el.dispatchEvent(new Event('change', { bubbles: true }));
  }

  /** Remplace la sélection du champ par ce texte, comme une frappe. */
  function insert(el, text) {
    const type = text === '\n' ? 'insertLineBreak' : 'insertText';
    const before = new (view(el).InputEvent)('beforeinput', { bubbles: true, cancelable: true, composed: true, inputType: type, data: text });
    if (!el.dispatchEvent(before)) return;
    if (el.isContentEditable) {
      if (!el.ownerDocument.execCommand?.('insertText', false, text)) { el.textContent += text; changed(el, type, text); }
      return;
    }
    if (!isText(el) || el.readOnly || el.disabled) return;
    replace(el, text, type);
  }

  function replace(el, text, type, from = el.selectionStart, to = el.selectionEnd) {
    // Certains types de champs (nombre, date, courriel) n'ont pas de sélection.
    if (from === null) { from = el.value.length; to = from; }
    if (el.maxLength >= 0) text = text.slice(0, Math.max(0, el.maxLength - (el.value.length - (to - from))));
    setValue(el, el.value.slice(0, from) + text + el.value.slice(to));
    try { el.setSelectionRange(from + text.length, from + text.length); } catch {}
    changed(el, type, text || null);
  }

  const KEYS = { Enter: 13, Tab: 9, Escape: 27, Backspace: 8, Delete: 46, ' ': 32, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Home: 36, End: 35, PageUp: 33, PageDown: 34, Shift: 16, Control: 17, Alt: 18, Meta: 91 };
  function keyEvent(el, type, key, held) {
    const code = /^[a-z]$/i.test(key) ? `Key${key.toUpperCase()}` : /^\d$/.test(key) ? `Digit${key}` : key === ' ' ? 'Space' : KEYS[key] && KEYS[key] < 20 && KEYS[key] > 15 ? `${key}Left` : key;
    const number = KEYS[key] || (/^F\d+$/.test(key) ? 111 + Number(key.slice(1)) : key.toUpperCase().charCodeAt(0));
    const event = new (view(el).KeyboardEvent)(type, {
      key, code, keyCode: number, which: number, bubbles: true, cancelable: true, composed: true,
      ctrlKey: held.includes('Control'), shiftKey: held.includes('Shift'), altKey: held.includes('Alt'), metaKey: held.includes('Meta'),
    });
    return el.dispatchEvent(event);
  }

  function pressKey(key, held = []) {
    key = key === 'Space' ? ' ' : key === '\r' || key === '\n' ? 'Enter' : key.replace(/^(Key|Digit)(.)$/, (_, kind, char) => char.toLowerCase());
    if (key.length === 1 && held.includes('Shift')) key = key.toUpperCase();
    const target = () => deepActive() || document.body;
    held.forEach((modifier, index) => keyEvent(target(), 'keydown', modifier, held.slice(0, index + 1)));
    const el = target();
    const go = keyEvent(el, 'keydown', key, held);
    const typed = (key.length === 1 || key === 'Enter') && !held.some((modifier) => modifier !== 'Shift');
    if (go && (!typed || keyEvent(el, 'keypress', key, held))) effect(el, key, held);
    keyEvent(target(), 'keyup', key, held);
    [...held].reverse().forEach((modifier, index) => keyEvent(target(), 'keyup', modifier, held.slice(0, held.length - index - 1)));
  }

  /** Ce que le navigateur ferait d'une vraie touche. */
  function effect(el, key, held) {
    const name = tag(el);
    const text = isText(el) || el.isContentEditable;
    if (held.includes('Control') || held.includes('Meta')) {
      if (key.toLowerCase() === 'a') text && el.select ? el.select() : view(el).getSelection().selectAllChildren(el.isContentEditable ? el : document.body);
      return;
    }
    if (held.includes('Alt')) return;
    if (key === 'Tab') return moveFocus(el, held.includes('Shift') ? -1 : 1);
    if (key === 'Escape') { const open = [...document.querySelectorAll('dialog')].filter(isModal).pop(); if (open?.dispatchEvent(new Event('cancel', { cancelable: true }))) open.close(); return; }
    const pressable = name === 'button' || name === 'summary' || (name === 'input' && ['button', 'submit', 'reset', 'image', 'checkbox', 'radio', 'file'].includes(el.type));
    if (key === ' ' && pressable) return el.click();
    if (key === 'Enter') {
      if ((pressable && !['checkbox', 'radio'].includes(el.type)) || (name === 'a' && el.href)) return el.click();
      if (name === 'textarea' || el.isContentEditable) return insert(el, '\n');
      if (name === 'input' && el.form) return submit(el);
      return;
    }
    if (key.length === 1 && text) return insert(el, key);
    if (name === 'select' && /^(ArrowUp|ArrowDown|Home|End)$/.test(key)) {
      const options = [...el.options].filter((option) => !option.disabled);
      const now = options.indexOf(el.selectedOptions[0]);
      const next = key === 'Home' ? 0 : key === 'End' ? options.length - 1 : now + (key === 'ArrowDown' ? 1 : -1);
      if (options[next] && next !== now) choose(el, options[next]);
      return;
    }
    if (name === 'input' && ['number', 'range'].includes(el.type) && /^Arrow/.test(key)) {
      if (el.type === 'number' && !/Up|Down/.test(key)) return;
      /Up|Right/.test(key) ? el.stepUp() : el.stepDown();
      changed(el, 'insertReplacementText', null);
      el.dispatchEvent(new Event('change', { bubbles: true }));
      return;
    }
    if (isText(el)) return caret(el, key, held.includes('Shift'));
    if (el.isContentEditable) { if (key === 'Backspace' || key === 'Delete') document.execCommand?.(key === 'Delete' ? 'forwardDelete' : 'delete'); return; }
    const page = innerHeight * 0.875;
    const by = { ArrowDown: 40, ArrowUp: -40, PageDown: page, ' ': held.includes('Shift') ? -page : page, PageUp: -page, Home: -1e9, End: 1e9 }[key];
    if (by) (document.scrollingElement || document.documentElement).scrollBy({ top: by, behavior: 'instant' });
  }

  function caret(el, key, keep) {
    const [from, to, size] = [el.selectionStart, el.selectionEnd, el.value.length];
    if (key === 'Backspace' || key === 'Delete') {
      const [start, end] = from === null ? [size, size] : [from, to];
      if (start !== end) replace(el, '', 'deleteContentBackward', start, end);
      else if (key === 'Backspace' && start > 0) replace(el, '', 'deleteContentBackward', start - 1, start);
      else if (key === 'Delete' && start < size) replace(el, '', 'deleteContentForward', start, start + 1);
      return;
    }
    const at = { ArrowLeft: from === to || keep ? to - 1 : from, ArrowRight: from === to || keep ? to + 1 : to, Home: 0, ArrowUp: 0, End: size, ArrowDown: size }[key];
    if (at === undefined || from === null) return;
    const next = Math.min(size, Math.max(0, at));
    el.setSelectionRange(keep ? Math.min(from, next) : next, keep ? Math.max(from, next) : next);
  }

  /** Touche Entrée dans un champ : le bouton d'envoi du formulaire est cliqué. */
  function submit(el) {
    el.dispatchEvent(new Event('change', { bubbles: true }));
    const button = [...el.form.elements].find((other) => other.type === 'submit' || other.type === 'image');
    if (button) { if (!button.disabled) button.click(); } else el.form.requestSubmit();
  }

  function moveFocus(from, step) {
    const list = [...document.querySelectorAll('a[href],button,input,select,textarea,summary,iframe,[tabindex],[contenteditable]')]
      .filter((el) => el.tabIndex >= 0 && !el.matches(':disabled') && el.getClientRects().length && !invisible(el));
    const order = [...list.filter((el) => el.tabIndex > 0).sort((a, b) => a.tabIndex - b.tabIndex), ...list.filter((el) => el.tabIndex === 0)];
    const at = order.indexOf(from);
    const next = order[at < 0 ? (step > 0 ? 0 : order.length - 1) : (at + step + order.length) % order.length];
    next?.focus();
    if (next && tag(next) === 'input' && isText(next)) next.select();
  }

  // --- Lecture de la page ------------------------------------------------------------------

  function documents(doc = document) {
    const inner = [...doc.querySelectorAll('iframe,frame')].flatMap((frame) => { try { return frame.contentDocument ? documents(frame.contentDocument) : []; } catch { return []; } });
    return [doc, ...inner];
  }

  /** Un de ces textes est-il dans la page (texte du DOM ou nom accessible) ? */
  function hasText({ text, visible }) {
    const seen = (el) => el.getClientRects().length > 0 && !invisible(el);
    const inTree = (node) => {
      for (const el of node.children || []) {
        if (['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE'].includes(el.tagName)) continue;
        const names = [el.getAttribute('aria-label'), el.getAttribute('alt'), el.getAttribute('title'), el.placeholder, el.tagName === 'INPUT' && ['submit', 'button', 'reset'].includes(el.type) ? el.value : null].filter(Boolean).map(clean);
        const own = text.some((wanted) => el.textContent.includes(wanted) && ![...el.children].some((child) => child.textContent.includes(wanted)) || names.includes(wanted));
        if (own && (!visible || seen(el))) return true;
        if (inTree(el) || (el.shadowRoot && inTree(el.shadowRoot))) return true;
      }
      return false;
    };
    return documents().some((doc) => doc.body && inTree({ children: [doc.body] }));
  }

  function pageText({ uid }) {
    if (uid) return element(uid).innerText ?? '';
    return documents().map((doc) => doc.body?.innerText || '').filter(Boolean).join('\n\n');
  }

  // --- Scripts de l'assistant -----------------------------------------------------------------

  /** Répond aux dialogues ouverts pendant un script, au lieu de l'utilisateur. */
  function answerDialogs(action) {
    const original = { alert: window.alert, confirm: window.confirm, prompt: window.prompt };
    window.alert = () => {};
    window.confirm = () => action !== 'dismiss';
    window.prompt = (_, initial = '') => (action === 'dismiss' ? null : action === 'accept' ? String(initial) : action);
    return () => Object.assign(window, original);
  }

  /** `make` rend la fonction de l'assistant ; `args` : uid des éléments à lui passer. */
  function run(make, args, action) {
    return start(async () => {
      const restore = answerDialogs(action);
      try {
        return `${JSON.stringify(await make()(...args.map(element)))}`;
      } catch (error) {
        throw new Error(error instanceof Error || typeof error?.message === 'string' ? `${error.name || 'Error'}: ${error.message}` : describe(error));
      } finally {
        restore();
      }
    });
  }

  /** Identifie ce document : un autre jeton dit que la page a changé. */
  const token = Math.random().toString(36).slice(2);
  const jobs = new Map();
  function start(work) {
    const id = jobs.size + 1;
    const job = { done: false };
    jobs.set(id, job);
    // Après la réponse : un dialogue ouvert par la page ne la retient pas.
    setTimeout(async () => {
      try { job.result = { ok: (await work()) ?? null }; } catch (error) { job.result = { error: String(error?.message ?? error) }; }
      job.done = true;
    }, 0);
    return JSON.stringify({ job: id, token });
  }

  // --- Appels ---------------------------------------------------------------------------------

  /** Répondent tout de suite. */
  const direct = {
    state: () => ({ token, url: document.URL, title: document.title, ready: document.readyState, leaving, quiet: Date.now() - lastChange, console: messages.at(-1)?.id || 0 }),
    snapshot,
    hasText,
    pageText,
    messages: () => ({ late, messages }),
    requests: () => ({ late, requests: requests.map(({ id, method, url, type, status }) => ({ id, method, url: url.length > 255 ? cut(url, 255) : url, type, status })) }),
    /** Amène l'élément à l'écran et donne sa place, pour le découper dans une capture. */
    box: ({ uid }) => { const el = element(uid); center(el); const { left, top, width, height } = el.getBoundingClientRect(); return { left, top, width, height, view: innerWidth }; },
    size: () => { const page = document.scrollingElement || document.documentElement; return { height: page.scrollHeight, top: page.scrollTop, view: innerHeight, width: innerWidth }; },
    scroll: ({ top }) => { const page = document.scrollingElement || document.documentElement; page.scrollTo({ top, behavior: 'instant' }); return page.scrollTop; },
    /** Cache ce qui reste en place au défilement, pour ne pas le répéter dans une capture entière. */
    pin: ({ hide }) => {
      if (!hide) { pinned.splice(0).forEach(([el, value]) => { el.style.visibility = value; }); return null; }
      for (const el of document.body.querySelectorAll('*')) if (/fixed|sticky/.test(getComputedStyle(el).position)) { pinned.push([el, el.style.visibility]); el.style.visibility = 'hidden'; }
      return null;
    },
  };
  const pinned = [];
  /** Gestes : lancés après la réponse, relus par `poll`. */
  const gestures = {
    click: ({ uid, double }) => click(uid, double),
    hover: ({ uid }) => { hover(element(uid)); },
    fill: ({ elements }) => elements.forEach(({ uid, value }) => fill(uid, String(value))),
    press: ({ key, held }) => pressKey(key, held),
    type: ({ text, submit }) => { for (const char of text) pressKey(char); if (submit) pressKey(submit); },
    script: async ({ source }) => `${JSON.stringify(await (0, eval)(source))}`,
  };

  const api = {
    run,
    poll(id, from) {
      if (from !== token) return JSON.stringify({ gone: true });
      const job = jobs.get(id);
      return JSON.stringify(job.done ? job.result : { job: id, token });
    },
    call(name, args) {
      if (gestures[name]) return start(() => gestures[name](args));
      try { return JSON.stringify({ ok: direct[name](args) ?? null }); } catch (error) { return JSON.stringify({ error: String(error?.message ?? error) }); }
    },
  };
  Object.defineProperty(window, '__tfMcp', { value: Object.freeze(api) });
})();

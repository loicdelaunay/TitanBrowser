// Mode lecture de TitanFox sur ordinateur : l'article de la page (Readability,
// comme Firefox) affiché par-dessus elle, sans la recharger ni la modifier.
//
// Fourni par `shared/pages/src/reader.rs`, à la suite de Readability et dans la
// même fonction. La vue est un `<dialog>` modal (au-dessus de tout, la page
// devient inerte) dont le contenu vit dans un Shadow DOM : les styles du site
// n'y entrent pas. Aucune écriture de HTML : les pages dont la politique de
// sécurité interdit styles en ligne et `innerHTML` (Trusted Types) marchent.
const tfReader = (() => {
  const SVG = 'http://www.w3.org/2000/svg';
  const MATH = 'http://www.w3.org/1998/Math/MathML';

  // --- Contenu assaini ------------------------------------------------------
  // Liste blanche : ce qui n'y est pas est déplié (son contenu reste) ou, pour
  // `DROPPED`, retiré avec son contenu. Le nouvel arbre est construit élément
  // par élément ; aucun gestionnaire d'événement ne peut donc y passer.
  const TAGS = new Set(('a abbr address article aside b bdi bdo blockquote br caption cite code col colgroup data dd del ' +
    'details dfn div dl dt em figcaption figure footer h1 h2 h3 h4 h5 h6 header hr i img ins kbd li main mark ol p picture pre q ' +
    'rp rt ruby s samp section small source span strike strong sub summary sup table tbody td tfoot th thead time tr track tt u ul ' +
    'var video audio wbr').split(' '));
  const MATH_TAGS = new Set(('math mfrac mi mmultiscripts mn mo mover mpadded mphantom mprescripts mroot mrow ms mspace msqrt ' +
    'mstyle msub msubsup msup mtable mtd mtext mtr munder munderover semantics').split(' '));
  const DROPPED = new Set(('script style noscript template object embed applet frame frameset link meta base title head button input ' +
    'select textarea svg canvas annotation annotation-xml dialog portal').split(' '));
  const ATTRIBUTES = {
    '*': ['lang', 'dir', 'title', 'id'],
    a: ['hreflang'],
    img: ['alt', 'width', 'height', 'srcset', 'sizes', 'referrerpolicy'],
    source: ['srcset', 'sizes', 'media', 'type', 'width', 'height'],
    video: ['width', 'height', 'loop'],
    audio: ['loop'],
    track: ['kind', 'srclang', 'label', 'default'],
    ol: ['start', 'reversed', 'type'],
    li: ['value'],
    td: ['colspan', 'rowspan', 'headers'],
    th: ['colspan', 'rowspan', 'headers', 'scope'],
    col: ['span'],
    colgroup: ['span'],
    time: ['datetime'],
    data: ['value'],
    details: ['open'],
  };
  const MATH_ATTRIBUTES = ['display', 'mathvariant', 'stretchy', 'fence', 'separator', 'accent', 'accentunder', 'columnalign',
    'rowspan', 'columnspan', 'width', 'height', 'depth', 'lspace', 'rspace', 'linethickness', 'displaystyle', 'scriptlevel'];
  // Lecteurs vidéo connus : les seuls cadres gardés.
  const PLAYERS = /^(?:(?:www\.)?youtube(?:-nocookie)?\.com|player\.vimeo\.com|(?:www\.|geo\.)?dailymotion\.com|player\.twitch\.tv|embed\.arte\.tv|embed\.france\.tv|player\.ina\.fr)$/;
  const PLAYER_PATHS = /^\/(?:embed\/|video\/|player|e\/|$)/;

  const parseUrl = (value) => { try { return new URL(String(value).trim(), document.baseURI); } catch (_) { return null; } };

  /** Adresse d'un média, ou null si elle n'est pas affichable sans risque. */
  function mediaUrl(value) {
    const url = value ? parseUrl(value) : null;
    if (!url) return null;
    if (url.protocol === 'http:' || url.protocol === 'https:' || url.protocol === 'blob:') return url.href;
    if (url.protocol === 'data:') return /^data:(?:image|audio|video)\//i.test(url.href) ? url.href : null;
    return url.protocol === 'file:' && location.protocol === 'file:' ? url.href : null;
  }

  /** Adresse d'un lien (`#…` pour un renvoi dans l'article), ou null. */
  function linkUrl(value) {
    const url = value == null ? null : parseUrl(value);
    if (!url) return null;
    if (url.hash && url.href.split('#')[0] === location.href.split('#')[0]) return url.hash;
    const known = ['http:', 'https:', 'mailto:', 'tel:'].includes(url.protocol) || (url.protocol === 'file:' && location.protocol === 'file:');
    return known ? url.href : null;
  }

  function player(source) {
    const url = parseUrl(source.getAttribute('src') || source.getAttribute('data-src') || '');
    if (!url || url.protocol !== 'https:' || !PLAYERS.test(url.hostname) || !PLAYER_PATHS.test(url.pathname)) return null;
    const frame = document.createElement('iframe');
    frame.setAttribute('sandbox', 'allow-scripts allow-same-origin allow-presentation allow-popups allow-popups-to-escape-sandbox');
    frame.setAttribute('allow', 'fullscreen; picture-in-picture; encrypted-media');
    frame.setAttribute('referrerpolicy', 'strict-origin-when-cross-origin');
    frame.setAttribute('loading', 'lazy');
    frame.title = source.getAttribute('title') || 'Vidéo';
    frame.src = url.href;
    return frame;
  }

  function sanitizeInto(target, source, depth) {
    for (const node of source.childNodes) {
      if (node.nodeType === 3) {
        target.append(document.createTextNode(node.nodeValue));
        continue;
      }
      if (node.nodeType !== 1 || depth > 400) continue;
      const name = node.localName;
      const math = node.namespaceURI === MATH && MATH_TAGS.has(name);
      if (name === 'iframe') {
        const frame = player(node);
        if (frame) target.append(frame);
        continue;
      }
      if (DROPPED.has(name) || (node.namespaceURI === SVG)) continue;
      // Formule accompagnée de son image de secours : une seule des deux.
      if (name === 'img' && /fallback-image/.test(node.getAttribute('class') || '') && node.parentNode.querySelector('math')) continue;
      if (!math && !TAGS.has(name)) {
        sanitizeInto(target, node, depth + 1);
        continue;
      }
      const copy = math ? document.createElementNS(MATH, name) : document.createElement(name);
      for (const attribute of math ? MATH_ATTRIBUTES : [...ATTRIBUTES['*'], ...(Object.hasOwn(ATTRIBUTES, name) ? ATTRIBUTES[name] : [])]) {
        const value = node.getAttribute(attribute);
        if (value != null) copy.setAttribute(attribute, value);
      }
      if (name === 'a') {
        const href = linkUrl(node.getAttribute('href'));
        if (href) copy.setAttribute('href', href);
        copy.setAttribute('rel', 'noreferrer noopener');
        // Ancre à l'ancienne (`<a name>`), cible de renvois.
        if (!copy.id && node.getAttribute('name')) copy.id = node.getAttribute('name');
      } else if (name === 'img' || name === 'video' || name === 'audio' || name === 'source' || name === 'track') {
        const src = mediaUrl(node.getAttribute('src'));
        if (src) copy.setAttribute('src', src);
        else if (name === 'img' && !copy.getAttribute('srcset') && target.localName !== 'picture') continue;
        if (name === 'img') copy.setAttribute('decoding', 'async');
        if (name === 'video' || name === 'audio') {
          copy.setAttribute('controls', '');
          copy.setAttribute('preload', 'metadata');
          const poster = mediaUrl(node.getAttribute('poster'));
          if (poster) copy.setAttribute('poster', poster);
        }
      }
      sanitizeInto(copy, node, depth + 1);
      target.append(copy);
    }
  }

  // --- Styles ---------------------------------------------------------------
  // Mêmes couleurs que la vue d'Android (`android/app/src/main/assets/reader`).
  const LIGHT = '--bg:#ffffff;--fg:#1f1f1f;--soft:#5f6368;--accent:#1a73e8;--panel:#f1f3f4;--line:#dadce0;--mark:#fff3bf;color-scheme:light;';
  const SEPIA = '--bg:#f4ecd8;--fg:#3b2f1e;--soft:#6f5f45;--accent:#8a4b08;--panel:#eadfc4;--line:#d6c7a5;--mark:#f3d58a;color-scheme:light;';
  const DARK = '--bg:#1d1b20;--fg:#e6e0e9;--soft:#cac4d0;--accent:#a8c7fa;--panel:#2b2930;--line:#49454f;--mark:#4a3f16;color-scheme:dark;';
  const CSS = `
    :host { all: initial; display: block; }
    * { box-sizing: border-box; }
    .view { ${LIGHT} min-height: 100%; background: var(--bg); color: var(--fg); overflow-wrap: break-word;
      font: var(--size) / var(--leading) system-ui, -apple-system, "Segoe UI", Roboto, "Noto Sans", sans-serif; }
    .view[data-serif="true"] main { font-family: Georgia, "Iowan Old Style", "Noto Serif", "Times New Roman", serif; }
    .view[data-theme="sepia"] { ${SEPIA} }
    .view[data-theme="dark"] { ${DARK} }
    @media (prefers-color-scheme: dark) { .view[data-theme="auto"] { ${DARK} } }

    .bar { position: sticky; top: 0; z-index: 2; display: flex; align-items: center; gap: 4px; height: 52px; padding: 0 12px;
      background: var(--bg); border-bottom: 1px solid var(--line); font: 14px/1.4 system-ui, -apple-system, "Segoe UI", sans-serif; }
    .bar .site { flex: 1; min-width: 0; padding: 0 8px; color: var(--soft); white-space: nowrap; overflow: hidden; text-overflow: ellipsis; }
    button { appearance: none; border: 0; margin: 0; background: transparent; color: inherit; font: inherit; cursor: pointer; }
    button:focus-visible, a:focus-visible, summary:focus-visible { outline: 2px solid var(--accent); outline-offset: 2px; }
    .tool { display: grid; place-items: center; width: 40px; height: 40px; padding: 0; border-radius: 20px; color: var(--soft); }
    .tool:hover, .tool[aria-expanded="true"], .tool[aria-pressed="true"] { background: var(--panel); color: var(--fg); }
    .tool svg { width: 22px; height: 22px; fill: currentColor; }

    .panel { position: fixed; z-index: 3; top: 60px; right: 20px; width: 320px; max-width: calc(100vw - 32px); max-height: calc(100vh - 76px);
      overflow-y: auto; padding: 16px; border: 1px solid var(--line); border-radius: 16px; background: var(--panel); color: var(--fg);
      box-shadow: 0 8px 28px rgb(0 0 0 / .28); font: 14px/1.4 system-ui, -apple-system, "Segoe UI", sans-serif; }
    .panel[hidden] { display: none; }
    .row { display: flex; align-items: center; gap: 8px; min-height: 40px; }
    .row > span:first-child { flex: 1; }
    .row output { min-width: 52px; text-align: center; font-variant-numeric: tabular-nums; }
    .choices { display: grid; grid-auto-flow: column; grid-auto-columns: 1fr; gap: 6px; margin: 4px 0 12px; }
    .choices button, .step { height: 36px; border: 1px solid var(--line); border-radius: 10px; background: var(--bg); color: var(--fg); }
    .choices button[aria-checked="true"] { border-color: var(--accent); box-shadow: inset 0 0 0 1px var(--accent); }
    .choices [data-value="light"] { background: #ffffff; color: #1f1f1f; }
    .choices [data-value="sepia"] { background: #f4ecd8; color: #3b2f1e; }
    .choices [data-value="dark"] { background: #1d1b20; color: #e6e0e9; }
    .choices [data-value="true"] { font-family: Georgia, "Noto Serif", serif; }
    .step { width: 40px; font-size: 18px; }
    .step:disabled { opacity: .4; cursor: default; }
    .always { display: flex; align-items: center; gap: 10px; margin-top: 8px; padding-top: 12px; border-top: 1px solid var(--line); cursor: pointer; }
    .always input { flex: none; width: 18px; height: 18px; margin: 0; accent-color: var(--accent); }

    main { max-width: calc(var(--width) * 1em); margin: 0 auto; padding: 40px 24px 120px; }
    h1 { font-size: 1.7em; line-height: 1.25; margin: 0 0 .4em; }
    h2, h3, h4, h5, h6 { line-height: 1.3; margin: 1.6em 0 .5em; }
    h2 { font-size: 1.35em; } h3 { font-size: 1.15em; } h4, h5, h6 { font-size: 1em; }
    .meta { color: var(--soft); font-size: .85em; margin: 0 0 .3em; }
    .meta + article { margin-top: 1.8em; }
    p { margin: 0 0 1.1em; }
    a[href] { color: var(--accent); text-underline-offset: .15em; }
    img, video, picture { max-width: 100%; height: auto; border-radius: 8px; }
    iframe { display: block; width: 100%; aspect-ratio: 16 / 9; border: 0; border-radius: 8px; margin: 1.2em 0; }
    figure { margin: 1.6em 0; } figure img { display: block; margin: 0 auto; }
    figcaption, caption { color: var(--soft); font-size: .85em; line-height: 1.45; margin-top: .5em; }
    pre { padding: 14px 16px; border-radius: 8px; background: var(--panel); white-space: pre-wrap; }
    pre, code, kbd, samp, tt { font-family: ui-monospace, "Cascadia Mono", Consolas, Menlo, monospace; font-size: .88em; overflow-wrap: anywhere; }
    pre code { font-size: 1em; }
    blockquote { margin: 1.4em 0; padding-left: 1.1em; border-left: 3px solid var(--line); color: var(--soft); }
    ul, ol { padding-left: 1.6em; margin: 0 0 1.1em; } li { margin: .3em 0; }
    hr { border: 0; border-top: 1px solid var(--line); margin: 2em 0; }
    table { display: block; max-width: 100%; overflow-x: auto; border-collapse: collapse; margin: 1.4em 0; font-size: .92em; }
    th, td { border: 1px solid var(--line); padding: 6px 10px; text-align: start; vertical-align: top; }
    .spoken { background: var(--mark); box-shadow: 0 0 0 6px var(--mark); border-radius: 2px; }

    @media print {
      .view, .view[data-theme] { ${LIGHT} background: none; }
      .bar, .panel, iframe { display: none; }
      main { max-width: none; padding: 0; }
      a[href] { color: inherit; }
      h1, h2, h3, h4 { break-after: avoid; } img, figure, pre, tr { break-inside: avoid; }
      .spoken { background: none; box-shadow: none; }
    }`;
  // Page d'origine : ni son défilement ni ses filtres (mode sombre « Filtre »)
  // ne touchent la vue, et l'impression ne sort que l'article.
  const PAGE_CSS = `
    @media screen {
      html:root:root:root { overflow: hidden !important; filter: none !important; }
    }
    @media print {
      html:root:root:root { overflow: visible !important; height: auto !important; filter: none !important; background: none !important; }
      html:root:root:root > :not([data-titanfox-reader]) { display: none !important; }
      [data-titanfox-reader] { --tf-reader-position: static; --tf-reader-height: auto; --tf-reader-overflow: visible; }
    }`;

  /** Feuille de style posée sans balise `<style>`, que les sites peuvent interdire. */
  function addSheet(root, css) {
    try {
      const sheet = new CSSStyleSheet();
      sheet.replaceSync(css);
      root.adoptedStyleSheets = [...root.adoptedStyleSheets, sheet];
      return () => { root.adoptedStyleSheets = [...root.adoptedStyleSheets].filter((s) => s !== sheet); };
    } catch (_) {
      // Moteur sans feuilles « construites » (Safari avant 16.4).
      const style = document.createElement('style');
      style.textContent = css;
      (root === document ? document.head || document.documentElement : root).append(style);
      return () => style.remove();
    }
  }

  // --- Construction ---------------------------------------------------------
  const ICONS = {
    close: 'M480-424 284-228q-11 11-28 11t-28-11q-11-11-11-28t11-28l196-196-196-196q-11-11-11-28t11-28q11-11 28-11t28 11l196 196 196-196q11-11 28-11t28 11q11 11 11 28t-11 28L536-480l196 196q11 11 11 28t-11 28q-11 11-28 11t-28-11L480-424Z',
    print: 'M320-120q-33 0-56.5-23.5T240-200v-80h-80q-33 0-56.5-23.5T80-360v-160q0-51 35-85.5t85-34.5h560q51 0 85.5 34.5T880-520v160q0 33-23.5 56.5T800-280h-80v80q0 33-23.5 56.5T640-120H320ZM160-360h80q0-33 23.5-56.5T320-440h320q33 0 56.5 23.5T720-360h80v-160q0-17-11.5-28.5T760-560H200q-17 0-28.5 11.5T160-520v160Zm480-280v-120H320v120h-80v-120q0-33 23.5-56.5T320-840h320q33 0 56.5 23.5T720-760v120h-80Zm80 180q17 0 28.5-11.5T760-500q0-17-11.5-28.5T720-540q-17 0-28.5 11.5T680-500q0 17 11.5 28.5T720-460Zm-80 260v-160H320v160h320ZM160-560h640-640Z',
    speak: 'M760-481q0-83-44-151.5T598-735q-15-7-22-21.5t-2-29.5q6-16 21.5-23t31.5 0q97 43 155 131.5T840-481q0 108-58 196.5T627-153q-16 7-31.5 0T574-176q-5-15 2-29.5t22-21.5q74-34 118-102.5T760-481ZM280-360H160q-17 0-28.5-11.5T120-400v-160q0-17 11.5-28.5T160-600h120l132-132q19-19 43.5-8.5T480-703v446q0 27-24.5 37.5T412-228L280-360Zm380-120q0 42-19 79.5T591-339q-10 6-20.5.5T560-356v-250q0-12 10.5-17.5t20.5.5q31 25 50 63t19 80ZM400-606l-86 86H200v80h114l86 86v-252ZM300-480Z',
    pause: 'M600-200q-33 0-56.5-23.5T520-280v-400q0-33 23.5-56.5T600-760h80q33 0 56.5 23.5T760-680v400q0 33-23.5 56.5T680-200h-80Zm-320 0q-33 0-56.5-23.5T200-280v-400q0-33 23.5-56.5T280-760h80q33 0 56.5 23.5T440-680v400q0 33-23.5 56.5T360-200h-80Zm320-80h80v-400h-80v400Zm-320 0h80v-400h-80v400Zm0-400v400-400Zm320 0v400-400Z',
    text: 'm247-364-32 89q-4 11-13 17t-20 6q-19 0-29.5-15.5T149-300l138-368q4-11 13.5-17.5T321-692h28q11 0 21 6.5t14 17.5l138 369q7 17-4 32t-29 15q-11 0-20-6.5T456-276l-31-88H247Zm23-64h131l-64-182h-4l-63 182Zm395 186q-51 0-81-27.5T554-342q0-44 34.5-72.5T677-443q23 0 45 4t38 11v-12q0-29-20.5-47T685-505q-15 0-29.5 4.5T629-487q-13 10-24.5 7T586-491q-7-8-7-19t11-19q20-16 45-23.5t51-7.5q69 0 103 32.5t34 97.5v147q0 13-9.5 22t-22.5 9q-13 0-22-9.5t-9-22.5v-5h-4q-14 23-38 35t-53 12Zm12-54q35 0 59.5-24t24.5-56q-14-8-33.5-12.5T689-393q-32 0-50 14t-18 37q0 20 16 33t40 13Z',
  };

  function make(tag, attributes, ...children) {
    const element = document.createElement(tag);
    for (const [name, value] of Object.entries(attributes || {})) {
      if (typeof value === 'function') element.addEventListener(name, value);
      else if (value != null) element.setAttribute(name, value);
    }
    element.append(...children.filter((child) => child != null));
    return element;
  }

  function drawing(name) {
    const svg = document.createElementNS(SVG, 'svg');
    svg.setAttribute('viewBox', '0 -960 960 960');
    svg.setAttribute('aria-hidden', 'true');
    const path = document.createElementNS(SVG, 'path');
    path.setAttribute('d', ICONS[name]);
    svg.append(path);
    return svg;
  }

  const tool = (icon, label, click, extra) => make('button', { type: 'button', class: 'tool', title: label, 'aria-label': label, click, ...extra }, drawing(icon));

  // Styles en ligne prioritaires sur tous ceux du site (et du mode sombre).
  // Les valeurs `var(…)` ne changent qu'à l'impression (voir `PAGE_CSS`).
  const FRAME_STYLE = {
    display: 'block', position: 'var(--tf-reader-position, fixed)', inset: '0', width: '100%', height: 'var(--tf-reader-height, 100%)',
    overflow: 'var(--tf-reader-overflow, hidden auto)', 'max-width': 'none', 'max-height': 'none', margin: '0', padding: '0', border: '0',
    'border-radius': '0', outline: 'none', background: 'none', opacity: '1', visibility: 'visible', filter: 'none', transform: 'none',
    'clip-path': 'none', 'box-shadow': 'none', animation: 'none', transition: 'none', 'pointer-events': 'auto', 'user-select': 'auto',
    'overscroll-behavior': 'contain', 'scroll-behavior': 'auto', 'z-index': '2147483647',
  };
  const force = (element, style) => { for (const name in style) element.style.setProperty(name, style[name], 'important'); };

  // Caractères lus par minute (étude IReST, comme Firefox) ; 1000 ailleurs.
  const SPEED = { ar: 612, de: 920, en: 987, es: 1025, fi: 1078, fr: 998, he: 833, it: 950, ja: 357, ko: 400, nl: 978, pl: 916, pt: 913, ru: 986, sl: 885, sv: 917, tr: 1054, zh: 255 };
  const minutes = (length, lang) => Math.max(1, Math.round(length / (SPEED[(lang || '').slice(0, 2).toLowerCase()] || 1000)));

  function date(value) {
    const time = value ? new Date(value) : null;
    return time && !isNaN(time) ? time.toLocaleDateString('fr-FR', { day: 'numeric', month: 'long', year: 'numeric' }) : null;
  }

  // --- Vue ouverte ----------------------------------------------------------
  let open = null;
  const here = () => location.href.split('#')[0];

  function post(message) {
    if (!open) return;
    try { window.ipc.postMessage('__tf_reader:' + open.token + ':' + JSON.stringify(message)); } catch (_) {}
  }

  const LIMITS = { font_size: [12, 32, 1], width: [28, 72, 4], line_height: [120, 240, 15] };

  function applyLook(look) {
    if (!open) return;
    open.look = { ...open.look, ...look };
    const { view, controls } = open;
    const l = open.look;
    view.dataset.theme = l.theme;
    view.dataset.serif = String(l.serif);
    view.style.setProperty('--size', l.font_size + 'px');
    view.style.setProperty('--width', String(l.width));
    view.style.setProperty('--leading', String(l.line_height / 100));
    for (const refresh of controls) refresh(l);
  }

  function change(look) {
    applyLook(look);
    post({ look: open.look });
  }

  function choices(label, key, options) {
    const buttons = options.map(([value, text]) =>
      make('button', { type: 'button', role: 'radio', 'data-value': String(value), click: () => change({ [key]: value }) }, text));
    open.controls.push((look) => buttons.forEach((button, i) => button.setAttribute('aria-checked', String(options[i][0] === look[key]))));
    return make('div', { class: 'choices', role: 'radiogroup', 'aria-label': label }, ...buttons);
  }

  function stepper(label, key, show) {
    const [min, max, step] = LIMITS[key];
    const move = (delta) => change({ [key]: Math.min(max, Math.max(min, open.look[key] + delta)) });
    const less = make('button', { type: 'button', class: 'step', 'aria-label': label + ' : diminuer', click: () => move(-step) }, '−');
    const more = make('button', { type: 'button', class: 'step', 'aria-label': label + ' : augmenter', click: () => move(step) }, '+');
    const value = make('output', {});
    open.controls.push((look) => {
      value.textContent = show(look[key]);
      less.disabled = look[key] <= min;
      more.disabled = look[key] >= max;
    });
    return make('div', { class: 'row' }, make('span', {}, label), less, value, more);
  }

  function setAlways(value, tell) {
    open.always.checked = value;
    // Pas une saisie en cours : l'onglet peut encore être mis en veille.
    open.always.defaultChecked = value;
    if (tell) post({ always: value });
  }

  function togglePanel(show) {
    const { panel, panelButton } = open;
    panel.hidden = show === undefined ? !panel.hidden : !show;
    panelButton.setAttribute('aria-expanded', String(!panel.hidden));
  }

  // --- Lecture à voix haute --------------------------------------------------
  const canSpeak = () => 'speechSynthesis' in window && typeof SpeechSynthesisUtterance === 'function';

  /** Morceaux courts : les voix de Chromium s'arrêtent sur les longs textes. */
  function pieces(text) {
    const out = [];
    for (const sentence of text.replace(/\s+/g, ' ').trim().match(/[^.!?…。！？]+[.!?…。！？]*["»”’)\]]*\s*/g) || []) {
      const words = sentence.length > 240 ? sentence.match(/.{1,240}(?:\s|$)|.{1,240}/g) : [sentence];
      for (const part of words) {
        if (out.length && out[out.length - 1].length + part.length <= 240) out[out.length - 1] += part;
        else out.push(part);
      }
    }
    return out.map((part) => part.trim()).filter(Boolean);
  }

  function speechButton(speaking) {
    const { speakButton } = open;
    if (!speakButton) return;
    const label = speaking ? 'Mettre la lecture en pause' : 'Lire à voix haute';
    speakButton.replaceChildren(drawing(speaking ? 'pause' : 'speak'));
    speakButton.title = label;
    speakButton.setAttribute('aria-label', label);
    speakButton.setAttribute('aria-pressed', String(speaking));
  }

  /** Arrête la voix ; la lecture reprendra au même paragraphe. */
  function silence() {
    if (!open || !open.speech.run) return;
    open.speech.run = 0;
    open.shadow.querySelectorAll('.spoken').forEach((block) => block.classList.remove('spoken'));
    try { speechSynthesis.cancel(); } catch (_) {}
    speechButton(false);
  }

  function speak() {
    const { speech, main, lang } = open;
    if (speech.run) return silence();
    const blocks = [...main.querySelectorAll('h1, h2, h3, h4, h5, h6, p, li, blockquote, figcaption, pre, dt, dd')]
      .filter((block) => !block.classList.contains('meta') && !block.querySelector('p, li, blockquote') && block.textContent.trim());
    if (!blocks.length) return;
    const run = (speech.run = ++speech.count);
    const next = (index) => {
      if (!open || open.speech !== speech || speech.run !== run) return;
      blocks.forEach((block, i) => block.classList.toggle('spoken', i === index));
      if (index >= blocks.length) {
        speech.at = 0;
        return silence();
      }
      speech.at = index;
      const block = blocks[index];
      const box = block.getBoundingClientRect();
      if (box.top < 60 || box.bottom > innerHeight) block.scrollIntoView({ block: 'center' });
      const texts = pieces(block.textContent);
      if (!texts.length) return next(index + 1);
      texts.forEach((text, i) => {
        const utterance = new SpeechSynthesisUtterance(text);
        if (lang) utterance.lang = lang;
        utterance.onerror = () => { if (speech.run === run) silence(); };
        if (i === texts.length - 1) utterance.onend = () => next(index + 1);
        // Gardée en vie : Chromium oublie sinon de signaler la fin.
        (speech.kept = i ? speech.kept : []).push(utterance);
        speechSynthesis.speak(utterance);
      });
    };
    speechSynthesis.cancel();
    speechButton(true);
    next(Math.min(speech.at, blocks.length - 1));
  }

  // --- Entrée et sortie -------------------------------------------------------
  function follow(event) {
    const link = event.composedPath().find((node) => node.localName === 'a');
    const href = link && link.getAttribute('href');
    if (!href || !href.startsWith('#') || event.button !== 0 || event.ctrlKey || event.metaKey || event.shiftKey) return;
    event.preventDefault();
    let id = href.slice(1);
    try { id = decodeURIComponent(id); } catch (_) {}
    const target = id && open.shadow.getElementById(id);
    if (target) {
      target.scrollIntoView({ block: 'start' });
      open.frame.scrollBy(0, -64);
    } else if (id) {
      // Ailleurs dans la page (commentaires…) : on y retourne.
      exit();
      location.hash = href;
    }
  }

  function onKey(event) {
    if (event.key === 'Escape' && !event.isComposing) {
      event.preventDefault();
      if (!open.panel.hidden) {
        togglePanel(false);
        open.panelButton.focus();
      } else exit();
    }
    event.stopPropagation();
  }

  function extract() {
    try {
      const article = new Readability(document.cloneNode(true), { serializer: (element) => element, keepClasses: true }).parse();
      if (!article || !article.content) return null;
      const body = document.createElement('article');
      sanitizeInto(body, article.content, 0);
      // Readability rend toujours quelque chose : quelques mots ne font pas un article.
      return body.textContent.trim().length >= 140 || body.querySelector('video, iframe') ? { ...article, body } : null;
    } catch (error) {
      console.debug('TitanFox, mode lecture :', error);
      return null;
    }
  }

  function enter(options) {
    const article = extract();
    if (!article) {
      if (options.manual) toast('Aucun article à afficher en mode lecture sur cette page.');
      return false;
    }
    const frame = document.createElement('dialog');
    frame.setAttribute('data-titanfox-reader', '');
    frame.setAttribute('aria-label', 'Mode lecture');
    frame.setAttribute('tabindex', '-1');
    force(frame, FRAME_STYLE);
    const host = document.createElement('div');
    force(host, { display: 'block', 'min-height': '100%', height: 'auto', background: 'none', filter: 'none', opacity: '1', visibility: 'visible' });
    const shadow = host.attachShadow({ mode: 'open' });
    const lang = article.lang || document.documentElement.lang || '';
    open = { token: options.token, frame, shadow, lang, look: {}, controls: [], speech: { run: 0, count: 0, at: 0, kept: [] }, scroll: [scrollX, scrollY] };

    const text = article.title || document.title;
    const meta = [article.siteName || options.site, article.byline, date(article.publishedTime)].filter(Boolean).join(' · ');
    const main = (open.main = make('main', { lang: lang || null, dir: article.dir || null },
      make('h1', {}, text),
      meta ? make('p', { class: 'meta' }, meta) : null,
      make('p', { class: 'meta', 'data-duration': '' }, 'Environ ' + minutes(article.length || article.body.textContent.length, lang) + ' min de lecture'),
      article.body));

    const always = options.always == null ? null : make('input', { type: 'checkbox', change: () => setAlways(always.checked, true) });
    open.always = always;
    if (always) setAlways(options.always);
    open.panel = make('div', { class: 'panel', role: 'group', 'aria-label': 'Affichage de la lecture', hidden: '' },
      choices('Thème', 'theme', [['auto', 'Auto'], ['light', 'Clair'], ['sepia', 'Sépia'], ['dark', 'Sombre']]),
      choices('Police', 'serif', [[true, 'Avec empattements'], [false, 'Sans']]),
      stepper('Taille du texte', 'font_size', (value) => String(value)),
      stepper('Largeur du texte', 'width', (value) => String(value)),
      stepper('Interligne', 'line_height', (value) => (value / 100).toLocaleString('fr-FR')),
      always && make('label', { class: 'always' }, always, make('span', {}, 'Toujours ouvrir ' + options.site + ' en mode lecture')));
    open.panelButton = tool('text', 'Thème et texte', () => togglePanel(), { 'aria-expanded': 'false' });
    open.speakButton = canSpeak() ? tool('speak', 'Lire à voix haute', speak, { 'aria-pressed': 'false' }) : null;
    const bar = make('div', { class: 'bar', role: 'toolbar', 'aria-label': 'Mode lecture' },
      tool('close', 'Quitter le mode lecture (Échap)', () => exit()),
      make('span', { class: 'site' }, options.site),
      open.speakButton,
      tool('print', "Imprimer l'article", () => { silence(); togglePanel(false); post({ print: true }); }),
      open.panelButton);
    const view = (open.view = make('div', { class: 'view' }, bar, open.panel, main));
    applyLook(options.look);

    addSheet(shadow, CSS);
    shadow.append(view);
    frame.append(host);
    open.removeSheet = addSheet(document, PAGE_CSS);

    // La page d'origine ne réagit ni aux clics ni aux touches de la vue.
    for (const type of ['click', 'auxclick', 'dblclick', 'mousedown', 'mouseup', 'pointerdown', 'pointerup', 'touchstart', 'touchend', 'wheel', 'keyup', 'keypress', 'copy', 'selectstart', 'input', 'change', 'focusin', 'focusout']) {
      frame.addEventListener(type, (event) => event.stopPropagation(), { passive: true });
    }
    frame.addEventListener('keydown', onKey);
    shadow.addEventListener('click', follow);
    main.addEventListener('pointerdown', () => togglePanel(false));
    frame.addEventListener('cancel', (event) => { event.preventDefault(); exit(); });
    frame.addEventListener('close', () => exit());
    open.leaving = () => exit();
    addEventListener('pagehide', open.leaving);

    document.documentElement.append(frame);
    try { frame.showModal(); } catch (_) { frame.setAttribute('open', ''); }
    frame.focus({ preventScroll: true });
    frame.scrollTop = 0;
    return true;
  }

  function exit() {
    if (!open) return;
    silence();
    const { frame, removeSheet, scroll, leaving } = open;
    post({ closed: true });
    open = null;
    // Un site ouvert d'office en lecture ne le redevient pas dans la même page.
    left = here();
    removeEventListener('pagehide', leaving);
    try { frame.close(); } catch (_) {}
    frame.remove();
    removeSheet();
    scrollTo({ left: scroll[0], top: scroll[1], behavior: 'instant' });
  }
  let left = null;

  function toast(text) {
    const host = document.createElement('div');
    force(host, { all: 'initial', position: 'fixed', left: '0', right: '0', bottom: '32px', 'z-index': '2147483647', 'pointer-events': 'none' });
    const shadow = host.attachShadow({ mode: 'open' });
    addSheet(shadow, 'p{width:fit-content;max-width:80vw;margin:0 auto;padding:12px 18px;border-radius:10px;background:#322f35;color:#f5eff7;font:14px/1.4 system-ui,sans-serif;box-shadow:0 4px 16px rgb(0 0 0/.35)}');
    shadow.append(make('p', { role: 'status' }, text));
    document.documentElement.append(host);
    setTimeout(() => host.remove(), 3500);
  }

  return {
    enter, exit,
    look(look, always) {
      applyLook(look);
      if (open && open.always && always != null) setAlways(always);
    },
    /** Vue déjà ouverte : nouveau jeton pour ses messages. */
    renew(token) {
      if (open) open.token = token;
      return !!open;
    },
    /** Où chercher dans la page (Ctrl+F) : l'article affiché, sinon rien. */
    root: () => (open ? open.main : null),
    left: () => left === here(),
  };
})();

// Adresses et cartes bancaires : script des pages.
//
// Il signale au navigateur les champs d'adresse et de carte qui prennent le
// focus et ce qu'un formulaire envoie, et remplit les champs quand le
// navigateur le demande, après un clic dans la liste de TitanFox. Il tourne
// dans la page, comme celui des mots de passe : la page peut le tromper ou
// l'imiter. Rien de personnel n'y passe donc avant ce clic, et la page
// n'apprend pas si une adresse ou une carte existe. Tout est vérifié côté Rust
// (`forms.rs`).
//
// Le cryptogramme d'une carte est reconnu pour une seule raison : ne jamais
// être lu ni rempli.
(function (config) {
  'use strict';
  const W = window, D = document;
  if (W.__tfForms) { try { W.__tfForms.start(config); } catch (_) {} return; }
  if (location.protocol !== 'https:' && location.protocol !== 'http:') return;
  // Cadre isolé (« sandbox ») : il n'agit pas au nom de son site.
  if (W.origin === 'null') return;
  // `root` : la plus haute page de même origine. Elle parle au navigateur pour
  // elle et ses cadres. Dans un cadre d'un autre site (Stripe, Adyen…), c'est
  // ce cadre : le moteur donne alors au navigateur son adresse et sa place.
  let root = W;
  try {
    while (root.parent !== root && root.parent.location.origin === location.origin) root = root.parent;
  } catch (_) {}
  if (root !== W && !root.__tfForms) return;
  const outer = root.parent !== root;

  // Fonctions d'origine, prises avant les scripts de la page.
  const setter = (type, name) => Object.getOwnPropertyDescriptor(type.prototype, name).set;
  const setInput = setter(HTMLInputElement, 'value'), setArea = setter(HTMLTextAreaElement, 'value');
  const setIndex = setter(HTMLSelectElement, 'selectedIndex');
  const now = Date.now, stringify = JSON.stringify;
  const send = (() => {
    try {
      const handler = W.webkit.messageHandlers.titanfoxForms;
      if (handler) return (text) => handler.postMessage(text);
    } catch (_) {}
    return (text) => W.ipc.postMessage(text);
  })();

  let on = true;
  // Derniers champs annoncés, et la fonction qui remplit chacun. Plusieurs : la
  // confirmation du système rend le focus à la page avant le remplissage.
  // Numéros au départ tiré au sort : deux cadres d'un même site ne se
  // confondent pas.
  let serial = Math.floor(Math.random() * 2 ** 30);
  const fillers = new Map();
  const post = root === W
    ? (message) => { try { send('__tf_form:' + stringify(message)); } catch (_) {} }
    : (message) => { try { root.__tfForms.post(message); } catch (_) {} };
  const anchorTo = root === W
    ? (fill) => {
      fillers.set(++serial, fill);
      if (fillers.size > 8) fillers.delete(fillers.keys().next().value);
      return serial;
    }
    : (fill) => root.__tfForms.anchorTo(fill);
  const api = {
    start(next) { on = true; config = next; },
    stop() { hide(); on = false; fillers.clear(); },
    fill(field, data) { const fill = fillers.get(field); if (on && fill) fill(data); },
    framePlace: () => framePlace(),
    post, anchorTo,
  };
  Object.defineProperty(W, '__tfForms', { value: Object.freeze(api) });

  // --- Reconnaissance des champs --------------------------------------------
  const ADDRESS = ['name', 'given-name', 'family-name', 'organization', 'street-address', 'address-line1', 'address-line2',
    'postal-code', 'address-level2', 'address-level1', 'country', 'tel', 'email'];
  const CARD = ['cc-name', 'cc-number', 'cc-exp', 'cc-exp-month', 'cc-exp-year', 'cc-type'];
  const ALIAS = { 'country-name': 'country', 'tel-national': 'tel' };
  // Jetons connus dont TitanFox ne s'occupe pas : le site a dit ce que c'est.
  const OTHER = /^(username|(current|new)-password|one-time-code|cc-csc|cc-(given|additional|family)-name|bday.*|sex|url|photo|language|impp|nickname|additional-name|honorific-.*|organization-title|address-line3|address-level[34]|tel-.*|transaction-.*)$/;
  const isCard = (token) => token.startsWith('cc-');

  // Texte comparable : sans accents, majuscules ni ponctuation.
  const fold = (text) => String(text || '').slice(0, 200)
    .replace(/([a-z])([A-Z])/g, '$1 $2').normalize('NFD').replace(/[\u0300-\u036f]/g, '')
    .toLowerCase().replace(/[^a-z0-9]+/g, ' ').trim();

  const NOT = /search|recherche|captcha|\botp\b|coupon|promo|gift|cadeau|voucher|birth|naissance|\bdob\b|password|mot de passe|user ?name|utilisateur|pseudo|\blogin\b|identifiant|\biban\b|\bbic\b|siret|siren|\bvat\b|\btva\b|passport|passeport|identite|identity|fidelite|loyalty|vitale|comment|message|\burl\b|site web|web ?site|civilite|etat civil|honeypot|leave (this )?(field )?(blank|empty)|laisse[zr]? (ce champ )?vide/;
  // Le premier qui convient l'emporte.
  const RULES = [
    ['cc-csc', /\b(cvc|cvv|csc|cvn|cid)\d?\b|cvc2|cvv2|cryptogramme|security code|code (de )?(securite|verification)|card (verification|code)/],
    ['cc-number', /(card|carte|\bcc|\bcb) ?(num|no\b|nr\b)|(numero|number|num|no) (de |of )?(la |your |the )?(carte|card|cb\b)/],
    ['cc-name', /(card|carte|\bcc) ?(holder|name|owner)|titulaire|porteur|(name|nom) (on|of|sur|de) (the |your |la |votre )?(card|carte)|cardholder/],
    ['cc-exp', /expir|\bexp\b|\bexp ?(month|year|date)|validite|valid (thru|until)|^(mm|mois|month) ?(yy|aa|annee|year)|^(mois|month|mm|annee|year|yyyy|aaaa|yy|aa)$|\b(cc|card|carte) ?(month|year|mois|annee)/],
    [null, /indicatif|(country|area|dialing) ?code|code pays|\bfax\b|extension|nationalit|address ?book|carnet d|job title|(address|adresse|addr|line|ligne) ?(line |ligne )?3/],
    ['email', /e ?mail|courriel|\bmel\b/],
    ['tel', /phone|telephone|\btel\b|mobile|portable/],
    ['organization', /company|compagnie|organi[sz]ation|societe|entreprise|raison sociale/],
    ['name', /full ?name|nom complet|\bnoms? (de famille )?(et )?(du )?prenom|prenoms? (et )?nom/],
    ['given-name', /first ?name|given ?name|forename|\bfname\b|prenom/],
    ['family-name', /last ?name|family ?name|surname|\blname\b|nom de famille/],
    ['postal-code', /\bzip|postal|post ?code|\bcp\b|\bplz\b/],
    ['address-line2', /(address|adresse|street|rue|addr|line|ligne) ?(line |ligne )?2\b|\bapt\b|apartment|appartement|\bsuite\b|batiment|building|etage|complement/],
    ['address-level2', /\bcity|\btown|ville\b|commune\b|localite|municipality/],
    ['country', /country|\bpays\b/],
    ['address-level1', /\bstate\b|province|\bregion\b|county|departement|\betat\b/],
    ['name', /(your|contact|recipient|customer) ?name|^(name|nom|votre nom)\b|(name|\bnom)$/],
    ['address-line1', /address|adresse|street|\brue\b|\bvoie\b|\baddr/],
  ];

  // Attribut `autocomplete` d'origine : TitanFox le met de côté pendant le
  // focus (ici, et dans le script des mots de passe).
  const original = new WeakMap(), aside = new WeakMap();
  const remember = (el) => {
    const value = el.getAttribute('autocomplete');
    if (value !== null && value !== 'off') original.set(el, value);
    return aside.has(el) || value === 'off' ? original.get(el) || value : value;
  };
  const isField = (el) => !!el && (el.tagName === 'SELECT' || el.tagName === 'TEXTAREA'
    || (el.tagName === 'INPUT' && /^(text|email|tel|number|month|)$/.test(el.type)));
  // Dernière partie d'un nom composé : « adresse[livraison][ville] » → « ville ».
  const last = (name) => {
    const parts = String(name || '').split(/[[\].:]+/).filter((part) => part && !/^\d+$/.test(part));
    return parts[parts.length - 1] || '';
  };
  const labelOf = (el) => {
    let text = '';
    for (const label of el.labels || []) text += ' ' + label.textContent;
    const by = el.getAttribute('aria-labelledby');
    if (by) for (const id of by.split(/\s+/).slice(0, 4)) { const label = el.getRootNode().getElementById(id); if (label) text += ' ' + label.textContent; }
    return text;
  };
  const MONTH = /month|mois|\bmm\b|expm/, YEAR = /year|annee|\b(yy|aa)(yy|aa)?\b|expy/;
  const expiry = (el, all) => {
    if (el.type === 'month') return 'cc-exp';
    if (el.tagName === 'SELECT') {
      const years = [...el.options].filter((o) => /\b20\d\d\b/.test(o.text)).length;
      if (years > 3) return 'cc-exp-year';
      if (el.options.length >= 12 && el.options.length <= 14) return 'cc-exp-month';
    }
    const month = MONTH.test(all), year = YEAR.test(all);
    return month === year ? 'cc-exp' : month ? 'cc-exp-month' : 'cc-exp-year';
  };
  // Ce qu'est un champ : `{token, explicit, group}`, ou `null`.
  const classify = (el) => {
    if (!isField(el)) return null;
    const name = el.getAttribute('name') || '', id = el.id || '';
    const parts = (remember(el) || '').toLowerCase().split(/\s+/).filter((part) => part && part !== 'webauthn');
    const stated = ALIAS[parts[parts.length - 1]] || parts[parts.length - 1] || '';
    if (OTHER.test(stated)) return null;
    if (ADDRESS.includes(stated) || CARD.includes(stated)) {
      const group = parts.filter((part) => part.startsWith('section-') || part === 'shipping' || part === 'billing').join(' ');
      return { token: stated, explicit: true, group };
    }
    // À défaut, ce que le champ dit de lui : d'abord ce que lit l'utilisateur.
    const sources = [labelOf(el), el.getAttribute('aria-label'), last(name), id, el.getAttribute('placeholder')].map(fold);
    const all = sources.join(' | ');
    if (NOT.test(all)) return null;
    const whole = fold(name + ' ' + id);
    const group = /bill|factur/.test(whole) ? 'billing' : /ship|deliver|livraison/.test(whole) ? 'shipping' : '';
    if (el.type === 'email') return { token: 'email', explicit: false, group };
    for (const source of sources) {
      if (!source) continue;
      const rule = RULES.find(([, pattern]) => pattern.test(source));
      if (!rule) continue;
      let token = rule[0];
      if (!token || token === 'cc-csc') return null;
      if (token === 'cc-exp') token = expiry(el, all);
      if (el.tagName === 'TEXTAREA' && token !== 'address-line1') return null;
      if (el.tagName === 'TEXTAREA') token = 'street-address';
      return { token, explicit: false, group };
    }
    return el.type === 'tel' ? { token: 'tel', explicit: false, group } : null;
  };

  // Visible pour de vrai : un champ caché ne doit jamais recevoir une donnée
  // que l'utilisateur ne verrait pas partir. Au moindre doute, il est écarté.
  const area = (box) => Math.max(0, box.right - box.left) * Math.max(0, box.bottom - box.top);
  const seen = (el, win) => {
    if (!el.isConnected) return false;
    const box = el.getBoundingClientRect(), doc = win.document;
    if (box.width < 8 || box.height < 8) return false;
    const page = doc.scrollingElement || doc.documentElement;
    // Posé hors de la page : aucun défilement n'y mène.
    if (box.right + win.scrollX <= 4 || box.bottom + win.scrollY <= 4
      || box.left + win.scrollX >= Math.max(page.scrollWidth, win.innerWidth) - 4
      || box.top + win.scrollY >= Math.max(page.scrollHeight, win.innerHeight) - 4) return false;
    if (win.getComputedStyle(el).visibility !== 'visible') return false;
    let opacity = 1, shown = { left: box.left, right: box.right, top: box.top, bottom: box.bottom }, free = false;
    for (let node = el; node && node !== doc; node = node.assignedSlot || node.parentNode || node.host) {
      if (node.nodeType !== 1) continue;
      const style = win.getComputedStyle(node);
      opacity *= Number(style.opacity);
      if (style.display === 'none' || opacity < 0.2) return false;
      if (style.clipPath && style.clipPath !== 'none') return false;
      if (style.clip && style.clip !== 'auto' && style.position !== 'static' && style.position !== 'relative') return false;
      if (style.contentVisibility === 'hidden' || node.inert || node.getAttribute('aria-hidden') === 'true') return false;
      if (/opacity\(0(\.[01]\d*)?%?\)/.test(style.filter)) return false;
      // Coupé par un bloc qui ne défile pas. (Un bloc qui défile le montrera.)
      if (node !== el && !free && node !== doc.body && node !== doc.documentElement) {
        const cut = node.getBoundingClientRect();
        if (/hidden|clip/.test(style.overflowX)) shown = { ...shown, left: Math.max(shown.left, cut.left), right: Math.min(shown.right, cut.right) };
        if (/hidden|clip/.test(style.overflowY)) shown = { ...shown, top: Math.max(shown.top, cut.top), bottom: Math.min(shown.bottom, cut.bottom) };
      }
      if (style.position === 'fixed') free = true;
    }
    if (area(shown) < area(box) / 3) return false;
    // Recouvert : ce qui est au-dessus en plusieurs points n'est pas lui.
    let tried = 0, hits = 0;
    for (const [fx, fy] of [[0.5, 0.5], [0.15, 0.5], [0.85, 0.5]]) {
      const x = box.left + box.width * fx, y = box.top + box.height * fy;
      if (x < 0 || y < 0 || x >= win.innerWidth || y >= win.innerHeight) continue;
      tried++;
      const top = el.getRootNode().elementFromPoint(x, y);
      if (top && (top === el || el.contains(top) || top.contains(el) || [...(el.labels || [])].some((label) => label.contains(top)))) hits++;
    }
    return !tried || hits > 0;
  };
  const visible = (el) => {
    if (el.disabled || el.readOnly || !seen(el, W)) return false;
    try {
      for (let win = W; win !== root; win = win.parent) if (!seen(win.frameElement, win.parent)) return false;
    } catch (_) { return false; }
    return true;
  };

  // Champs sous `scope`, composants (« shadow DOM ») ouverts compris.
  const fieldsIn = (scope) => {
    const found = [];
    let budget = 20000;
    const walk = (from) => {
      const walker = D.createTreeWalker(from, 1);
      for (let el = walker.nextNode(); el && budget-- > 0; el = walker.nextNode()) {
        if (isField(el)) found.push(el); else if (el.shadowRoot) walk(el.shadowRoot);
      }
    };
    if (scope instanceof HTMLFormElement) {
      for (const el of scope.elements) if (isField(el)) found.push(el);
      if (found.length) return found;
    }
    walk(scope);
    return scope === D ? found.filter((el) => !el.form) : found;
  };
  const scopeOf = (el) => (el instanceof HTMLFormElement ? el : el.form || (el.closest && el.closest('form')) || D);

  // Un formulaire peut avoir deux adresses (livraison, facturation) : les
  // champs sont rangés par groupe, et un champ qui revient en ouvre un autre.
  const REPEATS = /^(name|given-name|street-address|address-line1|postal-code|address-level2|country)$/;
  const sectionsIn = (scope) => {
    const sections = [];
    for (const el of fieldsIn(scope)) {
      const what = classify(el);
      if (!what || !visible(el)) continue;
      const card = isCard(what.token);
      let section = sections.filter((s) => s.card === card && (card || s.group === what.group)).pop();
      const twin = section && section.fields.find((f) => f.token === what.token);
      if (twin) {
        if (what.token === 'cc-number') {
          // Numéro en quatre cases ; sinon, une seconde carte.
          if (!(el.maxLength > 0 && el.maxLength <= 6)) section = null;
        } else if (card) section = null;
        else if (REPEATS.test(what.token)) section = null;
        // « Confirmez l'adresse e-mail » suit l'autre ; un second téléphone est laissé.
        else if (what.token !== 'email') continue;
      }
      if (!section) sections.push(section = { card, group: what.group, fields: [] });
      section.fields.push({ el, token: what.token, explicit: what.explicit });
    }
    return sections.filter((section) => {
      const tokens = new Set(section.fields.map((f) => f.token));
      const stated = section.fields.filter((f) => f.explicit);
      if (section.card) return tokens.has('cc-number') || stated.some((f) => f.token.startsWith('cc-exp'));
      return tokens.size >= 3 || (tokens.size === 2 && stated.length === section.fields.length);
    });
  };
  const sectionOf = (el) => sectionsIn(scopeOf(el)).find((section) => section.fields.some((f) => f.el === el));
  const secure = location.protocol === 'https:' || /^(localhost|127\.0\.0\.1|\[::1\])$|\.localhost$/.test(location.hostname);
  const wanted = (section) => (section.card ? config.cards && secure : config.addresses);

  // --- Focus : le navigateur montre sa liste sous le champ -------------------
  let anchor = null, shown = false, announced = 0, previous = '', quiet = 0;
  const touched = new WeakSet(), written = new WeakSet();
  const scaleOf = (win) => {
    const view = win.visualViewport;
    return win.parent === win && view ? [view.scale, view.offsetLeft, view.offsetTop] : [1, 0, 0];
  };
  // Place d'un élément de `from` dans la page `to`.
  const place = (el, from, to) => {
    const box = el.getBoundingClientRect();
    let x = box.left, y = box.top;
    for (let win = from; win !== to; win = win.parent) {
      const frame = win.frameElement, around = frame.getBoundingClientRect();
      x += around.left + frame.clientLeft;
      y += around.top + frame.clientTop;
    }
    const [scale, left, top] = scaleOf(to);
    return { x: Math.round((x - left) * scale), y: Math.round((y - top) * scale), w: Math.round(box.width * scale), h: Math.round(box.height * scale) };
  };
  const onScreen = (r) => r.x + r.w > 0 && r.y + r.h > 0 && r.x < root.innerWidth && r.y < root.innerHeight;
  // Demandé par le moteur à la page principale : place du cadre d'un autre site
  // qui a le focus, `null` s'il n'est pas vraiment visible.
  function framePlace() {
    let win = W;
    for (let depth = 0; depth < 8; depth++) {
      let el = win.document.activeElement;
      while (el && el.shadowRoot && el.shadowRoot.activeElement) el = el.shadowRoot.activeElement;
      if (!el || !/^I?FRAME$/.test(el.tagName) || !seen(el, win)) return null;
      let inside = null;
      try { inside = el.contentWindow.document && el.contentWindow; } catch (_) {}
      if (inside) { win = inside; continue; }
      const box = place(el, win, W), zoom = scaleOf(W)[0] * (el.offsetWidth ? el.getBoundingClientRect().width / el.offsetWidth : 1);
      return stringify([box.x + el.clientLeft * zoom, box.y + el.clientTop * zoom, box.w, box.h, zoom]);
    }
    return null;
  }
  function hide() {
    if (!shown) return;
    shown = false;
    previous = '';
    post({ k: 'blur', f: announced });
  }
  // Vide, ou presque : masque de saisie (« __/__ »), indicatif (« +33 »).
  const isEmpty = (el) => !/[\p{L}\p{N}]/u.test(el.value) || (el.type === 'tel' && el.value.trim().startsWith('+') && el.value.replace(/\D/g, '').length <= 3);
  const show = (el) => {
    // Une liste déroulante ouvre la sienne au même endroit.
    if (!on || now() < quiet || el.tagName === 'SELECT') return;
    const section = isEmpty(el) ? sectionOf(el) : null;
    if (!section || !wanted(section)) return hide();
    const box = place(el, W, root);
    if (!onScreen(box)) return hide();
    const tokens = [...new Set(section.fields.map((f) => f.token))];
    const key = stringify([box, tokens]);
    if (shown && anchor === el && key === previous) return;
    anchor = el;
    shown = true;
    previous = key;
    const tell = () => {
      if (!shown || anchor !== el) return;
      const own = section.fields.find((f) => f.el === el).token;
      announced = anchorTo((data) => fill(el, data));
      post({ k: 'focus', f: announced, c: section.card ? 'card' : 'address', t: own, v: tokens, x: box.x, y: box.y, w: box.w, h: box.h });
    };
    // Cadre d'un autre site : la page qui le contient doit d'abord savoir
    // qu'il a le focus, pour donner sa place.
    if (outer) setTimeout(tell, 60); else tell();
  };
  const target = (event) => (event.composedPath ? event.composedPath()[0] : event.target);

  // Avant le script des mots de passe, qui met de côté le même attribut.
  for (const type of ['pointerdown', 'focusin']) W.addEventListener(type, (event) => { const el = target(event); if (isField(el)) remember(el); }, true);
  // Tant que le champ a le focus, la liste des saisies passées de Chromium se
  // tait : elle recouvrirait celle de TitanFox.
  const quieten = (el) => {
    if (!on || !isField(el) || el.tagName !== 'INPUT' || aside.has(el) || el.getAttribute('autocomplete') === 'off') return;
    const section = sectionOf(el);
    if (!section || !wanted(section)) return;
    aside.set(el, el.getAttribute('autocomplete'));
    el.setAttribute('autocomplete', 'off');
  };
  const restore = (el) => {
    if (!el || !aside.has(el)) return;
    const before = aside.get(el);
    aside.delete(el);
    if (before === null) el.removeAttribute('autocomplete'); else el.setAttribute('autocomplete', before);
  };
  D.addEventListener('pointerdown', (event) => quieten(target(event)), true);
  D.addEventListener('focusin', (event) => {
    const el = target(event);
    if (!isField(el)) return;
    quieten(el);
    show(el);
  }, true);
  D.addEventListener('click', (event) => {
    const el = target(event);
    if (event.isTrusted && isField(el)) show(el);
  }, true);
  D.addEventListener('focusout', (event) => {
    const el = target(event);
    restore(el);
    hide();
    if (outer && isField(el) && touched.has(el)) draft(el);
  }, true);
  D.addEventListener('input', (event) => {
    const el = target(event);
    if (!event.isTrusted || !isField(el)) return;
    touched.add(el);
    // On tape soi-même : la liste s'efface ; champ vidé, elle revient.
    if (isEmpty(el)) show(el); else hide();
  }, true);
  D.addEventListener('change', (event) => { const el = target(event); if (event.isTrusted && isField(el)) touched.add(el); }, true);
  let moving = false;
  const moved = () => {
    if (moving || !on) return;
    moving = true;
    requestAnimationFrame(() => {
      moving = false;
      if (shown && anchor) { if (visible(anchor)) show(anchor); else hide(); }
      // Le cadre d'un autre site qui a le focus vient de bouger : lui ne le sait pas.
      else if (W === root && !outer && D.activeElement && /^I?FRAME$/.test(D.activeElement.tagName)) post({ k: 'moved' });
    });
  };
  W.addEventListener('scroll', moved, true);
  W.addEventListener('resize', moved);
  if (root !== W) root.addEventListener('scroll', moved, true);
  D.addEventListener('visibilitychange', () => { if (D.hidden) hide(); });

  // --- Remplissage, demandé par le navigateur --------------------------------
  const events = (el) => {
    const init = { bubbles: true, composed: true, cancelable: false };
    if (el.tagName !== 'SELECT') el.dispatchEvent(new KeyboardEvent('keydown', init));
    el.dispatchEvent(el.tagName === 'SELECT' ? new Event('input', init) : new InputEvent('input', { ...init, inputType: 'insertReplacementText' }));
    if (el.tagName !== 'SELECT') el.dispatchEvent(new KeyboardEvent('keyup', init));
    el.dispatchEvent(new Event('change', init));
  };
  const write = (el, value) => {
    el.focus({ preventScroll: true });
    // Le mutateur d'origine : React et d'autres remplacent celui du champ et
    // ignoreraient la nouvelle valeur.
    (el.tagName === 'TEXTAREA' ? setArea : setInput).call(el, value);
    written.add(el);
    events(el);
  };
  const language = () => (D.documentElement.lang || '').toLowerCase();
  const languages = () => [language(), 'fr', 'en'].filter(Boolean);
  const localized = (make) => languages().flatMap((lang) => { try { return make(lang); } catch (_) { return []; } }).map(fold);
  // Choix d'une liste déroulante : par son texte, sinon par sa valeur.
  const choose = (el, token, values) => {
    const options = [...el.options].map((o, index) => ({ index, text: fold(o.text), value: fold(o.value), raw: o.text }));
    const find = (test) => { const found = options.find(test); return found ? found.index : -1; };
    let index = -1;
    if (token === 'cc-exp-month') {
      const month = Number(values[0]);
      const names = localized((lang) => ['long', 'short'].map((form) => new Intl.DateTimeFormat(lang, { month: form, timeZone: 'UTC' }).format(new Date(Date.UTC(2020, month - 1, 15)))));
      index = find((o) => /^\d{1,2}\b/.test(o.text) && parseInt(o.text, 10) === month);
      if (index < 0) index = find((o) => o.text && names.includes(o.text));
      if (index < 0) index = find((o) => /^\d{1,2}$/.test(o.value) && Number(o.value) === month);
    } else if (token === 'cc-exp-year') {
      const year = values[0];
      index = find((o) => o.text === year || o.text === year.slice(2));
      if (index < 0) index = find((o) => o.value === year || o.value === year.slice(2));
    } else {
      const names = values.map(fold).filter(Boolean);
      if (token === 'country') names.push(...localized((lang) => [new Intl.DisplayNames([lang], { type: 'region' }).of(values[0])]));
      index = find((o) => o.value && names.includes(o.value));
      if (index < 0) index = find((o) => o.text && names.includes(o.text));
      // « France métropolitaine », « France (FR) ».
      if (index < 0) index = find((o) => names.some((name) => name.length > 2 && (o.text === name + ' metropolitaine' || (o.text.startsWith(name + ' ') && fold(o.raw.split('(')[0]) === name))));
    }
    if (index < 0 || index === el.selectedIndex) return index >= 0;
    el.focus({ preventScroll: true });
    setIndex.call(el, index);
    written.add(el);
    events(el);
    return true;
  };
  const expiryText = (el, month, year) => {
    if (el.type === 'month') return year + '-' + month;
    const hint = [el.getAttribute('placeholder'), el.getAttribute('aria-label'), labelOf(el)].join(' ');
    const mask = /m{2}(\s*[/\-. ]?\s*)([ya]{2,4})/i.exec(hint);
    if (mask) return month + mask[1] + (mask[2].length > 2 ? year : year.slice(2));
    if (el.maxLength === 4) return month + year.slice(2);
    return month + '/' + (el.maxLength === 7 ? year : year.slice(2));
  };
  const textFor = (el, token, values) => {
    if (token === 'cc-exp') return expiryText(el, values[0], values[1]);
    let choices = values;
    if (token === 'cc-exp-year') choices = /^\s*(yy|aa)\s*$/i.test(el.placeholder || '') ? [values[0].slice(2)] : [values[0], values[0].slice(2)];
    if (token === 'cc-exp-month') choices = [values[0], String(Number(values[0]))];
    // Pays écrit à la main : code s'il n'y a place que pour lui, sinon son nom.
    if (token === 'country') choices = el.maxLength > 0 && el.maxLength <= 3 ? [values[0]] : language().startsWith('fr') || !language() ? [values[1], values[2]] : [values[2], values[1]];
    // Un champ d'une ligne n'accepte pas de saut de ligne.
    if (el.tagName !== 'TEXTAREA') choices = choices.filter((value) => !value.includes('\n'));
    if (el.type === 'number') choices = choices.filter((value) => /^\d+$/.test(value));
    return choices.find((value) => !(el.maxLength > 0) || value.length <= el.maxLength) ?? null;
  };
  // Remplit les champs visibles de `section` ; `only` : lesquels.
  const fillSection = (section, data, only) => {
    let country = false;
    const numbers = section.fields.filter((f) => f.token === 'cc-number');
    // Le pays d'abord : il change souvent les autres champs.
    const order = [...section.fields].sort((a, b) => (b.token === 'country') - (a.token === 'country'));
    for (const { el, token } of order) {
      if (!only(el, token) || !visible(el)) continue;
      const values = data[token];
      if (!Array.isArray(values) || !values.length) {
        // Reste d'une autre adresse, écrit par TitanFox : effacé.
        if (written.has(el) && el.tagName !== 'SELECT' && el.value) write(el, '');
        continue;
      }
      if (el.tagName === 'SELECT') {
        const before = el.selectedIndex;
        choose(el, token, values);
        country = country || (token === 'country' && el.selectedIndex !== before);
      } else if (token === 'cc-number' && numbers.length > 1) {
        const at = numbers.findIndex((f) => f.el === el);
        const start = numbers.slice(0, at).reduce((sum, f) => sum + f.el.maxLength, 0);
        write(el, values[0].slice(start, start + el.maxLength));
      } else {
        const value = textFor(el, token, values);
        if (value !== null) write(el, value);
      }
    }
    return country;
  };
  function fill(el, data) {
    shown = false;
    // Le focus que ce remplissage déplace ne rouvre pas la liste.
    quiet = now() + 1500;
    if (!el.isConnected) return;
    const section = sectionOf(el);
    if (!section || !wanted(section)) return;
    const scope = scopeOf(el), done = new WeakSet(section.fields.map((f) => f.el));
    const country = fillSection(section, data, () => true);
    if (el.isConnected) el.focus({ preventScroll: true });
    if (!country) return;
    // Le site redessine souvent son formulaire pour le pays choisi : les
    // champs apparus alors, et eux seuls, sont remplis à leur tour.
    setTimeout(() => {
      if (!on) return;
      quiet = now() + 1000;
      const again = sectionsIn(scope.isConnected ? scope : D).find((s) => !s.card && s.group === section.group);
      if (again) fillSection(again, data, (field, token) => token !== 'country' && !done.has(field) && isEmpty(field));
    }, 500);
  }

  // --- Envoi : le navigateur propose d'enregistrer si la page change ensuite --
  const collect = (section) => {
    const values = {};
    for (const { el, token } of section.fields) {
      if (token === 'cc-type' || !el.value) continue;
      const option = el.tagName === 'SELECT' ? el.options[el.selectedIndex] : null;
      const found = option ? [option.text.trim(), option.value] : [el.value];
      if (token === 'cc-number' && values[token]) values[token] = [values[token][0] + found[0]];
      else if (!values[token]) values[token] = found.map((value) => value.slice(0, 300));
    }
    return values;
  };
  // Ce que l'utilisateur a saisi, et non ce que le site avait déjà.
  const typed = (section) => wanted(section) && section.fields.some((f) => f.el.value && (touched.has(f.el) || written.has(f.el)));
  const draft = (el) => {
    if (!on || !config.capture || !config.cards) return;
    const section = sectionOf(el);
    if (section && section.card && typed(section)) post({ k: 'draft', c: collect(section) });
  };
  let watch = 0, sent = '', sentAt = 0;
  const submitted = (el, sure) => {
    if (!on || !config.capture) return;
    const sections = sectionsIn(scopeOf(el)).filter(typed);
    // L'adresse de livraison plutôt que celle de facturation.
    const address = sections.filter((s) => !s.card).sort((a, b) => (a.group.includes('billing') - b.group.includes('billing')) || b.fields.length - a.fields.length)[0];
    const card = sections.find((s) => s.card);
    const frames = outer ? [] : [...D.querySelectorAll('iframe')].filter((frame) => { try { return !frame.contentWindow.document; } catch (_) { return seen(frame, W); } });
    if (!address && !card && !frames.length) return;
    const message = { k: 'submit', s: sure, a: address ? collect(address) : null, c: card ? collect(card) : null };
    const key = stringify(message);
    if (key === sent && now() - sentAt < 1000) return;
    sent = key;
    sentAt = now();
    post(message);
    // Application d'une seule page : le formulaire disparaît sans chargement.
    clearInterval(watch);
    const field = (address || card) && (address || card).fields[0].el;
    const until = now() + (sure ? 60000 : 20000);
    watch = setInterval(() => {
      if (now() > until || !on) return clearInterval(watch);
      if (field ? seen(field, W) : frames.some((frame) => seen(frame, W))) return;
      clearInterval(watch);
      sent = '';
      post({ k: 'gone' });
    }, 300);
  };
  const NOT_SUBMIT = /show|hide|afficher|masquer|cancel|annuler|\bback\b|retour|search|recherche|modifier|\bedit\b|clear|effacer|close|fermer/;
  W.addEventListener('submit', (event) => submitted(event.target, true), true);
  D.addEventListener('keydown', (event) => {
    if (!event.isTrusted) return;
    if (event.key === 'Escape') return hide();
    const el = target(event);
    if (event.key === 'Enter' && isField(el) && el.tagName === 'INPUT') { hide(); submitted(el, false); }
  }, true);
  D.addEventListener('click', (event) => {
    if (!event.isTrusted || !on || !config.capture) return;
    for (const el of event.composedPath()) {
      if (!el || el.nodeType !== 1) continue;
      if (!el.matches('button, input[type=submit], input[type=button], input[type=image], [role=button]')) continue;
      const label = fold([el.textContent, el.value, el.className, el.title, el.getAttribute('aria-label'), el.id].join(' '));
      if (!NOT_SUBMIT.test(label)) submitted(el, false);
      return;
    }
  }, true);
})

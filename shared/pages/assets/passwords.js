// Gestionnaire de mots de passe : script des pages.
//
// Il signale au navigateur les champs de connexion qui prennent le focus et
// les formulaires envoyés, et remplit les champs quand le navigateur le
// demande, après un clic dans la liste de TitanFox. Il tourne dans la page,
// comme les autres scripts de TitanFox : la page peut le tromper ou l'imiter.
// Rien de confidentiel n'y passe donc avant ce clic, et la page n'apprend pas
// si un identifiant existe : le script envoie les mêmes messages dans tous les
// cas et ne reçoit aucune réponse. Tout est vérifié côté Rust (`passwords.rs`).
(function (capture) {
  'use strict';
  const W = window, D = document;
  if (W.__tfPasswords) { try { W.__tfPasswords.start(capture); } catch (_) {} return; }
  if (location.protocol !== 'https:' && location.protocol !== 'http:') return;
  // Page principale, ou cadre dont tous les parents sont de même origine.
  let top = W;
  try {
    while (top.parent !== top) {
      top = top.parent;
      if (top.location.origin !== location.origin) return;
    }
  } catch (_) { return; }
  if (top !== W && !top.__tfPasswords) return;

  // Fonctions d'origine, prises avant les scripts de la page.
  const setValue = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
  const now = Date.now, stringify = JSON.stringify;

  let on = true;
  // --- Page principale : liaison avec le navigateur, pour elle et ses cadres.
  let serial = 0, filler = null;
  const post = top === W
    ? (message) => { try { W.ipc.postMessage('__tf_pw:' + stringify(message)); } catch (_) {} }
    : (message) => { try { top.__tfPasswords.post(message); } catch (_) {} };
  const anchorTo = top === W
    ? (fill) => { filler = fill; return ++serial; }
    : (fill) => top.__tfPasswords.anchorTo(fill);
  const api = {
    start(save) { on = true; capture = !!save; },
    stop() { hide(); on = false; capture = false; filler = null; },
    // `field` : le numéro du dernier champ annoncé ; un autre est ignoré.
    fill(field, data) { if (on && filler && field === serial) filler(data); },
    post, anchorTo,
  };
  Object.defineProperty(W, '__tfPasswords', { value: Object.freeze(api) });

  // --- Champs.
  const USER = /user|login|log-in|identif|e-?mail|courriel|account|compte|pseudo|nickname|client|member|adh[ée]rent|phone|mobile|t[ée]l/;
  const NOT_USER = /otp|one-?time|captcha|search|recherche|coupon|promo|\bcode|zip|postal|newsletter/;
  const NEW = /new|nouveau|nouvelle|confirm|repeat|r[ée]p[ée]t|again|verif|v[ée]rif|retype|re-?enter|creat|cr[ée]er|choose|choisi|sign-?up|regist|inscri/;
  const OLD = /current|old|exist|actuel|ancien/;
  const CONFIRM = /confirm|repeat|r[ée]p[ée]t|again|verif|v[ée]rif|retype|re-?enter/;
  const SIGN_UP = /sign-?up|regist|inscri|creat|cr[ée]er|join|subscribe|new-?account/;
  const SIGN_IN = /log-?in|sign-?in|log-?on|connexion|connecter|authent/;
  const NOT_SUBMIT = /show|hide|afficher|masquer|voir|reveal|\beye|\boeil|forgot|oubli|cancel|annuler|\bback\b|retour/;

  // « Afficher le mot de passe » change le type du champ : il reste un mot de passe.
  const passwords = new WeakSet();
  const isPassword = (el) => {
    if (el.type === 'password') passwords.add(el);
    return passwords.has(el);
  };
  const isText = (el) => !isPassword(el) && /^(text|email|tel|)$/.test(el.type);
  // Attribut `autocomplete` d'origine des champs où il est mis de côté.
  const aside = new WeakMap();
  const attribute = (el, name) => (name === 'autocomplete' && aside.has(el) ? aside.get(el) : el.getAttribute(name)) || '';
  const words = (el) => ['name', 'id', 'placeholder', 'aria-label', 'autocomplete', 'title']
    .map((name) => attribute(el, name)).join(' ').toLowerCase();
  const tokens = (el) => attribute(el, 'autocomplete').toLowerCase().split(/\s+/);
  const has = (el, token) => tokens(el).includes(token);

  const visible = (el) => {
    if (!el.isConnected || el.disabled) return false;
    const box = el.getBoundingClientRect();
    if (box.width < 8 || box.height < 8 || box.right + W.scrollX <= 0) return false;
    const style = getComputedStyle(el);
    return style.visibility !== 'hidden' && style.opacity !== '0';
  };

  // Champs `<input>` sous `root`, composants (« shadow DOM ») ouverts compris.
  const inputsIn = (root) => {
    const found = [];
    let budget = 20000;
    const walk = (from) => {
      const walker = D.createTreeWalker(from, 1);
      for (let el = walker.nextNode(); el && budget-- > 0; el = walker.nextNode()) {
        if (el.tagName === 'INPUT') found.push(el);
        else if (el.shadowRoot) walk(el.shadowRoot);
      }
    };
    walk(root);
    return found;
  };

  // Le formulaire de l'élément, ou à défaut le plus petit bloc qui contient
  // un autre champ de connexion.
  const scopeOf = (el) => {
    if (el instanceof HTMLFormElement) return el;
    let node = el;
    for (let depth = 0; node && node !== D; depth++) {
      if (node instanceof HTMLFormElement) return node;
      if (node.form instanceof HTMLFormElement) return node.form;
      node = node.parentNode || node.host;
      if (depth >= 12) return D;
      if (node && node !== D && inputsIn(node).some((i) => i !== el && (isPassword(i) || USER.test(words(i))))) {
        // Un formulaire plus haut l'emporte.
        for (let up = node; up && up !== D; up = up.parentNode || up.host) if (up instanceof HTMLFormElement) return up;
        return node;
      }
    }
    return D;
  };

  // Rôle des champs autour de `el` : identifiant, mot de passe actuel, nouveaux.
  const analyse = (el) => {
    const scope = scopeOf(el);
    const inputs = inputsIn(scope);
    const pass = inputs.filter((i) => isPassword(i) && visible(i));
    let context = '';
    if (scope instanceof HTMLFormElement) {
      context = ['id', 'name', 'action', 'class', 'aria-label'].map((name) => scope.getAttribute(name) || '').join(' ').toLowerCase();
      const button = scope.querySelector('button[type=submit], input[type=submit], button:not([type])');
      if (button) context += ' ' + (button.value || button.textContent || '').slice(0, 80).toLowerCase();
    }
    const firstAt = pass.length ? inputs.indexOf(pass[0]) : inputs.length;
    const texts = inputs.filter((i) => isText(i) && (has(i, 'username') || !NOT_USER.test(words(i))));
    const shown = texts.filter(visible);
    const before = shown.filter((i) => inputs.indexOf(i) < firstAt);
    const username = shown.find((i) => has(i, 'username'))
      || shown.find((i) => has(i, 'email'))
      || (pass.length ? before.filter((i) => USER.test(words(i)) || i.type === 'email').pop() || before[before.length - 1] : null)
      || shown.find((i) => i.type === 'email' || USER.test(words(i)))
      || (pass.length ? texts.find((i) => has(i, 'username') && i.value) : null)
      || null;

    const role = (i) => {
      const w = words(i);
      if (has(i, 'current-password')) return 'c';
      // Des sites écrivent « new-password » sur leur connexion pour écarter
      // les gestionnaires : le reste du formulaire tranche.
      if (has(i, 'new-password')) return pass.length === 1 && SIGN_IN.test(context) && !SIGN_UP.test(context) ? 'c' : 'n';
      if (OLD.test(w)) return 'c';
      return NEW.test(w) ? 'n' : '?';
    };
    const roles = pass.map(role);
    pass.forEach((i, index) => {
      if (roles[index] !== '?') return;
      if (pass.length === 1) roles[index] = SIGN_UP.test(context) && !SIGN_IN.test(context) ? 'n' : 'c';
      else if (roles.includes('c')) roles[index] = 'n';
      else if (pass.length > 2) roles[index] = index === 0 ? 'c' : 'n';
      else {
        const other = pass[1 - index];
        // « mot de passe » puis « nouveau » : l'actuel ; puis « confirmer » : une inscription.
        roles[index] = index === 0 && roles[1] === 'n' && !CONFIRM.test(words(other)) ? 'c' : 'n';
      }
    });
    const current = pass.find((_, index) => roles[index] === 'c') || null;
    const fresh = pass.filter((_, index) => roles[index] === 'n');
    let kind = null;
    if (fresh.includes(el)) kind = 'new';
    else if (el === current) kind = 'current';
    else if (el === username && (current || !pass.length)) kind = 'user';
    return { username, current, fresh, kind, passwords: pass };
  };

  // --- Focus : le navigateur montre sa liste sous le champ.
  let anchor = null, shown = false, last = '', quiet = 0, touched = false;
  const place = (el) => {
    const box = el.getBoundingClientRect();
    let x = box.left, y = box.top;
    for (let w = W; w !== top; w = w.parent) {
      const frame = w.frameElement, outer = frame.getBoundingClientRect();
      x += outer.left + frame.clientLeft;
      y += outer.top + frame.clientTop;
    }
    // Zoom à deux doigts.
    const view = top.visualViewport, scale = view ? view.scale : 1;
    x = (x - (view ? view.offsetLeft : 0)) * scale;
    y = (y - (view ? view.offsetTop : 0)) * scale;
    return { x: Math.round(x), y: Math.round(y), w: Math.round(box.width * scale), h: Math.round(box.height * scale) };
  };
  const onScreen = (r) => r.x + r.w > 0 && r.y + r.h > 0 && r.x < top.innerWidth && r.y < top.innerHeight;
  function hide() {
    if (!shown) return;
    shown = false;
    last = '';
    post({ k: 'blur' });
  }
  const show = (el) => {
    if (!on || now() < quiet) return;
    const found = analyse(el);
    if (!found.kind) return hide();
    const box = place(el);
    if (!onScreen(box)) return hide();
    const key = stringify([box, found.kind]);
    if (shown && anchor === el && key === last) return;
    anchor = el;
    shown = true;
    last = key;
    const max = el.maxLength > 0 ? el.maxLength : 0;
    const name = found.kind === 'new' && found.username ? found.username.value.slice(0, 512) : '';
    post({ k: 'focus', f: anchorTo(fill), t: found.kind, p: !!found.current, m: max, u: name, x: box.x, y: box.y, w: box.w, h: box.h });
  };
  const target = (event) => (event.composedPath ? event.composedPath()[0] : event.target);
  const isField = (el) => el && el.tagName === 'INPUT' && (isPassword(el) || isText(el));

  // Tant qu'un champ d'identifiant a le focus, la liste des saisies passées de
  // Chromium se tait : elle recouvrirait celle de TitanFox.
  const quieten = (el) => {
    if (!on || !isField(el) || aside.has(el) || analyse(el).kind !== 'user') return;
    aside.set(el, el.getAttribute('autocomplete'));
    el.setAttribute('autocomplete', 'off');
  };
  const restore = (el) => {
    if (!el || !aside.has(el)) return;
    const before = aside.get(el);
    aside.delete(el);
    if (before === null) el.removeAttribute('autocomplete'); else el.setAttribute('autocomplete', before);
  };
  // Avant le focus : Chromium décide de sa liste au clic.
  D.addEventListener('pointerdown', (event) => quieten(target(event)), true);

  D.addEventListener('focusin', (event) => {
    const el = target(event);
    if (!isField(el)) return;
    quieten(el);
    touched = true;
    show(el);
  }, true);
  D.addEventListener('click', (event) => {
    const el = target(event);
    if (event.isTrusted && isField(el)) show(el);
  }, true);
  D.addEventListener('focusout', (event) => { restore(target(event)); hide(); }, true);
  D.addEventListener('input', (event) => {
    const el = target(event);
    if (!isField(el)) return;
    touched = true;
    if (!event.isTrusted) return;
    // On tape soi-même : la liste s'efface ; champ vidé, elle revient.
    if (el.value) hide(); else show(el);
  }, true);
  let moving = false;
  const moved = () => {
    if (!shown || moving) return;
    moving = true;
    requestAnimationFrame(() => {
      moving = false;
      if (shown && anchor) { if (visible(anchor)) show(anchor); else hide(); }
    });
  };
  W.addEventListener('scroll', moved, true);
  W.addEventListener('resize', moved);
  if (top !== W) top.addEventListener('scroll', moved, true);
  D.addEventListener('visibilitychange', () => { if (D.hidden) hide(); });

  // --- Remplissage, demandé par le navigateur.
  const write = (el, value) => {
    el.focus({ preventScroll: true });
    // Le mutateur d'origine : React et d'autres remplacent celui du champ et
    // ignoreraient la nouvelle valeur.
    setValue.call(el, value);
    const init = { bubbles: true, composed: true, cancelable: false };
    el.dispatchEvent(new KeyboardEvent('keydown', init));
    el.dispatchEvent(new InputEvent('input', { ...init, inputType: 'insertReplacementText' }));
    el.dispatchEvent(new KeyboardEvent('keyup', init));
    el.dispatchEvent(new Event('change', init));
  };
  function fill(data) {
    shown = false;
    // Le focus que ce remplissage déplace ne rouvre pas la liste.
    quiet = now() + 1000;
    if (!anchor || !anchor.isConnected) return;
    const found = analyse(anchor);
    const secret = typeof data.p === 'string' ? data.p : null;
    if (found.kind === 'new') {
      if (secret !== null) for (const el of found.fresh) write(el, secret);
      return;
    }
    if (typeof data.u === 'string' && data.u && found.username && visible(found.username)) write(found.username, data.u);
    if (secret !== null && found.current) write(found.current, secret);
  }

  // --- Envoi : l'identifiant est gardé de côté par le navigateur, qui ne
  // propose de l'enregistrer qu'une fois la connexion apparemment réussie.
  let watch = 0, sent = '', sentAt = 0;
  const submitted = (el, sure) => {
    if (!on || !capture) return;
    const found = analyse(el);
    const name = found.username ? found.username.value.trim() : '';
    const filled = found.fresh.filter((i) => i.value);
    let message, field;
    if (filled.length) {
      if (filled.some((i) => i.value !== filled[0].value)) return;
      field = filled[0];
      message = { k: 'submit', u: name, p: field.value, o: found.current ? found.current.value : '', n: true, s: sure };
    } else if (found.current && found.current.value && !found.fresh.length) {
      field = found.current;
      message = { k: 'submit', u: name, p: field.value, o: '', n: false, s: sure };
    } else if (name && !found.passwords.length && (has(found.username, 'username') || found.username.type === 'email' || USER.test(words(found.username)))) {
      // Première étape d'une connexion en deux temps.
      message = { k: 'user', u: name };
    } else return;
    const key = stringify(message);
    if (key === sent && now() - sentAt < 1000) return;
    sent = key;
    sentAt = now();
    post(message);
    if (!field) return;
    // Application d'une seule page : le formulaire disparaît sans chargement.
    clearInterval(watch);
    const until = now() + (sure ? 60000 : 15000);
    watch = setInterval(() => {
      if (now() > until || !on) return clearInterval(watch);
      const cleared = message.n && field.isConnected && !field.value;
      const gone = !visible(field) && !inputsIn(D).some((i) => i.type === 'password' && visible(i));
      if (!cleared && !gone) return;
      clearInterval(watch);
      sent = '';
      post({ k: 'gone' });
    }, 250);
  };
  W.addEventListener('submit', (event) => { if (touched) submitted(event.target, true); }, true);
  D.addEventListener('keydown', (event) => {
    if (!event.isTrusted) return;
    if (event.key === 'Escape') return hide();
    const el = target(event);
    if (event.key === 'Enter' && isField(el)) { hide(); submitted(el, true); }
  }, true);
  D.addEventListener('click', (event) => {
    if (!event.isTrusted || !touched || !capture) return;
    for (const el of event.composedPath()) {
      if (!el || el.nodeType !== 1) continue;
      if (!el.matches('button, input[type=submit], input[type=button], input[type=image], [role=button], a')) continue;
      const label = [el.textContent, el.value, el.className, el.title, el.getAttribute('aria-label'), el.id].join(' ').slice(0, 200).toLowerCase();
      if (!NOT_SUBMIT.test(label)) submitted(el, false);
      return;
    }
  }, true);

  // Page de connexion encore là après un envoi : le mot de passe était sans
  // doute faux, le navigateur ne proposera pas de l'enregistrer.
  const report = () => {
    if (!on || !capture) return;
    const field = inputsIn(D).find((i) => i.type === 'password' && visible(i));
    if (field && analyse(field).current) post({ k: 'login' });
  };
  const loaded = () => { setTimeout(report, 300); setTimeout(report, 1000); };
  if (D.readyState === 'loading') D.addEventListener('DOMContentLoaded', loaded); else loaded();
})

// Notifications des sites : l'API « Notification », pour les moteurs qui ne
// l'ont pas (WebView d'Android, WebKit dans une application).
//
// Le script ne montre rien lui-même : il demande au navigateur, qui vérifie
// l'autorisation du site avec l'origine donnée par le moteur. La page peut
// imiter ces messages ou ces réponses ; elle n'y gagne rien, puisque la
// décision n'est pas prise ici. Côté Rust : `notifications.rs`.
//
// Limite assumée : les notifications n'existent que tant que la page est
// ouverte. Pas de « push », et un service worker ne peut pas en montrer
// lui-même : seul `registration.showNotification()` appelé par la page marche.
// Le clic sur une telle notification ramène à l'onglet, sans l'événement
// `notificationclick` du service worker, que rien ne permet d'y envoyer.
//
// --- Messages de la page au navigateur : « __tf_notify: » + JSON -------------
//   {"k":"ask"}                  la page demande l'autorisation
//   {"k":"show", "i":numéro, "t":titre, "b":texte, "g":étiquette, "c":icône,
//    "s":silencieuse, "r":la signaler de nouveau, "q":la garder affichée}
//        "g" : une notification de même étiquette (et du même site) est
//              remplacée, sans nouveau son sauf si "r" est vrai ; vide : aucune.
//        "c" : adresse http(s) ou data:, vide si absente ; facultative, le
//              navigateur peut montrer l'icône du site à la place.
//   {"k":"close", "i":numéro}    la page ferme la sienne
// Les numéros sont propres au document et ne se répètent pas de l'un à l'autre.
//
// --- Réponses du navigateur (scripts évalués dans la page) -------------------
//   __tfNotifications.permission("granted" | "denied" | "default")
//        réponse à « ask », ou décision changée dans les réglages
//   __tfNotifications.event(numéro, "show" | "click" | "close" | "error")
(function (decision) {
  'use strict';
  const W = window;
  // Comme Chrome : pas en http (sauf sur l'appareil lui-même).
  if (!W.isSecureContext || W.__tfNotifications || !/^https?:$/.test(location.protocol)) return;
  if (W.top !== W) {
    // Cadre de la même origine : la même API, celle de la page. Un cadre
    // d'un autre site ne peut rien demander, comme dans Chrome.
    try {
      if (W.top.location.origin === location.origin && W.top.__tfNotifications) W.top.__tfNotifications.share(W);
    } catch (_) {}
    return;
  }

  const stringify = JSON.stringify, clone = W.structuredClone;
  const send = (message) => { try { W.ipc.postMessage('__tf_notify:' + stringify(message)); } catch (_) {} };
  const define = (target, name, value) => Object.defineProperty(target, name, { value, writable: true, configurable: true });

  let state = decision;
  // Notifications affichées, par numéro.
  const live = new Map();
  // Départ au hasard : un clic sur une notification d'une page précédente ne
  // désigne pas une notification de celle-ci.
  let serial = Math.floor(Math.random() * 2 ** 40);
  let waiting = [];

  const text = (value, max) => String(value === undefined || value === null ? '' : value).slice(0, max);
  const address = (value) => {
    if (value === undefined || value === null || value === '') return '';
    try {
      const url = new URL(value, document.baseURI).href;
      return /^(https?|data):/.test(url) && url.length <= 32768 ? url : '';
    } catch (_) { return ''; }
  };

  // État interne : hors de portée des propriétés que la page peut redéfinir.
  const inner = new WeakMap();
  let building = false;

  class Notification extends EventTarget {
    constructor(title, options) {
      super();
      if (!building) {
        if (!arguments.length) throw new TypeError("Failed to construct 'Notification': 1 argument required, but only 0 present.");
        if (options && options.actions && options.actions.length) {
          throw new TypeError("Failed to construct 'Notification': Actions are only supported for persistent notifications shown using ServiceWorkerRegistration.showNotification().");
        }
      }
      setUp(this, title, options, building);
      if (building) return;
      if (state === 'granted') display(this);
      // Plus tard : la page n'a pas encore posé son `onerror`.
      else setTimeout(() => fire(this, 'error'));
    }
    static get permission() { return state; }
    static get maxActions() { return 0; }
    static requestPermission(callback) {
      const answer = state !== 'default' ? Promise.resolve(state) : new Promise((resolve) => {
        waiting.push(resolve);
        // Une seule question pour plusieurs demandes à la fois.
        if (waiting.length === 1) send({ k: 'ask' });
      });
      if (typeof callback === 'function') answer.then((result) => callback(result));
      return answer;
    }
    close() {
      const mine = inner.get(this);
      if (!mine || live.get(mine.id) !== this) return;
      send({ k: 'close', i: mine.id });
      ended(this);
    }
  }
  define(Notification.prototype, Symbol.toStringTag, 'Notification');

  function setUp(note, title, options, persistent) {
    const o = options || {};
    if (o.silent && o.vibrate) throw new TypeError("Failed to construct 'Notification': Silent notifications must not specify vibration patterns.");
    if (o.renotify && !o.tag) throw new TypeError("Failed to construct 'Notification': Notifications which set the renotify flag must specify a non-empty tag.");
    let data = null;
    // Une copie, comme le veut la norme ; ce qui ne se copie pas est refusé.
    if (o.data !== undefined && o.data !== null) data = clone ? clone(o.data) : JSON.parse(stringify(o.data));
    inner.set(note, {
      id: 0,
      persistent,
      handlers: {},
      fields: {
        title: text(title, 1e6), body: text(o.body, 1e6), tag: text(o.tag, 1e6), lang: text(o.lang, 64),
        dir: ['ltr', 'rtl'].includes(o.dir) ? o.dir : 'auto', icon: address(o.icon), image: address(o.image), badge: address(o.badge),
        data, silent: o.silent === undefined || o.silent === null ? null : !!o.silent, renotify: !!o.renotify,
        requireInteraction: !!o.requireInteraction, timestamp: Number(o.timestamp) || Date.now(),
        vibrate: [], actions: Object.freeze([]),
      },
    });
  }
  for (const name of ['title', 'body', 'tag', 'lang', 'dir', 'icon', 'image', 'badge', 'data', 'silent', 'renotify', 'requireInteraction', 'timestamp', 'vibrate', 'actions']) {
    Object.defineProperty(Notification.prototype, name, { get() { return inner.get(this).fields[name]; }, enumerable: true, configurable: true });
  }
  // `onclick`… : un seul écouteur par nom, à la place où il a été posé.
  for (const type of ['click', 'show', 'error', 'close']) {
    Object.defineProperty(Notification.prototype, 'on' + type, {
      get() { const h = inner.get(this).handlers[type]; return h ? h.fn : null; },
      set(fn) {
        const handlers = inner.get(this).handlers;
        if (typeof fn !== 'function') { if (handlers[type]) handlers[type].fn = null; return; }
        if (handlers[type]) { handlers[type].fn = fn; return; }
        const slot = handlers[type] = { fn };
        this.addEventListener(type, (event) => { if (slot.fn && slot.fn.call(this, event) === false) event.preventDefault(); });
      },
      enumerable: true,
      configurable: true,
    });
  }

  const fire = (note, type) => note.dispatchEvent(new Event(type, { cancelable: type === 'click' }));
  function ended(note) {
    live.delete(inner.get(note).id);
    // Plus tard, comme dans Chrome : `close()` rend d'abord la main.
    if (!inner.get(note).persistent) setTimeout(() => fire(note, 'close'));
  }
  function display(note) {
    const mine = inner.get(note), f = mine.fields;
    if (f.tag) for (const other of [...live.values()]) if (inner.get(other).fields.tag === f.tag) ended(other);
    mine.id = ++serial;
    live.set(mine.id, note);
    // Une page qui en crée sans fin ne remplit pas la mémoire.
    if (live.size > 200) live.delete(live.keys().next().value);
    send({
      k: 'show', i: mine.id, t: text(f.title, 300), b: text(f.body, 2000), g: text(f.tag, 300), c: f.icon,
      s: !!f.silent, r: f.renotify, q: f.requireInteraction,
    });
  }

  // --- Service worker : la page montre une notification par son inscription.
  // Beaucoup de sites passent par là, Chrome pour Android n'acceptant pas
  // `new Notification()`.
  const registration = W.ServiceWorkerRegistration && W.ServiceWorkerRegistration.prototype;
  if (registration) {
    define(registration, 'showNotification', function showNotification(title, options) {
      return new Promise((resolve, reject) => {
        if (!arguments.length) throw new TypeError("Failed to execute 'showNotification' on 'ServiceWorkerRegistration': 1 argument required, but only 0 present.");
        if (state !== 'granted') return reject(new TypeError("Failed to execute 'showNotification' on 'ServiceWorkerRegistration': No notification permission has been granted for this origin."));
        building = true;
        let note;
        try { note = new Notification(title, options); } finally { building = false; }
        display(note);
        resolve();
      });
    });
    define(registration, 'getNotifications', function getNotifications(filter) {
      const tag = filter && filter.tag ? String(filter.tag) : '';
      return Promise.resolve([...live.values()].filter((n) => inner.get(n).persistent && (!tag || inner.get(n).fields.tag === tag)));
    });
  }

  // --- navigator.permissions : la même réponse que Notification.permission.
  const watchers = [];
  const permissions = W.Permissions && W.Permissions.prototype;
  if (permissions && permissions.query) {
    const query = permissions.query;
    define(permissions, 'query', function (descriptor) {
      if (!descriptor || descriptor.name !== 'notifications') return query.apply(this, arguments);
      const status = new EventTarget();
      if (W.PermissionStatus) Object.setPrototypeOf(status, W.PermissionStatus.prototype);
      let handler = null;
      Object.defineProperties(status, {
        name: { get: () => 'notifications' },
        state: { get: () => (state === 'default' ? 'prompt' : state) },
        onchange: { get: () => handler, set: (fn) => { handler = typeof fn === 'function' ? fn : null; } },
      });
      status.addEventListener('change', (event) => { if (handler) handler.call(status, event); });
      if (watchers.length < 50) watchers.push(status);
      return Promise.resolve(status);
    });
  }

  const share = (target) => {
    define(target, 'Notification', Notification);
    const frame = target.ServiceWorkerRegistration && target.ServiceWorkerRegistration.prototype;
    if (frame && registration && frame !== registration) {
      define(frame, 'showNotification', registration.showNotification);
      define(frame, 'getNotifications', registration.getNotifications);
    }
  };
  share(W);

  define(W, '__tfNotifications', Object.freeze({
    share,
    permission(next) {
      if (!['granted', 'denied', 'default'].includes(next)) return;
      const changed = next !== state;
      state = next;
      const answers = waiting;
      waiting = [];
      for (const resolve of answers) resolve(state);
      if (changed) for (const status of watchers) status.dispatchEvent(new Event('change'));
    },
    event(id, type) {
      const note = live.get(id);
      if (!note) return;
      if (type === 'close') return ended(note);
      if (type === 'error') live.delete(id);
      if (type === 'click') {
        // Le navigateur a déjà ramené l'onglet au premier plan ; la
        // notification touchée disparaît.
        live.delete(id);
        if (inner.get(note).persistent) return;
        fire(note, 'click');
        fire(note, 'close');
        return;
      }
      if (!inner.get(note).persistent) fire(note, type);
    },
  }));
})

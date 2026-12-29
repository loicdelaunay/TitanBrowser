// Position : `navigator.geolocation`, pour WebKit sous macOS, qui ne la donne
// pas aux pages d'une application avant macOS 27.
//
// Le script ne sait rien lui-même : il demande au navigateur, qui vérifie
// l'autorisation du site avec l'origine donnée par le moteur. Côté Rust :
// `geolocation.rs`.
//
// --- Messages de la page au navigateur : « __tf_geo: » + JSON ----------------
//   {"k":"get",   "i":numéro, "h":précise}   une seule position
//   {"k":"watch", "i":numéro, "h":précise}   suivre la position
//   {"k":"stop",  "i":numéro}                ne plus la suivre, ou renoncer
// --- Réponses du navigateur (scripts évalués dans la page) -------------------
//   __tfGeolocation.position({"i":[numéros], "t":date, "c":{coordonnées}})
//   __tfGeolocation.error([numéros], code)   1 : refusée, 2 : introuvable
(function () {
  'use strict';
  const W = window;
  if (!W.isSecureContext || W.__tfGeolocation || !W.Geolocation || !/^https?:$/.test(location.protocol)) return;
  const MESSAGES = { 1: "L'utilisateur a refusé.", 2: 'Position introuvable.', 3: 'Délai dépassé.' };
  function problem(code) {
    return Object.create(W.GeolocationPositionError ? W.GeolocationPositionError.prototype : Object.prototype, {
      code: { value: code, enumerable: true }, message: { value: MESSAGES[code], enumerable: true },
    });
  }
  const proto = W.Geolocation.prototype;
  const replace = (api) => {
    for (const name of ['getCurrentPosition', 'watchPosition', 'clearWatch']) {
      Object.defineProperty(proto, name, { value: api[name], writable: true, configurable: true, enumerable: true });
    }
  };
  if (W.top !== W) {
    // Cadre de la même origine : la position de la page. Un cadre d'un autre
    // site n'a rien, comme dans Chrome sans accord de la page.
    let shared = null;
    try { if (W.top.location.origin === location.origin) shared = W.top.__tfGeolocation; } catch (_) {}
    replace(shared ? shared.api : {
      getCurrentPosition(_, failed) { if (failed) setTimeout(() => failed(problem(1)), 0); },
      watchPosition(_, failed) { if (failed) setTimeout(() => failed(problem(1)), 0); return 0; },
      clearWatch() {},
    });
    return;
  }

  const send = (message) => { try { W.ipc.postMessage('__tf_geo:' + JSON.stringify(message)); } catch (_) {} };
  const live = new Map();
  let serial = 0, last = null;
  const call = (work, value) => { try { work(value); } catch (error) { setTimeout(() => { throw error; }, 0); } };
  const position = (raw) => {
    const names = ['latitude', 'longitude', 'accuracy', 'altitude', 'altitudeAccuracy', 'heading', 'speed'];
    const build = (kind, values) => {
      const properties = { toJSON: { value: () => values } };
      for (const name of Object.keys(values)) properties[name] = { value: values[name], enumerable: true };
      return Object.create(kind ? kind.prototype : Object.prototype, properties);
    };
    const coords = {};
    for (const name of names) coords[name] = typeof raw.c[name] === 'number' ? raw.c[name] : null;
    return build(W.GeolocationPosition, { coords: build(W.GeolocationCoordinates, coords), timestamp: raw.t });
  };
  const fail = (id, code) => {
    const entry = live.get(id);
    if (!entry) return;
    clearTimeout(entry.timer);
    if (!entry.watch || code === 1) live.delete(id);
    if (entry.failed) call(entry.failed, problem(code));
  };
  const ask = (watch, found, failed, options) => {
    if (typeof found !== 'function') throw new TypeError('Une fonction est attendue.');
    const { enableHighAccuracy = false, timeout = Infinity, maximumAge = 0 } = options || {};
    // Une position assez récente suffit : pas de nouvelle mesure.
    if (!watch && last && maximumAge > 0 && Date.now() - last.timestamp <= maximumAge) {
      const known = last;
      setTimeout(() => call(found, known), 0);
      return 0;
    }
    const id = ++serial;
    const entry = { watch, found, failed, timer: 0 };
    live.set(id, entry);
    // Le délai court aussi pendant la question à l'utilisateur ; au moins
    // 30 s, le temps de lui répondre.
    if (Number.isFinite(timeout)) {
      entry.timer = setTimeout(() => { if (!watch) send({ k: 'stop', i: id }); fail(id, 3); }, Math.max(30000, timeout));
    }
    send({ k: watch ? 'watch' : 'get', i: id, h: !!enableHighAccuracy });
    return id;
  };
  const api = {
    getCurrentPosition(found, failed, options) { ask(false, found, failed, options); },
    watchPosition(found, failed, options) { return ask(true, found, failed, options); },
    clearWatch(id) { if (live.delete(id)) send({ k: 'stop', i: id }); },
  };
  replace(api);
  Object.defineProperty(W, '__tfGeolocation', { value: Object.freeze({
    api,
    position(raw) {
      last = position(raw);
      for (const id of raw.i) {
        const entry = live.get(id);
        if (!entry) continue;
        clearTimeout(entry.timer);
        if (!entry.watch) live.delete(id);
        call(entry.found, last);
      }
    },
    error(ids, code) { for (const id of ids) fail(id, code); },
  }) });
})();

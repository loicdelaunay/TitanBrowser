// Fonctions de Greasemonkey et Tampermonkey pour les scripts utilisateur,
// faites avec l'objet `titan` des addons (voir `src/userscript.rs`).
// Les trois marques en majuscules sont remplacées à l'installation.
return (async () => {
  const GM_info = __INFO__;
  // Les fonctions « GM_ » répondent tout de suite : leurs valeurs sont lues
  // avant de lancer le script. Celles de « GM. » les lisent à la demande.
  const stored = __STORED__ ? await titan.storage.all().catch(() => ({})) : {};
  const copy = (value) => (value === undefined ? undefined : JSON.parse(JSON.stringify(value)));
  const known = (values, key) => Object.prototype.hasOwnProperty.call(values, key);
  const save = (key, value) => { titan.storage.set(key, value).catch((error) => titan.log('valeur non gardée :', error.message)); };

  const GM_getValue = (key, fallback) => (known(stored, key) ? copy(stored[key]) : fallback);
  const GM_setValue = (key, value) => { stored[key] = copy(value === undefined ? null : value); save(key, stored[key]); };
  const GM_deleteValue = (key) => { delete stored[key]; titan.storage.remove(key).catch(() => {}); };
  const GM_listValues = () => Object.keys(stored);
  const GM_addStyle = (text) => titan.css(String(text));
  const GM_log = (...args) => titan.log(...args);

  // Requête faite par TitanFox : domaines de « @connect » seulement, en
  // https, sans les cookies de l'utilisateur, réponse en texte.
  const GM_xmlhttpRequest = (details) => {
    let over = false;
    const finish = (name, response) => {
      if (over) return;
      over = true;
      for (const one of [name, 'onloadend']) if (typeof details[one] === 'function') details[one](response);
    };
    const empty = { readyState: 4, status: 0, statusText: '', responseHeaders: '', responseText: '', response: null, finalUrl: '', context: details.context };
    if (details.responseType && !['', 'text', 'json'].includes(details.responseType)) {
      setTimeout(() => finish('onerror', { ...empty, error: `responseType « ${details.responseType} » non pris en charge` }));
      return { abort() {} };
    }
    if (details.timeout > 0) setTimeout(() => finish('ontimeout', empty), details.timeout);
    titan.fetch(new URL(details.url, location.href).href, { method: details.method || 'GET', headers: details.headers, body: details.data === undefined || details.data === null ? null : String(details.data) })
      .then(async (answer) => {
        const text = await answer.text();
        let response = text;
        if (details.responseType === 'json') { try { response = JSON.parse(text); } catch (_) { response = null; } }
        const done = { ...empty, status: answer.status, responseText: text, response, finalUrl: answer.url };
        if (!over && typeof details.onreadystatechange === 'function') details.onreadystatechange(done);
        finish('onload', done);
      })
      .catch((error) => { titan.log('requête refusée ou sans réponse :', error.message); finish('onerror', { ...empty, error: error.message }); });
    return { abort() { finish('onabort', empty); } };
  };

  const GM = Object.freeze({
    info: GM_info,
    log: GM_log,
    addStyle: async (text) => GM_addStyle(text),
    getValue: async (key, fallback) => { const all = await titan.storage.all(); return known(all, key) ? all[key] : fallback; },
    setValue: async (key, value) => { stored[key] = copy(value === undefined ? null : value); await titan.storage.set(key, stored[key]); },
    deleteValue: async (key) => { delete stored[key]; await titan.storage.remove(key); },
    listValues: async () => Object.keys(await titan.storage.all()),
    xmlHttpRequest: (details) => new Promise((resolve, reject) => {
      const relay = (name, then) => (response) => { if (typeof details[name] === 'function') details[name](response); then(response); };
      GM_xmlhttpRequest({ ...details, onload: relay('onload', resolve), onerror: relay('onerror', reject), ontimeout: relay('ontimeout', reject), onabort: relay('onabort', reject) });
    }),
  });
  // Le script tourne dans la page, comme tout addon.
  const unsafeWindow = window;

  // Portée à part : le script peut redéfinir tous ces noms ; `this` est la page.
  return (function () {
/* __SCRIPT__ */
  }).call(window);
})();

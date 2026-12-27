/* titanfox-compat : ajouté par TitanFox avant le code des extensions, sur Mac. */
(() => {
  // Nouveauté de Chrome 134 que WebKit n'a pas encore. Sans elle, Bitwarden
  // ne propose jamais le mot de passe.
  for (const name of ["dispose", "asyncDispose"]) {
    if (!Symbol[name]) Object.defineProperty(Symbol, name, { value: Symbol("Symbol." + name) });
  }
  // La suite ne concerne que le fond de l'extension (service worker).
  if (typeof ServiceWorkerGlobalScope === "undefined" || !(globalThis instanceof ServiceWorkerGlobalScope)) return;

  // Fenêtres de l'extension : absentes d'un service worker dans Chrome. WebKit
  // les donne, puis plante dès que le fond y touche (Bitwarden, toutes les dix
  // secondes). Ses objets ne se modifient pas : une enveloppe cache les deux
  // fonctions, et passe tout le reste.
  const hidden = ["getViews", "getBackgroundPage"];
  const wrap = (api, get) =>
    new Proxy({}, {
      get: (_, key) => get(key),
      set: (_, key, value) => Reflect.set(api, key, value),
      has: (_, key) => key in api && get(key) !== undefined,
    });
  // `browser` reste tel quel : WebKit le retrouve par son nom dans la page pour
  // livrer les messages et les événements ; enveloppé, plus rien n'arrive.
  const { chrome } = globalThis;
  const extension = chrome?.extension;
  if (extension && hidden.some((key) => key in extension)) {
    const safe = wrap(extension, (key) => {
      if (hidden.includes(key)) return undefined;
      const value = extension[key];
      return typeof value === "function" ? value.bind(extension) : value;
    });
    globalThis.chrome = wrap(chrome, (key) => (key === "extension" ? safe : chrome[key]));
  }

  // WebKit exécute ce fond sur le fil principal, et un WebSocket ouvert depuis
  // un service worker attend ce même fil : il se fige pour toujours, avec
  // toutes les pages de l'extension. Le serveur est donc donné pour
  // injoignable, ce que les extensions savent gérer.
  class WebSocket extends EventTarget {
    #state = 0;
    constructor(url) {
      super();
      this.url = String(new URL(url, location.href));
      this.binaryType = "blob";
      this.bufferedAmount = 0;
      this.protocol = this.extensions = "";
      this.onopen = this.onmessage = this.onerror = this.onclose = null;
      setTimeout(() => this.#end(), 50);
    }
    get readyState() {
      return this.#state;
    }
    #end() {
      if (this.#state === 3) return;
      this.#state = 3;
      for (const event of [new Event("error"), new CloseEvent("close", { code: 1006 })]) {
        this["on" + event.type]?.(event);
        this.dispatchEvent(event);
      }
    }
    send() {
      if (this.#state === 0) throw new DOMException("Connexion pas encore ouverte", "InvalidStateError");
    }
    close() {
      if (this.#state === 0) this.#state = 2;
    }
  }
  ["CONNECTING", "OPEN", "CLOSING", "CLOSED"].forEach((name, value) => {
    for (const target of [WebSocket, WebSocket.prototype]) Object.defineProperty(target, name, { value });
  });
  globalThis.WebSocket = WebSocket;
})();

/* titanfox-compat : ajouté par TitanFox avant le code des extensions, sur Mac. */
(() => {
  // Nouveauté de Chrome 134 que WebKit n'a pas encore. Sans elle, Bitwarden
  // ne propose jamais le mot de passe.
  for (const name of ["dispose", "asyncDispose"]) {
    if (!Symbol[name]) Object.defineProperty(Symbol, name, { value: Symbol("Symbol." + name) });
  }
  // Scripts de contenu : ils n'ont presque rien de `chrome`.
  if (!/^(webkit|chrome)-extension:$/.test(location.protocol)) return;
  const worker = typeof ServiceWorkerGlobalScope !== "undefined" && globalThis instanceof ServiceWorkerGlobalScope;

  // Listes de valeurs de Chrome, absentes de WebKit : Bitwarden s'arrête à
  // `chrome.scripting.ExecutionWorld.ISOLATED`, et ne propose plus rien dans
  // les champs des sites. Nom de chaque valeur : en majuscules.
  const lists = {
    contextMenus: {
      ContextType: "all page frame selection link editable image video audio launcher browser_action page_action action tab",
      ItemType: "normal checkbox radio separator",
    },
    declarativeNetRequest: {
      DomainType: "firstParty thirdParty",
      HeaderOperation: "append set remove",
      RequestMethod: "connect delete get head options patch post put other",
      ResourceType:
        "main_frame sub_frame stylesheet script image font object xmlhttprequest ping csp_report media websocket webtransport webbundle other",
      RuleActionType: "block redirect allow upgradeScheme modifyHeaders allowAllRequests",
    },
    idle: { IdleState: "active idle locked" },
    notifications: { PermissionLevel: "granted denied", TemplateType: "basic image list progress" },
    runtime: {
      ContextType: "TAB POPUP BACKGROUND OFFSCREEN_DOCUMENT SIDE_PANEL DEVELOPER_TOOLS",
      OnInstalledReason: "install update chrome_update shared_module_update",
      PlatformArch: "arm arm64 x86-32 x86-64 mips mips64 riscv64",
      PlatformOs: "mac win android cros linux openbsd",
    },
    scripting: { ExecutionWorld: "ISOLATED MAIN", StyleOrigin: "AUTHOR USER" },
    storage: { AccessLevel: "TRUSTED_CONTEXTS TRUSTED_AND_UNTRUSTED_CONTEXTS" },
    tabs: { MutedInfoReason: "user capture extension", TabStatus: "unloaded loading complete", WindowType: "normal popup panel app devtools" },
    windows: {
      CreateType: "normal popup panel",
      WindowState: "normal minimized maximized fullscreen locked-fullscreen",
      WindowType: "normal popup panel app devtools",
    },
  };
  const named = (values) =>
    Object.freeze(Object.fromEntries(values.split(" ").map((value) => [value.replace(/([a-z])([A-Z])/g, "$1_$2").replaceAll("-", "_").toUpperCase(), value])));

  // Fenêtres de l'extension : absentes d'un service worker dans Chrome. WebKit
  // les donne, puis plante dès que le fond y touche (Bitwarden, toutes les dix
  // secondes).
  const hidden = { extension: worker ? ["getViews", "getBackgroundPage"] : [] };

  // Les objets de WebKit ne se modifient pas : une enveloppe ajoute ou cache
  // ce qu'il faut, et passe tout le reste.
  const wrap = (api, get) =>
    new Proxy({}, {
      get: (_, key) => get(key),
      set: (_, key, value) => Reflect.set(api, key, value),
      has: (_, key) => get(key) !== undefined || (key in api && !hidden.extension.includes(key)),
    });
  const wrapPart = (part, name) => {
    const added = {};
    for (const [list, values] of Object.entries(lists[name] ?? {})) if (!(list in part)) added[list] = named(values);
    const removed = (hidden[name] ?? []).filter((key) => key in part);
    if (!Object.keys(added).length && !removed.length) return part;
    const methods = new Map();
    return wrap(part, (key) => {
      if (Object.hasOwn(added, key)) return added[key];
      if (removed.includes(key)) return undefined;
      const value = part[key];
      if (typeof value !== "function") return value;
      // Une méthode garde son objet, et reste la même d'un accès à l'autre.
      if (methods.get(key)?.[0] !== value) methods.set(key, [value, value.bind(part)]);
      return methods.get(key)[1];
    });
  };
  // `browser` reste tel quel : WebKit le retrouve par son nom dans la page pour
  // livrer les messages et les événements ; enveloppé, plus rien n'arrive.
  const { chrome } = globalThis;
  if (chrome) {
    const parts = new Map();
    globalThis.chrome = wrap(chrome, (name) => {
      const part = chrome[name];
      if (!part || !(name in lists || name in hidden)) return part;
      if (parts.get(name)?.[0] !== part) parts.set(name, [part, wrapPart(part, name)]);
      return parts.get(name)[1];
    });
  }
  // La suite ne concerne que le fond de l'extension.
  if (!worker) return;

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

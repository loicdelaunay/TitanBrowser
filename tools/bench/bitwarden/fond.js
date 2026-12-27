// Ajouté avant le script de fond d'une copie de Bitwarden (mac-extensions.sh) :
// compte ses messages « natifs », et dit toutes les deux secondes qu'il vit.
{
  const runtime = (globalThis.browser ?? chrome).runtime;
  const start = Date.now();
  // WebAssembly (le chiffrement de Bitwarden en dépend) et règle de sécurité reçue.
  const wasm = () => {
    try {
      new WebAssembly.Module(Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0));
      return "ok";
    } catch (error) {
      return String(error).slice(0, 200);
    }
  };
  let messages = 0;
  try {
    const send = runtime.sendNativeMessage.bind(runtime);
    const counted = (...args) => (messages++, send(...args));
    Object.defineProperty(runtime, "sendNativeMessage", { value: counted, configurable: true });
    if (runtime.sendNativeMessage !== counted) messages = "non comptés";
  } catch (error) {
    messages = String(error);
  }
  // Ce qui se passe dans le fond pour les pages des sites, lu par contenu.js.
  const journal = [];
  const note = (...what) => {
    journal.push([Math.round((Date.now() - start) / 100) / 10, ...what].map((part) => (typeof part === "string" ? part.slice(0, 260) : part)));
    chrome.storage.local.set({ essai_journal: journal.length > 40 ? [...journal.slice(0, 22), ...journal.slice(-16)] : journal });
  };
  note("mondes", JSON.stringify(chrome.scripting?.ExecutionWorld) ?? "absents");
  addEventListener("unhandledrejection", (event) => note("rejet", String(event.reason?.stack ?? event.reason)));
  addEventListener("error", (event) => note("erreur", String(event.error?.stack ?? event.message)));
  const original = console.error;
  console.error = (...args) => (note("console", args.map((arg) => String(arg?.stack ?? arg)).join(" ")), original(...args));
  chrome.runtime.onMessage.addListener((message, sender) => {
    if (!sender.tab?.url?.startsWith("http")) return;
    note("message", message?.command ?? "?", sender.frameId ?? -1);
    if (message?.command !== "essai-contenu") return;
    chrome.scripting
      .executeScript({ target: { tabId: sender.tab.id, frameIds: [sender.frameId] }, files: ["essai-injecte.js"], injectImmediately: true, world: chrome.scripting.ExecutionWorld?.ISOLATED })
      .then((result) => note("injection", JSON.stringify(result) ?? "vide"), (error) => note("injection refusée", String(error)));
  });
  setInterval(() => chrome.storage.local.set({ essai_fond: [Math.round((Date.now() - start) / 1000), messages, wasm(), typeof chrome.extension?.getViews] }), 2000);
}

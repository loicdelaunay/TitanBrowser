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
  setInterval(() => chrome.storage.local.set({ essai_fond: [Math.round((Date.now() - start) / 1000), messages, wasm(), typeof chrome.extension?.getViews] }), 2000);
}

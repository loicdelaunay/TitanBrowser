// Ajouté avant le script de fond d'une copie de Bitwarden (mac-extensions.sh) :
// compte ses messages « natifs », et dit toutes les deux secondes qu'il vit.
{
  const runtime = (globalThis.browser ?? chrome).runtime;
  const start = Date.now();
  let messages = 0;
  try {
    const send = runtime.sendNativeMessage.bind(runtime);
    const counted = (...args) => (messages++, send(...args));
    Object.defineProperty(runtime, "sendNativeMessage", { value: counted, configurable: true });
    if (runtime.sendNativeMessage !== counted) messages = "non comptés";
  } catch (error) {
    messages = String(error);
  }
  setInterval(() => chrome.storage.local.set({ essai_fond: [Math.round((Date.now() - start) / 1000), messages] }), 2000);
}

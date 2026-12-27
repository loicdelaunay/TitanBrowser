// Ajouté à la page de Bitwarden (mac-extensions.sh) : le titre de l'onglet dit
// ce qui est affiché, et combien de temps prend le message « sleep ».
{
  const errors = [];
  const note = (kind, value) => errors.length < 6 && errors.push(`${kind} ${value?.stack ?? value}`.slice(0, 260));
  addEventListener("error", (event) => note("erreur", event.error ?? event.message));
  addEventListener("unhandledrejection", (event) => note("rejet", event.reason));
  const original = console.error;
  console.error = (...args) => (note("console", args.join(" ")), original(...args));
  const start = Date.now();
  let sleep = "attente";
  let status = "attente";
  const runtime = (globalThis.browser ?? chrome).runtime;
  try {
    runtime.sendNativeMessage("com.bitwarden.desktop", { command: "sleep" }, () => (sleep = Date.now() - start));
  } catch (error) {
    sleep = String(error);
  }
  chrome.runtime.sendMessage({ command: "getBiometricsStatusForUser", userId: "11111111-2222-4333-8444-555555555555" }, (reply) => (status = [Date.now() - start, reply ?? "vide"]));
  setInterval(async () => {
    const { essai, essai_messages } = await chrome.storage.local.get(["essai", "essai_messages"]);
    const fields = [...document.querySelectorAll("input")].map((input) => input.type).join();
    const seconds = Math.round((Date.now() - start) / 1000);
    document.title = "ESSAI " + JSON.stringify({ essai, seconds, route: location.hash, champs: fields, sleep, biometrie: status, messages: essai_messages, texte: document.body.innerText.replace(/\s+/g, " ").slice(0, 160), erreurs: errors });
  }, 1000);
}

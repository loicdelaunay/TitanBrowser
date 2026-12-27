// Ajouté avant les scripts de contenu de Bitwarden (mac-extensions.sh) : dit à
// la page de connexion où en est la chaîne qui y amène ses suggestions.
{
  const errors = [];
  addEventListener("error", (event) => errors.push(String(event.error ?? event.message).slice(0, 200)));
  addEventListener("unhandledrejection", (event) => errors.push("rejet " + String(event.reason).slice(0, 200)));
  chrome.runtime.sendMessage({ command: "essai-contenu" }).catch((error) => errors.push("message " + error));
  const received = [];
  chrome.runtime.onMessage.addListener((message) => {
    received.push(message?.command ?? "?");
  });
  setInterval(async () => {
    const { essai_journal, essai_liste, ...rest } = await chrome.storage.local.get(["essai_journal", "essai_liste", "essai_fond", "essai_popup_vu", ...["menu", "menu-button", "menu-list"].map((name) => `essai_cadre_${name}.html`)]);
    const scripts = Object.keys(globalThis).filter((name) => /bitwarden/i.test(name));
    document.documentElement.dataset.essai = JSON.stringify({ dispose: typeof Symbol.dispose, injecte: globalThis.essaiInjecte ?? false, scripts, errors, liste: essai_liste, cadres: rest, recus: received.slice(0, 40), journal: essai_journal });
  }, 1000);
}

// Ajouté aux cadres des suggestions de Bitwarden (mac-extensions.sh) : dit au
// témoin de la page s'ils se chargent, ce qu'ils reçoivent et leurs erreurs.
{
  const name = location.pathname.split("/").pop();
  const start = Date.now();
  const seen = [];
  const note = (...what) => {
    seen.push([Date.now() - start, ...what]);
    chrome.storage.local.set({ [`essai_cadre_${name}`]: seen.slice(0, 25) });
  };
  note("chargé", window === top ? "seul" : "dans un cadre");
  addEventListener("error", (event) => note("erreur", String(event.error?.stack ?? event.message ?? event.target?.src).slice(0, 220)), true);
  addEventListener("unhandledrejection", (event) => note("rejet", String(event.reason?.stack ?? event.reason).slice(0, 220)));
  addEventListener("message", (event) => note("message", event.origin, event.data?.command ?? typeof event.data));
  addEventListener("load", () => note("fini", document.body.innerText.slice(0, 80)));
}

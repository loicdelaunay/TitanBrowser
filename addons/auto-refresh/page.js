const { el, button, panel, close, status, watch, pageKey } = titan.tools;
const slot = 'titanfox:auto-refresh';
let state, due, dirty = false, finished, generation = 0;
function stop() {
  generation++;
  clearTimeout(finished);
  state = null;
  status();
}
function schedule(value) {
  state = value;
  due = Date.now() + titan.settings.get('delay') * 1000;
  status('Recherche en cours', 1);
}
titan.commands.on('stop', () => { stop(); titan.browser.toast('Recherche arrêtée'); });
titan.commands.on('start', () => {
  const box = panel('Auto Refresh intelligent');
  const input = el('input', { placeholder: 'Ex. Disponible en magasin', 'aria-label':'Texte à trouver', maxlength:160 });
  box.append('Texte à attendre dans la page', input,
    el('small', { text:'La page sera rechargée. Évitez les formulaires et les pages de paiement.' }),
    button('Démarrer', async () => {
      const query = input.value.trim().toLocaleLowerCase();
      if (!query) return input.focus();
      stop();
      const id = generation;
      const key = await pageKey();
      if (id !== generation) return;
      close();
      schedule({ key, query, count:0 });
    }));
  input.focus();
});
window.addEventListener('input', event => {
  if (!event.target.closest?.('[data-titan-panel]')) dirty = true;
}, true);
titan.onNavigate(stop);
(async () => {
  const id = generation;
  let token;
  try {
    token = sessionStorage.getItem(slot);
    if (!/^[0-9a-f]{32}$/.test(token)) return;
    sessionStorage.removeItem(slot);
  } catch { return; }
  const saved = await titan.storage.get('reload:' + token);
  await titan.storage.remove('reload:' + token);
  const key = await pageKey();
  if (generation !== id) return;
  if (saved?.key === key && typeof saved.query === 'string' && Number.isInteger(saved.count) && saved.count >= 0
      && saved.expires > Date.now() && performance.getEntriesByType('navigation')[0]?.type === 'reload') schedule(saved);
})();
watch(async () => {
  if (!state) return;
  if (document.body.innerText.toLocaleLowerCase().includes(state.query)) {
    stop();
    status('Texte trouvé', 4);
    finished = setTimeout(() => status(), 30000);
    titan.browser.toast('Texte trouvé sur ' + location.hostname);
    return;
  }
  if (dirty || document.activeElement?.matches('input,textarea,[contenteditable]')) return status('Saisie en cours - pause', 0);
  if (Date.now() < due) return;
  if (state.count >= titan.settings.get('max')) {
    stop();
    titan.browser.toast('Limite d’essais atteinte');
    return;
  }
  if (!navigator.onLine) return status('Hors ligne', 0);
  const token = Array.from(crypto.getRandomValues(new Uint8Array(16)), x => x.toString(16).padStart(2,'0')).join('');
  const current = state;
  try {
    await titan.storage.set('reload:' + token, { ...current, count:current.count+1, expires:Date.now()+300000 });
    if (state !== current || dirty) return titan.storage.remove('reload:' + token);
    sessionStorage.setItem(slot, token);
  } catch {
    titan.storage.remove('reload:' + token);
    stop();
    return titan.browser.toast('Stockage indisponible, actualisation arrêtée');
  }
  state = null;
  location.reload();
}, 1000);

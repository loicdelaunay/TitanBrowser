const { el, button, panel, close, status, watch, pageKey } = titan.tools;
const slot = 'titanfox:auto-refresh';
function searching(value,max) {
  titan.tools.show('Recherche en cours',{kind:'search',title:location.hostname,subtitle:'Tentatives · '+value.count+' / '+max,
    progress:value.count/max,follow:{query:value.query,count:value.count}});
}
function result(found) {
  titan.tools.show(found?'Texte trouvé':'Limite atteinte',{kind:'search',color:found?'62dfaf':'ffbd61',progress:1,alert:true});
}
if (titan.initial) {
  const value = titan.initial.follow;
  return titan.tools.observe(doc=>{
    if (doc!==document) doc.querySelectorAll('script,style,template,noscript,[hidden]').forEach(node=>node.remove());
    const content = doc===document ? document.body.innerText : doc.body?.textContent;
    if (content?.toLocaleLowerCase().includes(value.query)) { result(true); return 'done'; }
    if (doc!==document) value.count++;
    if (value.count>=titan.settings.max) { result(false); return 'done'; }
    searching(value,titan.settings.max);
  },titan.settings.delay);
}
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
  searching(value,titan.settings.get('max'));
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
    result(true);
    finished = setTimeout(() => status(), 30000);
    titan.browser.toast('Texte trouvé sur ' + location.hostname);
    return;
  }
  if (dirty || document.activeElement?.matches('input,textarea,[contenteditable]')) return titan.tools.show('Saisie en cours - pause',{kind:'search'});
  searching(state,titan.settings.get('max'));
  if (Date.now() < due) return;
  if (state.count >= titan.settings.get('max')) {
    stop();
    titan.browser.toast('Limite d’essais atteinte');
    return;
  }
  if (!navigator.onLine) return titan.tools.show('Hors ligne',{kind:'search'});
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

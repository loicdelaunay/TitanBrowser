const { status, watch, pick, selector, pageKey } = titan.tools;
const states = [
  [/incident|exception|delivery attempted|tentative de livraison|echec|retard|non livre|not delivered|reprogramm/, 'Incident', 0],
  [/disponible (?:au|en|dans)|pret a etre retire|ready for (?:collection|pickup)|a retirer/, 'À retirer', 4],
  [/\blivre(?:e|s)?\b|^delivered\b|a ete remis|colis retire|remis au destinataire/, 'Livré', 4],
  [/out for delivery|en cours de livraison|livraison aujourd|en livraison|en tournee/, 'En livraison', 3],
  [/en transit|in transit|on the way|en chemin|acheminement|expedie|pris en charge|shipped|en route/, 'En transit', 2],
  [/etiquette creee|label created|preparation|commande recue|order placed|attente de prise en charge/, 'Préparation', 1],
];
const carriers = { laposte:'Colissimo', colissimo:'Colissimo', chronopost:'Chronopost', mondialrelay:'Mondial Relay', ups:'UPS', amazon:'Amazon' };
const carrier = carriers[location.hostname.split('.').at(-2)] || 'Colis';
const labels = '[data-testid*="tracking-status"],[data-testid*="shipment-status"],.tracking-status,.tracking-event.current,.statut-colis,.parcel-status,.ups-track-status,#primaryStatus,#tracking-status,.delivery-box__primary-text,[role="status"],h1,h2';
let path, key, last, generation = 0;
if (titan.initial) {
  ({path,last} = titan.initial.follow);
  key = 'background';
  return titan.tools.observe(read);
}
async function load() {
  const id = ++generation;
  key = path = last = null;
  const k = await pageKey();
  const saved = await titan.storage.get(k);
  if (id !== generation) return;
  key = k;
  path = saved?.path;
  last = saved?.last;
  read();
}
function read(doc = document) {
  if (!key || path === false) return;
  if (!path && !/track|suivi|colis|shipment|progress|livraison|expedition/i.test(location.pathname + location.search + location.hash)) return;
  for (const node of doc.querySelectorAll(path || labels)) {
    if (doc===document && !node.getClientRects().length) continue;
    const value = node.textContent.normalize('NFD').replace(/\p{M}/gu,'').trim().toLowerCase().replace(/\s+/g,' ');
    if (value.length > 200) continue;
    const state = states.find(([pattern]) => pattern.test(value));
    if (!state) continue;
    const [, label, step] = state;
    const alerts = titan.initial ? titan.settings.alerts : titan.settings.get('alerts');
    titan.tools.show(carrier + ' - ' + label,{title:carrier,subtitle:label,kind:'parcel',color:step?'ffbe51':'ff7272',
      step,alert:alerts && last && last!==label,follow:label==='Livré'?null:{path,last:label}});
    if (titan.initial) {
      last = label;
      return label === 'Livré' ? 'done' : undefined;
    }
    if (last !== label) {
      if (last && titan.settings.get('alerts')) titan.browser.toast(carrier + ' · ' + label);
      last = label;
      titan.storage.set(key, { path, last });
    }
    return;
  }
  if (titan.initial) return false;
  titan.tools.show(path ? 'Statut non reconnu' : '',{kind:'parcel'});
}
titan.commands.on('choose', async () => {
  const node = await pick('Cliquez sur le statut actuel de la livraison');
  if (!node || !key) return;
  path = selector(node);
  last = null;
  await titan.storage.set(key, { path });
  read();
});
titan.commands.on('stop', async () => {
  path = false;
  status();
  await titan.storage.set(await pageKey(), { path:false });
});
titan.onNavigate(load);
load();
watch(read, 5000);

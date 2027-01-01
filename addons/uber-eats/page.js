// Ne transmet que des libellés fixes. Aucun identifiant, nom ou lieu ne quitte la page.
const {show,observe} = titan.tools;

const steps = [
  [/commande (?:a ete |est )?annulee|order (?:was |has been )?cancell?ed/, 'Annulée', 0],
  [/commande (?:a ete |est )?livree|livraison terminee|order (?:has been |was )?delivered|^delivered\b/, 'Livrée', 4],
  [/est arrive\b|est a votre porte|devant chez vous|has arrived|at your door|arriving now/, 'À votre porte', 3],
  [/en route|en chemin|en cours de livraison|arrive bientot|a recupere votre commande|on (?:the|their|its) way|picked up your order|arriving soon/, 'En route', 3],
  [/attend (?:votre|la) commande|en attente de retrait|waiting (?:for|at)|picking up/, 'Retrait en cours', 2],
  [/preparation|prepare (?:votre|la) commande|preparing|being prepared/, 'En préparation', 2],
  [/commande (?:a ete )?(?:confirmee|recue|acceptee)|confirmation de votre commande|order (?:received|placed|confirmed)|confirming your order/, 'Commandée', 1],
];

function readStep(doc = document) {
  const labels = doc.querySelectorAll('h1,h2,[role="heading"],[role="status"],[aria-live="polite"],[data-testid*="order-status"]');
  for (const label of [...labels, doc.querySelector('title')]) {
    if (!label || (label.tagName !== 'TITLE' && ((doc === document && !label.getClientRects().length) || label.closest('[hidden],[aria-hidden="true"]')))) continue;
    const text = label.textContent.trim();
    if (text.length > 180) continue;
    const plain = text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().replace(/\s+/g, ' ');
    const step = steps.find(([pattern]) => pattern.test(plain));
    if (step) return step;
  }
}

function delivery(label,step,alert) {
  show(label,{kind:'truck',title:label,subtitle:'Commande · Préparation · Trajet · Livraison',
    color:step?'53db99':'ff7373',step,alert,follow:step>0 && step<4 ? {} : null});
}
if (titan.initial) {
  let last = titan.initial.label;
  return observe(doc=>{
    const state = readStep(doc);
    if (!state) return false;
    const [,label,step] = state;
    delivery(label,step,last!==label);
    last = label;
    if (!step || step===4) return 'done';
  },30);
}
let previous, pending, heartbeat, dismiss;
function refresh(force = false) {
  const current = readStep();
  if (current === previous && (!force || !current || [0, 4].includes(current[2]))) return;
  clearTimeout(dismiss);
  const changed = !!previous && previous !== current;
  previous = current;
  if (!current) return show();
  const [, label, step] = current;
  delivery(label,step,changed);
  if (step === 0 || step === 4) dismiss = setTimeout(() => show(), 30000);
}

const observer = new MutationObserver(() => {
  if (!pending) pending = setTimeout(() => { pending = null; refresh(); }, 250);
});
function stop() {
  observer.disconnect();
  clearInterval(heartbeat);
  clearTimeout(pending);
  clearTimeout(dismiss);
  if (previous) show();
  previous = pending = null;
}
function start() {
  stop();
  if (!/\/orders\/[^/]+\/?$/.test(location.pathname)) return;
  observer.observe(document.documentElement, {
    subtree: true, childList: true, characterData: true, attributeFilter: ['hidden', 'aria-hidden'],
  });
  heartbeat = setInterval(() => refresh(true), 30000);
  refresh();
}
titan.onNavigate(start);
window.addEventListener('pagehide', stop);
window.addEventListener('pageshow', event => { if (event.persisted) start(); });
start();

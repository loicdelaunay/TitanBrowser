// Ne transmet que des libellés fixes. Aucun identifiant, nom ou lieu ne quitte la page.
if (!titan.browser.status) return;

const steps = [
  [/commande (?:a ete |est )?annulee|order (?:was |has been )?cancell?ed/, 'Annulée', 0],
  [/commande (?:a ete |est )?livree|livraison terminee|order (?:has been |was )?delivered|^delivered\b/, 'Livrée', 4],
  [/est arrive\b|est a votre porte|devant chez vous|has arrived|at your door|arriving now/, 'À votre porte', 3],
  [/en route|en chemin|en cours de livraison|arrive bientot|a recupere votre commande|on (?:the|their|its) way|picked up your order|arriving soon/, 'En route', 3],
  [/attend (?:votre|la) commande|en attente de retrait|waiting (?:for|at)|picking up/, 'Retrait en cours', 2],
  [/preparation|prepare (?:votre|la) commande|preparing|being prepared/, 'En préparation', 2],
  [/commande (?:a ete )?(?:confirmee|recue|acceptee)|confirmation de votre commande|order (?:received|placed|confirmed)|confirming your order/, 'Commandée', 1],
];

function readStep() {
  const labels = document.querySelectorAll('h1,h2,[role="heading"],[role="status"],[aria-live="polite"],[data-testid*="order-status"]');
  for (const label of [...labels, document.querySelector('title')]) {
    if (!label || (label.tagName !== 'TITLE' && (!label.getClientRects().length || label.closest('[aria-hidden="true"]')))) continue;
    const text = label.textContent.trim();
    if (text.length > 180) continue;
    const plain = text.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase().replace(/\s+/g, ' ');
    const step = steps.find(([pattern]) => pattern.test(plain));
    if (step) return step;
  }
}

let previous, pending, heartbeat, dismiss;
function refresh(force = false) {
  const current = readStep();
  if (current === previous && (!force || !current || [0, 4].includes(current[2]))) return;
  clearTimeout(dismiss);
  previous = current;
  if (!current) return titan.browser.status();
  const [, label, step] = current;
  titan.browser.status(label, step);
  if (step === 0 || step === 4) dismiss = setTimeout(() => titan.browser.status(), 30000);
}

const observer = new MutationObserver(() => {
  if (!pending) pending = setTimeout(() => { pending = null; refresh(); }, 250);
});
function stop() {
  observer.disconnect();
  clearInterval(heartbeat);
  clearTimeout(pending);
  clearTimeout(dismiss);
  if (previous) titan.browser.status();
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

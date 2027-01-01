const { pageKey, status, watch, priceBook, amount } = titan.tools;
const { storage, browser } = titan;
let key, seen, last, dirty, refreshed, generation = 0;
const search = () => /^\/recherche(?:\/|$)/.test(location.pathname);
const listing = url => url.match(/\/ad\/[^/]+\/(\d+)/)?.[1];
function results(doc = document) {
  const items = new Map();
  for (const link of doc.querySelectorAll('a[href*="/ad/"]')) {
    const id = listing(link.pathname);
    if (!id || items.has(id)) continue;
    const card = link.closest('article,li,[data-test-id="ad"]') || link;
    const text = card.querySelector('[data-test-id*="price"],[data-qa-id="aditem_price"]')?.textContent ||
      (card.innerText || card.textContent).match(/[\d \u00a0\u202f]+(?:,\d+)?\s*€/)?.[0] || '';
    items.set(id, amount(text)?.value ?? null);
  }
  return items;
}
function summary(label='Recherche suivie', alert=false) {
  const entries = Object.entries(seen).slice(-100);
  titan.tools.show(label,{kind:'search',color:'ff9557',title:'Recherche Leboncoin',badge:entries.length,
    subtitle:'Annonces comparées sur cette page',follow:{seen:Object.fromEntries(entries)},alert});
}
if (titan.initial) {
  if (titan.initial.follow.path) return titan.tools.followPrice();
  seen = titan.initial.follow.seen;
  return titan.tools.observe(scan,Math.max(60,titan.settings.interval || 60));
}
async function scan(doc = document) {
  if (!seen || !search()) return;
  const items = results(doc);
  if (!items.size) return false;
  let added = 0, drops = 0, modified = false;
  const limit = titan.initial ? titan.settings.ceiling : titan.settings.get('ceiling');
  for (const [id, value] of items) {
    if (seen[id] === value || (value == null && id in seen)) continue;
    if (!limit || (value != null && value <= limit)) {
      if (!(id in seen)) added++;
      else if (value < seen[id]) drops++;
    }
    seen[id] = value;
    modified = true;
  }
  if (added || drops) {
    const message = added + (added === 1 ? ' nouveauté' : ' nouveautés') + ' - ' + drops + (drops === 1 ? ' baisse' : ' baisses');
    if (!titan.initial) browser.toast('Leboncoin · ' + message);
    summary(message,true);
  }
  if (modified) {
    seen = Object.fromEntries(Object.entries(seen).slice(-600));
    if (!titan.initial) await storage.set(key, seen);
  }
}
async function product(open) {
  const id = listing(location.pathname);
  const label = document.querySelector('[data-qa-id="adview_price"],[data-test-id="price"],[itemprop="price"]');
  const price = label && amount(label.textContent || label.content || '');
  if (!id || !price) {
    if (open) browser.toast('Prix indisponible sur cette page');
    return;
  }
  if (last === price.value && !open) return;
  last = price.value;
  await priceBook(id, price, open ? document.querySelector('h1')?.textContent || document.title : '',null,titan.tools.selector(label));
}
async function load() {
  const id = ++generation;
  key = seen = last = null;
  dirty = false;
  refreshed = Date.now();
  if (!search()) return product(false);
  const k = 'search:' + await pageKey();
  const saved = await storage.get(k);
  if (id !== generation) return;
  key = k;
  seen = saved;
  if (seen) summary();
}
titan.commands.on('toggle', async () => {
  if (!key || !search()) return browser.toast('Ouvrez une recherche Leboncoin');
  const items = results();
  if (!seen && !items.size) return browser.toast('Attendez les résultats');
  seen = seen ? null : Object.fromEntries(items);
  await storage.set(key, seen);
  if (seen) summary(); else status();
  browser.toast(seen ? 'Recherche suivie' : 'Suivi arrêté');
});
titan.commands.on('history', () => product(true));
window.addEventListener('input', () => { dirty = true; }, true);
titan.onNavigate(load);
load();
watch(async () => {
  if (!search()) return product(false);
  await scan();
  const delay = titan.settings.get('interval');
  if (delay && seen && !dirty && navigator.onLine && Date.now() - refreshed > Math.max(60,delay)*1000) location.reload();
}, 5000);

const { pick, selector, pageKey, watch, status, digest } = titan.tools;
const { storage, browser, settings } = titan;
let rule, next = 0, generation = 0;
async function signature(node) {
  const sources = [...node.querySelectorAll('img,a')];
  if (node.matches('img,a')) sources.unshift(node);
  return digest([node.textContent.replace(/\s+/g,' ').trim(), ...sources.map(n => n.getAttribute('src') || n.getAttribute('href'))].join('\n'));
}
async function load() {
  const id = ++generation;
  rule = null;
  next = 0;
  const key = await pageKey();
  const saved = await storage.get(key);
  if (id === generation && saved) {
    rule = { ...saved, key };
    status('Zone surveillée', 1);
  }
}
titan.commands.on('select', async () => {
  const node = await pick();
  if (!node) return;
  const id = ++generation;
  const key = await pageKey();
  const saved = { path: selector(node), last: await signature(node) };
  await storage.set(key, saved);
  if (id !== generation) return;
  rule = { ...saved, key };
  next = 0;
  status('Zone surveillée', 1);
  browser.toast('Surveillance activée');
});
titan.commands.on('stop', async () => {
  generation++;
  rule = null;
  status();
  await storage.remove(await pageKey());
  browser.toast('Surveillance arrêtée');
});
watch(async () => {
  const current = rule;
  if (!current || Date.now() < next) return;
  next = Date.now() + settings.get('interval') * 1000;
  let doc = document;
  if (settings.get('remote')) {
    try {
      const response = await fetch(location.href, { cache: 'no-store', mode: 'same-origin', redirect: 'error', signal: AbortSignal.timeout(10000) });
      if (!response.ok || !response.headers.get('content-type')?.includes('text/html')) throw Error();
      doc = new DOMParser().parseFromString(await response.text(), 'text/html');
    } catch { if (current === rule) status('Lecture impossible', 0); return; }
  }
  if (current !== rule) return;
  const node = doc.querySelector(current.path);
  if (!node) return status('Zone introuvable', 0);
  const last = await signature(node);
  if (current !== rule) return;
  if (last === current.last) return status('Zone surveillée', 1);
  current.last = last;
  browser.toast('Changement détecté sur ' + location.hostname);
  status('Zone modifiée', 4);
  await storage.set(current.key, { path: current.path, last });
}, 1000);
titan.onNavigate(load);
load();

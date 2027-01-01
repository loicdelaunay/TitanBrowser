const { pick, selector, pageKey, watch, status, digest } = titan.tools;
const { storage, browser, settings } = titan;
let rule, next = 0, generation = 0;
function summary(label, data, alert=false) {
  titan.tools.show(label,{kind:'search',color:alert?'4addac':'8ebcff',title:location.hostname,
    subtitle:label,alert,follow:{path:data.path,last:data.last}});
}
if (titan.initial) {
  const data = titan.initial.follow;
  return titan.tools.observe(async doc=>{
    const node = doc.querySelector(data.path);
    if (!node) return false;
    const last = await signature(node);
    if (last!==data.last) {
      data.last = last;
      summary('Zone modifiée',data,true);
    }
  },settings.interval);
}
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
    summary('Zone surveillée',rule);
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
  summary('Zone surveillée',rule);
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
    } catch { if (current === rule) summary('Lecture impossible',rule); return; }
  }
  if (current !== rule) return;
  const node = doc.querySelector(current.path);
  if (!node) return summary('Zone introuvable',rule);
  const last = await signature(node);
  if (current !== rule) return;
  if (last === current.last) return summary('Zone surveillée',rule);
  current.last = last;
  browser.toast('Changement détecté sur ' + location.hostname);
  summary('Zone modifiée',rule,true);
  await storage.set(current.key, { path: current.path, last });
}, 1000);
titan.onNavigate(load);
load();

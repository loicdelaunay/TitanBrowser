const { pick, selector, pageKey, watch } = titan.tools;
let rules = [], applied = new Map(), key, generation = 0;
function restore() {
  for (const [node, styles] of applied) {
    for (const [property, value, priority] of styles) node.style.setProperty(property, value, priority);
  }
  applied.clear();
}
function apply() {
  for (const [node] of applied) if (!node.isConnected) applied.delete(node);
  for (const { path, hidden, x, y } of [...rules].reverse()) {
    const node = document.querySelector(path);
    if (!node || applied.has(node)) continue;
    const changes = hidden ? { display:'none' } : { translate: x + 'px ' + y + 'px' };
    applied.set(node, Object.keys(changes).map(p => [p, node.style.getPropertyValue(p), node.style.getPropertyPriority(p)]));
    for (const [p,v] of Object.entries(changes)) node.style.setProperty(p, v, 'important');
  }
  const hidden = [...applied.values()].filter(styles=>styles[0][0]==='display').length;
  titan.tools.show(applied.size ? 'Page personnalisée' : '',{kind:'editor',color:'73dec5',
    subtitle:'Masqués · '+hidden+'   Déplacés · '+(applied.size-hidden),badge:applied.size});
}
async function load() {
  const id = ++generation;
  restore();
  key = null;
  rules = [];
  const page = await pageKey();
  const saved = await titan.storage.get(page);
  if (id !== generation) return;
  key = page;
  rules = saved || [];
  apply();
}
async function save() {
  if (!key) return;
  restore();
  apply();
  await titan.storage.set(key, rules.length ? rules : null);
}
function change(node, values) {
  const path = selector(node);
  rules.push({ path, ...values });
  if (rules.length > 100) rules.shift();
  return save();
}
titan.commands.on('hide', async () => {
  const node = await pick('Élément à masquer · Maj pour sélectionner le parent');
  if (node) await change(node, { hidden:true });
});
titan.commands.on('move', async () => {
  const node = await pick('Choisissez l’élément à déplacer');
  if (!node) return;
  const before = node.getBoundingClientRect();
  const path = selector(node);
  const old = rules.findLast(r => r.path === path);
  const start = node.style.getPropertyValue('translate');
  const priority = node.style.getPropertyPriority('translate');
  const controller = new AbortController();
  const options = { signal: controller.signal, capture:true };
  function offset(e) {
    return { x:Math.round(e.clientX - before.left + (old?.x || 0)), y:Math.round(e.clientY - before.top + (old?.y || 0)) };
  }
  function finish() {
    controller.abort();
    off();
    node.style.setProperty('translate', start, priority);
  }
  const off = titan.onNavigate(finish);
  window.addEventListener('pointermove', e => {
    const { x, y } = offset(e);
    node.style.setProperty('translate', x + 'px ' + y + 'px', 'important');
  }, options);
  window.addEventListener('keydown', e => { if (e.key === 'Escape') finish(); }, options);
  window.addEventListener('click', e => {
    e.stopImmediatePropagation();
    e.preventDefault();
    finish();
    change(node, offset(e));
  }, options);
  titan.browser.toast('Cliquez pour déposer · Échap pour annuler');
});
titan.commands.on('undo', () => { rules.pop(); return save(); });
titan.commands.on('reset', () => { rules = []; return save(); });
titan.onNavigate(load);
load();
watch(apply, 1200);

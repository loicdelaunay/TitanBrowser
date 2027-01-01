if (titan.initial) return titan.tools.followPrice();
const { pick, selector, status, amount, pageKey, priceBook, watch } = titan.tools;
let rule, generation = 0, last;
async function read(open = false) {
  if (!rule) {
    if (open) titan.browser.toast('Sélectionnez d’abord un prix');
    return;
  }
  const node = document.querySelector(rule.path);
  const price = node && amount(node.textContent);
  if (!price) {
    last = null;
    return titan.tools.show('Prix introuvable',{subtitle:'Sélectionnez le montant à nouveau.'});
  }
  if (!open && last === price.value + price.unit) return;
  await priceBook(rule.key, price, open ? document.title || location.hostname : '',null,rule.path);
  last = price.value + price.unit;
}
async function load() {
  rule = last = null;
  const id = ++generation;
  const key = await pageKey();
  const path = await titan.storage.get('track:' + key);
  if (id !== generation || !path) return;
  rule = { key, path };
  await read();
}
titan.commands.on('track', async () => {
  const node = await pick('Cliquez uniquement sur le prix à suivre');
  if (!node) return;
  if (!amount(node.textContent)) return titan.browser.toast('Sélectionnez un seul montant');
  generation++;
  const key = await pageKey();
  await titan.storage.set('track:' + key, selector(node));
  rule = { key, path:selector(node) };
  await read(true);
});
titan.commands.on('history', () => read(true));
titan.commands.on('stop', async () => {
  generation++;
  rule = last = null;
  status();
  await titan.storage.remove('track:' + await pageKey());
});
titan.onNavigate(load);
load();
watch(() => read(), 5000);

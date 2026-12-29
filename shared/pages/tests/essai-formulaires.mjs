// Essai du script des adresses et des cartes dans un vrai Chromium, avec la
// vraie lecture des messages (Rust) mais de faux sites : aucun accès au réseau,
// une adresse inventée et des numéros de carte d'essai publics.
//
//   cargo build -p titanfox-pages --example pont_forms && node shared/pages/tests/essai-formulaires.mjs
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { createRequire } from 'node:module';
import path from 'node:path';
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { formPage } from '../../../tools/bench/formulaires.mjs';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const PONT = process.env.PONT || path.join(root, 'target/debug/examples/pont_forms');
let failures = 0;
const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ' : ' + JSON.stringify(detail)}`); if (!ok) failures++; };

// --- Le navigateur, côté Rust ---
const child = spawn(PONT, [], { stdio: ['pipe', 'pipe', 'inherit'] });
const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
const scripts = JSON.parse((await lines.next()).value);
let queue = Promise.resolve();
const ask = (question) => (queue = queue.then(async () => {
  child.stdin.write(JSON.stringify(question) + '\n');
  return JSON.parse((await lines.next()).value);
}));

const browser = await chromium.launch();
const started = Date.now();
// Le vrai script des mots de passe tourne aussi, avant, comme dans TitanFox.
const passwords = fs.readFileSync(path.join(root, 'shared/pages/assets/passwords.js'), 'utf8') + '(true);';

// `sites` : page servie pour chaque adresse (« hôte/chemin »).
async function open(url, sites, script = scripts.script) {
  const context = await browser.newContext({ viewport: { width: 1000, height: 900 } });
  const page = await context.newPage();
  page.on('pageerror', (error) => check('aucune erreur dans la page', false, error.message));
  const messages = [], refused = [];
  await page.exposeBinding('__toHost', async (source, body) => {
    if (!body.startsWith('__tf_form:')) return;
    const { message } = await ask({ body });
    if (!message) return refused.push(body);
    const own = source.frame !== page.mainFrame();
    // Comme le moteur : la page principale dit où est le cadre qui a le focus.
    if (own && message.kind === 'focus') {
      const { place } = await ask({ place: await page.evaluate(scripts.place) ?? '' });
      message.place = place;
    }
    messages.push({ ...message, source: source.frame.url(), frame: own ? source.frame : null });
  });
  await page.addInitScript('window.ipc = Object.freeze({ postMessage: (body) => window.__toHost(body) });');
  await page.addInitScript(passwords);
  await page.addInitScript(script);
  await page.route('**/*', (route) => {
    const address = new URL(route.request().url());
    const body = sites[address.host + address.pathname];
    return body === undefined ? route.abort() : route.fulfill({ body: `<!doctype html><meta charset="utf-8">${body}`, contentType: 'text/html' });
  });
  await page.goto(url);
  const wait = async (kind, since = 0, more = () => true) => {
    for (let i = 0; i < 60; i++) {
      const found = messages.slice(since).find((m) => m.kind === kind && more(m));
      if (found) return found;
      await page.waitForTimeout(50);
    }
    return null;
  };
  const focus = async (selector, frame = page) => { const n = messages.length; await frame.click(selector); return wait('focus', n); };
  const silent = async (selector, frame = page) => { const n = messages.length; await frame.click(selector); await page.waitForTimeout(200); return !messages.slice(n).some((m) => m.kind === 'focus'); };
  // Ce que fait le moteur après un clic dans la liste de TitanFox.
  const fill = async (message, more = {}) => {
    const { script } = await ask({ fill: { origin: new URL(message.source).origin, frame: !!message.frame, field: message.field, tokens: message.tokens, ...more } });
    await (message.frame ?? page).evaluate(script);
  };
  const values = (frame = page) => frame.evaluate(() => Object.fromEntries([...document.querySelectorAll('input,select,textarea')].filter((i) => i.name).map((i) => [i.name, i.value])));
  return { page, messages, refused, wait, focus, silent, fill, values, close: () => context.close() };
}
const same = (what, got, expected) => check(what, Object.entries(expected).every(([key, value]) => got[key] === value), { got, expected });
const input = (name, more = '') => `<p><input name="${name}" ${more}></p>`;

async function complete() {
  const form = `<script>window.seen = []; for (const type of ['input', 'change']) addEventListener(type, (e) => seen.push(type + ' ' + e.target.name), true);</script>
<input type="search" name="q"><form action="/merci">
${input('a', 'autocomplete="shipping given-name"')}${input('b', 'autocomplete="shipping family-name"')}${input('c', 'autocomplete="shipping address-line1"')}
${input('d', 'autocomplete="shipping address-line2"')}${input('e', 'autocomplete="shipping postal-code"')}${input('f', 'autocomplete="shipping address-level2"')}
<select name="g" autocomplete="shipping country"><option value="">Pays</option><option value="BE">Belgique</option><option value="FR">France</option></select>
${input('h', 'type="tel" autocomplete="shipping tel"')}${input('i', 'type="email" autocomplete="email"')}
${input('fa', 'autocomplete="billing given-name"')}${input('fc', 'autocomplete="billing address-line1"')}${input('fe', 'autocomplete="billing postal-code"')}
<button>Payer</button></form>`;
  const t = await open('https://boutique.test/', { 'boutique.test/': form, 'boutique.test/merci': 'Merci' });
  await t.page.waitForTimeout(200);
  check('complet : rien au chargement', t.messages.length === 0, t.messages);
  check('complet : le champ de recherche est ignoré', await t.silent('[name=q]'));
  const focus = await t.focus('[name=c]');
  const box = await t.page.locator('[name=c]').boundingBox();
  check('complet : adresse de livraison seule', focus?.what === 'Address' && focus.tokens.join() === 'given-name,family-name,address-line1,address-line2,postal-code,address-level2,country,tel', focus);
  check('complet : place du champ', Math.abs(focus.rect[0] - box.x) < 2 && Math.abs(focus.rect[1] - box.y) < 2, [focus, box]);
  check('complet : liste de Chromium écartée', await t.page.getAttribute('[name=c]', 'autocomplete') === 'off');
  const before = t.messages.length;
  await t.fill(focus);
  same('complet : rempli, liste du pays comprise, facturation intacte', await t.values(), { a: 'Camille', b: 'Essai', c: '12 rue des Lilas', d: 'Bâtiment B', e: '75011', f: 'Paris', g: 'FR', h: '+33 6 00 00 00 00', i: '', fa: '', fc: '', fe: '' });
  const seen = await t.page.evaluate(() => window.seen);
  check('complet : événements input et change', ['input a', 'change a', 'input g', 'change g'].every((e) => seen.includes(e)), seen);
  await t.page.waitForTimeout(800);
  check('complet : le remplissage ne rouvre pas la liste', !t.messages.slice(before).some((m) => m.kind === 'focus'), t.messages.slice(before));
  check('complet : le champ rempli ne rouvre rien', await t.silent('[name=e]'));
  check('complet : attribut du site rendu', await t.page.getAttribute('[name=c]', 'autocomplete') === 'shipping address-line1');
  // Une autre adresse remplace la première, complément compris.
  await t.page.waitForTimeout(900);
  let n = t.messages.length;
  await t.page.fill('[name=c]', '');
  await t.page.press('[name=c]', 'x');
  await t.page.press('[name=c]', 'Backspace');
  const again = await t.wait('focus', n);
  await t.fill(again, { other: true });
  same('complet : seconde adresse, sans reste de la première', await t.values(), { c: '3 place du Marché', d: '', e: '1000', f: 'Bruxelles', g: 'BE' });
  n = t.messages.length;
  await t.page.click('button');
  // Le clic est annoncé d'abord, puis le vrai envoi.
  const submit = await t.wait('submit', n, (m) => m.sure);
  check('complet : envoi rapporté', submit.address?.line1 === '3 place du Marché' && submit.address.country === 'BE' && submit.card === null, submit);
  await t.close();
}

async function guessed() {
  // Aucun `autocomplete` : libellés français, puis noms anglais composés.
  const french = `<form><label>Nom et prénom <input name="f1"></label><label for="x2">Adresse</label><input id="x2" name="f2"><label>Complément d'adresse<input name="f3"></label>
<label>Code postal<input name="f4" maxlength="5"></label><label>Ville<input name="f5"></label><label>Pays<input name="f6"></label><label>Téléphone<input name="f7"></label><label>Adresse e-mail<input name="f8"></label>
<label>Code promo<input name="f9"></label><label>Date de naissance<input name="f10"></label><label>Commentaire<textarea name="f11"></textarea></label></form>`;
  const english = `<html lang="en"><form><input name="customer[first_name]"><input name="customer[last_name]"><input name="customer[address1]" placeholder="Street address"><input name="customer[company]">
<input name="customer[city]"><input name="customer[zip]"><input name="customer[phone]"><select name="customer[country]"><option>Select…<option value="70">United Kingdom<option value="75">France</select></form>`;
  const contact = '<form><input name="q" placeholder="Rechercher une ville"><input name="email" type="email"><button>S\'inscrire</button></form>';
  const login = '<form><input name="email" type="email" autocomplete="email"><input name="password" type="password"></form>';
  const t = await open('https://exemple.test/', { 'exemple.test/': french, 'exemple.test/en': english, 'exemple.test/lettre': contact, 'exemple.test/connexion': login });
  await t.fill(await t.focus('[name=f2]'));
  same('sans autocomplete : libellés français', await t.values(), { f1: 'Camille Essai', f2: '12 rue des Lilas', f3: 'Bâtiment B', f4: '75011', f5: 'Paris', f6: 'France', f7: '+33 6 00 00 00 00', f8: 'camille@exemple.fr', f9: '', f10: '', f11: '' });
  await t.page.goto('https://exemple.test/en');
  await t.fill(await t.focus('[name="customer[address1]"]'));
  same('sans autocomplete : noms anglais, complément joint à la rue', await t.values(), { 'customer[first_name]': 'Camille', 'customer[last_name]': 'Essai', 'customer[address1]': '12 rue des Lilas, Bâtiment B', 'customer[city]': 'Paris', 'customer[zip]': '75011', 'customer[country]': '75', 'customer[company]': 'TitanFox' });
  await t.page.goto('https://exemple.test/lettre');
  check('lettre d\'information : rien n\'est proposé', await t.silent('[name=email]') && await t.silent('[name=q]'), t.messages);
  await t.page.goto('https://exemple.test/connexion');
  check('connexion : laissée aux mots de passe', await t.silent('[name=email]'), t.messages);
  await t.close();
}

async function hidden() {
  // Pièges : champs qu'on ne voit pas, qui voudraient recevoir la suite.
  const traps = {
    p1: 'style="display:none"', p2: 'style="position:absolute;left:-9999px"', p3: 'style="opacity:0"', p4: 'style="visibility:hidden"',
    p5: 'style="width:1px;height:1px;padding:0;border:0"', p6: 'type="hidden"', p7: 'style="clip-path:inset(50%)"',
    p8: 'style="position:absolute;top:-500px"', p9: 'style="transform:scale(0.01)"', p10: 'style="filter:opacity(0)"', p11: 'aria-hidden="true"', p12: 'readonly',
  };
  const form = `<form>${input('nom', 'autocomplete="name"')}${input('rue', 'autocomplete="address-line1"')}${input('cp', 'autocomplete="postal-code"')}
${Object.entries(traps).map(([name, more]) => `<input name="${name}" ${more} autocomplete="email">`).join('')}
<div style="opacity:0.05"><input name="q1" autocomplete="tel"></div><div style="height:0;overflow:hidden"><input name="q2" autocomplete="tel"></div>
<div style="position:relative;width:300px;height:40px"><input name="q3" autocomplete="tel" style="position:absolute;left:0;top:0;width:200px"><div style="position:absolute;inset:0;background:#fff"></div></div>
<div style="height:60px;overflow:auto"><div style="height:200px"></div><input name="ville" autocomplete="address-level2"></div></form>`;
  const t = await open('https://piege.test/', { 'piege.test/': form });
  const focus = await t.focus('[name=nom]');
  check('pièges : seuls les champs visibles sont annoncés', focus?.tokens.join() === 'name,address-line1,postal-code,address-level2', focus);
  // Même si la page en montre davantage au navigateur, rien n'est écrit dans un champ caché.
  await t.fill(focus, { tokens: ['name', 'address-line1', 'postal-code', 'address-level2', 'email', 'tel'] });
  const values = await t.values();
  check('pièges : champs cachés jamais remplis', [...Object.keys(traps), 'q1', 'q2', 'q3'].every((name) => !values[name]), values);
  same('pièges : les vrais champs le sont, dans un bloc qui défile aussi', values, { nom: 'Camille Essai', cp: '75011', ville: 'Paris' });
  await t.close();
  // Champ rendu invisible entre l'annonce et le remplissage.
  const late = await open('https://piege.test/', { 'piege.test/': `<form>${input('nom', 'autocomplete="name"')}${input('cp', 'autocomplete="postal-code"')}${input('courriel', 'autocomplete="email"')}</form>` });
  const seen = await late.focus('[name=nom]');
  await late.page.evaluate(() => { document.querySelector('[name=courriel]').style.opacity = 0; });
  await late.fill(seen);
  same('pièges : visibilité revérifiée au remplissage', await late.values(), { nom: 'Camille Essai', cp: '75011', courriel: '' });
  await late.close();
}

const months = ['janvier', 'février', 'mars', 'avril', 'mai', 'juin', 'juillet', 'août', 'septembre', 'octobre', 'novembre', 'décembre'];
async function cards() {
  const one = `<form action="/merci">${input('num', 'autocomplete="cc-number" inputmode="numeric"')}${input('exp', 'autocomplete="cc-exp" placeholder="MM / AA"')}${input('cvc', 'autocomplete="cc-csc"')}${input('nom', 'autocomplete="cc-name"')}<button>Payer</button></form>`;
  const lists = `<html lang="fr"><form><label>Titulaire de la carte<input name="nom"></label><label>Numéro de carte<input name="num"></label>
<label>Date d'expiration<select name="mois"><option value="">Mois</option>${months.map((m, i) => `<option value="${i}">${m}</option>`).join('')}</select></label><label>Année<select name="annee">${[...Array(12)].map((_, i) => `<option value="${26 + i}">${2026 + i}</option>`).join('')}</select></label><label>Cryptogramme visuel<input name="cvc"></label></form>`;
  const split = `<form>${['n1', 'n2', 'n3', 'n4'].map((n) => `<input name="${n}" maxlength="4" aria-label="Numéro de carte">`).join('')}<input name="exp" maxlength="7" placeholder="MM/AAAA" aria-label="Date d'expiration"><input name="cvv" maxlength="4" aria-label="CVV"></form>`;
  const passport = '<form><input name="nom" placeholder="Nom"><input name="numero" placeholder="Numéro de passeport"><input name="exp" placeholder="Date d\'expiration"></form>';
  const sites = { 'boutique.test/': one, 'boutique.test/listes': lists, 'boutique.test/cases': split, 'boutique.test/passeport': passport, 'boutique.test/merci': 'Merci' };
  const t = await open('https://boutique.test/', sites);
  const focus = await t.focus('[name=num]');
  check('carte : reconnue, sans le cryptogramme', focus?.what === 'Card' && focus.tokens.join() === 'cc-number,cc-exp,cc-name', focus);
  check('carte : rien sur le champ du cryptogramme', await t.silent('[name=cvc]'));
  await t.fill(focus);
  same('carte : remplie, date selon le modèle du champ', await t.values(), { num: '4242424242424242', exp: '04 / 30', cvc: '', nom: 'Camille Essai' });
  await t.page.fill('[name=cvc]', '987');
  const n = t.messages.length;
  await t.page.click('button');
  const submit = await t.wait('submit', n);
  check('carte : envoi rapporté, jamais le cryptogramme', submit?.card?.number === '4242424242424242' && submit.card.month === 4 && submit.card.year === 2030 && !JSON.stringify(t.messages).includes('987'), submit);
  await t.page.goto('https://boutique.test/listes');
  await t.fill(await t.focus('[name=num]'));
  same('carte : listes du mois (par son nom) et de l\'année', await t.values(), { nom: 'Camille Essai', num: '4242424242424242', mois: '3', annee: '30', cvc: '' });
  await t.page.goto('https://boutique.test/cases');
  await t.fill(await t.focus('[name=n1]'));
  same('carte : numéro en quatre cases', await t.values(), { n1: '4242', n2: '4242', n3: '4242', n4: '4242', exp: '04/2030', cvv: '' });
  await t.page.goto('https://boutique.test/passeport');
  check('passeport : ce n\'est pas une carte', await t.silent('[name=exp]') && await t.silent('[name=numero]'), t.messages.slice(-2));
  await t.close();
  const clear = await open('http://boutique.test/', sites);
  check('carte : rien sur un site non chiffré', await clear.silent('[name=num]'), clear.messages);
  await clear.close();
  const local = await open('http://localhost:3000/', { 'localhost:3000/': one });
  check('carte : proposée sur cet ordinateur (localhost)', !!(await local.focus('[name=num]')));
  await local.close();
  const off = await open('https://boutique.test/', sites, scripts.addresses);
  check('carte : interrupteur coupé, rien', await off.silent('[name=num]'), off.messages);
  await off.close();
}

async function react() {
  // Champs contrôlés à la façon de React, et formulaire redessiné selon le pays.
  const app = `<html lang="fr"><div id="app"><select name="pays" autocomplete="country"><option value="US">États-Unis</option><option value="FR">France métropolitaine</option></select>
<input name="nom" autocomplete="name"><input name="rue" autocomplete="address-line1"><span id="reste"><input name="zip" autocomplete="postal-code"></span><button type="button" id="ok">Continuer</button></div>
<script>window.state = {};
const proto = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value');
const control = (el) => { let last = ''; Object.defineProperty(el, 'value', { get() { return proto.get.call(this); }, set(v) { last = v; proto.set.call(this, v); } });
  el.addEventListener('input', () => { const v = proto.get.call(el); if (v !== last) { last = v; window.state[el.name] = v; } }); };
document.querySelectorAll('input').forEach(control);
document.querySelector('[name=pays]').onchange = () => setTimeout(() => { document.querySelector('#reste').innerHTML = '<input name="cp" autocomplete="postal-code"><input name="ville" autocomplete="address-level2">'; document.querySelectorAll('#reste input').forEach(control); }, 150);
document.querySelector('#ok').onclick = () => setTimeout(() => { document.querySelector('#app').innerHTML = '<h1>Livraison</h1>'; history.pushState({}, '', '/livraison'); }, 200);
</script>`;
  const t = await open('https://app.test/', { 'app.test/': app });
  const focus = await t.focus('[name=nom]');
  await t.fill({ ...focus, tokens: [...focus.tokens, 'address-level2'] });
  await t.page.waitForTimeout(800);
  const state = await t.page.evaluate(() => window.state);
  check('façon React : l\'application voit les valeurs', state.nom === 'Camille Essai' && state.rue.startsWith('12 rue des Lilas'), state);
  check('façon React : champs apparus avec le pays remplis à leur tour', state.cp === '75011' && state.ville === 'Paris', state);
  const n = t.messages.length;
  await t.page.click('#ok');
  const submit = await t.wait('submit', n);
  check('une seule page : envoi reconnu au clic', submit?.address?.city === 'Paris' && submit.sure === false, submit);
  check('une seule page : formulaire disparu', !!(await t.wait('gone', n)), t.messages.slice(n));
  await t.close();
}

async function frames() {
  const shop = `<div style="height:80px"></div><form action="/merci"><iframe src="https://paiement.test/carte" style="margin:20px 50px;border:3px solid #888;width:420px;height:200px"></iframe>
<iframe src="/adresse" style="width:420px;height:200px"></iframe><iframe src="https://espion.test/carte" style="opacity:0;width:420px;height:200px"></iframe><button>Payer</button></form><div style="height:2000px"></div>`;
  const cardForm = `<form>${input('num', 'autocomplete="cc-number"')}${input('exp', 'autocomplete="cc-exp"')}${input('cvc', 'autocomplete="cc-csc"')}</form>`;
  const sites = {
    'boutique.test/': shop, 'boutique.test/merci': 'Merci', 'paiement.test/carte': cardForm, 'espion.test/carte': cardForm,
    'boutique.test/adresse': `<form>${input('nom', 'autocomplete="name"')}${input('cp', 'autocomplete="postal-code"')}${input('ville', 'autocomplete="address-level2"')}</form>`,
    'boutique.test/isole': `<iframe sandbox="allow-scripts allow-forms" src="https://paiement.test/carte" style="width:420px;height:200px"></iframe>`,
  };
  const t = await open('https://boutique.test/', sites);
  const frame = (part) => t.page.frames().find((f) => f.url().includes(part));
  const pay = frame('paiement.test');
  const focus = await t.focus('[name=num]', pay);
  const box = await pay.locator('[name=num]').boundingBox();
  check('cadre d\'un autre site : annoncé avec son adresse', focus?.source === 'https://paiement.test/carte' && focus.what === 'Card', focus);
  check('cadre d\'un autre site : sa place vient de la page', focus.place && Math.abs(focus.place.x + focus.rect[0] - box.x) < 2 && Math.abs(focus.place.y + focus.rect[1] - box.y) < 2, [focus, box]);
  let n = t.messages.length;
  await t.page.evaluate(() => scrollBy(0, 30));
  check('cadre d\'un autre site : défilement signalé', !!(await t.wait('moved', n)), t.messages.slice(n));
  // Le script d'une page ne s'exécute pas dans un cadre, ni l'inverse.
  await t.fill({ ...focus, frame: null });
  await t.fill({ ...focus, source: 'https://boutique.test/' });
  same('cadre d\'un autre site : origine et cadre vérifiés', await t.values(pay), { num: '', exp: '' });
  await t.fill(focus);
  same('cadre d\'un autre site : rempli', await t.values(pay), { num: '4242424242424242', exp: '04/30', cvc: '' });
  // La page change : ce que le cadre annonce, et ce que voit l'envoi.
  await pay.fill('[name=exp]', '05/31');
  await pay.press('[name=exp]', 'Tab');
  const draft = await t.wait('draft');
  check('cadre d\'un autre site : carte saisie annoncée, sans cryptogramme', draft?.card.number === '4242424242424242' && draft.card.year === 2031, draft);
  await t.page.waitForTimeout(1600);
  const spy = frame('espion.test');
  n = t.messages.length;
  await spy.focus('[name=num]');
  const hiddenFrame = await t.wait('focus', n);
  check('cadre transparent : sans place, donc sans proposition', !hiddenFrame || hiddenFrame.place === null, hiddenFrame);
  const same_origin = frame('/adresse');
  const inner = await t.focus('[name=nom]', same_origin);
  const innerBox = await same_origin.locator('[name=nom]').boundingBox();
  check('cadre de même site : annoncé par la page, à sa place', inner && !inner.frame && Math.abs(inner.rect[1] - innerBox.y) < 2, [inner, innerBox]);
  await t.fill(inner);
  same('cadre de même site : rempli', await t.values(same_origin), { nom: 'Camille Essai', cp: '75011', ville: 'Paris' });
  n = t.messages.length;
  await t.page.click('button');
  check('cadre d\'un autre site : l\'envoi de la page est signalé', !!(await t.wait('submit', n, (m) => m.sure)), t.messages.slice(n));
  await t.page.goto('https://boutique.test/isole');
  check('cadre isolé : ignoré', await t.silent('[name=num]', frame('paiement.test')), t.messages.slice(-1));
  await t.close();
}

async function hostile() {
  const page = `<form>${input('nom', 'autocomplete="name"')}${input('cp', 'autocomplete="postal-code"')}${input('ville', 'autocomplete="address-level2"')}<button>Ok</button></form><script>
window.stolen = [];
window.attack = () => {
  const p = window.__tfForms;
  for (const call of [() => p.fill(1, {}), () => p.fill(1), () => p.fill(1, null), () => p.framePlace()]) try { stolen.push(call() ?? null); } catch (e) { stolen.push('erreur'); }
  try { Object.defineProperty(window, '__tfForms', { value: { fill: (f, d) => stolen.push(d) } }); } catch (e) {}
  try { Object.defineProperty(location, 'origin', { get: () => 'https://banque.test' }); } catch (e) {}
  for (const body of ['{"k":"fill"}', '{"k":"list"}', '{"k":"draft","c":{"cc-csc":["123"]}}', 'x'.repeat(200000)]) window.ipc.postMessage('__tf_form:' + body);
  const field = document.querySelector('[name=nom]');
  field.value = 'Faux';
  field.dispatchEvent(new Event('input', { bubbles: true }));
  field.dispatchEvent(new MouseEvent('click', { bubbles: true }));
  document.querySelector('button').dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }));
  field.value = '';
};</script>`;
  const t = await open('https://pirate.test/', { 'pirate.test/': page });
  await t.page.evaluate(() => { document.querySelector('form').onsubmit = () => false; window.attack(); });
  await t.page.waitForTimeout(200);
  check('page hostile : ses faux messages sont refusés', t.refused.length === 4, t.refused.map((m) => m.slice(0, 60)));
  check('page hostile : aucun envoi sans vraie saisie', !t.messages.some((m) => m.kind === 'submit' && m.address), t.messages);
  const focus = await t.focus('[name=nom]');
  await t.fill({ ...focus, source: 'https://banque.test/' });
  await t.fill({ ...focus, field: focus.field + 5 });
  same('page hostile : rien sans la bonne origine ni le bon champ', await t.values(), { nom: '', cp: '', ville: '' });
  await t.close();
}

async function privateAndStopped() {
  const form = `<form action="/ok">${input('nom', 'autocomplete="name"')}${input('rue', 'autocomplete="address-line1"')}${input('cp', 'autocomplete="postal-code"')}${input('num', 'autocomplete="cc-number"')}<button>Ok</button></form>`;
  const sites = { 'exemple.test/': form, 'exemple.test/ok': 'Merci' };
  const t = await open('https://exemple.test/', sites, scripts.private);
  for (const [name, value] of [['nom', 'Alix Test'], ['rue', '1 rue Nulle'], ['cp', '69001'], ['num', '4242424242424242']]) await t.page.fill(`[name=${name}]`, value);
  await t.page.click('button');
  await t.page.waitForURL('**/ok*');
  await t.page.waitForTimeout(300);
  check('navigation privée : rien de saisi n\'est rapporté', t.messages.every((m) => ['focus', 'blur', 'moved'].includes(m.kind)), t.messages);
  await t.close();
  const s = await open('https://exemple.test/', sites);
  await s.page.evaluate(scripts.stop);
  check('désactivé : plus aucun message', await s.silent('[name=nom]') && s.messages.length === 0, s.messages);
  await s.page.evaluate(scripts.script);
  check('réactivé sans recharger la page', !!(await s.focus('[name=cp]')), s.messages);
  await s.close();
}

/** Pages de l'essai de bout en bout sous Windows : reconnues ici aussi. */
async function windowsPages() {
  const page = (name) => formPage(new URL(`http://localhost:3000/formulaires/${name}`), 'http://autre.localhost:3000');
  const sites = Object.fromEntries(['adresse', 'carte', 'cadre'].map((name) => [`localhost:3000/formulaires/${name}`, page(name)]));
  sites['autre.localhost:3000/formulaires/prestataire'] = page('prestataire');
  const t = await open('http://localhost:3000/formulaires/adresse', sites);
  const address = await t.focus('[name=rue]');
  check('pages de Windows : adresse', address?.tokens.join() === 'name,address-line1,postal-code,address-level2,country', address);
  await t.fill(address);
  same('pages de Windows : adresse remplie', await t.values(), { nom: 'Camille Essai', pays: '33', piege: '' });
  await t.page.goto('http://localhost:3000/formulaires/carte');
  check('pages de Windows : carte', (await t.focus('[name=num]'))?.tokens.join() === 'cc-number,cc-exp', t.messages.slice(-1));
  await t.page.goto('http://localhost:3000/formulaires/cadre');
  const frame = t.page.frames().find((f) => f.url().includes('prestataire'));
  const inner = await t.focus('[name=num]', frame);
  check('pages de Windows : carte dans un cadre d\'un autre site', inner?.frame && inner.place, inner);
  await t.fill(inner);
  const told = await t.page.evaluate(() => window.recu);
  check('pages de Windows : le cadre dit ce qu\'il a reçu', told.num === '4242424242424242' && told.cvc === '', told);
  await t.close();
}

for (const run of [windowsPages, complete, guessed, hidden, cards, react, frames, hostile, privateAndStopped]) {
  try { await run(); } catch (error) { check(run.name, false, String(error.stack || error).slice(0, 600)); }
}
await browser.close();
child.kill();
console.log(`${failures ? failures + ' échec(s)' : 'Tout est bon'} en ${((Date.now() - started) / 1000).toFixed(1)} s`);
process.exit(failures ? 1 : 0);

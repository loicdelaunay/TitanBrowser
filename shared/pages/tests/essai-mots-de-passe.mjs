// Essai du script des mots de passe dans un vrai Chromium, avec la vraie
// lecture des messages (Rust) mais de faux sites : aucun accès au réseau, et
// des mots de passe inventés.
//
//   cargo build -p titanfox-pages --example pont_passwords && node shared/pages/tests/essai-mots-de-passe.mjs
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { createRequire } from 'node:module';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const PONT = process.env.PONT || path.join(root, 'target/debug/examples/pont_passwords');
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

// `sites` : page servie pour chaque adresse (« hôte/chemin »).
async function open(url, sites, script = scripts.script) {
  const context = await browser.newContext({ viewport: { width: 900, height: 700 } });
  const page = await context.newPage();
  page.on('pageerror', (error) => check('aucune erreur dans la page', false, error.message));
  const messages = [], refused = [];
  await page.exposeBinding('__toHost', async (source, body) => {
    // Comme WebView2 : seuls les messages du cadre principal arrivent.
    if (source.frame !== page.mainFrame()) return;
    const { message } = await ask({ body });
    if (message) messages.push({ ...message, page: source.frame.url() }); else refused.push(body);
  });
  await page.addInitScript('window.ipc = Object.freeze({ postMessage: (body) => window.__toHost(body) });');
  await page.addInitScript(script);
  await page.route('**/*', (route) => {
    const address = new URL(route.request().url());
    const body = sites[address.host + address.pathname];
    return body === undefined ? route.abort() : route.fulfill({ body: `<!doctype html><meta charset="utf-8">${body}`, contentType: 'text/html' });
  });
  await page.goto(url);
  const wait = async (kind, since = 0) => {
    for (let i = 0; i < 60; i++) {
      const found = messages.slice(since).find((m) => m.kind === kind);
      if (found) return found;
      await page.waitForTimeout(50);
    }
    return null;
  };
  // Ce que fait le moteur après un clic dans la liste de TitanFox.
  const fill = async (origin, field, username, password) => page.evaluate((await ask({ fill: { origin, field, username, password } })).script);
  return { page, messages, refused, wait, fill, close: () => context.close() };
}

const EVENTS = `<script>window.seen = []; addEventListener('input', (e) => seen.push('input ' + e.target.name), true); addEventListener('change', (e) => seen.push('change ' + e.target.name), true);</script>`;

async function simple() {
  const login = `${EVENTS}<div style="height:120px"></div><form action="/entrer"><input type="search" name="q"><input name="login" type="text"><input name="mdp" type="password"><button>Se connecter</button></form>`;
  const t = await open('https://exemple.test/', { 'exemple.test/': login, 'exemple.test/entrer': 'Bienvenue' });
  await t.page.waitForTimeout(400);
  check('simple : rien au chargement, sinon « page de connexion »', t.messages.every((m) => m.kind === 'login'), t.messages);
  await t.page.click('[name=login]');
  const focus = await t.wait('focus');
  check('simple : champ de l\'identifiant annoncé', focus?.role === 'User' && focus.password, focus);
  const box = await t.page.locator('[name=login]').boundingBox();
  check('simple : place du champ', Math.abs(focus.rect[0] - box.x) < 2 && Math.abs(focus.rect[1] - box.y) < 2, [focus, box]);
  check('simple : le champ de recherche est ignoré', await (async () => { const n = t.messages.length; await t.page.click('[name=q]'); await t.page.waitForTimeout(100); return !t.messages.slice(n).some((m) => m.kind === 'focus'); })(), t.messages);
  await t.page.click('[name=login]');
  await t.page.waitForTimeout(100);
  const again = t.messages.filter((m) => m.kind === 'focus').pop();
  await t.fill('https://exemple.test', again.field, 'camille', 'secret-inventé');
  const values = () => t.page.evaluate(() => [document.querySelector('[name=login]').value, document.querySelector('[name=mdp]').value]);
  check('simple : rempli', String(await values()) === 'camille,secret-inventé', await values());
  const seen = await t.page.evaluate(() => window.seen);
  check('simple : événements input et change', ['input login', 'change login', 'input mdp', 'change mdp'].every((e) => seen.includes(e)), seen);
  const n = t.messages.length;
  await t.page.waitForTimeout(150);
  check('simple : le remplissage ne rouvre pas la liste', !t.messages.slice(n).some((m) => m.kind === 'focus'), t.messages.slice(n));
  await t.page.click('button');
  const submit = await t.wait('submit');
  check('simple : envoi rapporté', submit?.username === 'camille' && submit.password === 'secret-inventé' && !submit.new, submit);
  await t.page.waitForURL('**/entrer*');
  await t.page.waitForTimeout(1200);
  check('simple : la page suivante ne demande plus de mot de passe', !t.messages.some((m) => m.kind === 'login' && m.page.includes('entrer')), t.messages);
  await t.close();
}

async function wrongPassword() {
  const login = '<form action="/"><input name="email" type="email"><input name="p" type="password"><button>Connexion</button></form>';
  const t = await open('https://exemple.test/', { 'exemple.test/': login });
  await t.page.fill('[name=email]', 'a@b.fr');
  await t.page.fill('[name=p]', 'faux');
  const n = t.messages.length;
  await t.page.press('[name=p]', 'Enter');
  check('mot de passe faux : envoi rapporté', (await t.wait('submit', n))?.sure === true, t.messages);
  await t.page.waitForURL('**/?email*');
  check('mot de passe faux : la page de connexion revient, le navigateur le sait', !!(await t.wait('login', t.messages.findIndex((m) => m.kind === 'submit'))), t.messages);
  await t.close();
}

async function twoSteps() {
  const t = await open('https://exemple.test/', {
    'exemple.test/': '<form action="/suite"><input name="identifier" type="email" autocomplete="username"><button>Suivant</button></form>',
    'exemple.test/suite': '<form action="/fin"><input type="hidden" name="x"><input name="Passwd" type="password" autocomplete="current-password"><button>Suivant</button></form>',
    'exemple.test/fin': 'Bienvenue',
  });
  const attribute = () => t.page.getAttribute('[name=identifier]', 'autocomplete');
  await t.page.click('[name=identifier]');
  const first = await t.wait('focus');
  check('liste de Chromium écartée pendant le focus', (await attribute()) === 'off', await attribute());
  await t.page.evaluate(() => document.activeElement.blur());
  check('attribut du site rendu ensuite', (await attribute()) === 'username', await attribute());
  await t.page.click('[name=identifier]');
  await t.page.waitForTimeout(150);
  first.field = t.messages.filter((m) => m.kind === 'focus').pop().field;
  check('deux étapes : identifiant seul, sans mot de passe à donner', first?.role === 'User' && first.password === false, first);
  await t.fill('https://exemple.test', first.field, 'camille@exemple.test', null);
  await t.page.click('button');
  check('deux étapes : identifiant retenu', (await t.wait('user'))?.username === 'camille@exemple.test', t.messages);
  await t.page.waitForURL('**/suite*');
  await t.page.click('[name=Passwd]');
  await t.page.waitForTimeout(150);
  const second = t.messages.filter((m) => m.kind === 'focus').pop();
  check('deux étapes : champ du mot de passe', second.role === 'Current' && second.page.includes('suite'), second);
  await t.fill('https://exemple.test', second.field, 'camille@exemple.test', 'deux-etapes');
  await t.page.press('[name=Passwd]', 'Enter');
  const submit = await t.wait('submit');
  check('deux étapes : mot de passe envoyé, identifiant à compléter', submit?.password === 'deux-etapes' && submit.username === '', submit);
  await t.close();
}

async function singlePage() {
  // Champs contrôlés à la façon de React : le mutateur `value` du champ est
  // remplacé, et l'état ne change que si la valeur diffère de la dernière vue.
  const app = `<div id="app"><div><label>Identifiant<input name="user"></label><label>Mot de passe<input name="pass" type="password"></label><div role="button" tabindex="0" id="go" style="padding:10px">Entrer</div><button type="button" id="eye" aria-label="Afficher le mot de passe">o</button></div></div>
<script>window.state = {};
for (const input of document.querySelectorAll('input')) {
  const proto = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value'); let last = '';
  Object.defineProperty(input, 'value', { get() { return proto.get.call(this); }, set(v) { last = v; proto.set.call(this, v); } });
  input.addEventListener('input', () => { const v = proto.get.call(input); if (v !== last) { last = v; window.state[input.name] = v; } });
}
document.querySelector('#eye').onclick = () => { const p = document.querySelector('[name=pass]'); p.type = p.type === 'text' ? 'password' : 'text'; };
document.querySelector('#go').onclick = () => setTimeout(() => { document.querySelector('#app').innerHTML = '<h1>Tableau de bord</h1>'; history.pushState({}, '', '/accueil'); }, 300);</script>`;
  const t = await open('https://app.test/', { 'app.test/': app });
  await t.page.click('[name=pass]');
  const focus = await t.wait('focus');
  check('une seule page : champ sans formulaire reconnu', focus?.role === 'Current', focus);
  await t.fill('https://app.test', focus.field, 'camille', 'spa-secret');
  const state = await t.page.evaluate(() => window.state);
  check('une seule page : l\'application (style React) voit les valeurs', state.user === 'camille' && state.pass === 'spa-secret', state);
  await t.page.click('#eye');
  await t.page.waitForTimeout(100);
  check('une seule page : « afficher » n\'est pas un envoi', !t.messages.some((m) => m.kind === 'submit'), t.messages);
  await t.page.click('#go');
  const submit = await t.wait('submit');
  check('une seule page : envoi reconnu, mot de passe affiché compris', submit?.username === 'camille' && submit.password === 'spa-secret', submit);
  check('une seule page : pas encore réussi', !t.messages.some((m) => m.kind === 'gone'));
  check('une seule page : formulaire disparu', !!(await t.wait('gone')), t.messages);
  await t.close();
}

async function changePassword() {
  const t = await open('https://exemple.test/', {
    'exemple.test/': '<form action="/ok"><input name="ancien" type="password"><input name="nouveau" type="password"><input name="confirmation" type="password"><button>Changer</button></form>',
    'exemple.test/ok': 'Changé',
    'exemple.test/inscription': '<form action="/ok" id="signup"><input name="email" type="email"><input name="password" type="password"><button>Créer mon compte</button></form>',
  });
  await t.page.click('[name=nouveau]');
  const focus = await t.wait('focus');
  check('changement : champ « nouveau » reconnu', focus?.role === 'New', focus);
  await t.fill('https://exemple.test', focus.field, null, 'Fort-inventé-42');
  const values = await t.page.evaluate(() => [...document.querySelectorAll('input')].map((i) => i.value));
  check('changement : nouveau et confirmation remplis, pas l\'actuel', String(values) === ',Fort-inventé-42,Fort-inventé-42', values);
  await t.page.fill('[name=ancien]', 'vieux');
  await t.page.click('button');
  const submit = await t.wait('submit');
  check('changement : ancien et nouveau distingués', submit?.new && submit.password === 'Fort-inventé-42' && submit.previous === 'vieux', submit);
  await t.page.goto('https://exemple.test/inscription');
  const n = t.messages.length;
  await t.page.fill('[name=email]', 'neuf@exemple.test');
  await t.page.click('[name=password]');
  await t.page.waitForTimeout(150);
  const signup = t.messages.slice(n).filter((m) => m.kind === 'focus').pop();
  check('inscription : mot de passe neuf, identifiant saisi connu', signup?.role === 'New' && signup.username === 'neuf@exemple.test', signup);
  await t.close();
}

async function shadowAndFrames() {
  const t = await open('https://exemple.test/', {
    'exemple.test/': `<x-login></x-login><iframe src="/cadre" style="margin:40px;width:400px;height:120px"></iframe><iframe src="https://autre.test/cadre" style="width:400px;height:120px"></iframe>
<script>customElements.define('x-login', class extends HTMLElement { connectedCallback() { this.attachShadow({ mode: 'open' }).innerHTML = '<input name="username"><input name="password" type="password">'; } });</script>`,
    'exemple.test/cadre': '<form><input name="login"><input name="mdp" type="password"></form>',
    'autre.test/cadre': '<form><input name="login"><input name="mdp" type="password"></form><script>window.probe = typeof window.__tfPasswords;</script>',
  });
  await t.page.locator('x-login input[name=password]').click();
  const shadow = await t.wait('focus');
  check('composant : champ dans le « shadow DOM » reconnu', shadow?.role === 'Current' && shadow.password, shadow);
  await t.fill('https://exemple.test', shadow.field, 'camille', 'ombre');
  check('composant : rempli', await t.page.evaluate(() => [...document.querySelector('x-login').shadowRoot.querySelectorAll('input')].map((i) => i.value).join() === 'camille,ombre'));
  await t.page.waitForTimeout(1050);
  const n = t.messages.length;
  const frame = t.page.frames().find((f) => f.url().endsWith('exemple.test/cadre'));
  await frame.click('[name=mdp]');
  const inner = await t.wait('focus', n);
  const box = await frame.locator('[name=mdp]').boundingBox();
  check('cadre de même origine : annoncé, à sa place', inner && Math.abs(inner.rect[0] - box.x) < 2 && Math.abs(inner.rect[1] - box.y) < 2, [inner, box]);
  await t.fill('https://exemple.test', inner.field, 'camille', 'cadre');
  check('cadre de même origine : rempli', await frame.evaluate(() => document.querySelector('[name=mdp]').value === 'cadre'));
  const other = t.page.frames().find((f) => f.url().includes('autre.test'));
  const before = t.messages.length;
  await other.click('[name=mdp]');
  await t.page.waitForTimeout(300);
  check('cadre d\'un autre site : le script n\'y tourne pas', await other.evaluate(() => window.probe) === 'undefined' && !t.messages.slice(before).some((m) => m.kind === 'focus'), t.messages.slice(before));
  await t.close();
}

async function hostile() {
  // Une page qui veut un mot de passe sans clic : tout ce qu'elle peut faire
  // d'elle-même, c'est écrire des messages ; elle ne reçoit jamais rien.
  const page = `<form><input name="login"><input name="mdp" type="password"></form><script>
window.stolen = [];
window.attack = () => {
  const p = window.__tfPasswords;
  for (const call of [() => p.fill(1, {}), () => p.fill(1), () => p.fill(1, null)]) try { stolen.push(call() ?? null); } catch (e) { stolen.push('erreur'); }
  try { p.fill = (f, d) => stolen.push(d); } catch (e) {}
  try { Object.defineProperty(window, '__tfPasswords', { value: { fill: (f, d) => stolen.push(d) } }); } catch (e) {}
  try { window.location.origin = 'https://banque.test'; } catch (e) {}
  try { Object.defineProperty(location, 'origin', { get: () => 'https://banque.test' }); } catch (e) {}
  try { Object.defineProperty(window, 'location', { value: { origin: 'https://banque.test' } }); } catch (e) {}
  for (const body of ['{"k":"fill"}', '{"k":"list"}', '{"k":"submit","u":"a","p":["x"]}', 'x'.repeat(200000), '{"k":"focus","f":1,"t":"current","p":true,"x":1e99,"y":0,"w":1,"h":1}']) window.ipc.postMessage('__tf_pw:' + body);
  const field = document.querySelector('[name=mdp]');
  field.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
  field.dispatchEvent(new MouseEvent('click', { bubbles: true }));
  return stolen;
};</script>`;
  const t = await open('https://pirate.test/', { 'pirate.test/': page, 'banque.test/': page });
  await t.page.evaluate(() => window.attack());
  await t.page.waitForTimeout(200);
  check('page hostile : ses faux messages sont refusés', t.refused.length === 5, t.refused.map((m) => m.slice(0, 60)));
  check('page hostile : aucun envoi sans vrai geste', !t.messages.some((m) => ['submit', 'focus'].includes(m.kind)), t.messages);
  // Le navigateur croyait la page de la banque ; elle a changé entre-temps.
  await t.page.click('[name=mdp]');
  const focus = await t.wait('focus');
  await t.fill('https://banque.test', focus.field, 'camille', 'secret-banque');
  const got = await t.page.evaluate(() => [window.stolen, [...document.querySelectorAll('input')].map((i) => i.value)]);
  check('page hostile : rien d\'une autre origine n\'est écrit ni transmis', !JSON.stringify(got).includes('banque') && !JSON.stringify(got).includes('camille'), got);
  // Champ périmé : le numéro d'un ancien champ ne remplit rien.
  await t.fill('https://pirate.test', focus.field + 5, 'camille', 'perimé');
  check('page hostile : numéro de champ inconnu ignoré', await t.page.evaluate(() => document.querySelector('[name=mdp]').value === ''));
  await t.close();
}

async function privateAndStopped() {
  const login = '<form action="/ok"><input name="login"><input name="mdp" type="password"><button>Entrer</button></form>';
  const sites = { 'exemple.test/': login, 'exemple.test/ok': 'Bienvenue' };
  const t = await open('https://exemple.test/', sites, scripts.private);
  await t.page.fill('[name=login]', 'camille');
  await t.page.fill('[name=mdp]', 'rien-ne-sort');
  await t.page.click('button');
  await t.page.waitForURL('**/ok*');
  await t.page.waitForTimeout(400);
  check('navigation privée : ni envoi ni identifiant rapportés', t.messages.every((m) => ['focus', 'blur'].includes(m.kind)), t.messages);
  await t.close();
  const s = await open('https://exemple.test/', sites);
  await s.page.evaluate(scripts.stop);
  const n = s.messages.length;
  await s.page.click('[name=mdp]');
  await s.page.fill('[name=mdp]', 'x');
  await s.page.waitForTimeout(1200);
  check('désactivé : plus aucun message', s.messages.length === n, s.messages.slice(n));
  await s.page.evaluate(scripts.script);
  await s.page.click('[name=login]');
  check('réactivé sans recharger la page', !!(await s.wait('focus', n)), s.messages);
  await s.close();
}

for (const run of [simple, wrongPassword, twoSteps, singlePage, changePassword, shadowAndFrames, hostile, privateAndStopped]) {
  try { await run(); } catch (error) { check(run.name, false, String(error.stack || error).slice(0, 600)); }
}
await browser.close();
child.kill();
console.log(`${failures ? failures + ' échec(s)' : 'Tout est bon'} en ${((Date.now() - started) / 1000).toFixed(1)} s`);
process.exit(failures ? 1 : 0);

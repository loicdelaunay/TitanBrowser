// Essai des notifications des sites dans un vrai Chromium privé de l'API
// d'origine, comme la WebView d'Android, avec la vraie lecture des messages
// (Rust). Faux sites : aucun accès au réseau.
//
//   cargo build -p titanfox-pages --example pont_notifications && node shared/pages/tests/essai-notifications.mjs
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { createRequire } from 'node:module';
import { createServer } from 'node:http';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)('playwright');
const root = path.join(path.dirname(fileURLToPath(import.meta.url)), '../../..');
const PONT = process.env.PONT || path.join(root, 'target/debug/examples/pont_notifications');
let failures = 0;
const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ' : ' + JSON.stringify(detail)}`); if (!ok) failures++; };

const child = spawn(PONT, [], { stdio: ['pipe', 'pipe', 'inherit'] });
const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
const scripts = JSON.parse((await lines.next()).value);
let queue = Promise.resolve();
const ask = (question) => (queue = queue.then(async () => {
  child.stdin.write(JSON.stringify(question) + '\n');
  return JSON.parse((await lines.next()).value);
}));

const browser = await chromium.launch();

// `answer` : ce que répond l'utilisateur à la question (null : rien).
async function open(url, { answer = null, script = scripts.script, body = 'Page' } = {}) {
  const context = await browser.newContext();
  const page = await context.newPage();
  page.on('pageerror', (error) => check('aucune erreur dans la page', false, error.message));
  const messages = [];
  await page.exposeBinding('__toHost', async (source, text) => {
    if (source.frame !== page.mainFrame()) return;
    const { message } = await ask({ body: text });
    messages.push(message);
    if (message?.kind === 'ask' && answer) await page.evaluate((await ask({ permission: answer })).script);
  });
  await page.addInitScript(`delete window.Notification;
    if (window.ServiceWorkerRegistration) { delete ServiceWorkerRegistration.prototype.showNotification; delete ServiceWorkerRegistration.prototype.getNotifications; }
    window.ipc = Object.freeze({ postMessage: (body) => window.__toHost(body) });`);
  await page.addInitScript(script);
  await page.route('**/*', (route) => {
    const address = new URL(route.request().url());
    // Le service worker se charge hors de portée de Playwright : vrai serveur.
    if (address.hostname === 'localhost') return route.continue();
    return route.fulfill({ body: `<!doctype html><meta charset="utf-8">${address.pathname === '/' ? body : 'Cadre'}`, contentType: 'text/html' });
  });
  await page.goto(url);
  const event = async (id, type) => page.evaluate((await ask({ event: type, id })).script);
  const settle = () => page.waitForTimeout(120);
  return { page, messages, event, settle, ask: async (state) => page.evaluate((await ask({ permission: state })).script), close: () => context.close() };
}

async function permissions() {
  const t = await open('https://exemple.test/', { answer: 'granted' });
  const first = await t.page.evaluate(async () => {
    const status = await navigator.permissions.query({ name: 'notifications' });
    window.changes = 0;
    status.onchange = () => { window.changes++; };
    window.status_ = status;
    return [Notification.permission, status.state, status instanceof PermissionStatus, Notification.maxActions];
  });
  check('site inconnu : à demander', JSON.stringify(first) === '["default","prompt",true,0]', first);
  const answers = await t.page.evaluate(async () => {
    let old = null;
    const both = await Promise.all([Notification.requestPermission(), Notification.requestPermission((r) => { old = r; })]);
    await Promise.resolve();
    return [...both, old, Notification.permission, window.status_.state, window.changes];
  });
  check('accordée : promesses, rappel et état', JSON.stringify(answers) === '["granted","granted","granted","granted","granted",1]', answers);
  check('une seule question', t.messages.filter((m) => m.kind === 'ask').length === 1, t.messages);
  const other = await t.page.evaluate(() => navigator.permissions.query({ name: 'geolocation' }).then((s) => s.name));
  check('autres autorisations intactes', other === 'geolocation', other);
  await t.close();

  const known = await open('https://autorise.test/');
  check('site déjà autorisé, connu dès le début', await known.page.evaluate(() => Notification.permission) === 'granted');
  await known.ask('denied');
  check('décision retirée dans les réglages', await known.page.evaluate(() => Notification.permission) === 'denied');
  await known.close();
  const refused = await open('https://refuse.test/');
  const result = await refused.page.evaluate(async () => [await Notification.requestPermission(), await new Promise((done) => { new Notification('x').onerror = () => done('error'); })]);
  check('site refusé : ni question ni notification', JSON.stringify(result) === '["denied","error"]' && !refused.messages.length, [result, refused.messages]);
  await refused.close();
  const secret = await open('https://autorise.test/', { script: scripts.private });
  const hidden = await secret.page.evaluate(async () => [Notification.permission, await Notification.requestPermission()]);
  check('navigation privée : refusé sans question', JSON.stringify(hidden) === '["denied","denied"]' && !secret.messages.length, hidden);
  await secret.close();
  const plain = await open('http://exemple.test/');
  check('site en http : pas d’API', await plain.page.evaluate(() => typeof Notification) === 'undefined');
  await plain.close();
}

async function lifeCycle() {
  const t = await open('https://autorise.test/');
  await t.page.evaluate(() => {
    window.log = [];
    const n = window.n = new Notification('Bonjour', { body: 'Deux\nlignes', tag: 'fil', icon: '/i.png', data: { a: [1] }, requireInteraction: true });
    n.onshow = () => log.push('show');
    n.onclick = (e) => log.push('click ' + (e.target === n) + ' ' + e.cancelable);
    n.addEventListener('close', () => log.push('close'));
  });
  await t.settle();
  const [shown] = t.messages;
  check('notification annoncée', shown?.kind === 'show' && shown.title === 'Bonjour' && shown.body === 'Deux\nlignes' && shown.tag === 'fil'
    && shown.icon === 'https://autorise.test/i.png' && shown.sticky && !shown.silent, t.messages);
  await t.event(shown.id, 'show');
  await t.event(shown.id, 'click');
  await t.event(shown.id, 'click');
  check('affichée, touchée une fois, fermée', JSON.stringify(await t.page.evaluate(() => log)) === '["show","click true true","close"]', await t.page.evaluate(() => log));
  const fields = await t.page.evaluate(() => [n.title, n.data.a[0], n.dir, n.silent, n.actions.length, String(n), n instanceof EventTarget]);
  check('propriétés de l’objet', JSON.stringify(fields) === '["Bonjour",1,"auto",null,0,"[object Notification]",true]', fields);

  await t.page.evaluate(() => { log.length = 0; const a = new Notification('A', { tag: 'x' }); a.onclose = () => log.push('A'); window.b = new Notification('B', { tag: 'x', renotify: true }); b.onclose = () => log.push('B'); });
  await t.settle();
  check('même étiquette : la première est remplacée', JSON.stringify(await t.page.evaluate(() => log)) === '["A"]' && t.messages.at(-1).renotify, t.messages);
  await t.page.evaluate(() => b.close());
  await t.settle();
  check('fermée par la page', t.messages.at(-1).kind === 'close' && t.messages.at(-1).id === t.messages.at(-2).id, t.messages);
  const errors = await t.page.evaluate(() => [() => new Notification(), () => Notification('x'), () => new Notification('x', { actions: [{}] }), () => new Notification('x', { renotify: true }), () => new Notification('x', { data: () => 1 })]
    .map((f) => { try { f(); return 'rien'; } catch (e) { return e.name; } }));
  check('erreurs comme dans Chrome', errors.join() === 'TypeError,TypeError,TypeError,TypeError,DataCloneError', errors);
  await t.close();
}

async function serviceWorker() {
  const server = createServer((request, response) => {
    response.setHeader('Content-Type', request.url === '/sw.js' ? 'text/javascript' : 'text/html');
    response.end(request.url === '/sw.js' ? '/* rien */' : '<!doctype html>Page');
  });
  await new Promise((ready) => server.listen(0, '127.0.0.1', ready));
  const t = await open(`http://localhost:${server.address().port}/`);
  await t.ask('granted');
  const names = await t.page.evaluate(async () => {
    const r = await navigator.serviceWorker.register('/sw.js');
    await r.showNotification('Un', { tag: 'a', body: 'corps' });
    await r.showNotification('Deux', { tag: 'b', actions: [{ action: 'ouvrir', title: 'Ouvrir' }] });
    return [(await r.getNotifications()).map((n) => n.title), (await r.getNotifications({ tag: 'b' })).map((n) => n.title)];
  });
  await t.settle();
  check('par le service worker : affichées et listées', JSON.stringify(names) === '[["Un","Deux"],["Deux"]]' && t.messages.length === 2, [names, t.messages]);
  await t.event(t.messages[0].id, 'close');
  check('fermée : plus dans la liste', await t.page.evaluate(async () => (await (await navigator.serviceWorker.ready).getNotifications()).length) === 1);
  await t.ask('denied');
  const refused = await t.page.evaluate(async () => (await navigator.serviceWorker.ready).showNotification('x').catch((e) => e.name));
  check('sans autorisation : promesse rejetée', refused === 'TypeError', refused);
  await t.close();
  server.close();
}

async function frames() {
  const t = await open('https://autorise.test/', { body: '<iframe id="same" src="/cadre"></iframe><iframe id="other" src="https://autre.test/cadre"></iframe>' });
  await t.page.waitForLoadState('load');
  const same = t.page.frames().find((f) => f.url() === 'https://autorise.test/cadre');
  const other = t.page.frames().find((f) => f.url().startsWith('https://autre.test'));
  check('cadre du même site : l’API de la page', await same.evaluate(() => { new Notification('du cadre'); return Notification.permission; }) === 'granted');
  await t.settle();
  check('sa notification part par la page', t.messages.at(-1)?.title === 'du cadre', t.messages);
  check('cadre d’un autre site : rien', await other.evaluate(() => typeof Notification) === 'undefined');
  await t.close();
}

for (const run of [permissions, lifeCycle, serviceWorker, frames]) {
  try { await run(); } catch (error) { check(run.name, false, String(error.stack || error).slice(0, 600)); }
}
await browser.close();
child.kill();
console.log(failures ? `${failures} échec(s)` : 'Tout est bon');
process.exit(failures ? 1 : 0);

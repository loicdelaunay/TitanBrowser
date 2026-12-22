// Essai de la traduction dans un vrai Chromium, avec les vrais modèles de
// Firefox et le vrai côté Rust : pages anglaise et allemande traduites en
// français sous une politique de sécurité stricte, page qui change, retour à
// l'original identique.
//
//   cargo build -p titanfox-translate --example pont && node shared/translate/tests/essai.mjs [dossier des modèles] [dossier des captures]
//
// Télécharge environ 80 Mo chez Mozilla la première fois, gardés dans le
// dossier des modèles. Derrière un proxy : NODE_USE_ENV_PROXY=1.
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { createServer } from 'node:http';
import { createRequire } from 'node:module';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)('playwright');
const here = path.dirname(fileURLToPath(import.meta.url));
const PONT = process.env.PONT || path.join(here, '../../../target/debug/examples/pont');
const profile = process.argv[2] || path.join(os.tmpdir(), 'titanfox-traduction');
const shots = process.argv[3];
const LISTE = 'https://firefox.settings.services.mozilla.com/v1/buckets/main/collections/translations-models-v2/records';
const FICHIERS = 'https://firefox-settings-attachments.cdn.mozilla.net';
let failures = 0;
const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ' : ' + JSON.stringify(detail)}`); if (!ok) failures++; };

// --- Mozilla, relayé pour compter et abîmer les fichiers ---
let requests = 0, corrupt = false;
const relay = createServer(async (request, response) => {
  requests++;
  const answer = await fetch(request.url === '/liste' ? LISTE : FICHIERS + request.url).catch(() => null);
  if (!answer) return void response.writeHead(502).end();
  const body = Buffer.from(await answer.arrayBuffer());
  if (corrupt && request.url !== '/liste') body[body.length >> 1] ^= 1;
  response.writeHead(answer.status, { 'content-type': answer.headers.get('content-type') || 'application/octet-stream', 'content-length': body.length }).end(body);
}).listen(0, '127.0.0.1');
await new Promise((done) => relay.once('listening', done));
const source = `http://127.0.0.1:${relay.address().port}`;

// --- Le shell, côté Rust ---
async function bridge(folder) {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/_proxy$/i.test(name)));
  const child = spawn(PONT, [folder, `${source}/liste`, `${source}/`], { stdio: ['ignore', 'pipe', 'inherit'], env });
  const port = (await createInterface({ input: child.stdout })[Symbol.asyncIterator]().next()).value;
  const origin = `http://127.0.0.1:${port}`;
  const call = async (command, body = {}) => (await fetch(`${origin}/__shell/${command}`, { method: 'POST', body: JSON.stringify(body) })).json();
  return { origin, call, close: () => child.kill() };
}

// Fichier abîmé en route : refusé, et rien ne reste.
{
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-traduction-'));
  const shell = await bridge(folder);
  corrupt = true;
  const refused = await shell.call('installer', { de: 'en', vers: 'fr' });
  corrupt = false;
  check('fichier abîmé refusé', /empreinte inattendue/.test(refused.erreur) && !fs.readdirSync(path.join(folder, 'traduction')).length, refused);
  shell.close();
  fs.rmSync(folder, { recursive: true });
}

const shell = await bridge(profile);
requests = 0;
await shell.call('annoncer', { de: 'de', vers: 'fr' });
check('rien demandé au réseau avant l\'accord', requests === 0, requests);
let started = Date.now();
const english = await shell.call('installer', { de: 'en', vers: 'fr' });
const german = await shell.call('installer', { de: 'de', vers: 'fr' });
check('modèles installés', english.modeles?.length === 1 && german.modeles?.length === 2, [english, german]);
console.log(`       installation : ${((Date.now() - started) / 1000).toFixed(1)} s, ${requests} requêtes`);
requests = 0;

// --- Les pages : contenu réaliste, politique de sécurité stricte ---
const CSP = "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; script-src 'nonce-essai'; connect-src 'none'; worker-src 'none'; require-trusted-types-for 'script'; trusted-types 'none'";
const filler = (text, n) => Array.from({ length: n }, (_, i) => `<p class="suite">${text.replace('#', i + 1)}</p>`).join('\n');
const ENGLISH = `<!doctype html><html lang="en"><head><meta charset="utf-8"><title>City council approves new bicycle plan</title>
<style>body{font:17px/1.5 Georgia,serif;max-width:760px;margin:24px auto;color:#222}nav a{margin-right:18px}nav a,h1{font-family:Arial}.note{background:#eef;padding:12px}</style></head><body>
<nav><a href="/">Home</a><a href="/news">Latest news</a><a href="/contact" title="Write to the newsroom">Contact us</a><a href="/fr" lang="fr">Français</a></nav>
<main><h1>City council approves new bicycle plan</h1>
<p id="lead">The city council <a href="/vote" id="vote">voted on Tuesday</a> to build <strong>forty kilometres</strong> of new bicycle lanes
   over the next three years, despite the <em>strong opposition</em> of several shopkeepers.</p>
<p>&ldquo;We have waited too long,&rdquo; said the mayor. The first works will begin in March &lt;2027&gt; &amp; will cost $12 million.</p>
<ul><li>Safer crossings near schools</li><li>More parking for bicycles <img alt="A row of parked bicycles" src="/velo.png" width="16" height="16"></li><li>Run <code>git status</code> before you commit your changes.</li><li>Use the <code>map</code>, <code>filter</code> and <code>reduce</code> functions.</li></ul>
<pre>const answer = "do not translate";</pre><p class="notranslate">TitanFox Weekly Digest</p><p translate="no">Keep this sentence.</p>
<p class="note">Read the full report<br>on our website</p>
<form><label>Your email <input name="mail" placeholder="Enter your email address" value="typed by the reader"></label> <button type="button">Subscribe</button><textarea>My own words</textarea></form>
<p id="clock">Live updates</p></main>
<section>${filler('The reporter number # explained that the new lanes would make the city quieter, cleaner and more pleasant for everyone who lives there.', 40)}</section>
<script nonce="essai">
const lead = document.querySelector('#lead');
window.identities = [...lead.childNodes];
document.querySelector('#vote').addEventListener('click', (e) => { e.preventDefault(); window.clicked = true; });
</script></body></html>`;
const GERMAN = `<!doctype html><html><head><meta charset="utf-8"><title>Neue Radwege für die Stadt</title><style>body{font:17px/1.5 Georgia,serif;max-width:760px;margin:24px auto}</style></head><body>
<h1>Neue Radwege für die Stadt</h1>
<p>Der Stadtrat hat am Dienstag beschlossen, in den nächsten drei Jahren <b>vierzig Kilometer</b> neue Radwege zu bauen.</p>
<p>Die ersten Arbeiten beginnen im März und kosten <a href="/k">zwölf Millionen Euro</a>. Viele Händler sind dagegen, weil sie Parkplätze verlieren.</p>
<p>Die Bürgermeisterin erklärte, dass die Straßen dadurch ruhiger und sicherer werden.</p><button>Jetzt anmelden</button></body></html>`;

const browser = await chromium.launch();
const translations = [];
let deliver = async () => {};
/** Page invisible du traducteur ; `plain` : sans les instructions du processeur (navigateur ou machine sans elles). */
async function openTranslator(plain = false) {
  const page = await browser.newPage();
  page.on('pageerror', (error) => check('aucune erreur dans le traducteur', false, error.message));
  let ready;
  const isReady = new Promise((done) => { ready = done; });
  await page.exposeBinding('__toHost', async (_, body) => {
    const reply = JSON.parse(body);
    if (reply.pret) return ready();
    translations.push(reply);
    await deliver(reply);
  });
  await page.addInitScript('window.ipc = { postMessage: (body) => window.__toHost(body) };');
  if (plain) await page.route('**/gemm.wasm', (route) => route.fulfill({ body: 'absent' }));
  await page.goto(`${shell.origin}/`);
  await isReady;
  return page;
}
let translator = await openTranslator();
console.log(`       ${(await translator.evaluate(() => navigator.userAgent)).match(/Chrome\/\d+/)[0]}, ${os.cpus()[0].model}, charge ${os.loadavg()[0].toFixed(1)} sur ${os.cpus().length} cœurs`);

async function open(html, models, options = {}) {
  const context = await browser.newContext({ viewport: { width: 1000, height: 700 } });
  const page = await context.newPage();
  page.on('pageerror', (error) => check('aucune erreur dans la page', false, error.message));
  page.on('console', (message) => { if (/Content Security|TrustedHTML|Trusted/i.test(message.text()) ) check('aucune violation de la politique de sécurité', false, message.text()); });
  const state = { page, first: 0, words: 0, last: 0, errors: 0, close: () => context.close() };
  let detected;
  state.language = new Promise((done) => { detected = done; });
  await page.exposeBinding('__toHost', async (_, body) => {
    const answer = await shell.call('message', { corps: body });
    if ('langue' in answer) return detected(answer);
    if (answer.erreur || answer.refuse) state.errors++;
    if (answer.reste !== undefined) state.reste = answer.reste;
    if (!answer.travail) return;
    state.words += answer.travail.textes.join(' ').replace(/<[^>]*>/g, ' ').split(/\s+/).filter(Boolean).length;
    await translator.evaluate((job) => { tfTravail(job); }, { ...answer.travail, modeles: models });
  });
  await page.addInitScript('window.ipc = { postMessage: (body) => window.__toHost(body) };');
  await page.route('**/*', (route) => route.request().resourceType() === 'document' ? route.fulfill({ body: html, contentType: 'text/html; charset=utf-8', headers: { 'content-security-policy': CSP } }) : route.abort());
  await page.goto('https://journal.test/article');
  deliver = async (reply) => {
    const answer = await shell.call('resultat', reply);
    if (answer.erreur) console.log('       erreur du traducteur :', answer.erreur);
    await page.evaluate(answer.script);
    state.first ||= Date.now();
    state.last = Date.now();
  };
  const run = async (command, body) => page.evaluate((await shell.call(command, body)).script);
  state.detect = () => run('detecter');
  state.start = async (de, vers) => { state.first = 0; state.words = 0; state.reste = 1; state.begun = Date.now(); await run('commencer', { page: (state.number = (state.number || 0) + 1), de, vers }); };
  state.original = () => run('original');
  state.rest = async () => { await page.waitForTimeout(150); for (let i = 0; i < 1200 && state.reste; i++) await page.waitForTimeout(50); await page.waitForTimeout(100); };
  return state;
}
const text = (page, selector) => page.evaluate((s) => document.querySelector(s).textContent.replace(/\s+/g, ' ').trim(), selector);
const report = (state) => console.log(`       ${state.words} mots ; premiers textes en ${state.first - state.begun} ms, tout en ${state.last - state.begun} ms : ${Math.round(state.words / ((state.last - state.begun) / 1000))} mots/s`);

// --- Page anglaise ---
{
  const state = await open(ENGLISH, english.modeles);
  const { page } = state;
  await state.detect();
  const found = await state.language;
  check('page anglaise reconnue', found.langue === 'en' && !found.refus, found);
  const before = await page.evaluate(() => [document.documentElement.outerHTML, document.title]);
  await state.start('en', 'fr');
  await state.rest();
  report(state);
  const lead = await text(page, '#lead');
  console.log(`       « ${lead} »`);
  console.log(`       « ${await text(page, 'main p:nth-of-type(2)')} »`);
  console.log(`       « ${(await page.evaluate(() => [document.title, ...[...document.querySelectorAll('nav a, li, button, .note')].map((e) => e.innerText.replace(/\s+/g, ' '))])).join(' | ')} »`);
  check('phrase traduite', /conseil/i.test(lead) && /mardi/.test(lead) && /quarant/.test(await text(page, '#lead strong')), lead);
  check('caractères spéciaux gardés', /<2027> et /.test(await text(page, 'main p:nth-of-type(2)')), await text(page, 'main p:nth-of-type(2)'));
  const same = await page.evaluate(() => { const lead = document.querySelector('#lead'); document.querySelector('#vote').click(); return { clicked: window.clicked, kept: window.identities.every((node) => node.parentNode === lead), scripts: lead.querySelectorAll('script').length }; });
  check('liens de la page et leurs gestionnaires gardés', same.clicked && same.kept, same);
  const kept = await page.evaluate(() => ({ pre: document.querySelector('pre').textContent, code: document.querySelector('code').textContent, no: document.querySelector('[translate=no]').textContent, not: document.querySelector('.notranslate').textContent, input: document.querySelector('input').value, area: document.querySelector('textarea').value, fr: document.querySelector('nav [lang=fr]').textContent }));
  check('code, champs et passages réservés intacts', kept.pre.includes('do not translate') && kept.code === 'git status' && kept.no === 'Keep this sentence.' && kept.not === 'TitanFox Weekly Digest' && kept.input === 'typed by the reader' && kept.area === 'My own words' && kept.fr === 'Français', kept);
  const attributes = await page.evaluate(() => [document.querySelector('input').placeholder, document.querySelector('img').alt, document.querySelector('nav [title]').title]);
  const list = await page.evaluate(() => [...document.querySelectorAll('li')].map((li) => li.textContent));
  check('espaces autour du code', /\S git status \S/.test(list[2]) && /map, filter et (de )?reduce\b/.test(list[3]), list);
  check('indications et descriptions traduites', /adresse/i.test(attributes[0]) && /vélos|bicyclettes/i.test(attributes[1]) && /rédaction|salle de (presse|rédaction)/i.test(attributes[2]), attributes);
  const later = await page.evaluate(() => [...document.querySelectorAll('.suite')].filter((p) => /reporter number/.test(p.textContent)).length);
  check('le bas de la page attend', later > 10, later);
  if (shots) await page.screenshot({ path: path.join(shots, 'traduction-anglais.png'), caret: 'initial' });

  // Défilement, puis page qui change.
  await page.evaluate(() => scrollTo(0, document.body.scrollHeight));
  await page.waitForTimeout(100);
  state.reste = 1;
  await state.rest();
  check('traduit en défilant', !/reporter/.test(await text(page, '.suite:last-child')), await text(page, '.suite:last-child'));
  await page.evaluate(() => {
    document.querySelector('#clock').firstChild.nodeValue = 'The meeting has just ended.';
    const p = document.createElement('p'); p.id = 'added'; p.append('A new comment ', Object.assign(document.createElement('b'), { textContent: 'has arrived' }), '.');
    document.querySelector('main').append(p);
    scrollTo(0, 0);
  });
  await page.evaluate(() => { document.title = 'Two unread messages'; document.querySelector('input').placeholder = 'Search in the archives'; document.querySelector('main').title = 'Main article'; });
  await page.waitForTimeout(100);
  await page.evaluate(() => document.querySelector('#added').scrollIntoView());
  state.reste = 1;
  await state.rest();
  const live = [await text(page, '#clock'), await text(page, '#added')];
  check('ce que la page ajoute est traduit', /réunion/i.test(live[0]) && /commentaire/i.test(live[1]), live);
  const names = await page.evaluate(() => [document.title, document.querySelector('input').placeholder, document.querySelector('main').title]);
  check('titre et indications suivent', /messages non lus/i.test(names[0]) && /archives/.test(names[1]) && !/Search/.test(names[1]) && /principal/i.test(names[2]), names);
  console.log(`       « ${[...live, ...names].join(' | ')} »`);
  await page.evaluate(() => { document.title = 'City council approves new bicycle plan'; document.querySelector('input').placeholder = 'Enter your email address'; document.querySelector('main').removeAttribute('title'); });
  await page.evaluate(() => { document.querySelector('#clock').firstChild.nodeValue = 'Live updates'; document.querySelector('#added').remove(); scrollTo(0, 0); });
  await page.waitForTimeout(100);

  const back = Date.now();
  await state.original();
  const after = await page.evaluate(() => [document.documentElement.outerHTML, document.title]);
  check(`retour à l'original identique (${Date.now() - back} ms)`, before[0] === after[0] && before[1] === after[1], diff(before[0], after[0]));
  const asked = translations.length;
  await state.start('en', 'fr');
  await page.waitForTimeout(300);
  check('de nouveau traduite sans rien redemander', translations.length === asked && /mardi/.test(await text(page, '#lead')), translations.length - asked);
  await state.original();
  check('original identique encore', before[0] === await page.evaluate(() => document.documentElement.outerHTML));
  check('aucun lot en échec', state.errors === 0, state.errors);
  await state.close();
}

// --- Page vivante : ses scripts gardent leurs nœuds, comme React ou Vue ---
{
  const state = await open(`<!doctype html><html lang="en"><body><main><p id="count">You have <span id="n">3</span> unread messages in your <a href="#">inbox</a>.</p><p id="gone">This <i>small</i> panel can be closed.</p>
<p id="ssr">The train<!-- --> to <!-- -->Lyon<!-- --> leaves in<!-- --> five minutes.</p><p id="letter">A</p>
<p id="note" style="white-space:pre-wrap">Bring your helmet.\nBring your bicycle.</p></main><nav id="menu" style="display: none;"><a href="#">Open the settings</a></nav><x-card></x-card>
<script nonce="essai">
const p = document.querySelector('#count'), nodes = [...p.childNodes], closing = [...document.querySelector('#gone').childNodes];
window.change = () => { nodes[2].nodeValue = ' new letters in your '; for (const node of closing) node.parentNode.removeChild(node); document.querySelector('#gone').append('The panel is closed now.'); };
window.undo = () => { nodes[2].nodeValue = ' unread messages in your '; const gone = document.querySelector('#gone'); gone.replaceChildren(...closing); };
const root = document.querySelector('x-card').attachShadow({ mode: 'open' }); root.append(Object.assign(document.createElement('p'), { textContent: 'A sentence in a component.' }));
</script></body></html>`, english.modeles);
  const { page } = state;
  const before = await page.evaluate(() => document.documentElement.outerHTML);
  await state.start('en', 'fr');
  await state.rest();
  check('phrase coupée par un élément', /messages non lus/.test(await text(page, '#count')), await text(page, '#count'));
  check('phrase coupée par des commentaires', /Le train .*Lyon part dans cinq minutes/.test(await text(page, '#ssr')) && await text(page, '#letter') === 'A', [await text(page, '#ssr'), await text(page, '#letter')]);
  check('retours à la ligne visibles gardés', (await page.evaluate(() => document.querySelector('#note').textContent)).split('\n').length === 2, await page.evaluate(() => document.querySelector('#note').textContent));
  check('composant (Shadow DOM) traduit', /phrase/i.test(await page.evaluate(() => document.querySelector('x-card').shadowRoot.textContent)));
  check('menu caché laissé pour plus tard', await page.evaluate(() => document.querySelector('#menu').textContent) === 'Open the settings');
  await page.evaluate(() => { change(); document.querySelector('#menu').style.display = 'block'; });
  await page.waitForTimeout(100);
  state.reste = 1;
  await state.rest();
  const live = [await text(page, '#count'), await text(page, '#gone'), await text(page, '#menu')];
  check('la page met à jour ses textes sans erreur', /lettres/.test(live[0]) && /fermé/.test(live[1]) && /paramètres|réglages/.test(live[2]), live);
  console.log(`       « ${live.join(' | ')} »`);
  await page.evaluate(() => { undo(); document.querySelector('#menu').style.display = 'none'; });
  await state.original();
  const after = await page.evaluate(() => document.documentElement.outerHTML);
  check('retour à l\'original identique', before === after, diff(before, after));
  await state.close();
}

// --- Onglet endormi pendant la traduction : la réponse est perdue ---
{
  const state = await open('<!doctype html><html lang="en"><body><p>The train leaves at eight o\'clock.</p></body></html>', english.modeles);
  const given = deliver;
  deliver = async () => { deliver = given; };
  await state.start('en', 'fr');
  await state.page.waitForTimeout(4200);
  const lost = await text(state.page, 'p');
  await state.page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  await state.rest();
  check('réponse perdue redemandée au retour sur l\'onglet', /leaves/.test(lost) && /huit heures/.test(await text(state.page, 'p')), [lost, await text(state.page, 'p')]);
  await state.close();
}

// --- Page allemande, sans langue annoncée, en passant par l'anglais ---
{
  const state = await open(GERMAN, german.modeles);
  const { page } = state;
  await state.detect();
  const found = await state.language;
  check('page allemande reconnue sans annonce', found.langue === 'de', found);
  const before = await page.evaluate(() => document.documentElement.outerHTML);
  await state.start('de', 'fr');
  await state.rest();
  report(state);
  const body = await page.evaluate(() => [document.title, ...[...document.querySelectorAll('h1, p, button')].map((e) => e.innerText)]);
  for (const line of body) console.log(`       « ${line} »`);
  check('traduite en français', /quarant(e|aine de) kilomètres/.test(body.join()) && /mardi/.test(body.join()) && /douze millions d.euros/.test(body.join()), body);
  if (shots) await page.screenshot({ path: path.join(shots, 'traduction-allemand.png'), caret: 'initial' });
  await state.original();
  check('retour à l\'original identique', before === await page.evaluate(() => document.documentElement.outerHTML));
  await state.close();
}

function diff(a, b) {
  let i = 0;
  while (i < a.length && a[i] === b[i]) i++;
  return [a.slice(Math.max(0, i - 60), i + 120), b.slice(Math.max(0, i - 60), i + 120)];
}

// --- Vitesse sur une longue page affichée en entier, avec et sans les instructions du processeur ---
const PARAGRAPHS = {
  en: ['The history of the bicycle begins in the nineteenth century, when several inventors tried to build a machine that could replace the horse.', 'The first models were heavy, uncomfortable and difficult to steer, but they quickly became popular among wealthy young people.', 'Later, engineers added pedals, a chain and rubber tyres filled with air, which made the ride much smoother and safer for everyone.'],
  de: ['Die Geschichte des Fahrrads beginnt im neunzehnten Jahrhundert, als mehrere Erfinder versuchten, eine Maschine zu bauen, die das Pferd ersetzen könnte.', 'Die ersten Modelle waren schwer, unbequem und schwierig zu lenken, wurden aber bei wohlhabenden jungen Leuten schnell beliebt.', 'Später kamen Pedale, eine Kette und mit Luft gefüllte Gummireifen hinzu, die das Fahren für alle viel ruhiger und sicherer machten.'],
};
for (const plain of [false, true]) {
  if (plain) { await translator.close(); translator = await openTranslator(true); }
  for (const [from, models] of [['en', english.modeles], ['de', german.modeles]]) {
    const paragraphs = Array.from({ length: 36 }, (_, i) => `<p>${i + 1}. ${PARAGRAPHS[from][i % 3]} ${PARAGRAPHS[from][(i + 1) % 3]}</p>`).join('');
    const state = await open(`<!doctype html><html lang="${from}"><style>p{margin:0;font-size:7px}</style><body>${paragraphs}</body></html>`, models);
    await state.start(from, 'fr');
    await state.rest();
    console.log(`       ${from} → fr, 36 paragraphes, ${(await translator.evaluate(() => window.tfEtat)).calculRapide ? 'avec' : 'sans'} les instructions du processeur (charge ${os.loadavg()[0].toFixed(1)}) :`);
    report(state);
    const last = await text(state.page, 'p:last-child');
    check('longue page traduite', /pneus|inventeurs|modèles/.test(last), last);
    await state.close();
  }
}
check('calcul de repli sans ces instructions', !(await translator.evaluate(() => window.tfEtat)).calculRapide);
check('aucune requête pendant les traductions', requests === 0, requests);
await browser.close();
shell.close();
relay.close();
console.log(failures ? `${failures} échec(s)` : 'Tout est bon.');
process.exit(failures ? 1 : 0);

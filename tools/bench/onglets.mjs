// Essai des onglets d'une version de TitanFox, sous Windows.
//
//   node onglets.mjs <titanfox.exe> chargement|publicites|survol|cote-a-cote|lecture|traduction|mots-de-passe|formulaires|assistant|optimisation|telechargements|telechargements-classiques|actualiser|capture|reseau|outils|identifiants [dossier des captures]
//
// « chargement » : aucun onglet ne doit rester en « Chargement… ».
// « publicites » : de vrais clics dans une page ; les onglets publicitaires
// ne doivent jamais apparaître, les autres doivent s'ouvrir.
// « survol » : la carte de chaque onglet (aperçu, mémoire, processeur) s'affiche
// sans arrêter le moteur.
// « assistant » : les outils du serveur MCP, communs avec Chrome DevTools MCP
// (voir assistant.mjs).
// « optimisation » : images et pages réduites par le vrai serveur, dont
// l'exécutable est donné par TITANFOX_SYNC_EXE (voir optimisation.mjs).
// « telechargements », « actualiser » : voir telechargements.mjs.
// « capture » : « Capturer la page », relue dans le presse-papiers (capture.mjs).
// « reseau » : DNS chiffré, proxy, image dans l'image et profils (reseau.mjs).
// « formulaires » : adresses et cartes bancaires enregistrées puis remplies,
// dans la page et dans le cadre d'un autre site (formulaires.mjs).
// « outils » : moteurs de recherche, raccourcis, liste de lecture, voix,
// enregistrement des pages (outils.mjs).
// « identifiants » : sites protégés par mot de passe, et TitanFox qui s'en
// souvient (identifiants.mjs).
// « cote-a-cote » : deux pages affichées ensemble, un clic donne la main à l'autre.
//
// Le navigateur est piloté par son interface d'automatisation (MCP), avec un
// profil neuf. Les pages viennent d'un serveur local volontairement lent.
import { spawn, execFileSync } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { assistant, httpClient } from './assistant.mjs';
import { downloads, reloads, serve as serveDownloads } from './telechargements.mjs';
import { captures as pageCaptures } from './capture.mjs';
import { formPage, forms } from './formulaires.mjs';
import { outils, settings as outilsSettings } from './outils.mjs';
import { connect, optimisation, page as imagesPage } from './optimisation.mjs';

const [exe, part = 'chargement', captures = 'essai-onglets'] = process.argv.slice(2);
const PORT = 47811;
/** Images publiques de la partie « optimisation » (dépôt de TitanFox). */
const IMAGES = ['shell/assets/macos/TitanFox-1024.png', 'docs/screenshots/panneau-telephone.webp', 'docs/screenshots/cote-a-cote.webp'];
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-onglets-'));
const folder = path.join(dir, 'recus');
fs.mkdirSync(folder);
fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({ restore_session: false, check_updates: false, addons_auto_update: false, background_prompt_done: true, mcp_enabled: true, mcp_port: PORT,
  // Les fenêtres de la partie « chargement » s'ouvrent sans geste.
  popup_level: part === 'chargement' ? 'ads' : 'suspicious',
  user_filters: ['||pub.localhost^$popup'],
  // Débogage distant : le port DevTools de WebView2.
  remote_devtools: part === 'assistant', remote_devtools_port: PORT + 2,
  download_dir: folder, download_classic: part === 'telechargements-classiques',
  optimize: { enabled: part === 'optimisation' },
}));

/** Pages dont toute la surface réagit au clic : `other` est un autre site, `ad` un domaine publicitaire. */
const scenes = {
  'clic-page': (other) => `<div>Texte</div><script>document.addEventListener('click', () => window.open('${other}/inconnue'))</script>`,
  'clic-liste': (other, ad) => `<button onclick="window.open('${ad}/connue')">Lire</button>`,
  'lien-detourne': (other) => `<a href="#suite">Suite</a><script>document.addEventListener('click', () => window.open('${other}/detournee'))</script>`,
  'vide-puis-pub': (other, ad) => `<button onclick="const w=window.open('about:blank');setTimeout(()=>{w.location='${ad}/apres'},200)">Lire</button>`,
  'redirection': (other) => `<button onclick="window.open('${other}/vers-pub')">Lire</button>`,
  'seule': (other) => `<div>Texte</div><script>setTimeout(() => window.open('${other}/seule'), 600)</script>`,
  'lien': (other) => `<a target="_blank" href="${other}/article">Article</a>`,
  'bouton': (other) => `<button onclick="window.open('${other}/connexion')">Se connecter</button>`,
  'meme-site': () => `<div>Texte</div><script>document.addEventListener('click', () => window.open('/aide'))</script>`,
  'vide-ecrite': () => `<button onclick="const w=window.open('');w.document.write('<title>Facture</title>Facture');w.document.close()">Facture</button>`,
};

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://localhost');
  const wait = Number(url.searchParams.get('ms') || 0);
  await sleep(wait);
  if (url.pathname.startsWith('/t/') && (await serveDownloads(req, res, url, sleep))) return;
  if (url.pathname === '/vers-pub') { res.statusCode = 302; res.setHeader('Location', `http://pub.localhost:${server.address().port}/redirigee`); return res.end(); }
  if (url.pathname === '/rien') { res.statusCode = 204; return res.end(); }
  if (url.pathname === '/fichier') {
    res.setHeader('Content-Type', 'application/octet-stream');
    res.setHeader('Content-Disposition', 'attachment; filename="essai.bin"');
    return res.end('essai');
  }
  if (url.pathname.startsWith('/image')) { res.setHeader('Content-Type', 'image/svg+xml'); return res.end('<svg xmlns="http://www.w3.org/2000/svg"/>'); }
  res.setHeader('Content-Type', 'text/html; charset=utf-8');
  if (url.pathname === '/connexion/form') {
    return res.end('<!doctype html><html lang="fr"><title>Connexion</title><style>input{display:block;width:320px;height:36px;margin:0 0 150px 200px;font-size:18px}</style><h1>Connexion</h1><form action="/bienvenue" method="post"><input name="identifiant" autocomplete="username"><input name="secret" type="password" autocomplete="current-password"><button>Se connecter</button></form>');
  }
  const form = formPage(url, `http://autre.localhost:${server.address().port}`);
  if (form) return res.end(form);
  if (url.pathname === '/article/anglais') {
    res.setHeader('Content-Security-Policy', "default-src 'none'; require-trusted-types-for 'script'");
    return res.end('<!doctype html><html lang="en"><title>City news</title><h1>New bike lanes for the city</h1><p>The city council voted on Tuesday to build forty kilometres of new bike lanes over the next three years, despite strong opposition from several shopkeepers.</p><p>Work will begin in the spring, and the first section should open before the end of the year.</p>');
  }
  if (url.pathname === '/article/essai') {
    res.setHeader('Content-Security-Policy', "default-src 'none'; img-src data:; require-trusted-types-for 'script'");
    const paragraph = 'Les randonneurs retrouvent ce matin les douze kilomètres du sentier, refait à neuf par une équipe de bénévoles qui y a passé deux étés entiers, malgré la pluie et le vent. ';
    return res.end(`<!doctype html><html lang="fr"><title>Le sentier des crêtes</title><nav>Accueil Sports Culture</nav><article><h1>Le sentier des crêtes rouvre</h1>${`<p>${paragraph.repeat(4)}</p>`.repeat(6)}</article><footer>Mentions</footer>`);
  }
  if (url.pathname === '/texte.txt') { res.setHeader('Content-Type', 'text/plain; charset=utf-8'); return res.end('du texte'); }
  if (url.pathname === '/capture') return res.end(fs.readFileSync(new URL('./capture.html', import.meta.url)));
  if (url.pathname === '/photos') return res.end(imagesPage(IMAGES));
  const scene = scenes[url.pathname.slice(1)];
  if (scene) return res.end(`<!doctype html><title>${url.pathname}</title><style>body,html{margin:0;height:100%}body>*{position:fixed;inset:0;width:100%;height:100%;border:0;font-size:40px;background:#dde}</style>${scene(`http://autre.localhost:${server.address().port}`, `http://pub.localhost:${server.address().port}`)}`);
  res.end(`<!doctype html><title>Page ${url.pathname}</title><h1>${url.pathname}</h1><img src="/image${url.pathname}?ms=${wait}">`);
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const BASE = `http://127.0.0.1:${server.address().port}`;

// Un addon posé dans le profil, comme le ferait l'utilisateur.
const addon = path.join(dir, 'addons', 'essai');
fs.mkdirSync(addon, { recursive: true });
fs.writeFileSync(path.join(addon, 'addon.json'), JSON.stringify({
  id: 'essai', name: 'Essai', version: '1', pages: [{ matches: ['http://127.0.0.1/addon*'], js: ['a.js'], css: ['a.css'] }],
}));
fs.writeFileSync(path.join(addon, 'a.css'), 'h1{color:rgb(1,2,3)!important}');
fs.writeFileSync(path.join(addon, 'a.js'), `(async () => {
  const early = document.readyState;
  await titan.storage.set('vu', 'oui');
  const kept = await titan.storage.get('vu');
  const refused = await titan.fetch('https://ailleurs.test/').catch((error) => (/hosts/.test(error.message) ? 'refusé' : error.message));
  await titan.dom.ready();
  document.title = ['addon', titan.platform, titan.app, early, kept, refused, getComputedStyle(document.querySelector('h1')).color].join(' | ');
})();`);

let calls = 0;
async function tool(name, args = {}) {
  const token = fs.readFileSync(path.join(dir, 'mcp-token'), 'utf8').trim();
  const reply = await fetch(`http://127.0.0.1:${PORT}/mcp`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
    body: JSON.stringify({ jsonrpc: '2.0', id: ++calls, method: 'tools/call', params: { name, arguments: args } }),
  }).then((r) => r.json());
  const text = reply.result?.content?.[0]?.text;
  if (reply.error || reply.result?.isError) throw new Error(`${name} : ${reply.error?.message ?? text}`);
  try { return JSON.parse(text); } catch { return text; }
}
const tabs = () => tool('list_tabs');
const loading = (list) => list.filter((tab) => tab.loading);
const names = (list) => list.map((tab) => `${tab.id}:${(tab.url || '(sans adresse)').replace(BASE, '')}`).join(' ');

function screenshot(name) {
  fs.mkdirSync(captures, { recursive: true });
  try {
    execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; [System.Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size); $i.Save('${path.resolve(captures, name + '.png')}')`], { timeout: 30000 });
  } catch (error) { console.log('capture impossible :', error.message); }
}

/** Vrai clic de souris, au milieu de la fenêtre de TitanFox par défaut. */
function click(at = '($r.L+$r.R)/2,(($r.T+$r.B)/2+60)') {
  const script = `Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);[DllImport("user32.dll")] public static extern void mouse_event(int f,int x,int y,int d,int e);[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out RECT r);[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);public struct RECT{public int L,T,R,B;}';$h=(Get-Process -Id ${child.pid}).MainWindowHandle;$r=New-Object W.U+RECT;[void][W.U]::GetWindowRect($h,[ref]$r);[void][W.U]::SetForegroundWindow($h);[void][W.U]::SetCursorPos(${at});Start-Sleep -Milliseconds 200;[W.U]::mouse_event(2,0,0,0,0);Start-Sleep -Milliseconds 40;[W.U]::mouse_event(4,0,0,0,0);"$($r.L),$($r.T),$($r.R),$($r.B)"`;
  return execFileSync('powershell', ['-NoProfile', '-Command', script], { timeout: 30000 }).toString().trim();
}

async function scene(name, opens) {
  await closeOthers();
  await tool('navigate', { url: `${BASE}/${name}` });
  await sleep(1200);
  const [page] = await tabs();
  let seen = 1;
  let left = false;
  let watching = true;
  const watch = (async () => {
    while (watching) {
      const list = await tabs();
      seen = Math.max(seen, list.length);
      left ||= list.find((tab) => tab.active)?.id !== page.id;
      await sleep(40);
    }
  })();
  // `seule` s'ouvre sans clic ; ailleurs, le clic est lancé à part pour ne pas geler la surveillance.
  if (name !== 'seule') await new Promise((resolve) => setTimeout(() => { console.log(`       clic (${click()})`); resolve(); }, 0));
  await sleep(2200);
  watching = false;
  await watch;
  const list = await tabs();
  const blocked = list.find((tab) => tab.id === page.id)?.blocked_requests ?? 0;
  const ok = opens ? list.length === 2 && left && !loading(list).length : seen === 1 && !left && blocked >= 1;
  console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${name} : ${opens ? 'doit s\'ouvrir' : 'doit être bloqué'} ; ${seen} onglet(s) vus, changement d'onglet : ${left ? 'oui' : 'non'}, bloqués : ${blocked} (${names(list)})`);
  if (!ok) failures.push(name);
  if (!ok || name === 'clic-page') screenshot(name);
  if (name === 'clic-page') {
    // Le panneau du bouclier, pour le regarder.
    click('($r.R-153),($r.T+66)');
    await sleep(900);
    screenshot('panneau-du-bouclier');
    click('($r.R-153),($r.T+66)');
  }
}

const failures = [];
/** Attend la fin des chargements ; ce qui reste est réveillé, puis compté en échec. */
async function settle(what, seconds = 12) {
  const end = Date.now() + seconds * 1000;
  let left = loading(await tabs());
  while (left.length && Date.now() < end) { await sleep(500); left = loading(await tabs()); }
  if (!left.length) { console.log(`ok     ${what}`); return; }
  console.log(`…      ${what} : ${left.length} onglet(s) encore en chargement (${names(left)}), affichés un à un`);
  screenshot(what.replaceAll(/[^a-z0-9]+/gi, '-'));
  for (const tab of left) { await tool('activate_tab', { id: tab.id }); await sleep(3000); }
  const stuck = loading(await tabs()).filter((tab) => left.some((old) => old.id === tab.id));
  failures.push(`${what} : ${left.length} en attente en arrière-plan, ${stuck.length} bloqué(s) même affiché(s) (${names(stuck.length ? stuck : left)})`);
  console.log(`ÉCHEC  ${failures.at(-1)}`);
}
async function closeOthers() {
  for (const tab of (await tabs()).slice(1)) { try { await tool('close_tab', { id: tab.id }); } catch {} }
}

if (part === 'reseau') {
  const { network } = await import('./reseau.mjs');
  const failed = await network(exe, screenshot).catch((error) => { console.log(`ÉCHEC  ${error.stack}`); return 1; });
  console.log(failed ? `${failed} ÉCHEC(S)` : 'Tout va bien.');
  process.exit(failed ? 1 : 0);
}
if (part === 'identifiants') {
  const { protectedSites } = await import('./identifiants.mjs');
  const failed = await protectedSites(exe, screenshot).catch((error) => { console.log(`ÉCHEC  ${error.stack}`); return 1; });
  console.log(failed ? `${failed} ÉCHEC(S)` : 'Tout va bien.');
  process.exit(failed ? 1 : 0);
}
if (part === 'outils') {
  const file = path.join(dir, 'settings.json');
  fs.writeFileSync(file, JSON.stringify({ ...JSON.parse(fs.readFileSync(file, 'utf8')), ...outilsSettings(BASE) }));
}
const syncServer = part === 'optimisation' ? await connect(process.env.TITANFOX_SYNC_EXE, dir) : null;
const child = spawn(exe, [`${BASE}/accueil`], { stdio: 'ignore', env: { ...process.env, TITANFOX_PROFILE_DIR: dir, TITANFOX_CHRONO: '1' } });
try {
  const start = Date.now();
  for (;;) {
    try { const list = await tabs(); if (list.length && !list[0].loading) break; } catch {}
    if (Date.now() - start > 60000) throw new Error('le navigateur ne répond pas');
    await sleep(500);
  }
  console.log(`prêt après ${((Date.now() - start) / 1000).toFixed(1)} s`);

  if (part === 'chargement') {
    const file = path.join(dir, 'page locale #1.html');
    fs.writeFileSync(file, '<!doctype html><title>Fichier local</title><h1>Lu sur le disque</h1>');
    await tool('navigate', { url: file });
    await sleep(1500);
    const [page] = await tabs();
    const ok = page.title === 'Fichier local' && page.url.startsWith('file:///') && !page.loading;
    console.log(`${ok ? 'ok    ' : 'ÉCHEC '} chemin local dans la barre d'adresse : ${page.title} (${page.url})`);
    if (!ok) failures.push('fichier local');
    await tool('navigate', { url: `${BASE}/addon` });
    await sleep(2500);
    const wanted = 'addon | windows | false | loading | oui | refusé | rgb(1, 2, 3)';
    const { title } = (await tabs())[0];
    console.log(`${title === wanted ? 'ok    ' : 'ÉCHEC '} addon du profil : ${title}`);
    if (title !== wanted) failures.push('addon');
    await tool('navigate', { url: `${BASE}/accueil` });
    await sleep(800);
  }
  if (part === 'survol') {
    for (let i = 0; i < 5; i++) { await tool('open_tab', { url: `${BASE}/survol/${i}?ms=50` }); await sleep(1200); }
    for (const tab of await tabs()) { await tool('activate_tab', { id: tab.id }); await sleep(900); }
    const place = `Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out RECT r);public struct RECT{public int L,T,R,B;}';$h=(Get-Process -Id ${child.pid}).MainWindowHandle;$r=New-Object W.U+RECT;[void][W.U]::GetWindowRect($h,[ref]$r);`;
    // Quatre tours sur les six onglets, assez longs pour les mesures (toutes les 2 s).
    const tour = `for($n=0;$n -lt 4;$n++){foreach($x in 90,215,340,465,590,715){[void][W.U]::SetCursorPos($r.L+$x,$r.T+26);Start-Sleep -Milliseconds 1100;[void][W.U]::SetCursorPos($r.L+$x+4,$r.T+27);Start-Sleep -Milliseconds 1300}}`;
    await new Promise((resolve) => { const run = spawn('powershell', ['-NoProfile', '-Command', place + tour], { stdio: 'inherit' }); run.on('exit', resolve); });
    screenshot('survol');
    const { engine } = await tool('get_state');
    console.log(`${engine === 'ready' ? 'ok    ' : 'ÉCHEC '} moteur après le survol des onglets : ${engine}`);
    if (engine !== 'ready') failures.push('moteur arrêté par le survol');
  } else if (part.startsWith('telechargements') || part === 'actualiser') {
    const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${JSON.stringify(detail)}`}`); if (!ok) failures.push(what); };
    if (part === 'actualiser') await reloads({ tool, sleep, base: BASE, pid: child.pid, check, screenshot });
    else await downloads({ tool, tabs, sleep, base: BASE, dir, folder, classic: part === 'telechargements-classiques', check, screenshot });
  } else if (part === 'capture' || part === 'outils') {
    const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${JSON.stringify(detail)}`}`); if (!ok) failures.push(what); };
    if (part === 'capture') await pageCaptures({ tool, sleep, base: BASE, pid: child.pid, check, screenshot });
    else await outils({ tool, tabs, sleep, base: BASE, dir, folder, pid: child.pid, check, screenshot });
  } else if (part === 'cote-a-cote') {
    const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${JSON.stringify(detail)}`}`); if (!ok) failures.push(what); };
    const size = (id) => tool('eval_js', { id, script: '({ w: innerWidth, h: innerHeight, vue: document.visibilityState, clavier: document.hasFocus() })' }).then((v) => (typeof v === 'string' ? JSON.parse(v) : v.result ? JSON.parse(v.result) : v));
    await tool('open_tab', { url: `${BASE}/droite?ms=50` });
    await sleep(1500);
    const [left, right] = await tabs();
    await tool('activate_tab', { id: left.id });
    await sleep(800);
    const alone = await size(left.id);
    await tool('split_tab', { id: right.id });
    await sleep(1500);
    screenshot('cote-a-cote');
    let [a, b] = [await size(left.id), await size(right.id)];
    check('les deux pages se partagent la largeur', a.w < alone.w * 0.6 && b.w < alone.w * 0.6 && a.w + b.w > alone.w * 0.9, { alone, a, b });
    check('les deux pages sont affichées', a.vue === 'visible' && b.vue === 'visible', { a, b });
    // Vrai clic au milieu de la page de droite.
    click('(($r.L*1+$r.R*3)/4),(($r.T+$r.B)/2+60)');
    await sleep(900);
    let list = await tabs();
    check('un clic dans la page de droite lui donne la main', list.find((tab) => tab.active)?.id === right.id && (await tool('get_state')).beside === left.id, list);
    b = await size(right.id);
    a = await size(left.id);
    check('rien ne bouge', b.w < alone.w * 0.6 && a.vue === 'visible' && b.vue === 'visible', { a, b });
    // Un onglet hors de la paire prend toute la place, puis la paire revient.
    await tool('open_tab', { url: `${BASE}/seul?ms=50` });
    await sleep(1500);
    list = await tabs();
    const third = list.find((tab) => tab.active);
    check('un autre onglet occupe toute la largeur', (await size(third.id)).w > alone.w * 0.95 && (await size(left.id)).vue === 'hidden', await size(third.id));
    await tool('activate_tab', { id: left.id });
    await sleep(1200);
    [a, b] = [await size(left.id), await size(right.id)];
    check('la paire revient', a.vue === 'visible' && b.vue === 'visible' && b.w < alone.w * 0.6, { a, b });
    // Une page de TitanFox d'un côté (elle s'ouvre dans son propre onglet).
    await tool('navigate', { url: 'titanfox://settings' });
    await sleep(800);
    await tool('split_tab', { id: right.id });
    await sleep(1200);
    screenshot('cote-a-cote-reglages');
    b = await size(right.id);
    check('une page de TitanFox à côté d\'un site', b.vue === 'visible' && b.w < alone.w * 0.6, b);
    // Fermer l'une rend toute la place à l'autre.
    await tool('close_tab', { id: (await tabs()).find((tab) => tab.active).id });
    await sleep(1200);
    b = await size(right.id);
    check('fermer une page rend la place à l\'autre', b.vue === 'visible' && b.w > alone.w * 0.95, b);
    check('moteur toujours là', (await tool('get_state')).engine === 'ready');
    screenshot('cote-a-cote-fin');
  } else if (part === 'lecture') {
    const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${JSON.stringify(detail)}`}`); if (!ok) failures.push(what); };
    const shown = () => tool('eval_js', { script: '!!(window.__tfReader && window.__tfReader.root && window.__tfReader.root())' }).then(String);
    await tool('navigate', { url: `${BASE}/article/essai` });
    await sleep(3500);
    screenshot('lecture-avant');
    check('la page n\'est pas en lecture au départ', /false/.test(await shown()), await shown());
    await tool('shortcut', { name: 'reader_mode' });
    await sleep(1500);
    screenshot('lecture');
    check('F9 affiche l\'article', /true/.test(await shown()), await shown());
    await tool('shortcut', { name: 'reader_mode' });
    await sleep(900);
    check('F9 rend la page', /false/.test(await shown()), await shown());
    check('moteur toujours là', (await tool('get_state')).engine === 'ready');
  } else if (part === 'traduction') {
    const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${JSON.stringify(detail)}`}`); if (!ok) failures.push(what); };
    // Entre deux pages, il n'y a rien à lire.
    const text = () => tool('eval_js', { script: 'document.body.innerText' }).then(String).catch(() => '');
    await tool('navigate', { url: `${BASE}/article/anglais` });
    await sleep(3000);
    const before = await text();
    // « Auto → français » : rien d'autre à demander, ni pour la page ni pour les modèles.
    await tool('translate_page', { automatic: true });
    // Moteur et modèle viennent de Mozilla (une trentaine de Mo), puis se chargent.
    const start = Date.now();
    let after = before;
    while (Date.now() - start < 240000 && !/conseil/i.test(after)) { await sleep(1500); after = await text(); }
    console.log(`       ${((Date.now() - start) / 1000).toFixed(0)} s, téléchargement compris : ${after.replace(/\s+/g, ' ').slice(0, 260)}`);
    screenshot('traduction');
    check('la page passe en français', /conseil/i.test(after) && !/The city council/.test(after), after.slice(0, 300));
    await tool('translate_page', { original: true });
    await sleep(800);
    check('l\'original revient tel quel', (await text()) === before, await text());
    const again = Date.now();
    await tool('translate_page');
    while (Date.now() - again < 60000 && !/conseil/i.test(await text())) await sleep(200);
    check(`la seconde fois, sans rien télécharger (${Date.now() - again} ms)`, Date.now() - again < 30000);
    const translated = async (wait) => { const from = Date.now(); while (Date.now() - from < wait && !/conseil/i.test(await text())) await sleep(300); return /conseil/i.test(await text()); };
    await tool('navigate', { url: `${BASE}/article/anglais?suite` });
    check('page suivante : traduite d\'elle-même', await translated(40000), await text());
    await tool('translate_page', { original: true });
    await sleep(3000);
    check('original demandé : la page n\'est pas retraduite', (await text()) === before, await text());
    await tool('navigate', { url: `${BASE}/article/essai` });
    await sleep(4000);
    check('page française : laissée telle quelle', /Les randonneurs retrouvent ce matin/.test(await text()), (await text()).slice(0, 200));
    await tool('translate_page', { automatic: false });
    await tool('navigate', { url: `${BASE}/article/anglais?coupee` });
    check('réglage coupé : plus rien n\'est traduit', !(await translated(6000)) && /The city council/.test(await text()), (await text()).slice(0, 200));
    check('moteur toujours là', (await tool('get_state')).engine === 'ready');
  } else if (part === 'mots-de-passe') {
    const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${JSON.stringify(detail)}`}`); if (!ok) failures.push(what); };
    const js = (script) => tool('eval_js', { script }).then((v) => { try { return typeof v === 'string' ? JSON.parse(v) : v; } catch { return v; } });
    const type = (keys) => execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Windows.Forms;[System.Windows.Forms.SendKeys]::SendWait('${keys}')`], { timeout: 30000 });
    /** Clic à `dy` pixels sous un champ : la page est centrée dans la fenêtre, avec la même marge en bas. */
    const clickField = async (name, dy) => {
      const box = await js(`(() => { const b = document.querySelector('[name=${name}]').getBoundingClientRect(); return { x: b.left + 60, y: ${dy === undefined ? 'b.top + b.height / 2' : `b.bottom + ${dy}`}, w: innerWidth, h: innerHeight }; })()`);
      return click(`([int]($r.L+($r.R-$r.L-${box.w})/2+${Math.round(box.x)})),([int]($r.B-($r.R-$r.L-${box.w})/2-${box.h}+${Math.round(box.y)}))`);
    };
    /** Bouton plein d'une proposition : la plus longue bande d'une même couleur vive, sous la barre d'adresse. */
    const clickFilled = () => execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Drawing;Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);[DllImport("user32.dll")] public static extern void mouse_event(int f,int x,int y,int d,int e);[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out RECT r);public struct RECT{public int L,T,R,B;}';$h=(Get-Process -Id ${child.pid}).MainWindowHandle;$r=New-Object W.U+RECT;[void][W.U]::GetWindowRect($h,[ref]$r);$w=640;$t=260;$i=New-Object System.Drawing.Bitmap $w,$t;$x0=$r.L+100;$y0=$r.T+95;[System.Drawing.Graphics]::FromImage($i).CopyFromScreen($x0,$y0,0,0,$i.Size);$best=0;$bx=0;$by=0;for($y=0;$y -lt $t;$y+=4){$run=0;$last=0;for($x=0;$x -lt $w;$x++){$p=$i.GetPixel($x,$y);$c=$p.ToArgb();$vif=([Math]::Max($p.R,[Math]::Max($p.G,$p.B))-[Math]::Min($p.R,[Math]::Min($p.G,$p.B))) -gt 60;if($vif -and $c -eq $last){$run++}else{$run=0};$last=$c;if($run -gt $best){$best=$run;$bx=$x-[int]($run/2);$by=$y}}};if($best -gt 50){[void][W.U]::SetCursorPos($x0+$bx,$y0+$by+4);Start-Sleep -Milliseconds 250;[W.U]::mouse_event(2,0,0,0,0);Start-Sleep -Milliseconds 40;[W.U]::mouse_event(4,0,0,0,0)};"$best,$bx,$by"`], { timeout: 60000 }).toString().trim();
    const values = () => js('({ u: document.querySelector("[name=identifiant]").value, p: document.querySelector("[name=secret]").value })');
    const vaultFiles = () => fs.readdirSync(dir, { recursive: true }).map(String).filter((file) => path.basename(file).startsWith('passwords'));
    await tool('navigate', { url: `${BASE}/connexion/form` });
    await sleep(2000);
    await clickField('identifiant');
    await sleep(600);
    type('alice');
    type('{TAB}');
    type('Lavande-4821');
    await sleep(400);
    const typed = await values();
    check('saisie dans le formulaire', typed.u === 'alice' && typed.p === 'Lavande-4821', typed);
    type('{ENTER}');
    await sleep(5000);
    screenshot('mots-de-passe-proposition');
    check('rien n\'est enregistré avant l\'accord', vaultFiles().length === 0, vaultFiles());
    console.log(`       bouton (${clickFilled()})`);
    await sleep(1500);
    screenshot('mots-de-passe-enregistre');
    const files = vaultFiles();
    check('« Enregistrer » crée le coffre', files.length > 0, files);
    const clear = files.filter((file) => { const bytes = fs.readFileSync(path.join(dir, file)); return bytes.includes('Lavande-4821') || bytes.includes('alice'); });
    check('rien en clair dans le coffre', files.length > 0 && clear.length === 0, clear);
    await tool('navigate', { url: `${BASE}/connexion/form` });
    await sleep(2500);
    const before = await values();
    await clickField('identifiant');
    await sleep(1300);
    screenshot('mots-de-passe-liste');
    const listed = await values();
    const quiet = await js('document.querySelector("[name=identifiant]").getAttribute("autocomplete")');
    check('la liste de Windows ne recouvre pas celle de TitanFox', quiet === 'off', quiet);
    check('rien n\'est rempli sans clic', !before.u && !before.p && !listed.u && !listed.p, { before, listed });
    await clickField('identifiant', 62);
    await sleep(1200);
    screenshot('mots-de-passe-rempli');
    const filled = await values();
    check('un clic dans la liste remplit le formulaire', filled.u === 'alice' && filled.p === 'Lavande-4821', filled);
    // Une autre origine (même ordinateur, autre nom) n'a droit à rien.
    await tool('navigate', { url: `${BASE.replace('127.0.0.1', 'autre.localhost')}/connexion/form` });
    await sleep(2500);
    await clickField('identifiant');
    await sleep(1300);
    screenshot('mots-de-passe-autre-site');
    await clickField('identifiant', 62);
    await sleep(900);
    const other = await values();
    check('un autre site n\'obtient rien', !other.u && !other.p, other);
    check('moteur toujours là', (await tool('get_state')).engine === 'ready');
  } else if (part === 'formulaires') {
    const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${JSON.stringify(detail)}`}`); if (!ok) failures.push(what); };
    await forms({ tool, sleep, base: BASE, dir, pid: child.pid, click, check, screenshot });
  } else if (part === 'assistant') {
    const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${typeof detail === 'string' ? detail : JSON.stringify(detail)}`}`); if (!ok) failures.push(what); };
    const call = httpClient(`http://127.0.0.1:${PORT}/mcp`, () => fs.readFileSync(path.join(dir, 'mcp-token'), 'utf8').trim());
    const version = await fetch(`http://127.0.0.1:${PORT + 2}/json/version`).then((r) => r.json()).catch((error) => error.message);
    check('débogage distant : le port DevTools répond', !!version.webSocketDebuggerUrl, version);
    await assistant({ call, check, screenshot, titanfox: true });
    check('moteur toujours là', (await tool('get_state')).engine === 'ready');
  } else if (part === 'optimisation') {
    const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${typeof detail === 'string' ? detail : JSON.stringify(detail)}`}`); if (!ok) failures.push(what); };
    // Règles du bloqueur installées.
    await sleep(6000);
    await optimisation({ server: syncServer, base: BASE, tool, check, screenshot, sleep, images: IMAGES });
    check('moteur toujours là', (await tool('get_state')).engine === 'ready');
  } else if (part === 'publicites') {
    // Règles du bloqueur installées.
    await sleep(6000);
    for (const name of ['clic-page', 'clic-liste', 'lien-detourne', 'vide-puis-pub', 'redirection', 'seule']) await scene(name, false);
    for (const name of ['lien', 'bouton', 'meme-site', 'vide-ecrite']) await scene(name, true);
  } else {
    for (const ms of [50, 300, 900]) {
      for (let i = 0; i < 8; i++) { await tool('open_tab', { url: `${BASE}/quitte/${ms}/${i}?ms=${ms}` }); await sleep(150); }
      await settle(`onglets quittés pendant leur chargement (${ms} ms)`);
      await closeOthers();
    }

    await tool('eval_js', { script: `for (let i = 0; i < 5; i++) window.open('${BASE}/fenetre/' + i + '?ms=400'); 1` }).catch((error) => console.log(error.message));
    await sleep(1500);
    await settle('fenêtres ouvertes par une page');
    await closeOthers();

    for (const [what, page] of [['un fichier', '/fichier'], ['une réponse vide', '/rien']]) {
      await tool('eval_js', { script: `window.open('${BASE}${page}?ms=200'); 1` }).catch((error) => console.log(error.message));
      await sleep(1500);
      await settle(`fenêtre vers ${what}`);
      await closeOthers();
    }

    // Le bloqueur réapplique ses règles vers la 20e seconde : des pages chargent pendant ce temps.
    const until = Date.now() + 40000;
    let count = 0;
    while (Date.now() < until) {
      await tool('open_tab', { url: `${BASE}/soutenu/${count++}?ms=${100 + (count % 5) * 200}` });
      await sleep(400);
      if (count % 12 === 0) { await settle(`charge soutenue (${count} pages)`); await closeOthers(); }
    }
    await settle(`charge soutenue (${count} pages)`);
  }
} catch (error) {
  failures.push(error.message);
  console.log(`ÉCHEC  ${error.stack}`);
  screenshot('erreur');
}
for (const file of ['shell.log', 'webview.log']) {
  console.log(`--- ${file}`);
  try { console.log(fs.readFileSync(path.join(dir, 'logs', file), 'utf8').slice(-3000)); } catch (error) { console.log(error.message); }
}
try { execFileSync('taskkill', ['/PID', String(child.pid), '/T', '/F'], { stdio: 'ignore' }); } catch {}
server.close();
syncServer?.stop();
console.log(failures.length ? `${failures.length} ÉCHEC(S)` : 'Tout va bien.');
process.exit(failures.length ? 1 : 0);

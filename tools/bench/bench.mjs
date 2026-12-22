// Banc d'essai TitanFox / Chromium / Edge, sous Windows.
//
//   node bench.mjs --titanfox <titanfox.exe> --chromium <chrome.exe>
//                  [--edge <msedge.exe>] [--speedometer <dossier du dépôt>]
//                  [--out <dossier>] [--rounds 5] [--parts demarrage,memoire]
//                  [--avant <autre titanfox.exe>]
//
// `--avant` ajoute une autre version de TitanFox, pour mesurer un changement.
// Chaque navigateur a un profil neuf, réchauffé par un premier lancement non
// compté. Les tours alternent entre les navigateurs : une machine qui ralentit
// pénalise tout le monde. Seuls les processus lancés ici sont arrêtés.
import { spawn, execFileSync } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { chromium } from 'playwright-core';

const opt = Object.fromEntries(process.argv.slice(2).join(' ').split('--').filter(Boolean)
  .map((part) => { const [key, ...value] = part.trim().split(' '); return [key, value.join(' ')]; }));
const OUT = path.resolve(opt.out || 'resultats');
const ROUNDS = Number(opt.rounds || 5);
const TABS = 10;
// Parties à mesurer : demarrage, memoire, requetes, chargement, speedometer (toutes par défaut).
const part = (name) => !opt.parts || opt.parts.split(',').includes(name);
const SITES = ['https://www.lemonde.fr/', 'https://www.theguardian.com/international', 'https://edition.cnn.com/',
  'https://www.theverge.com/', 'https://en.wikipedia.org/wiki/Web_browser', 'https://github.com/servo/servo'];
fs.rmSync(OUT, { recursive: true, force: true });
fs.mkdirSync(OUT, { recursive: true });
const PROFILES = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-bench-'));
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const log = (...args) => console.log(new Date().toISOString().slice(11, 19), ...args);

// --- Pages locales ---------------------------------------------------------
const waiting = new Map();
const seen = new Map();
function beacon(name) {
  if (seen.has(name)) return Promise.resolve(seen.get(name));
  return new Promise((resolve) => waiting.set(name, resolve));
}
const MIME = { html: 'text/html', js: 'text/javascript', mjs: 'text/javascript', css: 'text/css', svg: 'image/svg+xml', json: 'application/json', png: 'image/png' };
const server = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://localhost');
  const id = url.searchParams.get('id');
  if (url.pathname === '/peint') {
    seen.set(id, url.searchParams.has('temps') ? url.searchParams.get('temps').split(',').map(Number) : performance.now());
    waiting.get(id)?.(seen.get(id));
    res.end();
  } else if (url.pathname === '/page') {
    // Page moyenne : 2 000 blocs et 20 Mo d'objets, signalée une fois peinte.
    res.setHeader('Content-Type', 'text/html; charset=utf-8');
    res.end(`<!doctype html><title>Page ${id}</title><body><script>
      const poids = Number('${url.searchParams.get('poids') || 0}');
      window.donnees = Array.from({ length: poids * 1000 }, (_, i) => ({ i, texte: 'ligne ' + i }));
      for (let i = 0; i < poids * 10; i++) { const p = document.createElement('p'); p.textContent = 'Paragraphe ' + i + ' lorem ipsum'; document.body.append(p); }
      requestAnimationFrame(() => setTimeout(() => fetch('/peint?id=${id}')));
      if (document.hidden) setTimeout(() => fetch('/peint?id=${id}'), 500);
    </script>`);
  } else if (url.pathname === '/ressources') {
    // 600 petites requêtes, cinq fois : le coût du bloqueur par requête s'y
    // voit. La page se chronomètre seule : piloté par le port de débogage,
    // Chromium ralentit de façon erratique sur une telle rafale.
    res.setHeader('Content-Type', 'text/html');
    res.end(`<!doctype html><title>600 requêtes</title><script>(async () => {
      const temps = [];
      await new Promise((ok) => setTimeout(ok, 3000));
      for (let tour = 0; tour < 6; tour++) {
        const debut = performance.now();
        await Promise.all(Array.from({ length: 600 }, (_, i) => fetch('/r/' + tour + '/' + i, { cache: 'no-store' }).then((r) => r.text())));
        if (tour) temps.push(performance.now() - debut);
      }
      fetch('/peint?id=${id}&temps=' + temps.join(','));
    })()</script>`);
  } else if (url.pathname.startsWith('/r/')) {
    res.setHeader('Content-Type', 'application/json');
    res.end('{"ok":true}');
  } else if (opt.speedometer) {
    const file = path.join(opt.speedometer, decodeURIComponent(url.pathname), url.pathname.endsWith('/') ? 'index.html' : '');
    if (!path.resolve(file).startsWith(path.resolve(opt.speedometer)) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) { res.statusCode = 404; return res.end(); }
    res.setHeader('Content-Type', MIME[path.extname(file).slice(1)] || 'application/octet-stream');
    fs.createReadStream(file).pipe(res);
  } else { res.statusCode = 404; res.end(); }
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const BASE = `http://127.0.0.1:${server.address().port}`;

// --- Navigateurs -----------------------------------------------------------
const profile = (name) => { const dir = path.join(PROFILES, name); fs.mkdirSync(dir, { recursive: true }); return dir; };
function titanfox(name, settings, exe = opt.titanfox) {
  const dir = profile(name);
  // Pas de session rouverte (Chromium n'en rouvre pas) ni de recherche de mise à jour.
  fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({ restore_session: false, check_updates: false, addons_auto_update: false, background_prompt_done: true, ...settings }));
  return { name, dir, titan: true, start: (urls, port) => spawn(exe, urls, { stdio: 'ignore', env: { ...process.env,
    TITANFOX_PROFILE_DIR: dir, TITANFOX_CHRONO: '1', ...(port ? { WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` } : {}) } }) };
}
function chrome(name, exe) {
  const dir = profile(name);
  return { name, dir, start: (urls, port) => spawn(exe, [`--user-data-dir=${dir}`, '--no-first-run', '--no-default-browser-check',
    '--window-size=1280,820', ...(port ? [`--remote-debugging-port=${port}`] : []), ...urls], { stdio: 'ignore' }) };
}
const browsers = [
  titanfox('TitanFox', {}),
  titanfox('TitanFox sans bloqueur', { adblock_enabled: false }),
  ...(opt.avant ? [titanfox('TitanFox avant', {}, opt.avant), titanfox('TitanFox sans en-têtes', { privacy: { send_gpc: false, send_dnt: false, block_beacons: false, strict_referrer: false } })] : []),
  chrome('Chromium', opt.chromium),
  ...(opt.edge ? [chrome('Edge', opt.edge)] : []),
];
const results = Object.fromEntries(browsers.map((b) => [b.name, { demarrage: [], memoire1: [], memoire10: [], charges10: [], repos: [], ressources: [], speedometer: [], sites: {} }]));

function processes() {
  const json = execFileSync('powershell', ['-NoProfile', '-Command',
    `$ws=@{}; Get-CimInstance Win32_PerfRawData_PerfProc_Process | % { $ws[[int]$_.IDProcess]=$_.WorkingSetPrivate };
     Get-CimInstance Win32_Process | % { [pscustomobject]@{pid=$_.ProcessId;ppid=$_.ParentProcessId;name=$_.Name;ws=$ws[[int]$_.ProcessId];cpu=($_.KernelModeTime+$_.UserModeTime)/10000} } | ConvertTo-Json -Compress`],
  { maxBuffer: 1 << 26 }).toString();
  return JSON.parse(json);
}
function tree(root) {
  const all = processes(), found = all.filter((p) => p.pid === root);
  for (let i = 0; i < found.length; i++) found.push(...all.filter((p) => p.ppid === found[i].pid && !found.includes(p)));
  return found;
}
const memory = (list) => list.reduce((sum, p) => sum + (p.ws || 0), 0) / 1048576;
const cpu = (list) => list.reduce((sum, p) => sum + p.cpu, 0);
async function stop(child) {
  const pids = tree(child.pid).map((p) => p.pid);
  try { execFileSync('taskkill', ['/PID', String(child.pid)], { stdio: 'ignore' }); } catch {}
  for (let i = 0; i < 20 && child.exitCode === null; i++) await sleep(250);
  const clean = child.exitCode !== null;
  await sleep(1500);
  for (const pid of pids) { try { execFileSync('taskkill', ['/F', '/PID', String(pid)], { stdio: 'ignore' }); } catch {} }
  await sleep(1000);
  return clean;
}
let counter = 0, nextPort = 9400;
const timeout = (promise, ms, what) => Promise.race([promise, sleep(ms).then(() => { throw new Error(`délai dépassé : ${what}`); })]);
function screenshot(name) {
  try {
    execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; [System.Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size); $i.Save('${path.join(OUT, name + '.png')}')`]);
  } catch (error) { log('capture impossible', error.message); }
}
const attempt = async (what, job) => { try { return await job(); } catch (error) { log(`ÉCHEC ${what} :`, error.message); (results.echecs ??= []).push(`${what} : ${error.message}`); } };
// WebView2 ignore la variable d'environnement dans un processus administrateur
// (machines de GitHub) : la stratégie de la machine, elle, est lue. Sans
// droits d'administrateur, l'écriture échoue et la variable suffit.
const POLICY = 'HKLM\\SOFTWARE\\Policies\\Microsoft\\Edge\\WebView2\\AdditionalBrowserArguments';
function debugPolicy(port) {
  const args = port ? ['add', POLICY, '/v', 'titanfox-webview.exe', '/d', `--remote-debugging-port=${port}`, '/f'] : ['delete', POLICY, '/v', 'titanfox-webview.exe', '/f'];
  try { execFileSync('reg', args, { stdio: 'ignore' }); } catch {}
}
async function withBrowser(browser, job, opened) {
  const port = browser.titan ? 9399 : nextPort++;
  const id = `c${counter++}`;
  if (browser.titan) debugPolicy(port);
  const child = browser.start([`${BASE}/page?id=${id}`], port);
  try {
    await timeout(beacon(id), 180000, 'ouverture');
    if (opened) await opened();
    const cdp = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
    const page = cdp.contexts().flatMap((c) => c.pages()).find((p) => p.url().includes(`id=${id}`));
    if (!page) throw new Error('page introuvable');
    const value = await job(page, cdp);
    await cdp.close().catch(() => {});
    return value;
  } finally { if (browser.titan) debugPolicy(null); await stop(child); }
}

// --- Réchauffe : listes de filtres téléchargées, extension du bloqueur installée -------
for (const browser of browsers) {
  await attempt(`réchauffe ${browser.name}`, () => withBrowser(browser, async (page, cdp) => {
    results[browser.name].version = cdp.version();
    results[browser.name].agent = await page.evaluate(() => navigator.userAgent);
  }, async () => {
    // Avant de se connecter : la réchauffe a lieu même si la connexion échoue.
    await sleep(browser.titan ? 45000 : 10000);
    screenshot(browser.name.replaceAll(' ', '-'));
  }));
  log(browser.name, results[browser.name].version);
}
if (part('chargement')) for (const browser of browsers) {
  await attempt(`pub ${browser.name}`, async () => {
    results[browser.name].pubBloquee = await withBrowser(browser, async (page) => {
      await page.goto('https://example.com/');
      return page.evaluate(() => new Promise((resolve) => { const s = document.createElement('script'); s.src = 'https://securepubads.g.doubleclick.net/tag/js/gpt.js'; s.onload = () => resolve(false); s.onerror = () => resolve(true); document.head.append(s); }));
    });
    log(browser.name, 'publicité bloquée :', results[browser.name].pubBloquee);
  });
}

// Étapes notées par le shell et le moteur (`TITANFOX_CHRONO`), en ms depuis le lancement.
function etapes(browser, epoch) {
  const steps = (results[browser.name].etapes ??= {});
  for (const file of ['shell.log', 'webview.log']) {
    let text = '';
    try { text = fs.readFileSync(path.join(browser.dir, 'logs', file), 'utf8'); } catch {}
    const once = new Set();
    for (const [, at, step] of text.matchAll(/chrono (\d+) (.+)/g)) {
      if (!once.has(step)) (steps[step] ??= []).push(Number(at) - epoch);
      once.add(step);
    }
  }
}

// --- 1. Démarrage : du lancement du processus à la première image de la page ----
if (part('demarrage')) for (let round = 0; round < ROUNDS + 3; round++) for (const browser of browsers) {
  await attempt(`démarrage ${browser.name}`, async () => {
    const id = `d${counter++}`, start = performance.now(), epoch = Date.now();
    const child = browser.start([`${BASE}/page?id=${id}`]);
    try { results[browser.name].demarrage.push(await timeout(beacon(id), 60000, 'première image') - start); await sleep(1500); }
    finally { results[browser.name].arretPropre = await stop(child); }
    if (browser.titan) etapes(browser, epoch);
  });
}
log('démarrage', Object.fromEntries(browsers.map((b) => [b.name, results[b.name].demarrage.map(Math.round)])));

// --- 2. Mémoire (jeu de travail privé de tous les processus) et processeur au repos ---
if (part('memoire')) for (let round = 0; round < 3; round++) for (const browser of browsers) for (const count of [1, TABS]) {
  await attempt(`mémoire ${count} ${browser.name}`, async () => {
    const ids = Array.from({ length: count }, () => `m${counter++}`);
    const child = browser.start(ids.map((id) => `${BASE}/page?poids=100&id=${id}`));
    try {
      await timeout(Promise.any(ids.map(beacon)), 60000, 'onglets');
      await sleep(25000);
      const before = tree(child.pid), r = results[browser.name];
      if (count === 1) {
        r.memoire1.push(memory(before));
        await sleep(20000);
        r.repos.push(Math.max(0, cpu(tree(child.pid)) - cpu(before)) / 200);
      } else { r.memoire10.push(memory(before)); r.charges10.push(ids.filter((id) => seen.has(id)).length); }
      if (round === 0) (r.processus ??= {})[count] = before.map((p) => `${p.name} ${Math.round((p.ws || 0) / 1048576)}`);
    } finally { await stop(child); }
  });
}
if (part('requetes')) for (let round = 0; round < 3; round++) for (const browser of browsers) {
  await attempt(`600 requêtes ${browser.name}`, async () => {
    const id = `r${counter++}`, child = browser.start([`${BASE}/ressources?id=${id}`]);
    try { results[browser.name].ressources.push(...await timeout(beacon(id), 90000, '600 requêtes')); }
    finally { await stop(child); }
  });
}
log('mémoire', Object.fromEntries(browsers.map((b) => [b.name, [results[b.name].memoire1, results[b.name].memoire10, results[b.name].charges10].flat().map(Math.round)])));

// --- 3. Chargement de sites réels, sans cache ---------------
if (part('chargement')) for (let round = 0; round < 3; round++) for (const browser of browsers) {
  await attempt(`chargement ${browser.name}`, () => withBrowser(browser, async (page) => {
    const session = await page.context().newCDPSession(page);
    await session.send('Network.enable');
    await session.send('Network.setCacheDisabled', { cacheDisabled: true });
    let bytes = 0, requests = 0;
    session.on('Network.loadingFinished', (e) => { bytes += e.encodedDataLength; });
    session.on('Network.requestWillBeSent', () => { requests++; });
    await sleep(2000);
    for (const site of SITES) await attempt(`${site} ${browser.name}`, async () => {
      bytes = requests = 0;
      await page.goto(site, { waitUntil: 'load', timeout: 60000 });
      await sleep(4000);
      const timing = await page.evaluate(() => { const n = performance.getEntriesByType('navigation')[0]; return { dcl: n.domContentLoadedEventEnd, load: n.loadEventStart, fcp: performance.getEntriesByName('first-contentful-paint')[0]?.startTime ?? null, titre: document.title }; });
      (results[browser.name].sites[site] ??= []).push({ ...timing, mo: bytes / 1048576, requetes: requests });
      if (round === 0 && browser.titan) screenshot(`fenetre-${browser.name.replaceAll(' ', '-')}-${new URL(site).hostname}`);
      if (round === 0) await page.screenshot({ path: path.join(OUT, `site-${browser.name.replaceAll(' ', '-')}-${new URL(site).hostname}.png`) }).catch(() => {});
    });
  }));
}

// --- 4. Speedometer 3.1 (servi en local) ----------------------------------------------
if (opt.speedometer && part('speedometer')) for (let round = 0; round < 3; round++) for (const browser of browsers) {
  await attempt(`Speedometer ${browser.name}`, () => withBrowser(browser, async (page) => {
    await page.goto(`${BASE}/index.html?startAutomatically=true`, { timeout: 60000 });
    await page.waitForFunction(() => location.hash === '#summary' && parseFloat(document.querySelector('#result-number')?.textContent) > 0, null, { timeout: 900000, polling: 2000 });
    const score = parseFloat(await page.textContent('#result-number'));
    results[browser.name].speedometer.push(score);
    log('Speedometer', browser.name, score);
  }));
}

// --- Compte rendu ----------------------------------------------------------------------
const median = (list) => { const s = [...list].filter((v) => v != null).sort((a, b) => a - b); return s.length ? (s[(s.length - 1) >> 1] + s[s.length >> 1]) / 2 : null; };
const show = (list, digits = 0) => list.length ? `${median(list).toFixed(digits)} (${Math.min(...list).toFixed(digits)}–${Math.max(...list).toFixed(digits)})` : '—';
const sum = (b, key) => { const values = SITES.map((s) => median((results[b.name].sites[s] ?? []).map((v) => v[key]))); return values.some((v) => v == null) ? '—' : values.reduce((x, y) => x + y, 0).toFixed(key === 'mo' ? 1 : 0); };
const row = (label, cell) => `| ${label} | ${browsers.map((b) => cell(b, results[b.name])).join(' | ')} |`;
const report = [
  `Machine : ${os.cpus()[0].model}, ${os.cpus().length} cœurs, ${Math.round(os.totalmem() / 2 ** 30)} Go, Windows ${os.release()}. Médiane (min–max).`, '',
  `| | ${browsers.map((b) => b.name).join(' | ')} |`, `| --- |${browsers.map(() => ' --- |').join('')}`,
  row('Moteur', (b, r) => r.version ?? '—'),
  row('Script publicitaire bloqué', (b, r) => ({ true: 'oui', false: 'non' })[r.pubBloquee] ?? '—'),
  row('Démarrage → première image (ms)', (b, r) => show(r.demarrage)),
  row('Mémoire, 1 onglet (Mo)', (b, r) => show(r.memoire1)),
  row(`Mémoire, ${TABS} onglets (Mo)`, (b, r) => show(r.memoire10)),
  row(`Onglets réellement chargés sur ${TABS}`, (b, r) => show(r.charges10)),
  row('Processeur au repos (% d\'un cœur)', (b, r) => show(r.repos, 1)),
  row('600 requêtes locales (ms)', (b, r) => show(r.ressources)),
  row('Speedometer 3.1 (plus = mieux)', (b, r) => show(r.speedometer, 2)),
  row('Sites : premier affichage, total (ms)', (b) => sum(b, 'fcp')),
  row('Sites : chargement, total (ms)', (b) => sum(b, 'load')),
  row('Sites : données, total (Mo)', (b) => sum(b, 'mo')),
  row('Sites : requêtes, total', (b) => sum(b, 'requetes')),
  ...browsers.filter((b) => results[b.name].etapes).flatMap((b) => ['', `Démarrage de ${b.name}, étapes (ms) : ` + Object.entries(results[b.name].etapes)
    .map(([step, times]) => [step, median(times)]).sort((x, y) => x[1] - y[1]).map(([step, time]) => `${step} ${Math.round(time)}`).join(' · ')]),
  '', ...(results.echecs?.length ? ['Échecs :', ...results.echecs.map((e) => `- ${e}`)] : ['Aucun échec.']),
].join('\n');
fs.writeFileSync(path.join(OUT, 'resultats.json'), JSON.stringify(results, null, 1));
fs.writeFileSync(path.join(OUT, 'resultats.md'), report);
for (const b of browsers.filter((b) => b.titan)) for (const dir of [path.join(b.dir, 'logs')]) if (fs.existsSync(dir)) fs.cpSync(dir, path.join(OUT, 'journaux', b.name.replaceAll(' ', '-')), { recursive: true });
console.log(report);
server.close();
await sleep(1000);
try { fs.rmSync(PROFILES, { recursive: true, force: true }); } catch {}
process.exit(0);

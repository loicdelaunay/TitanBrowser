// Parties « telechargements », « telechargements-classiques » et « actualiser »
// de onglets.mjs : fichiers qu'une page fabrique, envoie en réponse à un
// formulaire ou réserve aux connectés ; rechargements sans le cache.
import fs from 'node:fs';
import path from 'node:path';
import { execFileSync } from 'node:child_process';

const BIG = 6 * 1024 * 1024;
const counts = {};
const page = (title, body) => `<!doctype html><title>${title}</title>${body}`;

/** Répond aux adresses de ces parties ; `false` : ce n'en est pas une. */
export async function serve(req, res, url, sleep) {
  const seen = `${req.method} ${url.pathname}`;
  const html = (body) => { res.setHeader('Content-Type', 'text/html; charset=utf-8'); res.end(page(url.pathname, body)); return true; };
  const file = (name, body) => {
    res.setHeader('Content-Type', 'application/octet-stream');
    res.setHeader('Content-Disposition', `attachment; filename="${name}"`);
    res.end(body);
    return true;
  };
  counts[seen] = (counts[seen] ?? 0) + 1;
  switch (url.pathname) {
    case '/t/fabrique':
      return html(`<script>setTimeout(() => { const a = document.createElement('a'); a.href = URL.createObjectURL(new Blob(['fabrique'])); a.download = 'cle.json'; document.body.append(a); a.click(); }, 400)</script>`);
    case '/t/formulaire':
      return html(`<form method="post" action="/t/reponse"><input name="mois" value="mars"></form><script>setTimeout(() => document.forms[0].submit(), 400)</script>`);
    case '/t/cadre':
      return html(`<iframe name="cache" hidden></iframe><form method="post" target="cache" action="/t/reponse-cadre"><input name="mois" value="avril"></form><script>setTimeout(() => document.forms[0].submit(), 400)</script>`);
    case '/t/reponse':
    case '/t/reponse-cadre': {
      let body = '';
      for await (const part of req) body += part;
      if (req.method !== 'POST') { res.statusCode = 405; res.end('formulaire attendu'); return true; }
      return file(`${url.pathname.slice(3)}.csv`, body);
    }
    case '/t/connecte':
      return html(`<script>document.cookie = 'session=ouverte; path=/'; setTimeout(() => { location.href = '/t/reserve' }, 400)</script>`);
    case '/t/reserve': {
      if (!/session=ouverte/.test(req.headers.cookie ?? '')) { res.statusCode = 403; res.end('refusé'); return true; }
      return file('reserve.bin', 'reserve');
    }
    case '/t/lent':
      return html(`<script>setTimeout(() => { location.href = '/t/gros' }, 400)</script>`);
    case '/t/gros': {
      res.setHeader('Content-Length', BIG);
      res.setHeader('Content-Type', 'application/octet-stream');
      res.setHeader('Content-Disposition', 'attachment; filename="gros.bin"');
      for (let sent = 0; sent < BIG && !res.destroyed; sent += BIG / 24) { res.write(Buffer.alloc(BIG / 24, 7)); await sleep(120); }
      res.end();
      return true;
    }
    case '/t/cache':
      return html(`<h1>Cache</h1><script src="/t/garde.js"></script>`);
    case '/t/garde.js':
      res.setHeader('Content-Type', 'text/javascript');
      res.setHeader('Cache-Control', 'public, max-age=3600');
      res.end('window.garde = 1');
      return true;
    default:
      return false;
  }
}

const list = (dir) => {
  const found = fs.readdirSync(dir, { recursive: true }).map(String).find((file) => path.basename(file) === 'downloads.json');
  try { return JSON.parse(fs.readFileSync(path.join(dir, found), 'utf8')).downloads; } catch { return []; }
};

export async function downloads({ tool, tabs, sleep, base, dir, folder, classic, check, screenshot }) {
  const read = (name) => { try { return fs.readFileSync(path.join(folder, name), 'utf8'); } catch { return null; } };
  const until = async (test, seconds = 15) => {
    for (let end = Date.now() + seconds * 1000; Date.now() < end; await sleep(150)) if (test()) return true;
    return test();
  };
  const entry = (name) => list(dir).find((download) => download.name === name);
  const done = (name) => entry(name)?.state === 'Completed';
  const kind = classic ? 'Browser' : 'Http';

  for (const [what, address, name, content, by] of [
    ['fichier fabriqué par la page', 'fabrique', 'cle.json', 'fabrique', 'Browser'],
    ['réponse à un formulaire', 'formulaire', 'reponse.csv', 'mois=mars', 'Browser'],
    ['formulaire dans un cadre caché', 'cadre', 'reponse-cadre.csv', 'mois=avril', 'Browser'],
    ['fichier réservé aux connectés', 'connecte', 'reserve.bin', 'reserve', kind],
  ]) {
    await tool('navigate', { url: `${base}/t/${address}` });
    await until(() => done(name) && read(name) === content);
    check(what, read(name) === content && done(name) && entry(name)?.kind === by, { lu: read(name), liste: list(dir).map(({ name, kind, state }) => ({ name, kind, state })) });
  }

  // Gros fichier : son avancement se voit, et le mode classique ne demande rien deux fois.
  // Depuis une page neuve : un second téléchargement sans clic demande l'accord, comme dans Chrome.
  await tool('navigate', { url: `${base}/t/lent` });
  await sleep(2200);
  screenshot(classic ? 'classique' : 'gestionnaire');
  await until(() => done('gros.bin'), 60);
  const size = fs.existsSync(path.join(folder, 'gros.bin')) ? fs.statSync(path.join(folder, 'gros.bin')).size : 0;
  check('gros fichier entier', size === BIG && entry('gros.bin')?.kind === kind, { size, entry: entry('gros.bin') });
  const asked = counts['GET /t/gros'];
  check(classic ? 'demandé une seule fois au site' : 'redemandé par le gestionnaire', classic ? asked === 1 : asked > 1, asked);
  const left = fs.readdirSync(folder).filter((file) => !['cle.json', 'reponse.csv', 'reponse-cadre.csv', 'reserve.bin', 'gros.bin'].includes(file));
  check('aucun reste dans le dossier', left.length === 0, left);
  check('aucun onglet en trop', (await tabs()).length === 1, await tabs());
  check('moteur toujours là', (await tool('get_state')).engine === 'ready');
}

/** Passe la souris à `x`, `y` du coin de la fenêtre, sans cliquer. */
export const hover = (pid, x, y) => press(pid, x, y, null);

/** Clic de souris (`right` : droit) à `x`, `y` du coin de la fenêtre. */
export function press(pid, x, y, right = false) {
  const [down, up] = right === null ? [1, 1] : right ? [8, 16] : [2, 4];
  execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);[DllImport("user32.dll")] public static extern void mouse_event(int f,int x,int y,int d,int e);[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out RECT r);[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);public struct RECT{public int L,T,R,B;}';$h=(Get-Process -Id ${pid}).MainWindowHandle;$r=New-Object W.U+RECT;[void][W.U]::GetWindowRect($h,[ref]$r);[void][W.U]::SetForegroundWindow($h);[void][W.U]::SetCursorPos($r.L+${x},$r.T+${y});Start-Sleep -Milliseconds 250;[W.U]::mouse_event(${down},0,0,0,0);Start-Sleep -Milliseconds 40;[W.U]::mouse_event(${up},0,0,0,0)`], { timeout: 30000 });
}

export async function reloads({ tool, sleep, base, pid, check, screenshot }) {
  const asked = () => counts['GET /t/garde.js'] ?? 0;
  const js = (script) => tool('eval_js', { script }).then(String);
  await tool('navigate', { url: `${base}/t/cache` });
  await sleep(1500);
  const first = asked();
  await tool('navigate', { url: `${base}/accueil` });
  await sleep(800);
  await tool('navigate', { url: `${base}/t/cache` });
  await sleep(1200);
  check('le script vient du cache', first === 1 && asked() === 1, { first, now: asked() });
  await tool('shortcut', { name: 'hard_reload' });
  await sleep(1800);
  check('Ctrl+Maj+R le redemande au site', asked() === 2, asked());
  // Le menu du clic droit : lignes de 36 pixels, sous le pointeur.
  const button = [104, 66];
  press(pid, ...button, true);
  await sleep(900);
  screenshot('menu-actualiser');
  press(pid, button[0] + 90, button[1] + 97);
  await sleep(2500);
  check('« Vider tout le cache et actualiser » aussi', asked() === 3, asked());
  await js(`document.cookie = 'session=ouverte; path=/; max-age=9999'; localStorage.setItem('garde', 'oui'); 1`);
  press(pid, ...button, true);
  await sleep(900);
  press(pid, button[0] + 90, button[1] + 142);
  await sleep(900);
  screenshot('menu-donnees-du-site');
  const before = await js(`document.cookie + '|' + localStorage.getItem('garde')`);
  press(pid, button[0] + 90, button[1] + 53);
  await sleep(2500);
  const after = await js(`document.cookie + '|' + localStorage.getItem('garde')`);
  check('« Effacer les données du site » demande confirmation', /session=ouverte\|oui/.test(before), before);
  check('cookies et données du site effacés', !/session/.test(after) && /null/.test(after), after);
  check('page rechargée', (await js('window.garde + 0')).includes('1') && asked() >= 4, asked());
  screenshot('actualiser-fin');
}

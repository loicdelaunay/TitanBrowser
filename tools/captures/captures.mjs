// Captures du README : la version publiée de TitanFox, sous Windows, mise en
// scène fonction par fonction.
//
//   node captures.mjs <titanfox.exe> <dossier> [scènes, séparées par des virgules]
//
// Chaque scène a son profil neuf (réglages, onglets, historique). Le navigateur
// est piloté par son interface d'automatisation (MCP) et par de vrais clics.
// Les coordonnées sont celles de l'intérieur de la fenêtre (1440 × 900).
import { spawn, execFileSync } from 'node:child_process';
import { DatabaseSync } from 'node:sqlite';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const [exe, out = 'captures', only = ''] = process.argv.slice(2);
const PORT = 47812;
const [WIDTH, HEIGHT] = [1440, 900];
const ORANGE = { seed: 0xff7a1a };
fs.mkdirSync(out, { recursive: true });
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

// --- Windows : un seul PowerShell, gardé ouvert -------------------------------
const shell = spawn('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-Command', '-'], { stdio: ['pipe', 'pipe', 'inherit'] });
let heard = '';
shell.stdout.on('data', (data) => { heard += data; });
async function ps(code) {
  const mark = `##${Math.random().toString(36).slice(2)}##`;
  heard = '';
  shell.stdin.write(`${code.replaceAll('\n', ' ')}\nWrite-Output '${mark}'\n`);
  for (let i = 0; i < 600 && !heard.includes(mark); i++) await sleep(50);
  return heard.split(mark)[0].trim();
}
fs.writeFileSync(path.join(os.tmpdir(), 'w.cs'), `using System;using System.Runtime.InteropServices;using System.Text;
public static class W{
[StructLayout(LayoutKind.Sequential)]public struct R{public int L,T,Ri,B;}[StructLayout(LayoutKind.Sequential)]public struct P{public int X,Y;}
[StructLayout(LayoutKind.Sequential,CharSet=CharSet.Ansi)]public struct D{[MarshalAs(UnmanagedType.ByValTStr,SizeConst=32)]public string n;public short sv,dv,sz,ex;public int f,px,py,o,fo;public short c,du,yr,tt,co;[MarshalAs(UnmanagedType.ByValTStr,SizeConst=32)]public string fn;public short lp;public int bpp,w,h,fl,fr,a,b,cc,d,e,g,hh,i;}
[DllImport("user32.dll")]public static extern bool SetProcessDPIAware();
[DllImport("user32.dll")]public static extern int EnumDisplaySettings(string n,int m,ref D d);[DllImport("user32.dll")]public static extern int ChangeDisplaySettings(ref D d,int f);
[DllImport("user32.dll")]public static extern bool SetCursorPos(int x,int y);[DllImport("user32.dll")]public static extern void mouse_event(int f,int x,int y,int d,int e);
[DllImport("user32.dll")]public static extern bool GetWindowRect(IntPtr h,out R r);[DllImport("user32.dll")]public static extern bool GetClientRect(IntPtr h,out R r);[DllImport("user32.dll")]public static extern bool ClientToScreen(IntPtr h,ref P p);
[DllImport("user32.dll")]public static extern bool SetWindowPos(IntPtr h,IntPtr a,int x,int y,int w,int t,uint f);[DllImport("user32.dll")]public static extern bool SetForegroundWindow(IntPtr h);
[DllImport("user32.dll")]public static extern IntPtr GetForegroundWindow();
public delegate bool E(IntPtr h,IntPtr l);[DllImport("user32.dll")]public static extern bool EnumWindows(E e,IntPtr l);[DllImport("user32.dll")]public static extern uint GetWindowThreadProcessId(IntPtr h,out uint p);[DllImport("user32.dll")]public static extern bool IsWindowVisible(IntPtr h);[DllImport("user32.dll",CharSet=CharSet.Unicode)]public static extern int GetWindowText(IntPtr h,StringBuilder s,int n);
public static string Screen(int w,int h){D d=new D();d.sz=(short)Marshal.SizeOf(typeof(D));string all="";D best=d;bool ok=false;for(int i=0;EnumDisplaySettings(null,i,ref d)!=0;i++){if(d.w>=w&&d.h>=h&&(!ok||d.w<best.w)){best=d;ok=true;}if(all.IndexOf(d.w+"x"+d.h)<0)all+=" "+d.w+"x"+d.h;}int r=ok?ChangeDisplaySettings(ref best,0):-9;return "choix "+(ok?best.w+"x"+best.h:"aucun")+" resultat "+r+" ; possibles"+all;}
public static string List(uint pid){string s="";EnumWindows((h,l)=>{uint p;GetWindowThreadProcessId(h,out p);if(p==pid&&IsWindowVisible(h)){var t=new StringBuilder(200);GetWindowText(h,t,200);R r;GetWindowRect(h,out r);if(r.Ri-r.L>400)s+=h+"|"+t+"\\n";}return true;},IntPtr.Zero);return s;}
public static void Fit(IntPtr h,int w,int t){R r,c;GetWindowRect(h,out r);GetClientRect(h,out c);int bw=(r.Ri-r.L)-c.Ri,bh=(r.B-r.T)-c.B;SetForegroundWindow(h);SetWindowPos(h,IntPtr.Zero,40,30,w+bw,t+bh,0x44);}
public static P At(IntPtr h,int x,int y){P p=new P();p.X=x;p.Y=y;ClientToScreen(h,ref p);return p;}
}`);
console.log(await ps(`Add-Type -Path '${path.join(os.tmpdir(), 'w.cs')}'; Add-Type -AssemblyName System.Windows.Forms,System.Drawing; [void][W]::SetProcessDPIAware(); [W]::Screen(1600,1000)`));
await sleep(1500);

// --- Pages d'essai -------------------------------------------------------------
const article = `<!doctype html><html lang="fr"><title>Le Journal d'essai</title><link rel="icon" href="data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><rect width='32' height='32' rx='7' fill='%231f6f54'/><text x='16' y='23' font-size='19' text-anchor='middle' fill='white' font-family='Georgia'>J</text></svg>">
<style>body{margin:0;font:18px/1.6 Georgia,serif;color:#1d1d1f;background:#fff}header{border-bottom:3px double #222;text-align:center;font-size:44px;padding:18px}main{display:grid;grid-template-columns:1fr 300px;gap:36px;max-width:1080px;margin:26px auto}h1{line-height:1.2;margin:0 0 12px}aside div,.pub{background:#ffe9a8;border:2px dashed #d3a100;border-radius:8px;padding:26px;font:600 20px system-ui;text-align:center}aside div{height:220px;margin-bottom:20px}.photo{height:260px;border-radius:8px;background:linear-gradient(#9fd0ee,#e9f5ff 55%,#5d8a55 56%,#3e6a3c)}</style>
<header>Le Journal d'essai</header><main><section><h1>Le sentier des crêtes rouvre après deux ans de travaux</h1><p>Les randonneurs retrouvent ce matin les douze kilomètres du sentier, refait à neuf par une équipe de bénévoles.</p><div class="photo"></div><p>Trois passerelles en bois remplacent les anciennes, et un refuge accueille désormais les marcheurs surpris par l'orage.</p><p>La traversée complète demande environ cinq heures, sans difficulté particulière en été.</p></section><aside><div id="encart">Abonnez-vous à notre lettre !</div></aside></main>
<script>for (const u of ['https://securepubads.g.doubleclick.net/tag/js/gpt.js','https://www.googletagmanager.com/gtag/js?id=G-0','https://connect.facebook.net/en_US/fbevents.js','https://static.criteo.net/js/ld/publishertag.js','https://cdn.taboola.com/libtrc/essai/loader.js','https://www.google-analytics.com/analytics.js']) { const s = document.createElement('script'); s.src = u; document.head.append(s); }
document.addEventListener('click', () => window.open('http://autre.localhost:' + location.port + '/gagnez'));</script>`;
/** Taille en Mo, vitesse de chaque connexion en Ko/s. */
const files = { 'photos-vacances.zip': [24, 9000], 'film-de-famille.mkv': [700, 2600], 'sauvegarde-projet.7z': [160, 700] };
const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://localhost');
  if (url.pathname.startsWith('/espace')) {
    res.setHeader('Content-Type', 'text/html; charset=utf-8');
    // Remèdes à la liste de saisie de Windows, qui recouvrirait celle de TitanFox.
    const remedy = { 2: `for (const e of ['pointerdown', 'focusin']) document.addEventListener(e, (v) => { if (v.target.tagName === 'INPUT') v.target.setAttribute('autocomplete', 'off'); }, true)`, 3: `for (const i of document.querySelectorAll('input')) i.setAttribute('autocomplete', 'off')` }[url.searchParams.get('v')] || '';
    return res.end(url.pathname === '/espace/membre' ? '<!doctype html><title>Mon espace</title><body style="font:20px system-ui;margin:60px"><h1>Bienvenue Camille</h1>' : `<!doctype html><html lang="fr"><title>Mon espace</title><style>body{margin:0;font:17px system-ui;background:#eef2f1;color:#1d2b27}main{width:380px;margin:70px auto;background:#fff;border-radius:16px;padding:32px 36px;box-shadow:0 6px 30px #0002}h1{font-size:26px;margin:0 0 22px}label{display:block;margin-top:16px;font-size:14px}input{box-sizing:border-box;width:100%;height:44px;margin-top:6px;padding:0 12px;border:1px solid #9bb0a9;border-radius:8px;font-size:16px}button{width:100%;height:46px;margin-top:150px;border:0;border-radius:8px;background:#1f6f54;color:#fff;font-size:16px}</style><main><h1>Mon espace</h1><form action="/espace/membre" method="post"><label>Adresse e-mail<input name="identifiant" autocomplete="username"></label><label>Mot de passe<input name="secret" type="password" autocomplete="current-password"></label><button>Se connecter</button></form></main><script>${remedy}</script>`);
  }
  if (!url.pathname.startsWith('/fichiers/')) { res.setHeader('Content-Type', 'text/html; charset=utf-8'); return res.end(article); }
  // Fichier servi lentement, en plusieurs morceaux : la barre montre les segments.
  const [megabytes, speedKb] = files[path.basename(url.pathname)] || [1, 1000];
  const size = megabytes * 1024 * 1024;
  const speed = speedKb * 1024;
  const range = /bytes=(\d+)-(\d*)/.exec(req.headers.range || '');
  const start = range ? Number(range[1]) : 0;
  const end = range && range[2] ? Number(range[2]) : size - 1;
  res.writeHead(range ? 206 : 200, { 'Content-Type': 'application/octet-stream', 'Accept-Ranges': 'bytes', ETag: '"essai"', 'Content-Length': end - start + 1, 'Content-Disposition': `attachment; filename="${path.basename(url.pathname)}"`, ...(range ? { 'Content-Range': `bytes ${start}-${end}/${size}` } : {}) });
  if (req.method === 'HEAD') return res.end();
  let left = end - start + 1;
  // Vitesses différentes : les segments n'avancent pas tous ensemble.
  const step = Math.max(4096, Math.round((speed / 10) * (0.5 + Math.random())));
  while (left > 0 && !res.destroyed) { const size = Math.min(left, step); res.write(Buffer.alloc(size)); left -= size; await sleep(100); }
  res.end();
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const LOCAL = `http://127.0.0.1:${server.address().port}`;

// --- Le navigateur ---------------------------------------------------------------
const base = { restore_session: true, check_updates: false, background_prompt_done: true, mcp_enabled: true, mcp_port: PORT, bookmarks_bar: 'never', search_suggestions: false, theme_mode: 'dark', color: ORANGE };
const tab = (url, title, group = null, active = false) => ({ url, title, active, hibernated: false, zoom: 1, keep_awake: true, group_id: group });
const now = Math.floor(Date.now() / 1000);
let child = null;
let dir = '';
let model = '';
let hwnd = '0';

async function tool(name, args = {}) {
  const token = fs.readFileSync(path.join(dir, 'mcp-token'), 'utf8').trim();
  const reply = await fetch(`http://127.0.0.1:${PORT}/mcp`, { method: 'POST', headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` }, body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } }) }).then((r) => r.json());
  const text = reply.result?.content?.[0]?.text;
  if (reply.error || reply.result?.isError) throw new Error(`${name} : ${reply.error?.message ?? text}`);
  try { return JSON.parse(text); } catch { return text; }
}
const go = (url) => tool('navigate', { url });
/** Journaux de la scène en cours, à côté des captures. */
let current = 'depart';
function keepLogs() {
  for (const file of ['webview.log', 'shell.log']) {
    try { fs.mkdirSync(path.join(out, 'journaux'), { recursive: true }); fs.appendFileSync(path.join(out, 'journaux', `${current}-${file}`), `\n===== ${path.basename(dir)}\n${fs.readFileSync(path.join(dir, 'logs', file), 'utf8')}`); } catch {}
  }
}
async function stop() {
  if (!child) return;
  keepLogs();
  try { execFileSync('taskkill', ['/PID', String(child.pid), '/T', '/F'], { stdio: 'ignore' }); } catch {}
  child = null;
  await sleep(900);
}
async function start(profile, args = []) {
  dir = profile;
  child = spawn(exe, args, { stdio: 'ignore', env: { ...process.env, TITANFOX_PROFILE_DIR: dir } });
  for (let i = 0; ; i++) {
    try { if ((await tool('list_tabs')).length) break; } catch {}
    if (i > 100) throw new Error('le navigateur ne répond pas');
    await sleep(400);
  }
}
const windows = async () => (await ps(`[W]::List(${child.pid})`)).split('\n').map((line) => line.trim().split('|')).filter((w) => /^\d+$/.test(w[0]));
async function front(title = '') {
  const list = await windows();
  hwnd = (list.find((w) => title && w[1].includes(title)) || list[0])[0];
  await ps(`[W]::Fit([IntPtr]${hwnd},${WIDTH},${HEIGHT})`);
  await sleep(700);
}
const move = (x, y) => ps(`$p=[W]::At([IntPtr]${hwnd},${x},${y});[void][W]::SetCursorPos($p.X-3,$p.Y);Start-Sleep -Milliseconds 60;[void][W]::SetCursorPos($p.X,$p.Y);[W]::mouse_event(1,1,0,0,0)`);
async function click(x, y, button = 'left') {
  await move(x, y);
  await sleep(120);
  const [down, up] = button === 'right' ? [8, 16] : [2, 4];
  await ps(`[W]::mouse_event(${down},0,0,0,0);Start-Sleep -Milliseconds 40;[W]::mouse_event(${up},0,0,0,0)`);
  await sleep(700);
}
const type = (keys) => ps(`[System.Windows.Forms.SendKeys]::SendWait('${keys}')`);
async function shot(name) {
  await ps(`$p=[W]::At([IntPtr]${hwnd},0,0);$i=New-Object System.Drawing.Bitmap ${WIDTH},${HEIGHT};$g=[System.Drawing.Graphics]::FromImage($i);$g.CopyFromScreen($p.X,$p.Y,0,0,$i.Size);$i.Save('${path.resolve(out, name + '.png')}');$g.Dispose();$i.Dispose()`);
  console.log(`  ${name}.png`);
}

/** Lance un profil neuf ; `tabs`, `groups`, `closed` (fenêtres fermées), `apps`, `history`. */
async function open({ settings = {}, tabs = [tab('titanfox://newtab', '', null, true)], groups = [], closed = [], history = [], apps = [] } = {}, wait = 4000) {
  await stop();
  const profile = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-capture-'));
  fs.cpSync(model, profile, { recursive: true });
  fs.writeFileSync(path.join(profile, 'settings.json'), JSON.stringify({ ...base, ...settings }));
  const db = new DatabaseSync(path.join(profile, 'titanfox.db'));
  db.exec('DELETE FROM session_windows; DELETE FROM session_tabs; DELETE FROM session_groups;');
  const add = db.prepare('INSERT INTO session_windows (key, position, open, closed_at, tabs, groups) VALUES (?, ?, ?, ?, ?, ?)');
  add.run('scene', 0, 1, null, JSON.stringify(tabs), JSON.stringify(groups.map((g) => ({ collapsed: false, ...g }))));
  closed.forEach((list, index) => add.run(`fermee${index}`, index + 1, 0, now - 3600 * (index * 7 + 1), JSON.stringify(list), '[]'));
  for (const [url, title, visits] of history) db.prepare('INSERT OR REPLACE INTO history (url, title, visit_count, last_visit) VALUES (?, ?, ?, ?)').run(url, title, visits, now - 600);
  for (const [name, url, letter, color] of apps) {
    const icon = path.join(profile, 'icone.png');
    await ps(`$i=New-Object System.Drawing.Bitmap 128,128;$g=[System.Drawing.Graphics]::FromImage($i);$g.SmoothingMode='AntiAlias';$g.TextRenderingHint='AntiAlias';$g.Clear([System.Drawing.ColorTranslator]::FromHtml('${color}'));$f=New-Object System.Drawing.Font 'Segoe UI',58,([System.Drawing.FontStyle]::Bold);$s=New-Object System.Drawing.StringFormat;$s.Alignment='Center';$s.LineAlignment='Center';$g.DrawString('${letter}',$f,[System.Drawing.Brushes]::White,(New-Object System.Drawing.RectangleF 0,0,128,128),$s);$i.Save('${icon}');$g.Dispose();$i.Dispose()`);
    db.prepare('INSERT INTO apps (name, start_url, icon_png, theme_color, created) VALUES (?, ?, ?, ?, ?)').run(name, url, fs.readFileSync(icon), parseInt(color.slice(1), 16), now);
  }
  db.close();
  await start(profile);
  await front();
  await move(700, 870);
  await sleep(wait);
}

const WIKI = 'https://fr.wikipedia.org/wiki/Panda_roux';
const sites = [
  tab('https://github.com/loicdelaunay/TitanBrowser', 'TitanBrowser', 1),
  tab('https://developer.mozilla.org/fr/', 'MDN Web Docs', 1),
  tab('https://www.rust-lang.org/fr', 'Langage Rust', 1),
  tab('https://www.openstreetmap.org/#map=13/45.90/6.13', 'OpenStreetMap', 2),
  tab(WIKI, 'Petit panda — Wikipédia', 2, true),
];
const groups = [{ id: 1, title: 'Projet', color: 'blue' }, { id: 2, title: 'Voyage', color: 'green' }];
const apps = [['Cartes', 'https://www.openstreetmap.org/', 'C', '#3a7d44'], ['Encyclopédie', 'https://fr.wikipedia.org/', 'E', '#3b5bdb'], ['Musique', 'https://music.youtube.com/', 'M', '#c92a2a']];
/** Chaque onglet affiché une fois : aperçu, icône et couleur du site. */
async function visit() {
  const list = await tool('list_tabs');
  for (const one of list) { await tool('activate_tab', { id: one.id }); await sleep(2600); }
  await tool('activate_tab', { id: list.at(-1).id });
  await sleep(1500);
}
const section = async (y) => { await go('titanfox://settings'); await sleep(900); await click(92, y); await move(1250, 880); await sleep(900); };

const scenes = {
  async accueil() {
    await open({ apps, settings: { home: { clock_note: 'Train à 18 h 12', custom_shortcuts: [['Wikipédia', 'https://fr.wikipedia.org/'], ['GitHub', 'https://github.com/'], ['Cartes', 'https://www.openstreetmap.org/'], ['MDN', 'https://developer.mozilla.org/fr/'], ['Rust', 'https://www.rust-lang.org/fr'], ['Météo', 'https://meteofrance.com/']].map(([title, url]) => ({ title, url })), tasks: [['Réserver le refuge', false], ['Envoyer les photos', false], ['Mettre à jour le site', true]].map(([text, done], id) => ({ id: id + 1, text, done })) } } }, 9000);
    await click(369, 600);
    await move(1250, 880);
    await sleep(9000);
    await shot('accueil');
  },
  async 'barre-unique'() {
    await open({ tabs: sites.map((t) => ({ ...t, group_id: null })), settings: { tabs_in_toolbar: true, tabs_share: 50, tab_theme_color: true, theme_mode: 'light' } });
    await visit();
    await shot('barre-unique-droite');
    await open({ tabs: sites.map((t) => ({ ...t, group_id: null })), settings: { tabs_in_toolbar: true, tabs_share: 55, tabs_side: 'left', tab_theme_color: true } });
    await visit();
    await shot('barre-unique-gauche');
  },
  async onglets() {
    await open({ tabs: sites, groups, settings: { tab_theme_color: true } });
    await visit();
    await shot('onglets-groupes');
    await move(300, 21);
    await sleep(2500);
    await shot('onglets-carte');
    // Le moteur doit survivre au survol de chaque onglet, plusieurs fois.
    for (let turn = 0; turn < 3; turn++) for (const x of [150, 390, 540, 780, 1000]) { await move(x, 21); await sleep(900); }
    console.log('  moteur :', (await tool('get_state')).engine);
    await shot('onglets-survol-repete');
  },
  async 'onglets-cote'() {
    await open({ tabs: sites, groups, settings: { tab_layout: 'vertical' } });
    await visit();
    await shot('onglets-cote');
  },
  async panneau() {
    const side = (id, title, url, extra = {}) => ({ id, title, url, mobile: true, phone_frame: true, ...extra });
    await open({ tabs: [tab('https://www.openstreetmap.org/#map=13/45.90/6.13', 'OpenStreetMap', null, true)], settings: { side_panel_visibility: 'open', side_panel_active: 1, side_panels: [side(1, 'Wikipédia', WIKI), side(2, 'MDN', 'https://developer.mozilla.org/fr/'), side(3, 'GitHub', 'https://github.com/loicdelaunay/TitanBrowser')] } }, 9000);
    await shot('panneau-telephone');
  },
  async sombre() {
    for (const [name, url] of [['rust', 'https://www.rust-lang.org/fr'], ['python', 'https://docs.python.org/fr/3/tutorial/index.html'], ['journal', `${LOCAL}/article`], ['w3c', 'https://www.w3.org/standards/']]) {
      await open({ tabs: [tab(url, name, null, true)] }, 6000);
      await shot(`sombre-${name}-avant`);
      await open({ tabs: [tab(url, name, null, true)], settings: { dark_mode: { enabled: true, anti_white_flash: true } } }, 6000);
      await click(1262, 66);
      await move(500, 880);
      await sleep(900);
      await shot(`sombre-${name}-apres`);
    }
  },
  async bouclier() {
    await open({ tabs: [tab(`${LOCAL}/article`, 'Le Journal', null, true)], settings: { theme_mode: 'light' } }, 14000);
    await tool('reload');
    await sleep(3500);
    await click(600, 420);
    await sleep(900);
    await shot('onglet-bloque');
    await sleep(5000);
    await click(1300, 66);
    await move(500, 880);
    await sleep(900);
    await shot('bouclier');
    // « Masquer un élément de la page… », puis l'encart sous la souris.
    await click(1157, 576);
    await sleep(900);
    await click(1109, 370);
    await sleep(900);
    await shot('masquer-un-element');
    await type('{ESC}');
    await sleep(600);
    await click(228, 66);
    await sleep(900);
    await shot('menu-du-site');
  },
  async telechargements() {
    const folder = 'C:\\Users\\Public\\Downloads\\TitanFox';
    fs.mkdirSync(folder, { recursive: true });
    await open({ settings: { download_dir: folder } }, 2500);
    for (const file of Object.keys(files)) {
      await tool('open_tab', { url: `${LOCAL}/fichiers/${file}` });
      await sleep(1800);
    }
    await tool('open_tab', { url: 'titanfox://downloads' });
    await sleep(13000);
    await move(700, 880);
    await shot('telechargements');
  },
  async recherche() {
    await open({ apps, tabs: [...sites.slice(0, 3).map((t) => ({ ...t, group_id: null })), tab('titanfox://newtab', '', null, true)], history: [['https://fr.wikipedia.org/wiki/Carte', 'Carte — Wikipédia', 9], ['https://www.openstreetmap.org/', 'OpenStreetMap', 14], ['https://cartes.gouv.fr/', 'Cartes de France', 5]] }, 5000);
    await click(600, 66);
    await type('cart');
    await sleep(1800);
    await shot('recherche');
  },
  async fenetres() {
    await open({ tabs: sites, groups, closed: [
      [tab('https://www.openstreetmap.org/', 'OpenStreetMap', null, true), tab('https://meteofrance.com/', 'Météo-France'), tab(WIKI, 'Petit panda')],
      [tab('https://github.com/loicdelaunay/TitanBrowser', 'TitanBrowser', null, true), tab('https://www.rust-lang.org/fr', 'Langage Rust')],
      [tab('https://developer.mozilla.org/fr/', 'MDN Web Docs', null, true)],
    ] }, 6000);
    await click(24, 21);
    await sleep(900);
    await shot('fenetres-fermees');
  },
  async reglages() {
    await open({}, 2500);
    await go('titanfox://settings');
    await sleep(900);
    await shot('reglages-apparence');
    await section(640);
    await sleep(3500);
    await shot('reglages-addons');
    await section(753);
    await shot('reglages-synchronisation');
    await section(415);
    await shot('reglages-confidentialite');
    await section(715);
    await shot('reglages-performance');
    await section(265);
    await shot('reglages-onglets');
    await go('titanfox://updates');
    await sleep(4000);
    await shot('mises-a-jour');
    await go('titanfox://extensions');
    await sleep(1500);
    await shot('extensions');
  },
  async 'cote-a-cote'() {
    await open({ tabs: [tab(WIKI, 'Petit panda — Wikipédia', null, true), tab('https://www.openstreetmap.org/#map=6/27.5/88.5', 'OpenStreetMap')], settings: { tab_theme_color: true } });
    await visit();
    const [left, right] = await tool('list_tabs');
    await tool('activate_tab', { id: left.id });
    await tool('split_tab', { id: right.id });
    await sleep(6000);
    await shot('cote-a-cote');
  },
  async lecture() {
    await open({ tabs: [tab(WIKI, 'Petit panda — Wikipédia', null, true)] }, 9000);
    await shot('lecture-avant');
    await tool('shortcut', { name: 'reader_mode' });
    await sleep(2500);
    await shot('lecture');
  },
  async traduction() {
    const english = 'https://en.wikipedia.org/wiki/Red_panda';
    await open({ tabs: [tab(english, 'Red panda — Wikipedia', null, true), tab(english, 'Red panda — Wikipedia')] });
    await visit();
    const [left, right] = await tool('list_tabs');
    await tool('activate_tab', { id: right.id });
    await sleep(1500);
    await tool('translate_page');
    await sleep(25000);
    await shot('traduction-seule');
    await tool('split_tab', { id: left.id });
    await sleep(4000);
    await shot('traduction');
  },
  async 'mots-de-passe'() {
    const field = async (name) => {
      const answer = await tool('eval_js', { script: `(() => { const b = document.querySelector('[name=${name}]').getBoundingClientRect(); return JSON.stringify([b.left + 60, b.top + b.height / 2, innerWidth, innerHeight]); })()` });
      const [x, y, w, h] = [answer].flat().length === 4 ? answer : JSON.parse(answer);
      const margin = (WIDTH - w) / 2;
      await click(Math.round(margin + x), Math.round(HEIGHT - margin - h + y));
    };
    await open({ tabs: [tab(`${LOCAL}/espace`, 'Mon espace', null, true)], settings: { theme_mode: 'light' } }, 12000);
    await field('identifiant');
    await type('camille@exemple.fr{TAB}Lavande-4821{ENTER}');
    await sleep(4500);
    await shot('mots-de-passe-proposition');
    await click(601, 254);
    await sleep(1200);
    await shot('mots-de-passe-enregistre');
    for (const variant of [1, 2, 3]) {
      await go(`${LOCAL}/espace?v=${variant}`);
      await sleep(2500);
      await field('identifiant');
      await sleep(1500);
      await shot(`mots-de-passe-liste-${variant}`);
    }
    await go('titanfox://passwords');
    await sleep(1500);
    await shot('mots-de-passe-page');
  },
  async prive() {
    await open({}, 1500);
    await tool('open_private_window', { url: WIKI });
    await sleep(6000);
    console.log(JSON.stringify(await windows()));
    await front('privée');
    await shot('prive');
  },
};

const failures = [];
try {
  // Profil modèle : la base de données, créée par TitanFox lui-même.
  model = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-modele-'));
  fs.writeFileSync(path.join(model, 'settings.json'), JSON.stringify(base));
  await start(model);
  await sleep(4000);
  await stop();
  const wanted = only ? only.split(',') : Object.keys(scenes);
  for (const name of wanted) {
    console.log(name);
    await stop();
    current = name;
    try { await scenes[name](); } catch (error) { failures.push(name); console.log(`  ÉCHEC : ${error.message}`); await shot(`echec-${name}`).catch(() => {}); }
  }
} finally {
  await stop();
  server.close();
  shell.kill();
}
console.log(failures.length ? `En échec : ${failures.join(', ')}` : 'Toutes les scènes sont faites.');
process.exit(failures.length ? 1 : 0);

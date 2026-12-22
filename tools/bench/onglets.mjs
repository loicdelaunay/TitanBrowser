// Essai des onglets d'une version de TitanFox, sous Windows : aucun ne doit
// rester en « Chargement… ».
//
//   node onglets.mjs <titanfox.exe> [dossier des captures]
//
// Le navigateur est piloté par son interface d'automatisation (MCP), avec un
// profil neuf. Les pages viennent d'un serveur local volontairement lent.
import { spawn, execFileSync } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

const [exe, captures = 'essai-onglets'] = process.argv.slice(2);
const PORT = 47811;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-onglets-'));
fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({ restore_session: false, check_updates: false, background_prompt_done: true, mcp_enabled: true, mcp_port: PORT }));

const server = http.createServer(async (req, res) => {
  const url = new URL(req.url, 'http://localhost');
  const wait = Number(url.searchParams.get('ms') || 0);
  await sleep(wait);
  if (url.pathname === '/rien') { res.statusCode = 204; return res.end(); }
  if (url.pathname === '/fichier') {
    res.setHeader('Content-Type', 'application/octet-stream');
    res.setHeader('Content-Disposition', 'attachment; filename="essai.bin"');
    return res.end('essai');
  }
  if (url.pathname.startsWith('/image')) { res.setHeader('Content-Type', 'image/svg+xml'); return res.end('<svg xmlns="http://www.w3.org/2000/svg"/>'); }
  res.setHeader('Content-Type', 'text/html; charset=utf-8');
  res.end(`<!doctype html><title>Page ${url.pathname}</title><h1>${url.pathname}</h1><img src="/image${url.pathname}?ms=${wait}">`);
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const BASE = `http://127.0.0.1:${server.address().port}`;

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

const child = spawn(exe, [`${BASE}/accueil`], { stdio: 'ignore', env: { ...process.env, TITANFOX_PROFILE_DIR: dir, TITANFOX_CHRONO: '1' } });
try {
  const start = Date.now();
  for (;;) {
    try { const list = await tabs(); if (list.length && !list[0].loading) break; } catch {}
    if (Date.now() - start > 60000) throw new Error('le navigateur ne répond pas');
    await sleep(500);
  }
  console.log(`prêt après ${((Date.now() - start) / 1000).toFixed(1)} s`);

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
console.log(failures.length ? `${failures.length} ÉCHEC(S)` : 'Aucun onglet bloqué.');
process.exit(failures.length ? 1 : 0);

// Sonde temporaire : dialogues et onglets cachés sous un vrai WebView2.
import { spawn, execFileSync } from 'node:child_process';
import http from 'node:http'; import fs from 'node:fs'; import path from 'node:path'; import os from 'node:os';
export async function sonde(exe, out, which) {
  const PORT = 47811, DEV = 47813, sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const t0 = Date.now(); const log = (...a) => console.log(`[${((Date.now() - t0) / 1000).toFixed(2)}]`, ...a.map((x) => typeof x === 'string' ? x : JSON.stringify(x)));
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'tf-'));
  fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({ restore_session: false, check_updates: false, addons_auto_update: false, background_prompt_done: true, mcp_enabled: true, mcp_port: PORT, mcp_notice: false, remote_devtools: true, remote_devtools_port: DEV }));
  const html = (t) => `<!doctype html><meta charset=utf-8><title>${t}</title><button id=b onclick="etat.textContent='clic';etat.textContent='confirmé '+confirm('Continuer ?')">Confirmer</button><button id=s onclick="etat.textContent='simple'">Simple</button><p id=etat>rien</p>`;
  const server = http.createServer((q, r) => { r.setHeader('Content-Type', 'text/html'); r.end(html(q.url)); }); await new Promise((r) => server.listen(0, '127.0.0.1', r));
  const base = `http://127.0.0.1:${server.address().port}`;
  const child = spawn(exe, ['about:blank'], { env: { ...process.env, TITANFOX_PROFILE_DIR: dir }, stdio: 'ignore' });
  let n = 0;
  const tool = async (name, args = {}) => {
    const token = fs.readFileSync(path.join(dir, 'mcp-token'), 'utf8').trim(); const t = Date.now();
    const res = await fetch(`http://127.0.0.1:${PORT}/mcp`, { method: 'POST', headers: { Authorization: `Bearer ${token}`, 'Content-Type': 'application/json' }, body: JSON.stringify({ jsonrpc: '2.0', id: ++n, method: 'tools/call', params: { name, arguments: args } }), signal: AbortSignal.timeout(40000) }).then((r) => r.json()).catch((e) => ({ result: { content: [{ text: 'EXC ' + e }] } }));
    const text = res.result?.content?.[0]?.text ?? JSON.stringify(res); if (name !== 'get_state') log(`${name} ${JSON.stringify(args).slice(0, 110)} (${Date.now() - t} ms) →`, text.replace(/\s+/g, ' ').slice(0, 230)); return text;
  };
  for (let i = 0; i < 60; i++) { try { if ((await tool('get_state')).includes('"ready"')) break; } catch {} await sleep(1000); }
  log('prêt'); const etat = (p) => tool('evaluate_script', { pageId: p, function: '() => [document.querySelector("#etat").textContent, document.visibilityState, document.hasFocus()].join()' });
  const num = (s) => Number(s.match(/^(\d+): .*\[selected\]/m)?.[1]); const uid = (s, t) => s.match(new RegExp(`uid=(\\S+) button "${t}"`))?.[1];
  const raw = async (title) => {
    const list = await fetch(`http://127.0.0.1:${DEV}/json`).then((r) => r.json()); const target = list.find((x) => x.type === 'page' && x.title === title); if (!target) return log('cible absente', list.map((x) => [x.type, x.title]));
    const ws = new WebSocket(target.webSocketDebuggerUrl); await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; }); let k = 0; const wait = new Map();
    ws.onmessage = (m) => { const d = JSON.parse(m.data); if (d.id) { wait.get(d.id)?.(d); } else if (/ialog/.test(d.method)) log('   brut événement', d.method, d.params); };
    return { close: () => ws.close(), cmd: (method, params = {}, ms = 4000) => { const id = ++k; ws.send(JSON.stringify({ id, method, params })); return Promise.race([new Promise((r) => wait.set(id, (d) => r(d.result ?? d.error))), sleep(ms).then(() => 'SANS RÉPONSE')]).then((r) => { log(`   brut ${method} →`, JSON.stringify(r).slice(0, 160)); return r; }); } };
  };
  const a = num(await tool('new_page', { url: `${base}/A` })); const c = num(await tool('new_page', { url: `${base}/C` }));
  log(`=== scénario ${which}`);
  if (which === 'devant') await tool('select_page', { pageId: a, bringToFront: true });
  if (which === 'activer') await tool('activate_tab', { id: a });
  if (which === 'fermer') await tool('close_page', { pageId: c });
  if (which === 'libre') { await tool('open_tab', { url: `${base}/L` }); await sleep(1500); await tool('list_tabs'); await tool('activate_tab', { id: c }); }
  await sleep(700); const t = Date.now(); await tool('list_pages'); await etat(which === 'libre' ? c : a);
  if (Date.now() - t > 8000) {
    const cdb = 'C:/Program Files (x86)/Windows Kits/10/Debuggers/x64/cdb.exe'; log('figé ; cdb présent :', fs.existsSync(cdb));
    for (const name of ['titanfox-webview.exe', 'titanfox.exe']) {
      const pids = execFileSync('tasklist', ['/FI', `IMAGENAME eq ${name}`, '/FO', 'CSV', '/NH'], { encoding: 'utf8' }).split('\n').map((l) => l.split('","')[1]).filter(Boolean);
      for (const pid of pids) { try { console.log(`--- piles ${name} ${pid}\n` + execFileSync(cdb, ['-pv', '-p', pid, '-y', `${process.cwd()}\\version\\pdb;srv*https://msdl.microsoft.com/download/symbols`, '-c', '~0k 45;~*k 6;qd'], { encoding: 'utf8', timeout: 90000 }).slice(-9000)); } catch (e) { console.log('cdb', String(e).slice(0, 400), String(e.stdout ?? '').slice(-6000)); } }
    }
  }
  for (const f of ['shell.log', 'webview.log']) { try { console.log(`--- ${f}\n` + fs.readFileSync(path.join(dir, 'logs', f), 'utf8').slice(-3500)); } catch (e) { console.log(String(e)); } }
  child.kill(); try { execFileSync('taskkill', ['/F', '/IM', 'titanfox-webview.exe']); } catch {} await sleep(1500);
}

// Sonde temporaire : dialogues et onglets cachés sous un vrai WebView2.
import { spawn } from 'node:child_process';
import http from 'node:http'; import fs from 'node:fs'; import path from 'node:path'; import os from 'node:os';
export async function sonde(exe, out) {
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
  log('=== A : page au premier plan, suivie');
  const a = num(await tool('new_page', { url: `${base}/A` })); let s = await tool('take_snapshot', { pageId: a });
  await tool('click', { pageId: a, uid: uid(s, 'Simple') }); await etat(a);
  await tool('click', { pageId: a, uid: uid(s, 'Confirmer') }); await sleep(900); await tool('handle_dialog', { pageId: a, action: 'accept' }); await etat(a);
  log('=== A2 : réponse immédiate'); await tool('click', { pageId: a, uid: uid(s, 'Confirmer') }); await tool('handle_dialog', { pageId: a, action: 'dismiss' }); await etat(a);
  log('=== B : script avec dialogue'); await tool('evaluate_script', { pageId: a, function: '() => confirm("Encore ?")' }); await etat(a);
  log('=== C : onglet caché'); const c = num(await tool('new_page', { url: `${base}/C` })); await tool('list_pages'); await etat(a);
  s = await tool('take_snapshot', { pageId: a }); await tool('click', { pageId: a, uid: uid(s, 'Simple') }); await etat(a);
  await tool('take_screenshot', { pageId: a, filePath: path.join(path.resolve(out), 'cachee.png') });
  log('=== D : brut sur l’onglet caché'); let w = await raw('/A');
  if (w) {
    const e = () => w.cmd('Runtime.evaluate', { expression: '[etat.textContent,document.visibilityState,document.hasFocus(),innerWidth,innerHeight].join()', returnByValue: true });
    await e(); const box = await w.cmd('Runtime.evaluate', { expression: '(({x,y,width,height})=>[x+width/2,y+height/2])(s.getBoundingClientRect())', returnByValue: true }); const [x, y] = box.result.value;
    await w.cmd('Runtime.evaluate', { expression: 'etat.textContent="remis"' });
    const click = async () => { for (const type of ['mouseMoved', 'mousePressed', 'mouseReleased']) await w.cmd('Input.dispatchMouseEvent', { type, x, y, button: type === 'mouseMoved' ? 'none' : 'left', clickCount: type === 'mouseMoved' ? 0 : 1 }); };
    await click(); await e(); await w.cmd('Emulation.setFocusEmulationEnabled', { enabled: true }); await click(); await e(); await w.cmd('Page.bringToFront'); await click(); await e(); w.close();
  }
  log('=== E : revenu au premier plan'); await tool('select_page', { pageId: a, bringToFront: true }); await sleep(500); await etat(a);
  s = await tool('take_snapshot', { pageId: a }); await tool('click', { pageId: a, uid: uid(s, 'Confirmer') }); await tool('handle_dialog', { pageId: a, action: 'accept' }); await etat(a);
  await tool('evaluate_script', { pageId: a, function: '() => confirm("Encore ?")' }); await etat(a);
  log('=== F : dialogue dans la page cachée'); await tool('evaluate_script', { pageId: c, function: '() => confirm("Caché ?")' }); await etat(c);
  for (const f of ['shell.log', 'webview.log']) { try { console.log(`--- ${f}\n` + fs.readFileSync(path.join(dir, 'logs', f), 'utf8').slice(-3500)); } catch (e) { console.log(String(e)); } }
  child.kill(); process.exit(0);
}

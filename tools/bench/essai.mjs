// Essai surveillé d'une version de TitanFox, avant de la mesurer.
//
//   node essai.mjs <titanfox.exe> [secondes]
//
// Lance TitanFox avec un profil neuf et note toutes les 5 secondes sa mémoire,
// son processeur et ses processus. Une version qui s'emballe est arrêtée avant
// de saturer la machine (seul l'arbre lancé ici l'est), et l'essai échoue.
import { spawn, execFileSync } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

const [exe, seconds = '90'] = process.argv.slice(2);
const LIMITS = { processus: 60, memoire: 5000, libre: 2500 };
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-essai-'));
fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({ restore_session: false, check_updates: false, background_prompt_done: true }));
let pages = 0;
const server = http.createServer((req, res) => { pages++; res.setHeader('Content-Type', 'text/html'); res.end('<!doctype html><title>Essai</title><h1>Essai'); });
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));

function tree(root) {
  const json = execFileSync('powershell', ['-NoProfile', '-Command',
    'Get-CimInstance Win32_Process | % { [pscustomobject]@{pid=$_.ProcessId;ppid=$_.ParentProcessId;name=$_.Name;ws=$_.WorkingSetSize;cpu=($_.KernelModeTime+$_.UserModeTime)/1e7} } | ConvertTo-Json -Compress'],
  { maxBuffer: 1 << 26, timeout: 60000 }).toString();
  const all = JSON.parse(json), found = all.filter((p) => p.pid === root);
  for (let i = 0; i < found.length; i++) found.push(...all.filter((p) => p.ppid === found[i].pid && !found.includes(p)));
  return { found, total: all.length };
}

const child = spawn(exe, [`http://127.0.0.1:${server.address().port}/`], { stdio: 'ignore', env: { ...process.env, TITANFOX_PROFILE_DIR: dir, TITANFOX_CHRONO: '1' } });
const start = Date.now();
let failure = '', known = [];
while (Date.now() - start < Number(seconds) * 1000) {
  await sleep(5000);
  const { found, total } = tree(child.pid);
  known = found;
  const memory = Math.round(found.reduce((sum, p) => sum + p.ws, 0) / 1048576), free = Math.round(os.freemem() / 1048576);
  console.log(`${Math.round((Date.now() - start) / 1000)} s : ${found.length} processus (${total} en tout), ${memory} Mo, ${free} Mo libres, processeur ${found.reduce((sum, p) => sum + p.cpu, 0).toFixed(1)} s, pages demandées ${pages}`);
  if (!found.length) failure = 'TitanFox s\'est arrêté';
  if (found.length > LIMITS.processus || memory > LIMITS.memoire || free < LIMITS.libre) failure = 'TitanFox s\'emballe';
  if (failure) break;
}
try { execFileSync('taskkill', ['/PID', String(child.pid)], { stdio: 'ignore' }); } catch {}
await sleep(4000);
for (const p of known) try { process.kill(p.pid); } catch {}
await sleep(1000);
for (const file of ['shell.log', 'webview.log']) {
  console.log(`--- ${file}`);
  try { console.log(fs.readFileSync(path.join(dir, 'logs', file), 'utf8').slice(-6000)); } catch (error) { console.log(error.message); }
}
server.close();
if (failure) { console.log(`ÉCHEC : ${failure}`); process.exit(1); }
if (!pages) { console.log('ÉCHEC : aucune page demandée'); process.exit(1); }
process.exit(0);

// Essai surveillé d'une version de TitanFox : avant une publication (CI,
// Release) et avant de la mesurer.
//
//   node essai.mjs <titanfox.exe> [secondes] [réglages JSON] [dossier des captures]
//
// Lance TitanFox huit fois, avec des profils neufs ou déjà utilisés, vérifie
// qu'il affiche une page à chaque fois (certaines pannes dépendent de la
// vitesse de la machine), et note sa mémoire, son processeur et ses processus. Une version qui
// s'emballe est arrêtée avant de saturer la machine (seul l'arbre lancé ici
// l'est), et l'essai échoue.
import { spawn, execFileSync } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';

const [exe, seconds = '90', settings = '{}', captures = 'essai'] = process.argv.slice(2);
const LIMITS = { processus: 60, memoire: 5000, libre: 2500 };
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
function newProfile() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-essai-'));
  fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({ restore_session: false, check_updates: false, addons_auto_update: false, background_prompt_done: true, ...JSON.parse(settings) }));
  return dir;
}
let pages = 0, requests = 0, firstPage = 0;
// Une page ne compte qu'une fois peinte : son script le signale.
const server = http.createServer((req, res) => {
  requests++;
  if (req.url === '/peinte') { pages++; firstPage ||= Date.now(); }
  res.setHeader('Content-Type', 'text/html');
  res.end('<!doctype html><title>Essai</title><h1>Essai</h1><script>requestAnimationFrame(() => setTimeout(() => fetch("/peinte")))</script>');
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));

function tree(root) {
  const json = execFileSync('powershell', ['-NoProfile', '-Command',
    'Get-CimInstance Win32_Process | % { [pscustomobject]@{pid=$_.ProcessId;ppid=$_.ParentProcessId;name=$_.Name;ws=$_.WorkingSetSize;cpu=($_.KernelModeTime+$_.UserModeTime)/1e7} } | ConvertTo-Json -Compress'],
  { maxBuffer: 1 << 26, timeout: 60000 }).toString();
  const all = JSON.parse(json), found = all.filter((p) => p.pid === root);
  for (let i = 0; i < found.length; i++) found.push(...all.filter((p) => p.ppid === found[i].pid && !found.includes(p)));
  return { found, total: all.length };
}

// Blocage : capture de l'écran et piles d'appels de TitanFox (débogueur du SDK
// de Windows, présent sur les machines de GitHub).
function diagnose(processes) {
  fs.mkdirSync(captures, { recursive: true });
  try {
    execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Windows.Forms,System.Drawing; $b=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds; $i=New-Object System.Drawing.Bitmap $b.Width,$b.Height; [System.Drawing.Graphics]::FromImage($i).CopyFromScreen(0,0,0,0,$i.Size); $i.Save('${path.resolve(captures, 'ecran.png')}')`], { timeout: 30000 });
  } catch (error) { console.log('capture impossible :', error.message); }
  const cdb = 'C:\\Program Files (x86)\\Windows Kits\\10\\Debuggers\\x64\\cdb.exe';
  for (const p of processes) {
    console.log(`processus ${p.pid} ${p.name}, processeur ${p.cpu.toFixed(1)} s`);
    if (!p.name.startsWith('titanfox') || !fs.existsSync(cdb)) continue;
    try { console.log(execFileSync(cdb, ['-pv', '-p', String(p.pid), '-y', path.dirname(path.resolve(exe)), '-c', '~*k 25; qd'], { timeout: 90000, maxBuffer: 1 << 26 }).toString().slice(-14000)); }
    catch (error) { console.log('pile indisponible :', error.message.slice(0, 300)); }
  }
}

const failures = [];
async function launch(name, dir, watch) {
  let failure = '';
  console.log(`=== ${name}`);
  pages = requests = firstPage = 0;
  const child = spawn(exe, [`http://127.0.0.1:${server.address().port}/`], { stdio: 'ignore', env: { ...process.env, TITANFOX_PROFILE_DIR: dir, TITANFOX_CHRONO: '1' } });
  const start = Date.now();
  let known = [], loaded = 0;
  while (Date.now() - start < Number(seconds) * 1000 && !failure) {
    await sleep(3000);
    const { found, total } = tree(child.pid);
    if (found.length) known = found;
    const memory = Math.round(found.reduce((sum, p) => sum + p.ws, 0) / 1048576), free = Math.round(os.freemem() / 1048576);
    console.log(`${Math.round((Date.now() - start) / 1000)} s : ${found.length} processus (${total} en tout), ${memory} Mo, ${free} Mo libres, processeur ${found.reduce((sum, p) => sum + p.cpu, 0).toFixed(1)} s, requêtes ${requests}, pages affichées ${pages}`);
    if (!found.length) failure = 'TitanFox s\'est arrêté';
    if (found.length > LIMITS.processus || memory > LIMITS.memoire || free < LIMITS.libre) failure = 'TitanFox s\'emballe';
    // Page affichée : encore un peu de surveillance, puis c'est bon.
    if (pages && !loaded) loaded = Date.now();
    if (loaded && Date.now() - loaded > watch) break;
  }
  if (!pages) failure ||= `aucune page affichée en ${seconds} s`;
  if (failure && !failures.length) diagnose(known);
  if (!failure) console.log(`page affichée après ${((firstPage - start) / 1000).toFixed(1)} s`);
  try { execFileSync('taskkill', ['/PID', String(child.pid)], { stdio: 'ignore' }); } catch {}
  await sleep(4000);
  for (const p of known) try { process.kill(p.pid); } catch {}
  await sleep(1000);
  for (const file of failure ? ['shell.log', 'webview.log'] : []) {
    console.log(`--- ${file}`);
    try { console.log(fs.readFileSync(path.join(dir, 'logs', file), 'utf8').slice(-6000)); } catch (error) { console.log(error.message); }
  }
  if (failure) { failures.push(`${name} : ${failure}`); console.log(`ÉCHEC ${failure}`); }
}
// Le premier lancement installe le bloqueur sur une machine « froide » ; les
// profils neufs suivants l'installent alors que Windows a déjà tout en mémoire.
const first = newProfile();
await launch('1. profil neuf', first, 25000);
await launch('2. même profil', first, 5000);
for (let round = 3; round <= 8; round += 2) {
  const dir = newProfile();
  await launch(`${round}. autre profil neuf`, dir, 5000);
  await launch(`${round + 1}. même profil`, dir, 1000);
}
server.close();
for (const failure of failures) console.log(`ÉCHEC : ${failure}`);
if (failures.length) process.exit(1);
process.exit(0);

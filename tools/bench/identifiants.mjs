// Partie « identifiants » d'onglets.mjs : sites protégés par mot de passe
// (« htaccess »). De vraies frappes dans la fenêtre de TitanFox, puis un
// redémarrage : le moteur a tout oublié, TitanFox non.
import { execFileSync } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { Browser } from './reseau.mjs';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

export async function protectedSites(exe, screenshot) {
  let failures = 0;
  const check = (name, ok, detail = '') => {
    console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${name}${ok ? '' : ` : ${JSON.stringify(detail)}`}`);
    if (!ok) failures++;
  };
  const expected = `Basic ${Buffer.from('renard:terrier-secret').toString('base64')}`;
  let refused = 0;
  const site = http.createServer((req, res) => {
    res.setHeader('Content-Type', 'text/html; charset=utf-8');
    if (!req.url.startsWith('/prive')) return res.end('<!doctype html><title>Accueil</title><h1>Accueil</h1>');
    if (req.headers.authorization === expected) {
      if (req.url === '/prive.bin') { res.setHeader('Content-Type', 'application/octet-stream'); res.setHeader('Content-Disposition', 'attachment; filename="prive.bin"'); return res.end('reserve'); }
      return res.end('<!doctype html><title>Ouvert</title><h1>Ouvert</h1>');
    }
    if (req.headers.authorization) refused++;
    res.statusCode = 401;
    res.setHeader('WWW-Authenticate', 'Basic realm="Terrier", charset="UTF-8"');
    return res.end('<!doctype html><title>Refus</title><h1>Refus</h1>');
  });
  await new Promise((resolve) => site.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${site.address().port}`;
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-identifiants-'));
  const folder = path.join(dir, 'recus');
  fs.mkdirSync(folder);
  const port = 47861;
  fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({ restore_session: false, check_updates: false, addons_auto_update: false, background_prompt_done: true, mcp_enabled: true, mcp_port: port, download_dir: folder }));
  const launch = async () => {
    const browser = new Browser(exe, dir, port, [`${base}/`]);
    check('TitanFox démarre', await browser.titled('Accueil', 60));
    return browser;
  };
  /** Frappe dans la fenêtre de TitanFox. */
  const type = (browser, keys) => execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Windows.Forms;Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);';[void][W.U]::SetForegroundWindow((Get-Process -Id ${browser.child.pid}).MainWindowHandle);Start-Sleep -Milliseconds 300;[System.Windows.Forms.SendKeys]::SendWait('${keys}')`], { timeout: 30000 });
  // La page attend la réponse : on n'attend pas la fin du chargement.
  const visit = (browser, page) => browser.tool('navigate', { url: `${base}${page}` }).catch(() => {});

  let browser = await launch();
  await visit(browser, '/prive');
  await sleep(2500);
  screenshot('identifiants-question');
  type(browser, 'renard{TAB}faux{ENTER}');
  await sleep(2500);
  screenshot('identifiants-refuses');
  check('un mauvais mot de passe repose la question', refused >= 1 && (await browser.js('document.title')) !== 'Ouvert', refused);
  // Tabulation jusqu'à la case « Se souvenir », espace pour la cocher.
  type(browser, 'renard{TAB}terrier-secret{TAB} ');
  await sleep(500);
  screenshot('identifiants-case');
  type(browser, '{ENTER}');
  check('le bon mot de passe ouvre le site', await browser.titled('Ouvert', 15), await browser.js('document.title'));
  const vault = fs.readdirSync(dir).filter((file) => file.startsWith('passwords'));
  check('gardés dans le coffre, rien en clair', vault.length > 0 && !vault.some((file) => fs.readFileSync(path.join(dir, file)).includes('terrier-secret')), vault);
  await visit(browser, '/prive.bin');
  await sleep(4000);
  const kept = fs.readdirSync(folder);
  check('un fichier du site protégé se télécharge', kept.some((file) => fs.readFileSync(path.join(folder, file), 'utf8') === 'reserve'), kept);
  await browser.stop();

  browser = await launch();
  await visit(browser, '/prive?redemarrage');
  check('après un redémarrage, TitanFox s\'y connecte seul', await browser.titled('Ouvert', 20), await browser.js('document.title'));
  await browser.tool('navigate', { url: 'titanfox://passwords' });
  await sleep(1500);
  screenshot('identifiants-liste');
  check('moteur toujours là', (await browser.tool('get_state')).engine === 'ready');
  await browser.stop();
  site.close();
  return failures;
}

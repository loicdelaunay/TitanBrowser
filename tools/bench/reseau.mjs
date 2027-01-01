// Partie « reseau » d'onglets.mjs : DNS chiffré, proxy de l'utilisateur, image
// dans l'image et profils, chacun dans un TitanFox lancé avec ses réglages.
import { spawn, execFileSync } from 'node:child_process';
import http from 'node:http';
import net from 'node:net';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

/** Un TitanFox dans le profil `dir`, piloté par son serveur MCP. */
export class Browser {
  constructor(exe, dir, port, args, home = dir) {
    this.dir = home;
    this.port = port;
    this.child = spawn(path.resolve(exe), args, { env: { ...process.env, TITANFOX_PROFILE_DIR: dir }, stdio: 'ignore' });
  }

  async tool(name, args = {}) {
    const token = fs.readFileSync(path.join(this.dir, 'mcp-token'), 'utf8').trim();
    const reply = await fetch(`http://127.0.0.1:${this.port}/mcp`, {
      method: 'POST', headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${token}` },
      body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'tools/call', params: { name, arguments: args } }), signal: AbortSignal.timeout(20000),
    }).then((r) => r.json());
    const text = reply.result?.content?.[0]?.text;
    if (reply.error || reply.result?.isError) throw new Error(reply.error?.message ?? text);
    try { return JSON.parse(text); } catch { return text; }
  }

  js(script) { return this.tool('eval_js', { script }).catch(() => undefined); }

  /** Attend que la page ait ce titre. */
  async titled(title, seconds) {
    for (let end = Date.now() + seconds * 1000; Date.now() < end; await sleep(500)) if ((await this.js('document.title')) === title) return true;
    return false;
  }

  async stop() {
    try { execFileSync('taskkill', ['/PID', String(this.child.pid), '/T', '/F'], { stdio: 'ignore' }); } catch { /* déjà arrêté */ }
    await sleep(2500);
  }
}

export async function network(exe, screenshot) {
  let failures = 0;
  const check = (name, ok, detail) => {
    console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${name}${ok ? '' : ` : ${JSON.stringify(detail)}`}`);
    if (!ok) failures++;
  };
  const site = http.createServer((req, res) => {
    res.setHeader('Content-Type', 'text/html; charset=utf-8');
    res.end(req.url === '/video'
      ? `<!doctype html><title>Video</title><style>body{margin:0}</style><video id=v muted style="width:100vw;height:100vh"></video><script>
         addEventListener('mousemove', (e) => { souris = [e.clientX, e.clientY, innerWidth, devicePixelRatio] }, true);
         const c = document.createElement('canvas'); c.width = 640; c.height = 360; const x = c.getContext('2d'); let i = 0;
         setInterval(() => { x.fillStyle = 'hsl(' + (i++ % 360) + ',80%,50%)'; x.fillRect(0, 0, 640, 360); }, 50); v.srcObject = c.captureStream(20); v.play()</script>`
      : '<!doctype html><title>Accueil</title><h1>Accueil</h1>');
  });
  await new Promise((resolve) => site.listen(0, '127.0.0.1', resolve));
  const base = `http://127.0.0.1:${site.address().port}`;
  // Proxy de l'utilisateur : il note les sites demandés, et joint tout.
  const asked = [];
  const proxy = http.createServer((req, res) => res.writeHead(502).end());
  proxy.on('connect', (req, socket, head) => {
    asked.push(req.url);
    const [host, port] = req.url.split(':');
    const server = net.connect(Number(port), host, () => { socket.write('HTTP/1.1 200 OK\r\n\r\n'); server.write(head); server.pipe(socket).pipe(server); });
    server.on('error', () => socket.destroy());
    socket.on('error', () => server.destroy());
  });
  await new Promise((resolve) => proxy.listen(0, '127.0.0.1', resolve));

  let next = 47841;
  const launch = async (settings) => {
    const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-reseau-'));
    const port = next++;
    fs.writeFileSync(path.join(dir, 'settings.json'), JSON.stringify({ restore_session: false, check_updates: false, addons_auto_update: false, background_prompt_done: true, mcp_enabled: true, mcp_port: port, ...settings }));
    const browser = new Browser(exe, dir, port, [`${base}/`]);
    check('TitanFox démarre', await browser.titled('Accueil', 60), settings);
    return browser;
  };
  const relayed = (browser) => fs.readdirSync(path.join(browser.dir, 'logs')).some((file) => fs.readFileSync(path.join(browser.dir, 'logs', file), 'utf8').includes('relais réseau : 127.0.0.1:'));

  let browser = await launch({ network: { dns: 'strict', doh_url: 'https://cloudflare-dns.com/dns-query' } });
  await browser.tool('navigate', { url: 'https://example.com/' });
  check('les pages s\'ouvrent avec le DNS chiffré', (await browser.titled('Example Domain', 25)) && relayed(browser), await browser.js('document.title'));
  await browser.stop();

  // Un service qui n'existe pas : si la page s'ouvre, elle n'est pas passée par le relais.
  browser = await launch({ network: { dns: 'strict', doh_url: 'https://127.0.0.1:9/dns-query' } });
  await browser.tool('navigate', { url: 'https://example.com/' }).catch(() => {});
  check('sans le service choisi, rien ne s\'ouvre', !(await browser.titled('Example Domain', 10)));
  screenshot('dns-strict');
  await browser.stop();

  browser = await launch({ network: { proxy: 'manual', proxy_address: `127.0.0.1:${proxy.address().port}`, proxy_bypass: 'www.iana.org' } });
  await browser.tool('navigate', { url: 'https://example.com/' });
  check('les pages passent par le proxy', (await browser.titled('Example Domain', 25)) && asked.includes('example.com:443'), asked);
  check('le réseau local n\'y passe pas', !asked.some((name) => name.startsWith('127.')), asked);
  await browser.tool('navigate', { url: 'https://www.iana.org/' });
  await sleep(4000);
  check('ni les sites exclus', !asked.includes('www.iana.org:443') && /iana|internet assigned/i.test(await browser.js('document.title')), asked);
  await browser.stop();

  // Image dans l'image : le bouton au survol, d'un vrai clic.
  browser = await launch({});
  await browser.tool('navigate', { url: `${base}/video` });
  await browser.titled('Video', 20);
  await sleep(2000);
  const { press, hover } = await import('./telechargements.mjs');
  hover(browser.child.pid, 300, 400);
  await sleep(500);
  hover(browser.child.pid, 310, 410);
  await sleep(500);
  screenshot('video-survol');
  // Place du bouton : en haut à droite de la page, dont voici le coin.
  const [x, y, width, ratio] = JSON.parse(await browser.js('JSON.stringify(window.souris ?? [0, 0, 0, 1])').then((v) => (typeof v === 'string' ? v : JSON.stringify(v))));
  press(browser.child.pid, Math.round(310 + (width - 60 - x) * ratio), Math.round(410 + (30 - y) * ratio));
  await sleep(2000);
  screenshot('image-dans-image');
  check('la vidéo se détache d\'un clic', (await browser.js('document.pictureInPictureElement === v')) === true, await browser.js('[v.readyState, v.duration, document.pictureInPictureEnabled, typeof __tfPip].join(" ")'));

  // Profils : un second TitanFox, sans les données du premier.
  await browser.tool('navigate', { url: `${base}/` });
  await browser.titled('Accueil', 20);
  await browser.js("localStorage.setItem('profil', 'principal'); document.cookie = 'profil=principal; max-age=9999'; 1");
  const id = '0123456789abcdef0123456789abcdef';
  const home = path.join(browser.dir, 'profiles', id);
  fs.mkdirSync(home, { recursive: true });
  fs.writeFileSync(path.join(browser.dir, 'profiles.json'), JSON.stringify([{ id: 'main', name: 'Principal', color: 1 }, { id, name: 'Travail', color: 25000 }]));
  const settings = JSON.parse(fs.readFileSync(path.join(browser.dir, 'settings.json'), 'utf8'));
  fs.writeFileSync(path.join(home, 'settings.json'), JSON.stringify({ ...settings, mcp_port: next }));
  const work = new Browser(exe, browser.dir, next++, [`--profile=${id}`, `${base}/`], home);
  check('un second profil s\'ouvre à côté', await work.titled('Accueil', 60));
  const seen = await work.js("'[' + localStorage.getItem('profil') + document.cookie + ']'");
  check('il ne voit pas les données du premier', seen === '[null]', seen);
  await work.js("localStorage.setItem('profil', 'travail'); 1");
  check('et ne les change pas', (await browser.js("localStorage.getItem('profil')")) === 'principal');
  screenshot('profils');
  await work.stop();
  await browser.stop();
  site.close();
  proxy.close();
  site.closeAllConnections();
  return failures;
}

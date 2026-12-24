// Partie « optimisation » d'onglets.mjs : le vrai serveur de synchronisation,
// un compte neuf et des images publiques. Un relais entre TitanFox et le
// serveur note ce qui est demandé et ce qui est rendu.
import { spawn, execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';

const RELAY = 47831, SERVER = 47832;
export const IMAGE = 'https://raw.githubusercontent.com/loicdelaunay/TitanBrowser/main/';
const AD = 'https://securepubads.g.doubleclick.net/tag/essai.png';

/** Page locale : le serveur ne doit connaître ni son adresse, ni la publicité. */
export const page = (images, q = '') => `<!doctype html><title>Images</title>${images.map((name) => `<img width="400" src="${IMAGE}${name}${q}">`).join('')}<img src="${AD}"><img src="/image/locale">`;

/** Lance le serveur et le relais, crée le compte et connecte le profil `dir`. */
export async function connect(exe, dir) {
  const home = path.join(dir, 'serveur');
  fs.mkdirSync(home);
  fs.writeFileSync(path.join(home, 'titanfox-sync.json'), JSON.stringify({ urls: [`http://127.0.0.1:${SERVER}`], registration: 'open', optimize: { mode: 'on' } }));
  const child = spawn(path.resolve(exe), ['--config', path.join(home, 'titanfox-sync.json')], { stdio: 'inherit' });
  const asked = [];
  const relay = http.createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    const body = Buffer.concat(chunks);
    try {
      const reply = await fetch(`http://127.0.0.1:${SERVER}${req.url}`, {
        method: req.method, body: body.length ? body : undefined,
        headers: { 'content-type': req.headers['content-type'] ?? 'application/json', authorization: req.headers.authorization ?? '' },
      });
      const content = Buffer.from(await reply.arrayBuffer());
      if (req.url === '/api/v1/optimize') {
        const { url, kind } = JSON.parse(body);
        asked.push({ url, kind, status: reply.status, direct: reply.headers.get('x-titanfox-direct'), received: content.length, cookie: req.headers.cookie });
      }
      res.writeHead(reply.status, { 'content-type': reply.headers.get('content-type') ?? 'text/plain' });
      res.end(content);
    } catch (error) { res.destroy(error); }
  });
  await new Promise((resolve) => relay.listen(RELAY, '127.0.0.1', resolve));
  const random = (size) => crypto.randomBytes(size).toString('base64');
  let account;
  for (let tries = 0; !account; tries++) {
    try {
      const reply = await fetch(`http://127.0.0.1:${SERVER}/api/v1/accounts`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({
        login: 'essai@exemple.fr', kdf: { algorithm: 'pbkdf2-sha256', iterations: 600000, salt: random(16) }, authKey: random(32), wrappedKey: random(60),
        recovery: { authKey: random(32), wrappedKey: random(60) }, device: { name: 'Essai', platform: 'windows' },
      }) });
      account = await reply.json();
    } catch (error) { if (tries > 40) throw error; await new Promise((resolve) => setTimeout(resolve, 500)); }
  }
  // Même coffre que TitanFox : DPAPI, lié à la session Windows.
  const plain = path.join(home, 'compte.json');
  fs.writeFileSync(plain, JSON.stringify({ server: `http://127.0.0.1:${RELAY}`, login: 'essai@exemple.fr', accountId: account.accountId, deviceId: account.deviceId, token: account.token, master: random(32) }));
  execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Security; [IO.File]::WriteAllBytes('${path.join(dir, 'sync-account.bin')}', [Security.Cryptography.ProtectedData]::Protect([IO.File]::ReadAllBytes('${plain}'), $null, 'CurrentUser'))`]);
  return { asked, stop: () => { child.kill(); relay.close(); relay.closeAllConnections(); } };
}

export async function optimisation({ server, base, tool, check, screenshot, sleep, images }) {
  const { asked } = server;
  const state = () => tool('eval_js', { script: `JSON.stringify([...document.images].map((i) => [i.src.split('/').pop(), i.complete, i.naturalWidth]))` })
    .then((value) => (typeof value === 'string' ? JSON.parse(value) : value));
  const loaded = async (count) => { for (let i = 0; i < 30; i++) { const list = await state(); if (list.slice(0, count).every(([, done, width]) => done && width > 0)) return true; await sleep(500); } return false; };

  const t0 = Date.now();
  const inject = (n) => tool('eval_js', { script: `for (const u of ${JSON.stringify(images.map((i) => IMAGE + i))}) { const i = new Image(); i.src = u + '?${'$'}{0}' + '${n}'; document.body.append(i); } 1`.replace('${0}', '') });
  for (let n = 0; n < 16; n++) {
    const from = asked.length;
    const where = ['locale', 'exemple', 'locale-injectee'][n % 3];
    if (where === 'exemple') { await tool('navigate', { url: 'https://example.com/?s=' + n }); await sleep(1200); await inject('e' + n); }
    else if (where === 'locale') await tool('navigate', { url: `${base}/images?n=${n}` });
    else { await tool('navigate', { url: `${base}/vide` }); await sleep(700); await inject('l' + n); }
    await sleep(3500);
    const got = asked.slice(from).filter(({ kind }) => kind === 'image').map(({ status, direct }) => status + (direct ?? ''));
    console.log(`       ${((Date.now() - t0) / 1000).toFixed(0)} s, ${where} : ${got.length} image(s) demandée(s) ${got}`);
  }
  await tool('navigate', { url: `${base}/images` });
  check('les images réduites s\'affichent', await loaded(images.length), await state());
  screenshot('optimisation');
  const mine = asked.filter(({ url, status }) => url.startsWith(IMAGE) && status === 200);
  check('elles passent par le serveur', mine.length === images.length, asked);
  const original = (await Promise.all(images.map(async (name) => Number((await fetch(IMAGE + name, { method: 'HEAD', headers: { 'accept-encoding': 'identity' } })).headers.get('content-length'))))).reduce((a, b) => a + b, 0);
  const received = mine.reduce((sum, { received }) => sum + received, 0);
  check(`plus légères : ${Math.round(received / 1024)} Ko au lieu de ${Math.round(original / 1024)} Ko`, received > 0 && received < original * 0.6);
  check('ni publicité ni adresse locale demandée', asked.every(({ url }) => !url.includes('doubleclick') && !url.includes('127.0.0.1')), asked);

  const before = asked.length;
  await tool('navigate', { url: `${base}/images?encore` });
  check('deuxième visite affichée', await loaded(images.length), await state());
  check('deuxième visite sans rien retélécharger', asked.length === before, asked.slice(before));

  await tool('navigate', { url: 'https://example.com/' });
  await sleep(2500);
  const text = await tool('eval_js', { script: `document.title + ' | ' + location.href + ' | ' + isSecureContext` });
  check('une page sans cookie passe par le serveur', asked.some(({ url, kind, status }) => url === 'https://example.com/' && kind === 'document' && status === 200), asked.slice(before));
  check('elle s\'affiche à son adresse', String(text).includes('Example Domain | https://example.com/ | true'), text);
  await tool('eval_js', { script: `document.cookie = 'connu=1; path=/; max-age=600'; 1` });
  const known = asked.length;
  await tool('navigate', { url: 'https://example.com/?compte' });
  await sleep(2500);
  check('avec un cookie, elle se charge en direct', !asked.slice(known).some(({ kind }) => kind === 'document'), asked.slice(known));
  check('aucun cookie envoyé au serveur', asked.every(({ cookie }) => !cookie));

  await tool('navigate', { url: 'https://fr.wikipedia.org/wiki/Paris' });
  await sleep(6000);
  const wiki = await state();
  screenshot('optimisation-wikipedia');
  check('Wikipédia garde ses images', wiki.filter(([, done, width]) => done && width > 0).length > 10, wiki.slice(0, 15));
  const small = asked.filter(({ url, status }) => url.includes('wikimedia') && status === 200);
  console.log(`       Wikipédia : ${small.length} images réduites, ${asked.filter(({ url, status }) => url.includes('wiki') && status !== 200).length} en direct`);

  // Serveur éteint : tout continue en direct.
  server.stop();
  await tool('navigate', { url: `${base}/images?sans-serveur&t=1` });
  check('serveur éteint : les images se chargent en direct', await loaded(images.length), await state());
}

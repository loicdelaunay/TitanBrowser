// Essai des addons dans un vrai Chromium, avec le vrai côté navigateur (Rust)
// mais une fausse page YouTube Music : aucun accès au site.
//
//   cargo build -p titanfox-addons --example pont && node shared/addons/tests/essai.mjs [dossier des captures]
//   ADDON_TEST=uberEats node shared/addons/tests/essai.mjs
import { spawn } from 'node:child_process';
import { createInterface } from 'node:readline';
import { isDeepStrictEqual } from 'node:util';
import { createRequire } from 'node:module';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const { chromium } = createRequire(import.meta.url)('playwright');
const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.join(here, '../../..');
const shots = process.argv[2];
const PONT = process.env.PONT || path.join(root, 'target/debug/examples/pont');
const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-addons-'));
let failures = 0;
const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ' : ' + JSON.stringify(detail)}`); if (!ok) failures++; };

// --- Le navigateur, côté Rust ---
async function bridge(folder, app, profile = 'data', states = {}, follow = null) {
  const env = { ...process.env, TITANFOX_TEST_STATES:JSON.stringify(states), ...(app ? { TITANFOX_APP: '1' } : {}) };
  if (follow) env.TITANFOX_TEST_FOLLOW = JSON.stringify(follow);
  const child = spawn(PONT, [path.join(temp, profile), ...(folder ? [folder] : [])], { stdio: ['pipe', 'pipe', 'inherit'], env });
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  const { scripts, workers } = JSON.parse((await lines.next()).value);
  let queue = Promise.resolve();
  const actions = [];
  const send = (page, body, extra, refus) => (queue = queue.then(async () => {
    child.stdin.write(JSON.stringify({ page, body, info: extra, refus }) + '\n');
    const action = JSON.parse((await lines.next()).value);
    actions.push(action);
    return action;
  }));
  return { scripts, workers, send, actions, close: () => child.kill() };
}

async function open(browser, host, url, routes, options = {}) {
  const context = await browser.newContext({ viewport: { width: 1280, height: 800 }, ...options });
  const page = await context.newPage();
  page.on('pageerror', (error) => check('aucune erreur dans la page', false, error.message));
  const colors = [];
  await page.exposeBinding('__toHost', async (source, body) => {
    if (!body.startsWith('__tf_addon:')) return void colors.push(body);
    const action = await host.send(page.url(), body);
    if (action.script) await page.evaluate(action.script).catch(() => {});
  });
  await page.addInitScript('window.ipc = { postMessage: (body) => window.__toHost(body) };');
  for (const script of host.scripts) await page.addInitScript(script);
  await page.route('**/*', async (route) => {
    const answer = await routes(new URL(route.request().url()), route.request());
    return answer ? route.fulfill(answer) : route.abort();
  });
  await page.goto(url);
  return { page, colors, close: () => context.close() };
}

// --- Fausse page : mêmes éléments que le site, et sa politique de sécurité ---
function wav(seconds) {
  const rate = 8000, size = rate * seconds, data = Buffer.alloc(44 + size, 128);
  data.write('RIFF', 0); data.writeUInt32LE(36 + size, 4); data.write('WAVEfmt ', 8); data.writeUInt32LE(16, 16); data.writeUInt16LE(1, 20); data.writeUInt16LE(1, 22);
  data.writeUInt32LE(rate, 24); data.writeUInt32LE(rate, 28); data.writeUInt16LE(1, 32); data.writeUInt16LE(8, 34); data.write('data', 36); data.writeUInt32LE(size, 40);
  return data;
}
const cover = fs.readFileSync(path.join(here, 'pochette.png'));
const PLAYER = { videoDetails: { title: 'Essai' }, adPlacements: [1], playerAds: [2], adSlots: [3] };
const card = (i) => `<ytmusic-two-row-item-renderer style="display:inline-block;width:150px;margin:0 22px 0 0"><img src="https://lh3.googleusercontent.com/c${i}=w226-h226-l90-rj" style="width:150px;border-radius:8px;filter:hue-rotate(${i * 55}deg)"><p>Album ${i + 1}<br><small style="color:#aaa">Artiste • 2026</small></p></ytmusic-two-row-item-renderer>`;
const PAGE = `<!doctype html><title>YouTube Music</title><style>body{margin:0;background:#000;color:#fff;font:14px Roboto,sans-serif}ytmusic-app,ytmusic-app-layout,ytmusic-browse-response{display:block;background:#000;min-height:100vh}
ytmusic-nav-bar{display:flex;position:fixed;top:0;left:0;right:0;height:64px;background:#000;align-items:center;padding-left:24px;font-size:20px}#guide-wrapper{position:fixed;top:64px;bottom:72px;left:0;width:240px;background:#030303;border-right:1px solid #222}#guide-wrapper p{margin:26px 34px;font-size:16px}
main{padding:110px 40px 90px 300px}ytmusic-carousel-shelf-basic-header-renderer .title{font-size:28px;font-weight:700;margin:26px 0 18px}ytmusic-mealbar-promo-renderer{display:block;position:fixed;bottom:80px;right:20px;background:#fff;color:#000;padding:20px}
ytmusic-player-bar{display:flex;position:fixed;bottom:0;left:0;right:0;height:72px;background:#212121;align-items:center;justify-content:space-between;padding:0 24px;z-index:3000}</style>
<ytmusic-app><ytmusic-app-layout><ytmusic-nav-bar>Music</ytmusic-nav-bar><div id="guide-wrapper"><p>Accueil</p><p>Explorer</p><p>Bibliothèque</p></div>
<ytmusic-browse-response><main>${['À réécouter', 'Mixés pour vous'].map((t) => `<ytmusic-carousel-shelf-basic-header-renderer><div class="title">${t}</div></ytmusic-carousel-shelf-basic-header-renderer>${[0, 1, 2, 3, 4].map(card).join('')}`).join('')}</main></ytmusic-browse-response>
<ytmusic-mealbar-promo-renderer>Essayez Premium</ytmusic-mealbar-promo-renderer>
<ytmusic-player-bar><span>⏮ ⏸ ⏭ &nbsp; 0:12</span><b id="now"></b><div class="right-controls-buttons"><button class="toggle-player-page-button">▲</button></div></ytmusic-player-bar></ytmusic-app-layout></ytmusic-app><video></video>
<script>
const video = document.querySelector('video');
window.play = (title, artist, album, art, audio) => { video.src = audio; navigator.mediaSession.metadata = new MediaMetadata({ title, artist, album, artwork: [{ src: art, sizes: '544x544' }] }); document.querySelector('#now').textContent = title; video.muted = true; return video.play(); };
document.querySelector('.toggle-player-page-button').addEventListener('click', () => history.pushState({}, '', location.pathname === '/watch' ? '/' : '/watch?v=1'));
</script>`;
const music = (url, request) => {
  if (url.host === 'music.youtube.com') {
    if (url.pathname.startsWith('/youtubei/v1/player')) return { json: PLAYER };
    if (url.pathname.startsWith('/audio')) {
      // Par morceaux, comme un vrai serveur : sans cela, pas de déplacement dans le morceau.
      const data = wav(Number(url.searchParams.get('s')));
      const from = Number(/bytes=(\d+)/.exec(request.headers().range || '')?.[1] || 0);
      return { status: 206, body: data.subarray(from), contentType: 'audio/wav', headers: { 'accept-ranges': 'bytes', 'content-range': `bytes ${from}-${data.length - 1}/${data.length}` } };
    }
    return { body: PAGE, contentType: 'text/html; charset=utf-8', headers: { 'content-security-policy': "require-trusted-types-for 'script'; style-src 'self' 'unsafe-inline'; connect-src 'self'" } };
  }
  if (url.host === 'lh3.googleusercontent.com') return { body: cover, contentType: 'image/png', headers: { 'access-control-allow-origin': '*' } };
  return null;
};
const LYRICS = `[00:01.00] Le soir descend sur la ville endormie
[00:05.00] Et je marche sans savoir où je vais
[00:09.00] <00:09.00> Une <00:10.00> lumière <00:11.50> au <00:12.00> loin
[00:14.00] Les rues me parlent tout bas
[00:18.00]
[00:24.00] On verra bien demain matin
[00:28.00] Si la mer est toujours là`;

const browser = await chromium.launch({ executablePath: process.env.CHROMIUM, args: ['--autoplay-policy=no-user-gesture-required'] });

async function uberEats() {
  const host = await bridge(path.join(root, 'addons/uber-eats'), false);
  const { page, close } = await open(browser, host, 'https://www.ubereats.com/fr/store/resto', () => ({
    contentType: 'text/html; charset=utf-8', body: '<title>Uber Eats</title><h1>Commande en cours de préparation</h1>',
  }));
  try {
    check('Uber Eats : aucun suivi sur une fiche restaurant', host.actions.length === 0);
    await page.evaluate(() => history.pushState({}, '', '/fr/orders/test'));
    const expect = async (label, step) => {
      for (let i = 0; i < 50 && (host.actions.at(-1)?.text ?? '') !== label; i++) await page.waitForTimeout(50);
      const last = host.actions.at(-1);
      check('Uber Eats : ' + (label || 'suivi masqué'), last?.addon === 'uber-eats' && (label
        ? last.action==='live' && last.text===label && last.card.graph.filter(r=>r[5]==='53db99').length===step
        : !last.text && !last.card), last);
    };
    await expect('En préparation', 2);
    for (const [heading, text, step] of [
      ['Votre livreur est en route', 'En route', 3],
      ['Status unknown', '', 0],
      ['Order confirmed', 'Commandée', 1],
      ['Your order has been delivered', 'Livrée', 4],
      ['Commande annulée', 'Annulée', 0],
    ]) {
      await page.locator('h1').evaluate((node, value) => { node.textContent = value; }, heading);
      await expect(text, step);
    }
    await page.evaluate(() => {
      document.querySelector('h1').hidden = true;
      document.title = 'Commande en cours de préparation | Uber Eats';
    });
    await expect('En préparation', 2);
    await page.evaluate(() => history.pushState({}, '', '/fr/orders'));
    await expect('', 0);
  } finally { await close(); host.close(); }
}
const started = Date.now();

async function runtime() {
  // Les adresses : mêmes cas que `pattern.rs`.
  const source = fs.readFileSync(path.join(here, '../assets/runtime.js'), 'utf8');
  const page = await browser.newPage();
  const wrong = await page.evaluate(([code, cases]) => {
    const matches = new Function(`${code}; return titanfoxAddon({ test: true }, []);`)();
    return cases.filter(([pattern, url, expected]) => matches(pattern, url) !== expected);
  }, [source, JSON.parse(fs.readFileSync(path.join(here, 'patterns.json'), 'utf8'))]);
  check('adresses : même résultat en JavaScript et en Rust', !wrong.length, wrong);
  await page.close();

  // Un petit addon qui se sert de tout, à côté d'un addon cassé.
  const folder = path.join(temp, 'outils');
  fs.mkdirSync(folder);
  fs.writeFileSync(path.join(folder, 'addon.json'), JSON.stringify({
    id: 'outils', name: 'Outils', version: '1', hosts: ['exemple.test'],
    pages: [{ matches: ['https://site.test/*'], exclude: ['https://site.test/non*'], js: ['a.js'], css: ['a.css'], when: 'actif' }, { matches: ['https://site.test/*'], js: ['casse.js'] }],
    settings: [{ key: 'actif', type: 'toggle', label: 'Actif', default: true }, { key: 'taille', type: 'number', label: 'Taille', default: 3, min: 1, max: 9 }],
    commands: [{ id: 'dire', title: 'Dire', shortcut: 'Alt+K' }],
  }));
  fs.writeFileSync(path.join(folder, 'a.css'), 'h1{color:rgb(1,2,3)}');
  fs.writeFileSync(path.join(folder, 'casse.js'), 'throw new Error("exprès")');
  fs.writeFileSync(path.join(folder, 'a.js'), `
    window.out = { early: document.readyState, changes: [] };
    titan.dom.each('h1', (h) => { h.dataset.seen = (h.dataset.seen || '') + 'x'; });
    titan.net.json('https://site.test/api*', (data) => { data.ajout = 1; });
    titan.settings.onChange((all, changed) => out.changes.push([changed[0], all.taille]));
    titan.commands.on('dire', () => titan.browser.toast('coucou'));
    titan.onNavigate((to) => { out.to = to; });
    window.essai = async () => {
      await titan.storage.set('k', { a: [1, 'é'] });
      out.stored = await titan.storage.get('k');
      out.refused = await titan.fetch('https://ailleurs.test/').catch((e) => e.message);
      titan.settings.set('taille', 50);
    };`);
  const host = await bridge(folder);
  const routes = (url) => (url.pathname.startsWith('/api') ? { json: { base: 1 } } : { body: '<!doctype html><h1>Un</h1>', contentType: 'text/html', headers: { 'content-security-policy': "default-src 'self'; style-src 'none'; script-src 'self' 'unsafe-eval'; require-trusted-types-for 'script'" } });
  const { page: site, close } = await open(browser, host, 'https://site.test/oui', routes);
  await site.evaluate(() => essai());
  await site.evaluate(() => { const h = document.createElement('h1'); document.body.append(h); history.pushState({}, '', '/suite'); });
  await site.waitForTimeout(300);
  await site.keyboard.press('Alt+k');
  const result = await site.evaluate(async () => {
    const xhr = (type) => new Promise((done) => { const x = new XMLHttpRequest(); x.open('GET', '/api/x'); x.responseType = type; x.onload = () => done(type === 'json' ? x.response : JSON.parse(x.responseText)); x.send(); });
    return { ...out, color: getComputedStyle(document.querySelector('h1')).color, seen: [...document.querySelectorAll('h1')].map((h) => h.dataset.seen), fetched: await (await fetch('/api/y')).json(), text: await xhr(''), json: await xhr('json') };
  });
  check('code lancé avant la page', result.early === 'loading', result.early);
  check('style appliqué malgré la politique du site', result.color === 'rgb(1, 2, 3)', result.color);
  check('dom.each : une fois par élément, même ajouté', result.seen.join() === 'x,x', result.seen);
  check('net.json : fetch et XMLHttpRequest modifiés', [result.fetched, result.text, result.json].every((d) => d.base === 1 && d.ajout === 1), result);
  check('storage : valeur relue', JSON.stringify(result.stored) === '{"a":[1,"é"]}', result.stored);
  check('fetch : domaine non déclaré refusé', /hosts/.test(result.refused), result.refused);
  check('réglage ramené dans ses bornes et transmis', result.changes.at(-1)?.[1] === 9 && result.changes.length === 2, result.changes);
  check('changement d\'adresse sans rechargement', result.to === 'https://site.test/suite', result.to);
  check('raccourci et message du navigateur', host.actions.some((a) => a.action === 'toast' && a.text === 'coucou'), host.actions);
  // Panneau : couper « Actif » retire le style tout de suite.
  await close();
  const other = await open(browser, host, 'https://site.test/non', routes);
  check('adresse exclue : rien', (await other.page.evaluate(() => typeof window.out)) === 'undefined');
  await other.close();
  host.close();
}

async function youtube() {
  const host = await bridge(null, true);
  fs.mkdirSync(path.join(temp, 'data/addons-data'), { recursive: true });
  const art = 'https://lh3.googleusercontent.com/c0=w544-h544-l90-rj';
  fs.writeFileSync(path.join(temp, 'data/addons-data/youtube-music.json'), JSON.stringify({ ['l:' + ['Ville endormie', 'Essai', 'Démo'].join('\n')]: { synced: LYRICS, plain: '', at: 1 } }));
  const { page, colors, close } = await open(browser, host, 'https://music.youtube.com/', music);
  const shot = async (name) => { if (shots) { fs.mkdirSync(shots, { recursive: true }); await page.screenshot({ path: path.join(shots, name + '.png') }); } };
  await page.evaluate((art) => play('Ville endormie', 'Essai', 'Démo', art, '/audio?s=40'), art);
  await page.waitForTimeout(1300);
  const home = await page.evaluate(async () => ({ player: await (await fetch('/youtubei/v1/player?key=1')).json(), promo: getComputedStyle(document.querySelector('ytmusic-mealbar-promo-renderer')).display, open: document.documentElement.hasAttribute('data-tf-open') }));
  check('YouTube Music : publicités retirées de la réponse du lecteur', !home.player.adPlacements && !home.player.playerAds && !home.player.adSlots && home.player.videoDetails, home.player);
  check('YouTube Music : offre Premium masquée', home.promo === 'none', home.promo);
  check('YouTube Music : fermé sur l\'accueil', !home.open);
  check('YouTube Music : couleur de la fenêtre', colors.some((c) => /^__tf_pwa_color:[0-9a-f]{6}$/.test(c)), colors);
  await shot('accueil');
  await page.click('.toggle-player-page-button');
  await page.waitForTimeout(400);
  const seek = async (t) => { await page.evaluate((t) => new Promise((done) => { const v = document.querySelector('video'); v.pause(); v.addEventListener('seeked', done, { once: true }); v.currentTime = t; }), t); await page.waitForTimeout(900); };
  await seek(10.6);
  // Mesurer le lecteur à la fin de son animation même sur un runner chargé.
  await page.waitForFunction(() => Math.round(document.querySelector('#tf-player')?.getBoundingClientRect().bottom) === 728, null, {timeout:4000}).catch(()=>{});
  const now = () => page.evaluate(() => ({ open: document.documentElement.hasAttribute('data-tf-open'), line: document.querySelector('.tf-active')?.textContent, words: [...document.querySelectorAll('.tf-active span')].map((s) => parseInt(s.style.getPropertyValue('--p'))), bottom: Math.round(document.querySelector('#tf-player').getBoundingClientRect().bottom) }));
  let state = await now();
  check('YouTube Music : grand lecteur ouvert, au-dessus de la barre', state.open && state.bottom === 728, state);
  check('YouTube Music : bonne ligne, mots remplis à leur moment', state.line === 'Une lumière au loin' && state.words[0] === 100 && state.words[1] > 0 && state.words[1] < 100 && state.words[3] === 0, state);
  await shot('lecteur');
  await page.click('.tf-line:nth-child(2)');
  await page.waitForFunction(() => document.querySelector('.tf-active')?.textContent.startsWith('Et je'), null, { timeout: 4000 }).catch(() => {});
  state = await now();
  check('YouTube Music : clic sur une ligne', state.line === 'Et je marche sans savoir où je vais', state);
  await page.click('[title="Réglages"]');
  await page.waitForTimeout(400);
  await shot('reglages');
  await page.keyboard.press('Escape');
  await page.setViewportSize({ width: 412, height: 860 });
  await page.waitForTimeout(900);
  await shot('telephone');
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.click('[title="Réduire"]');
  await page.waitForTimeout(300);
  state = await page.evaluate(() => ({ open: document.documentElement.hasAttribute('data-tf-open'), path: location.pathname }));
  check('YouTube Music : réduire ferme aussi le lecteur du site', !state.open && state.path === '/', state);
  await page.keyboard.press('Alt+l');
  await page.waitForTimeout(200);
  check('YouTube Music : Alt+L', (await now()).open);
  if (process.env.EN_LIGNE) {
    await page.evaluate((art) => play('drivers license', 'Olivia Rodrigo', 'SOUR', art, '/audio?s=242'), art);
    await page.waitForFunction(() => document.querySelectorAll('.tf-line').length > 10 || /Pas de|indisponibles/.test(document.querySelector('.tf-note').textContent), null, { timeout: 15000 });
    check('YouTube Music : paroles trouvées en ligne', (await page.evaluate(() => document.querySelectorAll('button.tf-line').length)) > 20);
  }
  await close();
  host.close();
}

const html = (body, headers = {}) => ({ body: `<!doctype html>${body}`, contentType: 'text/html; charset=utf-8', headers });
const source = (id) => path.join(root, 'addons', id);

async function twitch() {
  const host = await bridge(source('twitch'));
  // Emotes : fausses réponses, à la place des trois services.
  const answers = { 'https://7tv.io/v3/users/twitch/42': { emote_set: { emotes: [{ id: 'A', name: 'renardJoie', flags: 0 }] } }, 'https://api.betterttv.net/3/cached/emotes/global': [{ id: 'B', code: 'cvHazmat' }] };
  const line = (user, text) => `<div class="chat-line__message" data-a-target="chat-line-message" data-a-user="${user}"><div class="chat-line__username-container"><button data-a-target="chat-badge">B</button>${user}</div>: <span data-a-target="chat-line-message-body"><span class="text-fragment" data-a-target="chat-message-text">${text}</span></span></div>`;
  const routes = (url) => {
    if (url.host === 'gql.twitch.tv') return { json: [{ data: { user: { id: '42', login: 'renard', stream: null } } }], headers: { 'access-control-allow-origin': '*' } };
    if (url.host === 'www.twitch.tv') return html(`<title>renard</title><div class="video-player" data-a-target="video-player"><video></video><div class="video-player__overlay"></div></div><div class="chat-scrollable-area__message-container">${line('ami', 'salut renardJoie et cvHazmat')}${line('robot', 'achetez des vues')}</div><div class="community-points-summary"><button id="coffre"><i class="claimable-bonus__icon"></i></button></div>`);
    return /cdn/.test(url.host) ? { body: cover, contentType: 'image/png' } : null;
  };
  const { page, close } = await open(browser, { ...host, send: async (url, body) => {
    const message = JSON.parse(body.slice('__tf_addon:'.length));
    if (message.m !== 'fetch') return host.send(url, body);
    const found = answers[message.url];
    const door = /"door":"(\w+)"/.exec(host.scripts[0])[1];
    return { script: `window[${JSON.stringify(door)}](${JSON.stringify({ n: message.n, value: { status: found ? 200 : 404, url: message.url, body: JSON.stringify(found || {}) } })})` };
  } }, 'https://www.twitch.tv/renard', routes);
  await page.evaluate(() => { window.clics = 0; document.querySelector('#coffre').addEventListener('click', (e) => { clics++; e.currentTarget.remove(); }); return fetch('https://gql.twitch.tv/gql', { method: 'POST' }).then((r) => r.json()); });
  await page.waitForFunction(() => document.querySelectorAll('.tft-emote').length === 2, null, { timeout: 5000 }).catch(() => {});
  const door = /"door":"(\w+)"/.exec(host.scripts[0])[1];
  await page.evaluate(([door]) => window[door]({ settings: { claim_points: true, quality: 'chunked', stay_active: false, theatre: false, quiet_home: true, mute_ads: true, emotes: true, chat_size: 18, stripes: false, times: true, badges: false, highlights: true, mark_words: 'loic', hide_words: 'vues, départ' } }), [door]);
  await page.evaluate((text) => { document.querySelector('.chat-scrollable-area__message-container').insertAdjacentHTML('beforeend', text); document.querySelector('.video-player').insertAdjacentHTML('beforeend', '<span data-a-target="video-ad-label">Pub</span>'); }, line('fan', 'coucou Loic') + line('art', 'des entrevues'));
  await page.waitForTimeout(800);
  const state = () => page.evaluate(() => ({ lines: [...document.querySelectorAll('.chat-line__message')].map((l) => l.className.replace('chat-line__message', '').trim()), emotes: [...document.querySelectorAll('.tft-emote')].map((i) => i.alt), size: getComputedStyle(document.querySelector('.chat-line__message')).fontSize, badge: getComputedStyle(document.querySelector('[data-a-target=chat-badge]')).display, time: document.querySelectorAll('.tft-time').length, muted: document.querySelector('video').muted, quality: localStorage.getItem('video-quality') }));
  let now = await state();
  check('Twitch : emotes à leur place', now.emotes.join() === 'renardJoie,cvHazmat', now);
  check('Twitch : mots masqués et mis en avant, mots entiers seulement', JSON.stringify(now.lines) === '["","tft-hidden","tft-marked",""]', now.lines);
  check('Twitch : taille, badges, heure des nouveaux messages', now.size === '18px' && now.badge === 'none' && now.time === 2, now);
  check('Twitch : meilleure qualité demandée', now.quality === '{"default":"chunked"}', now.quality);
  check('Twitch : son coupé pendant la publicité', now.muted === true);
  await page.evaluate(() => document.querySelector('[data-a-target="video-ad-label"]').remove());
  await page.waitForFunction(() => clics === 1, null, { timeout: 7000 }).catch(() => {});
  now = await state();
  check('Twitch : son rendu après, coffre ouvert une fois', !now.muted && (await page.evaluate(() => clics)) === 1, now);
  await close();
  host.close();
}

async function youtubeVideos() {
  const host = await bridge(source('youtube'));
  const id = 'abcdefghijk';
  const watch = html(`<title>YouTube</title><ytd-guide-entry-renderer><a title="Shorts">Shorts</a></ytd-guide-entry-renderer><ytd-rich-item-renderer id="court"><a href="/shorts/zzzzzzzzzzz">c</a></ytd-rich-item-renderer><ytd-rich-item-renderer id="long"><a href="/watch?v=1">l</a></ytd-rich-item-renderer><div id="related">Suggestions</div>
<div id="movie_player" style="position:relative;width:640px;height:360px"><video muted></video><div class="ytp-progress-bar" style="position:relative;height:6px"></div></div>
<script>window._lact = 1; window.calls = []; const p = document.querySelector('#movie_player'); p.setPlaybackQualityRange = (q) => calls.push(q); p.getAvailableQualityLevels = () => ['hd720', 'large', 'auto']; p.setPlaybackRate = (r) => calls.push(r); document.querySelector('video').src = '/audio?s=60';</script>`);
  const routes = (url, request) => (url.pathname === '/audio' ? music(new URL('https://music.youtube.com' + url.pathname + url.search), request) : url.host === 'www.youtube.com' ? watch : null);
  let asked = '';
  const door = /"door":"(\w+)"/.exec(host.scripts[0])[1];
  const { page, close } = await open(browser, { ...host, send: async (url, body) => {
    const message = JSON.parse(body.slice('__tf_addon:'.length));
    if (message.m !== 'fetch') return host.send(url, body);
    asked = message.url;
    const list = [{ videoID: 'autre', segments: [{ category: 'sponsor', segment: [0, 50], videoDuration: 0 }] }, { videoID: id, segments: [{ category: 'sponsor', segment: [10, 30], videoDuration: 60 }] }];
    return { script: `window["${door}"](${JSON.stringify({ n: message.n, value: { status: 200, url: message.url, body: JSON.stringify(list) } })})` };
  } }, `https://www.youtube.com/shorts/${id}`, routes);
  await page.waitForURL(`**/watch?v=${id}`, { timeout: 5000 }).catch(() => {});
  check('YouTube : Short ouvert comme une vidéo', page.url().endsWith(`/watch?v=${id}`), page.url());
  await page.waitForTimeout(700);
  const settingsNow = { hide_shorts: true, shorts_as_video: true, skip: true, skip_sponsor: true, skip_selfpromo: false, skip_interaction: false, skip_intro: false, skip_outro: false, skip_music_offtopic: false, quality: 'hd1080', speed: 1.5, still_here: true, hide_end_cards: false, focus: false, hide_home: false, hide_related: false, hide_comments: false };
  await page.evaluate(([door, all]) => window[door]({ settings: all }), [door, settingsNow]);
  await page.evaluate(() => { calls.length = 0; const v = document.querySelector('video'); v.currentTime = 12; return v.play(); });
  await page.waitForFunction(() => document.querySelector('video').currentTime >= 30, null, { timeout: 5000 }).catch(() => {});
  const seen = await page.evaluate(() => ({ time: document.querySelector('video').currentTime, notice: document.querySelector('.tfy-notice')?.textContent, bar: document.querySelector('.tfy-sponsor')?.style.left, calls, short: getComputedStyle(document.querySelector('#court')).display, long: getComputedStyle(document.querySelector('#long')).display, guide: getComputedStyle(document.querySelector('ytd-guide-entry-renderer')).display }));
  check('YouTube : séquence passée, avec « Revoir »', seen.time >= 30 && seen.time < 40 && /Sponsor passé \(1[78] s\)Revoir/.test(seen.notice), seen);
  check('YouTube : séquence montrée sur la barre', parseFloat(seen.bar) > 16 && parseFloat(seen.bar) < 17, seen.bar);
  check('YouTube : SponsorBlock ne reçoit pas l\'adresse de la vidéo', /skipSegments\/[0-9a-f]{4}\?/.test(asked) && !asked.includes(id), asked);
  check('YouTube : qualité la plus proche et vitesse', seen.calls.includes('hd720') && seen.calls.includes(1.5), seen.calls);
  check('YouTube : Shorts masqués, le reste non', seen.short === 'none' && seen.guide === 'none' && seen.long !== 'none', seen);
  await page.click('.tfy-notice button');
  await page.waitForTimeout(500);
  const again = await page.evaluate(() => document.querySelector('video').currentTime);
  check('YouTube : « Revoir » y ramène sans repasser', again > 11 && again < 16, again);
  await page.keyboard.press('Alt+j');
  await page.waitForTimeout(150);
  check('YouTube : mode concentration', (await page.evaluate(() => getComputedStyle(document.querySelector('#related')).display)) === 'none');
  await close();
  host.close();
}

async function github() {
  const host = await bridge(source('github'));
  let status = 'In progress';
  const stats = () => `<title>CI · moi/projet@abc · GitHub</title><div class="actions-workflow-stats"><div><span class="text-small">Triggered</span><relative-time datetime="${new Date(Date.now() - 65 * 60000).toISOString()}"></relative-time></div><div><span class="d-block text-small">Status</span><span class="h4">${status}</span></div><div><span class="d-block text-small">Total duration</span><a class="h4">1h 6m</a></div></div>`;
  const old = (name, count) => `<div class="file js-details-container open Details--on" id="diff-${name}" data-tagsearch-path="${name}"><div class="file-header"><button class="js-details-target" aria-label="Toggle diff contents" onclick="this.closest('.file').classList.remove('open','Details--on')"></button><span class="sr-only">${count} changes: ${count} additions &amp; 0 deletions</span></div></div>`;
  const fresh = (name, count) => `<div class="diff-file-header__X"><button data-telemetry-action="shared.file_header.collapse" onclick="this.dataset.telemetryAction='shared.file_header.expand'"></button><h3><a href="#diff-${name}"><code>\u200e${name}\u200e</code></a></h3><span class="sr-only">Lines changed: ${count} additions &amp; 1 deletion</span></div>`;
  const routes = (url) => {
    if (url.host !== 'github.com') return null;
    const policy = { 'content-security-policy': "style-src 'unsafe-inline'; connect-src 'self'; require-trusted-types-for 'script'" };
    if (url.pathname.includes('/actions/runs/')) return html(stats(), policy);
    return html(`<title>Comparaison</title><div class="container-xl" style="max-width:1280px">x</div>${old('web/Cargo.lock', '12')}${old('src/a.rs', '40')}${old('src/enorme.rs', '1,204')}${fresh('package-lock.json', 3)}${fresh('src/b.ts', 9)}`, policy);
  };
  const files = await open(browser, host, 'https://github.com/moi/projet/compare/a...b#diff-src/enorme.rsR3', routes);
  await files.page.waitForTimeout(500);
  const folded = () => files.page.evaluate(() => [...document.querySelectorAll('.file')].map((f) => !f.classList.contains('open')).concat([...document.querySelectorAll('[data-telemetry-action]')].map((b) => b.dataset.telemetryAction.endsWith('expand'))).join());
  check('GitHub : fichiers générés repliés, celui de l\'adresse ouvert', (await folded()) === 'true,false,false,true,false', await folded());
  check('GitHub : toute la largeur', (await files.page.evaluate(() => getComputedStyle(document.querySelector('.container-xl')).maxWidth)) === 'none');
  await files.page.keyboard.press('Alt+g');
  await files.page.waitForTimeout(150);
  check('GitHub : tout replier', (await folded()) === 'true,true,true,true,true', await folded());
  await files.close();

  const run = await open(browser, host, 'https://github.com/moi/projet/actions/runs/7', routes);
  await run.page.waitForTimeout(400);
  const title = await run.page.title();
  check('GitHub : compilation en cours dans le titre', title === '⏳ 1 h 05 · CI · moi/projet@abc · GitHub', title);
  await run.page.evaluate(() => { document.querySelectorAll('.h4')[0].textContent = 'Success'; });
  await run.page.waitForFunction(() => document.title.startsWith('✓'), null, { timeout: 7000 }).catch(() => {});
  check('GitHub : fin signalée une fois', (await run.page.title()) === '✓ 1h 6m · CI · moi/projet@abc · GitHub' && host.actions.filter((a) => a.action === 'toast').map((a) => a.text).join() === '✓ CI : réussie en 1h 6m', host.actions);
  await run.close();
  host.close();
}

async function youtubeDownload() {
  const host = await bridge(source('youtube'));
  const video = (id, label, codec, size) => ({ id, label, height: parseInt(label, 10), codec, hdr: false, size });
  const info = { title: 'Un clip à garder', author: 'La chaîne', duration: 212, audio: { kbps: 130, codec: 'AAC' }, video: [video('313', '2160p', 'VP9', 412e6), video('299', '1080p60', 'H.264', 118e6), video('137', '1080p', 'H.264', 74e6), video('136', '720p', 'H.264', 38e6), video('135', '480p', 'H.264', 19e6), video('134', '360p', 'H.264', 11e6)] };
  const routes = (url) => (url.host === 'www.youtube.com' ? html('<title>YouTube</title><body style="margin:0;background:#0f0f0f"><div id="movie_player" style="position:relative;width:900px;height:506px;background:#0f0f0f"><video></video><div class="ytp-right-controls" style="position:absolute;right:10px;bottom:10px"><button>HD</button></div></div>') : null);
  const { page, close } = await open(browser, { ...host, send: (url, body) => host.send(url, body, info) }, 'https://www.youtube.com/watch?v=abcdefghijk&list=RD1', routes);
  const asked = () => host.actions.filter((a) => a.action === 'media' && a.asked).map((a) => a.asked);
  await page.click('.tfy-dl-button');
  await page.waitForSelector('.tfy-dl-list button', { timeout: 5000 });
  const labels = await page.$$eval('.tfy-dl-list b', (list) => list.map((one) => one.textContent).join());
  check('Téléchargement : toutes les qualités', labels === '2160p,1080p60,1080p,720p,480p,360p', labels);
  if (process.env.CAPTURES) await page.screenshot({ path: path.join(process.env.CAPTURES, 'mp4.png') });
  await page.click('.tfy-dl-list button:has-text("720p")');
  await page.selectOption('select[aria-label=Compression]', 'h265-28');
  await page.selectOption('select[aria-label=Son]', '96');
  await page.click('.tfy-dl-go');
  await page.waitForFunction(() => !document.querySelector('.tfy-dl'), null, { timeout: 3000 });
  check('Téléchargement : MP4 compressé demandé', isDeepStrictEqual(asked()[0], { url: 'https://www.youtube.com/watch?v=abcdefghijk', value: { title: 'Un clip à garder', output: { format: 'mp4', id: '136', height: 720, audio_kbps: 96, compression: { codec: 'h265', crf: 28 } } } }), asked()[0]);
  await page.keyboard.press('Alt+t');
  await page.waitForSelector('.tfy-dl-list');
  await page.selectOption('select[aria-label=Compression]', 'size');
  await page.click('.tfy-dl-sizes button:has-text("10")');
  if (process.env.CAPTURES) await page.screenshot({ path: path.join(process.env.CAPTURES, 'taille.png') });
  await page.click('[role=tab]:has-text("MP3")');
  await page.selectOption('select[aria-label="Qualité"]', '320');
  check('Téléchargement : avertit quand la qualité ne sert à rien', /130 kbit/.test(await page.textContent('.tfy-dl-note')));
  if (process.env.CAPTURES) await page.screenshot({ path: path.join(process.env.CAPTURES, 'mp3.png') });
  await page.click('.tfy-dl-go');
  await page.waitForFunction(() => !document.querySelector('.tfy-dl'), null, { timeout: 3000 });
  check('Téléchargement : MP3 demandé', isDeepStrictEqual(asked()[1]?.value.output, { format: 'mp3', kbps: 320, mono: false }), asked()[1]);
  await page.keyboard.press('Alt+t');
  await page.waitForSelector('.tfy-dl');
  await page.keyboard.press('Escape');
  check('Téléchargement : Échap ferme', (await page.$('.tfy-dl')) === null);
  await close();
  host.close();
}

// YouTube exige une connexion : proposer la session, sans jamais l'utiliser sans un clic.
async function youtubeSession() {
  const robot = ['le site demande de prouver que vous n\'êtes pas un robot', 'account'];
  const info = { title: 'Un clip à garder', author: 'La chaîne', duration: 212, audio: null, video: [{ id: '137', label: '1080p', height: 1080, codec: 'H.264', hdr: false, size: 74e6 }] };
  const routes = (url) => (url.host === 'www.youtube.com' ? html('<title>YouTube</title><body style="margin:0;background:#0f0f0f"><div id="movie_player"><video></video><div class="ytp-right-controls"></div></div>') : null);
  const start = async (refus) => {
    const host = await bridge(source('youtube'));
    const tab = await open(browser, { ...host, send: (url, body) => host.send(url, body, info, refus) }, 'https://www.youtube.com/watch?v=abcdefghijk', routes);
    const text = () => tab.page.$eval('.tfy-dl-body', (body) => body.textContent);
    const until = (part) => tab.page.waitForFunction((part) => document.querySelector('.tfy-dl-body')?.textContent.includes(part), part, { timeout: 5000 }).catch(() => {});
    const sessions = () => host.actions.filter((a) => a.action === 'media' && a.session).length;
    await tab.page.keyboard.press('Alt+t');
    return { ...tab, host, text, until, sessions, stop: async () => { await tab.close(); host.close(); } };
  };
  const use = '.tfy-dl-go:has-text("Utiliser ma session YouTube")';

  let one = await start({ sans: robot });
  await one.until('robot');
  let shown = await one.text();
  check('Session : raison, risque et proposition', /^Le site demande de prouver/.test(shown) && /au nom de votre compte/.test(shown) && /suspendre/.test(shown) && /ne quitte pas cet ordinateur/.test(shown) && await one.page.$(use), shown);
  check('Session : rien sans un clic', one.sessions() === 0);
  if (process.env.CAPTURES) await one.page.screenshot({ path: path.join(process.env.CAPTURES, 'session.png') });
  await one.page.click(use);
  await one.page.waitForSelector('.tfy-dl-list button', { timeout: 5000 });
  await one.page.click('.tfy-dl-go');
  await one.page.waitForFunction(() => !document.querySelector('.tfy-dl'), null, { timeout: 3000 });
  const asked = one.host.actions.find((a) => a.asked)?.asked;
  check('Session : le téléchargement la demande aussi', asked?.value.session === true && asked.value.output.id === '137', asked);
  await one.page.keyboard.press('Alt+t');
  await one.page.waitForSelector('.tfy-dl-list button', { timeout: 5000 });
  check('Session : fenêtre rouverte sans nouveau refus', one.sessions() === 2, one.sessions());
  await one.stop();

  const again = 'vidéo refusée : le site demande encore de prouver que vous n\'êtes pas un robot, même avec votre session. Réessayez plus tard';
  one = await start({ sans: robot, avec: [again, ''] });
  await one.until('robot');
  await one.page.click(use);
  await one.until('même avec votre session');
  await one.page.waitForTimeout(400);
  shown = await one.text();
  check('Session : refus persistant dit, sans nouvel essai', shown.includes('même avec votre session') && one.sessions() === 1 && !(await one.page.$(use)), [shown, one.sessions()]);
  await one.stop();

  one = await start({ sans: robot, avec: ['vous n\'êtes pas connecté à YouTube dans TitanFox', 'signed_out'] });
  await one.until('robot');
  await one.page.click(use);
  await one.until('pas connecté');
  check('Session : pas connecté', /Connectez-vous sur cette page/.test(await one.text()), await one.text());
  await one.stop();

  one = await start({ sans: robot, avec: ['votre session n\'a pas été utilisée', 'cancelled'] });
  await one.until('robot');
  await one.page.click(use);
  await one.until('demande une connexion');
  check('Session : question refusée, proposition gardée', !!(await one.page.$(use)) && one.sessions() === 1, await one.text());
  // « Toujours » : sans question de l'addon ; la page ne peut pas l'activer elle-même.
  const door = /"door":"(\w+)"/.exec(one.host.scripts[0])[1];
  const token = /"token":"(\w+)"/.exec(one.host.scripts[0])[1];
  const forged = await one.host.send('https://www.youtube.com/', '__tf_addon:' + JSON.stringify({ a: 'youtube', t: token, m: 'setting', key: 'session_always', value: true }));
  check('Session : « Toujours » ne s\'active pas depuis la page', forged.action === 'ignore', forged);
  await one.page.keyboard.press('Escape');
  await one.page.evaluate(([door, settings]) => window[door]({ settings }), [door, { session_always: true, download_button: true }]);
  const before = one.sessions();
  await one.page.keyboard.press('Alt+t');
  await one.until('demande une connexion');
  check('Session : « Toujours » la demande une seule fois', one.sessions() === before + 1, one.sessions());
  await one.stop();

  // Navigateur d'avant 0.5.21 : pas de code, le message seul.
  one = await start({ sans: ['le site demande de prouver que vous n\'êtes pas un robot : réessayez plus tard', ''] });
  await one.until('robot');
  check('Session : ancien navigateur, simple message', /^Impossible : /.test(await one.text()) && !(await one.page.$(use)), await one.text());
  await one.stop();
}

// --- Scripts utilisateur (.user.js) ------------------------------------------
async function userscripts() {
  const write = (name, head, code) => {
    const file = path.join(temp, `${name}.user.js`);
    fs.writeFileSync(file, `// ==UserScript==\n// @name ${name}\n// @version 1\n${head.map((line) => `// @${line}\n`).join('')}// ==/UserScript==\n${code}`);
    return file;
  };
  // Politique de sécurité stricte : ni `eval`, ni styles, ni scripts en ligne.
  const csp = { 'content-security-policy': "default-src 'self'; style-src 'none'; script-src 'self'" };
  const page = { body: '<!doctype html><title>Site</title><h1>Un</h1>', contentType: 'text/html', headers: csp };
  const file = write('Compteur', ['match https://site.test/oui*', 'grant GM_getValue', 'grant GM_setValue', 'grant GM_listValues', 'grant GM_deleteValue', 'grant GM_addStyle', 'grant GM_xmlhttpRequest', 'connect api.test'], `
    let copy = 'nom libre', stored = 1;
    const count = GM_getValue('compte', 0) + 1;
    GM_setValue('compte', count);
    GM_setValue('objet', { a: [1, 'é'] });
    GM_setValue('retire', 1);
    GM_deleteValue('retire');
    GM_addStyle('h1 { color: rgb(1, 2, 3) }');
    GM_xmlhttpRequest({ url: 'https://ailleurs.test/', onload: () => { window.xhr = 'passée'; }, onerror: (r) => { window.xhr = r.error; } });
    unsafeWindow.result = { count, keys: GM_listValues().sort(), object: GM_getValue('objet').a[1], absent: GM_getValue('rien', 'défaut'), name: GM_info.script.name, handler: GM_info.scriptHandler, self: this === window, state: document.readyState };
    (async () => { window.later = [await GM.getValue('compte'), (await GM.listValues()).length, await GM.getValue('rien', 'x')]; })();
  `);
  const run = async (script, url) => {
    const host = await bridge(script, false, 'scripts');
    const site = await open(browser, host, url, () => page);
    await site.page.waitForTimeout(500);
    const seen = await site.page.evaluate(() => ({ result: window.result, later: window.later, xhr: window.xhr, color: getComputedStyle(document.querySelector('h1')).color, everywhere: window.everywhere, stolen: window.stolen }));
    await site.close();
    host.close();
    return seen;
  };
  const one = await run(file, 'https://site.test/oui');
  check('Script : valeurs, page et informations', JSON.stringify(one.result) === JSON.stringify({ count: 1, keys: ['compte', 'objet'], object: 'é', absent: 'défaut', name: 'Compteur', handler: 'TitanFox', self: true, state: 'interactive' }) || one.result?.state === 'complete', one.result);
  check('Script : style malgré la politique du site', one.color === 'rgb(1, 2, 3)', one.color);
  check('Script : domaine hors de @connect refusé', /hosts/.test(one.xhr || ''), one.xhr);
  check('Script : fonctions GM.*', JSON.stringify(one.later) === '[1,2,"x"]', one.later);
  const two = await run(file, 'https://site.test/oui?encore');
  check('Script : valeur gardée d’une page à l’autre', two.result?.count === 2, two.result);
  check('Script : rien sur les autres pages', (await run(file, 'https://site.test/non')).result === undefined);

  // Il referme la fonction pour agir partout, sans regard pour « @match ».
  for (const [index, code] of ['} , (window.everywhere = 1), function () {', '})(); }, (window.everywhere = 1), function () { (function () {', '}).call(window); })(); } }, (window.everywhere = 1), function (titan) { { (async () => { (function () {', 'window.everywhere = 1; /*'].entries()) {
    const host = await bridge(write(`Evade${index}`, ['match https://site.test/oui*'], code), false, 'evades');
    const context = await browser.newContext();
    const other = await context.newPage();
    await other.addInitScript('window.ipc = { postMessage() {} };');
    for (const script of host.scripts) await other.addInitScript(script);
    await other.route('**/*', (route) => route.fulfill(page));
    await other.goto('https://banque.test/');
    check(`Script : ne sort pas de ses sites (${index + 1})`, (await other.evaluate(() => window.everywhere)) === undefined, code);
    await context.close();
    host.close();
  }
}

async function catalogue() {
  const { testCatalogue } = await import('./catalogue.mjs');
  await testCatalogue({ bridge, browser, check, html, open, source });
}
async function background() {
  const { testBackground } = await import('./background.mjs');
  await testBackground({bridge,browser,source,check});
}
// Barre latérale de Twitch, telle que le site la construit : un direct, une chaîne hors ligne.
async function twitchPreview() {
  const host = await bridge(source('twitch'));
  const side = (login, live) => `<div class="side-nav-card"><a class="side-nav-card__link" href="/${login}" style="display:block;width:220px;height:42px"><div class="side-nav-card__avatar${live ? '' : ' side-nav-card__avatar--offline'}"></div><p title="${login}" data-a-target="side-nav-title">${login}</p><p title="Discussions">Discussions</p><div data-a-target="side-nav-live-status">${live ? '<div class="tw-channel-status-indicator"></div>' : 'Déconnecté(e)'}</div></a></div>`;
  const edge = { node: { broadcaster: { id: '7', login: 'renard', broadcastSettings: { title: 'Balade en forêt' } }, game: { displayName: 'Discussions' } } };
  const answer = [{ data: { sideNav: { sections: { edges: [{ node: { content: { edges: [edge] } } }] } } } }];
  const players = [];
  const routes = (url) => {
    if (url.host === 'gql.twitch.tv') return { json: answer, headers: { 'access-control-allow-origin': '*' } };
    if (url.host === 'player.twitch.tv') { players.push(url.search); return html(`<body style="background:#264"><script>setTimeout(() => parent.postMessage({ eventName: 'UPDATE_STATE', params: { playback: 'Playing' } }, '*'), 300)</script>`); }
    if (url.host === 'www.twitch.tv') return html(`<title>Twitch</title><style>p{margin:0}.side-nav-card{width:220px}</style>${side('renard', true)}${side('hibou', false)}<div class="side-nav-card"><a class="side-nav-card" href="/Lynx" style="display:block;height:42px"><div class="side-nav-card__avatar"><img alt="Lynx" width="30"></div></a></div><main style="height:400px">accueil</main><div class="tw-dialog-layer"><div class="online-side-nav-channel-tooltip__body"><p>Bulle du site</p></div></div>`);
    return /cdn/.test(url.host) ? { body: cover, contentType: 'image/png' } : null;
  };
  const { page, close } = await open(browser, host, 'https://www.twitch.tv/directory', routes);
  await page.evaluate(() => fetch('https://gql.twitch.tv/gql', { method: 'POST' }).then((r) => r.json()));
  const state = () => page.evaluate(() => { const box = document.querySelector('.tft-preview'), frame = box?.querySelector('iframe'); return { text: box && [...box.querySelectorAll('b, span')].map((n) => n.textContent), image: !!box?.querySelector('img'), playing: !!frame && frame.matches('.tft-playing'), inside: !!box && box.getBoundingClientRect().left > 220 && box.getBoundingClientRect().top >= 0, bubble: getComputedStyle(document.querySelector('.tw-dialog-layer')).visibility, titles: document.querySelectorAll('.side-nav-card [title]:not([title=""])').length }; });
  await page.hover('a[href="/hibou"]');
  await page.waitForTimeout(500);
  let now = await state();
  check('Twitch : pas d\'aperçu pour une chaîne hors ligne', !now.text && players.length === 0 && now.titles === 4, now);
  await page.hover('a[href="/renard"]');
  await page.waitForSelector('.tft-preview', { timeout: 2000 }).catch(() => {});
  now = await state();
  check('Twitch : image, titre et jeu au survol, à la place des bulles', now.image && now.inside && JSON.stringify(now.text) === '["Balade en forêt","renard · Discussions"]' && now.bubble === 'hidden' && now.titles === 2, now);
  await page.waitForSelector('.tft-playing', { timeout: 3000 }).catch(() => {});
  check('Twitch : le direct joue, sans le son', (await state()).playing && /channel=renard/.test(players[0]) && /muted=true/.test(players[0]), players);
  if (shots) await page.screenshot({ path: path.join(shots, 'twitch-apercu.png') });
  await page.hover('a[href="/Lynx"]');
  await page.waitForFunction(() => /Lynx/.test(document.querySelector('.tft-preview')?.textContent), null, { timeout: 2000 }).catch(() => {});
  now = await state();
  check('Twitch : aperçu aussi quand la barre est repliée', now.text?.[1] === 'Lynx', now);
  await page.hover('main');
  now = await state();
  check('Twitch : plus rien quand la souris part', !now.text && now.bubble === 'visible' && now.titles === 4 && page.frames().length === 1, now);
  await close();
  host.close();
}

const tests = [runtime, userscripts, youtube, youtubeDownload, youtubeSession, twitch, twitchPreview, youtubeVideos, github, uberEats, catalogue, background];
try {
  if (process.env.ADDON_TEST) {
    const test = tests.find(fn => fn.name === process.env.ADDON_TEST);
    if (!test) throw new Error('Tests disponibles : ' + tests.map(fn => fn.name).join(', '));
    await test();
  } else {
    await Promise.all(tests.filter(test => test !== catalogue && test !== background).map(test => test()));
    await catalogue();
    await background();
  }
} catch (error) { check('essai mené au bout', false, error.stack); }
await browser.close();
fs.rmSync(temp, { recursive: true, force: true });
console.log(failures ? `${failures} ÉCHEC(S)` : `Tout va bien (${((Date.now() - started) / 1000).toFixed(1)} s).`);
process.exit(failures ? 1 : 0);

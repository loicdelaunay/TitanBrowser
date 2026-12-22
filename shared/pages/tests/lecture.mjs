// Essai du mode lecture dans un vrai Chromium, sur une fausse page dont la
// politique de sécurité interdit styles en ligne et écriture de HTML.
//
//   cargo run -q -p titanfox-pages --example lecture > scripts.json
//   node shared/pages/tests/lecture.mjs scripts.json [dossier des captures]
import { createRequire } from 'node:module';
import fs from 'node:fs';
import path from 'node:path';

const { chromium } = createRequire(import.meta.url)('playwright');
const scripts = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const shots = process.argv[3];
let failures = 0;
const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ' : ' + JSON.stringify(detail)}`); if (!ok) failures++; };

const CSP = "default-src 'none'; script-src 'nonce-site'; style-src 'nonce-site'; img-src 'self'; frame-src https://www.youtube-nocookie.com; " +
  "require-trusted-types-for 'script'; trusted-types 'none'; base-uri 'none'; form-action 'none'";
const text = (n) => `Paragraphe ${n}. Les marées de la baie, dit-on, montent à la vitesse d'un cheval au galop, et chacun ici sait lire l'heure à la couleur du sable. Le guide avance sans hâte, son bâton devant lui, et raconte la mer d'autrefois à ceux qui le suivent.`;
const PIXEL = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==', 'base64');
const PAGE = (body) => `<!doctype html><html lang="fr"><head><meta charset="utf-8"><title>La traversée de la baie - Exemple</title>
<meta property="og:site_name" content="Le Journal"><meta name="author" content="Anne Dupont"><meta property="article:published_time" content="2026-03-14T08:00:00Z">
<style nonce="site">
  * { font-family: "Comic Sans MS" !important; } div, dialog, button, p, main { background: pink !important; color: lime !important; }
  dialog { width: 200px !important; opacity: .3 !important; transform: rotate(9deg) !important; }
  nav { position: fixed; z-index: 2147483647; top: 0; } .haut { height: 900px }</style></head>
<body><nav>Menu du site</nav><div class="haut">Bandeau</div>${body}
<script nonce="site">
  window.pirate = 0; window.clicks = 0; window.keys = 0;
  document.addEventListener('click', () => window.clicks++); document.addEventListener('keydown', () => window.keys++);
</script></body></html>`;
const ARTICLE = PAGE(`<article class="contenu"><h1>La traversée de la baie</h1>
<p>${text(1)} <a id="lien" href="/suite?x=1">La suite</a> et <a href="#note">la note</a>, <a href="#commentaires">les commentaires</a>.</p>
<p>${text(2)} <a href="javascript:window.pirate=1">piège</a> <a href="data:text/html,<script>1</script>">second piège</a></p>
<p onclick="window.pirate=1" style="color:red">${text(3)}</p><h2 id="partie">Le départ</h2>
<figure><img src="/photo.png" alt="La baie" onload="window.pirate=1" onerror="window.pirate=1"><figcaption>Le matin</figcaption></figure>
${Array.from({ length: 14 }, (_, i) => `<p>${text(i + 4)}</p>`).join('')}
<script nonce="site">window.executions = (window.executions || 0) + 1;</script>
<iframe src="https://www.youtube-nocookie.com/embed/abc"></iframe><iframe src="https://pirate.example/embed/abc"></iframe>
<form action="/vol"><input name="mdp"><p>${text(20)}</p></form><mon-element><p>${text(21)}</p></mon-element>
<blockquote><p>${text(22)}</p></blockquote><p id="note">Note de bas de page : ${text(23)}</p></article>
<section id="commentaires"><p>Premier !</p></section>`);

const browser = await chromium.launch();
const context = await browser.newContext({ viewport: { width: 1200, height: 800 }, colorScheme: 'light' });
const violations = [];
async function open(html, setup, csp = CSP) {
  const page = await context.newPage();
  page.on('pageerror', (error) => check('aucune erreur dans la page', false, error.message));
  page.on('console', (message) => { if (/Content Security|TrustedHTML/.test(message.text())) violations.push(message.text()); });
  const messages = [];
  await page.exposeBinding('__toHost', (_, body) => { messages.push(body); });
  await page.addInitScript('window.ipc = Object.freeze({ postMessage: (body) => window.__toHost(body) });');
  if (setup) await page.addInitScript(setup);
  await page.route('**/*', (route) => {
    const url = new URL(route.request().url());
    if (url.pathname === '/photo.png') return route.fulfill({ contentType: 'image/png', body: PIXEL });
    if (url.hostname !== 'exemple.fr') return route.abort();
    return route.fulfill({ contentType: 'text/html; charset=utf-8', headers: { 'content-security-policy': csp }, body: url.pathname === '/article' ? html : PAGE('<p>Autre page</p>') });
  });
  await page.goto('https://exemple.fr/article');
  // Comme les moteurs : hors de la politique de la page, valeur en JSON.
  const cdp = await context.newCDPSession(page);
  const run = async (script) => {
    const { result, exceptionDetails } = await cdp.send('Runtime.evaluate', { expression: script, returnByValue: true, userGesture: true });
    if (exceptionDetails) throw new Error(exceptionDetails.exception?.description || exceptionDetails.text);
    return result.value;
  };
  return { page, run, messages, state: async () => JSON.parse(await run(scripts.check)) };
}
/** Dans la vue : `fn(shadow, dialog)`. */
const inView = (page, fn, argument) => page.evaluate(`((fn, argument) => { const frame = document.querySelector('dialog[data-titanfox-reader]'); return frame && fn(frame.firstElementChild.shadowRoot, frame, argument); })(${fn}, ${JSON.stringify(argument ?? null)})`);
const shot = async (page, name) => { if (shots) { fs.mkdirSync(shots, { recursive: true }); await page.screenshot({ path: path.join(shots, name + '.png'), caret: 'initial' }); } };

// --- Article sur une page stricte ---
{
  const { page, run, messages, state } = await open(ARTICLE);
  check('la politique du site est bien appliquée', await page.evaluate(() => { try { document.createElement('div').innerHTML = '<b>'; return false; } catch { return true; } }));
  violations.length = 0;
  const first = await state();
  check('article reconnu', first.readerable && !first.open && !first.left, first);
  await page.evaluate(() => scrollTo(0, 640));
  // Tout ce qui distingue la page avant et après, défilement compris.
  const snapshot = () => page.evaluate(() => [document.documentElement.outerHTML, scrollX, scrollY, document.adoptedStyleSheets.length, getComputedStyle(document.documentElement).overflowY].join('|'));
  const before = await snapshot();
  check('vue ouverte', await run(scripts.enter) === true);
  check('vue déjà ouverte : pas de seconde vue', await run(scripts.enter) === true && (await state()).open && await page.locator('dialog').count() === 1);
  const seen = await inView(page, (shadow, frame) => {
    const main = shadow.querySelector('main'), box = frame.getBoundingClientRect(), style = getComputedStyle(main.querySelector('article p'));
    return {
      title: main.querySelector('h1').textContent, titles: main.querySelectorAll('h1').length, meta: [...main.querySelectorAll('.meta')].map((p) => p.textContent),
      paragraphs: main.querySelectorAll('article p').length, menu: /Menu du site|Bandeau/.test(main.textContent),
      forbidden: main.querySelectorAll('script, style, form, input, object, mon-element').length,
      handlers: [...main.querySelectorAll('*')].flatMap((e) => [...e.attributes]).filter((a) => /^on|^style$|^class$/.test(a.name) && a.ownerElement.className !== 'meta').map((a) => a.name),
      frames: [...main.querySelectorAll('iframe')].map((f) => f.src), traps: [/piège/.test(main.textContent), ...[...main.querySelectorAll('a')].filter((a) => /piège/.test(a.textContent)).map((a) => a.getAttribute('href'))],
      image: main.querySelector('img').naturalWidth, box: [box.x, box.y, box.width, box.height], font: style.fontFamily, size: style.fontSize, color: style.color, background: style.backgroundColor,
      opacity: getComputedStyle(frame).opacity, transform: getComputedStyle(frame).transform, top: document.elementFromPoint(5, 5) === frame.firstElementChild,
    };
  });
  check('titre, auteur, date et durée', seen.title === 'La traversée de la baie' && seen.titles === 1 && seen.meta[0] === 'Le Journal · Anne Dupont · 14 mars 2026' && /^Environ \d+ min de lecture$/.test(seen.meta[1]), seen);
  check('texte complet, sans le reste de la page', seen.paragraphs === 20 && !seen.menu, seen);
  check('ni script, ni formulaire, ni gestionnaire, ni style du site', seen.forbidden === 0 && seen.handlers.length === 0, seen);
  check('seule la vidéo connue est gardée', seen.frames.length === 1 && seen.frames[0].startsWith('https://www.youtube-nocookie.com/'), seen.frames);
  check('liens piégés neutralisés', seen.traps[0] && seen.traps.slice(1).every((href) => href === null), seen.traps);
  check('image affichée', seen.image === 1, seen.image);
  check('isolée des styles du site et au-dessus de tout', seen.font.startsWith('Georgia') && seen.color === 'rgb(31, 31, 31)' && seen.background === 'rgba(0, 0, 0, 0)' && seen.opacity === '1' && seen.transform === 'none' && seen.box.join() === '0,0,1200,800' && seen.top, seen);
  await shot(page, 'clair');

  // Réglages depuis la vue.
  await page.getByRole('button', { name: 'Thème et texte' }).click();
  await page.getByRole('radio', { name: 'Sombre' }).click();
  await page.getByRole('button', { name: 'Taille du texte : augmenter' }).click();
  await page.getByRole('radio', { name: 'Sans' }).click();
  await page.getByRole('button', { name: 'Largeur du texte : augmenter' }).click();
  await page.getByRole('button', { name: 'Interligne : augmenter' }).click();
  await page.getByRole('checkbox').check();
  const look = () => inView(page, (shadow) => { const s = getComputedStyle(shadow.querySelector('article p')), v = getComputedStyle(shadow.querySelector('.view')); return [v.backgroundColor, s.fontSize, s.fontFamily.split(',')[0], getComputedStyle(shadow.querySelector('main')).maxWidth, s.lineHeight].join('|'); });
  check('réglages appliqués', await look() === 'rgb(29, 27, 32)|20px|system-ui|880px|36px', await look());
  const sent = messages.map((m) => (m.startsWith('__tf_reader:jeton:') ? JSON.parse(m.slice(18)) : null));
  check('réglages transmis à TitanFox', JSON.stringify(sent.filter((m) => m?.look).at(-1)) === '{"look":{"theme":"dark","font_size":20,"serif":false,"width":44,"line_height":180}}' && sent.at(-1)?.always === true, sent.slice(-2));
  await shot(page, 'sombre');
  await run(scripts.look);
  check('réglages reçus de TitanFox', await look() === 'rgb(244, 236, 216)|24px|system-ui|1248px|46.8px', await look());
  await shot(page, 'sepia');
  await page.keyboard.press('Escape');
  check('Échap ferme d’abord le panneau', (await state()).open && await inView(page, (shadow) => shadow.querySelector('.panel').hidden));

  // Liens : renvoi dans l'article, puis hors de l'article.
  await page.getByRole('dialog').getByRole('link', { name: 'la note' }).click();
  check('renvoi dans l’article', await inView(page, (shadow, frame) => frame.scrollTop > 0 && shadow.getElementById('note').getBoundingClientRect().top < 800) && (await state()).open && !page.url().includes('#'));
  await page.keyboard.press('PageUp');
  check('la page n’a rien reçu', await page.evaluate(() => window.clicks + window.keys) === 0 && await page.evaluate(() => scrollY) === 640);
  check('aucun script de l’article exécuté', await page.evaluate(() => [window.pirate, window.executions].join()) === '0,1');

  // Impression : tout l'article, rien de la page.
  const pdf = await page.pdf({ format: 'A5' });
  const pages = pdf.toString('latin1').match(/\/Type\s*\/Page\b/g).length;
  check('impression sur plusieurs pages', pages >= 4 && pages <= 14, pages);
  if (shots) fs.writeFileSync(path.join(shots, 'impression.pdf'), pdf);

  // Sortie.
  await page.keyboard.press('Escape');
  check('Échap quitte la lecture', !(await state()).open && (await state()).left);
  check('page rendue telle quelle, défilement compris', await snapshot() === before, [before, await snapshot()]);
  check('sortie signalée à TitanFox', messages.at(-1) === '__tf_reader:jeton:{"closed":true}', messages.at(-1));
  await run(scripts.private);
  check('choix « toujours » absent quand il n’est pas proposé', await inView(page, (shadow) => shadow.querySelector('input') === null));
  await run(scripts.exit);
  check('sortie demandée par TitanFox', await snapshot() === before);
  await run(scripts.enter);
  await page.getByRole('dialog').getByRole('link', { name: 'les commentaires' }).click();
  check('renvoi hors de l’article : retour à la page', !(await state()).open && page.url().endsWith('#commentaires'));
  check('aucun accroc à la politique de sécurité', violations.length === 0, violations);
  await run(scripts.enter);
  await page.getByRole('dialog').getByRole('link', { name: 'La suite' }).click();
  await page.waitForURL('https://exemple.fr/suite?x=1');
  check('lien suivi, lecture quittée', !(await state()).open);
  await page.goBack();
  check('retour à la page d’origine, sans la vue', !(await state()).open && await page.locator('dialog').count() === 0);
  await page.close();
}

// --- Mode sombre des pages, le vrai, dans ses cinq modes : la vue garde ses couleurs ---
for (const [index, dark] of scripts.dark.entries()) {
  const { page, run } = await open(ARTICLE, dark, "script-src 'unsafe-inline'");
  await page.waitForTimeout(150);
  const colour = async () => {
    const png = await page.screenshot({ clip: { x: 20, y: 400, width: 1, height: 1 }, caret: 'initial' });
    return page.evaluate(async (data) => {
      const bitmap = await createImageBitmap(new Blob([Uint8Array.from(atob(data), (c) => c.charCodeAt(0))]));
      const canvas = new OffscreenCanvas(1, 1).getContext('2d');
      canvas.drawImage(bitmap, 0, 0);
      return [...canvas.getImageData(0, 0, 1, 1).data].slice(0, 3).join();
    }, png.toString('base64'));
  };
  const before = await colour();
  await run(scripts.enter);
  const reading = await colour();
  await page.waitForTimeout(200);
  await run(scripts.exit);
  const after = await colour();
  check(`mode sombre ${index + 1} : sans effet sur la vue, rétabli ensuite`, reading === '255,255,255' && before !== reading && after === before, { before, reading, after });
  await page.close();
}

// --- Lecture à voix haute (Chromium sans tête n'a pas de voix : elles sont simulées) ---
{
  const { page, run } = await open(ARTICLE, `window.spoken = [];
    Object.defineProperty(window, 'speechSynthesis', { value: { speak: (u) => { window.spoken.push(u); }, cancel: () => { window.cancelled = (window.cancelled || 0) + 1; } } });`);
  await run(scripts.enter);
  await page.getByRole('button', { name: 'Lire à voix haute' }).click();
  const next = () => page.evaluate(() => { const last = window.spoken.at(-1); last.onend?.(); });
  await next();
  const state = await page.evaluate(() => ({ texts: window.spoken.map((u) => u.text), lang: window.spoken[0].lang }));
  check('voix : titre puis paragraphes, en morceaux courts', state.texts[0] === 'La traversée de la baie' && state.texts[1].startsWith('Paragraphe 1.') && state.lang === 'fr' && state.texts.every((t) => t.length <= 240), state);
  check('voix : passage lu mis en évidence', await inView(page, (shadow) => shadow.querySelectorAll('.spoken').length) === 1);
  await page.getByRole('button', { name: 'Mettre la lecture en pause' }).click();
  const count = await page.evaluate(() => window.spoken.length);
  await next();
  check('voix : pause', await inView(page, (shadow) => shadow.querySelectorAll('.spoken').length) === 0 && await page.evaluate(() => window.spoken.length) === count);
  await page.close();
}

// --- Page sans article ---
{
  const { page, run, state } = await open(PAGE('<p>Rien à lire.</p>'));
  check('page sans article : non reconnue', !(await state()).readerable);
  check('page sans article : refus signalé dans la page', await run(scripts.enter) === false && !(await state()).open && await page.getByText('Aucun article à afficher').isVisible());
  await page.close();
}

await browser.close();
console.log(failures ? `${failures} échec(s)` : 'Tout est bon.');
process.exit(failures ? 1 : 0);

// Essai dans Chromium du script qui reconnaît les raccourcis dans les pages
// sur Mac (`shell/src/webkit/page_bridge.js`), avec la vraie table.
//
//   cargo run -q -p titanfox-ipc --example raccourcis > touches.json
//   node shared/ipc/tests/raccourcis.mjs touches.json
import { createRequire } from 'node:module';
import fs from 'node:fs';

const { chromium } = createRequire(import.meta.url)('playwright');
const keys = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));
const bridge = fs.readFileSync(new URL('../../../shell/src/webkit/page_bridge.js', import.meta.url), 'utf8');
let failures = 0;
const check = (what, ok, detail = '') => { console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ' : ' + JSON.stringify(detail)}`); if (!ok) failures++; };

const browser = await chromium.launch();
const page = await browser.newPage();
await page.addInitScript('window.sent = []; window.ipc = { postMessage: (m) => window.sent.push(m) };');
await page.addInitScript(`window.__tfKeys = ${JSON.stringify(keys)};`);
await page.addInitScript(bridge);
await page.route('**/*', (route) => route.fulfill({ contentType: 'text/html', body: '<!doctype html><title>x</title><input>' }));
await page.goto('https://exemple.test/');

/** Ce que la page envoie pour une frappe, et si elle l'a gardée pour elle. */
const press = (key, code, held = '') => page.evaluate(([key, code, held]) => {
  window.sent = [];
  const event = new KeyboardEvent('keydown', { key, code, metaKey: held.includes('⌘'), shiftKey: held.includes('⇧'), altKey: held.includes('⌥'), ctrlKey: held.includes('⌃'), bubbles: true, cancelable: true });
  const kept = document.body.dispatchEvent(event);
  const shortcut = window.sent.find((m) => m.startsWith('__tf_shortcut:'));
  return { shortcut: shortcut ? JSON.parse(shortcut.slice(14)) : null, kept, other: window.sent.find((m) => m.startsWith('__tf_key:')) };
}, [key, code, held]);

for (const [what, args, expected] of [
  ['⌘T', ['t', 'KeyT', '⌘'], 'new_tab'],
  ['⌘⇧T', ['T', 'KeyT', '⌘⇧'], 'reopen_closed_tab'],
  ['⌘1 : premier onglet', ['1', 'Digit1', '⌘'], { select_tab: 0 }],
  ['⌘1 en AZERTY', ['&', 'Digit1', '⌘'], { select_tab: 0 }],
  ['⌘9 : dernier onglet', ['9', 'Digit9', '⌘'], { select_tab: 255 }],
  ['⌘⇧] donné comme }', ['}', 'BracketRight', '⌘⇧'], 'next_tab'],
  ['⌘⇧] donné comme ]', [']', 'BracketRight', '⌘⇧'], 'next_tab'],
  ['⌘[', ['[', 'BracketLeft', '⌘'], 'back'],
  ['⌃⇥', ['Tab', 'Tab', '⌃'], 'next_tab'],
  ['⌃⇧⇥', ['Tab', 'Tab', '⌃⇧'], 'previous_tab'],
  ['⌘⌥I, écrit « ˆ » par ⌥', ['ˆ', 'KeyI', '⌘⌥'], 'dev_tools'],
  ['⌃⌘E', ['e', 'KeyE', '⌘⌃'], 'edge_to_edge'],
  ['⌘+', ['+', 'Equal', '⌘⇧'], 'zoom_in'],
  ['⌘=', ['=', 'Equal', '⌘'], 'zoom_in'],
  ['⌘-', ['-', 'Minus', '⌘'], 'zoom_out'],
  ['F9', ['F9', 'F9'], 'reader_mode'],
  ['⌘T en cyrillique', ['е', 'KeyT', '⌘'], 'new_tab'],
]) {
  const got = await press(...args);
  check(what, JSON.stringify(got.shortcut) === JSON.stringify(expected) && !got.kept, got);
}
for (const [what, args] of [['T seul', ['t', 'KeyT']], ['⌘C', ['c', 'KeyC', '⌘']], ['⌥E', ['é', 'KeyE', '⌥']], ['Échap', ['Escape', 'Escape']], ['⌘ seul', ['Meta', 'MetaLeft', '⌘']]]) {
  const got = await press(...args);
  check(`${what} reste à la page`, !got.shortcut && got.kept, got);
}
check('⌘⇧L va aux extensions', (await press('L', 'KeyL', '⌘⇧')).other === '__tf_key:l|s');

// Raccourci changé pendant que la page est ouverte.
await page.evaluate("window.__tfKeys = { 'cmd-k': 'find', 'cmd-;': 'print' }");
check('⌘K, choisi par l’utilisateur', (await press('k', 'KeyK', '⌘')).shortcut === 'find');
check('⌘; aussi', (await press(';', 'Comma', '⌘')).shortcut === 'print');
check('⌘T est libre', (await press('t', 'KeyT', '⌘')).kept);

// ⌘S : au site d'abord.
const save = (keep) => page.evaluate(async (keep) => {
  window.__tfKeys = { 'cmd-s': 'save_page' };
  window.sent = [];
  const listen = (e) => { if (keep) e.preventDefault(); e.stopPropagation(); };
  document.body.addEventListener('keydown', listen);
  document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 's', code: 'KeyS', metaKey: true, bubbles: true, cancelable: true }));
  await new Promise((done) => setTimeout(done, 30));
  document.body.removeEventListener('keydown', listen);
  return window.sent.join();
}, keep);
check('⌘S enregistre la page', (await save(false)) === '__tf_shortcut:"save_page"');
check('⌘S gardé par le site', (await save(true)) === '');

// Clic droit : le lien visé est annoncé, même depuis un élément qu'il contient.
const aimed = (html) => page.evaluate((html) => {
  document.body.innerHTML = html;
  window.sent = [];
  document.getElementById('x').dispatchEvent(new MouseEvent('contextmenu', { bubbles: true, composed: true }));
  return window.sent[0];
}, html);
check('clic droit sur un lien', (await aimed('<a href="/suite?a=1">Lire <b id="x"> la\n suite</b></a>')) === '__tf_menu:' + JSON.stringify({ url: 'https://exemple.test/suite?a=1', title: 'Lire la suite' }));
check('clic droit ailleurs', (await aimed('<p id="x">texte</p>')) === '__tf_menu:');
check('lien dans un dessin SVG', (await aimed('<svg><a href="/plan"><text id="x">Plan</text></a></svg>')) === '__tf_menu:' + JSON.stringify({ url: 'https://exemple.test/plan', title: 'Plan' }));

await browser.close();
if (failures) { console.log(`${failures} échec(s)`); process.exit(1); }

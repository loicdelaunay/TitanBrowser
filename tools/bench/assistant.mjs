// Essai du serveur MCP : un assistant pilote le navigateur avec les outils de
// Chrome DevTools MCP, sur de petites pages locales.
//
// Lancé par la partie « assistant » de onglets.mjs, dans TitanFox sous
// Windows. Seul, il essaie tout serveur aux mêmes outils :
//
//   node assistant.mjs http <adresse/mcp> <clé>
//   node assistant.mjs commande <programme> [arguments]
//
// par exemple `cargo run -p titanfox-mcp --features chromium --example
// serveur_chromium`, ou le vrai chrome-devtools-mcp (il sert de référence
// pour ce que l'essai attend).
import { spawn } from 'node:child_process';
import http from 'node:http';
import fs from 'node:fs';
import path from 'node:path';
import os from 'node:os';
import { pathToFileURL } from 'node:url';

const pages = {
  '/formulaire': () => `<title>Formulaire</title><h1>Commande</h1>
<label>Nom <input id="nom"></label><label>Taille <select id="taille"><option>Petite</option><option>Grande</option></select></label>
<label><input type="checkbox" id="cadeau"> Cadeau</label><button onclick="etat.textContent='envoyé '+nom.value+' '+taille.value+' '+cadeau.checked">Commander</button>
<input type="file" id="fichier" aria-label="Pièce jointe" onchange="etat.textContent='fichier '+this.files[0].name">
<a target="_blank" href="/dialogues">Autre page</a>
<p id="etat">rien</p><script>nom.addEventListener('keydown', (e) => { if (e.key === 'Enter') etat.textContent = 'entrée ' + e.isTrusted; })</script>`,
  '/dialogues': () => `<title>Dialogues</title><button onclick="etat.textContent='confirmé '+confirm('Continuer ?')">Confirmer</button>
<button onclick="etat.textContent='réponse '+prompt('Votre nom ?','personne')">Demander</button><p id="etat">rien</p>`,
  '/trafic': () => `<title>Trafic</title><link rel="stylesheet" href="/style.css"><h1>Trafic</h1>
<script>console.log('bonjour', 42); console.error('attention'); fetch('/donnees.json').then((r) => r.json()).then((d) => console.log('reçu ' + d.valeur)); fetch('/absent.json'); setTimeout(() => { throw new Error('raté'); }, 50);</script>`,
  '/longue': () => '<title>Longue</title><style>body{margin:0}div{height:3000px;background:#07c}</style><h1>Haut</h1><div></div><p>Bas</p>',
  '/cadres': (other) => `<title>Cadres</title><h1>Page</h1><iframe title="Paiement" src="${other}/cadre" width="400" height="200"></iframe>`,
  '/cadre': () => '<title>Cadre</title><button onclick="this.textContent=\'payé\'">Payer</button><input aria-label="Carte">',
  '/propre': () => '<title>Propre</title><meta name="description" content="Une page simple."><meta name="viewport" content="width=device-width"><main><h1>Propre</h1><p>Un paragraphe.</p><img src="/image.svg" width="10" height="10"></main>',
};

function serve() {
  const server = http.createServer((req, res) => {
    const { pathname } = new URL(req.url, 'http://localhost');
    const send = (type, body, status = 200) => { res.writeHead(status, { 'Content-Type': `${type}; charset=utf-8` }); res.end(body); };
    if (pathname === '/donnees.json') return send('application/json', '{"valeur":7}');
    if (pathname === '/style.css') return send('text/css', 'h1{color:rgb(1,2,3)}');
    if (pathname === '/image.svg') return send('image/svg+xml', '<svg xmlns="http://www.w3.org/2000/svg"/>');
    const page = pages[pathname];
    if (!page) return send('text/plain', 'introuvable', 404);
    send('text/html', `<!doctype html><html lang="fr">${page(`http://autre.localhost:${server.address().port}`)}</html>`);
  });
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve(server)));
}

/**
 * `call(nom, arguments)` rend le résultat de l'outil : `{ content, isError }`.
 * `check(quoi, réussi, détail)` note chaque vérification. `titanfox` : le
 * navigateur est TitanFox, avec l'agent utilisateur qu'il annonce.
 */
export async function assistant({ call, check, screenshot = () => {}, titanfox = false }) {
  const server = await serve();
  const base = `http://127.0.0.1:${server.address().port}`;
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'titanfox-assistant-')), 'facture.txt');
  fs.writeFileSync(file, 'essai');

  /** Texte de la réponse ; une erreur d'outil est rendue précédée de « ERREUR ». */
  const tool = async (name, args = {}) => {
    const result = await call(name, args);
    const text = (result.content ?? []).filter((part) => part.type === 'text').map((part) => part.text).join('\n');
    return result.isError ? `ERREUR ${text}` : text;
  };
  const step = async (what, run) => {
    try { await run(); } catch (error) { check(what, false, error.message); }
  };
  const includes = (what, text, ...wanted) => {
    const missing = wanted.filter((one) => (one instanceof RegExp ? !one.test(text) : !text.includes(one)));
    check(what, !missing.length, `manque ${missing.join(' et ')} dans : ${text.slice(0, 1200)}`);
  };

  let page;
  /** Appel d'un outil sur la page de l'essai. */
  const on = (name, args = {}) => tool(name, { pageId: page, ...args });
  const go = async (where) => {
    const text = await on('navigate_page', { url: base + where });
    if (!text.includes(`Successfully navigated to ${base + where}.`)) throw new Error(`navigate_page ${where} : ${text}`);
  };
  /** uid de la première ligne de l'instantané qui contient ce texte. */
  const uid = (snapshot, wanted) => {
    const line = snapshot.split('\n').find((line) => line.includes(wanted));
    if (!line) throw new Error(`« ${wanted} » absent de l'instantané : ${snapshot.slice(0, 1200)}`);
    return line.match(/uid=(\S+)/)[1];
  };
  /** Valeur rendue par une fonction exécutée dans la page. */
  const js = async (source, args = {}) => {
    const text = await on('evaluate_script', { function: source, ...args });
    const json = text.match(/```json\n([\s\S]*?)\n```/);
    if (!json) throw new Error(`evaluate_script : ${text}`);
    return json[1] === 'undefined' ? undefined : JSON.parse(json[1]);
  };
  const etat = () => js('() => document.getElementById("etat").textContent');

  await step('pages', async () => {
    const before = await tool('list_pages');
    includes('list_pages liste les pages et dit laquelle est choisie', before, '## Pages', /^\d+: .*\[selected\]/m);
    const opened = await tool('new_page', { url: `${base}/formulaire` });
    const line = opened.split('\n').find((line) => line.includes(`${base}/formulaire`)) ?? '';
    includes('new_page ouvre et choisit la page', line, /^\d+: Formulaire \(.*\) \[selected\]/);
    page = Number(line.match(/^(\d+):/)?.[1]);
    if (!page) throw new Error(`numéro de page introuvable : ${opened}`);
  });

  await step('interaction', async () => {
    const snapshot = await on('take_snapshot');
    includes('take_snapshot décrit la page', snapshot, '## Latest page snapshot', 'RootWebArea "Formulaire"', 'heading "Commande" level="1"', 'textbox "Nom"', 'button "Commander"');
    includes('fill écrit dans un champ', await on('fill', { uid: uid(snapshot, 'textbox "Nom"'), value: 'Ève' }), 'Successfully filled out the element');
    includes('fill_form remplit le reste', await on('fill_form', { elements: [{ uid: uid(snapshot, 'combobox "Taille"'), value: 'Grande' }, { uid: uid(snapshot, 'checkbox "Cadeau"'), value: 'true' }] }), 'Successfully filled out the form');
    const clicked = await on('click', { uid: uid(snapshot, 'button "Commander"'), includeSnapshot: true });
    includes('click agit et rend l\'instantané demandé', clicked, 'Successfully clicked on the element', 'envoyé Ève Grande true');
    await on('click', { uid: uid(snapshot, 'textbox "Nom"') });
    includes('press_key accepte Enter', await on('press_key', { key: 'Enter' }), 'Successfully pressed key: Enter');
    const pressed = await etat();
    check('la touche est une vraie touche (isTrusted)', pressed === 'entrée true', pressed);
    await on('press_key', { key: 'Control+A' });
    await on('type_text', { text: 'Zoé' });
    const typed = await js('() => document.getElementById("nom").value');
    check('Control+A puis type_text remplacent le texte', typed === 'Zoé', typed);
    includes('un uid inconnu est refusé', await on('click', { uid: '999_999' }), 'ERREUR', 'not found');
    includes('upload_file joint un fichier', await on('upload_file', { uid: uid(snapshot, 'Pièce jointe'), filePaths: [file] }), 'File uploaded from');
    const joined = await etat();
    check('la page reçoit le fichier', joined === 'fichier facture.txt', joined);
    const awaited = await js('async () => { await new Promise((r) => setTimeout(r, 200)); return { titre: document.title }; }');
    check('evaluate_script attend une promesse', awaited.titre === 'Formulaire', awaited);
    screenshot('assistant-formulaire');
  });

  await step('dialogues', async () => {
    const answer = async (when) => {
      const snapshot = await on('take_snapshot');
      const opened = await on('click', { uid: uid(snapshot, 'button "Confirmer"') });
      includes(`click annonce le dialogue (${when})`, opened, 'opened a dialog', 'confirm: Continuer ?');
      await new Promise((resolve) => setTimeout(resolve, 1000));
      screenshot(`assistant-dialogue-${when.replaceAll(' ', '-')}`);
      includes(`handle_dialog l'accepte (${when})`, await on('handle_dialog', { action: 'accept' }), 'Successfully accepted the dialog');
      const confirmed = await etat();
      check(`la page reçoit la réponse (${when})`, confirmed === 'confirmé true', confirmed);
      await on('click', { uid: uid(snapshot, 'button "Demander"') });
      await on('handle_dialog', { action: 'accept', promptText: 'Ève' });
      const answered = await etat();
      check(`la page reçoit le texte de prompt (${when})`, answered === 'réponse Ève', answered);
      await on('click', { uid: uid(snapshot, 'button "Confirmer"') });
      await on('handle_dialog', { action: 'dismiss' });
      const refused = await etat();
      check(`handle_dialog refuse (${when})`, refused === 'confirmé false', refused);
    };
    // Sous Windows, deux chemins : une page chargée avant d'être pilotée garde
    // les dialogues de WebView2, fermés par le protocole DevTools ; les pages
    // suivantes les confient à TitanFox (ScriptDialogOpening).
    const first = page;
    const opened = await on('click', { uid: uid(await on('take_snapshot'), 'link "Autre page"') });
    page = Number(opened.match(/## Opened pages\n(\d+): /)?.[1]);
    check('click annonce la page ouverte par un lien', page > 0, opened);
    if (page) {
      await new Promise((resolve) => setTimeout(resolve, 500));
      await step('dialogues d\'une page chargée avant', () => answer('page chargée avant'));
      await tool('close_page', { pageId: page });
    }
    page = first;
    await go('/dialogues');
    await answer('page suivie');
    // En arrière-plan, la page répond aussi.
    const front = (await tool('new_page', { url: `${base}/propre` })).match(/^(\d+): .*\[selected\]/m)?.[1];
    await step('dialogue d\'une page en arrière-plan', () => answer('page en arrière-plan'));
    if (front) await tool('close_page', { pageId: Number(front) });
    await tool('select_page', { pageId: page, bringToFront: true });
    includes('sans dialogue, handle_dialog le dit', await on('handle_dialog', { action: 'accept' }), 'ERREUR', 'No open dialog found');
    const automatic = await js('() => confirm("Encore ?")');
    check('evaluate_script accepte les dialogues de son script', automatic === true, automatic);
  });

  await step('console et réseau', async () => {
    await go('/trafic');
    await on('wait_for', { text: ['Trafic'] });
    await new Promise((resolve) => setTimeout(resolve, 700));
    const requests = await on('list_network_requests');
    includes('list_network_requests', requests, '## Network requests', `GET ${base}/trafic [200]`, `GET ${base}/style.css [200]`, `GET ${base}/donnees.json [200]`, `GET ${base}/absent.json [404]`);
    const reqid = Number(requests.match(/reqid=(\d+) GET \S+donnees\.json/)?.[1]);
    includes('get_network_request rend en-têtes et contenu', await on('get_network_request', { reqid }), 'Status: 200', '### Response Headers', '{"valeur":7}');
    const messages = await on('list_console_messages');
    includes('list_console_messages', messages, '## Console messages', '[log] bonjour 42 (2 args)', '[error] attention', '[log] reçu 7', 'Uncaught Error: raté');
    const msgid = Number(messages.match(/msgid=(\d+) \[log\] bonjour/)?.[1]);
    includes('get_console_message', await on('get_console_message', { msgid }), `ID: ${msgid}`, 'Message: log> bonjour 42', '### Arguments');
  });

  await step('captures', async () => {
    await go('/longue');
    const shot = async (args) => {
      const { content } = await call('take_screenshot', { pageId: page, ...args });
      const image = content.find((part) => part.type === 'image');
      if (!image) throw new Error(`take_screenshot n'a pas rendu d'image : ${content[0]?.text}`);
      const png = Buffer.from(image.data, 'base64');
      return { text: content[0].text, width: png.readUInt32BE(16), height: png.readUInt32BE(20) };
    };
    const ratio = await js('() => devicePixelRatio');
    const [view, full] = [await shot({}), await shot({ fullPage: true })];
    check('take_screenshot de la partie visible', view.text.includes("Took a screenshot of the current page's viewport.") && view.height < 3000 * ratio, view);
    check('take_screenshot de toute la page', full.text.includes('Took a screenshot of the full current page.') && full.height > 3000 * ratio, { full, ratio });
  });

  await step('émulation', async () => {
    await go('/propre');
    const look = () => js(`async () => ({ largeur: innerWidth, tactile: navigator.maxTouchPoints > 0, agent: navigator.userAgent,
      marques: navigator.userAgentData?.brands.map((b) => b.brand).sort().join(), sombre: matchMedia('(prefers-color-scheme: dark)').matches,
      calme: matchMedia('(prefers-reduced-motion: reduce)').matches })`);
    const before = await look();
    await on('emulate', { viewport: '390x844x3,mobile,touch', userAgent: 'Essai/1.0 (Mobile)', colorScheme: before.sombre ? 'light' : 'dark' });
    const mobile = await look();
    check('emulate : écran, tactile et agent de téléphone', mobile.largeur === 390 && mobile.tactile && mobile.agent === 'Essai/1.0 (Mobile)', mobile);
    check('emulate : thème demandé', mobile.sombre !== before.sombre, { before, mobile });
    await on('emulate', {});
    // L'agent utilisateur annoncé par TitanFox et ses réglages reviennent.
    await go('/propre');
    const after = await look();
    // Chrome, lui, perd ses indices client (`userAgentData`) après une émulation.
    if (!titanfox) delete before.marques, delete after.marques;
    check('emulate sans option rend tout comme avant', JSON.stringify(after) === JSON.stringify(before), { before, after });
  });

  await step('cadre d\'un autre site', async () => {
    await go('/cadres');
    await new Promise((resolve) => setTimeout(resolve, 600));
    const snapshot = await on('take_snapshot');
    includes('take_snapshot voit dans le cadre d\'un autre site', snapshot, 'Iframe "Paiement"', 'button "Payer"', 'textbox "Carte"');
    await on('fill', { uid: uid(snapshot, 'textbox "Carte"'), value: '1234' });
    await on('click', { uid: uid(snapshot, 'button "Payer"') });
    includes('fill et click agissent dans le cadre', await on('take_snapshot'), 'button "payé"', 'value="1234"');
  });

  await step('mesures', async () => {
    await go('/propre');
    const trace = await on('performance_start_trace', { reload: true, autoStop: true });
    includes('performance_start_trace', trace, 'The performance trace has been stopped.', /LCP|insight/i);
    const audit = await on('lighthouse_audit', { mode: 'navigation', device: 'desktop' });
    includes('lighthouse_audit', audit, '## Lighthouse audit results', '### Category scores', /Accessibility: \d+ \(accessibility\)/, 'image-alt');
  });

  await step('fermeture', async () => {
    const closed = await tool('close_page', { pageId: page });
    check('close_page ferme la page', closed.includes('## Pages') && !new RegExp(`^${page}: `, 'm').test(closed), closed);
  });
  server.close();
}

// --- Lancé seul -----------------------------------------------------------------

/** Appels par HTTP, comme un client distant. */
export function httpClient(url, key) {
  let calls = 0;
  return async (name, args) => {
    const reply = await fetch(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${key()}` },
      body: JSON.stringify({ jsonrpc: '2.0', id: ++calls, method: 'tools/call', params: { name, arguments: args } }),
    }).then((response) => response.json());
    if (reply.error) throw new Error(`${name} : ${reply.error.message}`);
    return reply.result;
  };
}

/** Appels par l'entrée et la sortie d'un programme. */
async function commandClient(program, args) {
  const child = spawn(program, args, { stdio: ['pipe', 'pipe', 'ignore'] });
  const waiting = new Map();
  let text = '';
  let calls = 0;
  child.stdout.on('data', (data) => {
    text += data;
    const lines = text.split('\n');
    text = lines.pop();
    for (const line of lines) { const reply = JSON.parse(line); waiting.get(reply.id)?.(reply); waiting.delete(reply.id); }
  });
  const request = (method, params) => new Promise((resolve, reject) => {
    const id = ++calls;
    waiting.set(id, (reply) => (reply.error ? reject(new Error(reply.error.message)) : resolve(reply.result)));
    child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', id, method, params })}\n`);
  });
  await request('initialize', { protocolVersion: '2025-06-18', capabilities: {}, clientInfo: { name: 'essai', version: '1' } });
  child.stdin.write(`${JSON.stringify({ jsonrpc: '2.0', method: 'notifications/initialized' })}\n`);
  return (name, args) => request('tools/call', { name, arguments: args });
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const [kind, ...rest] = process.argv.slice(2);
  if (!['http', 'commande'].includes(kind) || !rest.length) {
    console.log('node assistant.mjs http <adresse> <clé> | commande <programme> [arguments]');
    process.exit(2);
  }
  const call = kind === 'http' ? httpClient(rest[0], () => rest[1]) : await commandClient(rest[0], rest.slice(1));
  let failures = 0;
  const check = (what, ok, detail = '') => {
    console.log(`${ok ? 'ok    ' : 'ÉCHEC '} ${what}${ok ? '' : ` : ${typeof detail === 'string' ? detail : JSON.stringify(detail)}`}`);
    if (!ok) failures++;
  };
  await assistant({ call, check });
  console.log(failures ? `${failures} ÉCHEC(S)` : 'Tout va bien.');
  process.exit(failures ? 1 : 0);
}

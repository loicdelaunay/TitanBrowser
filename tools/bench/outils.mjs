// Partie « outils » de onglets.mjs : moteurs de recherche ajoutés, raccourcis
// changés, liste de lecture, lecture à voix haute et enregistrement des pages,
// avec de vraies frappes et de vrais clics droits.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { press } from './telechargements.mjs';

/** Réglages de cette partie ; `base` : le site d'essai (sans https, mais local). */
export const settings = (base) => ({
  custom_search: { engines: [{ id: 1, name: 'Essai', url: `${base}/recherche?q=%s`, keyword: 'w' }] },
  shortcuts: { show_history: ['ctrl-k'] },
});

const keys = (list) => execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Windows.Forms;[System.Windows.Forms.SendKeys]::SendWait('${list}')`], { timeout: 60000 });

export async function outils({ tool, tabs, sleep, base, dir, folder, pid, check, screenshot }) {
  const js = (script) => tool('eval_js', { script });
  const active = async () => (await tabs()).find((tab) => tab.active);
  const until = async (test, seconds = 15) => {
    for (const end = Date.now() + seconds * 1000; Date.now() < end; await sleep(400)) { const found = await test(); if (found) return found; }
    return null;
  };
  const open = async (address) => { await tool('navigate', { url: address }); await sleep(1500); };
  const saved = (extension) => fs.readdirSync(folder).filter((name) => name.endsWith(extension));

  // --- Moteurs de recherche ---
  await open('w baie de somme');
  check('un mot-clé cherche avec le moteur ajouté', (await active()).url === `${base}/recherche?q=baie+de+somme`, await active());

  // --- Raccourcis, la page ayant le clavier ---
  await open(`${base}/article/essai`);
  press(pid, 400, 400);
  await sleep(400);
  keys('^h');
  await sleep(1200);
  check('Ctrl+H, remplacé, ne fait plus rien', (await active()).url.startsWith(base), await active());
  keys('^k');
  check('Ctrl+K, choisi, ouvre l\'historique', await until(async () => (await active()).url === 'titanfox://history'), await active());
  await tool('close_tab', { id: (await active()).id });
  await sleep(600);
  press(pid, 400, 400);
  keys('^t');
  check('Ctrl+T, inchangé', await until(async () => (await tabs()).length === 2));
  await tool('close_tab', { id: (await active()).id });
  await sleep(600);

  // --- Liste de lecture : clic droit, troisième entrée en partant du bas ---
  await open(`${base}/article/essai`);
  press(pid, 400, 400, true);
  await sleep(1200);
  keys('{UP}{UP}{UP}');
  await sleep(500);
  screenshot('outils-menu');
  keys('{ENTER}');
  const listed = async () => {
    try {
      const { DatabaseSync } = await import('node:sqlite');
      const base = new DatabaseSync(path.join(dir, 'titanfox.db'), { readOnly: true });
      const rows = base.prepare('SELECT url, title, read_at FROM reading_list ORDER BY id').all();
      base.close();
      return rows;
    } catch (error) { console.log(error.message); return []; }
  };
  const kept = await until(async () => { const rows = await listed(); return rows.length && rows; });
  check('« Lire plus tard », au clic droit, garde la page', kept?.[0].url === `${base}/article/essai` && kept[0].title === 'Le sentier des crêtes', kept);
  await open('titanfox://reading-list');
  screenshot('outils-liste-de-lecture');

  // --- Enregistrer la page ---
  await open(`${base}/article/essai`);
  press(pid, 400, 400);
  await sleep(300);
  await js("window.garde = (e) => { if (e.key === 's') e.preventDefault(); }; addEventListener('keydown', window.garde); 1");
  keys('^s');
  await sleep(2500);
  check('Ctrl+S gardé par un site qui s\'en sert', !saved('.mhtml').length, saved('.mhtml'));
  await js("removeEventListener('keydown', window.garde); 1");
  keys('^s');
  const name = await until(() => saved('.mhtml').find((file) => fs.statSync(path.join(folder, file)).size > 0));
  const text = name ? fs.readFileSync(path.join(folder, name), 'utf8') : '';
  check('Ctrl+S enregistre la page complète, sous son titre', name === 'Le sentier des crêtes.mhtml' && text.includes('Snapshot-Content-Location') && text.includes('multipart/related'), { name, début: text.slice(0, 300) });
  await sleep(800);
  screenshot('outils-enregistree');
  // Un fichier ouvert dans l'onglet est pris tel quel.
  await open(`${base}/texte.txt`);
  await tool('shortcut', { name: 'save_page' });
  check('un fichier texte est téléchargé tel quel', await until(() => saved('.txt').some((file) => fs.readFileSync(path.join(folder, file), 'utf8') === 'du texte')), fs.readdirSync(folder));

  // --- Lecture à voix haute ---
  await open(`${base}/article/essai`);
  const voices = await until(() => js('speechSynthesis.getVoices().length'), 5);
  console.log(`       ${voices ?? 0} voix sur cette machine`);
  await tool('shortcut', { name: 'read_aloud' });
  const reading = await until(() => js('!!(window.__tfAloud && window.__tfAloud.active())').then((value) => value === true), 6);
  // Sans voix ou sans sortie audio, la machine ne peut rien prouver.
  if (!voices) check('sans voix, la lecture ne reste pas ouverte', !reading);
  else check('la lecture à voix haute commence, sans clic dans la page', reading);
  await sleep(800);
  screenshot('outils-voix');
  // Sans sortie audio, la voix s'arrête d'elle-même, et TitanFox le dit.
  const speaking = reading && (await js('!!(window.__tfAloud && window.__tfAloud.active())')) === true;
  if (reading && !speaking) console.log('       cette machine n\'a pas de sortie audio : surlignage non vérifiable');
  if (speaking) {
    await tool('shortcut', { name: 'reader_mode' });
    await sleep(1200);
    check('la phrase lue est surlignée dans le mode lecture', await js("[...(CSS.highlights.get('titanfox-voix') || [])].map(String).join().length > 3"));
    screenshot('outils-voix-lecture');
    await open(`${base}/accueil`);
    await sleep(1000);
    check('changer de page arrête la voix', (await js('speechSynthesis.speaking || !!window.__tfAloud')) === false);
    screenshot('outils-voix-arretee');
  }
}

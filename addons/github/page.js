// Addon GitHub. Deux présentations des comparaisons cohabitent sur le site :
// l'ancienne (`.file`) et la nouvelle (React) ; les deux sont prises en charge.

const { settings, dom } = titan;
const option = (key) => settings.get(key);

// --- Compilations (page d'une exécution d'Actions) ----------------------------
const RUN = /^\/([^/]+\/[^/]+)\/actions\/runs\/(\d+)/;
const DONE = { success: '✓', failure: '✗', cancelled: '⊘', 'timed out': '✗', skipped: '⊘' };
let run = null;

/** « Status » et « Total duration » du bandeau, lus dans la page ou dans son texte. */
function readStats(doc=document) {
  const stats = {};
  for (const label of doc.querySelectorAll('.actions-workflow-stats .text-small')) {
    const value = label.nextElementSibling;
    if (value) stats[label.textContent.trim().toLowerCase()] = value.textContent.trim();
  }
  return { status: (stats.status || '').toLowerCase(), duration: stats['total duration'] || '' };
}

function compilation(repo, label, status, done, total, duration) {
  const finished = !!DONE[status];
  titan.tools.show(label,{kind:'code',title:repo,subtitle:finished?label:'Compilation en cours',
    body:duration || '',badge:total?done+'/'+total:'',color:finished?(status==='success'?'55d791':'ff7676'):'92bbff',
    progress:finished?1:total?done/total:null,alert:finished && (titan.initial?settings.run_toast:option('run_toast')),
    follow:finished?null:{repo}});
}
if (titan.initial) {
  const repo = titan.initial.follow.repo;
  return titan.tools.observe(doc=>{
    const {status,duration} = readStats(doc);
    if (!status) return false;
    const jobs = [...new Map([...doc.querySelectorAll('a[href*="/job/"]')].map(a=>[a.pathname,a])).values()];
    const done = jobs.filter(a=>a.querySelector('.octicon-check-circle,.octicon-x-circle,.octicon-skip')).length;
    compilation(repo,DONE[status]?(status==='success'?'Compilation réussie':'Compilation arrêtée'):repo,status,done,jobs.length,duration);
    if (DONE[status]) return 'done';
  },30);
}
async function refreshStats() {
  // La page se met à jour seule pour un compte connecté ; sinon elle est relue.
  const here = readStats();
  if (DONE[here.status] || Date.now() - run.readAt < 30000) return here;
  run.readAt = Date.now();
  const answer = await fetch(location.pathname, { headers: { accept: 'text/html' } }).catch(() => null);
  if (!answer || !answer.ok) return here;
  const text = await answer.text();
  const field = (label) => (new RegExp(`>\\s*${label}\\s*</span>\\s*<(?:span|a)[^>]*>\\s*([^<]+?)\\s*<`).exec(text) || [])[1] || '';
  return { status: field('Status').toLowerCase() || here.status, duration: field('Total duration') || here.duration };
}

const plainTitle = () => document.title.replace(/^(?:[✓✗⊘]|⏳)[^·]*· /, '');
function elapsed() {
  const since = document.querySelector('.actions-workflow-stats relative-time')?.getAttribute('datetime');
  const minutes = since ? Math.max(0, Math.floor((Date.now() - Date.parse(since)) / 60000)) : 0;
  return minutes >= 60 ? `${Math.floor(minutes / 60)} h ${String(minutes % 60).padStart(2, '0')}` : `${minutes} min`;
}

async function watchRun() {
  const match = RUN.exec(location.pathname);
  if (!match) { run = null; titan.tools.status(); return; }
  if (!run || run.id !== match[2]) run = { id: match[2], repo: match[1], running: false, readAt: Date.now() };
  const mine = run;
  const { status, duration } = await refreshStats();
  if (run !== mine || !status) return;
  const mark = DONE[status];
  if (option('activity') && !mark) {
    const jobs = [...document.querySelectorAll('a[href*="/job/"]')];
    const known = new Map(jobs.map(a => [a.pathname, a]));
    const done = [...known.values()].filter(a => a.querySelector('.octicon-check-circle,.octicon-x-circle,.octicon-skip')).length;
    const progress = known.size ? done + '/' + known.size + ' · ' : '';
    compilation(mine.repo,mine.repo.split('/')[1].slice(0,12) + ' ' + progress + elapsed(),status,done,known.size,elapsed());
  } else if (option('activity') && mine.running) {
    compilation(mine.repo,status === 'success' ? 'Compilation réussie' : 'Compilation arrêtée',status,0,0,duration);
    setTimeout(() => { if (mine === run && !mine.running) titan.tools.status(); }, 30000);
  } else if (!option('activity')) titan.tools.status();
  const title = plainTitle();
  if (option('run_title')) document.title = `${mark ? `${mark} ${duration}`.trim() : `⏳ ${elapsed()}`} · ${title}`;
  if (!mark) mine.running = true;
  else if (mine.running) {
    // Seulement si la fin a eu lieu pendant qu'on regardait.
    mine.running = false;
    if (option('run_toast')) titan.browser.toast(`${mark} ${title.split(' · ')[0]} : ${status === 'success' ? 'réussie' : status === 'cancelled' ? 'annulée' : 'en échec'}${duration ? ` en ${duration}` : ''}`);
  }
}

// --- Comparaisons : fichiers repliés -------------------------------------------------
let patterns = [];
function readPatterns() {
  patterns = option('fold_files').split(',').map((text) => text.trim()).filter(Boolean)
    .map((text) => new RegExp(`(^|/)${text.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replaceAll('*', '.*')}$`, 'i'));
}
// Avant `dom.each`, qui traite aussitôt les fichiers déjà là.
readPatterns();

/** Un fichier, dans l'une ou l'autre présentation. */
function describe(header) {
  const file = header.closest('.file[data-tagsearch-path]');
  const text = header.textContent;
  // « 23 changes » (ancienne), « 13 additions & 2 deletions » (nouvelle).
  const numbers = [...text.matchAll(/([\d,]+) (?:changes|additions?|deletions?)/g)].map((m) => Number(m[1].replaceAll(',', '')));
  const old = /([\d,]+) changes/.exec(text);
  return {
    path: file ? file.dataset.tagsearchPath : (header.querySelector('h3 code, h3 a')?.textContent || '').replace(/[\u200e\u200f]/g, '').trim(),
    lines: old ? Number(old[1].replaceAll(',', '')) : numbers.reduce((a, b) => a + b, 0),
    button: header.querySelector('.js-details-target[aria-label="Toggle diff contents"], button[data-telemetry-action^="shared.file_header."]'),
    anchor: file ? file.id : (header.querySelector('h3 a')?.getAttribute('href') || '').slice(1),
    folded: () => (file ? !file.classList.contains('open') && !file.classList.contains('Details--on') : !!header.querySelector('[data-telemetry-action="shared.file_header.expand"]')),
  };
}
const HEADERS = '.file[data-tagsearch-path] > .file-header, [class*="diff-file-header"]';

dom.each(HEADERS, (header) => {
  const file = describe(header);
  if (!file.button || !file.path || file.folded()) return;
  const named = patterns.some((pattern) => pattern.test(file.path));
  const long = option('fold_lines') > 0 && file.lines > option('fold_lines');
  // Le fichier visé par l'adresse reste ouvert.
  if ((named || long) && !(file.anchor && location.hash.startsWith(`#${file.anchor}`))) file.button.click();
});

titan.commands.on('fold', () => {
  const files = [...document.querySelectorAll(HEADERS)].map(describe).filter((file) => file.button);
  if (!files.length) return titan.browser.toast('Pas de fichiers comparés sur cette page.');
  const fold = files.some((file) => !file.folded());
  for (const file of files) if (file.folded() !== fold) file.button.click();
});

// --- Dates et largeur -------------------------------------------------------------------
dom.each('relative-time', (time) => { if (option('exact_dates')) exactDate(time, true); });
function exactDate(time, exact) {
  const wanted = { format: 'datetime', lang: 'fr', year: 'numeric', month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' };
  for (const [name, value] of Object.entries(wanted)) {
    if (exact) time.setAttribute(name, value); else time.removeAttribute(name);
  }
}

function applySettings() {
  document.documentElement.toggleAttribute('data-tfg-amoled', option('amoled'));
  document.documentElement.toggleAttribute('data-tfg-wide', option('wide'));
  readPatterns();
}
settings.onChange((_, changed) => {
  applySettings();
  if (changed.includes('exact_dates')) document.querySelectorAll('relative-time').forEach((time) => exactDate(time, option('exact_dates')));
  if (changed.includes('run_title') && !option('run_title')) document.title = plainTitle();
});

applySettings();
titan.onNavigate(watchRun);
watchRun();
setInterval(watchRun, 5000);

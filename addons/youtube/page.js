// Addon YouTube. Les publicités sont déjà retirées par le bloqueur de
// TitanFox ; ici : Shorts, SponsorBlock, qualité, vitesse et pages allégées.

const { settings, dom } = titan;
titan.tools.playback(()=>navigator.mediaSession?.metadata?.title || document.title,'ff6974');
const el = dom.create;
const option = (key) => settings.get(key);
const player = () => document.getElementById('movie_player');
const video = () => document.querySelector('#movie_player video, video.html5-main-video');
const videoId = () => (location.pathname === '/watch' ? new URLSearchParams(location.search).get('v') : null);

// --- Shorts ----------------------------------------------------------------
function leaveShorts() {
  const short = /^\/shorts\/([\w-]{6,})/.exec(location.pathname);
  if (short && option('shorts_as_video')) location.replace(`/watch?v=${short[1]}`);
}
leaveShorts();

// --- SponsorBlock -----------------------------------------------------------
const NAMES = { sponsor: 'Sponsor', selfpromo: 'Autopromotion', interaction: 'Rappel', intro: 'Intro', outro: 'Écran de fin', music_offtopic: 'Passage sans musique' };
let segments = [];
let segmentsFor = null;

async function hashPrefix(text) {
  const bytes = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text)));
  return [...bytes.slice(0, 2)].map((byte) => byte.toString(16).padStart(2, '0')).join('');
}

async function loadSegments(id) {
  segments = [];
  segmentsFor = id;
  drawSegments();
  const categories = Object.keys(NAMES).filter((name) => option(`skip_${name}`));
  if (!id || !option('skip') || !categories.length) return;
  try {
    const query = new URLSearchParams({ categories: JSON.stringify(categories), actionTypes: '["skip"]' });
    const answer = await titan.fetch(`https://sponsor.ajay.app/api/skipSegments/${await hashPrefix(id)}?${query}`);
    // 404 : rien de connu pour cette vidéo.
    if (!answer.ok || segmentsFor !== id) return;
    const found = (await answer.json()).find((item) => item.videoID === id);
    segments = (found?.segments || []).map((item) => ({ from: item.segment[0], to: item.segment[1], name: NAMES[item.category] || item.category, category: item.category, duration: item.videoDuration }));
    drawSegments();
  } catch (error) { titan.log('SponsorBlock :', error.message); }
}

/** Séquences valables : la vidéo a pu être remontée depuis. */
function usable(duration) {
  return segments.filter((one) => !one.duration || !duration || Math.abs(one.duration - duration) < 2);
}

function skipSegment(target) {
  if (target !== video() || !segments.length || segmentsFor !== videoId()) return;
  if (player()?.classList.contains('ad-showing')) return;
  const now = target.currentTime;
  const one = usable(target.duration).find((item) => !item.kept && now >= item.from && now < item.to - 0.4);
  if (!one) return;
  // Passée une seule fois : revenir en arrière permet de la regarder.
  one.kept = true;
  target.currentTime = Math.min(one.to, (target.duration || one.to) - 0.1);
  notify(`${one.name} passé (${Math.round(one.to - now)} s)`, () => { target.currentTime = now; });
}
document.addEventListener('timeupdate', (event) => skipSegment(event.target), true);

let notice = null;
let noticeTimer = 0;
function notify(text, undo) {
  notice?.remove();
  clearTimeout(noticeTimer);
  const host = player() || document.body;
  if (!host) return;
  notice = el('div', { class: 'tfy-notice' }, el('span', { text }), el('button', { type: 'button', text: 'Revoir', onclick: (event) => { event.stopPropagation(); undo(); notice.remove(); } }));
  host.append(notice);
  noticeTimer = setTimeout(() => notice.remove(), 5000);
}

/** Les séquences, en couleur sur la barre de lecture. */
function drawSegments() {
  document.querySelector('.tfy-segments')?.remove();
  const bar = document.querySelector('#movie_player .ytp-progress-bar');
  const duration = video()?.duration;
  const list = usable(duration);
  if (!bar || !duration || !list.length) return;
  bar.append(el('div', { class: 'tfy-segments' }, list.map((one) => el('i', { class: `tfy-${one.category}`, style: { left: `${(one.from / duration) * 100}%`, width: `${((one.to - one.from) / duration) * 100}%` } }))));
}

// --- Qualité et vitesse ---------------------------------------------------------
const LEVELS = ['hd2160', 'hd1440', 'hd1080', 'hd720', 'large', 'medium', 'small', 'tiny'];
function applyPlayer() {
  const api = player();
  if (!api || typeof api.setPlaybackQualityRange !== 'function') return;
  const wanted = option('quality');
  if (wanted !== 'auto') {
    // La plus proche, sans dépasser celle demandée.
    const available = api.getAvailableQualityLevels?.() || [];
    const level = LEVELS.slice(LEVELS.indexOf(wanted)).find((one) => available.includes(one));
    if (level) api.setPlaybackQualityRange(level, level);
  }
  if (option('speed') !== 1) api.setPlaybackRate(option('speed'));
}

let prepared = null;
document.addEventListener('playing', (event) => {
  const id = videoId();
  if (event.target !== video() || !id || player()?.classList.contains('ad-showing')) return;
  drawSegments();
  // Une fois par vidéo : un choix fait à la main ensuite est gardé.
  if (prepared === id) return;
  prepared = id;
  applyPlayer();
}, true);

// Dernière activité, d'après YouTube : c'est elle qui déclenche « Voulez-vous continuer ? ».
setInterval(() => { if (option('still_here') && '_lact' in window) window._lact = Date.now(); }, 60000);

// --- Pages -----------------------------------------------------------------------
function arrive() {
  leaveShorts();
  const id = videoId();
  if (id !== segmentsFor) loadSegments(id);
}
titan.onNavigate(arrive);
document.addEventListener('yt-navigate-finish', arrive);

const FLAGS = ['hide_shorts', 'hide_end_cards', 'hide_home', 'hide_related', 'hide_comments', 'focus'];
function applySettings() {
  // Page quittée aussitôt (Short rouvert comme une vidéo) : plus de document.
  if (!document.documentElement) return;
  for (const key of FLAGS) document.documentElement.toggleAttribute(`data-tfy-${key.replaceAll('_', '-')}`, option(key));
}
titan.commands.on('focus', () => {
  settings.set('focus', !option('focus'));
  titan.browser.toast(option('focus') ? 'Mode concentration activé' : 'Mode concentration coupé');
});
settings.onChange((_, changed) => {
  applySettings();
  if (changed.some((key) => key.startsWith('skip'))) loadSegments(videoId());
  if (changed.includes('quality') || changed.includes('speed')) applyPlayer();
});

dom.ready().then(() => { applySettings(); arrive(); });

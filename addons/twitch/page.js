// Addon Twitch. Les noms `data-a-target` de Twitch changent rarement, ses
// classes souvent : les premiers sont préférés partout.

const { settings, dom } = titan;
const el = dom.create;
const option = (key) => settings.get(key);

// Pages du site qui ne sont pas des chaînes.
const NOT_CHANNELS = new Set(['', 'directory', 'videos', 'settings', 'subscriptions', 'inventory', 'drops', 'wallet', 'search', 'downloads', 'jobs', 'p', 'turbo', 'store', 'friends', 'moderator', 'u', 'popout']);
function channel() {
  const parts = location.pathname.split('/').filter(Boolean);
  const name = (['moderator', 'popout'].includes(parts[0]) ? parts[1] : parts[0]) || '';
  return NOT_CHANNELS.has(name.toLowerCase()) ? null : name.toLowerCase();
}

// --- Qualité ------------------------------------------------------------------
// Le lecteur lit son choix dans le stockage du site, au moment où il démarre.
function applyQuality() {
  if (option('quality') === 'site') return;
  try { localStorage.setItem('video-quality', JSON.stringify({ default: option('quality') })); } catch (_) {}
}
applyQuality();

if (option('stay_active')) {
  Object.defineProperty(document, 'hidden', { get: () => false, configurable: true });
  Object.defineProperty(document, 'visibilityState', { get: () => 'visible', configurable: true });
  document.addEventListener('visibilitychange', (event) => event.stopImmediatePropagation(), true);
}

// --- Identifiant de la chaîne, lu dans les réponses que le site reçoit déjà -----
const ids = new Map();
let wanted = null; // Chaîne dont les emotes attendent l'identifiant.
function collectIds(value, depth = 0) {
  if (!value || typeof value !== 'object' || depth > 9) return;
  if (typeof value.login === 'string' && /^\d+$/.test(value.id || '')) ids.set(value.login.toLowerCase(), value.id);
  for (const key in value) if (typeof value[key] === 'object') collectIds(value[key], depth + 1);
}
titan.net.json('https://gql.twitch.tv/gql*', (data) => {
  if (!option('emotes')) return;
  collectIds(data);
  if (wanted && ids.has(wanted)) loadEmotes(wanted);
});

// --- Emotes ----------------------------------------------------------------------
/** Emotes utilisables : nom → { url, large, over, from }. */
let emotes = new Map();
let shared = null;
let loaded = null;

const read = (url) => titan.fetch(url).then((r) => (r.ok ? r.json() : null)).catch(() => null);
const from7tv = (set) => (set?.emotes || []).map((e) => [e.name, { url: `https://cdn.7tv.app/emote/${e.id}/1x.webp`, large: `https://cdn.7tv.app/emote/${e.id}/2x.webp`, over: (e.flags & 1) === 1, from: '7TV' }]);
const fromBttv = (list) => (list || []).map((e) => [e.code, { url: `https://cdn.betterttv.net/emote/${e.id}/1x`, large: `https://cdn.betterttv.net/emote/${e.id}/2x`, over: false, from: 'BetterTTV' }]);
const fromFfz = (data) => Object.values(data?.sets || {}).flatMap((set) => set.emoticons || []).map((e) => [e.name, { url: e.urls['1'], large: e.urls['2'] || e.urls['1'], over: false, from: 'FrankerFaceZ' }]);

async function sharedEmotes() {
  shared ||= Promise.all([read('https://7tv.io/v3/emote-sets/global'), read('https://api.betterttv.net/3/cached/emotes/global')])
    .then(([seven, bttv]) => [...fromBttv(bttv), ...from7tv(seven)]);
  return shared;
}

async function loadEmotes(name) {
  if (loaded === name) return;
  const id = ids.get(name);
  wanted = id ? null : name;
  if (!id) return;
  loaded = name;
  const [common, seven, bttv, ffz] = await Promise.all([
    sharedEmotes(),
    read(`https://7tv.io/v3/users/twitch/${id}`),
    read(`https://api.betterttv.net/3/cached/users/twitch/${id}`),
    read(`https://api.frankerfacez.com/v1/room/id/${id}`),
  ]);
  if (channel() !== name) { loaded = null; return; }
  // Même nom dans deux services : 7TV l'emporte, puis BetterTTV.
  emotes = new Map([...common, ...fromFfz(ffz), ...fromBttv(bttv?.channelEmotes), ...fromBttv(bttv?.sharedEmotes), ...from7tv(seven?.emote_set)]);
  titan.log(`${emotes.size} emotes pour ${name}`);
  document.querySelectorAll('.chat-line__message').forEach(drawEmotes);
}

function drawEmotes(line) {
  if (!option('emotes') || !emotes.size) return;
  for (const fragment of line.querySelectorAll('[data-a-target="chat-message-text"]')) {
    const words = fragment.textContent.split(/(\s+)/);
    if (fragment.querySelector('img') || !words.some((word) => emotes.has(word))) continue;
    fragment.replaceChildren(...words.map((word) => {
      const emote = emotes.get(word);
      if (!emote) return word;
      return el('img', { class: `tft-emote${emote.over ? ' tft-over' : ''}`, src: emote.url, srcset: `${emote.url} 1x, ${emote.large} 2x`, alt: word, title: `${word} (${emote.from})`, loading: 'lazy' });
    }));
  }
}

// --- Chat --------------------------------------------------------------------------
const wordList = (key) => option(key).toLowerCase().split(',').map((word) => word.trim()).filter(Boolean);
let marked = [];
let hidden = [];
const contains = (text, words) => words.some((word) => {
  // Mot entier, accents compris : « art » ne masque pas « départ ».
  const at = new RegExp(`(^|[^\\p{L}\\p{N}_])${word.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}($|[^\\p{L}\\p{N}_])`, 'u');
  return at.test(text);
});

function filterLine(line) {
  const body = line.querySelector('[data-a-target="chat-line-message-body"]');
  // Les emotes comptent par leur nom.
  const text = [...(body || line).querySelectorAll('[data-a-target="chat-message-text"], img')].map((part) => (part.localName === 'img' ? part.alt : part.textContent)).join(' ').toLowerCase();
  const author = (line.dataset.aUser || '').toLowerCase();
  line.classList.toggle('tft-hidden', hidden.length > 0 && (hidden.includes(author) || contains(text, hidden)));
  line.classList.toggle('tft-marked', marked.length > 0 && contains(`${text}`, marked));
}

function handleLine(line, fresh) {
  if (fresh && !line.querySelector('.tft-time')) {
    const now = new Date();
    line.querySelector('.chat-line__username-container')?.before(el('span', { class: 'tft-time', text: `${now.getHours()}:${String(now.getMinutes()).padStart(2, '0')}` }));
  }
  filterLine(line);
  drawEmotes(line);
}

dom.each('.chat-scrollable-area__message-container', (list) => {
  list.querySelectorAll('.chat-line__message').forEach((line) => handleLine(line, false));
  // Un observateur propre au chat : il défile vite, toute la page n'a pas à être relue.
  new MutationObserver((changes) => {
    for (const change of changes) for (const node of change.addedNodes) {
      if (node.nodeType !== 1) continue;
      if (node.matches('.chat-line__message')) handleLine(node, true);
      else node.querySelectorAll('.chat-line__message').forEach((line) => handleLine(line, true));
    }
  }).observe(list, { childList: true });
});

titan.commands.on('chat', () => {
  document.querySelector('[data-a-target="right-column__toggle-collapse-btn"]')?.click();
});

// --- Points de chaîne, publicités, accueil ---------------------------------------------
function claimPoints() {
  if (!option('claim_points')) return;
  document.querySelector('.community-points-summary .claimable-bonus__icon')?.closest('button')?.click();
}

let muted = null;
function watchAds() {
  const video = document.querySelector('[data-a-target="video-player"] video, .video-player video');
  const ad = !!document.querySelector('[data-a-target="video-ad-label"], [data-a-target="video-ad-countdown"]');
  if (ad && option('mute_ads') && video && !muted && !video.muted) {
    muted = video;
    video.muted = true;
    document.documentElement.setAttribute('data-tft-ad', '');
  } else if (!ad && muted) {
    // Seulement ce que l'addon a coupé lui-même.
    muted.muted = false;
    muted = null;
    document.documentElement.removeAttribute('data-tft-ad');
  }
}

let touched = 0;
for (const name of ['pointerdown', 'keydown']) document.addEventListener(name, () => { touched = Date.now(); }, true);
document.addEventListener('playing', (event) => {
  if (location.pathname === '/' && option('quiet_home') && Date.now() - touched > 1500 && event.target.localName === 'video') event.target.pause();
}, true);

// --- Changement de chaîne -------------------------------------------------------------------
let current = null;
function arrive() {
  const name = channel();
  if (name === current) return;
  current = name;
  if (!name) return;
  if (option('emotes')) loadEmotes(name);
  if (option('theatre')) {
    dom.wait('[data-a-target="player-theatre-mode-button"], button[aria-label*="alt+t" i]', 20)
      .then((button) => { if (channel() === name && !document.querySelector('.persistent-player--theatre')) button.click(); })
      .catch(() => {});
  }
}
titan.onNavigate(arrive);

function applySettings() {
  const root = document.documentElement;
  root.style.setProperty('--tft-size', `${option('chat_size')}px`);
  for (const key of ['stripes', 'times']) root.toggleAttribute(`data-tft-${key}`, option(key));
  for (const key of ['badges', 'highlights']) root.toggleAttribute(`data-tft-no-${key}`, !option(key));
  marked = wordList('mark_words');
  hidden = wordList('hide_words');
}
settings.onChange((_, changed) => {
  applySettings();
  if (changed.includes('quality')) applyQuality();
  if (changed.includes('emotes') && option('emotes') && channel()) { loaded = null; loadEmotes(channel()); }
  if (changed.some((key) => key.endsWith('_words'))) document.querySelectorAll('.chat-line__message').forEach(filterLine);
});

dom.ready().then(() => {
  applySettings();
  arrive();
  setInterval(watchAds, 500);
  setInterval(claimPoints, 5000);
});

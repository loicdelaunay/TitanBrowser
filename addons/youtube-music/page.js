// Addon YouTube Music : publicités, grand lecteur, paroles, couleurs.
// Dépend le moins possible du site : le morceau vient de `mediaSession`, le
// temps de l'élément <video>, et l'interface est dessinée ici.

const { settings, dom } = titan;
const el = dom.create;
// Au tout début du document, <html> n'existe pas encore : donné par `dom.ready`.
let root = null;
const option = (key) => settings.get(key);

// --- Publicités --------------------------------------------------------------
// Annoncées dans la réponse du lecteur : retirées avant que le site la lise.
const AD_KEYS = ['adPlacements', 'adSlots', 'playerAds', 'adBreakHeartbeatParams'];
titan.net.json('https://music.youtube.com/youtubei/v1/player*', (response) => {
  if (!option('block_ads') || !response) return;
  for (const part of [response, response.playerResponse]) if (part) for (const key of AD_KEYS) delete part[key];
});
dom.each('ytmusic-you-there-renderer', (prompt) => {
  if (option('still_here')) setTimeout(() => prompt.querySelector('button, tp-yt-paper-button, yt-button-renderer')?.click(), 300);
});

// --- Morceau en cours --------------------------------------------------------
const video = () => document.querySelector('video');
titan.tools.playback(()=>[navigator.mediaSession?.metadata?.title,navigator.mediaSession?.metadata?.artist].filter(Boolean).join(' · '),'ff7891','music');
let track = null;

function readTrack() {
  const data = navigator.mediaSession && navigator.mediaSession.metadata;
  if (!data || !data.title) return null;
  const art = [...(data.artwork || [])].pop();
  // Les pochettes de Google existent en grand : seule la fin de l'adresse change.
  const cover = art ? art.src.replace(/=w\d+-h\d+/, '=w1200-h1200') : '';
  return { title: data.title, artist: data.artist || '', album: data.album || '', cover, small: art ? art.src : '', key: [data.title, data.artist, data.album].join('\n') };
}

function checkTrack() {
  const next = readTrack();
  if ((next && next.key) === (track && track.key)) return;
  track = next;
  showTrack();
}

// --- Couleurs de la pochette -------------------------------------------------
/** Couleur vive dominante d'une image, `[teinte, saturation]`, ou `null` si elle est grise ou illisible. */
function dominantHue(source) {
  return new Promise((resolve) => {
    const image = new Image();
    image.crossOrigin = 'anonymous';
    image.onerror = () => resolve(null);
    image.onload = () => {
      try {
        const canvas = document.createElement('canvas');
        canvas.width = canvas.height = 32;
        const pen = canvas.getContext('2d', { willReadFrequently: true });
        pen.drawImage(image, 0, 0, 32, 32);
        const pixels = pen.getImageData(0, 0, 32, 32).data;
        const bins = Array.from({ length: 24 }, () => ({ weight: 0, x: 0, y: 0, s: 0 }));
        for (let i = 0; i < pixels.length; i += 4) {
          const [r, g, b] = [pixels[i] / 255, pixels[i + 1] / 255, pixels[i + 2] / 255];
          const max = Math.max(r, g, b), min = Math.min(r, g, b), d = max - min;
          if (d < 0.08) continue;
          const h = (max === r ? ((g - b) / d + 6) % 6 : max === g ? (b - r) / d + 2 : (r - g) / d + 4) / 6;
          const weight = d * (0.3 + max);
          const bin = bins[Math.min(23, Math.floor(h * 24))];
          bin.weight += weight; bin.x += Math.cos(h * 2 * Math.PI) * weight; bin.y += Math.sin(h * 2 * Math.PI) * weight; bin.s += (d / max) * weight;
        }
        const best = bins.reduce((a, b) => (b.weight > a.weight ? b : a));
        if (best.weight < 4) return resolve(null);
        resolve([Math.round((Math.atan2(best.y, best.x) / (2 * Math.PI) * 360 + 360) % 360), Math.min(1, best.s / best.weight)]);
      } catch (_) { resolve(null); }
    };
    image.src = source;
  });
}

function hslToHex(h, s, l) {
  const channel = (n) => {
    const k = (n + h / 30) % 12;
    const value = l - s * Math.min(l, 1 - l) * Math.max(-1, Math.min(k - 3, 9 - k, 1));
    return Math.round(value * 255).toString(16).padStart(2, '0');
  };
  return `#${channel(0)}${channel(8)}${channel(4)}`;
}

let windowColor = '';
function colorWindow() { titan.browser.setColor(option('window_color') ? windowColor : ''); }

async function applyCover(current) {
  root.style.setProperty('--tf-cover', current && current.small ? `url("${current.small.replace(/["\\\n]/g, encodeURIComponent)}")` : 'none');
  const hue = current && current.small ? await dominantHue(current.small) : null;
  if (current !== track) return;
  const [h, s] = hue || [220, 0.12];
  root.style.setProperty('--tf-hue', h);
  root.style.setProperty('--tf-sat', `${Math.round(s * 100)}%`);
  windowColor = current ? hslToHex(h, Math.min(0.5, s), 0.16) : '';
  colorWindow();
}

// --- Paroles ------------------------------------------------------------------
/** `[mm:ss.xx]texte`, avec parfois l'heure de chaque mot `<mm:ss.xx>`. */
function parseLrc(text) {
  const lines = [];
  const seconds = (m, s) => Number(m) * 60 + Number(s);
  for (const raw of text.split(/\r?\n/)) {
    const times = [];
    let rest = raw.trim();
    for (let match; (match = /^\[(\d+):(\d+(?:\.\d+)?)\]\s*/.exec(rest));) { times.push(seconds(match[1], match[2])); rest = rest.slice(match[0].length); }
    if (!times.length) continue;
    const parts = rest.split(/<(\d+):(\d+(?:\.\d+)?)>/);
    let words = null;
    if (parts.length > 1) {
      words = [];
      for (let i = 1; i < parts.length; i += 3) if (parts[i + 2].trim()) words.push({ time: seconds(parts[i], parts[i + 1]), text: parts[i + 2].trim() });
    }
    const plain = words ? words.map((word) => word.text).join(' ') : rest;
    for (const time of times) lines.push({ time, text: plain, words: times.length === 1 ? words : null });
  }
  return lines.sort((a, b) => a.time - b.time);
}

const simplify = (title) => title
  .replace(/\s*[([](?:feat|ft|with|avec|official|officiel|audio|video|vidéo|lyric|remaster|live)[^)\]]*[)\]]/gi, '')
  .replace(/\s+-\s+(?:remaster|live|radio edit|single version).*$/i, '').trim();

async function findLyrics(song, duration) {
  const key = 'l:' + song.key;
  const known = await titan.storage.get(key).catch(() => null);
  // Sans résultat, une nouvelle recherche est faite après une semaine.
  if (known && (known.synced || known.plain || Date.now() - known.at < 7 * 864e5)) return known;
  const query = (parameters) => '?' + new URLSearchParams(parameters);
  const artist = song.artist.split(/\s*(?:,|&| et | and | x )\s*/i)[0];
  let best = null;
  const exact = await titan.fetch('https://lrclib.net/api/get' + query({ track_name: song.title, artist_name: song.artist, album_name: song.album, duration: Math.round(duration || 0) }));
  if (exact.ok) best = await exact.json();
  if (!best || !best.syncedLyrics) {
    const search = await titan.fetch('https://lrclib.net/api/search' + query({ track_name: simplify(song.title), artist_name: artist }));
    const found = search.ok ? await search.json() : [];
    const gap = (item) => (duration ? Math.abs(item.duration - duration) : 0);
    // Même durée à trois secondes près : sinon c'est une autre version, décalée.
    const close = found.filter((item) => item.syncedLyrics && gap(item) <= 3).sort((a, b) => gap(a) - gap(b))[0];
    best = close || best || found.find((item) => item.plainLyrics) || null;
  }
  const result = { synced: (best && best.syncedLyrics) || '', plain: (best && best.plainLyrics) || '', instrumental: !!(best && best.instrumental), at: Date.now() };
  titan.storage.set(key, result).catch(() => forgetOldLyrics());
  return result;
}

/** Stockage plein : on repart de zéro (tout se retélécharge à la demande). */
async function forgetOldLyrics() {
  const kept = await titan.storage.get('keys').catch(() => null) || [];
  for (const key of kept) await titan.storage.remove(key).catch(() => {});
  await titan.storage.set('keys', []).catch(() => {});
}
async function rememberKey(key) {
  const keys = await titan.storage.get('keys').catch(() => null) || [];
  if (keys.includes(key)) return;
  keys.push(key);
  while (keys.length > 400) await titan.storage.remove(keys.shift()).catch(() => {});
  await titan.storage.set('keys', keys).catch(() => {});
}

// --- Grand lecteur ---------------------------------------------------------------
const path = (d) => el('svg', { viewBox: '0 -960 960 960', width: 22, height: 22, fill: 'currentColor', 'aria-hidden': 'true' }, el('path', { d }));
const ICON = {
  close: 'M480-345 240-585l56-56 184 184 184-184 56 56-240 240Z',
  queue: 'M640-160q-50 0-85-35t-35-85q0-50 35-85t85-35q11 0 21 1.500t19 6.500v-328h200v80H760v360q0 50-35 85t-85 35ZM120-320v-80h320v80H120Zm0-160v-80h480v80H120Zm0-160v-80h480v80H120Z',
  tune: 'M440-120v-240h80v80h320v80H520v80h-80Zm-320-80v-80h240v80H120Zm160-160v-80H120v-80h160v-80h80v240h-80Zm160-80v-80h400v80H440Zm160-160v-240h80v80h160v80H680v80h-80Zm-480-80v-80h400v80H120Z',
  lyrics: 'M120-240v-80h400v80H120Zm0-160v-80h560v80H120Zm0-160v-80h720v80H120Z',
};
const button = (label, icon, onclick) => el('button', { type: 'button', title: label, 'aria-label': label, onclick }, path(icon));

let view = null;      // Éléments du grand lecteur.
let opened = false;   // Affiché ?
let asked = null;     // Ouvert (true) ou fermé (false) par l'utilisateur ; `null` : automatique.
let lines = [];
let current = -1;
let browsing = 0;     // L'utilisateur fait défiler les paroles jusqu'à cet instant.
let scrolled = 0;

function build() {
  view = {
    cover: el('img', { class: 'tf-cover', alt: '', referrerpolicy: 'no-referrer' }),
    title: el('div', { class: 'tf-title' }),
    artist: el('div', { class: 'tf-artist' }),
    list: el('div', { class: 'tf-list' }),
    note: el('div', { class: 'tf-note' }),
  };
  view.lyrics = el('div', { class: 'tf-lyrics', onwheel: onWheel }, view.list, view.note);
  view.layer = el('section', { id: 'tf-player', 'aria-label': 'Grand lecteur', hidden: true },
    el('div', { class: 'tf-back' }, el('i'), el('i')),
    el('div', { class: 'tf-tools' },
      button('Réduire', ICON.close, minimize), el('span'),
      button('File d\'attente du site', ICON.queue, () => { asked = false; if (!onPlayerPage()) togglePage(); update(); }),
      button('Réglages', ICON.tune, () => titan.ui.openSettings())),
    el('div', { class: 'tf-main' }, el('div', { class: 'tf-now' }, view.cover, el('div', {}, view.title, view.artist)), view.lyrics));
  document.body.append(view.layer);
  view.backdrop = el('div', { id: 'tf-backdrop' });
  document.body.prepend(view.backdrop);
}

const onPlayerPage = () => location.pathname === '/watch';
const togglePage = () => document.querySelector('ytmusic-player-bar .toggle-player-page-button')?.click();

/** Retour à la navigation : le lecteur du site se réduit aussi. */
function minimize() { asked = false; update(); if (onPlayerPage()) togglePage(); }

function toggle() { asked = !opened; update(); }

function update() {
  if (!view) return;
  const player = video();
  const clip = option('keep_clips') && player && player.videoWidth > 0;
  const wanted = !!track && (asked === null ? option('auto_player') && onPlayerPage() && !clip : asked);
  const bar = document.querySelector('ytmusic-player-bar');
  const height = bar ? Math.max(0, innerHeight - bar.getBoundingClientRect().top) : 0;
  root.style.setProperty('--tf-bar', `${height > 0 && height < innerHeight / 2 ? Math.round(height) : 0}px`);
  // Assez grand pour couvrir la fenêtre, même tourné et avec ses bords flous.
  root.style.setProperty('--tf-scale', (Math.hypot(innerWidth, innerHeight) * 1.4 / 160).toFixed(1));
  if (wanted === opened) return;
  opened = wanted;
  view.layer.hidden = !opened;
  root.toggleAttribute('data-tf-open', opened);
  current = -1;
  if (opened) { loadLyrics(); loop(); }
}

function showTrack() {
  if (!view) return;
  applyCover(track);
  view.cover.src = track ? track.cover : '';
  view.title.textContent = track ? track.title : '';
  view.artist.textContent = track ? [track.artist, track.album].filter(Boolean).join(' • ') : '';
  setLyrics([], '');
  loadedKey = null;
  update();
  if (opened) loadLyrics();
}

let loadedKey = null;
async function loadLyrics() {
  const song = track;
  if (!song || loadedKey === song.key) return;
  loadedKey = song.key;
  if (!option('online_lyrics')) return setLyrics([], 'Paroles désactivées dans les réglages de l\'addon.');
  setLyrics([], 'Recherche des paroles…');
  try {
    // La durée arrive un peu après le titre.
    for (let i = 0; i < 20 && !(video() && video().duration > 0); i++) await new Promise((done) => setTimeout(done, 150));
    if (song !== track) return;
    const found = await findLyrics(song, video() ? video().duration : 0);
    if (song !== track) return;
    rememberKey('l:' + song.key);
    if (found.synced) setLyrics(parseLrc(found.synced), '');
    else if (found.plain) setLyrics(found.plain.split('\n').map((text) => ({ time: null, text })), '');
    else setLyrics([], found.instrumental ? 'Morceau instrumental' : 'Pas de paroles pour ce morceau');
  } catch (error) {
    if (song !== track) return;
    loadedKey = null;
    setLyrics([], 'Paroles indisponibles pour le moment');
    titan.log('paroles :', error.message);
  }
}

function setLyrics(next, note) {
  // Un long silence chanté se voit : une ligne « ♪ ».
  lines = next.map((line, i) => ({ ...line, end: next[i + 1] && next[i + 1].time !== null ? next[i + 1].time : (line.time || 0) + 6 }));
  if (lines.length && lines[0].time > 8) lines.unshift({ time: 0, text: '', end: lines[0].time });
  current = -1;
  scrolled = 0;
  view.note.textContent = note;
  view.lyrics.classList.toggle('tf-still', lines.length > 0 && lines[0].time === null);
  view.list.replaceChildren(...lines.map((line) => {
    if (!line.text.trim()) line.text = line.time === null ? ' ' : '♪';
    const pieces = line.words ? line.words.map((word) => word.text) : line.text.split(/\s+/).filter(Boolean);
    line.spans = pieces.map((text) => el('span', { text }));
    line.element = el(line.time === null ? 'p' : 'button', { class: 'tf-line', type: line.time === null ? null : 'button', dir: 'auto' }, line.spans.flatMap((span, i) => (i ? [' ', span] : [span])));
    if (line.time !== null) line.element.addEventListener('click', () => { const player = video(); if (player) { player.currentTime = Math.max(0, line.time - option('lyrics_offset')) + 0.01; browsing = 0; if (player.paused) player.play(); } });
    // Moment de chaque mot : donné par les paroles, sinon estimé d'après sa longueur.
    const total = pieces.reduce((sum, text) => sum + text.length + 1, 0) || 1;
    const length = Math.min(line.end - line.time, Math.max(0.8, total * 0.085)) * 0.96;
    let from = 0;
    line.starts = pieces.map((text, i) => {
      if (line.words) return line.words[i].time;
      const at = line.time + (from / total) * length;
      from += text.length + 1;
      return at;
    });
    line.starts.push(line.words ? Math.min(line.end, line.starts[line.starts.length - 1] + 0.8) : line.time + length);
    return line.element;
  }));
  place();
}

function onWheel(event) {
  if (!lines.length || lines[0].time === null) return;
  event.preventDefault();
  browsing = performance.now() + 3500;
  scrolled = Math.max(view.lyrics.clientHeight * 0.4 - view.list.scrollHeight, Math.min(view.lyrics.clientHeight * 0.4, scrolled - event.deltaY));
  view.list.style.transform = `translateY(${Math.round(scrolled)}px)`;
  view.lyrics.classList.add('tf-browsing');
}

/** Amène la ligne chantée au tiers de la hauteur. */
function place() {
  if (!view || !lines.length || lines[0].time === null) { if (view) view.list.style.transform = ''; return; }
  const line = lines[Math.max(0, current)];
  scrolled = view.lyrics.clientHeight * 0.36 - line.element.offsetTop - line.element.offsetHeight / 2;
  view.list.style.transform = `translateY(${Math.round(scrolled)}px)`;
}

function sync() {
  const player = video();
  if (!player || !lines.length || lines[0].time === null) return;
  const now = player.currentTime + option('lyrics_offset');
  let index = -1;
  for (let i = 0; i < lines.length && lines[i].time <= now; i++) index = i;
  const back = browsing && performance.now() > browsing;
  if (index !== current || back) {
    if (index !== current) {
      const before = lines[current];
      if (before) for (const span of before.spans) span.style.removeProperty('--p');
      current = index;
      lines.forEach((line, i) => {
        line.element.classList.toggle('tf-active', i === index);
        line.element.classList.toggle('tf-past', i < index);
        line.element.style.setProperty('--d', Math.min(6, Math.abs(i - index)));
      });
    }
    if (back) { browsing = 0; view.lyrics.classList.remove('tf-browsing'); }
    if (!browsing) place();
  }
  const line = lines[index];
  if (!line || !option('lyrics_fill')) return;
  line.spans.forEach((span, i) => {
    const [from, to] = [line.starts[i], line.starts[i + 1]];
    span.style.setProperty('--p', `${Math.round(Math.max(0, Math.min(1, (now - from) / Math.max(0.05, to - from))) * 100)}%`);
  });
}

let looping = false;
function loop() {
  if (looping) return;
  looping = true;
  const step = () => {
    // Rien n'est dessiné quand le lecteur est fermé ou la page cachée.
    if (!opened || document.hidden) { looping = false; return; }
    sync();
    const player = video();
    // En pause : un coup d'œil de temps en temps suffit.
    if (player && player.paused && !browsing) setTimeout(() => requestAnimationFrame(step), 200);
    else requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}
document.addEventListener('visibilitychange', () => { if (!document.hidden && opened) loop(); });

// --- Son --------------------------------------------------------------------------
let audio = null;
function levelVolume() {
  const player = video();
  const on = option('even_volume');
  if (!player || (!audio && !on)) return;
  if (!audio) {
    const context = new AudioContext();
    const source = context.createMediaElementSource(player);
    const compressor = new DynamicsCompressorNode(context, { threshold: -28, knee: 24, ratio: 4, attack: 0.01, release: 0.3 });
    const gain = new GainNode(context, { gain: 1.25 });
    compressor.connect(gain).connect(context.destination);
    audio = { context, source, compressor, player };
    player.addEventListener('play', () => context.resume());
  }
  audio.source.disconnect();
  audio.source.connect(on ? audio.compressor : audio.context.destination);
  audio.context.resume();
}

// --- Mise en place -------------------------------------------------------------------
function applySettings() {
  root.setAttribute('data-tf-theme', option('theme'));
  root.setAttribute('data-tf-lyrics', option('lyrics_style'));
  root.toggleAttribute('data-tf-fill', option('lyrics_fill'));
  root.toggleAttribute('data-tf-motion', option('motion'));
  root.toggleAttribute('data-tf-no-promos', option('hide_promos'));
  root.style.setProperty('--tf-size', `${option('lyrics_size')}px`);
  root.style.setProperty('--tf-strength', option('backdrop') / 100);
}

titan.commands.on('player', toggle);
settings.onChange((_, changed) => {
  if (!root) return;
  applySettings();
  colorWindow();
  if (changed.includes('online_lyrics')) { loadedKey = null; if (opened) loadLyrics(); }
  if (changed.includes('even_volume')) levelVolume();
  update();
  if (view) place();
});
titan.onNavigate(() => { asked = null; update(); });

dom.ready().then(() => {
  root = document.documentElement;
  applySettings();
  build();
  checkTrack();
  setInterval(() => { checkTrack(); update(); }, 500);
  addEventListener('resize', () => { update(); place(); });
  addEventListener('keydown', (event) => { if (event.key === 'Escape' && opened) minimize(); });
  // Bouton « Paroles » dans la barre du lecteur.
  dom.each('ytmusic-player-bar .right-controls-buttons', (bar) => bar.prepend(el('button', { id: 'tf-open', type: 'button', title: 'Grand lecteur et paroles (Alt+L)', 'aria-label': 'Grand lecteur et paroles', onclick: toggle }, path(ICON.lyrics))));
  document.addEventListener('playing', () => { if (option('even_volume') && !audio) levelVolume(); }, true);
});

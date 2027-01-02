// Aperçu du direct au survol d'une chaîne de la barre latérale : l'image tout
// de suite, puis le lecteur officiel, muet, dès que la souris s'attarde.
const { settings, dom } = titan;
const el = dom.create;
const PLAYER = 'https://player.twitch.tv';
const IMAGE_DELAY = 80;
const VIDEO_DELAY = 300;

// Titre et jeu, lus dans les réponses que le site reçoit déjà.
const streams = new Map();
function collect(value, depth = 0) {
  if (!value || typeof value !== 'object' || depth > 16) return;
  const login = value.broadcaster?.login;
  if (login) streams.set(login.toLowerCase(), { title: value.broadcaster.broadcastSettings?.title || '', game: value.game?.displayName || '' });
  for (const key in value) if (typeof value[key] === 'object') collect(value[key], depth + 1);
}
titan.net.json('https://gql.twitch.tv/gql*', (data) => { if (settings.get('preview') !== 'none') collect(data); });

/** Nom de la chaîne si la carte est celle d'un direct. */
function liveChannel(card) {
  // Barre repliée : la carte est elle-même le lien.
  const name = (card.matches('a') ? card : card.querySelector('a[href]'))?.getAttribute('href').match(/^\/(\w{2,25})(?:[?#]|$)/)?.[1];
  if (!name || card.querySelector('.side-nav-card__avatar--offline')) return null;
  const status = card.querySelector('[data-a-target="side-nav-live-status"]');
  // Barre repliée : il n'y a que l'image de la chaîne, grisée hors ligne.
  return status && !status.querySelector('.tw-channel-status-indicator') ? null : name.toLowerCase();
}

let shown = null; // { card, name, box, frame, timers, titles }

function hide() {
  if (!shown) return;
  shown.timers.forEach(clearTimeout);
  shown.box?.remove(); // Retirer le lecteur arrête aussi son téléchargement.
  shown.titles.forEach(([node, title]) => { if (!node.title) node.title = title; });
  document.documentElement.removeAttribute('data-tft-preview');
  shown = null;
}

function place(box, card) {
  const around = card.getBoundingClientRect();
  const { width, height } = box.getBoundingClientRect();
  const right = around.right + 10;
  const left = right + width > innerWidth - 8 ? around.left - width - 10 : right;
  box.style.left = `${Math.max(8, left)}px`;
  box.style.top = `${Math.max(8, Math.min(around.top + around.height / 2 - height / 2, innerHeight - height - 8))}px`;
}

function open(state) {
  const { card, name } = state;
  if (!card.isConnected) return hide();
  const known = streams.get(name);
  const label = card.querySelector('[data-a-target="side-nav-title"]')?.textContent || card.querySelector('img')?.alt || name;
  const title = known?.title || document.querySelector('.online-side-nav-channel-tooltip__body p')?.textContent || '';
  // Une image par minute : Twitch ne la renouvelle pas plus souvent.
  const image = el('img', { alt: '', src: `https://static-cdn.jtvnw.net/previews-ttv/live_user_${name}-640x360.jpg?t=${Math.floor(Date.now() / 60000)}` });
  image.addEventListener('error', () => image.remove());
  state.box = el('div', { class: 'tft-preview', style: { width: `min(${settings.get('preview_size')}px, calc(100vw - 16px))` } },
    el('div', { class: 'tft-preview-screen' }, image),
    el('div', { class: 'tft-preview-text' }, el('b', { text: title || label }), el('span', { text: [label, known?.game].filter(Boolean).join(' · ') })));
  document.body.append(state.box);
  document.documentElement.setAttribute('data-tft-preview', '');
  place(state.box, card);
}

function play(state) {
  if (!state.box) return;
  const query = new URLSearchParams({ channel: state.name, parent: location.hostname, muted: 'true', autoplay: 'true', controls: 'false' });
  state.frame = el('iframe', { src: `${PLAYER}/?${query}`, allow: 'autoplay', tabindex: '-1', title: `Aperçu de ${state.name}` });
  state.box.firstElementChild.append(state.frame);
}

// Le lecteur annonce son état : l'image reste jusqu'à ce que la vidéo démarre.
addEventListener('message', (event) => {
  if (event.origin !== PLAYER || !shown?.frame || event.source !== shown.frame.contentWindow) return;
  if (event.data?.params?.playback === 'Playing') shown.frame.classList.add('tft-playing');
});

document.addEventListener('pointerover', (event) => {
  // Au doigt, un appui ouvre la chaîne : rien à montrer avant.
  const card = event.pointerType === 'mouse' ? event.target.closest?.('.side-nav-card') : null;
  if (card && card === shown?.card) return;
  hide();
  const mode = settings.get('preview');
  const name = card && mode !== 'none' ? liveChannel(card) : null;
  if (!name || location.pathname.toLowerCase().split('/')[1] === name) return;
  const state = shown = { card, name, box: null, frame: null, timers: [], titles: [] };
  // Sans elles, la bulle du navigateur passerait par-dessus.
  for (const node of card.querySelectorAll('[title]')) if (node.title) { state.titles.push([node, node.title]); node.title = ''; }
  state.timers.push(setTimeout(open, IMAGE_DELAY, state));
  if (mode === 'video') state.timers.push(setTimeout(play, VIDEO_DELAY, state));
}, true);
document.documentElement.addEventListener('pointerleave', hide);
for (const name of ['pointerdown', 'wheel', 'keydown']) document.addEventListener(name, hide, { capture: true, passive: true });
addEventListener('blur', hide);
titan.onNavigate(hide);
settings.onChange(hide);

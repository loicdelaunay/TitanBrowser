// Téléchargement en MP4 ou en MP3. La page ne fait que demander : la
// recherche, la réception et la conversion sont faites par TitanFox
// (`titan.media`, sur ordinateur).

const { settings, dom, media } = titan;
const el = dom.create;

const MP3 = [
  [320, '320 kbit/s — la plus haute'], [256, '256 kbit/s — très haute'], [0, 'Variable — haute, plus légère'], [192, '192 kbit/s — haute'],
  [160, '160 kbit/s — bonne'], [128, '128 kbit/s — courante'], [96, '96 kbit/s — légère'], [64, '64 kbit/s — voix'],
];
const COMPRESSIONS = [
  ['none', 'Aucune — vidéo d\'origine'],
  ['h264-20', 'Légère — H.264, lu partout'], ['h264-24', 'Moyenne — H.264'], ['h264-29', 'Forte — H.264'],
  ['h265-24', 'Légère — H.265, plus petit'], ['h265-28', 'Moyenne — H.265'], ['h265-33', 'Forte — H.265'],
  ['size', 'Taille précise…'],
];
// Dernier choix, repris à la prochaine ouverture.
let choice = { format: 'mp4', kbps: 192, mono: false, label: '1080p', compression: 'none', mb: 25, audio: 128 };
if (media.available) titan.storage.get('telechargement').then((kept) => { if (kept) choice = { ...choice, ...kept }; }).catch(() => {});

const videoId = () => (location.pathname === '/watch' ? new URLSearchParams(location.search).get('v') : null);
const clock = (s) => `${s >= 3600 ? `${Math.floor(s / 3600)}:` : ''}${String(Math.floor((s % 3600) / 60)).padStart(s >= 3600 ? 2 : 1, '0')}:${String(Math.floor(s % 60)).padStart(2, '0')}`;
const weight = (bytes) => (bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1).replace('.', ',')} Go` : `${Math.max(1, Math.round(bytes / 1e6))} Mo`);

// Vidéo que l'utilisateur a accepté de demander avec son compte : la fenêtre
// rouverte ne repasse pas par le refus de YouTube.
let signed = null;
let panel = null;
function close() {
  panel?.remove();
  panel = null;
}

async function openPanel() {
  if (panel) return close();
  const id = videoId();
  if (!id) return titan.browser.toast('Ouvrez d\'abord une vidéo.');
  if (!media.available) return titan.browser.toast('Téléchargement disponible sur ordinateur seulement.');
  const address = `https://www.youtube.com/watch?v=${id}`;
  const body = el('div', { class: 'tfy-dl-body' });
  const mine = el('div', { class: 'tfy-dl-back', onclick: (event) => { if (event.target === mine) close(); } },
    el('div', { class: 'tfy-dl', role: 'dialog', 'aria-modal': true, 'aria-label': 'Télécharger la vidéo', tabindex: '-1' },
      el('header', {}, el('b', { text: 'Télécharger' }), el('button', { type: 'button', class: 'tfy-dl-x', 'aria-label': 'Fermer', text: '✕', onclick: close })),
      body));
  // Les raccourcis de YouTube ne réagissent pas à ce qui est tapé ici.
  for (const name of ['keydown', 'keyup', 'keypress']) mine.addEventListener(name, (event) => { event.stopPropagation(); if (event.key === 'Escape' && name === 'keydown') close(); });
  panel = mine;
  // En plein écran, seul l'élément agrandi est visible.
  (document.fullscreenElement || document.body).append(mine);
  mine.firstElementChild.focus();
  const show = (...content) => {
    if (panel !== mine) return;
    // Le bouton cliqué disparaît : le clavier (Échap) reste à la fenêtre.
    const inside = body.contains(document.activeElement);
    body.replaceChildren(...content);
    if (inside) mine.firstElementChild.focus();
  };

  const button = (text, onclick) => el('button', { type: 'button', class: 'tfy-dl-go', text, onclick });
  const wait = (text) => el('p', { class: 'tfy-dl-wait', text });

  // `session` : au nom du compte de l'utilisateur. TitanFox lui pose la
  // question et garde la session pour lui : cette page n'en voit rien.
  async function search(session = signed === id) {
    show(wait(session ? 'Recherche des qualités avec votre session…' : 'Recherche des qualités…'));
    await find(session);
  }

  async function find(session) {
    try {
      const info = await media.info(address, session ? { session } : undefined);
      if (session) signed = id;
      if (panel === mine) form(info);
    } catch (error) {
      if (session) signed = null;
      if (panel !== mine) return;
      // Navigateur sans `code` (avant 0.5.21) : le message seul.
      if (error.code === 'account' && settings.get('session_always')) return search(true);
      if (error.code === 'account') return offer(error.message);
      if (error.code === 'cancelled') return offer('YouTube demande une connexion pour cette vidéo');
      if (error.code === 'signed_out') {
        return show(el('p', { text: 'Vous n\'êtes pas connecté à YouTube dans TitanFox. Connectez-vous sur cette page, puis recommencez.' }), el('footer', {}, button('Réessayer', () => search(true))));
      }
      show(wait(`Impossible : ${error.message}.`), el('footer', {}, button('Réessayer', () => search(session))));
    }
  }

  // YouTube veut un compte : l'utilisateur peut présenter le sien.
  function offer(reason) {
    show(
      el('p', { text: `${reason[0].toUpperCase()}${reason.slice(1)}. Vous pouvez télécharger avec le compte connecté ici.` }),
      el('p', { class: 'tfy-dl-note', text: 'Le téléchargement se fera au nom de votre compte : YouTube peut limiter ou suspendre un compte qui télécharge beaucoup. Votre session ne quitte pas cet ordinateur.' }),
      el('footer', {}, el('button', { type: 'button', text: 'Fermer', onclick: close }), button('Utiliser ma session YouTube', () => search(true))));
  }

  async function install() {
    const text = wait('Installation…');
    const bar = el('i');
    show(text, el('div', { class: 'tfy-dl-bar' }, bar));
    let running = true;
    (async () => {
      while (running && panel === mine) {
        const { ready, received, total } = await media.status().catch(() => ({}));
        if (running && total && !ready) {
          bar.style.width = `${Math.min(100, (received / total) * 100)}%`;
          text.textContent = `Installation : ${weight(received)} sur ${weight(total)}`;
        } else if (running && ready) text.textContent = 'Recherche des qualités…';
        await new Promise((resolve) => setTimeout(resolve, 500));
      }
    })();
    await find(false);
    running = false;
  }

  function select(label, options, value, change) {
    const input = el('select', { 'aria-label': label, onchange: () => change(input.value) }, options.map(([key, text]) => el('option', { value: key, text })));
    input.value = String(value);
    if (input.selectedIndex < 0) input.selectedIndex = 0;
    return el('label', { class: 'tfy-dl-row' }, el('span', { text: label }), input);
  }

  function form(info) {
    if (!info.video.length) choice.format = 'mp3';
    const draw = () => form(info);
    const set = (key) => (value) => { choice[key] = value; draw(); };
    const tab = (format, text) => el('button', { type: 'button', role: 'tab', 'aria-selected': String(choice.format === format), text, onclick: () => set('format')(format) });
    const rows = [];
    let video = null;
    let size = null;
    let note = '';
    if (choice.format === 'mp4') {
      // La qualité gardée, sinon la première qui ne la dépasse pas.
      const wanted = parseInt(choice.label, 10);
      video = info.video.find((one) => one.label === choice.label) || info.video.find((one) => parseInt(one.label, 10) <= wanted) || info.video[0];
      rows.push(el('div', { class: 'tfy-dl-list', role: 'radiogroup', 'aria-label': 'Qualité' }, info.video.map((one) =>
        el('button', { type: 'button', role: 'radio', 'aria-checked': String(one === video), onclick: () => set('label')(one.label) },
          el('b', { text: one.label }), el('small', { text: `${one.codec}${one.hdr ? ' · HDR' : ''}${one.size ? ` · ${weight(one.size)}` : ''}` })))));
      rows.push(select('Compression', COMPRESSIONS, choice.compression, set('compression')));
      if (choice.compression === 'none') {
        size = video.size;
        if (video.codec !== 'H.264') note = `Le ${video.codec} n'est pas lu par tous les appareils. Une compression en H.264 l'est partout.`;
      } else {
        if (choice.compression === 'size') {
          const input = el('input', { type: 'number', min: '1', max: '50000', step: '1', value: String(choice.mb), 'aria-label': 'Taille en Mo', onchange: () => set('mb')(Math.min(50000, Math.max(1, Number(input.value) || 25))) });
          rows.push(el('div', { class: 'tfy-dl-row' }, el('span', { text: 'Taille en Mo' }), el('span', { class: 'tfy-dl-sizes' }, [10, 25, 50, 100].map((mb) => el('button', { type: 'button', text: String(mb), 'aria-pressed': String(choice.mb === mb), onclick: () => set('mb')(mb) })), input)));
          size = choice.mb * 1e6;
        }
        rows.push(select('Son', [[256, '256 kbit/s'], [192, '192 kbit/s'], [128, '128 kbit/s'], [96, '96 kbit/s'], [64, '64 kbit/s']], choice.audio, (value) => set('audio')(Number(value))));
        note = 'La compression refait toute la vidéo : comptez plusieurs minutes, davantage en H.265 ou au-delà de 1080p.';
      }
    } else {
      rows.push(select('Qualité', MP3, choice.kbps, (value) => set('kbps')(Number(value))));
      const mono = el('input', { type: 'checkbox', onchange: () => set('mono')(mono.checked) });
      mono.checked = choice.mono;
      rows.push(el('label', { class: 'tfy-dl-row' }, el('span', { text: 'Mono (voix, podcasts)' }), mono));
      size = ((choice.kbps || 230) * 125) * info.duration;
      if (info.audio?.kbps && (choice.kbps || 0) > 192) note = `Le son d'origine est à ${info.audio.kbps} kbit/s : au-delà de 192, le fichier grossit sans mieux sonner.`;
    }
    const go = el('button', { type: 'button', class: 'tfy-dl-go', text: 'Télécharger', onclick: async () => {
      go.disabled = true;
      titan.storage.set('telechargement', choice).catch(() => {});
      const [codec, crf] = choice.compression.split('-');
      const output = choice.format === 'mp3'
        ? { format: 'mp3', kbps: choice.kbps, mono: choice.mono }
        : { format: 'mp4', id: video.id, height: video.height, audio_kbps: choice.audio, compression: codec === 'size' ? { codec, mb: choice.mb } : crf ? { codec, crf: Number(crf) } : { codec } };
      try {
        await media.download(address, { title: info.title || '', output, ...(signed === id ? { session: true } : {}) });
        if (panel === mine) close();
      } catch (error) {
        go.disabled = false;
        titan.browser.toast(`Téléchargement impossible : ${error.message}`);
      }
    } });
    const focused = body.contains(document.activeElement) ? [...body.querySelectorAll('button,select,input')].indexOf(document.activeElement) : -1;
    show(
      el('div', { class: 'tfy-dl-title' }, el('b', { text: info.title || 'Vidéo' }), el('small', { text: [info.author, info.duration ? clock(info.duration) : ''].filter(Boolean).join(' · ') })),
      el('div', { class: 'tfy-dl-tabs', role: 'tablist' }, info.video.length ? tab('mp4', 'Vidéo MP4') : null, tab('mp3', 'Audio MP3')),
      ...rows,
      note ? el('p', { class: 'tfy-dl-note', text: note }) : '',
      el('footer', {}, el('small', { text: size ? `Environ ${weight(size)}` : 'Taille selon la vidéo' }), go));
    // Le formulaire est redessiné : le clavier garde sa place.
    if (focused >= 0) [...body.querySelectorAll('button,select,input')][focused]?.focus();
  }

  const { ready } = await media.status().catch(() => ({ ready: true }));
  if (ready) return search();
  show(
    el('p', { text: 'La première fois, TitanFox installe les outils qui téléchargent et convertissent : yt-dlp, ffmpeg et deno. Environ 100 Mo, vérifiés par leur empreinte.' }),
    el('footer', {}, button('Installer et continuer', install)));
}

titan.commands.on('download', openPanel);
titan.onNavigate(close);

if (media.available) {
  dom.each('#movie_player .ytp-right-controls', (controls) => {
    controls.prepend(el('button', { type: 'button', class: 'ytp-button tfy-dl-button', title: 'Télécharger (Alt+T)', 'aria-label': 'Télécharger', onclick: (event) => { event.stopPropagation(); openPanel(); } },
      el('svg', { viewBox: '0 0 24 24' }, el('path', { d: 'M12 16 6.5 10.5l1.4-1.4L11 12.2V4h2v8.2l3.1-3.1 1.4 1.4zM5 18h14v2H5z', fill: 'currentColor' }))));
  });
  const applyButton = () => document.documentElement?.toggleAttribute('data-tfy-no-download', !settings.get('download_button'));
  dom.ready().then(applyButton);
  settings.onChange(applyButton);
}

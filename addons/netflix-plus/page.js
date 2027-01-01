const { panel, el, link, watch, button } = titan.tools;
const { settings, browser } = titan;
const video = () => document.querySelector('video');
titan.tools.playback(()=>document.querySelector('[data-uia="video-title"]')?.textContent || document.title,'ff6678');
const clicked = new WeakSet();
function skip(type) {
  const selector = type === 'intro' ? '[data-uia="player-skip-intro"],[data-uia="skip-intro"]' :
    '[data-uia="player-skip-recap"],[data-uia="skip-recap"]';
  const node = document.querySelector(selector);
  if (!node || !node.getClientRects().length || clicked.has(node)) return;
  clicked.add(node);
  node.click();
}
const setRate = () => { const player = video(); if (player) player.playbackRate = settings.get('rate') / 100; };
document.addEventListener('loadedmetadata', setRate, true);
settings.onChange(setRate);
setRate();
watch(() => {
  if (!location.pathname.includes('/watch/')) return;
  if (settings.get('intro')) skip('intro');
  if (settings.get('recap')) skip('recap');
}, 850);
function seek(direction) {
  const player = video();
  if (player) player.currentTime = Math.max(0, player.currentTime + direction * settings.get('seconds'));
}
window.addEventListener('keydown', event => {
  if (!event.altKey || !video() || event.target.closest?.('input,textarea,[contenteditable]')) return;
  if (!['ArrowLeft','ArrowRight'].includes(event.key)) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  seek(event.key === 'ArrowLeft' ? -1 : 1);
}, true);
titan.commands.on('skip', () => skip('intro'));
titan.commands.on('player', () => {
  const box = panel('Netflix · Lecture');
  const speeds = [75,100,125,150,175,200].map(rate => button(rate/100 + '×', () => {
    settings.set('rate', rate);
    setRate();
    browser.toast('Vitesse ' + rate/100 + '×');
  }));
  box.append(el('div',{class:'row'}, speeds), el('div',{class:'row'},
    button('Reculer', () => seek(-1)), button('Avancer', () => seek(1))),
    el('small',{text:'Alt + flèche gauche ou droite pour reculer ou avancer.'}));
});
titan.commands.on('rating', () => {
  const box = panel('Netflix · IMDb');
  const title = document.querySelector('.previewModal--player-titleTreatment-logo')?.alt ||
    document.querySelector('[data-uia="video-title"] h4,h1')?.textContent || document.title.split(/ \|| - Netflix/)[0];
  const input = el('input',{ 'aria-label':'Titre', value:title.trim() });
  const result = el('div',{class:'item'});
  box.append(input, el('small',{text:'La recherche envoie ce titre à Cinemeta pour retrouver les notes IMDb.'}),
    button('Chercher', async () => {
      const query = input.value.trim();
      if (!query) return;
      result.replaceChildren(link('Rechercher sur IMDb', 'https://www.imdb.com/find/?q=' + encodeURIComponent(query)));
      const matches = new Set();
      for (const type of ['movie','series']) {
        try {
          const response = await titan.fetch('https://v3-cinemeta.strem.io/catalog/' + type + '/top/search=' + encodeURIComponent(query) + '.json');
          if (!response.ok) continue;
          for (const film of (await response.json()).metas.slice(0,5)) {
            if (!/^tt\d+$/.test(film.id) || matches.has(film.id)) continue;
            matches.add(film.id);
            result.append(link([film.name,film.releaseInfo,film.imdbRating && film.imdbRating + '/10'].filter(Boolean).join(' · '),
              'https://www.imdb.com/title/' + film.id + '/'));
          }
        } catch { /* Le lien de recherche directe reste accessible. */ }
      }
      if (!matches.size) result.append('Aucune note disponible ici.');
    }), result);
});

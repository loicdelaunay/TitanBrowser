const { panel, el, button, watch, status } = titan.tools;
const { browser, settings } = titan;
const channels = text => [...new Set(text.toLowerCase().split(/[,\s]+/).filter(n => /^[a-z0-9_]{2,25}$/.test(n)))];
titan.commands.on('multi', () => {
  const box = panel('Twitch · Multistream');
  const input = el('input',{placeholder:'chaîne1, chaîne2', 'aria-label':'Chaînes', value:channels(location.pathname.slice(1)).join(', ')});
  box.append('Deux à quatre chaînes', input, button('Ouvrir la mosaïque', () => {
    const names = channels(input.value);
    if (names.length < 2 || names.length > 4) return browser.toast('Indiquez deux à quatre chaînes distinctes');
    const wall = panel('Twitch · Multistream');
    wall.parentElement.style.width = 'min(94vw,1280px)';
    wall.append(el('div',{class:'grid',style:{gridTemplateColumns:'repeat(auto-fit,minmax(min(420px,100%),1fr))'}},
      names.map(name => el('div',{},el('h3',{text:name}),el('iframe',{
        title:name, src:'https://player.twitch.tv/?parent=' + location.hostname + '&muted=true&channel=' + name,
        allow:'autoplay; fullscreen',allowfullscreen:true
      })))));
  }));
});
titan.commands.on('mini', async () => {
  const video = document.querySelector('video');
  try {
    if (document.pictureInPictureElement) return await document.exitPictureInPicture();
    if (video?.requestPictureInPicture) return await video.requestPictureInPicture();
    if (video?.webkitSetPresentationMode) return video.webkitSetPresentationMode(video.webkitPresentationMode === 'picture-in-picture' ? 'inline' : 'picture-in-picture');
  } catch { /* Repli sur la commande du site. */ }
  const action = document.querySelector('[data-a-target="player-pip-button"]');
  if (action) action.click();
  else browser.toast('Mini-lecteur indisponible pour cette vidéo');
});
titan.commands.on('drops', () => browser.openTab('https://www.twitch.tv/drops/inventory'));
const states = new Map();
let previous;
watch(() => {
  if (settings.get('drops') && location.pathname.startsWith('/drops/inventory')) {
    const candidates = [...document.querySelectorAll('[role="progressbar"],[data-test-selector*="DropsCampaign"] span,.progress-bar')];
    const values = candidates.map(n => Number(n.getAttribute('aria-valuenow') ?? n.textContent.match(/(\d{1,3})\s*%/)?.[1]))
      .filter(n => n >= 0 && n <= 100);
    const value = values.find(n => n < 100) ?? values[0];
    if (value != null) {
      status('Drop ' + value + ' %', Math.min(4, 1 + Math.floor(value * .03)));
      if (value === 100 && previous < 100) browser.toast('Twitch · Drop terminé');
      previous = value;
    } else status();
  } else status();
  for (const name of channels(settings.get('alerts'))) {
    const link = document.querySelector('a[href="/' + name + '" i][data-a-target="side-nav-card"],[data-a-target="side-nav-card"] a[href="/' + name + '" i]');
    const card = link?.closest('[data-a-target="side-nav-card"]') || (location.pathname.toLowerCase() === '/' + name ? document : null);
    if (!card) continue;
    const live = !!card.querySelector('[data-a-target="animated-channel-viewers-count"],[data-a-target="side-nav-live-status"],[data-a-target="live-indicator"],.live-indicator') ||
      /\b(live|en direct)\b/i.test(link?.innerText || '');
    if (live && states.get(name) === false) browser.toast(name + ' est en direct sur Twitch');
    states.set(name, live);
  }
}, 5000);

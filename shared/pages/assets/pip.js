// Bouton « image dans l'image » au survol des vidéos, comme Firefox. Dans tous
// les cadres : les lecteurs intégrés sont souvent dans le leur.
//
// `__tfPip.enable(oui)` : réglage changé. `__tfPip.toggle()` : commande du menu
// de TitanFox, sur la plus grande vidéo ; rend « ok », « aucune » ou « cadre »
// (la vidéo est dans le cadre d'un autre site : passer par son bouton).
(function (enabled) {
  'use strict';
  const W = window;
  if (W.__tfPip) { W.__tfPip.enable(enabled); return; }
  const V = W.HTMLVideoElement && W.HTMLVideoElement.prototype;
  const webkit = V && 'webkitSetPresentationMode' in V;
  if (!V || !(document.pictureInPictureEnabled || webkit)) return;

  const active = (video) => webkit ? video.webkitPresentationMode === 'picture-in-picture' : document.pictureInPictureElement === video;
  const toggle = (video) => {
    if (webkit) { video.webkitSetPresentationMode(active(video) ? 'inline' : 'picture-in-picture'); return; }
    if (active(video)) { document.exitPictureInPicture().catch(() => {}); return; }
    // Un site peut refuser l'image dans l'image ; l'utilisateur la demande.
    video.removeAttribute('disablepictureinpicture');
    video.requestPictureInPicture().catch(() => {});
  };
  // Assez grande pour être un film ou un direct, pas une vignette ou un décor.
  const usable = (video) => {
    if (video.readyState < 1 || !(video.duration > 5)) return null;
    const box = video.getBoundingClientRect();
    return box.width >= 260 && box.height >= 140 && box.bottom > 0 && box.right > 0 && box.top < innerHeight && box.left < innerWidth ? box : null;
  };

  let host = null, button = null, target = null, hide = 0, last = 0;
  const build = () => {
    host = document.createElement('div');
    host.style.cssText = 'all:initial;position:fixed;z-index:2147483647;display:none';
    // Fermé : la page n'y a pas accès, et son style n'y entre pas.
    const root = host.attachShadow({ mode: 'closed' });
    root.innerHTML = '<style>button{all:initial;display:flex;align-items:center;gap:8px;height:36px;padding:0 12px;border-radius:18px;' +
      'background:rgba(20,18,24,.82);color:#fff;font:500 13px system-ui,sans-serif;cursor:pointer;box-shadow:0 1px 4px rgba(0,0,0,.4)}' +
      'button:hover{background:#6750a4}svg{width:20px;height:20px;fill:currentColor}</style>' +
      '<button type="button"><svg viewBox="0 0 24 24"><path d="M19 11h-8v6h8v-6zm4 8V5c0-1.1-.9-2-2-2H3a2 2 0 0 0-2 2v14c0 1.1.9 2 2 2h18a2 2 0 0 0 2-2zm-2 0H3V5h18v14z"/></svg><span></span></button>';
    button = root.querySelector('button');
    for (const type of ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'dblclick']) button.addEventListener(type, (event) => event.stopPropagation());
    button.addEventListener('click', (event) => {
      event.stopPropagation();
      event.preventDefault();
      if (event.isTrusted && target) { toggle(target); conceal(); }
    });
  };
  const conceal = () => { if (host) host.style.display = 'none'; target = null; };
  const show = (video, box) => {
    if (!host) build();
    if (!host.isConnected) document.documentElement.append(host);
    target = video;
    button.querySelector('span').textContent = active(video) ? "Revenir à la page" : "Image dans l'image";
    host.style.display = 'block';
    const size = host.getBoundingClientRect();
    host.style.left = Math.max(8, Math.min(box.right, innerWidth) - size.width - 12) + 'px';
    host.style.top = Math.max(8, box.top + 12) + 'px';
    clearTimeout(hide);
    hide = setTimeout(conceal, 2500);
  };
  const move = (event) => {
    const now = performance.now();
    if (now - last < 120) return;
    last = now;
    if (document.fullscreenElement || document.webkitFullscreenElement) { conceal(); return; }
    // Le pointeur est sur le bouton : il reste.
    if (host && host.isConnected && event.composedPath().includes(host)) { clearTimeout(hide); hide = setTimeout(conceal, 2500); return; }
    for (const video of document.querySelectorAll('video')) {
      const box = usable(video);
      if (box && event.clientX >= box.left && event.clientX <= box.right && event.clientY >= box.top && event.clientY <= box.bottom) { show(video, box); return; }
    }
    conceal();
  };
  const enable = (yes) => {
    document.removeEventListener('pointermove', move, true);
    if (yes) document.addEventListener('pointermove', move, { capture: true, passive: true });
    else conceal();
  };
  enable(enabled);
  Object.defineProperty(W, '__tfPip', { value: Object.freeze({
    enable,
    toggle() {
      if (document.pictureInPictureElement) { toggle(document.pictureInPictureElement); return 'ok'; }
      const videos = [...document.querySelectorAll('video')].map((video) => [video, usable(video)]).filter(([video, box]) => box || active(video));
      const area = (box) => (box ? box.width * box.height : 0);
      const rank = ([video, box]) => (active(video) ? 4e9 : 0) + (video.paused ? 0 : 2e9) + area(box);
      const best = videos.sort((a, b) => rank(b) - rank(a))[0];
      if (!best) return document.querySelector('iframe') ? 'cadre' : 'aucune';
      toggle(best[0]);
      return 'ok';
    },
  }) });
})

let paused = false, words = [], observer, timer;
const revealed = new WeakMap();
const marked = new Map();
const items = 'article,[role="article"],[data-testid="tweet"],ytd-rich-item-renderer,ytd-video-renderer,shreddit-post,figure,li';
const candidates = items + ',h1,h2,h3,p,img,video,summary,figcaption,[role="heading"]';
const normalize = s => s.normalize('NFD').replace(/\p{M}/gu,'').toLowerCase();
titan.css('[data-tf-spoiler]{filter:blur(16px)!important;cursor:pointer!important;user-select:none!important}[data-tf-spoiler] *{pointer-events:none!important}');
function scan() {
  const next = new Map();
  if (!paused && words.length) {
    for (const node of document.querySelectorAll(candidates)) {
      if (node.closest('[contenteditable],textarea,form,[data-titan-panel]')) continue;
      const text = normalize(node.textContent.slice(0,6000) + (titan.settings.get('images') ?
        ' ' + [node.alt,node.title,node.getAttribute('aria-label'),node.poster,node.currentSrc].join(' ') : ''));
      if (!words.some(w => text.includes(w))) continue;
      const card = node.closest(items) || node;
      if (!next.has(card)) next.set(card, text);
    }
  }
  for (const node of marked.keys()) if (!next.has(node)) node.removeAttribute('data-tf-spoiler');
  marked.clear();
  for (const [node,text] of next) {
    if (revealed.get(node) === text || node.parentElement?.closest('[data-tf-spoiler]')) continue;
    marked.set(node, text);
    node.setAttribute('data-tf-spoiler','');
  }
  titan.tools.show(marked.size ? marked.size+' masqué'+(marked.size>1?'s':'') : '',{
    kind:'shield',color:'c3a6ff',subtitle:'Contenus floutés sur cette page',badge:marked.size});
}
function refresh() {
  observer?.disconnect();
  words = normalize(titan.settings.get('words')).split(',').map(s => s.trim()).filter(Boolean);
  scan();
  if (paused || !words.length) return;
  observer = new MutationObserver(() => {
    if (!timer) timer = setTimeout(() => { timer = null; scan(); }, 180);
  });
  observer.observe(document.body, { childList:true, characterData:true, subtree:true, attributeFilter:['src','alt','title','aria-label'] });
}
window.addEventListener('click', event => {
  const card = event.target.closest?.('[data-tf-spoiler]');
  if (!marked.has(card)) return;
  event.preventDefault();
  event.stopImmediatePropagation();
  revealed.set(card, marked.get(card));
  marked.delete(card);
  card.removeAttribute('data-tf-spoiler');
  scan();
}, true);
titan.commands.on('pause', () => {
  if (!words.length) return titan.ui.openSettings();
  paused = !paused;
  refresh();
  titan.browser.toast(paused ? 'Filtre suspendu' : 'Filtre actif');
});
titan.settings.onChange(refresh);
refresh();

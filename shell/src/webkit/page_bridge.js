// Pont entre une page (cadre principal) et TitanFox sur Mac : raccourcis,
// clics et icônes du site. Installé au début de chaque document.
(() => {
  if (window.__titanfoxBridge) return;
  window.__titanfoxBridge = true;
  const post = (m) => { try { window.ipc.postMessage(m); } catch (_) {} };
  // --- Raccourcis ---
  // `window.__tfKeys` : la table commune, combinaison → action, remplacée quand
  // l'utilisateur change un raccourci. Même écriture des combinaisons que dans
  // `shared/ipc/src/shortcuts.rs`.
  const NAMES = { ' ': 'space', arrowleft: 'left', arrowright: 'right', arrowup: 'up', arrowdown: 'down' };
  // Selon les versions, WebKit donne avec ⌘⇧ la touche ou son signe.
  const SHIFTED = { '[': '{', ']': '}', '-': '_', '=': '+', ',': '<', '.': '>', '/': '?', ';': ':', "'": '"', '\\': '|', '`': '~' };
  const wanted = (e) => {
    const keys = window.__tfKeys;
    if (!keys) return undefined;
    const held = (shift) => (e.ctrlKey ? 'ctrl-' : '') + (e.altKey ? 'alt-' : '') + (shift ? 'shift-' : '') + (e.metaKey ? 'cmd-' : '');
    const code = e.code || '';
    let key = (e.key || '').toLowerCase();
    key = NAMES[key] || key;
    const tries = [];
    // Chiffres : par leur touche, même en AZERTY.
    if (!e.shiftKey && /^(?:Digit|Numpad)[0-9]$/.test(code)) tries.push(held(false) + code.slice(-1));
    if (key.length === 1 && key === key.toUpperCase()) {
      if (e.shiftKey && SHIFTED[key]) tries.push(held(false) + SHIFTED[key]);
      tries.push(held(false) + key);
    } else tries.push(held(e.shiftKey) + key);
    // Alphabet non latin, ou caractère écrit par ⌥.
    if (/^Key[A-Z]$/.test(code) && (e.altKey || !/^[a-z]$/.test(key))) tries.push(held(e.shiftKey) + code.slice(3).toLowerCase());
    const found = tries.find((chord) => Object.hasOwn(keys, chord));
    return found && keys[found];
  };
  addEventListener('keydown', (e) => {
    const shortcut = wanted(e);
    if (!shortcut) {
      // Autre combinaison avec ⌘ : peut-être celle d'une extension (Bitwarden : ⌘⇧L).
      if (e.metaKey && (e.shiftKey || e.altKey)) {
        const code = e.code || '';
        const base = code.startsWith('Key') ? code.slice(3).toLowerCase() : code.startsWith('Digit') ? code.slice(5) : '';
        if (base) post('__tf_key:' + base + '|' + (e.shiftKey ? 's' : '') + (e.altKey ? 'a' : '') + (e.ctrlKey ? 'c' : ''));
      }
      return;
    }
    // ⌘S : bien des sites y enregistrent leur document ; à eux d'abord.
    if (shortcut === 'save_page') {
      if (!e.repeat) setTimeout(() => { if (!e.defaultPrevented) post('__tf_shortcut:"save_page"'); });
      return;
    }
    e.preventDefault();
    e.stopPropagation();
    post('__tf_shortcut:' + JSON.stringify(shortcut));
  }, true);
  addEventListener('pointerdown', () => post('__tf_pointerdown'), true);
  // Lien visé par le clic droit : le menu de WebKit ne le dit pas à TitanFox.
  addEventListener('contextmenu', (e) => {
    const link = e.composedPath().find((node) => node.localName === 'a' && node.href);
    const url = link && String(link.href.baseVal === undefined ? link.href : new URL(link.href.baseVal, document.baseURI));
    post('__tf_menu:' + (link ? JSON.stringify({ url, title: (link.textContent || '').replace(/\s+/g, ' ').trim().slice(0, 300) }) : ''));
  }, true);
  // Icônes du site, à l'ouverture puis à chaque changement (voir `icons`).
  let sent = null;
  let timer = 0;
  const icons = () => {
    timer = 0;
    const found = [];
    for (const link of document.querySelectorAll('link[rel][href]')) {
      const rel = (link.getAttribute('rel') || '').toLowerCase().split(/\s+/);
      const touch = rel.includes('apple-touch-icon') || rel.includes('apple-touch-icon-precomposed');
      if (!touch && !rel.includes('icon')) continue;
      const media = link.getAttribute('media');
      if (!link.href || (media && !matchMedia(media).matches)) continue;
      found.push({ src: link.href, sizes: link.getAttribute('sizes') || '', type: link.getAttribute('type') || '', touch });
      if (found.length === 20) break;
    }
    const text = JSON.stringify(found);
    if (text === sent || text.length > 400000) return;
    sent = text;
    post('__tf_icons:' + text);
  };
  const plan = () => { timer = timer || setTimeout(icons, 250); };
  const isLink = (node) => node.localName === 'link';
  const start = () => {
    plan();
    if (!document.head) return;
    new MutationObserver((changes) => {
      if (changes.some((c) => isLink(c.target) || [...c.addedNodes, ...c.removedNodes].some(isLink))) plan();
    }).observe(document.head, { childList: true, subtree: true, attributes: true, attributeFilter: ['href', 'rel', 'media'] });
  };
  if (document.readyState === 'loading') addEventListener('DOMContentLoaded', start, { once: true }); else start();
  // Page retrouvée telle quelle par « Précédent ».
  addEventListener('pageshow', (e) => { if (e.persisted) { sent = null; plan(); } });
})();

function tools(titan) {
  'use strict';
  const { create: el } = titan.dom;
  const { toast } = titan.browser;
  /* ISLAND */
  const drawing = island(live, null, () => !!active?.card);
  const { amount, digest } = drawing;
  let active, heartbeat, host, cancel;
  function status(text = '', step = 0) {
    if (active?.text === text && active.step === step) return;
    if (!active && !text) return;
    clearInterval(heartbeat);
    active = text ? { text, step } : null;
    titan.browser.status(text, step);
    if (text) heartbeat = setInterval(() => titan.browser.status(text, step), 30000);
  }
  function close() {
    host?.remove();
    host = null;
  }
  function live(card) {
    if (!card && !active) return;
    clearInterval(heartbeat);
    active = card ? {card} : null;
    titan.browser.live(card);
    if (card) heartbeat = setInterval(() => titan.browser.live({...card,alert:false}),30000);
  }
  window.addEventListener('pagehide', () => { status(); close(); cancel?.(); });
  titan.onNavigate(() => { status(); close(); cancel?.(); });

  function button(text, fn) {
    return el('button', { type: 'button', text, onclick: async event => {
      const target = event.currentTarget;
      target.disabled = true;
      try { await fn(event); } catch (e) { toast(e.message); }
      finally { target.disabled = false; }
    } });
  }
  function panel(title, dock = false) {
    close();
    host = el('div', { 'data-titan-panel': titan.id });
    const root = host.attachShadow({ mode: 'open' });
    const style = new CSSStyleSheet();
    style.replaceSync(`
      :host{all:initial;color-scheme:light dark}
      *{box-sizing:border-box;font:inherit}
      dialog,section{font:14px/1.45 system-ui;color:CanvasText;background:Canvas;width:min(420px,94vw);
        border:1px solid color-mix(in srgb,CanvasText 25%,transparent);border-radius:20px;padding:0;
        max-height:86dvh;overflow:auto;box-shadow:0 12px 44px #0004}
      dialog::backdrop{background:#10182066}
      section{position:fixed;top:64px;right:12px;z-index:2147483646;width:min(360px,94vw)}
      header{position:sticky;top:0;background:Canvas;display:flex;align-items:center;justify-content:space-between;
        gap:8px;font-size:17px;font-weight:650;padding:14px 18px;border-bottom:1px solid #8884}
      main{display:grid;gap:12px;padding:18px;overflow-wrap:anywhere;grid-template-columns:minmax(0,1fr)}
      h3,p,pre{margin:0}h3{font-weight:650}small{opacity:.8;font-size:12px}
      pre{font:12px/1.5 monospace;white-space:pre-wrap;max-height:230px;overflow:auto}
      a{color:light-dark(#085a9e,#91caff);text-decoration:none}a:hover{text-decoration:underline}
      button,input,select{min-width:0;max-width:100%;padding:9px 12px;border:1px solid #8886;border-radius:12px;color:inherit;background:Canvas}
      button{cursor:pointer;background:light-dark(#e0edff,#203956);border:none;font-weight:550}
      button:hover,button:focus-visible{background:light-dark(#ccdeff,#33557a)}
      button:disabled{opacity:.6;cursor:wait}header button{font-size:13px}
      .row{display:flex;align-items:center;gap:8px;flex-wrap:wrap}
      .grid{display:grid;gap:8px;grid-template-columns:repeat(auto-fit,minmax(min(260px,100%),1fr))}
      iframe{border:0;width:100%;aspect-ratio:16/9}
      .item{border-top:1px solid #8884;padding-top:10px;display:grid;gap:6px;grid-template-columns:minmax(0,1fr)}
    `);
    root.adoptedStyleSheets = [style];
    const main = el('main');
    const box = el(dock ? 'section' : 'dialog', { 'aria-label': title },
      el('header', {}, title, button('Fermer', close)), main);
    root.append(box);
    document.documentElement.append(host);
    if (!dock) {
      box.addEventListener('cancel', close);
      box.showModal();
    }
    return main;
  }

  // Un chemin stable si le site donne un identifiant, sinon une position dans le document.
  function selector(node) {
    const parts = [];
    while (node && node !== document.documentElement) {
      if (node.id && document.getElementById(node.id) === node) {
        parts.unshift('#' + CSS.escape(node.id));
        break;
      }
      const tag = node.localName;
      const test = node.getAttribute('data-testid');
      const named = test && tag + '[data-testid="' + CSS.escape(test) + '"]';
      if (named && document.querySelectorAll(named).length === 1) {
        parts.unshift(named);
        break;
      }
      let i = 1;
      for (let prev = node.previousElementSibling; prev; prev = prev.previousElementSibling) {
        if (prev.localName === tag) i++;
      }
      parts.unshift(tag + ':nth-of-type(' + i + ')');
      node = node.parentElement;
    }
    return parts.join(' > ');
  }
  function pick(message = 'Cliquez sur un élément · Échap pour annuler') {
    close();
    cancel?.();
    toast(message);
    return new Promise(resolve => {
      let selected;
      const style = titan.css('[data-tf-pick]{outline:3px solid #398bff!important;outline-offset:2px!important;cursor:crosshair!important}');
      const mark = node => {
        selected?.removeAttribute('data-tf-pick');
        selected = node;
        selected?.setAttribute('data-tf-pick', '');
      };
      const move = event => mark(event.target);
      const click = event => {
        event.preventDefault();
        event.stopImmediatePropagation();
        const node = event.shiftKey ? event.target.parentElement : event.target;
        finish(node && !node.matches('body,html,input,textarea,[contenteditable]') ? node : null);
      };
      const key = event => { if (event.key === 'Escape') finish(null); };
      function finish(node) {
        mark(null);
        style.remove();
        cancel = null;
        window.removeEventListener('pointerover', move, true);
        window.removeEventListener('click', click, true);
        window.removeEventListener('keydown', key, true);
        resolve(node);
      }
      cancel = () => finish(null);
      window.addEventListener('pointerover', move, true);
      window.addEventListener('click', click, true);
      window.addEventListener('keydown', key, true);
    });
  }

  // Une seule lecture à la fois, y compris si l'onglet passe en arrière-plan.
  function watch(fn, ms = 3000) {
    let busy = false;
    async function read() {
      if (busy) return;
      busy = true;
      try { await fn(); } catch (error) { titan.log(error); }
      finally { busy = false; }
    }
    read();
    const timer = setInterval(read, ms);
    const off = titan.onNavigate(read);
    return () => { clearInterval(timer); off(); };
  }

  // Ne pas conserver dans les clés les paramètres ou jetons d'une URL.
  function pageKey() {
    const url = new URL(location.href);
    for (const key of [...url.searchParams.keys()]) if (/^(utm_|fbclid|gclid)/i.test(key)) url.searchParams.delete(key);
    if (!url.hash.startsWith('#/')) url.hash = '';
    return digest(url.href);
  }
  const link = (text, href) => el('a', { text, href, target: '_blank', rel: 'noopener noreferrer' });
  // Prix réellement observés sur la fiche. Une série par produit et devise.
  async function priceBook(key, price, title, offer, path) {
    const dataKey = 'prices:' + key + ':' + price.unit;
    const data = await titan.storage.get(dataKey) || { points:[], limit:null };
    const points = data.points;
    const show = value => value.toLocaleString('fr-FR',{minimumFractionDigits:2}) + ' ' + price.unit;
    const previous = points.at(-1)?.value;
    if (previous !== price.value) {
      if (previous != null && previous > price.value && (data.limit == null || price.value <= data.limit)) {
        toast('Baisse sur ' + location.hostname + ' · ' + show(previous) + ' → ' + show(price.value));
      }
      points.push({ value: price.value, at: Date.now() });
      if (points.length > 100) points.shift();
      await titan.storage.set(dataKey, data);
    }
    const best = Math.min(...points.map(p => p.value));
    const earlier = points.slice(0, -1).filter(p => p.at >= Date.now() - 30 * 86400000);
    const priorLow = Math.min(...earlier.map(p => p.value));
    const reached = data.limit != null && price.value <= data.limit;
    const trend = (hit, alert = false) => {
      const recent = points.slice(-24);
      const graph = drawing.chart(recent.map(p=>p.value));
      live({label:(hit ? 'Seuil atteint · ' : '') + show(price.value), title:document.title,
        subtitle:'Minimum observé · ' + show(best),
        body:(recent.length > 1 ? recent.length+' relevés' : 'Premier relevé') + ' · '+location.hostname,
        follow:path ? {path, unit:price.unit, limit:data.limit, values:recent.map(p=>p.value)} : null,
        graph, icon:[[0,0,100,100,30,'183958'],[19,55,15,28,5,'86bdff'],[42,37,15,46,5,'86bdff'],[65,16,15,67,5,'47dfa3']], alert});
    };
    trend(reached, reached && previous > price.value);
    if (!title) return;
    const main = panel(titan.name);
    const input = el('input', { type:'number', step:'0.01', min:0, placeholder:'Seuil facultatif', 'aria-label':'Seuil de prix' });
    input.value = data.limit ?? '';
    main.append(el('h3',{text:title}), show(price.value) + ' · Minimum observé ' + show(best));
    if (offer > price.value) {
      const notice = earlier.length ? (offer > priorLow ?
        'Prix barré supérieur à un prix déjà vu ces 30 derniers jours (' + show(priorLow) + '). Vérifiez la remise.' :
        'Aucun prix inférieur au prix barré dans les observations précédentes sur 30 jours.') :
        'Historique insuffisant pour vérifier le prix barré.';
      main.append(el('p',{text:notice}));
    }
    main.append(el('small',{text:'Alerte à chaque baisse ou uniquement sous le seuil choisi.'}), input,
      button('Enregistrer le seuil',async () => {
        if (!input.reportValidity()) return;
        const latest = await titan.storage.get(dataKey) || data;
        latest.limit = input.value === '' ? null : input.valueAsNumber;
        await titan.storage.set(dataKey, latest);
        data.limit = latest.limit;
        const hit = latest.limit != null && price.value <= latest.limit;
        trend(hit);
        close();
      }),
      link('Comparer sur Google Shopping', 'https://www.google.com/search?tbm=shop&q=' + encodeURIComponent(title)),
      link('Comparer sur idealo', 'https://www.idealo.fr/prix/MainSearchProductCategory.html?q=' + encodeURIComponent(title)),
      el('h3',{text:'Historique local'}),
      ...[...points].reverse().map(p => el('div',{class:'item',text:new Date(p.at).toLocaleString('fr-FR') + ' · ' + show(p.value)})),
      button('Effacer cet historique', async () => { await titan.storage.remove(dataKey); close(); }));
  }
  return { el, link, status, live, watch, button, panel, close, pick, selector, pageKey, digest, amount, priceBook,
    ...drawing };
}

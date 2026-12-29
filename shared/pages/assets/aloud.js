// Lecture à voix haute de TitanFox sur ordinateur, avec les voix du moteur
// (`speechSynthesis`). La barre est dessinée par TitanFox, qui appelle les
// fonctions rendues ici ; ce script l'informe par `window.ipc`.
//
// Fourni par `shared/pages/src/aloud.rs`, après `reader.js` : le texte vient de
// l'article extrait par le mode lecture, ou à défaut du contenu de la page.
const tfAloud = (() => {
  // Au-delà, une voix de Chromium peut s'arrêter en route.
  const LONGEST = 240;
  const BLOCKS = new Set(('address article aside blockquote body caption dd details div dl dt fieldset figcaption figure footer form h1 h2 h3 h4 h5 h6 ' +
    'header hr li main nav ol p pre section summary table td th tr ul').split(' '));
  const SILENT = new Set('script style noscript template button select textarea input svg math video audio iframe object rp rt'.split(' '));
  const FURNITURE = 'nav, header, footer, aside, [role="navigation"], [role="banner"], [role="contentinfo"], [role="complementary"], [aria-hidden="true"], [hidden]';
  const HIGHLIGHT = 'titanfox-voix';

  let on = null;
  const synth = () => window.speechSynthesis;
  const available = () => 'speechSynthesis' in window && typeof SpeechSynthesisUtterance === 'function';

  function post(message) {
    if (!on) return;
    try { window.ipc.postMessage('__tf_reader:' + on.token + ':' + JSON.stringify(message)); } catch (_) {}
  }

  // --- Phrases --------------------------------------------------------------

  /** Textes à lire, bloc par bloc : morceaux de nœuds et leur place. */
  function blocks(root, live) {
    const out = [];
    let block = null;
    const walk = (node, owner) => {
      if (node.nodeType === 3) {
        if (!node.nodeValue.trim() && (!block || block.owner !== owner)) return;
        if (!block || block.owner !== owner) out.push((block = { owner, text: '', parts: [] }));
        block.parts.push({ node, start: block.text.length });
        block.text += node.nodeValue;
        return;
      }
      if (node.nodeType !== 1 && node.nodeType !== 11) return;
      const name = node.localName;
      if (SILENT.has(name) || (node.classList && node.classList.contains('meta'))) return;
      // Appel de note : « [3] » ne se lit pas.
      if (name === 'sup' && /^[\s[\](]*\d+[\s\])]*$/.test(node.textContent)) return;
      if (live && node !== root && (node.matches(FURNITURE) || (node.checkVisibility && !node.checkVisibility()))) return;
      const own = BLOCKS.has(name);
      if (own) block = null;
      for (const child of node.childNodes) walk(child, own ? node : owner);
      if (own || name === 'br') block = null;
    };
    walk(root, root);
    return out.filter((item) => /[\p{L}\p{N}]/u.test(item.text));
  }

  /** Fins de phrase d'un texte, puis des trop longues, à la ponctuation ou à une espace. */
  function cuts(text, lang) {
    let ends = [];
    try {
      for (const part of new Intl.Segmenter(lang || undefined, { granularity: 'sentence' }).segment(text)) ends.push(part.index + part.segment.length);
    } catch (_) {
      ends = [...text.matchAll(/[.!?…。！？]+["»”’)\]]*\s+/g)].map((match) => match.index + match[0].length);
      ends.push(text.length);
    }
    const out = [];
    let from = 0;
    for (const end of ends) {
      while (end - from > LONGEST) {
        const window = text.slice(from, from + LONGEST);
        const soft = Math.max(window.lastIndexOf(', '), window.lastIndexOf('; '), window.lastIndexOf(': '));
        const at = soft > LONGEST / 3 ? soft + 1 : window.lastIndexOf(' ') + 1 || LONGEST;
        out.push([from, from + at]);
        from += at;
      }
      out.push([from, end]);
      from = end;
    }
    return out;
  }

  function sentences(source) {
    const out = [];
    for (const block of blocks(source.root, source.live)) {
      for (const [start, end] of cuts(block.text, source.lang)) {
        const text = block.text.slice(start, end).replace(/\s+/g, ' ').trim();
        if (/[\p{L}\p{N}]/u.test(text)) out.push({ text, block, start, end });
      }
    }
    return out;
  }

  /** L'article du mode lecture ; sinon le contenu de la page. */
  function source() {
    const reader = window.__tfReader;
    const article = reader && reader.article ? reader.article() : null;
    if (article) return { ...article, live: false };
    const root = document.querySelector('main, [role="main"], article') || document.body;
    return { root, lang: document.documentElement.lang || '', shown: false, live: true };
  }

  // --- Voix -----------------------------------------------------------------

  const family = (lang) => String(lang || '').replace('_', '-').split('-')[0].toLowerCase();

  /** Voix de la langue de la page ; toutes, s'il n'y en a aucune. */
  function voicesFor(lang) {
    const all = synth().getVoices();
    const own = all.filter((voice) => family(voice.lang) === family(lang));
    return own.length ? own : all;
  }

  function pick() {
    const voices = voicesFor(on.lang);
    const same = (voice) => family(voice.lang) === family(on.lang);
    return voices.find((voice) => voice.voiceURI === on.chosen)
      || voices.find((voice) => voice.default && same(voice))
      || voices.find((voice) => voice.localService && voice.lang.replace('_', '-').toLowerCase() === on.lang.toLowerCase())
      || voices.find(same)
      || null;
  }

  function tellVoices() {
    const voices = voicesFor(on.lang).slice(0, 200).map((voice) => ({ id: voice.voiceURI, name: voice.name, lang: voice.lang }));
    const used = pick();
    post({ voices: { lang: family(on.lang), voices, used: used ? used.voiceURI : '' } });
    return voices.length;
  }

  // --- Lecture --------------------------------------------------------------

  function mark(sentence) {
    if (on.marked) on.marked.classList.remove('spoken');
    on.marked = null;
    if (window.CSS && CSS.highlights) CSS.highlights.delete(HIGHLIGHT);
    if (!sentence || !on.shown) return;
    const place = (at, end) => {
      const part = sentence.block.parts.findLast((part) => (end ? part.start < at : part.start <= at));
      return [part.node, Math.min(at - part.start, part.node.nodeValue.length)];
    };
    const range = document.createRange();
    range.setStart(...place(sentence.start, false));
    range.setEnd(...place(sentence.end, true));
    if (window.CSS && CSS.highlights && typeof Highlight === 'function') CSS.highlights.set(HIGHLIGHT, new Highlight(range));
    else (on.marked = sentence.block.owner).classList.add('spoken');
    const box = range.getBoundingClientRect();
    if (box.height && (box.top < 60 || box.bottom > innerHeight - 90)) sentence.block.owner.scrollIntoView({ block: 'center' });
  }

  /** Fait taire la voix ; ce qu'elle disait ne fera plus avancer la lecture. */
  function hush() {
    on.turn++;
    clearTimeout(on.watch);
    synth().cancel();
  }

  function tell() {
    post({ progress: { at: on.at, count: on.sentences.length, playing: on.playing } });
    const reader = window.__tfReader;
    if (reader && reader.speaking) reader.speaking(on.playing);
  }

  function say() {
    hush();
    const turn = on.turn;
    const sentence = on.sentences[on.at];
    if (!sentence) return finish({ ended: true });
    on.playing = true;
    mark(sentence);
    tell();
    // `on.said` la garde en vie : Chromium oublie sinon de signaler la fin.
    const said = (on.said = new SpeechSynthesisUtterance(sentence.text));
    const voice = pick();
    if (voice) said.voice = voice;
    said.lang = voice ? voice.lang : on.lang;
    said.rate = on.rate;
    const next = () => {
      if (!on || on.turn !== turn) return;
      on.at++;
      say();
    };
    said.onend = next;
    said.onerror = (event) => {
      if (on && on.turn === turn) finish({ failed: String(event.error || '') });
    };
    // Fin jamais annoncée par certaines voix : on n'attend pas indéfiniment.
    on.watch = setTimeout(function late() {
      if (!on || on.turn !== turn) return;
      if (synth().speaking) on.watch = setTimeout(late, 2000);
      else next();
    }, 4000 + (sentence.text.length * 150) / on.rate);
    synth().speak(said);
  }

  function finish(message) {
    if (!on) return;
    hush();
    mark(null);
    on.playing = false;
    const reader = window.__tfReader;
    if (reader && reader.speaking) reader.speaking(false);
    post(message);
    synth().removeEventListener('voiceschanged', on.changed);
    removeEventListener('pagehide', on.leaving);
    on = null;
  }

  function load() {
    const from = source();
    on.sentences = sentences(from);
    on.shown = from.shown;
    on.lang = from.lang || document.documentElement.lang || navigator.language || '';
  }

  return {
    async start(options) {
      if (on) finish({ ended: true });
      const mine = (on = { token: options.token, rate: options.rate, chosen: '', at: 0, turn: 0, playing: false, shown: false, marked: null, sentences: [], lang: '' });
      const refuse = (reason) => { post({ refused: reason }); on = null; };
      if (!available()) return refuse('voix');
      load();
      if (!on.sentences.length) return refuse('texte');
      on.chosen = options.voices[family(on.lang)] || '';
      on.changed = () => { if (on === mine) tellVoices(); };
      on.leaving = () => finish({ ended: true });
      addEventListener('pagehide', on.leaving);
      synth().addEventListener('voiceschanged', on.changed);
      // Les voix arrivent un peu après la première question.
      for (let i = 0; i < 15 && !synth().getVoices().length; i++) await new Promise((done) => setTimeout(done, 100));
      if (on !== mine) return;
      if (!tellVoices()) return finish({ refused: 'voix' });
      say();
    },
    stop: () => finish({ ended: true }),
    toggle() {
      if (!on) return;
      if (!on.playing) return say();
      // La pause du moteur est peu fiable (voix en ligne) : la phrase est
      // arrêtée, et reprendra à son début.
      hush();
      on.playing = false;
      tell();
    },
    move(step) {
      if (!on) return;
      on.at = Math.min(on.sentences.length - 1, Math.max(0, on.at + step));
      if (on.playing) return say();
      mark(on.sentences[on.at]);
      tell();
    },
    rate(rate) {
      if (!on) return;
      on.rate = rate;
      if (on.playing) say();
    },
    voice(id) {
      if (!on) return;
      on.chosen = id;
      tellVoices();
      if (on.playing) say();
    },
    /** Le mode lecture vient de s'ouvrir : même phrase, à surligner dans la vue. */
    refresh() {
      if (!on) return;
      const { at, sentences: [...old] } = on;
      load();
      const text = old[at] && old[at].text;
      const same = on.sentences.map((sentence, i) => [Math.abs(i - at), i]).filter(([, i]) => on.sentences[i].text === text).sort((a, b) => a[0] - b[0])[0];
      on.at = same ? same[1] : 0;
      if (!same && on.playing) return say();
      mark(on.sentences[on.at]);
      tell();
    },
    active: () => !!on,
  };
})();

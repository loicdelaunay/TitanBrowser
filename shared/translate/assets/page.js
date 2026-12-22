// Traduction de la page, côté page : ramasse les textes (d'abord ceux à
// l'écran, les autres quand on s'en approche), les envoie par lots au shell et
// pose les traductions en gardant les éléments de la page (liens, gras,
// images) et leurs gestionnaires. Rien n'est écrit en HTML dans la page : ses
// politiques de sécurité (CSP, Trusted Types) ne gênent pas, et une traduction
// ne peut pas y ajouter d'élément.
//
// Un texte à traduire (« unité ») est une suite de nœuds voisins, textes et
// éléments en ligne, entre deux blocs : la phrase reste entière.
(() => {
  if (window.__tfTraduction) return;
  const PREFIXE = '__tf_translate:';
  const LOT_TEXTES = 24, LOT_SIGNES = 1200, PREMIER_LOT = 500, EN_VOL = 2;
  /** Reprises d'un même élément en dix secondes : au-delà, la page se bat avec la traduction. */
  const REPRISES = 40;

  const EXCLUS = new Set(('SCRIPT STYLE NOSCRIPT TEMPLATE CODE PRE KBD SAMP VAR TEXTAREA INPUT SELECT OPTION DATALIST SVG MATH IFRAME FRAME '
    + 'OBJECT EMBED VIDEO AUDIO CANVAS PICTURE IMG PROGRESS METER HR WBR BR HEAD TITLE LINK META MAP AREA').split(' '));
  const EN_LIGNE = new Set('A ABBR ACRONYM B BDI BDO BIG CITE DATA DEL DFN EM FONT I INS LABEL MARK Q S SMALL SPAN STRIKE STRONG SUB SUP TIME TT U'.split(' '));
  const ATTRIBUTS = ['placeholder', 'title', 'alt', 'aria-label'];
  /** Retour à la ligne d'un texte `white-space: pre-wrap`, parmi les éléments d'une unité. */
  const SAUT = '\n';
  const LETTRE = /\p{L}/u;
  const ADRESSE = /^(https?:\/\/|www\.|[@#])\S*$|^\S+@\S+\.\S+$/;
  const DROITE_A_GAUCHE = new Set(['ar', 'fa', 'he', 'ug', 'ur']);

  /** Traductions connues, par texte source : retour instantané, et rien à redemander. */
  const connues = new Map();
  let options = null, actif = false, serie = 0;
  let unites = new Set(), deNoeud = new WeakMap(), deParent = new Map(), deAttribut = new WeakMap();
  let vus = new WeakSet(), reprises = new WeakMap(), racines = new Set(), cibles = new Map();
  let urgentes = new Set(), proches = new Set(), attente = new Map(), enVol = new Map();
  let faites = 0, premier = true, prevu = false, langue = null, direction = new Map();
  let observateur = null, vigie = null, titrePose = null;
  /** Reprise en cours : les écritures observées sont les nôtres. */
  let occupe = false;

  const envoyer = (message) => { try { window.ipc.postMessage(PREFIXE + JSON.stringify(message)); } catch (_) {} };
  const base = (code) => String(code || '').toLowerCase().split(/[-_]/)[0];
  const proteger = (texte) => texte.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  const ENTITES = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: '\u00a0' };
  const liberer = (texte) => texte.replace(/&(?:#(\d+)|#x([0-9a-f]+)|([a-z]+));/gi, (tout, dix, seize, nom) =>
    dix ? String.fromCodePoint(+dix) : seize ? String.fromCodePoint(parseInt(seize, 16)) : ENTITES[nom.toLowerCase()] ?? tout);
  const affichage = (element) => getComputedStyle(element).display;

  // --- Ce qui se traduit ---

  /** L'élément garde-t-il son texte d'origine ? */
  function exclu(element) {
    if (EXCLUS.has(element.tagName.toUpperCase())) return true;
    if (element === document.documentElement || element === document.body) return false;
    if (element.getAttribute('translate') === 'no' || element.isContentEditable) return true;
    const classes = element.getAttribute('class');
    // Icônes écrites avec une police : leur « texte » est le nom du dessin.
    if (classes && /(^|\s)notranslate(\s|$)|material-(icons|symbols)|google-symbols/.test(classes)) return true;
    // Passage annoncé dans une autre langue (choix de la langue, citation).
    const autre = element.getAttribute('lang');
    return !!autre && base(autre) !== base(options.de);
  }

  /** Élément entièrement en ligne : il reste dans sa phrase. */
  function enLigne(element) {
    if (!EN_LIGNE.has(element.tagName) || element.shadowRoot) return false;
    const forme = affichage(element);
    if (forme !== 'inline' && forme !== 'inline-block' && forme !== 'contents') return false;
    for (const enfant of element.children) if (!opaque(enfant) && (exclu(enfant) || !enLigne(enfant))) return false;
    return true;
  }

  /** Élément gardé tel quel au milieu d'une phrase (image, code, champ, retour à la ligne). */
  function opaque(element) {
    if (element.tagName === 'BR' || element.tagName === 'WBR') return true;
    return exclu(element) && /^(inline|none|contents)/.test(affichage(element));
  }

  /** Élément opaque court qui se lit dans la phrase (`git status`) : envoyé dans un `<code>`, que le moteur rend tel quel. */
  function mot(element) {
    const texte = element.textContent.trim();
    return !!texte && texte.length <= 60 && !element.firstElementChild && !/^(SCRIPT|STYLE|NOSCRIPT|TEMPLATE|TEXTAREA|SELECT|OPTION)$/.test(element.tagName) && affichage(element) !== 'none';
  }

  function parcourir(parent) {
    const estElement = parent.nodeType === 1;
    if (estElement && exclu(parent)) return;
    vus.add(parent);
    if (estElement && parent.shadowRoot) racine(parent.shadowRoot);
    let suite = [];
    const finir = () => { if (suite.length) grouper(parent, suite); suite = []; };
    for (const enfant of [...parent.childNodes]) {
      // Les commentaires, repères des cadres d'application (React, Vue, Lit), ne coupent pas une phrase.
      if (enfant.nodeType === 3 || enfant.nodeType === 8) suite.push(enfant);
      else if (enfant.nodeType !== 1) finir();
      else if (opaque(enfant) || (!exclu(enfant) && enLigne(enfant))) suite.push(enfant);
      else { finir(); if (!vus.has(enfant)) parcourir(enfant); }
    }
    finir();
  }

  function grouper(parent, suite) {
    // Ni espaces ni éléments opaques aux bords : rien à y traduire.
    const vide = (noeud) => noeud.nodeType === 8 || (noeud.nodeType === 3 ? !noeud.nodeValue.trim() : opaque(noeud) && !mot(noeud));
    while (suite.length && vide(suite[0])) suite.shift();
    while (suite.length && vide(suite[suite.length - 1])) suite.pop();
    if (!suite.length) return;
    // Aucun texte propre (menu de liens) : chaque élément est une phrase à lui.
    if (!suite.some((noeud) => noeud.nodeType === 3 && LETTRE.test(noeud.nodeValue))) {
      for (const noeud of suite) if (noeud.nodeType === 1 && !opaque(noeud) && !vus.has(noeud)) parcourir(noeud);
      return;
    }
    const connue = suite.map((noeud) => deNoeud.get(noeud)).find(Boolean);
    if (connue && connue.noeuds.length === suite.length && connue.noeuds.every((noeud, i) => noeud === suite[i])) return;
    const unite = { parent, noeuds: suite, elements: [], origine: null, crees: [], posee: false };
    unite.source = serialiser(suite, unite).trim();
    if (!/\p{L}.*\p{L}/su.test(unite.source.replace(/<[^>]*>/g, '')) || ADRESSE.test(unite.source)) return;
    let deCeParent = deParent.get(parent);
    if (!deCeParent) deParent.set(parent, deCeParent = new Set());
    deCeParent.add(unite);
    inscrire(unite, parent.nodeType === 1 ? parent : parent.host);
  }

  /** Texte de l'unité, ses éléments réduits à un numéro. */
  function serialiser(noeuds, unite) {
    let html = '';
    for (const noeud of noeuds) {
      deNoeud.set(noeud, unite);
      if (noeud.nodeType === 3) {
        // Retours à la ligne qui se voient (commentaires, messages) : gardés à leur place.
        const visibles = noeud.nodeValue.trim().includes('\n') && noeud.parentElement && /^(pre|break)/.test(getComputedStyle(noeud.parentElement).whiteSpace);
        const morceaux = visibles ? noeud.nodeValue.split('\n') : [noeud.nodeValue];
        html += morceaux.map((texte) => proteger(texte.replace(/\s+/g, ' '))).reduce((avant, texte) => `${avant}<br i="${unite.elements.push(SAUT) - 1}">${texte}`);
        continue;
      }
      if (noeud.nodeType !== 1) continue;
      const numero = unite.elements.push(noeud) - 1;
      if (noeud.tagName === 'BR') html += `<br i="${numero}">`;
      else if (opaque(noeud)) html += mot(noeud) ? `<code i="${numero}">${proteger(noeud.textContent)}</code>` : `<img i="${numero}">`;
      else html += `<span i="${numero}">${serialiser(noeud.childNodes, unite)}</span>`;
    }
    return html;
  }

  function attributs(parent) {
    const choix = ATTRIBUTS.map((nom) => `[${nom}]`).join();
    const elements = [...parent.querySelectorAll(choix)];
    if (parent.nodeType === 1 && parent.matches(choix)) elements.push(parent);
    for (const element of elements) {
      if (element.closest('[translate="no"], .notranslate')) continue;
      for (const nom of ATTRIBUTS) {
        const valeur = element.getAttribute(nom);
        if (!valeur || valeur.length > 600 || !LETTRE.test(valeur) || ADRESSE.test(valeur.trim())) continue;
        const deja = deAttribut.get(element) || {};
        if (deja[nom]) continue;
        const unite = { element, attribut: nom, valeur, source: proteger(valeur.replace(/\s+/g, ' ').trim()), posee: false };
        deja[nom] = unite;
        deAttribut.set(element, deja);
        inscrire(unite, element);
      }
    }
  }

  function titre() {
    const element = document.querySelector('head > title');
    if (!element || !LETTRE.test(element.textContent)) return;
    const unite = { titre: true, element, valeur: element.textContent, source: proteger(document.title), posee: false };
    unites.add(unite);
    if (!deCache(unite)) { urgentes.add(unite); planifier(); }
  }

  /** Nouvelle unité : posée tout de suite si sa traduction est connue, sinon demandée en approchant. */
  function inscrire(unite, element) {
    unites.add(unite);
    if (deCache(unite)) return;
    // Un élément sans boîte n'est jamais « à l'écran » : on surveille celui qui le contient.
    while (element && affichage(element) === 'contents') element = element.parentElement || (element.getRootNode().host ?? null);
    if (!element) return;
    unite.cible = element;
    let deCible = cibles.get(element);
    if (!deCible) { cibles.set(element, deCible = new Set()); vigie.observe(element); }
    deCible.add(unite);
  }

  function deCache(unite) {
    const traduite = connues.get(unite.source);
    if (traduite === undefined) return false;
    poser(unite, traduite);
    return true;
  }

  function racine(noeud) {
    if (racines.has(noeud)) return;
    racines.add(noeud);
    observateur.observe(noeud, { childList: true, characterData: true, subtree: true, attributes: true, attributeFilter: ATTRIBUTS });
    if (noeud === document.documentElement) return;
    parcourir(noeud);
    attributs(noeud);
  }

  // --- Demandes, par lots ---

  function enVue(entrees) {
    for (const entree of entrees) {
      if (!entree.isIntersecting) continue;
      const deCible = cibles.get(entree.target);
      vigie.unobserve(entree.target);
      cibles.delete(entree.target);
      const { top, bottom } = entree.boundingClientRect;
      const file = bottom > 0 && top < innerHeight ? urgentes : proches;
      for (const unite of deCible || []) if (unites.has(unite) && !deCache(unite)) file.add(unite);
    }
    planifier();
  }

  function planifier() {
    if (prevu || !actif) return;
    prevu = true;
    queueMicrotask(() => { prevu = false; demander(); });
  }

  function demander() {
    while (actif && enVol.size < EN_VOL && urgentes.size + proches.size) {
      const textes = [];
      let signes = 0;
      const limite = premier ? PREMIER_LOT : LOT_SIGNES;
      remplir: for (const file of [urgentes, proches]) {
        for (const unite of file) {
          if (textes.length && (textes.length >= LOT_TEXTES || signes + unite.source.length > limite)) break remplir;
          file.delete(unite);
          if (!unites.has(unite) || deCache(unite)) continue;
          const memes = attente.get(unite.source);
          if (memes) { memes.push(unite); continue; }
          attente.set(unite.source, [unite]);
          textes.push(unite.source);
          signes += unite.source.length;
        }
      }
      if (!textes.length) break;
      premier = false;
      const lot = ++serie;
      enVol.set(lot, { textes, quand: Date.now() });
      envoyer({ type: 'lot', page: options.page, lot, textes });
    }
    etat();
  }

  function resultat({ page, lot, textes, erreur }) {
    if (!options || page !== options.page || !enVol.has(lot)) return;
    const sources = enVol.get(lot).textes;
    enVol.delete(lot);
    changements(observateur.takeRecords());
    sources.forEach((source, i) => {
      const memes = attente.get(source) || [];
      attente.delete(source);
      if (erreur || typeof textes[i] !== 'string') return;
      if (connues.size > 20000) connues.clear();
      connues.set(source, textes[i]);
      faites++;
      if (actif) for (const unite of memes) if (unites.has(unite)) poser(unite, textes[i]);
    });
    if (erreur) return void envoyer({ type: 'erreur', page: options.page });
    planifier();
    etat();
  }

  /** Onglet de retour à l'écran : la réponse arrivée pendant qu'il dormait est perdue, on la redemande. */
  function reveil() {
    if (document.visibilityState !== 'visible') return;
    for (const [lot, { textes, quand }] of enVol) {
      if (Date.now() - quand < 4000) continue;
      enVol.delete(lot);
      for (const source of textes) {
        for (const unite of attente.get(source) || []) urgentes.add(unite);
        attente.delete(source);
      }
    }
    planifier();
  }

  let dernierEtat = '';
  function etat() {
    const reste = urgentes.size + proches.size + [...enVol.values()].reduce((n, { textes }) => n + textes.length, 0);
    const message = { type: 'etat', page: options.page, faites, reste, repos: !reste };
    const cle = `${faites}/${reste}`;
    if (cle === dernierEtat) return;
    dernierEtat = cle;
    envoyer(message);
  }

  // --- Pose et retour à l'original ---

  /** Écriture dans la page sans que l'observateur la prenne pour un changement de la page. */
  function sansBruit(ecrire) {
    if (!occupe) changements(observateur.takeRecords());
    try { ecrire(); } finally { observateur.takeRecords(); }
  }

  function analyser(html) {
    const racine = { enfants: [] };
    const pile = [racine];
    for (const [tout, fin, , numero] of html.matchAll(/<(\/?)([a-z]+)(?:\s+i="(\d+)")?[^>]*>|[^<]+/gi)) {
      const haut = pile[pile.length - 1];
      if (tout[0] !== '<') haut.enfants.push(liberer(tout).replace(/ {2,}/g, ' '));
      else if (fin) { if (pile.length > 1) pile.pop(); }
      else if (numero !== undefined) {
        const noeud = { numero: +numero, enfants: [] };
        haut.enfants.push(noeud);
        if (/^<(span|code)/i.test(tout)) pile.push(noeud);
      }
    }
    return racine.enfants;
  }

  function poser(unite, html) {
    sansBruit(() => {
      if (!unites.has(unite)) return;
      if (unite.titre || unite.attribut) unite.posee = true;
      if (unite.titre) { unite.element.textContent = liberer(html.replace(/<[^>]*>/g, '')); titrePose = document.title; }
      else if (unite.attribut) unite.element.setAttribute(unite.attribut, liberer(html.replace(/<[^>]*>/g, '')));
      else {
        const { parent, noeuds } = unite;
        if (!parent.isConnected || noeuds.some((noeud) => noeud.parentNode !== parent)) return oublier(unite);
        unite.posee = true;
        unite.origine = new Map();
        retenir(noeuds, unite.origine);
        const premierTexte = /^\s*/.exec(noeuds[0].nodeType === 3 ? noeuds[0].nodeValue : '')[0];
        const dernier = noeuds[noeuds.length - 1];
        const dernierTexte = /\s*$/.exec(dernier.nodeType === 3 ? dernier.nodeValue : '')[0];
        const arbre = espacer(analyser(html.trim()), unite);
        if (premierTexte) arbre.unshift(premierTexte);
        if (dernierTexte) arbre.push(dernierTexte);
        ranger(parent, noeuds, fondre(arbre), unite, new Set());
        orienter(parent);
      }
    });
  }

  /** Le moteur mange parfois l'espace à côté d'une image ou d'un code : remis s'il y était. */
  function espacer(enfants, unite) {
    const sortie = [];
    enfants.forEach((enfant, i) => {
      const element = typeof enfant === 'object' && unite.elements[enfant.numero];
      if (element === SAUT) return void sortie.push(SAUT);
      if (!element || element.tagName === 'BR' || !opaque(element)) {
        if (element) enfant.enfants = espacer(enfant.enfants, unite);
        return void sortie.push(enfant);
      }
      const colle = (noeud, sens) => noeud && (noeud.nodeType !== 3 || !(sens < 0 ? /\s$/ : /^\s/).test(noeud.nodeValue));
      const avant = sortie[sortie.length - 1], apres = enfants[i + 1];
      const nu = (texte, bord) => typeof texte !== 'string' || bord.test(texte);
      if (sortie.length && element.previousSibling && !colle(element.previousSibling, -1) && nu(avant, /[\p{L}\p{N}.,;:!?)»”]$/u)) sortie.push(' ');
      sortie.push(enfant);
      if (apres !== undefined && element.nextSibling && !colle(element.nextSibling, 1) && nu(apres, /^[\p{L}\p{N}(«“]/u)) sortie.push(' ');
    });
    return sortie;
  }

  /** Textes voisins réunis en un seul. */
  function fondre(enfants) {
    const sortie = [];
    for (const enfant of enfants) {
      const avant = sortie.length - 1;
      if (typeof enfant === 'string' && typeof sortie[avant] === 'string') sortie[avant] += enfant;
      else sortie.push(enfant);
    }
    return sortie;
  }

  function retenir(noeuds, origine) {
    for (const noeud of noeuds) {
      if (noeud.nodeType === 3) origine.set(noeud, noeud.nodeValue);
      else if (noeud.nodeType === 1 && !opaque(noeud)) {
        const enfants = [...noeud.childNodes];
        origine.set(noeud, enfants);
        retenir(enfants, origine);
      }
    }
  }

  /**
   * Range la traduction parmi les nœuds `presents` de `parent`. Un élément de
   * la page ne change jamais de parent et n'est jamais retiré : les scripts
   * de la page (React, Vue…) retrouvent les leurs.
   */
  function ranger(parent, presents, enfants, unite, pris) {
    const textes = presents.filter((noeud) => noeud.nodeType === 3);
    const voulus = [];
    for (const enfant of enfants) {
      if (typeof enfant === 'string') {
        let noeud = textes.shift();
        if (noeud) { if (noeud.nodeValue !== enfant) noeud.nodeValue = enfant; }
        else unite.crees.push(noeud = document.createTextNode(enfant));
        voulus.push(noeud);
        continue;
      }
      const element = unite.elements[enfant.numero];
      if (!element) continue;
      const sien = fondre(enfant.enfants);
      if (!pris.has(element) && element.parentNode === parent) {
        pris.add(element);
        voulus.push(element);
        if (!opaque(element)) ranger(element, [...element.childNodes], sien, unite, pris);
      } else if (sien.length && !opaque(element)) {
        // Élément coupé en deux par la traduction (« le chat <b>noir</b> qui <b>dort</b> »).
        const copie = element.cloneNode(false);
        copie.removeAttribute('id');
        unite.crees.push(copie);
        voulus.push(copie);
        ranger(copie, [], sien, unite, pris);
      }
    }
    for (const texte of textes) if (texte.nodeValue) texte.nodeValue = '';
    for (const noeud of presents) {
      if (noeud.nodeType !== 1 || pris.has(noeud)) continue;
      pris.add(noeud);
      // Élément que la traduction n'a pas repris : vidé si son texte est ailleurs, gardé sinon.
      if (!opaque(noeud)) ranger(noeud, [...noeud.childNodes], [], unite, pris);
    }
    const places = voulus.concat(presents.filter((noeud) => noeud.nodeType !== 8 && !voulus.includes(noeud)));
    // Un commentaire reste derrière le nœud qu'il suivait.
    presents.forEach((noeud, i) => { if (noeud.nodeType === 8) places.splice(i ? places.indexOf(presents[i - 1]) + 1 : 0, 0, noeud); });
    aligner(parent, presents[0] || null, places);
  }

  /** Met les nœuds dans l'ordre, sans toucher à ceux qui y sont déjà. */
  function aligner(parent, debut, voulus) {
    let place = debut;
    for (const noeud of voulus) {
      if (noeud === place) place = place.nextSibling;
      else parent.insertBefore(noeud, place);
    }
  }

  /** Sens de lecture du bloc, quand la traduction n'a pas celui de la langue d'origine. */
  function orienter(parent) {
    const droite = DROITE_A_GAUCHE.has(base(options.vers));
    if (parent.nodeType !== 1 || droite === DROITE_A_GAUCHE.has(base(options.de)) || direction.has(parent)) return;
    direction.set(parent, parent.getAttribute('dir'));
    parent.setAttribute('dir', droite ? 'rtl' : 'ltr');
  }

  /** Remet l'original d'une unité, sauf ce que la page a changé depuis. */
  function restaurer(unite, changes = null) {
    if (!unite.posee) return;
    unite.posee = false;
    if (unite.titre) { unite.element.textContent = unite.valeur; return; }
    if (unite.attribut) { unite.element.setAttribute(unite.attribut, unite.valeur); return; }
    for (const noeud of unite.crees) noeud.remove();
    unite.crees = [];
    for (const [noeud, valeur] of unite.origine) {
      if (noeud.nodeType === 3) { if (!(changes && changes.has(noeud)) && noeud.nodeValue !== valeur) noeud.nodeValue = valeur; }
      else remettre(noeud, valeur);
    }
    remettre(unite.parent, unite.noeuds);
  }

  /** Ordre d'origine des nœuds de la page encore dans `parent`. */
  function remettre(parent, noeuds) {
    const presents = noeuds.filter((noeud) => noeud.parentNode === parent);
    if (!presents.length) return;
    const ordre = [...parent.childNodes].filter((noeud) => presents.includes(noeud));
    aligner(parent, ordre[0], presents);
  }

  function oublier(unite, changes = null) {
    restaurer(unite, changes);
    unites.delete(unite);
    for (const noeud of unite.noeuds || []) deNoeud.delete(noeud);
    for (const element of unite.elements || []) { deNoeud.delete(element); for (const enfant of element.childNodes || []) deNoeud.delete(enfant); }
    deParent.get(unite.parent)?.delete(unite);
    if (unite.attribut) delete (deAttribut.get(unite.element) || {})[unite.attribut];
  }

  // --- La page change ---

  function changements(liste) {
    if (!liste.length || !actif || occupe) return;
    occupe = true;
    try { reprendre(liste); } finally { observateur.takeRecords(); occupe = false; }
  }

  function reprendre(liste) {
    const aRevoir = new Set(), attributsDe = new Set(), touchees = new Set(), changes = new Set();
    for (const { type, target, attributeName, addedNodes } of liste) {
      if (target.nodeName === 'TITLE' || target.parentNode?.nodeName === 'TITLE') { if (target.ownerSVGElement === undefined) aRevoir.add('titre'); continue; }
      if (type === 'attributes') {
        const unite = deAttribut.get(target)?.[attributeName];
        if (unite) { unite.posee = false; oublier(unite); }
        attributsDe.add(target);
        continue;
      }
      if (type === 'characterData') changes.add(target);
      const unite = deNoeud.get(target);
      if (unite) touchees.add(unite);
      else aRevoir.add(type === 'characterData' ? target.parentNode : target);
      if (type === 'childList') {
        for (const noeud of addedNodes) if (noeud.nodeType === 1) vus.delete(noeud);
      }
    }
    for (const unite of touchees) aRevoir.add(unite.parent);
    // Tout l'élément est relu depuis son original ; ce qui n'a pas changé est reposé aussitôt, sans se voir.
    for (const noeud of [...aRevoir]) for (const unite of deParent.get(noeud) || []) touchees.add(unite);
    for (const unite of touchees) oublier(unite, changes);
    const maintenant = Date.now();
    for (const noeud of aRevoir) {
      if (noeud === 'titre') {
        if (document.title === titrePose) continue;
        for (const unite of unites) if (unite.titre) unites.delete(unite);
        titre();
        continue;
      }
      if (!noeud || !noeud.isConnected || horsPortee(noeud)) continue;
      let suivi = reprises.get(noeud);
      if (!suivi || maintenant - suivi.debut > 10000) reprises.set(noeud, suivi = { debut: maintenant, fois: 0 });
      if (++suivi.fois > REPRISES) continue;
      vus.delete(noeud);
      parcourir(noeud);
      attributs(noeud);
    }
    for (const element of attributsDe) if (element.isConnected && !horsPortee(element.parentElement || element)) attributs(element);
    // Éléments retirés par la page : leurs unités ne servent plus.
    if (unites.size > 400) for (const unite of unites) if (!unite.titre && !(unite.parent || unite.element).isConnected) { unites.delete(unite); deParent.delete(unite.parent); }
  }

  function horsPortee(noeud) {
    for (let element = noeud.nodeType === 1 ? noeud : noeud.parentElement; element; element = element.parentElement) {
      if (element === document.head || exclu(element)) return true;
    }
    return false;
  }

  // --- Commandes du shell ---

  function traduire(nouvelles) {
    if (actif) original();
    if (!options || options.de !== nouvelles.de || options.vers !== nouvelles.vers) connues.clear();
    options = nouvelles;
    actif = true;
    faites = 0; premier = true; dernierEtat = '';
    observateur = new MutationObserver((liste) => { if (actif) changements(liste); });
    vigie = new IntersectionObserver(enVue, { rootMargin: '50% 0px 100% 0px' });
    document.addEventListener('visibilitychange', reveil);
    langue = document.documentElement.getAttribute('lang');
    racine(document.documentElement);
    titre();
    if (document.body) { parcourir(document.body); attributs(document.body); }
    document.documentElement.setAttribute('lang', options.vers);
    planifier();
  }

  function original() {
    if (!actif) return;
    changements(observateur.takeRecords());
    actif = false;
    observateur.disconnect();
    vigie.disconnect();
    document.removeEventListener('visibilitychange', reveil);
    for (const unite of unites) restaurer(unite);
    for (const [element, valeur] of direction) valeur === null ? element.removeAttribute('dir') : element.setAttribute('dir', valeur);
    if (langue === null) document.documentElement.removeAttribute('lang'); else document.documentElement.setAttribute('lang', langue);
    titrePose = null;
    unites = new Set(); deNoeud = new WeakMap(); deParent = new Map(); deAttribut = new WeakMap();
    vus = new WeakSet(); reprises = new WeakMap(); racines = new Set(); cibles = new Map(); direction = new Map();
    urgentes = new Set(); proches = new Set(); attente = new Map(); enVol = new Map();
  }

  Object.defineProperty(window, '__tfTraduction', { value: Object.freeze({ traduire, original, resultat }), enumerable: false });
})()

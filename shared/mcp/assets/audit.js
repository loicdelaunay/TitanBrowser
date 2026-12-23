// Audit d'une page par TitanFox, dans l'esprit de Lighthouse : accessibilité
// (axe-core, déjà chargé dans ce monde isolé), référencement, bonnes pratiques
// et navigation par agents. Notes : moyenne pondérée des vérifications, avec
// les poids de Lighthouse.
//
// `contexte` vient de shared/mcp/src/tools/measure/audit.rs :
// { navigation, response: { status, headers }, errors: [texte], issues: [{ code, details }] }
(async (contexte) => {
  const MAX_NOEUDS = 10;

  // Règles d'axe-core et leur poids.
  const POIDS_AXE = {
    'accesskeys': 7, 'aria-allowed-attr': 10, 'aria-allowed-role': 0, 'aria-command-name': 7, 'aria-conditional-attr': 7,
    'aria-deprecated-role': 1, 'aria-dialog-name': 7, 'aria-hidden-body': 10, 'aria-hidden-focus': 7,
    'aria-input-field-name': 7, 'aria-meter-name': 7, 'aria-progressbar-name': 7, 'aria-prohibited-attr': 7,
    'aria-required-attr': 10, 'aria-required-children': 10, 'aria-required-parent': 10, 'aria-roles': 10, 'aria-text': 7,
    'aria-toggle-field-name': 7, 'aria-tooltip-name': 7, 'aria-treeitem-name': 7, 'aria-valid-attr-value': 10,
    'aria-valid-attr': 10, 'autocomplete-valid': 1, 'button-name': 10, 'bypass': 7, 'color-contrast': 7,
    'definition-list': 7, 'dlitem': 7, 'document-title': 7, 'duplicate-id-aria': 10, 'empty-heading': 0,
    'form-field-multiple-labels': 3, 'frame-title': 7, 'frame-title-unique': 0, 'heading-order': 3, 'html-has-lang': 7,
    'html-lang-valid': 7, 'html-xml-lang-mismatch': 3, 'identical-links-same-purpose': 0, 'image-alt': 10,
    'image-redundant-alt': 0, 'input-button-name': 10, 'input-image-alt': 10, 'label': 10, 'landmark-one-main': 3,
    'link-in-text-block': 7, 'link-name': 7, 'list': 7, 'listitem': 7, 'meta-refresh': 10, 'meta-viewport': 10,
    'object-alt': 7, 'presentation-role-conflict': 1, 'select-name': 10, 'skip-link': 3, 'svg-img-alt': 1, 'tabindex': 7,
    'table-duplicate-name': 0, 'target-size': 7, 'td-headers-attr': 7, 'th-has-data-cells': 7, 'valid-lang': 7,
    'video-caption': 10,
  };
  // Règles qui comptent aussi pour un agent : sans nom ni rôle justes, il ne
  // sait pas ce qu'il manipule.
  const REGLES_AGENT = new Set([
    'button-name', 'input-button-name', 'input-image-alt', 'label', 'link-name', 'select-name', 'document-title',
    'aria-allowed-attr', 'aria-allowed-role', 'aria-command-name', 'aria-conditional-attr', 'aria-dialog-name',
    'aria-hidden-body', 'aria-hidden-focus', 'aria-input-field-name', 'aria-prohibited-attr', 'aria-required-attr',
    'aria-required-children', 'aria-required-parent', 'aria-roles', 'aria-text', 'aria-toggle-field-name',
    'aria-tooltip-name', 'aria-treeitem-name', 'aria-valid-attr', 'aria-valid-attr-value', 'duplicate-id-aria',
    'definition-list', 'table-duplicate-name', 'tabindex', 'autocomplete-valid', 'presentation-role-conflict', 'svg-img-alt',
  ]);
  const TITRES = {
    'accessibility': 'Accessibilité', 'best-practices': 'Bonnes pratiques', 'seo': 'Référencement (SEO)',
    'agentic-browsing': 'Navigation par agents',
  };

  const audits = [];
  const categories = Object.fromEntries(Object.keys(TITRES).map((id) => [id, { points: 0, total: 0 }]));

  /// Enregistre une vérification. `score` : 0 à 1, ou `null` si elle ne
  /// s'applique pas. `poids` : catégorie → poids.
  function noter(id, title, description, score, poids, { nodes = [], detail } = {}) {
    if (typeof score === 'boolean') score = Number(score);
    for (const [categorie, p] of Object.entries(poids)) {
      if (score !== null) {
        categories[categorie].points += p * score;
        categories[categorie].total += p;
      }
    }
    audits.push({
      id, title, description, score, categories: Object.keys(poids), detail,
      nodes: nodes.slice(0, MAX_NOEUDS), totalNodes: nodes.length,
    });
  }

  const extrait = (element) => {
    const html = element.cloneNode(false).outerHTML ?? '';
    return html.replace(/<\/[^>]*>$/, '').slice(0, 300);
  };
  const selecteur = (element) => {
    try { return axe.utils.getSelector(element); } catch { return element.localName; }
  };
  const texte = (element) => (element.innerText ?? element.textContent ?? '').replace(/\s+/g, ' ').trim().slice(0, 100);
  const noeud = (element, explanation) => ({
    selector: selecteur(element), snippet: extrait(element), label: texte(element) || undefined, explanation,
  });
  const tous = (css, racine = document) => [...racine.querySelectorAll(css)];

  /// Fichier à la racine du site ; `null` si la page interdit de le lire.
  async function lire(chemin) {
    if (!/^https?:$/.test(location.protocol)) return null;
    try {
      const reponse = await fetch(chemin, { credentials: 'omit', signal: AbortSignal.timeout(5000) });
      return { status: reponse.status, type: reponse.headers.get('content-type') ?? '', texte: reponse.ok ? await reponse.text() : '' };
    } catch {
      return null;
    }
  }

  // --- Accessibilité ---------------------------------------------------------
  const resultats = await axe.run(document, {
    runOnly: { type: 'rule', values: Object.keys(POIDS_AXE) },
    resultTypes: ['violations', 'inapplicable'],
    elementRef: false,
    iframes: false,
  });
  const violations = new Map(resultats.violations.map((regle) => [regle.id, regle]));
  const reussies = new Set(resultats.passes.map((regle) => regle.id));
  const noeudsAxe = (regle) => regle.nodes.map((n) => {
    let label;
    try { label = texte(document.querySelector(n.target[0])) || undefined; } catch { /* cadre ou racine fantôme */ }
    return { selector: n.target.flat().join(' '), snippet: n.html.slice(0, 300), label, explanation: n.failureSummary };
  });
  const catalogue = new Map(axe.getRules().map((regle) => [regle.ruleId, regle]));
  for (const [id, poids] of Object.entries(POIDS_AXE)) {
    const violation = violations.get(id);
    // Une règle sans poids ne se montre que si elle échoue.
    if (!violation && poids === 0) continue;
    const regle = violation ?? catalogue.get(id);
    const repartition = { accessibility: poids };
    if (id === 'document-title' || id === 'image-alt') repartition.seo = 1;
    const score = violation ? 0 : reussies.has(id) ? 1 : null;
    noter(id, regle.help, `${regle.description}. ${regle.helpUrl.split('?')[0]}`, score, repartition, { nodes: violation ? noeudsAxe(violation) : [] });
  }

  // --- Référencement -----------------------------------------------------------
  const entetes = Object.fromEntries(Object.entries(contexte.response?.headers ?? {}).map(([nom, valeur]) => [nom.toLowerCase(), valeur]));
  const meta = (nom) => tous('head meta').find((m) => m.name.toLowerCase() === nom);
  const adresse = (texte) => { try { return new URL(texte); } catch { return null; } };

  /// Groupes d'un robots.txt : agent → [{ permis, motif }] ; et ses erreurs.
  function robots(contenu) {
    const groupes = new Map();
    const erreurs = [];
    let agents = [];
    let ouvert = false;
    contenu.split(/\r?\n/).forEach((ligne, n) => {
      ligne = ligne.replace(/#.*/, '').trim();
      if (!ligne) return;
      const [, nom, valeur] = ligne.match(/^([\w-]+)\s*:\s*(.*)$/) ?? [];
      if (!nom) return void erreurs.push(`ligne ${n + 1} : ${ligne.slice(0, 80)}`);
      if (/^user-agent$/i.test(nom)) {
        if (!ouvert) agents = [];
        ouvert = true;
        agents.push(valeur.toLowerCase());
        if (!groupes.has(valeur.toLowerCase())) groupes.set(valeur.toLowerCase(), []);
      } else if (/^(dis)?allow$/i.test(nom)) {
        ouvert = false;
        if (!agents.length) erreurs.push(`ligne ${n + 1} : règle sans User-agent`);
        if (valeur) for (const agent of agents) groupes.get(agent).push({ permis: /^allow$/i.test(nom), motif: valeur });
      }
    });
    return { groupes, erreurs };
  }
  function permis(groupes, agent, chemin) {
    const regles = groupes.get(agent) ?? groupes.get('*') ?? [];
    const correspond = ({ motif }) => {
      const source = motif.replace(/[.+?^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\\\$$/, '$');
      return new RegExp('^' + source).test(chemin);
    };
    // La règle la plus précise l'emporte ; à égalité, celle qui permet.
    const regle = regles.filter(correspond).sort((a, b) => b.motif.length - a.motif.length || b.permis - a.permis)[0];
    return regle?.permis ?? true;
  }

  if (contexte.navigation) {
    const statut = contexte.response?.status ?? null;
    noter('http-status-code', 'La page répond avec un code HTTP de réussite', 'Une page qui répond par une erreur n\'est pas indexée.',
      statut === null ? null : statut < 400, { seo: 1 }, { detail: statut === null ? undefined : `code ${statut}` });

    const fichier = await lire('/robots.txt');
    const plan = fichier?.status === 200 ? robots(fichier.texte) : null;
    noter('robots-txt', 'robots.txt est valide', 'Un robots.txt mal écrit peut être ignoré par les robots.',
      plan ? plan.erreurs.length === 0 : null, { seo: 1 }, { detail: plan?.erreurs.slice(0, 5).join(' ; ') || undefined });

    const bloque = /(^|[\s,:])(noindex|none)([\s,]|$)/i;
    const raisons = [];
    if (bloque.test(meta('robots')?.content ?? '')) raisons.push('balise meta robots : ' + meta('robots').content);
    if (bloque.test(entetes['x-robots-tag'] ?? '')) raisons.push('en-tête X-Robots-Tag : ' + entetes['x-robots-tag']);
    const chemin = location.pathname + location.search;
    if (plan && ['*', 'googlebot', 'bingbot'].every((agent) => !permis(plan.groupes, agent, chemin))) raisons.push('interdite par robots.txt');
    noter('is-crawlable', 'La page peut être indexée', 'Les moteurs de recherche ne montrent pas une page qui leur est interdite.',
      raisons.length === 0, { seo: 93 / 23 }, { detail: raisons.join(' ; ') || undefined });

    const traductions = tous('head link[rel="alternate"][hreflang]');
    const fausses = traductions.filter((lien) => !/^(x-default|[a-z]{2,3}(-[a-z0-9]{2,8})*)$/i.test(lien.hreflang) || !adresse(lien.getAttribute('href') ?? ''));
    noter('hreflang', 'Les versions traduites (hreflang) sont valides', 'Chaque lien hreflang donne un code de langue valide et une adresse complète.',
      fausses.length === 0, { seo: 1 }, { nodes: fausses.map((lien) => noeud(lien)) });

    const canoniques = tous('head link[rel="canonical"]').filter((lien) => lien.getAttribute('href'));
    const uniques = new Set(canoniques.map((lien) => lien.href));
    const absolues = canoniques.every((lien) => adresse(lien.getAttribute('href')));
    noter('canonical', 'L\'adresse canonique est valide', 'Une seule adresse canonique, écrite en entier.',
      canoniques.length ? absolues && uniques.size === 1 : null, { seo: 1 },
      { nodes: absolues && uniques.size === 1 ? [] : canoniques.map((lien) => noeud(lien)) });
  }

  noter('meta-description', 'La page a une description', 'La balise meta description résume la page dans les résultats de recherche.',
    Boolean(meta('description')?.content.trim()), { seo: 1 });

  const VAGUES = new Set([
    'cliquez ici', 'cliquer ici', 'ici', 'lien', 'en savoir plus', 'plus', 'plus d\'infos', 'plus d’infos', 'lire la suite', 'voir plus', 'suite', 'ce lien',
    'click here', 'click this', 'go', 'here', 'information', 'learn more', 'more', 'more info', 'more information', 'read more', 'right here', 'start', 'this', 'link',
    'aquí', 'haz clic aquí', 'leer más', 'más', 'hier', 'hier klicken', 'mehr', 'mehr erfahren', 'weiterlesen', 'clicca qui', 'qui', 'clique aqui', 'aqui', 'saiba mais',
  ]);
  const ici = location.href.split('#')[0];
  const liens = tous('a');
  const vagues = liens.filter((lien) => lien.href && /^http/.test(lien.href) && !/nofollow/.test(lien.rel) && lien.href.split('#')[0] !== ici && VAGUES.has(texte(lien).toLowerCase()));
  noter('link-text', 'Les liens ont un texte parlant', '« Cliquez ici » ne dit pas où mène le lien.', vagues.length === 0, { seo: 1 }, { nodes: vagues.map((lien) => noeud(lien)) });

  const perdus = liens.filter((lien) => {
    if (!lien.hasAttribute('href') || lien.getAttribute('role')) return false;
    const brut = lien.getAttribute('href').replace(/\s/g, '');
    if (brut.startsWith('file:')) return true;
    if (lien.name || (brut === '' && lien.id)) return false;
    return brut === '' || /^javascript:void\(?0\)?/i.test(brut) || !URL.canParse(brut, document.baseURI);
  });
  noter('crawlable-anchors', 'Les liens peuvent être suivis', 'Un robot ne suit que les liens qui ont une vraie adresse dans href.', perdus.length === 0, { seo: 1 }, { nodes: perdus.map((lien) => noeud(lien)) });

  // --- Bonnes pratiques ----------------------------------------------------------
  const local = /^(localhost|127\.|\[::1\])/.test(location.hostname) || location.hostname.endsWith('.localhost');
  const enClair = performance.getEntriesByType('resource').map((ressource) => adresse(ressource.name))
    .filter((url) => url?.protocol === 'http:' && !/^(localhost|127\.|\[::1\])/.test(url.hostname)).map((url) => url.href);
  const pageEnClair = location.protocol === 'http:' && !local;
  noter('is-on-https', 'La page et ses ressources passent par HTTPS', 'Sans HTTPS, le contenu peut être lu ou changé en route.',
    !pageEnClair && enClair.length === 0, { 'best-practices': 5 }, { detail: [...(pageEnClair ? [location.href] : []), ...new Set(enClair)].slice(0, 5).join(' ; ') || undefined });

  const colles = tous('input:not([type=hidden], [type=checkbox], [type=radio], [type=button], [type=submit], [type=file], [readonly], [disabled]), textarea')
    .filter((champ) => !champ.dispatchEvent(new ClipboardEvent('paste', { cancelable: true, bubbles: true })));
  noter('paste-preventing-inputs', 'On peut coller dans les champs', 'Interdire de coller gêne les gestionnaires d\'identifiants et n\'apporte aucune sécurité.',
    colles.length === 0, { 'best-practices': 3 }, { nodes: colles.map((champ) => noeud(champ)) });

  const images = tous('img').filter((image) => image.naturalWidth > 5 && image.naturalHeight > 5 && image.width && image.height
    && !/^data:|\.svg($|[?#])/i.test(image.currentSrc) && getComputedStyle(image).objectFit === 'fill');
  const deformees = images.filter((image) => {
    const ratio = image.naturalWidth / image.naturalHeight;
    return Math.min(Math.abs(image.width / ratio - image.height), Math.abs(image.height * ratio - image.width)) >= 2;
  });
  noter('image-aspect-ratio', 'Les images gardent leurs proportions', 'Une image étirée est affichée avec d\'autres proportions que les siennes.', deformees.length === 0, { 'best-practices': 1 },
    { nodes: deformees.map((image) => noeud(image, `affichée en ${image.width}×${image.height}, faite pour ${image.naturalWidth}×${image.naturalHeight}`)) });

  const densite = Math.min(devicePixelRatio, 2);
  const floues = images.filter((image) => {
    const cadre = image.getBoundingClientRect();
    const visible = cadre.top < innerHeight && cadre.bottom > 0 && cadre.left < innerWidth && cadre.right > 0;
    if (!visible || image.srcset || image.width * image.height > innerWidth * innerHeight) return false;
    // Les petites images se voient moins : exigence réduite pour les grandes.
    const facteur = image.width <= 64 && image.height <= 64 ? 1 : 0.75;
    return image.naturalWidth < image.width * densite * facteur || image.naturalHeight < image.height * densite * facteur;
  });
  noter('image-size-responsive', 'Les images sont assez grandes', 'Une image agrandie pour tenir sa place est floue.', floues.length === 0, { 'best-practices': 1 },
    { nodes: floues.map((image) => noeud(image, `affichée en ${image.width}×${image.height} à la densité ${densite}, fichier de ${image.naturalWidth}×${image.naturalHeight}`)) });

  noter('doctype', 'La page a un doctype HTML', 'Sans <!doctype html>, le navigateur imite les défauts d\'anciens navigateurs.', document.compatMode === 'CSS1Compat', { 'best-practices': 1 });

  if (contexte.navigation) {
    // La déclaration doit tenir dans les 1024 premiers octets de la page.
    const debut = document.documentElement.outerHTML.slice(0, 1024);
    const declare = /charset\s*=/i.test(entetes['content-type'] ?? '') || /<meta[^>]+charset\s*=/i.test(debut);
    noter('charset', 'La page déclare son jeu de caractères', 'Dans l\'en-tête Content-Type, ou par une balise meta au tout début du HTML.', declare, { 'best-practices': 1 });

    noter('errors-in-console', 'Aucune erreur dans la console', 'Une erreur dans la console signale un problème non réglé : ressource absente, script interrompu…', contexte.errors.length === 0, { 'best-practices': 1 },
      { detail: [...new Set(contexte.errors)].slice(0, 5).join(' ; ') || undefined });

    const type = (code) => contexte.issues.filter((probleme) => probleme.code === code);
    const vieilles = [...new Set(type('DeprecationIssue').map((probleme) => probleme.details.deprecationIssueDetails?.type))];
    noter('deprecations', 'Aucune fonction dépréciée', 'Une fonction dépréciée finira par disparaître du navigateur.', vieilles.length === 0, { 'best-practices': 5 }, { detail: vieilles.join(' ; ') || undefined });

    const cookies = type('CookieIssue').map((probleme) => probleme.details.cookieIssueDetails);
    const tiers = cookies.filter((c) => [...(c?.cookieWarningReasons ?? []), ...(c?.cookieExclusionReasons ?? [])].some((raison) => /ThirdPartyPhaseout/.test(raison)));
    noter('third-party-cookies', 'Aucun cookie tiers', 'Les navigateurs bloquent de plus en plus les cookies posés par d\'autres sites.', tiers.length === 0, { 'best-practices': 5 },
      { detail: [...new Set(tiers.map((c) => c.cookie?.name ?? c.cookieUrl))].slice(0, 5).join(' ; ') || undefined });

    const autres = [...['MixedContentIssue', 'BlockedByResponseIssue', 'HeavyAdIssue', 'ContentSecurityPolicyIssue'].flatMap(type)];
    if (cookies.length > tiers.length) autres.push(...type('CookieIssue').slice(0, 1));
    noter('inspector-issues', 'Aucun problème dans le panneau « Issues »', 'Problèmes signalés par le moteur : contenu mixte, cookies refusés, règles de sécurité…', autres.length === 0, { 'best-practices': 1 },
      { detail: [...new Set(autres.map((probleme) => probleme.code))].join(' ; ') || undefined });
  }

  // --- Navigation par agents ---------------------------------------------------------
  const genantes = resultats.violations.filter((regle) => REGLES_AGENT.has(regle.id));
  noter('agent-accessibility-tree', 'L\'arbre d\'accessibilité est exploitable par un agent', 'Un agent lit la page par ses noms et ses rôles : ces règles d\'accessibilité le gênent directement.',
    genantes.length === 0, { 'agentic-browsing': 1 }, { nodes: genantes.map((regle) => ({ ...noeudsAxe(regle)[0], explanation: regle.help })) });

  if (contexte.navigation) {
    const decalages = await new Promise((fini) => {
      const vus = [];
      try { new PerformanceObserver((liste) => vus.push(...liste.getEntries())).observe({ type: 'layout-shift', buffered: true }); } catch { /* moteur sans cette mesure */ }
      setTimeout(() => fini(vus.filter((entree) => !entree.hadRecentInput)), 200);
    });
    // CLS : pire groupe de décalages, une seconde au plus entre deux, cinq en tout.
    let cls = 0, groupe = 0, premier = 0, dernier = 0;
    for (const { startTime, value } of decalages) {
      if (startTime - dernier >= 1000 || startTime - premier >= 5000) { groupe = 0; premier = startTime; }
      dernier = startTime;
      groupe += value;
      cls = Math.max(cls, groupe);
    }
    // Courbe de Lighthouse : 0,9 à 0,1 ; 0,5 à 0,25.
    const note = cls <= 0 ? 1 : 1 - loiNormale((Math.log(cls) - Math.log(0.25)) / ((Math.log(0.25) - Math.log(0.1)) / 1.2815515594));
    noter('cumulative-layout-shift', 'La page est stable pendant le chargement', 'Un élément qui se déplace fait rater le clic d\'un agent.', Math.round(note * 100) / 100, { 'agentic-browsing': 1 }, { detail: `CLS ${cls.toFixed(3)}` });

    const guide = await lire('/llms.txt');
    const absent = !guide || (guide.status >= 400 && guide.status < 500 && guide.status !== 429);
    const reproches = [];
    if (!absent) {
      if (guide.status >= 400) reproches.push(`code ${guide.status}`);
      else if (/^\s*<(!doctype|html|head|body)\b/i.test(guide.texte)) reproches.push('c\'est une page HTML');
      else {
        if (!/^[^\S\r\n]*#[^\S\r\n]+.+/m.test(guide.texte)) reproches.push('aucun titre « # »');
        if (!/\[[^[\]\r\n]+\]\([^)\r\n]+\)/.test(guide.texte)) reproches.push('aucun lien');
        if (guide.texte.length < 50) reproches.push('trop court');
      }
    }
    noter('llms-txt', 'llms.txt est bien formé', 'Ce fichier présente le site aux agents ; il est facultatif.', absent ? null : reproches.length === 0, { 'agentic-browsing': 1 }, { detail: reproches.join(' ; ') || undefined });
  }

  /// Fonction de répartition de la loi normale (Abramowitz et Stegun, 26.2.17).
  function loiNormale(x) {
    const t = 1 / (1 + 0.2316419 * Math.abs(x));
    const queue = Math.exp(-x * x / 2) / Math.sqrt(2 * Math.PI)
      * t * (0.31938153 + t * (-0.356563782 + t * (1.781477937 + t * (-1.821255978 + t * 1.330274429))));
    return x > 0 ? 1 - queue : queue;
  }

  return {
    url: location.href,
    axe: axe.version,
    categories: Object.entries(categories).map(([id, { points, total }]) => ({ id, title: TITRES[id], score: total ? Math.round(points / total * 100) / 100 : null })),
    audits,
  };
})

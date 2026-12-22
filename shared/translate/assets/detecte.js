// Langue de la page : celle qu'elle annonce et un extrait de son texte
// visible, envoyés au shell qui tranche (`detect.rs`). Rien n'est modifié.
(() => {
  const HORS_TEXTE = 'script,style,noscript,template,code,pre,kbd,samp,textarea,select,svg,math,[translate="no"],.notranslate';
  const TAILLE = 2500;
  const extrait = (racine) => {
    let texte = '';
    if (!racine) return texte;
    const marche = document.createTreeWalker(racine, NodeFilter.SHOW_TEXT);
    // Borne aussi le nombre de textes lus : une page énorme ne coûte rien de plus.
    for (let lus = 0; lus < 1500 && texte.length < TAILLE && marche.nextNode(); lus++) {
      const valeur = marche.currentNode.nodeValue.trim();
      const parent = marche.currentNode.parentElement;
      if (valeur.length < 2 || !parent || parent.closest(HORS_TEXTE)) continue;
      if (parent.checkVisibility && !parent.checkVisibility()) continue;
      texte += valeur.replace(/\s+/g, ' ') + ' ';
    }
    return texte.slice(0, TAILLE);
  };
  let essais = 0;
  const lire = () => {
    let texte = extrait(document.querySelector('main, article, [role="main"]'));
    if (texte.length < 300) texte = extrait(document.body);
    // Page construite par ses scripts : on lui laisse le temps d'arriver.
    if (texte.length < 200 && ++essais < 4) return void setTimeout(lire, 800 * essais);
    const html = document.documentElement;
    const meta = document.querySelector('meta[http-equiv="content-language" i]');
    const refus = html.getAttribute('translate') === 'no' || html.classList.contains('notranslate')
      || !!document.querySelector('meta[name="google"][content="notranslate"]');
    const annonce = html.lang || (document.body && document.body.lang) || (meta && meta.content) || '';
    window.ipc.postMessage('__tf_translate:' + JSON.stringify({ type: 'langue', annonce: String(annonce).slice(0, 40), extrait: texte, refus }));
  };
  lire();
})()

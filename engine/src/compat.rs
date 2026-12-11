//! Correctifs de compatibilité injectés dans les pages.
//!
//! Servo dessine un `<svg>` intégré à la page en le sérialisant puis en le
//! rastérisant comme une image isolée : les feuilles de style du document ne
//! s'y appliquent plus. `currentColor` y vaut le noir par défaut et les
//! couleurs posées par des classes CSS disparaissent ; sur un thème sombre,
//! les icônes deviennent invisibles (barre latérale de YouTube, par exemple).
//!
//! Le script ci-dessous recopie, en attributs de présentation, les couleurs
//! que le navigateur a calculées pour chaque icône. Les attributs ont une
//! priorité plus faible que le CSS : la page garde la main sur ses styles, et
//! une couleur qui change (thème, survol) est recopiée au passage suivant.

pub const SVG_COLOR_FIX: &str = r#"(() => {
  if (window.__titanfoxSvgFix) return;
  window.__titanfoxSvgFix = true;
  const SHAPES = 'path,circle,rect,ellipse,line,polyline,polygon,text,tspan,use,g';
  const PAINT = ['fill', 'stroke'];
  let generation = 0;
  // Servo garde l'image d'un <svg> tant qu'aucun attribut du <svg> lui-même
  // ne change : modifier ses formes ne suffit pas. Toutes les couleurs sont
  // donc lues d'abord (une lecture de style peut figer l'image), puis
  // écrites, puis un attribut du <svg> est touché pour la faire redessiner.
  const fixSvg = (svg) => {
    const style = getComputedStyle(svg);
    if (style.display === 'none') return;
    const writes = [];
    // `currentColor` se résout sur la couleur du <svg> lui-même.
    if (svg.getAttribute('color') !== style.color) writes.push([svg, 'color', style.color]);
    for (const el of svg.querySelectorAll(SHAPES)) {
      // Les modèles (<defs>, <symbol>) sont recopiés par <use> : ils
      // héritent de la couleur de l'endroit où ils sont utilisés.
      if (el.closest('defs, symbol')) continue;
      const computed = getComputedStyle(el);
      for (const name of PAINT) {
        const value = computed[name];
        if (value && !value.startsWith('url(') && el.getAttribute(name) !== value) writes.push([el, name, value]);
      }
    }
    if (!writes.length) return;
    for (const [el, name, value] of writes) el.setAttribute(name, value);
    svg.setAttribute('data-titanfox-paint', String(++generation));
  };
  const visit = (root) => {
    for (const svg of root.querySelectorAll('svg')) {
      // Un <svg> imbriqué est dessiné avec son parent.
      if (svg.ownerSVGElement) continue;
      try { fixSvg(svg); } catch (e) {}
    }
  };
  let queued = false;
  const schedule = () => {
    if (queued) return;
    queued = true;
    setTimeout(() => { queued = false; visit(document); }, 120);
  };
  const start = () => {
    visit(document);
    new MutationObserver((records) => {
      // Nos propres écritures ne relancent pas un passage.
      if (records.every((r) => r.type === 'attributes')) return;
      schedule();
    }).observe(document.documentElement, { childList: true, subtree: true });
    // Les changements de thème ne modifient pas l'arbre : passage régulier.
    setInterval(schedule, 2500);
  };
  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', start, { once: true });
  } else {
    start();
  }
})();"#;

// Page invisible du traducteur : reçoit les travaux du shell (`tfTravail`),
// charge les modèles depuis le profil et les confie à un worker, pour que
// rien n'attende. Elle ne parle à aucun site : tout vient de `serve.rs`.
(() => {
  const dire = (message) => window.ipc.postMessage(JSON.stringify(message));
  const lire = async (chemin, forme) => {
    const reponse = await fetch(chemin);
    if (!reponse.ok) throw new Error(`${chemin} : ${reponse.status}`);
    return reponse[forme]();
  };
  let ouvrier = null, charges = new Map(), attente = new Map(), suivant = 0;

  async function demarrer() {
    const [code, colle, wasm, gemm] = await Promise.all([
      lire('/ouvrier.js', 'text'), lire('/bergamot.js', 'text'), lire('/moteur.wasm', 'arrayBuffer'), lire('/gemm.wasm', 'arrayBuffer'),
    ]);
    // Un worker `blob:` : le moteur WebView2 ne sert pas aux workers les
    // fichiers d'un protocole de l'application.
    const adresse = URL.createObjectURL(new Blob([code, '\n', colle], { type: 'text/javascript' }));
    const nouveau = new Worker(adresse);
    nouveau.onmessage = ({ data }) => {
      const suite = attente.get(data.id);
      attente.delete(data.id);
      if (suite) data.erreur ? suite.non(new Error(data.erreur)) : suite.oui(data.resultat);
    };
    nouveau.onerror = (evenement) => arreter(evenement.message || 'worker arrêté');
    window.tfEtat = await demander(nouveau, 'demarrer', { wasm, gemm }, [wasm, gemm]);
    return nouveau;
  }

  /** Moteur cassé (mémoire, modèle illisible) : le prochain travail en relance un neuf. */
  function arreter(raison) {
    const ancien = ouvrier, suites = attente;
    ouvrier = null; charges = new Map(); attente = new Map();
    if (ancien) ancien.then((worker) => worker.terminate(), () => {});
    for (const { non } of suites.values()) non(new Error(raison));
  }

  function demander(worker, action, donnees, transferts = []) {
    const id = ++suivant;
    return new Promise((oui, non) => {
      attente.set(id, { oui, non });
      worker.postMessage({ id, action, ...donnees }, transferts);
    });
  }

  function charger(worker, modele) {
    const cle = `${modele.de}-${modele.vers}`;
    if (!charges.has(cle)) {
      charges.set(cle, (async () => {
        const octets = await Promise.all(modele.fichiers.map((nom) => lire(`/modele/${cle}/${nom}`, 'arrayBuffer')));
        const fichiers = Object.fromEntries(modele.fichiers.map((nom, i) => [nom, octets[i]]));
        for (const retire of await demander(worker, 'charger', { cle, precision: modele.precision, fichiers }, octets)) charges.delete(retire);
      })());
    }
    return charges.get(cle).then(() => cle);
  }

  // travail : { onglet, page, lot, modeles: [{ de, vers, precision, fichiers }], textes }
  window.tfTravail = async ({ onglet, page, lot, modeles, textes }) => {
    try {
      if (!ouvrier) ouvrier = demarrer();
      const worker = await ouvrier;
      const cles = [];
      for (const modele of modeles) cles.push(await charger(worker, modele));
      dire({ onglet, page, lot, textes: await demander(worker, 'traduire', { cles, textes }) });
    } catch (erreur) {
      arreter(String(erreur));
      dire({ onglet, page, lot, erreur: String(erreur && erreur.message || erreur) });
    }
  };
  dire({ pret: true });
})();

// Worker du traducteur : le moteur Bergamot de Firefox (WebAssembly) et ses
// modèles. Placé devant la colle `bergamot.js`, qui lit `Module`.
var octetsMoteur, memoireMoteur;
/** Calcul avec les instructions du processeur : à essayer, puis retenu s'il compte juste. */
var candidat = null, rapide = null;
var moteurPret = new Promise((pret, echec) => {
  self.Module = {
    instantiateWasm(info, accepter) {
      new Promise((oui) => { octetsMoteur = oui; }).then(async ({ wasm, gemm }) => {
        // Calcul matriciel : Firefox a une version native, ailleurs celle du module.
        const calcul = {};
        for (const [nom, repli] of Object.entries({
          int8_prepare_a: 'int8PrepareAFallback',
          int8_prepare_b: 'int8PrepareBFallback',
          int8_prepare_b_from_transposed: 'int8PrepareBFromTransposedFallback',
          int8_prepare_b_from_quantized_transposed: 'int8PrepareBFromQuantizedTransposedFallback',
          int8_prepare_bias: 'int8PrepareBiasFallback',
          int8_multiply_and_add_bias: 'int8MultiplyAndAddBiasFallback',
          int8_select_columns_of_b: 'int8SelectColumnsOfBFallback',
        })) calcul[nom] = (...valeurs) => Module.asm[repli](...valeurs);
        const { instance } = await WebAssembly.instantiate(wasm, {
          ...info,
          wasm_gemm: {
            ...calcul,
            int8_prepare_a: (...valeurs) => (rapide ? rapide.prepare(...valeurs) : calcul.int8_prepare_a(...valeurs)),
            int8_multiply_and_add_bias: (...valeurs) => (rapide ? rapide.multiply(...valeurs) : calcul.int8_multiply_and_add_bias(...valeurs)),
          },
        });
        // Avec les instructions du processeur, si le navigateur les donne.
        const essai = await WebAssembly.instantiate(gemm, { env: { memory: info.env.memory } }).catch(() => null);
        candidat = essai && essai.instance.exports;
        memoireMoteur = info.env.memory;
        accepter(instance);
      }).catch(echec);
      return {};
    },
    onRuntimeInitialized: () => pret(),
  };
});

/** `candidat` donne-t-il les résultats du module (valeurs sans saturation, voir `gemm.wat`) ? */
function memeCalcul() {
  const [lignes, largeur, colonnes] = [3, 64, 16];
  const zone = Module._malloc(24576 + 256);
  const [reels, a, b, biais, x, y] = [0, 4096, 8192, 12288, 16384, 20480].map((place) => ((zone + 255) & ~255) + place);
  const memoire = memoireMoteur.buffer;
  new Float32Array(memoire, reels, lignes * largeur).forEach((_, i, tous) => { tous[i] = ((i * 37) % 511 - 255) / 4; });
  new Int8Array(memoire, b, largeur * colonnes).forEach((_, i, tous) => { tous[i] = (i * 29) % 127 - 63; });
  new Float32Array(memoire, biais, colonnes).forEach((_, i, tous) => { tous[i] = i / 3 - 2; });
  const pareil = (place, autre, taille) => new Uint8Array(memoire, place, taille).join() === new Uint8Array(memoire, autre, taille).join();
  Module.asm.int8PrepareAFallback(reels, 2, 0, lignes, largeur, x);
  candidat.prepare(reels, 2, 0, lignes, largeur, a);
  let reussi = pareil(x, a, lignes * largeur);
  Module.asm.int8PrepareAFallback(reels, 2, 0, lignes, largeur, a);
  Module.asm.int8MultiplyAndAddBiasFallback(a, 2, 0, b, 3, 0, biais, 0.7, lignes, largeur, colonnes, x);
  candidat.multiply(a, 2, 0, b, 3, 0, biais, 0.7, lignes, largeur, colonnes, y);
  reussi = pareil(x, y, 4 * lignes * colonnes) && reussi;
  Module._free(zone);
  return reussi;
}
var Module = self.Module;

const modeles = new Map();
let service = null;

function memoire(octets, alignement) {
  const zone = new Module.AlignedMemory(octets.byteLength, alignement);
  zone.getByteArrayView().set(new Int8Array(octets));
  return zone;
}

const actions = {
  async demarrer({ wasm, gemm }) {
    octetsMoteur({ wasm, gemm });
    await moteurPret;
    if (candidat && memeCalcul()) rapide = candidat;
    service = new Module.BlockingService({ cacheSize: 0 });
    return { calculRapide: !!rapide };
  },

  charger({ cle, precision, fichiers }) {
    // Deux modèles au plus servent ensemble (passage par l'anglais) : les plus anciens cèdent leur mémoire.
    const retires = [];
    while (modeles.size >= 3) {
      const [ancienne, modele] = modeles.entries().next().value;
      modele.delete();
      modeles.delete(ancienne);
      retires.push(ancienne);
    }
    const vocabulaires = new Module.AlignedMemoryList();
    for (const nom of ['vocab', 'srcvocab', 'trgvocab']) if (fichiers[nom]) vocabulaires.push_back(memoire(fichiers[nom], 64));
    // Mêmes réglages que Firefox.
    const reglages = {
      'beam-size': 1, normalize: '1.0', 'word-penalty': 0, 'max-length-break': 128, 'mini-batch-words': 1024, workspace: 128,
      'max-length-factor': '2.0', 'skip-cost': true, 'cpu-threads': 0, quiet: true, 'quiet-translation': true,
      'gemm-precision': precision, alignment: 'soft',
    };
    const texte = Object.entries(reglages).map(([nom, valeur]) => `${nom}: ${valeur}\n`).join('');
    modeles.set(cle, new Module.TranslationModel(texte, memoire(fichiers.model, 256), memoire(fichiers.lex, 64), vocabulaires, null));
    return retires;
  },

  traduire({ cles, textes }) {
    const chaine = cles.map((cle) => modeles.get(cle));
    if (chaine.includes(undefined)) throw new Error('modèle absent');
    const entree = new Module.VectorString(), choix = new Module.VectorResponseOptions();
    for (const texte of textes) {
      entree.push_back(texte);
      choix.push_back({ alignment: false, html: true, qualityScores: false });
    }
    const reponses = chaine.length > 1 ? service.translateViaPivoting(chaine[0], chaine[1], entree, choix) : service.translate(chaine[0], entree, choix);
    const sortie = [];
    for (let i = 0; i < reponses.size(); i++) {
      const reponse = reponses.get(i);
      sortie.push(reponse.getTranslatedText());
      reponse.delete();
    }
    for (const objet of [entree, choix, reponses]) objet.delete();
    return sortie;
  },
};

self.onmessage = async ({ data }) => {
  try {
    self.postMessage({ id: data.id, resultat: await actions[data.action](data) });
  } catch (erreur) {
    self.postMessage({ id: data.id, erreur: String(erreur && erreur.message || erreur) });
  }
};

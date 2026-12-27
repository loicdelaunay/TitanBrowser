// Ajouté à la page de Bitwarden (mac-extensions.sh) : le titre de l'onglet dit
// ce qui est affiché, et combien de temps prend le message « sleep ».
// Au premier lancement, pose un faux compte verrouillé, sans donnée réelle ;
// au troisième, il a le déverrouillage biométrique. Ouverte par un clic sur
// l'icône, elle se rouvre dans un onglet.
{
  const U = "11111111-2222-4333-8444-555555555555";
  const stored = (value) => ({ __json__: true, value: JSON.stringify(value) });
  const part = (value) => btoa(JSON.stringify(value)).replace(/=/g, "").replace(/\+/g, "-").replace(/\//g, "_");
  const token = [
    part({ alg: "none" }),
    part({ sub: U, email: "essai@example.com", email_verified: true, name: "Essai", nbf: 1, exp: 4102444800, iss: "essai", premium: false, amr: ["Application"], client_id: "browser" }),
    "x",
  ].join(".");
  // Un serveur qui n'existe pas : rien ne part chez Bitwarden.
  const server = { region: "Self-hosted", urls: { base: "https://essai.invalid", api: null, identity: null, webVault: null, icons: null, notifications: null, events: null, keyConnector: null, send: null, scim: null } };
  const account = {
    stateVersion: stored(87),
    global_environment_environment: stored(server),
    global_account_accounts: stored({ [U]: { email: "essai@example.com", emailVerified: true, name: "Essai", creationDate: "2024-01-01T00:00:00.000Z" } }),
    global_account_activeAccountId: stored(U),
    global_account_activity: stored({ [U]: new Date().toISOString() }),
    [`user_${U}_environment_environment`]: stored(server),
    [`user_${U}_token_accessToken`]: stored(token),
    [`user_${U}_token_refreshToken`]: stored("essai"),
    [`user_${U}_userDecryptionOptions_decryptionOptions`]: stored({ hasMasterPassword: true }),
    [`user_${U}_kdfConfig_kdfConfig`]: stored({ kdfType: 0, iterations: 600000 }),
    [`user_${U}_vaultTimeoutSettings_vaultTimeout`]: stored(15),
    [`user_${U}_vaultTimeoutSettings_vaultTimeoutAction`]: stored("lock"),
    // Coffre chiffré d'un seul identifiant (coffre.js).
    [`user_${U}_masterPasswordUnlock_masterPasswordUnlockKey`]: stored(COFFRE.deverrouillage),
    [`user_${U}_crypto_accountCryptographicState`]: stored({ V1: { private_key: COFFRE.cle } }),
    [`user_${U}_ciphers_ciphers`]: stored(COFFRE.identifiant),
    // Ce que donne une première synchronisation : sans cela, Bitwarden n'ouvre pas la liste.
    [`user_${U}_sync_lastSync`]: stored(new Date().toISOString()),
    [`user_${U}_keyConnector_usesKeyConnector`]: stored(false),
    [`user_${U}_organizations_organizations`]: stored({}),
    [`user_${U}_policies_policies`]: stored({}),
    [`user_${U}_folder_folders`]: stored({}),
  };
  // Suggestions dans les champs des sites : dans Chrome, Bitwarden les active
  // (2) en s'installant. Pas sur Mac, où l'utilisateur les active lui-même.
  const SUGGESTIONS = "global_autofillSettingsLocal_inlineMenuVisibility";
  const errors = [];
  const note = (kind, value) => errors.length < 6 && errors.push(`${kind} ${value?.stack ?? value}`.slice(0, 260));
  addEventListener("error", (event) => note("erreur", event.error ?? event.message));
  addEventListener("unhandledrejection", (event) => note("rejet", event.reason));
  const original = console.error;
  console.error = (...args) => (note("console", args.join(" ")), original(...args));
  const start = Date.now();
  // Le test que fait Bitwarden pour savoir si WebAssembly existe (son
  // chiffrement en dépend), répété pendant le chargement ; et règle reçue.
  const wasm = () => {
    try {
      const module = new WebAssembly.Module(Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0));
      return new WebAssembly.Instance(module) instanceof WebAssembly.Instance ? "ok" : "instance étrangère";
    } catch (error) {
      return String(error).slice(0, 200);
    }
  };
  const wasms = [];
  const watch = () => {
    const result = wasm();
    if (wasms.at(-1)?.[1] !== result) wasms.push([Date.now() - start, result]);
  };
  watch();
  const watching = setInterval(watch, 50);
  setTimeout(() => clearInterval(watching), 8000);
  let policy = "?";
  fetch(location.href).then((reply) => (policy = reply.headers.get("content-security-policy") ?? "aucune"), (error) => (policy = String(error)));
  let sleep = "attente";
  let status = "attente";
  const runtime = (globalThis.browser ?? chrome).runtime;
  try {
    runtime.sendNativeMessage("com.bitwarden.desktop", { command: "sleep" }, () => (sleep = Date.now() - start));
  } catch (error) {
    sleep = String(error);
  }
  chrome.runtime.sendMessage({ command: "getBiometricsStatusForUser", userId: "11111111-2222-4333-8444-555555555555" }, (reply) => (status = [Date.now() - start, reply ?? "vide"]));
  setInterval(async () => {
    const { essai, essai_fond, essai_popup, [SUGGESTIONS]: suggestions } = await chrome.storage.local.get(["essai", "essai_fond", "essai_popup", SUGGESTIONS]);
    const fields = [...document.querySelectorAll("input")].map((input) => input.type).join();
    const field = document.querySelector("input")?.getBoundingClientRect();
    const seconds = Math.round((Date.now() - start) / 1000);
    document.title = "ESSAI " + JSON.stringify({ essai, seconds, route: location.hash, champs: fields, champ: field && [field.x, field.y, field.height].map(Math.round), suggestions: suggestions?.value ?? suggestions, sleep, biometrie: status, fond: essai_fond, popup: essai_popup, wasm: wasms, csp: policy, texte: document.body.innerText.replace(/\s+/g, " ").slice(0, 160), erreurs: errors });
  }, 1000);
  // Chaque ouverture laisse sa trace, et ses erreurs.
  setInterval(() => chrome.storage.local.set({ essai_popup_vu: [location.href.slice(-40), Math.round((Date.now() - start) / 1000), window === top, errors] }), 700);
  if (!location.search) {
    (async () => {
      const { essai = 0 } = await chrome.storage.local.get("essai");
      if (essai === 0) await chrome.storage.local.set(account);
      // Lu par le fond à son démarrage : réglé un lancement plus tôt.
      if (essai === 1) await chrome.storage.local.set({ [SUGGESTIONS]: stored(2) });
      if (essai === 2) await chrome.storage.local.set({ [`user_${U}_biometricSettings_biometricUnlockEnabled`]: stored(true) });
      // Ensuite, c'est le vrai popup, au-dessus d'un site : ce qu'il affiche.
      if (essai > 2) return void setInterval(() => chrome.storage.local.set({ essai_liste: document.body.innerText.replace(/\s+/g, " ").slice(0, 300) }), 500);
      await chrome.storage.local.set({ essai: essai + 1, essai_popup: wasm() });
      await chrome.tabs.create({ url: chrome.runtime.getURL("popup/index.html?uilocation=popout") });
    })().catch((error) => note("onglet", error));
  }
}

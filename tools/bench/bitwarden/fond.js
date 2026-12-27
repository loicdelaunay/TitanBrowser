// Ajouté avant le script de fond d'une copie de Bitwarden (mac-extensions.sh).
// Premier lancement : pose un faux compte verrouillé, sans aucune donnée réelle.
// Suivants : ouvre l'écran de verrouillage dans un onglet, sans puis avec le
// déverrouillage biométrique. Compte aussi les messages « natifs ».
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
  };
  const later = (seconds) => new Promise((done) => setTimeout(done, seconds * 1000));
  const runtime = (globalThis.browser ?? chrome).runtime;
  let messages = 0;
  try {
    const send = runtime.sendNativeMessage.bind(runtime);
    runtime.sendNativeMessage = (...args) => (messages++, send(...args));
  } catch (error) {
    messages = -1;
  }
  (async () => {
    const { essai = 0 } = await chrome.storage.local.get("essai");
    await later(3);
    if (essai === 0) await chrome.storage.local.set(account);
    if (essai === 2) await chrome.storage.local.set({ [`user_${U}_biometricSettings_biometricUnlockEnabled`]: stored(true) });
    await chrome.storage.local.set({ essai: essai + 1 });
    if (essai > 0) await chrome.tabs.create({ url: chrome.runtime.getURL("popup/index.html") });
    for (;;) {
      await chrome.storage.local.set({ essai_messages: messages });
      await later(2);
    }
  })();
}

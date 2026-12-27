chrome.runtime.onMessage.addListener((m, sender, repondre) => {
  if (m.q === 'direct') { repondre('direct'); return; }
  if (m.q === 'tard') { setTimeout(() => repondre('tard'), 50); return true; }
  if (m.q !== 'pret') return m.q === 'faux' ? false : undefined;
  const id = sender.tab.id, r = {}; const essai = (nom, f) => new Promise((fin) => { const t = Date.now(); let fait = false; const dit = (v) => { if (!fait) { fait = true; r[nom] = `${v} (${Date.now() - t} ms)`; fin(); } }; setTimeout(() => dit('JAMAIS'), 4000); try { f(dit); } catch (e) { dit('exception ' + e.message); } });
  const cb = (dit) => (v) => dit(chrome.runtime.lastError ? 'lastError ' + chrome.runtime.lastError.message : JSON.stringify(v) ?? 'undefined');
  (async () => {
    r.agent = navigator.userAgent.slice(-40); r.cadre = sender.frameId;
    await Promise.all([
      essai('direct', (d) => chrome.tabs.sendMessage(id, { q: 'direct' }, { frameId: 0 }, cb(d))),
      essai('tard', (d) => chrome.tabs.sendMessage(id, { q: 'tard' }, { frameId: 0 }, cb(d))),
      essai('muet', (d) => chrome.tabs.sendMessage(id, { q: 'muet' }, { frameId: 0 }, cb(d))),
      essai('faux', (d) => chrome.tabs.sendMessage(id, { q: 'faux' }, { frameId: 0 }, cb(d))),
      essai('vide', (d) => chrome.tabs.sendMessage(id, { q: 'vide' }, { frameId: 0 }, cb(d))),
      essai('options null', (d) => chrome.tabs.sendMessage(id, { q: 'direct' }, null, cb(d))),
      essai('options undefined', (d) => chrome.tabs.sendMessage(id, { q: 'direct' }, undefined, cb(d))),
      essai('sans options', (d) => chrome.tabs.sendMessage(id, { q: 'direct' }, cb(d))),
      essai('second écouteur', (d) => chrome.tabs.sendMessage(id, { q: 'second' }, { frameId: 0 }, cb(d))),
      essai('second écouteur, premier faux', (d) => chrome.tabs.sendMessage(id, { q: 'second2' }, { frameId: 0 }, cb(d))),
      essai('promesse muette', (d) => chrome.tabs.sendMessage(id, { q: 'muet' }, { frameId: 0 }).then((v) => d(JSON.stringify(v) ?? 'undefined'), (e) => d('rejet ' + e.message))),
      essai('promesse', (d) => chrome.tabs.sendMessage(id, { q: 'direct' }, { frameId: 0 }).then((v) => d(JSON.stringify(v) ?? 'undefined'), (e) => d('rejet ' + e.message))),
      essai('injection', (d) => chrome.scripting.executeScript({ target: { tabId: id, frameIds: [0] }, files: ['injecte.js'], injectImmediately: true, world: 'ISOLATED' }).then((v) => d(JSON.stringify(v)), (e) => d('rejet ' + e.message))),
    ]);
    await essai('injecté : direct', (d) => chrome.tabs.sendMessage(id, { q: 'injecte' }, { frameId: 0 }, cb(d)));
    await essai('injecté : tard', (d) => chrome.tabs.sendMessage(id, { q: 'injecte-tard' }, { frameId: 0 }, cb(d)));
    chrome.storage.local.set({ r });
  })();
});

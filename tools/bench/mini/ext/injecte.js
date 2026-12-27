chrome.runtime.onMessage.addListener((m, s, repondre) => { if (m.q === 'injecte') { repondre('ok'); return; } if (m.q === 'injecte-tard') { Promise.resolve().then(() => repondre('ok')); return true; } });
true;

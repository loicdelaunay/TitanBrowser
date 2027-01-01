// Une vue par boîte autorisée. Le premier relevé établit la référence sans alerter.
const base = new URL(titan.url);
const accountNumber = base.pathname.split('/')[3];
const { notify, details, filter } = titan.settings;
const words = filter.toLowerCase().split(',').map(s => s.trim()).filter(Boolean);
const accepts = m => !words.length || words.some(w => (m.from + ' ' + m.subject).toLowerCase().includes(w));
const icon = [
  [0,0,100,100,26,'ffffff'], [12,25,14,54,5,'4285f4'], [74,25,14,54,5,'34a853'],
  [12,24,16,16,7,'c5221f'], [72,24,16,16,7,'fbbc04'],
  ...Array.from({length:10},(_,i) => [21+i*5,Math.round(25+Math.min(i,9-i)*4),13,14,5,'ea4335'])
];
const text = (node,q) => node.querySelector(q)?.textContent?.trim() || '';
const address = s => s?.match(/[^\s()<>"]+@[^\s()<>"]+/)?.[0];
function identity() {
  const button = document.querySelector('a[href*="SignOutOptions"],a[href*="AccountChooser"],[aria-label*="Google"][aria-label*="@"]');
  return address(button?.getAttribute('aria-label')) || address(document.title) || 'Gmail /u/' + accountNumber;
}
function inbox() {
  if (!location.pathname.startsWith(base.pathname) || !document.querySelector('[role="main"]')) return;
  const rows = [...document.querySelectorAll('[role="main"] tr.zE')];
  const items = rows.map(row => {
    const sender = row.querySelector('[email]');
    const thread = row.querySelector('[data-legacy-thread-id]')?.getAttribute('data-legacy-thread-id');
    const from = [sender?.getAttribute('name'),sender?.getAttribute('email')].filter(Boolean).join(' · ') || text(row,'.yW');
    const subject = text(row,'.bog');
    const body = text(row,'.y2').replace(/^\s*[-–]\s*/, '');
    const key = row.querySelector('[data-legacy-message-id]')?.getAttribute('data-legacy-message-id') || [thread,from,subject,body].join('|');
    return { key, from, subject, body, thread };
  });
  const count = document.querySelector('a[href$="#inbox"]')?.closest('.TN,.aim,[role="treeitem"]')?.querySelector('.bsU,.bsV')?.textContent;
  return { account:identity(), items, count: Number(count?.replace(/\D/g,'')) || items.length };
}
// Les domaines où le flux Atom n'est pas disponible gardent le suivi de la boîte Gmail.
async function feed() {
  const res = await titan.fetch(new URL('feed/atom',base), {
    credentials:'same-origin',mode:'same-origin',redirect:'error',cache:'no-store',signal:AbortSignal.timeout(15000)
  });
  if (!res.ok) throw Error();
  const xml = new DOMParser().parseFromString(await res.text(),'application/xml');
  if (xml.documentElement.localName !== 'feed' || !xml.querySelector('fullcount')) throw Error();
  const items = [...xml.querySelectorAll('entry')].map(entry => ({
    key:text(entry,'id'), from:[text(entry,'author name'),text(entry,'author email')].filter(Boolean).join(' · '),
    subject:text(entry,'title'), body:text(entry,'summary'),
    thread:entry.querySelector('link')?.getAttribute('href')?.match(/[?&]message_id=([a-f0-9]+)/i)?.[1]
  })).filter(m => m.key);
  return {items, account:address(text(xml,'title')) || identity(), count:Number(text(xml,'fullcount')) || items.length};
}
let last, source, selected, previous, failures = 0;
const seen = new Set();
function update(data, method) {
  const {account,items,count} = data;
  if (source !== method || previous !== account) {
    selected = null;
    seen.clear();
    last = null;
  }
  previous = account;
  source = method;
  const matches = items.filter(accepts);
  const added = last && matches.find(m => !seen.has(m.key));
  for (const m of items) seen.add(m.key);
  while (seen.size > 400) seen.delete(seen.values().next().value);
  last = true;
  const message = added || matches.find(m => m.key === selected) || matches[0];
  selected = message?.key;
  if (!count || !message) return titan.browser.live();
  const show = details && message;
  const link = /^[a-f0-9]{6,32}$/i.test(message.thread || '') ? '#inbox/' + message.thread : '#inbox';
  titan.browser.live({
    label: count + (count > 1 ? ' non lus' : ' non lu'),
    badge:count > 999 ? '999+' : String(count), icon, account,
    title:show ? message.from : 'Message non lu',
    subtitle:show ? message.subject || '(sans objet)' : 'Ouvrir Gmail',
    body:show ? message.body : '', url:base.href + link, alert:!!added && notify
  });
}
let busy = false, next = 0, latestCheck = 0;
async function poll() {
  if (busy) return;
  busy = true;
  try {
    if (Date.now() >= next) {
      latestCheck = Date.now();
      next = Date.now() + 60000;
      try {
        const data = await feed();
        failures = 0;
        update(data,'atom');
        return;
      } catch {
        if (source === 'atom' && ++failures < 2) return;
        if (source !== 'dom') source = 'fallback';
      }
    }
    if (source !== 'atom') {
      const data = inbox();
      if (data) update(data,'dom');
      else if (document.readyState === 'complete') titan.browser.live();
    }
  } finally { busy = false; }
}
poll();
setInterval(poll, 8000);
// Les lignes Gmail changent aussi par notification directe. Regrouper ces
// changements sans interroger le serveur plus d'une fois toutes les 15 s.
let pending;
new MutationObserver(records => {
  if (pending || !records.some(r => r.target.closest?.('[role="main"]'))) return;
  pending = setTimeout(() => {
    pending = null;
    if (source === 'atom') next = 0;
    poll();
  }, Math.max(1000, latestCheck + 15000 - Date.now()));
}).observe(document.body,{subtree:true,childList:true,attributes:true,attributeFilter:['class']});

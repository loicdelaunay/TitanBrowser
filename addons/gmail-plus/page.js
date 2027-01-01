const { el, panel, button, status, watch, close } = titan.tools;
const rows = () => [...document.querySelectorAll('tr.zA.zE,[role="main"] tr.zE')].filter(row => row.getClientRects().length);
const sender = row => row.querySelector('[email]')?.getAttribute('email') || row.querySelector('.yW')?.textContent || '';
const subject = row => row.querySelector('.bog')?.textContent || '(sans objet)';
const matches = row => {
  const filters = titan.settings.get('filter').toLowerCase().split(',').map(s=>s.trim()).filter(Boolean);
  return !filters.length || filters.some(word => (sender(row) + ' ' + subject(row)).toLowerCase().includes(word));
};
let known, previous;
function check() {
  const account = location.pathname.match(/^\/mail\/u\/(\d+)\//)?.[1] || '0';
  if (['windows','macos'].includes(titan.platform) && !titan.app && titan.settings.get('account' + account)) {
    status();
    known = null;
    return;
  }
  const list = rows();
  const inbox = document.querySelector('a[href$="#inbox"]')?.closest('.TN,.aim,[role="treeitem"]');
  const number = inbox?.querySelector('.bsU,.bsV')?.textContent || document.title.match(/^(?:Inbox|Boîte de réception)\s*\(([\d\s,.\u202f]+)\)/i)?.[1];
  const count = number ? Number(number.replace(/\D/g,'')) : list.length;
  status(count ? count + (count > 1 ? ' non lus' : ' non lu') : '', 1);
  const ids = list.map(row => row.querySelector('[data-thread-id]')?.dataset.threadId || sender(row) + '\n' + subject(row));
  if (known && count > previous && titan.settings.get('notify')) {
    const added = list.filter((row,i) => !known.has(ids[i]) && matches(row)).length;
    if (added || (!list.length && !titan.settings.get('filter').trim())) titan.browser.toast('Gmail · Nouveaux messages');
  }
  known = new Set(ids);
  previous = count;
}
titan.commands.on('preview', () => {
  const box = panel('Gmail · Non-lus');
  const list = rows().filter(matches);
  if (!list.length) box.append('Aucun message correspondant dans la liste visible.');
  for (const row of list.slice(0,20)) {
    box.append(el('div', {class:'item'}, el('small',{text:sender(row)}), el('h3',{text:subject(row)}),
      el('p',{text:row.querySelector('.y2')?.textContent?.slice(0,160) || ''}),
      button('Ouvrir', () => { close(); row.click(); })));
  }
});
titan.onNavigate(() => { known = null; });
watch(check, 4000);

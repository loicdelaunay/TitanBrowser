const { el, link, button, panel, watch } = titan.tools;
const { storage, browser } = titan;
function repo() {
  const match = /^\/([\w.-]+\/[\w.-]+)(?:\/|$)/.exec(location.pathname);
  return match && !/^(?:settings|orgs|users|topics|marketplace|features|notifications|explore)\//.test(match[1]) ? match[1] : '';
}
async function request(path) {
  const response = await titan.fetch('https://api.github.com/repos/' + path);
  if (!response.ok) throw Error(response.status === 403 ? 'Quota API GitHub atteint' : 'Dépôt public ou fichier indisponible');
  return response.json();
}
const favorites = async () => await storage.get('favorites') || [];
async function toggle(name) {
  if (!name) return browser.toast('Ouvrez un dépôt GitHub');
  const list = await favorites();
  const exists = list.includes(name);
  if (!exists && list.length >= 12) return browser.toast('Douze favoris maximum');
  await storage.set('favorites', exists ? list.filter(n => n !== name) : [name,...list]);
  browser.toast(exists ? 'Favori retiré' : 'Favori ajouté');
}
titan.commands.on('favorite', () => toggle(repo()));
async function latest(name, notify) {
  const release = await request(name + '/releases/latest');
  const key = 'release:' + name;
  const previous = await storage.get(key);
  if (previous !== release.tag_name) {
    await storage.set(key, release.tag_name);
    if (previous && notify) browser.toast(name + ' · Nouvelle version ' + release.tag_name);
  }
  return release;
}
async function dashboard() {
  const box = panel('GitHub · Tableau de bord');
  const name = repo();
  const list = await favorites();
  if (name) box.append(button((list.includes(name) ? 'Retirer ' : 'Ajouter ') + name, async () => { await toggle(name); await dashboard(); }));
  if (!list.length) box.append('Ajoutez un dépôt à vos favoris pour retrouver ses publications et compilations.');
  box.append(el('small',{text:'Les détails utilisent l’API publique de GitHub, sans identifiants.'}));
  for (const project of list) {
    const base = 'https://github.com/' + project;
    const details = el('div',{class:'item'},link(project, base),
      el('div',{class:'row'}, link('Actions',base + '/actions'),link('Versions',base + '/releases'),
        button('Retirer',async () => { await toggle(project); await dashboard(); })));
    box.append(details);
    latest(project, false).then(r => details.append(link('Version ' + r.tag_name,base+'/releases/latest')))
      .catch(() => details.append(el('small',{text:'Aucune version publique accessible'})));
    request(project + '/actions/runs?per_page=1').then(data => {
      const job = data.workflow_runs?.[0];
      if (job) details.append(link(job.name + ' · ' + (job.conclusion || job.status),base + '/actions/runs/' + job.id));
    }).catch(() => details.append('Actions indisponibles'));
  }
}
titan.commands.on('dashboard',dashboard);
watch(async () => {
  if (!titan.settings.get('releases') || document.hidden) return;
  const list = await favorites();
  const next = await storage.get('next');
  if (next > Date.now() || !list.length) return;
  await storage.set('next', Date.now() + 30*60*1000);
  for (const project of list) await latest(project, true).catch(() => {});
}, 60000);

const encode = path => path.split('/').map(encodeURIComponent).join('/');
let dock;
function explorer() {
  if (dock?.isConnected) { titan.tools.close(); dock = null; return; }
  const project = repo();
  if (!project) return browser.toast('Ouvrez un dépôt GitHub');
  const box = dock = panel('GitHub · Fichiers', true);
  box.parentElement.style.left = '12px';
  const base = 'https://github.com/' + project;
  const parts = location.pathname.split('/');
  const branch = ['blob','tree'].includes(parts[3]) ? parts[4] : '';
  const ref = branch ? '?ref=' + branch : '';
  let listing = 0, previewId = 0, timer;
  const cache = new Map();
  async function file(item) {
    if (item.size > 650000) throw Error('Aperçu limité à 650 ko');
    if (!cache.has(item.path)) {
      cache.set(item.path, request(project + '/contents/' + encode(item.path) + ref).then(data => {
        if (data.encoding !== 'base64') throw Error('Fichier indisponible');
        const bytes = Uint8Array.from(atob(data.content), char => char.charCodeAt(0));
        if (bytes.includes(0)) throw Error('Fichier binaire');
        return new TextDecoder().decode(bytes);
      }));
    }
    return cache.get(item.path);
  }
  async function show(path) {
    const turn = ++listing;
    clearTimeout(timer);
    previewId++;
    const files = el('div');
    const preview = el('pre',{text:'Survolez un fichier pour le prévisualiser.'});
    const search = el('input',{placeholder:'Filtrer dans ce dossier', 'aria-label':'Filtrer'});
    box.replaceChildren(link(project,base),search,preview);
    if (path) box.append(button('↑ ' + path, () => show(path.split('/').slice(0,-1).join('/'))));
    box.append(files);
    files.textContent = 'Chargement…';
    try {
      const list = await request(project + '/contents/' + encode(path) + ref);
      if (turn !== listing) return;
      const draw = () => {
        files.replaceChildren();
        const filtered = list.filter(entry => entry.name.toLowerCase().includes(search.value.toLowerCase()));
        for (const item of filtered.sort((a,b) => a.type.localeCompare(b.type))) {
          if (item.type === 'dir') {
            files.append(button('▸ ' + item.name, () => show(item.path)));
            continue;
          }
          const open = link(item.name, item.html_url);
          const inspect = async () => {
            const id = ++previewId;
            try {
              const content = await file(item);
              if (id === previewId) preview.textContent = content.slice(0,4000);
            } catch (e) { if (id === previewId) preview.textContent = e.message; }
          };
          open.addEventListener('mouseenter', () => { timer = setTimeout(inspect,420); });
          open.addEventListener('mouseleave', () => clearTimeout(timer));
          const copy = async value => { await navigator.clipboard.writeText(value); browser.toast('Copié'); };
          files.append(el('div',{class:'item'}, open, el('div',{class:'row'}, button('Aperçu',inspect),
            button('Chemin',() => copy(item.path)), button('Contenu',async () => copy(await file(item))),
            button('Lien',() => copy(item.html_url)))));
        }
      };
      search.addEventListener('input',draw);
      draw();
    } catch (e) { files.textContent = e.message; }
  }
  show('');
}
titan.commands.on('explorer', explorer);
function reopen() {
  if (titan.settings.get('pinned') && repo() && !dock?.isConnected) explorer();
}
titan.onNavigate(reopen);
titan.settings.onChange((settings, keys) => {
  if (!keys.includes('pinned')) return;
  if (!settings.pinned && dock?.isConnected) titan.tools.close();
  else reopen();
});
reopen();

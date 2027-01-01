// ZIP sans compression. Les noms sont relatifs au dossier, en UTF-8.
function archive(entries) {
  const local = [], central = [];
  let offset = 0, size = 0;
  const encoder = new TextEncoder();
  for (const { path, bytes } of entries) {
    const name = encoder.encode(path);
    let crc = -1;
    for (const byte of bytes) {
      crc ^= byte;
      for (let i=0; i<8; i++) crc = (crc >>> 1) ^ ((crc & 1) ? 0xedb88320 : 0);
    }
    const header = new DataView(new ArrayBuffer(30));
    header.setUint32(0,0x04034b50,true);
    header.setUint16(4,20,true);
    header.setUint16(6,0x800,true);
    header.setUint16(12,33,true);
    header.setUint32(14,~crc,true);
    header.setUint32(18,bytes.length,true);
    header.setUint32(22,bytes.length,true);
    header.setUint16(26,name.length,true);
    local.push(header,name,bytes);
    const index = new DataView(new ArrayBuffer(46));
    index.setUint32(0,0x02014b50,true);
    index.setUint16(4,20,true);
    new Uint8Array(index.buffer,6,26).set(new Uint8Array(header.buffer,4));
    index.setUint32(42,offset,true);
    central.push(index,name);
    offset += 30 + name.length + bytes.length;
    size += 46 + name.length;
  }
  const end = new DataView(new ArrayBuffer(22));
  end.setUint32(0,0x06054b50,true);
  end.setUint16(8,entries.length,true);
  end.setUint16(10,entries.length,true);
  end.setUint32(12,size,true);
  end.setUint32(16,offset,true);
  return new Blob([...local,...central,end],{type:'application/zip'});
}
let busy = false;
titan.commands.on('folder',async () => {
  if (busy) return;
  const match = /^\/([\w.-]+\/[\w.-]+)\/tree\/([^/]+)\/(.+)/.exec(location.pathname);
  if (!match) return titan.browser.toast('Ouvrez un sous-dossier public sur GitHub');
  const [,repo,ref,folder] = match;
  const root = decodeURIComponent(folder).replace(/\/$/,'') + '/';
  const base = 'https://api.github.com/repos/' + repo + '/git/';
  async function get(path) {
    const response = await titan.fetch(base + path);
    if (!response.ok) throw Error('API GitHub indisponible, dépôt privé ou quota atteint');
    return response.json();
  }
  busy = true;
  const main = titan.tools.panel('GitHub · Télécharger');
  const progress = titan.dom.create('p',{text:'Lecture du dossier…'});
  main.append(root,progress);
  try {
    const tree = await get('trees/' + ref + '?recursive=1');
    const files = tree.tree.filter(item => item.path.startsWith(root));
    if (tree.truncated || files.some(f => f.type === 'commit' || f.mode === '120000')) throw Error('Arbre incomplet, sous-module ou lien symbolique.');
    const blobs = files.filter(f => f.type === 'blob');
    if (!blobs.length) throw Error('Ce dossier est vide ou inaccessible');
    if (blobs.length > 40 || blobs.some(f => f.size > 5e6) || blobs.reduce((n,f)=>n+f.size,0) > 25e6)
      throw Error('Limite de 40 fichiers, 5 Mo par fichier et 25 Mo au total.');
    const entries = [];
    for (const file of blobs) {
      if (!main.isConnected) return;
      const path = file.path.slice(root.length);
      if (path.split('/').some(part => !part || part === '.' || part === '..' || /[\\:\0]/.test(part))) throw Error('Chemin invalide');
      progress.textContent = (entries.length + 1) + ' / ' + blobs.length + ' · ' + path;
      const data = await get('blobs/' + file.sha);
      if (data.encoding !== 'base64') throw Error('Format non pris en charge');
      const bytes = Uint8Array.from(atob(data.content), c => c.charCodeAt(0));
      if (bytes.length !== file.size) throw Error('Fichier incomplet');
      entries.push({path,bytes});
    }
    progress.textContent = entries.length + ' fichiers prêts';
    main.append(titan.tools.button('Enregistrer le ZIP',() => {
      const href = URL.createObjectURL(archive(entries));
      const link = titan.dom.create('a',{href,download:root.split('/').at(-2) + '.zip'});
      main.append(link);
      link.click();
      link.remove();
      setTimeout(() => URL.revokeObjectURL(href),60000);
    }));
  } catch (e) { progress.textContent = e.message; }
  finally { busy = false; }
});

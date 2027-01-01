// Dessins en coordonnées locales, communs aux documents et aux tâches.
function island(send, initial = null, isShown = () => true) {
  let previous = '', last = initial, timer;
  function show(label, options = {}) {
    if (!label) {
      previous = '';
      return send(null);
    }
    const { color='8dbbfa', kind='chart', title=location.hostname, subtitle='', body='', badge='',
      progress, step, follow=null, alert=false } = options;
    const rect = (x,y,w,h,r=4,c=color) => [x,y,w,h,r,c];
    const dot = (x,y) => rect(x,y,16,16,8);
    const marks = {
      parcel:[rect(19,22,62,56,6),rect(46,22,9,24,1,'162537'),rect(29,60,19,7,2,'162537')],
      truck:[rect(9,24,47,37),rect(59,37,29,24),dot(20,65),dot(63,65)],
      code:[dot(25,17),rect(30,26,6,47),dot(25,68),dot(62,17),rect(67,27,6,26),rect(32,49,41,6)],
      shield:[rect(21,19,58,43,12),rect(31,52,38,19,8),dot(42,64),rect(36,36,28,8,4,'162537')],
      editor:[rect(17,17,28,28),rect(55,17,28,28),rect(17,55,28,28),rect(61,62,22,21)],
      search:[rect(16,16,53,53,26),rect(25,25,35,35,17,'162537'),rect(59,59,15,15,6),rect(68,68,16,16,6)],
      play:Array.from({length:9},(_,i)=>rect(29+i*5,20+i*3,7,60-i*6,3)),
      music:[rect(27,24,8,48),rect(27,19,47,11),rect(67,24,7,41),rect(13,62,22,18,9),rect(52,55,22,18,9)],
      chart:[rect(17,54,15,26),rect(42,35,15,45),rect(67,17,15,63)],
    };
    const icon = [rect(0,0,100,100,26,'162537'),...(marks[kind] || marks.chart)];
    let graph = options.graph || [];
    if (step != null) {
      graph = Array.from({length:4},(_,i)=>rect(i*76,17,71,12,6,i<step?color:'657080'));
    } else if (Number.isFinite(progress)) {
      const amount = Math.round(Math.min(1,Math.max(0,progress))*300);
      graph = [rect(0,19,300,10,5,'58616c')];
      if (amount) graph.push(rect(0,19,amount,10,5));
    }
    const card = {label,title,subtitle,body,badge:String(badge),icon,graph,follow,step};
    const key = JSON.stringify(card);
    if (key === previous && isShown()) return;
    previous = key;
    last = card;
    send({...card,alert:!!alert});
  }

  function playback(getTitle, color, kind='play') {
    function refresh() {
      const v = document.querySelector('video,audio');
      if (!v || v.ended || v.paused || !v.currentTime) return show();
      const title = getTitle() || document.title;
      const duration = Number.isFinite(v.duration) && v.duration > 0 ? v.duration : 0;
      const clock = t => Math.floor(t/60)+':'+String(Math.floor(t%60)).padStart(2,'0');
      const subtitle = duration ? clock(v.currentTime)+' / '+clock(duration) : 'En direct';
      show(title.slice(0,60), {title,kind,color,subtitle,progress:duration?v.currentTime/duration:null,
        badge:v.playbackRate+'×'});
    }
    for (const event of ['playing','pause','ended','ratechange','seeked']) document.addEventListener(event,refresh,true);
    setInterval(refresh,5000);
    refresh();
  }

  // Contrôle immédiat dans la vue de fond puis relecture du même document.
  // Une page dynamique peut n'avoir aucune donnée dans sa réponse HTML.
  function observe(read, seconds=60) {
    const delay = Math.min(3600,Math.max(10,Number(seconds)||60))*1000;
    let busy = false, done = false;
    async function run(remote) {
      if (busy || done) return;
      busy = true;
      try {
        let doc = document;
        if (remote) {
          const res = await titan.fetch(titan.url,{mode:'same-origin',cache:'no-store',redirect:'error',signal:AbortSignal.timeout(15000)});
          if (!res.ok || !res.headers.get('content-type')?.includes('text/html')) throw Error();
          const html = await res.text();
          try { doc = new DOMParser().parseFromString(html,'text/html'); }
          catch { doc = document; } // Trusted Types : conserver le DOM vivant.
        }
        let result = await read(doc);
        if (result === false && doc !== document) result = await read(document);
        if (result === 'done') { done = true; clearInterval(timer); }
        if (result === false && remote) show('Élément introuvable',{subtitle:'Ouvrez la page pour vérifier le suivi.'});
      } catch {
        if (remote) show('Lecture impossible',{subtitle:'Nouvelle tentative au prochain relevé.'});
      } finally { busy = false; }
    }
    run(false);
    const retry = setTimeout(()=>run(false),4000);
    timer = setInterval(()=>{clearTimeout(retry);return run(true);},delay);
    setInterval(()=>send(last ? {...last,alert:false} : null),30000);
  }
  async function digest(text) {
    const bytes = new TextEncoder().encode(text);
    if (crypto.subtle) {
      const hash = await crypto.subtle.digest('SHA-256', bytes);
      return Array.from(new Uint8Array(hash), x => x.toString(16).padStart(2, '0')).join('');
    }
    // Simple repère pour les pages HTTP sans Web Crypto.
    return String(bytes.reduce((n, b) => Math.imul(n ^ b, 16777619) >>> 0, 2166136261));
  }
  function amount(raw) {
    const text = raw.replace(/[\s\u00a0\u202f]/g, '').replace(/(\d)€(\d{2})$/, '$1,$2€');
    const parts = text.match(/\d+(?:[.,]\d+)*/g);
    if (parts?.length !== 1) return null;
    const number = parts[0].replace(/[,.](?=\d{3}(?:[.,]|$))/g,'').replace(',', '.');
    const value = Number(number);
    if (!Number.isFinite(value) || value < 0) return null;
    const unit = text.match(/€|£|\$|EUR|GBP|USD|CAD|CHF/i)?.[0].toUpperCase() || '';
    return { value, unit };
  }
  function chart(values) {
      const recent = values.map(value=>({value}));
      const low = Math.min(...recent.map(p=>p.value));
      const high = Math.max(...recent.map(p=>p.value));
      const step = Math.floor(300 / recent.length);
      const graph = recent.length < 2 ? [] : recent.map((p,i) => {
        const height = 6 + Math.round(40 * (p.value-low) / (high-low || 1));
        return [i*step+1,48-height,step-3,height,3,i===recent.length-1 ? '27b884' : '679bdd'];
      });
      return graph;
  }
  function followPrice() {
    const {path,unit,values,limit} = initial.follow;
    observe(doc => {
      const node = doc.querySelector(path);
      const price = node && amount(node.textContent || node.content || '');
      if (!price || price.unit !== unit) return false;
      const previous = values.at(-1);
      const hit = limit != null && price.value <= limit;
      if (price.value !== previous) values.push(price.value);
      if (values.length > 24) values.shift();
      const format = n => n.toLocaleString('fr-FR',{minimumFractionDigits:2})+' '+unit;
      show((hit?'Seuil atteint · ':'')+format(price.value),{title:initial.title,subtitle:'Minimum récent · '+format(Math.min(...values)),
        body:location.hostname,graph:chart(values),alert:price.value < previous && (hit || limit == null)});
    });
  }
  return {show, playback, observe, amount, digest, chart, followPrice};
}

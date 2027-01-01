import assert from 'node:assert/strict';

// Scripts produits par le registre Rust, sessions fictives et horloge contrôlée.
export async function testBackground({bridge,browser,source,check}) {
  const name = 'gmail-plus';
  const original = await bridge(source(name),false);
  assert.deepEqual(original.workers,[]);
  original.close();
  const host = await bridge(source(name),false,'live',{[name]:{settings:{account0:true,account1:true}}});
  const context = await browser.newContext();
  try {
    assert.equal(host.workers.length,2);
    const worker = async (spec,n) => {
      const page = await context.newPage();
      await page.addInitScript(({script, n}) => {
        let now = 100000;
        Date.now = () => now;
        let poll;
        window.setInterval = fn => { poll = fn; };
        window.tick = async () => { now += 65000; await poll(); };
        window.mail = 'ancien';
        window.events = [];
        window.ipc = {postMessage: m => window.events.push(m)};
        window.fetch = async url => {
          if (!String(url).endsWith('/u/'+n+'/feed/atom') || window.fail) return new Response('',{status:403});
          const entries = window.mail ? '<entry><id>'+window.mail+'</id><title>Objet '+window.mail+'</title><author><name>Test</name><email>demo@example.org</email></author><summary>Extrait</summary><link href="?message_id=1234abcd"/></entry>' : '';
          return new Response('<feed xmlns="http://purl.org/atom/ns#"><title>Gmail - Inbox for test'+n+'@example.org</title><fullcount>'+(entries?1:0)+'</fullcount>'+entries+'</feed>');
        };
        (0,eval)(script);
      },{script:spec.script,n});
      await page.route('**/*',route=>route.fulfill({contentType:'text/html',body:'<main role="main"></main>'}));
      await page.goto(spec.url);
      await page.waitForFunction(()=>window.events.length>0,undefined,{timeout:4000});
      const latest = async () => {
        const raw = await page.evaluate(()=>window.events.at(-1));
        assert(raw.startsWith(spec.id+':'));
        return JSON.parse(raw.slice(spec.id.length+1));
      };
      return {page,latest};
    };
    const a = await worker(host.workers[0],0);
    const b = await worker(host.workers[1],1);
    assert.equal((await a.latest()).alert,false);
    await b.page.evaluate(async()=>{window.mail='nouveau'; await window.tick();});
    const card = await b.latest();
    assert.equal(card.alert,true);
    assert.equal(card.account,'test1@example.org');
    assert.equal(card.subtitle,'Objet nouveau');
    assert.equal(card.body,'Extrait');
    assert.equal(card.url,'https://mail.google.com/mail/u/1/#inbox/1234abcd');
    assert(card.icon.length>5);
    assert.equal((await a.latest()).account,'test0@example.org');
    await b.page.evaluate(()=>window.tick());
    assert.equal((await b.latest()).alert,false);
    await b.page.evaluate(async()=>{window.mail=''; await window.tick();});
    assert.equal(await b.latest(),null);
    check('Gmail · deux comptes, alerte unique à compteur constant et retrait après lecture',true);
    await a.page.evaluate(async()=>{
      window.fail=true;
      await window.tick(); await window.tick();
      document.querySelector('main').innerHTML='<table><tr class="zE"><td><span email="exp@example.org"></span><span class="bog">Relance</span></td></tr></table>';
      await window.tick();
    });
    assert.equal((await a.latest()).subtitle,'Relance');
    assert.equal((await a.latest()).alert,true);
    check('Gmail · repli sur la boîte de réception sans flux Atom',true);
    const price = {path:'#price',values:[100],unit:'€',limit:null};
    for (const [id,url,follow,html,label] of [
      ['uber-eats','https://www.ubereats.com/fr/orders/test',{},'<h1>Votre livreur est en route</h1>',/En route/],
      ['colis','https://www.laposte.fr/suivi',{last:'Préparation'},'<h1>En transit</h1>',/En transit/],
      ['github','https://github.com/demo/projet/actions/runs/10',{repo:'demo/projet'},
        '<div class="actions-workflow-stats"><span class="text-small">Status</span><b>Success</b></div>',/réussie/],
      ['twitch','https://www.twitch.tv/drops/inventory',{value:80},'<div role="progressbar" aria-valuenow="100"></div>',/100 %/],
      ['amazon-plus','https://www.amazon.fr/dp/1234567890',price,'<span id="price">45 €</span>',/45,00/],
      ['price-tracker','https://shop.test/produit',price,'<span id="price">35 €</span>',/35,00/],
      ['site-watcher','https://shop.test/produit',{path:'#stock',last:'old'},'<span id="stock">En stock</span>',/modifiée/],
      ['auto-refresh','https://shop.test/produit',{query:'disponible',count:0},'<p>Disponible</p>',/trouvé/],
      ['leboncoin-plus','https://www.leboncoin.fr/recherche',{seen:{120:50}},
        '<article><a href="/ad/test/120">Vélo</a><p data-test-id="price">40 €</p></article>',/1 baisse/],
    ]) {
      const pin = await bridge(source(id),false,'pin',{}, {url, card:{label:'origine',title:'Produit',follow}});
      const page = await context.newPage();
      try {
        const [spec] = pin.workers;
        assert(spec?.pinned,id);
        await page.addInitScript(({script,id})=>{
          window.ipc = {postMessage: s => { if (s.startsWith(id+':')) window.last = JSON.parse(s.slice(id.length+1)); }};
          window.setInterval = (fn,delay) => { if (delay===60000) window.poll = fn; };
          (0,eval)(script);
        },spec);
        await page.route('**/*',route=>route.fulfill({contentType:'text/html; charset=utf-8',body:html}));
        await page.goto(url);
        await page.waitForFunction(()=>window.last,undefined,{timeout:4000});
        const current = await page.evaluate(()=>window.last);
        assert.match(current.label,label,id);
        assert(current.icon.length>1,id);
        if (id==='price-tracker') {
          await page.route('**/*',route=>route.fulfill({contentType:'text/html; charset=utf-8',body:'<span id="price">32 €</span>'}));
          await page.evaluate(()=>window.poll());
          const next = await page.evaluate(()=>window.last);
          assert.match(next.label,/32,00/);
          assert.equal(next.alert,true);
          assert.equal(next.graph.length,3);
        }
        check(id+' · suivi sans onglet',true);
      } finally { await page.close(); pin.close(); }
    }
  } finally { await context.close(); host.close(); }
}

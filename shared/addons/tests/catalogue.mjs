// Les pages et réponses externes sont simulées, le pont et les addons sont réels.
import assert from 'node:assert/strict';
import fs from 'node:fs/promises';

export async function testCatalogue({ bridge, browser, check, html, open, source }) {
  async function test(id, url, content, run, mock = () => ({})) {
    const host = await bridge(source(id), false, id);
    const door = /"door":"(\w+)"/.exec(host.scripts[0])[1];
    let tab;
    try {
      tab = await open(browser, { ...host, send: async (page, body) => {
        const message = JSON.parse(body.slice('__tf_addon:'.length));
        if (message.m !== 'fetch') return host.send(page, body);
        const value = { status:200, url:message.url, body:JSON.stringify(mock(message.url)) };
        return { script:'window[' + JSON.stringify(door) + '](' + JSON.stringify({ n:message.n, value }) + ')' };
      } }, url, (request, resource) => resource.resourceType() === 'document' && request.host === new URL(url).host ? html(content) : null);
      const { page } = tab;
      page.setDefaultTimeout(7500);
      const send = data => page.evaluate(([door,data]) => window[door](data), [door,data]);
      const command = name => send({ command:name });
      const wait = async (type, part) => {
        for (let i=0; i<100; i++) {
          if (host.actions.some(a => a.action === type && a.text?.includes(part))) return;
          await page.waitForTimeout(100);
        }
        throw Error(type + ' ' + part + ' absent : ' + JSON.stringify(host.actions.map(a => a.text)));
      };
      await run({ page, command, send, wait, actions:host.actions });
      check('Catalogue · ' + id, true);
    } catch (e) {
      check('Catalogue · ' + id, false, e.stack);
    } finally { await tab?.close(); host.close(); }
  }
  const shop = 'https://exemple.test/produit';
  const price = '<title>Casque</title><p id="prix">1 249,90 €</p>';
  await test('price-tracker',shop,price, async ({page,command,wait,actions}) => {
    await command('track');
    await page.click('#prix');
    await page.getByText('Historique local').waitFor();
    await page.getByRole('button',{name:'Fermer'}).click();
    await page.locator('#prix').evaluate(n => n.textContent = '950 €');
    await wait('toast','Baisse');
    await wait('live','950');
    assert.equal(actions.findLast(a=>a.action==='live').card.graph.length,2);
    await command('stop');
  });
  await test('site-watcher',shop,price,async ({page,command,wait,send}) => {
    await send({settings:{interval:10,remote:false}});
    await command('select');
    await page.click('#prix');
    await wait('toast','activée');
    await page.evaluate(() => document.querySelector('#prix').textContent = 'Indisponible');
    await wait('toast','Changement');
    await command('stop');
    await wait('toast','arrêtée');
  });
  await test('custom-website',shop,price,async ({page,command}) => {
    await command('hide');
    await page.click('#prix');
    await page.locator('#prix').waitFor({state:'hidden'});
    await page.reload();
    await page.locator('#prix').waitFor({state:'hidden'});
    await command('undo');
    await page.locator('#prix').waitFor();
    await command('move');
    await page.click('#prix');
    await page.mouse.click(100,160);
    await page.waitForFunction(() => document.querySelector('#prix').style.translate !== '');
    await command('reset');
    assert.equal(await page.locator('#prix').evaluate(n=>n.style.translate),'');
  });
  await test('anti-spoiler',shop,'<article><img alt="Titre secret"><h2>Fin secrète du jeu secret</h2></article><p>Visible</p>',async ({page,send}) => {
    await send({settings:{words:'secret',images:true}});
    await page.locator('article[data-tf-spoiler]').waitFor();
    assert.equal(await page.locator('p[data-tf-spoiler]').count(),0);
    await page.click('article');
    await page.locator('p').evaluate(p => p.textContent = 'Autre texte');
    await page.waitForTimeout(400);
    assert.equal(await page.locator('[data-tf-spoiler]').count(),0);
  });
  await test('auto-refresh',shop,price,async ({page,command,wait,send}) => {
    await send({settings:{delay:10,max:2}});
    await command('start');
    await page.locator('input').fill('Casque dispo');
    await page.getByText('Démarrer').click();
    await wait('live','Recherche');
    assert(!String(await page.evaluate(()=>sessionStorage.getItem('titanfox:auto-refresh'))).includes('casque'));
    await page.waitForEvent('load',{timeout:20000});
    await page.waitForFunction(()=>performance.getEntriesByType('navigation')[0]?.type==='reload');
    await page.locator('#prix').evaluate(n=>n.textContent='Casque disponible');
    await wait('live','Texte trouvé');
    assert.equal(await page.evaluate(()=>sessionStorage.getItem('titanfox:auto-refresh')),null);
  });
  await test('amazon-plus','https://www.amazon.fr/dp/0123456789',
    '<h1 id="productTitle">Livre</h1><div id="corePrice_feature_div"><span class="a-price"><span class="a-offscreen">23,45 €</span></span></div><div class="AdHolder">Pub</div>',
    async ({page,command,wait,actions}) => {
      await wait('live','23,45');
      assert.equal(actions.find(a => a.action==='live').card.graph.length,0);
      assert.equal(await page.locator('.AdHolder').isVisible(),false);
      await command('history');
      await page.getByText('Historique local').waitFor();
    });
  await test('colis','https://www.laposte.fr/outils/suivre-vos-envois?suivi=demo','<h1>En cours de livraison</h1>',async ({page,wait}) => {
    await wait('live','En livraison');
    await page.locator('h1').evaluate(n=>n.textContent='Colis livré');
    await wait('toast','Livré');
  });
  await test('leboncoin-plus','https://www.leboncoin.fr/recherche?text=test',
    '<article><a href="/ad/test/120">Vélo</a><p data-test-id="price">50 €</p></article>',async ({page,command,wait}) => {
      await page.waitForTimeout(400);
      await command('toggle');
      await wait('live','Recherche suivie');
      await page.locator('p').evaluate(p=>p.textContent='40 €');
      await wait('toast','1 baisse');
    });
  await test('gmail-plus','https://mail.google.com/mail/u/0/#inbox',
    '<title>Inbox (3)</title><table><tr class="zA zE"><td><span email="exp@example.test"></span><span class="bog">Confidentiel</span></td></tr></table>',
    async ({page,command,wait,actions}) => {
      await wait('status','3 non lus');
      await command('preview');
      await page.locator('[data-titan-panel] h3').waitFor();
      assert(!JSON.stringify(actions).includes('Confidentiel'));
    });
  await test('netflix-plus','https://www.netflix.com/watch/1','<title>Film</title><video></video><button data-uia="player-skip-intro" onclick="this.remove()">Passer</button>',
    async ({page,command}) => {
      await page.locator('[data-uia]').waitFor({state:'detached'});
      await command('rating');
      await page.getByRole('button',{name:'Chercher'}).click();
      await page.getByText('8.4/10',{exact:false}).waitFor();
    },()=>({metas:[{id:'tt1234',name:'Film',imdbRating:'8.4'}]}));
  await test('anime-plus','https://www.crunchyroll.com/fr/watch/abc','<title>Épisode spécial</title>',async ({page,command,wait}) => {
    await command('done');
    await wait('live','Épisode vu');
    await command('library');
    await page.getByRole('link',{name:'Épisode spécial'}).waitFor();
    await page.getByText('Oublier').click();
  });
  await test('twitch','https://www.twitch.tv/drops/inventory','<div role="progressbar" aria-valuenow="48"></div>',async ({page,command,wait}) => {
    await wait('live','48');
    await command('multi');
    await page.locator('input').fill('alpha, beta');
    await page.getByText('Ouvrir la mosaïque').click();
    assert.equal(await page.locator('iframe').count(),2);
  });
  await test('github','https://github.com/demo/projet/tree/main/src','<title>projet</title>',async ({page,command,wait,send}) => {
    await command('favorite');
    await wait('toast','Favori ajouté');
    await command('dashboard');
    await page.getByText('Version v2').waitFor();
    await command('explorer');
    await page.getByText('Aperçu',{exact:true}).click();
    await page.getByText('Bonjour',{exact:true}).waitFor();
    await command('folder');
    const capture = page.waitForEvent('download');
    await page.getByText('Enregistrer le ZIP').click();
    const download = await capture;
    assert.equal(download.suggestedFilename(),'src.zip');
    const data = await fs.readFile(await download.path());
    assert.equal(data.readUInt32LE(0),0x04034b50);
    assert(data.includes('Bonjour'));
    await page.getByText('Fermer',{exact:true}).click();
    await send({settings:{pinned:true}});
    await page.getByText('Aperçu',{exact:true}).waitFor();
    await page.getByText('Fermer',{exact:true}).click();
    await page.evaluate(() => history.pushState({}, '', '/demo/projet/tree/main/lib'));
    await page.getByText('Aperçu',{exact:true}).waitFor();
  },url=>{
    if (url.includes('/releases/')) return {tag_name:'v2'};
    if (url.includes('/actions/')) return {workflow_runs:[]};
    if (url.includes('/trees/')) return {tree:[{path:'src/test.txt',type:'blob',sha:'abcd',size:7}]};
    if (url.endsWith('/contents/?ref=main')) return [{path:'test.txt',name:'test.txt',size:7,type:'file',html_url:'https://github.com/demo/projet'}];
    return {encoding:'base64',content:'Qm9uam91cg=='};
  });
}

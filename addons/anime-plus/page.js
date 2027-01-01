const { el, link, button, panel, watch, status, digest } = titan.tools;
const { settings, storage } = titan;
const calendar = location.hostname.includes('crunchyroll') ? 'https://www.crunchyroll.com/fr/simulcastcalendar' :
  'https://animationdigitalnetwork.com/fr/agenda';
const episode = () => /\/(watch|video|videos)\//.test(location.pathname);
const player = () => document.querySelector('video');
const path = () => location.origin + location.pathname;
const id = async () => 'episode:' + await digest(path());
let playing, last = -1, current, finished;
const skipped = new WeakSet();
function intro(manual) {
  const node = [...document.querySelectorAll('button,[role="button"]')].find(n => n.getClientRects().length &&
    /skip intro|passer (?:le générique|l.intro)|ignorer l.intro/i.test(n.innerText + ' ' + n.getAttribute('aria-label')));
  if (node && !skipped.has(node)) { skipped.add(node); node.click(); }
  else if (manual && player()) player().currentTime += settings.get('duration');
}
async function record(done = false) {
  if (!episode()) return;
  const v = player();
  const url = path();
  const key = await id();
  if (path() !== url) return;
  const duration = Math.floor(v?.duration || 0);
  const position = Math.floor(v?.currentTime || 0);
  const seen = done || (duration > 0 && position >= duration * .95);
  if (seen) finished = url;
  await storage.set(key, { url, title:document.title.slice(0,180), position, duration, seen, time:Date.now() });
  titan.tools.show(seen ? 'Épisode vu' : 'Lecture ' + Math.floor(position/60) + ' min',{
    title:document.title,kind:'play',color:'ffab6e',progress:seen?1:position/duration,
    subtitle:seen?'Épisode terminé':Math.ceil((duration-position)/60)+' min restantes'});
}
watch(async () => {
  if (!episode()) return;
  const v = player();
  if (settings.get('skip')) intro(false);
  if (!v || !Number.isFinite(v.duration) || v.duration < 60) return;
  if (playing !== v || current !== path()) {
    playing = v;
    current = path();
    last = -1;
    const saved = await storage.get(await id());
    if (v !== player() || current !== path()) return;
    if (saved && !saved.seen && settings.get('resume') && v.currentTime < 10 && saved.position < v.duration) v.currentTime = saved.position;
  }
  if (finished === path() || v.currentTime < 5 || Math.abs(last - v.currentTime) < 10) return;
  last = v.currentTime;
  await record();
}, 2000);
titan.commands.on('intro', () => intro(true));
titan.commands.on('done', async () => {
  if (!episode()) return titan.browser.toast('Ouvrez un épisode');
  await record(true);
});
titan.commands.on('library', async () => {
  const box = panel('Anime+ · Épisodes');
  box.append(link('Calendrier des sorties', calendar));
  const records = Object.entries(await storage.all()).filter(([k,v]) => k.startsWith('episode:') && v?.url?.startsWith(location.origin + '/'));
  if (!records.length) box.append('Aucun épisode enregistré sur ce service.');
  for (const [k,v] of records.sort((a,b) => b[1].time-a[1].time).slice(0,100)) {
    const row = el('div',{class:'item'},link(v.title,v.url),el('small',{text:v.seen ? 'Vu' : Math.floor(v.position/60)+' min'}),
      button('Oublier',async () => { await storage.remove(k); row.remove(); }));
    box.append(row);
  }
});

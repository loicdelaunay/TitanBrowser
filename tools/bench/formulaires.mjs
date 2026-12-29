// Partie « formulaires » d'onglets.mjs : adresses et cartes bancaires, de bout
// en bout sous Windows. De vraies frappes et de vrais clics, dans la page et
// dans les panneaux de TitanFox ; l'adresse est inventée, la carte un numéro
// d'essai public.
//
// Sans Windows Hello (machines d'essai), la carte est remplie sans
// confirmation : cette étape-là reste à voir sur un vrai ordinateur.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const STYLE = '<style>body{margin:0;font:16px sans-serif}input,select{display:block;box-sizing:border-box;width:320px;height:36px;margin:0 0 14px 200px;font-size:16px}h1{font-size:20px;margin:16px 200px}iframe{display:block;margin:0 0 0 180px;border:0;width:420px;height:330px}</style>';
const input = (name, token) => `<input name="${name}" autocomplete="${token}">`;
const card = `${input('num', 'cc-number')}${input('exp', 'cc-exp')}${input('cvc', 'cc-csc')}`;

/** Page servie pour `url`, ou `null` si elle n'est pas de cette partie. `other` : un autre site. */
export function formPage(url, other) {
  const pages = {
    // Sans `autocomplete` : reconnue à ses libellés, liste du pays comprise.
    '/formulaires/adresse': `<h1>Livraison</h1><form action="/formulaires/merci" method="post"><input name="nom" placeholder="Nom et prénom"><input name="rue" placeholder="Adresse"><input name="cp" placeholder="Code postal"><input name="ville" placeholder="Ville"><select name="pays" aria-label="Pays"><option value="">Pays</option><option value="32">Belgique</option><option value="33">France</option></select><input name="piege" autocomplete="tel" style="opacity:0"><button>Continuer</button></form>`,
    '/formulaires/carte': `<h1>Paiement</h1><form action="/formulaires/merci" method="post">${card}<button>Payer</button></form>`,
    '/formulaires/cadre': `<h1>Paiement chez un prestataire</h1><iframe src="${other}/formulaires/prestataire"></iframe><script>window.recu = {}; addEventListener('message', (e) => { window.recu = e.data; });</script>`,
    // Le cadre dit à la page ce qu'il contient, pour que l'essai puisse le lire.
    '/formulaires/prestataire': `<style>input{margin-left:20px!important}</style><form>${card}</form><script>const tell = () => parent.postMessage(Object.fromEntries([...document.querySelectorAll('input')].map((i) => [i.name, i.value])), '*'); addEventListener('input', tell); tell();</script>`,
    '/formulaires/merci': '<h1>Merci</h1>',
  };
  const body = pages[url.pathname];
  return body ? `<!doctype html><html lang="fr"><meta charset="utf-8"><title>${url.pathname}</title>${STYLE}${body}` : null;
}

export async function forms({ tool, sleep, base, dir, pid, click, check, screenshot }) {
  const js = (script) => tool('eval_js', { script }).then((v) => { try { return typeof v === 'string' ? JSON.parse(v) : v; } catch { return v; } });
  const type = (keys) => execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Windows.Forms;[System.Windows.Forms.SendKeys]::SendWait('${keys}')`], { timeout: 30000 });
  /** Clic dans la page, en pixels CSS : elle est centrée dans la fenêtre, avec la même marge en bas. */
  const at = async (x, y) => {
    const page = await js('({ w: innerWidth, h: innerHeight })');
    return click(`([int]($r.L+($r.R-$r.L-${page.w})/2+${Math.round(x)})),([int]($r.B-($r.R-$r.L-${page.w})/2-${page.h}+${Math.round(y)}))`);
  };
  const box = (selector) => js(`(() => { const b = document.querySelector('${selector}').getBoundingClientRect(); return { x: b.left, y: b.top, h: b.height, bottom: b.bottom }; })()`);
  const field = async (name) => { const b = await box(`[name=${name}]`); return at(b.x + 60, b.y + b.h / 2); };
  /** Première ligne de la liste, sous le champ `name`. */
  const line = async (name) => { const b = await box(`[name=${name}]`); return at(b.x + 90, b.bottom + 62); };
  /** Bouton plein d'une proposition : la plus longue bande d'une même couleur vive, sous la barre d'adresse. */
  const accept = () => execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Drawing;Add-Type -Namespace W -Name U -MemberDefinition '[DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);[DllImport("user32.dll")] public static extern void mouse_event(int f,int x,int y,int d,int e);[DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h,out RECT r);public struct RECT{public int L,T,R,B;}';$h=(Get-Process -Id ${pid}).MainWindowHandle;$r=New-Object W.U+RECT;[void][W.U]::GetWindowRect($h,[ref]$r);$w=640;$t=400;$i=New-Object System.Drawing.Bitmap $w,$t;$x0=$r.L+100;$y0=$r.T+95;[System.Drawing.Graphics]::FromImage($i).CopyFromScreen($x0,$y0,0,0,$i.Size);$best=0;$bx=0;$by=0;for($y=0;$y -lt $t;$y+=4){$run=0;$last=0;for($x=0;$x -lt $w;$x++){$p=$i.GetPixel($x,$y);$c=$p.ToArgb();$vif=([Math]::Max($p.R,[Math]::Max($p.G,$p.B))-[Math]::Min($p.R,[Math]::Min($p.G,$p.B))) -gt 60;if($vif -and $c -eq $last){$run++}else{$run=0};$last=$c;if($run -gt $best){$best=$run;$bx=$x-[int]($run/2);$by=$y}}};if($best -gt 50){[void][W.U]::SetCursorPos($x0+$bx,$y0+$by+4);Start-Sleep -Milliseconds 250;[W.U]::mouse_event(2,0,0,0,0);Start-Sleep -Milliseconds 40;[W.U]::mouse_event(4,0,0,0,0)};"$best,$bx,$by"`], { timeout: 60000 }).toString().trim();
  const values = () => js('Object.fromEntries([...document.querySelectorAll("input,select")].map((i) => [i.name, i.value]))');
  const open = async (name) => { await tool('navigate', { url: `${base}/formulaires/${name}` }); await sleep(2200); };
  const vault = () => fs.readdirSync(dir, { recursive: true }).map(String).filter((file) => path.basename(file).startsWith('passwords'));
  const readable = (...words) => vault().filter((file) => { const bytes = fs.readFileSync(path.join(dir, file)); return words.some((word) => bytes.includes(word)); });

  // --- Une adresse : saisie, enregistrée avec l'accord, puis remplie.
  await open('adresse');
  await field('nom');
  await sleep(600);
  for (const text of ['Camille Essai', '12 rue des Lilas', '75011', 'Paris', 'France']) { type(text); await sleep(200); type('{TAB}'); await sleep(150); }
  const typed = await values();
  check('adresse saisie', typed.nom === 'Camille Essai' && typed.ville === 'Paris' && typed.pays === '33', typed);
  await field('ville');
  type('{ENTER}');
  await sleep(5000);
  screenshot('formulaires-adresse-proposition');
  check('rien n\'est enregistré avant l\'accord', vault().length === 0, vault());
  console.log(`       bouton (${accept()})`);
  await sleep(1500);
  check('« Enregistrer » garde l\'adresse, rien en clair', vault().length > 0 && readable('Camille', 'Lilas').length === 0, vault());
  await open('adresse');
  const before = await values();
  await field('rue');
  await sleep(1300);
  screenshot('formulaires-adresse-liste');
  const listed = await values();
  check('rien n\'est rempli sans clic', !before.nom && !listed.nom && !listed.rue, listed);
  check('la liste de Windows ne recouvre pas celle de TitanFox', (await js('document.querySelector("[name=rue]").getAttribute("autocomplete")')) === 'off');
  await line('rue');
  await sleep(1500);
  screenshot('formulaires-adresse-remplie');
  const filled = await values();
  check('un clic remplit l\'adresse, pays compris', filled.nom === 'Camille Essai' && filled.rue === '12 rue des Lilas' && filled.cp === '75011' && filled.ville === 'Paris' && filled.pays === '33', filled);
  check('le champ invisible reste vide', !filled.piege, filled);

  // --- Une carte : jamais son cryptogramme.
  await open('carte');
  await field('num');
  await sleep(600);
  for (const text of ['4242424242424242', '04/33', '987']) { type(text); await sleep(200); type('{TAB}'); await sleep(150); }
  await field('cvc');
  type('{ENTER}');
  await sleep(5000);
  screenshot('formulaires-carte-proposition');
  console.log(`       bouton (${accept()})`);
  await sleep(1500);
  check('carte gardée, rien en clair', readable('4242424242424242', '4242 4242').length === 0, vault());
  await open('carte');
  await field('num');
  await sleep(1300);
  screenshot('formulaires-carte-liste');
  await line('num');
  // Windows dit d'abord s'il peut confirmer l'identité ; la première fois, il
  // réveille un service, et c'est long sur ces machines.
  let paid = {};
  const asked = Date.now();
  while (!paid.num && Date.now() - asked < 30000) { await sleep(500); paid = await values(); }
  console.log(`       carte remplie après ${((Date.now() - asked) / 1000).toFixed(1)} s`);
  screenshot('formulaires-carte-remplie');
  check('un clic remplit la carte, sans le cryptogramme', paid.num === '4242424242424242' && paid.exp === '04/33' && paid.cvc === '', paid);

  // --- La même, dans le cadre d'un autre site.
  await open('cadre');
  const frame = await box('iframe');
  await at(frame.x + 80, frame.y + 18);
  await sleep(1500);
  screenshot('formulaires-cadre-liste');
  const empty = await js('window.recu');
  check('cadre d\'un autre site : rien sans clic', empty.num === '', empty);
  // Une ligne de plus dans la liste : elle nomme le site du cadre.
  await at(frame.x + 110, frame.y + 36 + 113);
  await sleep(2000);
  screenshot('formulaires-cadre-rempli');
  const inside = await js('window.recu');
  check('cadre d\'un autre site : rempli au clic, sans le cryptogramme', inside.num === '4242424242424242' && inside.exp === '04/33' && inside.cvc === '', inside);
  check('moteur toujours là', (await tool('get_state')).engine === 'ready');
}

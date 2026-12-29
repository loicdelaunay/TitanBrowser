// « Capturer la page » : le presse-papiers est relu comme le ferait un autre
// programme (format bitmap de Windows), et comparé à la page capture.html.
import { execFileSync } from 'node:child_process';
import { press } from './telechargements.mjs';

/** Taille et couleurs de l'image du presse-papiers, aux points donnés (en part de sa taille ou en pixels). */
function clipboard(points) {
  const script = `Add-Type -AssemblyName System.Windows.Forms,System.Drawing
$i=[System.Windows.Forms.Clipboard]::GetImage(); if(!$i){'{}';exit}
$b=New-Object System.Drawing.Bitmap $i; $png=[System.Windows.Forms.Clipboard]::GetDataObject().GetDataPresent('PNG')
$c=foreach($p in '${points.join(';')}'.Split(';')){$x,$y=$p.Split(',');if([int]$x -lt $b.Width -and [int]$y -lt $b.Height){$q=$b.GetPixel([int]$x,[int]$y);"$($q.R),$($q.G),$($q.B)"}else{'dehors'}}
@{largeur=$b.Width;hauteur=$b.Height;png=$png;couleurs=@($c)}|ConvertTo-Json -Compress`;
  return JSON.parse(execFileSync('powershell', ['-NoProfile', '-STA', '-Command', script], { timeout: 60000 }).toString());
}
const clear = () => execFileSync('powershell', ['-NoProfile', '-STA', '-Command', 'Add-Type -AssemblyName System.Windows.Forms;[System.Windows.Forms.Clipboard]::Clear()'], { timeout: 60000 });
/** Numéro de la bande, d'après sa couleur ; « noir » et « blanc » pour le reste. */
const stripe = (color) => {
  const bits = color.split(',').map((value) => Number(value) > 128);
  if (Number(color.split(',')[0]) < 20) return 'noir';
  if (color.split(',').every((value) => Number(value) > 245)) return 'blanc';
  return bits[0] + 2 * bits[1] + 4 * bits[2];
};

export async function captures({ tool, sleep, base, pid, check, screenshot }) {
  const js = (script) => tool('eval_js', { script });
  const place = () => js('[Math.round(scrollY), document.getElementById("barre").getAttribute("style"), document.body.children.length].join()').then(String);
  await tool('navigate', { url: `${base}/capture` });
  await sleep(1500);
  const { w, h, r } = await js('({ w: innerWidth, h: innerHeight, r: devicePixelRatio })').then((v) => (typeof v === 'string' ? JSON.parse(v) : v));
  const wait = async (points) => {
    for (let i = 0; i < 25; i++) {
      await sleep(1000);
      const image = clipboard(points);
      if (image.largeur) return image;
    }
    return {};
  };
  const at = (x, y) => `${Math.round(x * r)},${Math.round(y * r)}`;

  await js('scrollTo({ top: 230, behavior: "instant" }); 1');
  clear();
  await tool('capture_page', { area: 'visible' });
  let image = await wait([at(20, 20), at(20, 80), at(20, 180)]);
  check('la page visible est copiée', Math.abs(image.largeur - w * r) < 2 && Math.abs(image.hauteur - h * r) < 2 && image.png, { image, w, h, r });
  check('avec sa barre et les bandes à l\'écran', image.couleurs?.map(stripe).join() === 'noir,3,4', image.couleurs?.map(stripe));
  screenshot('capture-visible');

  const before = await place();
  clear();
  await tool('capture_page', { area: 'full' });
  // Une bande sur trois, à mi-hauteur ; la barre fixe en haut seulement.
  const rows = [150, 450, 750, 1050, 1350, 1650, 1950, 2250, 2550, 2850];
  image = await wait([at(20, 20), ...rows.map((y) => at(20, y))]);
  check('toute la page est copiée', Math.abs(image.hauteur - 3000 * r) < 3, { image, r });
  check('sans couture ni barre répétée', image.couleurs?.map(stripe).join() === ['noir', ...rows.map((y) => Math.floor(y / 100) % 8)].join(), image.couleurs?.map(stripe));
  await sleep(1500);
  check('la page est revenue où elle était', (await place()) === before, { before, after: await place() });
  screenshot('capture-page');

  for (const [id, width, height, points, colors] of [
    ['carte', 200, 120, [at(5, 5), at(195, 115)], 'blanc,blanc'],
    ['longue', 60, 1500, [at(5, 5), at(30, 750), at(55, 1495)], 'noir,noir,noir'],
  ]) {
    clear();
    await tool('capture_page', { area: 'element' });
    await sleep(700);
    if (id === 'carte') screenshot('capture-choix');
    await js(`choisir(${JSON.stringify(id)}); 1`);
    image = await wait(points);
    check(`l'élément « ${id} » est copié seul`, Math.abs(image.largeur - width * r) < 3 && Math.abs(image.hauteur - height * r) < 3 && image.couleurs.map(stripe).join() === colors, { image, r });
  }
  // Par le menu, comme une personne : clic droit, dernière entrée, premier choix.
  await js('scrollTo({ top: 0, behavior: "instant" }); 1');
  clear();
  press(pid, 260, 330, true);
  await sleep(1200);
  const keys = (list) => execFileSync('powershell', ['-NoProfile', '-Command', `Add-Type -AssemblyName System.Windows.Forms;[System.Windows.Forms.SendKeys]::SendWait('${list}')`], { timeout: 60000 });
  keys('{UP}{RIGHT}');
  await sleep(700);
  screenshot('capture-menu');
  keys('{ENTER}');
  image = await wait([at(20, 20)]);
  check('« Capturer la page » est dans le menu du clic droit', Math.abs(image.hauteur - 3000 * r) < 3, { image, r });
}

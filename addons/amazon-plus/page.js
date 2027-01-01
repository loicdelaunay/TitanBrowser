if (titan.initial) return titan.tools.followPrice();
const { amount, priceBook, watch, status } = titan.tools;
const sheet = titan.css('');
let last;
function apply() {
  sheet.replace(titan.settings.get('sponsored') ? '.AdHolder,[data-component-type="sp-sponsored-result"],.s-sponsored-list-header{display:none!important}' : '');
  if (!titan.settings.get('follow')) { status(); last = null; }
}
async function read(open = false) {
  if (!open && !titan.settings.get('follow')) return;
  const asin = document.querySelector('#ASIN')?.value || location.pathname.match(/\/(?:dp|gp\/product)\/([a-z0-9]{10})/i)?.[1];
  const title = document.querySelector('#productTitle')?.textContent.trim();
  const root = document.querySelector('#corePrice_feature_div,#corePriceDisplay_desktop_feature_div,#apex_desktop,#apex_offerDisplay_desktop');
  const label = root?.querySelector('.a-price:not(.a-text-price) .a-offscreen') || document.querySelector('#priceblock_ourprice,#priceblock_dealprice,#price_inside_buybox');
  const price = label && amount(label.textContent);
  if (!asin || !price || !title) {
    status();
    last = null;
    if (open) titan.browser.toast('Ouvrez une fiche avec un prix disponible');
    return;
  }
  const key = location.hostname + ':' + asin;
  const current = key + ':' + price.value + price.unit;
  if (!open && current === last) return;
  const offer = amount(root?.querySelector('.a-text-price .a-offscreen')?.textContent || '');
  await priceBook(key, price, open ? title : '', offer?.unit === price.unit ? offer.value : null,titan.tools.selector(label));
  last = current;
}
titan.commands.on('history', () => read(true));
titan.settings.onChange(apply);
titan.onNavigate(() => { last = null; });
apply();
watch(() => read(), 5000);

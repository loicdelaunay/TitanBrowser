// Mode lecture de TitanFox : article extrait par Readability (Mozilla, licence
// Apache 2.0, fichiers voisins), affiché sans distraction à la place de la page.
(() => {
  if (window.__tfReader) return;
  const THEMES = {
    light: ['#ffffff', '#1f1f1f', '#5f6368', '#1a73e8'],
    sepia: ['#f4ecd8', '#3b2f1e', '#6f5f45', '#8a4b08'],
    dark: ['#1d1b20', '#e6e0e9', '#cac4d0', '#a8c7fa'],
  };
  const css = (o) => {
    const t = THEMES[o.theme] || THEMES.light;
    const font = o.serif ? 'Georgia, "Noto Serif", "Droid Serif", serif' : 'system-ui, Roboto, "Noto Sans", sans-serif';
    return 'html,body{margin:0;background:' + t[0] + ';color:' + t[1] + ';}' +
      'body{font-family:' + font + ';font-size:' + o.size + 'px;line-height:1.65;-webkit-text-size-adjust:100%;}' +
      'main{max-width:40em;margin:0 auto;padding:28px 20px 96px;}' +
      'h1{font-size:1.55em;line-height:1.25;margin:0 0 .35em;}' +
      'h2,h3,h4{line-height:1.3;}' +
      '.tf-meta{color:' + t[2] + ';font-size:.85em;margin:0 0 1.8em;}' +
      'a{color:' + t[3] + ';}' +
      'img,video,iframe,svg,picture{max-width:100%;height:auto;border-radius:8px;}' +
      'figure{margin:1.2em 0;} figcaption{color:' + t[2] + ';font-size:.85em;}' +
      'pre,code{white-space:pre-wrap;word-break:break-word;font-size:.88em;}' +
      'blockquote{margin:1.2em 0;padding-left:1em;border-left:3px solid ' + t[2] + ';color:' + t[2] + ';}' +
      'table{border-collapse:collapse;max-width:100%;display:block;overflow-x:auto;}';
  };
  const esc = (s) => String(s || '').replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
  window.__tfReader = {
    readerable() {
      try { return isProbablyReaderable(document); } catch (_) { return false; }
    },
    enter(o) {
      let article = null;
      try { article = new Readability(document.cloneNode(true)).parse(); } catch (_) {}
      if (!article || !article.content) return false;
      // La page d'origine ne doit plus rien modifier.
      try { window.stop(); } catch (_) {}
      const last = setTimeout(() => {}, 0);
      for (let i = 0; i <= last; i++) { clearTimeout(i); clearInterval(i); }
      const meta = [article.siteName, article.byline].filter(Boolean).map(esc).join(' · ');
      document.documentElement.innerHTML =
        '<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">' +
        '<title>' + esc(article.title) + '</title><style id="tf-reader-style"></style></head>' +
        '<body><main><h1>' + esc(article.title) + '</h1>' + (meta ? '<p class="tf-meta">' + meta + '</p>' : '') +
        article.content + '</main></body>';
      window.__tfReaderActive = true;
      this.style(o);
      window.scrollTo(0, 0);
      return true;
    },
    style(o) {
      const s = document.getElementById('tf-reader-style');
      if (s) s.textContent = css(o);
    },
  };
})();

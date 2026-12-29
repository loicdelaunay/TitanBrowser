//! Scripts injectés dans les pages et filtres d'adresses, communs aux moteurs
//! (WebView2 sur ordinateur, WebView d'Android) :
//! - Confidentialité avancée (nettoyage d'URL, HTTPS-First, anti-fingerprinting, GPC/DNT, WebRTC).
//! - Tweaks de performances (chargement différé, blocage autoplay, animations réduites).
//! - Extraction de la couleur de thème de la page (`theme-color` / en-tête) pour colorer les onglets.
//! - Module Mode sombre haute performance (5 modes style Dark Reader) et protection anti-flashs blancs.

use std::net::IpAddr;

use serde::Serialize;
use titanfox_ipc::{DarkModeConfig, PerformanceConfig, PrivacyConfig};
use url::Url;

/// Paramètres de suivi connus retirés automatiquement des URLs lors de la navigation.
const TRACKING_PARAMS: &[&str] = &[
    "utm_source",
    "utm_medium",
    "utm_campaign",
    "utm_term",
    "utm_content",
    "utm_id",
    "utm_name",
    "utm_reader",
    "utm_viz_id",
    "utm_pubreferrer",
    "utm_swu",
    "fbclid",
    "gclid",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "yclid",
    "_openstat",
    "mc_cid",
    "mc_eid",
    "igshid",
    "igsh",
    "si",
    "_hsenc",
    "_hsmi",
    "mkt_tok",
    "vero_id",
    "vero_conv",
    "oly_enc_id",
    "oly_anon_id",
    "ref_src",
    "ref_url",
    "s_kwcid",
    "spm",
    "sc_cid",
    "wickedid",
    "twclid",
    "ttclid",
    "li_fat_id",
    "epik",
    "pk_campaign",
    "pk_kwd",
    "pk_source",
    "pk_medium",
    "pk_content",
    "mtm_campaign",
    "mtm_kwd",
    "mtm_source",
    "mtm_medium",
    "mtm_content",
    "hsa_acc",
    "hsa_cam",
    "hsa_grp",
    "hsa_ad",
    "hsa_src",
    "hsa_net",
    "hsa_ver",
    "hsa_la",
    "hsa_ol",
    "hsa_kw",
    "hsa_mt",
    "hsa_tgt",
    "rb_clickid",
    "s_cid",
    "ml_subscriber",
    "ml_subscriber_hash",
    "irclickid",
];

fn is_tracking_param(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("utm_") || TRACKING_PARAMS.contains(&lower.as_str())
}

/// Nettoie les paramètres de suivi d'une URL HTTP(S) ; renvoie `Some(url_nettoyée)`
/// uniquement si au moins un paramètre a été retiré.
pub fn strip_tracking_params(raw: &str) -> Option<String> {
    let mut parsed = Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") || parsed.query().is_none() {
        return None;
    }
    let pairs: Vec<(String, String)> = parsed.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    let kept: Vec<(String, String)> = pairs.iter().filter(|(k, _)| !is_tracking_param(k)).cloned().collect();
    if kept.len() == pairs.len() {
        return None;
    }
    if kept.is_empty() {
        parsed.set_query(None);
    } else {
        let mut ser = parsed.query_pairs_mut();
        ser.clear();
        for (k, v) in kept {
            ser.append_pair(&k, &v);
        }
    }
    Some(parsed.to_string())
}

/// Vrai pour une adresse locale ou LAN (jamais forcée en HTTPS).
fn is_local_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".lan")
        || lower.ends_with(".internal")
        || !lower.contains('.')
    {
        return true;
    }
    let stripped = lower.trim_start_matches('[').trim_end_matches(']');
    if let Ok(ip) = stripped.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_loopback() || v4.is_private() || v4.is_link_local(),
            IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local() || v6.is_unicast_link_local(),
        };
    }
    false
}

/// Met une URL `http://` à niveau vers `https://` pour les hôtes publics.
pub fn upgrade_to_https(raw: &str) -> Option<String> {
    let mut parsed = Url::parse(raw).ok()?;
    if parsed.scheme() != "http" {
        return None;
    }
    let host = parsed.host_str()?;
    if is_local_host(host) {
        return None;
    }
    parsed.set_scheme("https").ok()?;
    Some(parsed.to_string())
}

/// Domaine enregistrable approximatif (eTLD+1) pour distinguer 1ère et 3ème partie.
fn base_domain(host: &str) -> String {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    let parts: Vec<&str> = lower.split('.').collect();
    if parts.len() <= 2 {
        return lower;
    }
    const TWO_PART_TLDS: &[&str] = &[
        "co.uk", "org.uk", "ac.uk", "gov.uk", "com.au", "net.au", "org.au", "co.jp", "ne.jp", "or.jp",
        "com.br", "com.mx", "co.nz", "co.za", "co.kr", "com.cn", "com.tw", "com.hk", "co.in", "com.tr",
    ];
    let tail2 = format!("{}.{}", parts[parts.len() - 2], parts[parts.len() - 1]);
    if TWO_PART_TLDS.contains(&tail2.as_str()) && parts.len() >= 3 {
        format!("{}.{tail2}", parts[parts.len() - 3])
    } else {
        tail2
    }
}

/// Vrai si `req_url` appartient à un autre domaine enregistrable que `page_url`.
pub fn is_third_party(req_url: &str, page_url: &str) -> bool {
    let (Ok(req), Ok(page)) = (Url::parse(req_url), Url::parse(page_url)) else {
        return false;
    };
    let (Some(rh), Some(ph)) = (req.host_str(), page.host_str()) else {
        return false;
    };
    base_domain(rh) != base_domain(ph)
}

/// Réduit un `Referer` à son origine (`https://exemple.fr/`) pour ne pas exposer le chemin aux tiers.
pub fn origin_only(raw: &str) -> Option<String> {
    let parsed = Url::parse(raw).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let origin = parsed.origin().ascii_serialization();
    (origin != "null").then(|| format!("{origin}/"))
}

#[derive(Serialize)]
struct RuntimeState<'a> {
    privacy: &'a PrivacyConfig,
    performance: &'a PerformanceConfig,
    dark: &'a DarkModeConfig,
}

/// JSON de l'état courant envoyé au script de page (création ou mise à jour en direct).
pub fn serialize_state(privacy: &PrivacyConfig, performance: &PerformanceConfig, dark: &DarkModeConfig) -> String {
    serde_json::to_string(&RuntimeState { privacy, performance, dark }).unwrap_or_else(|_| "{}".into())
}

/// Script complet enregistré via `AddScriptToExecuteOnDocumentCreated` :
/// s'exécute avant le premier rendu de chaque document (anti-flash, anti-empreinte,
/// extraction `theme-color`, mode sombre 5 moteurs et tweaks de performances).
pub fn build_document_script(privacy: &PrivacyConfig, performance: &PerformanceConfig, dark: &DarkModeConfig) -> String {
    let json = serialize_state(privacy, performance, dark);
    // Une panne de l'un n'arrête pas l'autre ; le bouton n'entre pas dans les
    // cadres que le script principal laisse intacts (captchas).
    format!(
        "window.__TF_INITIAL_STATE__ = {json};\ntry {{\n{RUNTIME_JS}\n}} catch (error) {{ console.debug('TitanFox', error); }}\nif (window.__titanfoxRuntimeInstalled) {{ {} }}",
        pip_script(performance.pip_button)
    )
}

/// Bouton « image dans l'image » au survol des vidéos (`assets/pip.js`).
/// Absent si le réglage est coupé : rien n'écoute alors la souris.
fn pip_script(enabled: bool) -> String {
    if enabled { format!("{}(true);", include_str!("../assets/pip.js").trim_end()) } else { String::new() }
}

/// Commande du menu : met la plus grande vidéo de la page dans l'image, ou
/// l'en sort. Rend « ok », « aucune » ou « cadre ».
pub fn pip_toggle_script() -> String {
    let install = include_str!("../assets/pip.js").trim_end();
    format!("(() => {{ if (!window.__tfPip) {install}(false);\nreturn window.__tfPip ? window.__tfPip.toggle() : 'aucune'; }})()")
}

/// Préfixe du message d'état de la page (défilement et saisie en cours, voir
/// la section 5 du script) : `__tf_page_state:x|y|0 ou 1`.
pub const PAGE_STATE_PREFIX: &str = "__tf_page_state:";

/// État de la page signalé par son script (corps du message après
/// [`PAGE_STATE_PREFIX`]) : défilement horizontal et vertical, champ modifié.
pub fn parse_page_state(body: &str) -> Option<(i32, i32, bool)> {
    let mut parts = body.split('|');
    let x = parts.next()?.trim().parse().ok()?;
    let y = parts.next()?.trim().parse().ok()?;
    let dirty = match parts.next()? {
        "1" => true,
        "0" => false,
        _ => return None,
    };
    parts.next().is_none().then_some((x, y, dirty))
}

/// Rétablit une position de défilement après le rechargement d'un onglet
/// déchargé. La page peut encore grandir (images, contenu chargé ensuite) :
/// nouvel essai toutes les 300 ms pendant 3 s, abandonné dès que
/// l'utilisateur fait défiler lui-même.
pub fn restore_scroll_script(x: i32, y: i32) -> String {
    format!(
        "(() => {{ const x = {x}, y = {y}; let tries = 0, stop = false;
  const cancel = () => {{ stop = true; }};
  for (const type of ['wheel', 'touchstart', 'keydown', 'mousedown']) window.addEventListener(type, cancel, {{ once: true, passive: true, capture: true }});
  const go = () => {{ if (stop) return; window.scrollTo(x, y);
    if ((Math.abs(window.scrollY - y) > 2 || Math.abs(window.scrollX - x) > 2) && ++tries < 10) setTimeout(go, 300); }};
  go(); return true; }})()"
    )
}

/// Appel léger pour mettre à jour un onglet déjà chargé sans le recharger.
pub fn build_live_update_script(privacy: &PrivacyConfig, performance: &PerformanceConfig, dark: &DarkModeConfig) -> String {
    let json = serialize_state(privacy, performance, dark);
    // Installe le bouton s'il manque ; coupé, il se tait.
    let live = match performance.pip_button {
        true => pip_script(true),
        false => "window.__tfPip && window.__tfPip.enable(false);".to_owned(),
    };
    format!("if (typeof window.__tfApplyState === 'function') {{ window.__tfApplyState({json}); }}\n{live}")
}

const RUNTIME_JS: &str = r#"(() => {
  // Contrôles anti-robot (captcha) : ils refusent un navigateur retouché. Rien
  // de TitanFox n'entre dans leurs cadres, ni protection ni mode sombre.
  const captchas = ['hcaptcha.com', 'recaptcha.net', 'challenges.cloudflare.com', 'arkoselabs.com', 'funcaptcha.com',
    'captcha-delivery.com', 'geetest.com', 'friendlycaptcha.com', 'awswaf.com'];
  if (captchas.some((h) => location.hostname === h || location.hostname.endsWith('.' + h)) ||
      (/(^|\.)google\.[a-z.]+$/.test(location.hostname) && location.pathname.startsWith('/recaptcha/'))) {
    try { delete window.__TF_INITIAL_STATE__; } catch (_) {}
    return;
  }
  if (window.__titanfoxRuntimeInstalled) {
    if (typeof window.__tfApplyState === 'function' && window.__TF_INITIAL_STATE__) {
      window.__tfApplyState(window.__TF_INITIAL_STATE__);
    }
    return;
  }
  window.__titanfoxRuntimeInstalled = true;

  const isWeb = /^https?:/i.test(location.protocol);
  const post = (msg) => {
    try {
      if (window.ipc && typeof window.ipc.postMessage === 'function') {
        window.ipc.postMessage(msg);
      }
    } catch (_) {}
  };

  let state = window.__TF_INITIAL_STATE__ || {};
  let userInteracted = false;
  const markInteracted = () => { userInteracted = true; };
  document.addEventListener('pointerdown', markInteracted, { capture: true, passive: true });
  document.addEventListener('keydown', markInteracted, { capture: true, passive: true });

  // =========================================================================
  // 1. CONFIDENTIALITÉ (Anti-fingerprinting, GPC, DNT, Beacons, WebRTC)
  // =========================================================================
  let privacyBooted = false;
  function applyPrivacyBoot(p) {
    if (privacyBooted || !p || !isWeb) return;
    privacyBooted = true;
    const host = location.hostname.toLowerCase();
    const onHost = (h) => host === h || host.endsWith('.' + h);
    // Protections désactivées sur ce site (« sites sans blocage ») : rien n'est retouché.
    if ((p.exempt_hosts || []).some(onHost)) return;
    // Pages de connexion : leurs contrôles anti-robot refusent un navigateur dont
    // l'empreinte (canvas, WebGL, matériel) a été retouchée ; elle y reste intacte.
    const fingerprintSafe = !['accounts.google.com', 'appleid.apple.com', 'login.microsoftonline.com', 'login.live.com', 'x.com', 'twitter.com'].some(onHost);
    try {
      if (p.send_gpc) {
        Object.defineProperty(Navigator.prototype, 'globalPrivacyControl', {
          get: () => true,
          configurable: true,
        });
      }
      if (p.send_dnt) {
        Object.defineProperty(Navigator.prototype, 'doNotTrack', {
          get: () => '1',
          configurable: true,
        });
      }
      if (p.block_beacons && typeof Navigator.prototype.sendBeacon === 'function') {
        Navigator.prototype.sendBeacon = function() { return true; };
      }
      if (p.block_webrtc_leak && typeof window.RTCPeerConnection === 'function') {
        const OrigRTC = window.RTCPeerConnection;
        window.RTCPeerConnection = function(cfg, constraints) {
          const next = Object.assign({}, cfg || {}, { iceTransportPolicy: 'relay' });
          return new OrigRTC(next, constraints);
        };
        window.RTCPeerConnection.prototype = OrigRTC.prototype;
      }
      const fp = p.fingerprint_protection || 'off';
      if ((fp === 'standard' || fp === 'strict') && fingerprintSafe) {
        const strict = fp === 'strict';
        const seed = (Math.floor(Math.random() * 0x7fffffff) || 1337) & 0x7fffffff;
        const hashBit = (idx) => (((seed ^ (idx * 2654435761)) >>> 16) & 1) ? 1 : -1;

        // Canvas 2D anti-fingerprinting (bruit LSB déterministe sur la session)
        const origGetImageData = CanvasRenderingContext2D.prototype.getImageData;
        CanvasRenderingContext2D.prototype.getImageData = function(sx, sy, sw, sh) {
          const img = origGetImageData.call(this, sx, sy, sw, sh);
          try {
            const d = img.data;
            const step = Math.max(4, Math.floor(d.length / 128) & ~3);
            for (let i = 0; i < d.length; i += step) {
              if (d[i + 3] > 0) d[i] = Math.max(0, Math.min(255, d[i] + hashBit(i)));
            }
          } catch (_) {}
          return img;
        };
        const origToDataURL = HTMLCanvasElement.prototype.toDataURL;
        HTMLCanvasElement.prototype.toDataURL = function() {
          try {
            if (this.width > 0 && this.height > 0 && this.width <= 1024 && this.height <= 1024) {
              const ctx = this.getContext('2d');
              if (ctx) {
                const px = origGetImageData.call(ctx, 0, 0, 1, 1);
                if (px.data[3] > 0) {
                  px.data[0] = Math.max(0, Math.min(255, px.data[0] + hashBit(7)));
                  ctx.putImageData(px, 0, 0);
                }
              }
            }
          } catch (_) {}
          return origToDataURL.apply(this, arguments);
        };

        // Carte graphique : la plus courante du système annoncé, jamais celle
        // d'un autre (Direct3D sur un Mac trahirait la retouche). Le moteur de
        // Safari répond déjà « Apple GPU » sur tous les Mac.
        const agent = navigator.userAgent;
        const gpu = !/Chrome\//.test(agent) ? null
          : /Windows/.test(agent) ? ['Google Inc. (Intel)', 'ANGLE (Intel, Intel(R) UHD Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)']
          : /Macintosh/.test(agent) ? ['Google Inc. (Apple)', 'ANGLE (Apple, ANGLE Metal Renderer: Apple M1, Unspecified Version)']
          : null;
        const patchWebGL = (Proto) => {
          if (!gpu || !Proto || !Proto.prototype || !Proto.prototype.getParameter) return;
          const orig = Proto.prototype.getParameter;
          Proto.prototype.getParameter = function(param) {
            if (param === 0x9245) return gpu[0];
            if (param === 0x9246) return gpu[1];
            return orig.call(this, param);
          };
        };
        patchWebGL(window.WebGLRenderingContext);
        patchWebGL(window.WebGL2RenderingContext);

        // AudioBuffer micro-noise
        if (window.AudioBuffer && AudioBuffer.prototype.getChannelData) {
          const origChan = AudioBuffer.prototype.getChannelData;
          AudioBuffer.prototype.getChannelData = function(channel) {
            const data = origChan.call(this, channel);
            if (!data.__tfNoised) {
              try {
                const stride = Math.max(1, Math.floor(data.length / 64));
                for (let i = 0; i < data.length; i += stride) {
                  data[i] += hashBit(i + channel) * 1e-7;
                }
                Object.defineProperty(data, '__tfNoised', { value: true });
              } catch (_) {}
            }
            return data;
          };
        }

        // Normalisation matériel (CPU / RAM / plugins)
        Object.defineProperty(Navigator.prototype, 'hardwareConcurrency', {
          get: () => (strict ? 2 : 4),
          configurable: true,
        });
        if ('deviceMemory' in Navigator.prototype) {
          Object.defineProperty(Navigator.prototype, 'deviceMemory', {
            get: () => (strict ? 4 : 8),
            configurable: true,
          });
        }
        if (strict) {
          try {
            Object.defineProperty(Screen.prototype, 'availWidth', { get: () => screen.width, configurable: true });
            Object.defineProperty(Screen.prototype, 'availHeight', { get: () => screen.height, configurable: true });
          } catch (_) {}
        }
      }
    } catch (_) {}
  }

  // =========================================================================
  // 2. PERFORMANCES (Animations réduites, Lazy media, Anti-autoplay)
  // =========================================================================
  function ensureStyle(id, css) {
    let el = document.getElementById(id);
    if (!css) {
      if (el) el.remove();
      return;
    }
    const parent = document.head || document.documentElement;
    if (!parent) return;
    if (!el) {
      el = document.createElement('style');
      el.id = id;
      parent.appendChild(el);
    }
    if (el.textContent !== css) el.textContent = css;
  }

  function applyPerformance(perf) {
    if (!perf || !isWeb) return;
    ensureStyle(
      '__tf_reduced_motion',
      perf.reduced_motion
        ? '*, *::before, *::after { animation-duration: 0.01ms !important; animation-iteration-count: 1 !important; transition-duration: 0.01ms !important; scroll-behavior: auto !important; }'
        : ''
    );
    if (perf.lazy_media && document.body) {
      const vh = window.innerHeight || 900;
      const imgs = document.querySelectorAll('img:not([loading]), iframe:not([loading])');
      for (let i = 0; i < imgs.length && i < 200; i++) {
        const el = imgs[i];
        try {
          const rect = el.getBoundingClientRect();
          if (rect.top > vh * 1.15) {
            el.setAttribute('loading', 'lazy');
            if (el.tagName === 'IMG' && !el.hasAttribute('decoding')) {
              el.setAttribute('decoding', 'async');
            }
          }
        } catch (_) {}
      }
    }
    if (perf.block_autoplay && !userInteracted && document.body) {
      const media = document.querySelectorAll('video, audio');
      for (const m of media) {
        try {
          if (!m.paused && !m.muted) m.pause();
        } catch (_) {}
      }
    }
  }

  document.addEventListener('play', (e) => {
    const perf = state.performance;
    if (perf && perf.block_autoplay && !userInteracted) {
      const t = e.target;
      if (t && (t.tagName === 'VIDEO' || t.tagName === 'AUDIO') && !t.muted) {
        try { t.pause(); } catch (_) {}
      }
    }
  }, true);

  // =========================================================================
  // 3. COULEUR DE THÈME DE LA PAGE (pour colorer l'onglet)
  // =========================================================================
  let colorCtx = null;
  function parseCssColor(value) {
    if (!value || value === 'transparent' || value === 'rgba(0, 0, 0, 0)') return null;
    try {
      if (!colorCtx) {
        const c = document.createElement('canvas');
        c.width = 1;
        c.height = 1;
        colorCtx = c.getContext('2d', { willReadFrequently: true });
      }
      if (!colorCtx) return null;
      colorCtx.clearRect(0, 0, 1, 1);
      colorCtx.fillStyle = 'rgba(0,0,0,0)';
      colorCtx.fillStyle = value;
      colorCtx.fillRect(0, 0, 1, 1);
      const d = colorCtx.getImageData(0, 0, 1, 1).data;
      if (d[3] < 20) return null;
      return { r: d[0], g: d[1], b: d[2], a: d[3] / 255 };
    } catch (_) {
      return null;
    }
  }

  function rgbLum(c) {
    return (0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b) / 255;
  }

  function rgbSat(c) {
    const max = Math.max(c.r, c.g, c.b);
    const min = Math.min(c.r, c.g, c.b);
    return max === 0 ? 0 : (max - min) / max;
  }

  let lastSentThemeColor = null;
  function extractThemeColor() {
    if (!isWeb || window.top !== window) return;
    let chosen = null;
    const metas = document.querySelectorAll('meta[name="theme-color" i]');
    for (const m of metas) {
      const media = m.getAttribute('media');
      if (media) {
        try { if (!window.matchMedia(media).matches) continue; } catch (_) {}
      }
      const c = parseCssColor(m.getAttribute('content'));
      if (c) { chosen = c; break; }
    }
    if (!chosen) {
      const tile = document.querySelector('meta[name="msapplication-TileColor" i]');
      if (tile) chosen = parseCssColor(tile.getAttribute('content'));
    }
    if (!chosen && document.body) {
      const candidates = [
        document.querySelector('header'),
        document.querySelector('nav'),
        document.querySelector('[role="banner"]'),
        document.getElementById('masthead'),
        document.querySelector('.navbar, .topbar, #header'),
        document.body,
        document.documentElement,
      ];
      for (const el of candidates) {
        if (!el) continue;
        try {
          const c = parseCssColor(getComputedStyle(el).backgroundColor);
          if (c && c.a > 0.5) {
            chosen = c;
            // On continue si c'est purement blanc/noir neutre sur le header, sauf sur body/html
            if (el === document.body || el === document.documentElement || rgbSat(c) > 0.14 || (rgbLum(c) > 0.06 && rgbLum(c) < 0.92)) {
              break;
            }
          }
        } catch (_) {}
      }
    }
    const hex = chosen
      ? ((1 << 24) | (chosen.r << 16) | (chosen.g << 8) | chosen.b).toString(16).slice(1)
      : '';
    if (hex !== lastSentThemeColor) {
      lastSentThemeColor = hex;
      post('__tf_theme_color:' + hex);
    }
  }

  let fetchedManifestHref = '';
  let lastSentPwaColor = null;
  function extractPwaColor() {
    if (!isWeb || window.top !== window) return;
    const link = document.querySelector('link[rel~="manifest" i]');
    if (!link || !link.href) return;
    const href = link.href;
    if (href === fetchedManifestHref) return;
    fetchedManifestHref = href;
    fetch(href, { credentials: 'same-origin' })
      .then((r) => (r.ok ? r.json() : null))
      .then((manifest) => {
        if (!manifest || typeof manifest !== 'object') return;
        let c = parseCssColor(manifest.theme_color);
        if (!c && manifest.background_color) {
          const bg = parseCssColor(manifest.background_color);
          if (bg && rgbSat(bg) > 0.15) c = bg;
        }
        const hex = c
          ? ((1 << 24) | (c.r << 16) | (c.g << 8) | c.b).toString(16).slice(1)
          : '';
        if (hex && hex !== lastSentPwaColor) {
          lastSentPwaColor = hex;
          post('__tf_pwa_color:' + hex);
        }
      })
      .catch(() => {});
  }

  // Garde-fou unique contre le squelette YouTube figé au démarrage à froid WebView2.
  function checkYoutubeColdStartSkeleton() {
    if (window.top !== window || !/(^|\.)youtube\.com$/i.test(location.hostname)) return;
    if (!location.pathname.startsWith('/watch')) return;
    const key = '__tf_yt_healed:' + location.href;
    try {
      if (sessionStorage.getItem(key)) return;
    } catch (_) { return; }
    setTimeout(() => {
      try {
        const skel = document.getElementById('watch-page-skeleton');
        const flexy = document.querySelector('ytd-watch-flexy');
        const app = document.querySelector('ytd-app');
        const skelVisible = skel && getComputedStyle(skel).display !== 'none' && skel.offsetHeight > 100;
        const appEmpty = !flexy || !app || app.children.length === 0;
        if (skelVisible && appEmpty) {
          sessionStorage.setItem(key, '1');
          location.reload();
        }
      } catch (_) {}
    }, 2200);
  }

  // =========================================================================
  // 3 bis. PUBLICITÉS DES VIDÉOS YOUTUBE (et YouTube Music)
  // =========================================================================
  // Le bloqueur réseau ne les voit pas : elles viennent des mêmes serveurs que
  // les vidéos et sont annoncées dans la réponse du lecteur. Comme les filtres
  // « json-prune » de uBlock Origin, ces annonces sont retirées des réponses ;
  // une publicité qui passe quand même est coupée, accélérée puis passée.
  let videoAdsInstalled = false;
  const VIDEO_ADS_CSS = [
    'ytd-ad-slot-renderer', 'ytd-in-feed-ad-layout-renderer', 'ytd-promoted-sparkles-web-renderer',
    'ytd-display-ad-renderer', 'ytd-companion-slot-renderer', 'ytd-action-companion-ad-renderer',
    'ytd-player-legacy-desktop-watch-ads-renderer', 'ytd-banner-promo-renderer', '#masthead-ad', '#player-ads',
    '.ytp-ad-overlay-container', '.ytp-ad-message-container', 'ytm-promoted-sparkles-web-renderer',
    'ytm-companion-ad-renderer', 'ad-slot-renderer', 'ytmusic-mealbar-promo-renderer',
  ].join(',') + '{display:none!important}';

  function applyVideoAds(p) {
    if (videoAdsInstalled || !p || !p.block_video_ads || !isWeb) return;
    const host = location.hostname.toLowerCase();
    const onHost = (h) => host === h || host.endsWith('.' + h);
    if (!['youtube.com', 'youtube-nocookie.com'].some(onHost)) return;
    if ((p.exempt_hosts || []).some(onHost)) return;
    videoAdsInstalled = true;

    const AD_KEYS = ['adPlacements', 'adSlots', 'playerAds', 'adBreakHeartbeatParams'];
    const strip = (o) => { for (const k of AD_KEYS) if (k in o) { try { delete o[k]; } catch (_) {} } };
    const prune = (value) => {
      try {
        if (value && typeof value === 'object') {
          strip(value);
          if (value.playerResponse && typeof value.playerResponse === 'object') strip(value.playerResponse);
        }
      } catch (_) {}
      return value;
    };
    // Les fonctions remplacées se présentent comme les originales.
    const disguise = (fn, original) => {
      try { Object.defineProperty(fn, 'toString', { value: () => Function.prototype.toString.call(original), configurable: true }); } catch (_) {}
      return fn;
    };
    const nativeParse = JSON.parse;
    JSON.parse = disguise(function parse(text, reviver) { return prune(nativeParse.apply(this, arguments)); }, nativeParse);
    const nativeJson = Response.prototype.json;
    Response.prototype.json = disguise(function json() { return nativeJson.apply(this, arguments).then(prune); }, nativeJson);
    // Réponse du lecteur écrite dans la page (`var ytInitialPlayerResponse = …`).
    let initialPlayer;
    try {
      Object.defineProperty(window, 'ytInitialPlayerResponse', {
        configurable: true,
        get: () => initialPlayer,
        set: (value) => { initialPlayer = prune(value); },
      });
    } catch (_) {}

    // Publicité qui passe quand même : sans son et accélérée jusqu'à sa fin,
    // puis le son et la vitesse de la vidéo reviennent.
    let saved = null;
    const SKIP = '.ytp-ad-skip-button, .ytp-ad-skip-button-modern, .ytp-skip-ad-button, .ytp-ad-overlay-close-button';
    const tick = () => {
      const player = document.querySelector('.html5-video-player.ad-showing, .html5-video-player.ad-interrupting');
      const video = player && player.querySelector('video');
      if (video) {
        if (!saved || saved.video !== video) {
          saved = { video, muted: video.muted, rate: video.playbackRate === 16 ? 1 : video.playbackRate };
        }
        video.muted = true;
        video.playbackRate = 16;
        if (isFinite(video.duration) && video.duration > 0 && video.currentTime < video.duration - 0.25) {
          video.currentTime = video.duration - 0.1;
        }
      } else if (saved) {
        saved.video.muted = saved.muted;
        saved.video.playbackRate = saved.rate || 1;
        saved = null;
      }
      document.querySelectorAll(SKIP).forEach((button) => { try { button.click(); } catch (_) {} });
    };
    setInterval(tick, 300);

    // Emplacements publicitaires des pages (accueil, recherche, lecture).
    ensureStyle('__tf_video_ads', VIDEO_ADS_CSS);
    document.addEventListener('DOMContentLoaded', () => ensureStyle('__tf_video_ads', VIDEO_ADS_CSS), { once: true });
  }

  // =========================================================================
  // 3 ter. ÉLÉMENTS MASQUÉS PAR L'UTILISATEUR (« Mes filtres ») ET SÉLECTEUR
  // =========================================================================
  // Règles `domaines##sélecteur` : domaines facultatifs, séparés par des
  // virgules, `~` pour exclure un domaine.
  function hiddenSelectors(p) {
    const host = location.hostname.toLowerCase();
    const onHost = (h) => host === h || host.endsWith('.' + h);
    if (!p || (p.exempt_hosts || []).some(onHost)) return [];
    const selectors = [];
    for (const rule of p.hidden_elements || []) {
      const at = rule.indexOf('##');
      if (at < 0) continue;
      const domains = rule.slice(0, at).split(',').map((d) => d.trim().toLowerCase()).filter(Boolean);
      const selector = rule.slice(at + 2).trim();
      if (!selector) continue;
      const included = domains.filter((d) => !d.startsWith('~'));
      if (domains.filter((d) => d.startsWith('~')).some((d) => onHost(d.slice(1)))) continue;
      if (included.length && !included.some(onHost)) continue;
      selectors.push(selector);
    }
    return selectors;
  }

  // Twitch réduit la vidéo pour afficher une publicité autour : la publicité
  // bloquée, l'emplacement resterait vide. Mêmes règles qu'EasyList (le bloqueur
  // n'applique que les règles réseau des listes).
  const TWITCH_AD_SLOTS = `
    .stream-display-ad__wrapper, [data-test-selector="sda-wrapper"] { display: none !important; }
    .video-player--stream-display-ad_lower-third { height: 100% !important; }
  `;

  function applyHiddenElements(p) {
    if (!isWeb) return;
    const host = location.hostname.toLowerCase();
    const onHost = (h) => host === h || host.endsWith('.' + h);
    const twitchAds = !!p && !!p.block_video_ads && onHost('twitch.tv') && !(p.exempt_hosts || []).some(onHost);
    ensureStyle('__tf_twitch_ads', twitchAds ? TWITCH_AD_SLOTS : '');
    // Une règle par sélecteur : un sélecteur invalide n'annule pas les autres.
    ensureStyle('__tf_user_hide', hiddenSelectors(p).map((s) => s + '{display:none!important}').join('\n'));
  }

  // Sélecteur CSS court et propre à l'élément (identifiant, classes, rang).
  function selectorFor(element) {
    const esc = (s) => (window.CSS && CSS.escape ? CSS.escape(s) : s);
    const unique = (selector) => {
      try { return document.querySelectorAll(selector).length === 1; } catch (_) { return false; }
    };
    const parts = [];
    let node = element;
    while (node && node.nodeType === 1 && node !== document.documentElement && parts.length < 6) {
      if (node.id && /^[A-Za-z][\w-]*$/.test(node.id) && unique('#' + esc(node.id))) {
        parts.unshift('#' + esc(node.id));
        break;
      }
      let part = node.localName;
      // Classes stables seulement (pas de numéros générés).
      const classes = Array.from(node.classList).filter((c) => /^[A-Za-z_-][\w-]*$/.test(c) && !/\d{3,}/.test(c)).slice(0, 2);
      if (classes.length) part += '.' + classes.map(esc).join('.');
      const parent = node.parentElement;
      if (parent) {
        const sameTag = Array.from(parent.children).filter((c) => c.localName === node.localName);
        const sameLook = sameTag.filter((c) => classes.every((k) => c.classList.contains(k)));
        if (sameLook.length > 1) part += ':nth-of-type(' + (sameTag.indexOf(node) + 1) + ')';
      }
      parts.unshift(part);
      if (unique(parts.join(' > '))) break;
      node = parent;
    }
    const selector = parts.join(' > ');
    try { document.querySelector(selector); } catch (_) { return ''; }
    return selector.length <= 500 ? selector : '';
  }

  // Sélecteur d'éléments (demandé par le navigateur) : l'élément sous la
  // souris est encadré ; un clic ou un appui le choisit, « Plus large »
  // remonte au parent, « Masquer » l'envoie au navigateur qui l'ajoute à
  // « Mes filtres ». `capture` : pour une image ; un clic suffit, et la zone
  // de l'élément part une fois les repères retirés.
  window.__tfPickElement = function (capture) {
    if (window.top !== window || window.__tfPicking || !document.documentElement) return;
    window.__tfPicking = true;
    const box = document.createElement('div');
    box.style.cssText = 'position:fixed;z-index:2147483646;pointer-events:none;display:none;box-sizing:border-box;'
      + 'border:2px solid #d0bcff;background:rgba(103,80,164,.28);border-radius:4px';
    const bar = document.createElement('div');
    bar.style.cssText = 'position:fixed;z-index:2147483647;left:50%;bottom:16px;transform:translateX(-50%);max-width:94vw;'
      + 'display:flex;gap:6px;align-items:center;padding:8px 10px;border-radius:18px;background:#2b2930;color:#e6e0e9;'
      + 'font:14px system-ui,sans-serif;box-shadow:0 6px 20px rgba(0,0,0,.45)';
    const label = document.createElement('span');
    label.textContent = capture ? (matchMedia('(pointer: coarse)').matches ? "Touchez l'élément à capturer" : "Cliquez l'élément à capturer (Échap : annuler)") : "Cliquez ou touchez l'élément à masquer";
    label.style.cssText = 'padding:0 6px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;max-width:46vw';
    const button = (text, primary) => {
      const b = document.createElement('button');
      b.textContent = text;
      b.style.cssText = 'border:0;border-radius:14px;padding:7px 12px;font:inherit;cursor:pointer;white-space:nowrap;'
        + (primary ? 'background:#d0bcff;color:#381e72' : 'background:transparent;color:#d0bcff');
      return b;
    };
    const wider = button('Plus large', false);
    const hide = button('Masquer', true);
    const cancel = button('Annuler', false);
    wider.disabled = hide.disabled = true;
    bar.append(...(capture ? [label, cancel] : [label, wider, hide, cancel]));
    document.documentElement.append(box, bar);
    let chosen = null;
    const pickable = (el) => el && el !== box && !bar.contains(el) && el !== document.documentElement && el !== document.body;
    const under = (x, y) => {
      const el = document.elementFromPoint(x, y);
      return pickable(el) ? el : null;
    };
    const frame = (el) => {
      if (!el) { box.style.display = 'none'; return; }
      const r = el.getBoundingClientRect();
      Object.assign(box.style, { display: 'block', left: r.left + 'px', top: r.top + 'px', width: r.width + 'px', height: r.height + 'px' });
    };
    const choose = (el) => {
      chosen = el;
      frame(el);
      const selector = selectorFor(el);
      label.textContent = selector || 'Élément sans sélecteur stable';
      wider.disabled = !pickable(el.parentElement);
      hide.disabled = !selector;
    };
    const move = (e) => { if (!chosen) frame(under(e.clientX, e.clientY)); };
    // La page ne reçoit rien pendant le choix (ni liens, ni publicités au clic).
    const swallow = (e) => {
      if (bar.contains(e.target)) return;
      e.stopPropagation();
      e.stopImmediatePropagation();
      if (e.type === 'click') {
        e.preventDefault();
        const el = under(e.clientX, e.clientY);
        if (el && capture) {
          const r = el.getBoundingClientRect();
          const area = JSON.stringify({ x: r.left + scrollX, y: r.top + scrollY, width: r.width, height: r.height });
          stop();
          requestAnimationFrame(() => requestAnimationFrame(() => post('__tf_pick:' + area)));
        } else if (el) choose(el);
      }
    };
    const events = ['click', 'mousedown', 'mouseup', 'pointerdown', 'pointerup', 'auxclick', 'contextmenu'];
    const stop = () => {
      window.__tfPicking = false;
      box.remove();
      bar.remove();
      document.removeEventListener('mousemove', move, true);
      document.removeEventListener('keydown', key, true);
      events.forEach((type) => document.removeEventListener(type, swallow, true));
    };
    const key = (e) => {
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); cancel.onclick(); }
    };
    wider.onclick = () => { if (chosen && pickable(chosen.parentElement)) choose(chosen.parentElement); };
    hide.onclick = () => {
      const selector = chosen && selectorFor(chosen);
      if (selector) {
        ensureStyle('__tf_pick_local', ((document.getElementById('__tf_pick_local') || {}).textContent || '') + selector + '{display:none!important}\n');
        post('__tf_pick:' + selector);
      }
      stop();
    };
    cancel.onclick = () => { stop(); if (capture) post('__tf_pick:'); };
    document.addEventListener('mousemove', move, true);
    document.addEventListener('keydown', key, true);
    events.forEach((type) => document.addEventListener(type, swallow, true));
  };

  // =========================================================================
  // 4. MODE SOMBRE HAUTE PERFORMANCE (Dark Reader intégré) + ANTI-FLASHS BLANCS
  // =========================================================================
  function normalizedHost() {
    return (location.hostname || '').toLowerCase().replace(/^www\./, '');
  }

  function siteRule(darkCfg) {
    if (!darkCfg || !darkCfg.sites) return null;
    const h = normalizedHost();
    return darkCfg.sites[h] || null;
  }

  function effectiveParams(darkCfg, rule) {
    return {
      state: (rule && rule.state) || 'auto',
      mode: (rule && rule.mode) || (darkCfg && darkCfg.mode) || 'dynamic',
      brightness: (rule && rule.brightness != null) ? rule.brightness : ((darkCfg && darkCfg.brightness) || 100),
      contrast: (rule && rule.contrast != null) ? rule.contrast : ((darkCfg && darkCfg.contrast) || 100),
      sepia: (rule && rule.sepia != null) ? rule.sepia : ((darkCfg && darkCfg.sepia) || 0),
      grayscale: (rule && rule.grayscale != null) ? rule.grayscale : ((darkCfg && darkCfg.grayscale) || 0),
    };
  }

  // Cadre intégré (`iframe`) : il peut être transparent et posé par-dessus une
  // vidéo (extensions de chaîne Twitch, lecteurs…), on ne lui impose donc pas de
  // fond avant de savoir s'il en a un.
  const inFrame = window.top !== window;

  function installEarlyAntiFlash(darkCfg) {
    if (!isWeb || !darkCfg || inFrame) return;
    const rule = siteRule(darkCfg);
    const p = effectiveParams(darkCfg, rule);
    if (p.state === 'force_off') {
      ensureStyle('__tf_antiflash', '');
      return;
    }
    if (darkCfg.anti_white_flash || darkCfg.active_now || p.state === 'force_on') {
      const inject = () => {
        ensureStyle(
          '__tf_antiflash',
          'html { background-color: #121418 !important; color-scheme: dark !important; }'
        );
      };
      if (document.head || document.documentElement) {
        inject();
      } else {
        const obs = new MutationObserver(() => {
          if (document.head || document.documentElement) {
            obs.disconnect();
            inject();
          }
        });
        obs.observe(document, { childList: true });
      }
    }
  }

  function measurePageBrightness() {
    // Mesure rapide sans reflot lourd : on échantillonne html, body et les conteneurs majeurs.
    let samples = [];
    let painted = false;
    const check = (el, weight) => {
      if (!el) return;
      try {
        const cs = getComputedStyle(el);
        if (cs.backgroundImage !== 'none') painted = true;
        const c = parseCssColor(cs.backgroundColor);
        if (c && c.a > 0.35) {
          samples.push({ lum: rgbLum(c), weight });
        }
      } catch (_) {}
    };
    const root = document.documentElement;
    const body = document.body;
    // Vérifie si le site déclare déjà un thème sombre explicite.
    let declaredDark = false;
    try {
      const metaCs = document.querySelector('meta[name="color-scheme" i]');
      if (metaCs && /^\s*dark\s*$/i.test(metaCs.getAttribute('content') || '')) declaredDark = true;
      if (root && root.getAttribute('data-theme') && /dark|night/i.test(root.getAttribute('data-theme'))) declaredDark = true;
      if (root && root.classList && (root.classList.contains('dark') || root.classList.contains('theme-dark'))) declaredDark = true;
      if (body && body.classList && (body.classList.contains('dark') || body.classList.contains('dark-mode'))) declaredDark = true;
    } catch (_) {}

    // Retire temporairement notre propre rideau/style pour lire la vraie luminance du site.
    const af = document.getElementById('__tf_antiflash');
    const dc = document.getElementById('__tf_dark_css');
    const dv = document.getElementById('__tf_dark_vars');
    if (af) af.disabled = true;
    if (dc) dc.disabled = true;
    if (dv) dv.disabled = true;

    check(root, 1);
    check(body, 3);
    // Cadre sans aucun fond : on voit la page (ou la vidéo) qui est derrière.
    const seeThrough = inFrame && !painted && samples.length === 0;
    if (body) {
      const mains = body.querySelectorAll('main, [role="main"], #app, #root, #content, article');
      for (let i = 0; i < mains.length && i < 4; i++) check(mains[i], 2);
      // Si body/html sont transparents, le fond navigateur par défaut est blanc (luminance = 1.0).
      if (samples.length === 0) {
        const tc = parseCssColor(getComputedStyle(body).color);
        if (tc && rgbLum(tc) > 0.65 && declaredDark) {
          samples.push({ lum: 0.1, weight: 2 });
        } else {
          samples.push({ lum: 1.0, weight: 2 });
        }
      }
    }

    if (af) af.disabled = false;
    if (dc) dc.disabled = false;
    if (dv) dv.disabled = false;

    let sum = 0, totalW = 0;
    for (const s of samples) { sum += s.lum * s.weight; totalW += s.weight; }
    const lum = totalW > 0 ? sum / totalW : 1.0;
    const isDark = lum < 0.36 || (declaredDark && lum < 0.5);
    const isBlindingWhite = lum >= 0.78;
    return { lum, isDark, isBlindingWhite, seeThrough };
  }

  let dynamicObserver = null;
  let dynamicTimer = 0;
  let processedNodes = new WeakSet();

  function clearDynamicMarks() {
    if (dynamicObserver) {
      dynamicObserver.disconnect();
      dynamicObserver = null;
    }
    if (dynamicTimer) {
      clearTimeout(dynamicTimer);
      dynamicTimer = 0;
    }
    processedNodes = new WeakSet();
    ensureStyle('__tf_dark_vars', '');
    try {
      const marked = document.querySelectorAll('[data-tf-d],[data-tf-t],[data-tf-b],[data-tf-svg]');
      for (const el of marked) {
        el.removeAttribute('data-tf-d');
        el.removeAttribute('data-tf-t');
        el.removeAttribute('data-tf-b');
        el.removeAttribute('data-tf-svg');
      }
    } catch (_) {}
  }

  function remapCssVariables() {
    const overrides = [];
    const seen = new Set();
    try {
      for (const sheet of document.styleSheets) {
        let rules;
        try { rules = sheet.cssRules; } catch (_) { continue; }
        if (!rules) continue;
        for (let i = 0; i < rules.length && i < 400; i++) {
          const r = rules[i];
          if (!r || r.type !== 1) continue;
          const sel = r.selectorText || '';
          if (sel !== ':root' && sel !== 'html' && sel !== 'body' && !sel.includes(':root')) continue;
          const st = r.style;
          for (let j = 0; j < st.length; j++) {
            const prop = st[j];
            if (!prop.startsWith('--') || seen.has(prop)) continue;
            const val = st.getPropertyValue(prop).trim();
            if (!val || val.length > 48) continue;
            const lowProp = prop.toLowerCase();
            const isBgVar = /(bg|back|surface|canvas|paper|card|modal|panel|header|nav|footer|fill|body)/.test(lowProp);
            const isTextVar = /(text|fg|fore|ink|font|title|heading|label|body-color|^--color-(base|emphasized|subtle|inverted|progressive|content))/.test(lowProp);
            const isBorderVar = /(border|divider|line|outline|stroke)/.test(lowProp);
            if (!isBgVar && !isTextVar && !isBorderVar) continue;
            const c = parseCssColor(val);
            if (!c) continue;
            const lum = rgbLum(c);
            const sat = rgbSat(c);
            const chroma = (Math.max(c.r, c.g, c.b) - Math.min(c.r, c.g, c.b)) / 255;
            if (isBgVar && lum > 0.72 && sat < 0.25) {
              const target = lum > 0.94 ? '#13161c' : lum > 0.85 ? '#1a1e26' : '#222732';
              overrides.push(`${prop}: ${target} !important;`);
              seen.add(prop);
            } else if (isTextVar && (lum < 0.20 || (lum < 0.34 && chroma < 0.22))) {
              overrides.push(`${prop}: #e4e7ee !important;`);
              seen.add(prop);
            } else if (isBorderVar && lum > 0.70 && sat < 0.25) {
              overrides.push(`${prop}: #2f3542 !important;`);
              seen.add(prop);
            }
          }
        }
      }
    } catch (_) {}
    if (overrides.length > 0) {
      ensureStyle('__tf_dark_vars', `:root, html, body {\n${overrides.join('\n')}\n}`);
    } else {
      ensureStyle('__tf_dark_vars', '');
    }
  }

  function scanDynamicQueue(queue, head, totalBudget) {
    if (!document.body || head >= queue.length || totalBudget <= 0) return;
    const start = performance.now();
    let visited = 0;
    while (head < queue.length && visited < 450 && totalBudget > 0) {
      if ((visited & 31) === 31 && performance.now() - start > 6.0) {
        break;
      }
      const el = queue[head++];
      if (!el || el.nodeType !== 1) continue;
      const tag = el.tagName;
      if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'NOSCRIPT' || tag === 'IMG' || tag === 'VIDEO' || tag === 'PICTURE' || tag === 'CANVAS' || tag === 'IFRAME') {
        continue;
      }
      visited++;
      totalBudget--;
      let hidden = false;
      if (!processedNodes.has(el)) {
        processedNodes.add(el);
        try {
          const cs = getComputedStyle(el);
          if (cs.display === 'none') {
            hidden = true;
          } else if (tag === 'SVG') {
            const rect = el.getBoundingClientRect();
            if (rect.width > 0 && rect.width <= 48 && rect.height <= 48) {
              const fc = parseCssColor(cs.fill) || parseCssColor(cs.color);
              if (fc && rgbLum(fc) < 0.22 && rgbSat(fc) < 0.2) {
                el.setAttribute('data-tf-svg', '1');
              }
            }
            continue;
          } else {
            const bg = parseCssColor(cs.backgroundColor);
            if (bg && bg.a > 0.25) {
              const lum = rgbLum(bg);
              const sat = rgbSat(bg);
              if (lum > 0.68 && sat < 0.26) {
                el.setAttribute('data-tf-d', lum > 0.93 ? '1' : lum > 0.83 ? '2' : '3');
              } else if (lum > 0.78 && sat < 0.45) {
                el.setAttribute('data-tf-d', '3');
              }
            }
            const fg = parseCssColor(cs.color);
            if (fg) {
              const fgLum = rgbLum(fg);
              const fgChroma = (Math.max(fg.r, fg.g, fg.b) - Math.min(fg.r, fg.g, fg.b)) / 255;
              if (fgLum < 0.20 || (fgLum < 0.34 && fgChroma < 0.22)) {
                el.setAttribute('data-tf-t', '1');
              }
            }
            const bc = parseCssColor(cs.borderTopColor);
            if (bc && bc.a > 0.2 && rgbLum(bc) > 0.72 && rgbSat(bc) < 0.25 && parseFloat(cs.borderTopWidth) > 0) {
              el.setAttribute('data-tf-b', '1');
            }
          }
        } catch (_) {}
      }
      if (hidden) continue;
      const children = el.children;
      if (children) {
        for (let i = 0; i < children.length; i++) {
          queue.push(children[i]);
        }
      }
    }
    if (head < queue.length && totalBudget > 0) {
      requestAnimationFrame(() => scanDynamicQueue(queue, head, totalBudget));
    }
  }

  function scanDynamicBatch(rootEl) {
    if (!rootEl || !document.body) return;
    scanDynamicQueue([rootEl], 0, 12000);
  }

  function startDynamicEngine() {
    remapCssVariables();
    if (document.body) scanDynamicBatch(document.body);
    if (!dynamicObserver && document.body) {
      dynamicObserver = new MutationObserver((mutations) => {
        if (dynamicTimer) return;
        const added = [];
        for (const m of mutations) {
          for (const n of m.addedNodes) {
            if (n && n.nodeType === 1) added.push(n);
          }
        }
        if (added.length === 0) return;
        dynamicTimer = setTimeout(() => {
          dynamicTimer = 0;
          for (let i = 0; i < added.length && i < 24; i++) {
            scanDynamicBatch(added[i]);
          }
        }, 120);
      });
      dynamicObserver.observe(document.body, { childList: true, subtree: true });
    }
  }

  function buildFilterChain(p, extra) {
    const parts = [];
    if (extra) parts.push(extra);
    if (p.brightness !== 100) parts.push(`brightness(${(p.brightness / 100).toFixed(2)})`);
    if (p.contrast !== 100) parts.push(`contrast(${(p.contrast / 100).toFixed(2)})`);
    if (p.sepia > 0) parts.push(`sepia(${(p.sepia / 100).toFixed(2)})`);
    if (p.grayscale > 0) parts.push(`grayscale(${(p.grayscale / 100).toFixed(2)})`);
    return parts.join(' ');
  }

  // Couleurs des éléments repérés par le moteur dynamique.
  const DARK_MARKS = `
        [data-tf-d="1"] { background-color: #13161c !important; }
        [data-tf-d="2"] { background-color: #1b1f27 !important; }
        [data-tf-d="3"] { background-color: #232833 !important; }
        [data-tf-t="1"] { color: #e4e7ee !important; }
        [data-tf-b="1"] { border-color: #2f3542 !important; }
        [data-tf-svg="1"] { fill: #dce1ec !important; color: #dce1ec !important; }
  `;
  // Un cadre transparent ne le reste que si son `color-scheme` est celui de la
  // page : la page assombrie garde donc le schéma clair pour ses cadres.
  const FRAME_SCHEME = 'iframe { color-scheme: light !important; }';

  function applyDarkModeCss(mode, p, seeThrough) {
    clearDynamicMarks();
    if (seeThrough) {
      // Page seulement tamisée : son filtre s'applique déjà à ses cadres.
      if (mode === 'dim') { ensureStyle('__tf_dark_css', ''); return; }
      // Cadre transparent : ses textes et ses panneaux clairs sont assombris,
      // mais ni fond ni `color-scheme` (qui le rendrait opaque).
      ensureStyle('__tf_dark_css', `
        body { color: #e4e7ee !important; }
        ${DARK_MARKS}
      `);
      startDynamicEngine();
      return;
    }
    const userFilter = buildFilterChain(p, '');
    const htmlFilterRule = userFilter ? `html { filter: ${userFilter} !important; }` : '';

    // Modes « filtre » : le fond de la page est inversé avec elle, il part donc clair.
    if (mode === 'filter') {
      const chain = buildFilterChain(p, 'invert(1) hue-rotate(180deg)');
      ensureStyle('__tf_dark_css', `
        ${FRAME_SCHEME}
        html { color-scheme: dark !important; background-color: #edebe7 !important; filter: ${chain} !important; }
        img, picture, video, canvas, iframe, embed, object, svg image, [style*="background-image"] {
          filter: invert(1) hue-rotate(180deg) !important;
        }
      `);
    } else if (mode === 'filter_plus') {
      const chain = buildFilterChain(
        {
          brightness: Math.round(p.brightness * 0.96),
          contrast: Math.round(p.contrast * 1.04),
          sepia: Math.min(100, p.sepia + 6),
          grayscale: p.grayscale,
        },
        'invert(0.92) hue-rotate(180deg)'
      );
      ensureStyle('__tf_dark_css', `
        ${FRAME_SCHEME}
        html { color-scheme: dark !important; background-color: #ffffff !important; filter: ${chain} !important; }
        img, picture, video, canvas, iframe, embed, object, svg image, [style*="background-image"] {
          filter: invert(1) hue-rotate(180deg) brightness(1.04) !important;
        }
      `);
    } else if (mode === 'static') {
      ensureStyle('__tf_dark_css', `
        ${FRAME_SCHEME}
        :root, html { color-scheme: dark !important; background-color: #0f1115 !important; }
        ${htmlFilterRule}
        body, main, article, section, aside, header, footer, nav, div, ul, ol, li, table, thead, tbody, tr, td, th, form, fieldset, dialog {
          background-color: #13161c !important;
          color: #e4e7ee !important;
          border-color: #2b313d !important;
        }
        input, textarea, select, button {
          background-color: #1e232d !important;
          color: #eef1f6 !important;
          border-color: #363e4d !important;
        }
        pre, code { background-color: #1b2029 !important; color: #dbe2f0 !important; }
        a, a * { color: #8ab4f8 !important; }
        a:visited, a:visited * { color: #c58af9 !important; }
        img, video, picture, canvas, svg { background-color: transparent !important; }
      `);
    } else if (mode === 'dim') {
      const chain = buildFilterChain(
        {
          brightness: Math.round(p.brightness * 0.72),
          contrast: Math.round(p.contrast * 0.96),
          sepia: Math.min(100, p.sepia + 8),
          grayscale: p.grayscale,
        },
        ''
      );
      ensureStyle('__tf_dark_css', `
        ${FRAME_SCHEME}
        html { color-scheme: dark !important; background-color: #181a1f !important; filter: ${chain} !important; }
      `);
    } else {
      // Dynamic (défaut) : préserve les images/vidéos/couleurs de marque, remappe variables + surfaces claires.
      ensureStyle('__tf_dark_css', `
        ${FRAME_SCHEME}
        :root, html { color-scheme: dark !important; background-color: #12151b !important; }
        ${htmlFilterRule}
        body { background-color: #13161c !important; color: #e4e7ee !important; }
        ${DARK_MARKS}
        input:not([type="checkbox"]):not([type="radio"]), textarea, select {
          background-color: #1c212b !important;
          color: #eef1f6 !important;
          border-color: #353c4a !important;
        }
        a:not([class*="btn"]):not([class*="button"]) { color: #8ab4f8; }
        a:visited:not([class*="btn"]):not([class*="button"]) { color: #c58af9; }
        ::selection { background-color: #3b5998 !important; color: #ffffff !important; }
      `);
      startDynamicEngine();
    }
  }

  let lastReportKey = '';
  function reportDarkMode(pageIsDark, applied, antiFlash) {
    if (window.top !== window) return;
    const host = normalizedHost();
    const key = `${host}|${pageIsDark}|${applied}|${antiFlash}`;
    if (key === lastReportKey) return;
    lastReportKey = key;
    post(`__tf_dark_report:${host}|${pageIsDark ? 1 : 0}|${applied ? 1 : 0}|${antiFlash ? 1 : 0}`);
  }

  function applyDarkMode(darkCfg) {
    if (!isWeb || !darkCfg) return;
    const rule = siteRule(darkCfg);
    const p = effectiveParams(darkCfg, rule);

    if (p.state === 'force_off') {
      clearDynamicMarks();
      ensureStyle('__tf_dark_css', '');
      ensureStyle('__tf_antiflash', '');
      const m = document.body ? measurePageBrightness() : { isDark: false };
      reportDarkMode(m.isDark, false, false);
      return;
    }

    if (!document.body) {
      installEarlyAntiFlash(darkCfg);
      return;
    }

    const m = measurePageBrightness();

    if (p.state === 'force_on') {
      applyDarkModeCss(p.mode, p, m.seeThrough);
      ensureStyle('__tf_antiflash', '');
      reportDarkMode(m.isDark, true, false);
      return;
    }

    // Mode Auto
    if (darkCfg.active_now) {
      if (darkCfg.auto_detect_dark && m.isDark) {
        clearDynamicMarks();
        ensureStyle('__tf_dark_css', '');
        ensureStyle('__tf_antiflash', '');
        reportDarkMode(true, false, false);
      } else {
        applyDarkModeCss(p.mode, p, m.seeThrough);
        ensureStyle('__tf_antiflash', '');
        reportDarkMode(false, true, false);
      }
      return;
    }

    // Mode sombre global désactivé : protection contre les flashs blancs / pages aveuglantes.
    if (darkCfg.anti_white_flash && m.isBlindingWhite) {
      applyDarkModeCss(p.mode, p, m.seeThrough);
      ensureStyle('__tf_antiflash', '');
      reportDarkMode(false, false, true);
    } else {
      clearDynamicMarks();
      ensureStyle('__tf_dark_css', '');
      ensureStyle('__tf_antiflash', '');
      reportDarkMode(m.isDark, false, false);
    }
  }

  // =========================================================================
  // 5. ÉTAT DE LA PAGE POUR LA MISE EN VEILLE (défilement, saisie en cours)
  // =========================================================================
  // Le navigateur décharge un onglet inactif quand la mémoire manque : il
  // retient la position de défilement pour la rétablir au rechargement, et
  // n'y touche pas tant qu'un champ modifié n'a pas été envoyé. Cadre
  // principal seulement ; signalé seulement quand l'état change.
  if (isWeb && window.top === window) {
    const edited = new Set();
    const ignoredTypes = /^(button|submit|reset|image|hidden)$/i;
    const isField = (el) => !!el && (el.isContentEditable ||
      ((el.tagName === 'INPUT' && !ignoredTypes.test(el.type || '')) || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT'));
    // Modifié = différent de sa valeur d'origine (un message envoyé puis
    // effacé, comme dans une messagerie, ne compte plus).
    const isModified = (el) => {
      if (el.isContentEditable) return (el.textContent || '').trim() !== '';
      if (el.tagName === 'SELECT') return Array.from(el.options).some((o) => o.selected !== o.defaultSelected);
      if (el.type === 'checkbox' || el.type === 'radio') return el.checked !== el.defaultChecked;
      return el.value !== el.defaultValue;
    };
    const formDirty = () => {
      for (const el of edited) {
        if (!el.isConnected) { edited.delete(el); continue; }
        if (isModified(el)) return true;
      }
      return false;
    };
    let lastPageState = '';
    let pageStateTimer = 0;
    const reportPageState = () => {
      pageStateTimer = 0;
      const msg = Math.round(window.scrollX) + '|' + Math.round(window.scrollY) + '|' + (formDirty() ? 1 : 0);
      if (msg !== lastPageState) {
        lastPageState = msg;
        post('__tf_page_state:' + msg);
      }
    };
    const schedulePageState = () => {
      if (!pageStateTimer) pageStateTimer = setTimeout(reportPageState, 800);
    };
    const onFieldEdit = (event) => {
      const target = event.composedPath ? event.composedPath()[0] : event.target;
      if (isField(target)) { edited.add(target); schedulePageState(); }
    };
    document.addEventListener('input', onFieldEdit, true);
    document.addEventListener('change', onFieldEdit, true);
    // Formulaire envoyé : plus rien à perdre.
    document.addEventListener('submit', () => { edited.clear(); schedulePageState(); }, true);
    window.addEventListener('scroll', schedulePageState, { passive: true });
  }

  // =========================================================================
  // POINT D'ENTRÉE & MISE À JOUR EN DIRECT
  // =========================================================================
  window.__tfApplyState = function(nextState) {
    state = nextState || state;
    applyPrivacyBoot(state.privacy);
    applyPerformance(state.performance);
    applyDarkMode(state.dark);
    applyHiddenElements(state.privacy);
  };

  // Exécution immédiate avant premier rendu (document-start)
  try { applyPrivacyBoot(state.privacy); } catch (_) {}
  try { applyVideoAds(state.privacy); } catch (_) {}
  try { applyHiddenElements(state.privacy); } catch (_) {}
  try { installEarlyAntiFlash(state.dark); } catch (_) {}

  const onReady = () => {
    applyPerformance(state.performance);
    applyDarkMode(state.dark);
    applyHiddenElements(state.privacy);
    extractThemeColor();
    extractPwaColor();
    // Seconde passe légère après hydratation SPA (React / YouTube / Notion)
    setTimeout(() => {
      applyPerformance(state.performance);
      applyDarkMode(state.dark);
      extractThemeColor();
      extractPwaColor();
    }, 450);
  };

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', onReady, { once: true });
  } else {
    onReady();
  }
  window.addEventListener('load', () => {
    applyDarkMode(state.dark);
    extractThemeColor();
    extractPwaColor();
    checkYoutubeColdStartSkeleton();
  }, { once: true });

  // Suivi des navigations SPA (`pushState` / `popstate`) pour rafraîchir couleur et mode sombre.
  const onNav = () => setTimeout(() => { extractThemeColor(); applyDarkMode(state.dark); }, 200);
  window.addEventListener('popstate', onNav);
  try {
    const origPush = history.pushState;
    history.pushState = function() { const r = origPush.apply(this, arguments); onNav(); return r; };
    const origReplace = history.replaceState;
    history.replaceState = function() { const r = origReplace.apply(this, arguments); onNav(); return r; };
  } catch (_) {}
})();"#;

#[cfg(test)]
mod tests {

    #[test]
    fn page_state_messages_are_parsed_strictly() {
        assert_eq!(super::parse_page_state("0|1250|1"), Some((0, 1250, true)));
        assert_eq!(super::parse_page_state("-3|0|0"), Some((-3, 0, false)));
        assert_eq!(super::parse_page_state("0|12"), None);
        assert_eq!(super::parse_page_state("0|12|2"), None);
        assert_eq!(super::parse_page_state("0|12|1|x"), None);
        assert_eq!(super::parse_page_state("a|12|1"), None);
        let script = build_document_script(&PrivacyConfig::default(), &PerformanceConfig::default(), &DarkModeConfig::default());
        assert!(script.contains(&format!("post('{}'", super::PAGE_STATE_PREFIX)));
        let restore = super::restore_scroll_script(10, 2400);
        assert!(restore.contains("const x = 10, y = 2400;"));
    }

    #[test]
    fn sites_without_blocking_and_sign_in_pages_are_left_untouched() {
        let privacy = PrivacyConfig { exempt_hosts: vec!["x.com".into()], ..PrivacyConfig::default() };
        let script = build_document_script(&privacy, &PerformanceConfig::default(), &DarkModeConfig::default());
        assert!(script.contains("\"exempt_hosts\":[\"x.com\"]"));
        assert!(script.contains("accounts.google.com"));
        assert!(script.contains("fingerprintSafe"));
        // Captchas : sortie avant toute retouche.
        let captcha = script.find("'hcaptcha.com'").unwrap();
        assert!(captcha < script.find("__titanfoxRuntimeInstalled").unwrap());
    }

    #[test]
    fn transparent_frames_never_get_a_background() {
        let script = build_document_script(&PrivacyConfig::default(), &PerformanceConfig::default(), &DarkModeConfig::default());
        // Pas de fond anti-flash dans un cadre, et chaque mode laisse ses cadres
        // dans le schéma clair (sinon un cadre transparent devient opaque).
        assert!(script.contains("if (!isWeb || !darkCfg || inFrame) return;"));
        assert_eq!(script.matches("${FRAME_SCHEME}").count(), 5);
        assert_eq!(script.matches("applyDarkModeCss(p.mode, p, m.seeThrough)").count(), 3);
    }

    #[test]
    fn youtube_video_ads_follow_the_blocker() {
        let off = build_document_script(&PrivacyConfig::default(), &PerformanceConfig::default(), &DarkModeConfig::default());
        assert!(!off.contains("\"block_video_ads\""));
        let privacy = PrivacyConfig { block_video_ads: true, ..PrivacyConfig::default() };
        let on = build_document_script(&privacy, &PerformanceConfig::default(), &DarkModeConfig::default());
        assert!(on.contains("\"block_video_ads\":true"));
        assert!(on.contains("applyVideoAds(state.privacy)"));
        assert!(on.contains("'adPlacements'"));
    }

    use super::*;

    #[test]
    fn strips_tracking_query_parameters_and_preserves_real_ones() {
        assert_eq!(
            strip_tracking_params("https://example.com/article?id=42&utm_source=twitter&fbclid=abc123#top"),
            Some("https://example.com/article?id=42#top".into())
        );
        assert_eq!(
            strip_tracking_params("https://youtu.be/dQw4w9WgXcQ?si=secretToken"),
            Some("https://youtu.be/dQw4w9WgXcQ".into())
        );
        assert_eq!(strip_tracking_params("https://example.com/search?q=rust&page=2"), None);
    }

    #[test]
    fn upgrades_public_http_but_skips_local_hosts() {
        assert_eq!(upgrade_to_https("http://example.org/test?a=1"), Some("https://example.org/test?a=1".into()));
        assert_eq!(upgrade_to_https("https://example.org/"), None);
        assert_eq!(upgrade_to_https("http://localhost:3000/"), None);
        assert_eq!(upgrade_to_https("http://127.0.0.1:8080/"), None);
        assert_eq!(upgrade_to_https("http://192.168.1.1/admin"), None);
        assert_eq!(upgrade_to_https("http://nas.local/"), None);
    }

    #[test]
    fn detects_third_party_domains_accurately() {
        assert!(!is_third_party("https://cdn.youtube.com/a.js", "https://www.youtube.com/watch?v=1"));
        assert!(is_third_party("https://analytics.tracker.net/p.js", "https://www.youtube.com/watch?v=1"));
        assert!(!is_third_party("https://img.bbc.co.uk/a.png", "https://www.bbc.co.uk/news"));
        assert!(is_third_party("https://ads.other.co.uk/a.js", "https://www.bbc.co.uk/news"));
    }

    #[test]
    fn trims_referer_to_origin_only() {
        assert_eq!(
            origin_only("https://www.example.com/private/path?token=xyz"),
            Some("https://www.example.com/".into())
        );
        assert_eq!(origin_only("about:blank"), None);
    }
}

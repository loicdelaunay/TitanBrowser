package io.github.loicdelaunay.titanfox.browser

import uniffi.titanfox_core_ffi.HttpLoginSecret
import android.Manifest
import android.annotation.SuppressLint
import android.app.DownloadManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.graphics.Bitmap
import android.graphics.Color
import android.net.Uri
import android.net.http.SslError
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.view.View
import java.io.ByteArrayInputStream
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.HttpAuthHandler
import android.webkit.PermissionRequest
import android.webkit.RenderProcessGoneDetail
import android.webkit.SslErrorHandler
import android.webkit.URLUtil
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.webkit.ProfileStore
import androidx.webkit.UserAgentMetadata
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.Autoplay

/** Fabrique et réglages des WebView, et ce que les pages demandent. */
internal object Pages {
    private var mobileAgent: String? = null
    private var desktopAgent: String? = null

    /**
     * Agent utilisateur : celui de Chrome pour Android, sans les marques de
     * WebView (« ; wv », « Version/4.0 ») que certains services de connexion
     * refusent (« ce navigateur n'est pas sécurisé »).
     */
    private fun agents(context: Context): Pair<String, String> {
        mobileAgent?.let { return it to desktopAgent!! }
        val default = runCatching { WebSettings.getDefaultUserAgent(context) }.getOrDefault("")
        val mobile = default.replace("; wv)", ")").replace(Regex(""" Version/\d+(\.\d+)*"""), "")
        val chrome = Regex("""Chrome/(\d+)""").find(default)?.groupValues?.get(1) ?: "140"
        val desktop = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/$chrome.0.0.0 Safari/537.36"
        mobileAgent = mobile
        desktopAgent = desktop
        return mobile to desktop
    }

    /** Indices client d'origine de la WebView (« Android WebView »), pour les préréglages qui n'en ont pas. */
    private var engineMetadata: UserAgentMetadata? = null

    /**
     * Navigateur annoncé aux sites (réglage, Chrome par défaut) : agent
     * utilisateur et indices client (`Sec-CH-UA`), calculés par le cœur comme
     * sur ordinateur. Sans eux, les sites voient « Android WebView » et
     * certains refusent la connexion. `desktop` : version pour ordinateur.
     */
    fun applyUserAgent(view: WebView, desktop: Boolean, settings: AppSettings) {
        val engine = runCatching { WebSettings.getDefaultUserAgent(view.context) }.getOrDefault("")
        val chosen = runCatching { uniffi.titanfox_core_ffi.userAgent(settings.userAgent, settings.customUserAgent, engine, desktop) }
        val (mobile, computer) = agents(view.context)
        view.settings.userAgentString = when {
            chosen.isSuccess -> chosen.getOrNull()?.userAgent
                // « Moteur » (ou texte vide) : celui de la WebView, en version ordinateur au besoin.
                ?: if (desktop) computer else engine
            // Cœur indisponible : Chrome, comme avant.
            else -> if (desktop) computer else mobile
        }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.USER_AGENT_METADATA)) {
            val original = engineMetadata ?: WebSettingsCompat.getUserAgentMetadata(view.settings).also { engineMetadata = it }
            val record = chosen.getOrNull()?.takeIf { it.brands.isNotEmpty() }
            val metadata = record?.let {
                UserAgentMetadata.Builder(original)
                    .setBrandVersionList(
                        it.brands.map { brand ->
                            UserAgentMetadata.BrandVersion.Builder()
                                .setBrand(brand.brand)
                                .setMajorVersion(brand.majorVersion)
                                .setFullVersion(brand.fullVersion)
                                .build()
                        },
                    )
                    .setFullVersion(it.fullVersion)
                    .setPlatform(it.platform)
                    .setPlatformVersion(it.platformVersion)
                    .setMobile(it.mobile)
                    .build()
            } ?: original
            runCatching { WebSettingsCompat.setUserAgentMetadata(view.settings, metadata) }
        }
        view.settings.useWideViewPort = true
    }

    @SuppressLint("SetJavaScriptEnabled")
    fun create(context: Context, tab: Tab, browser: Browser, settings: AppSettings): WebView {
        val view = PageView(context, tab.incognito) { tab.history.touched = true }
        // Le profil (navigation privée) doit être choisi avant tout autre appel.
        if (tab.incognito && browser.incognitoSupported) {
            try {
                ProfileStore.getInstance().getOrCreateProfile(INCOGNITO_PROFILE)
                WebViewCompat.setProfile(view, INCOGNITO_PROFILE)
            } catch (_: IllegalStateException) {
                // Profil indisponible : l'onglet reste séparé de l'historique et de la synchronisation.
            }
        }
        view.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = true
            setSupportMultipleWindows(true)
            javaScriptCanOpenWindowsAutomatically = true
            loadWithOverviewMode = true
            useWideViewPort = true
            builtInZoomControls = true
            displayZoomControls = false
            setSupportZoom(true)
            mixedContentMode = WebSettings.MIXED_CONTENT_COMPATIBILITY_MODE
            allowFileAccess = false
            allowContentAccess = true
            setGeolocationEnabled(true)
        }
        // Le mode sombre des pages est celui de TitanFox (script) : pas celui de la WebView.
        if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
            WebSettingsCompat.setAlgorithmicDarkeningAllowed(view.settings, false)
        }
        // Clés d'accès (passkeys) des sites, par le gestionnaire choisi dans Android
        // (Google, Bitwarden…) ; certains gestionnaires n'acceptent que les navigateurs qu'ils ont validés.
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_AUTHENTICATION) && canRequestPasskeysForSites(view.context)) {
            WebSettingsCompat.setWebAuthenticationSupport(view.settings, WebSettingsCompat.WEB_AUTHENTICATION_SUPPORT_FOR_BROWSER)
        }
        browser.content?.let { installScript(view, tab, it, browser) }
        installNotifications(view, tab, browser)
        browser.passwords?.applyTo(view)
        // Messages du script des pages (couleur de thème, rapport du mode sombre).
        if (WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER)) {
            WebViewCompat.addWebMessageListener(view, "ipc", setOf("*")) { _, message, origin, isMainFrame, _ ->
                val data = message.data
                if (isMainFrame && data != null) browser.onPageMessage(tab, data, origin.toString())
            }
        }
        applyTabSettings(view, tab, settings)
        view.webViewClient = PageClient(tab, browser)
        view.webChromeClient = ChromeClient(tab, browser)
        view.setDownloadListener { url, agent, disposition, mime, _ -> download(view.context, browser, url, agent, disposition, mime, referrer = tab.url) }
        view.setFindListener { current, total, _ -> browser.onFindResult(if (total == 0) 0 else current + 1, total) }
        view.setOnScrollChangeListener { v, _, y, _, oldY -> browser.onScroll(v as WebView, y - oldY, y) }
        view.setOnLongClickListener { longPress(view, tab, browser) }
        // Où le doigt se pose : le menu d'appui long peut s'ouvrir à cet endroit.
        @Suppress("ClickableViewAccessibility")
        view.setOnTouchListener { v, event ->
            if (event.actionMasked == android.view.MotionEvent.ACTION_DOWN) {
                tab.history.touched = true
                val origin = IntArray(2).also(v::getLocationInWindow)
                tab.lastTouch = (origin[0] + event.x.toInt()) to (origin[1] + event.y.toInt())
            }
            false
        }
        view.isVerticalScrollBarEnabled = true
        return view
    }

    /** L'API `Notification` des pages, que la WebView n'a pas (remplace l'ancien script). */
    fun installNotifications(view: WebView, tab: Tab, browser: Browser) {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) return
        tab.notificationHandler?.remove()
        tab.notificationHandler = browser.notifications.script(tab.incognito).takeIf { it.isNotEmpty() }?.let { WebViewCompat.addDocumentStartJavaScript(view, it, setOf("*")) }
    }

    /** Script de chaque document, exécuté avant son premier rendu (remplace l'ancien). */
    fun installScript(view: WebView, tab: Tab, content: ContentFilter, browser: Browser) {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) return
        // Un script par addon : une erreur dans l'un n'arrête pas les autres.
        tab.addonHandlers.forEach { it.remove() }
        tab.addonHandlers = runCatching { content.addons?.scripts(tab.incognito) }.getOrNull().orEmpty()
            .map { WebViewCompat.addDocumentStartJavaScript(view, it, setOf("*")) }
        tab.passwordHandler?.remove()
        tab.passwordHandler = browser.passwords?.script(tab)?.let { WebViewCompat.addDocumentStartJavaScript(view, it, setOf("*")) }
        tab.scriptHandler?.remove()
        tab.scriptHandler = content.script(tab.incognito).takeIf { it.isNotEmpty() }?.let { WebViewCompat.addDocumentStartJavaScript(view, it, setOf("*")) }
    }

    /**
     * Réglages propres à l'onglet (navigation privée ou classique) : lecture
     * automatique et cookies tiers. Appelé à la création de la page et quand
     * les réglages changent.
     */
    fun applyTabSettings(view: WebView, tab: Tab, settings: AppSettings) {
        val s = settings.forTab(tab.incognito)
        applyUserAgent(view, tab.desktopMode, s)
        // Paiements sur le Web (Payment Request) : applications de paiement d'Android (Google Pay…).
        if (WebViewFeature.isFeatureSupported(WebViewFeature.PAYMENT_REQUEST)) {
            WebSettingsCompat.setPaymentRequestEnabled(view.settings, s.webPayments)
        }
        val scripts = WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)
        // « Sans son seulement » : la WebView laisse tout démarrer, le script retient ce qui a du son.
        // Sans scripts de document, rien ne démarre sans geste (le plus sûr).
        val guard = s.autoplay == Autoplay.MUTED && scripts
        view.settings.mediaPlaybackRequiresUserGesture = s.autoplay == Autoplay.NEVER || (s.autoplay == Autoplay.MUTED && !scripts)
        if (guard != (tab.autoplayHandler != null)) {
            tab.autoplayHandler?.remove()
            tab.autoplayHandler = if (guard) WebViewCompat.addDocumentStartJavaScript(view, AUTOPLAY_GUARD, setOf("*")) else null
        }
        CookieManager.getInstance().setAcceptThirdPartyCookies(view, s.thirdPartyCookies)
    }

    /**
     * Lecture automatique « sans son seulement », comme Chrome : les vidéos
     * muettes (aperçus au toucher, fonds animés) démarrent seules ; le son
     * attend que la personne ait touché la page (activation de l'utilisateur).
     */
    private val AUTOPLAY_GUARD = """
        (function () {
          if (window.__tfAutoplay) return;
          window.__tfAutoplay = true;
          var activation = navigator.userActivation;
          function allowed(media) {
            return media.muted || media.volume === 0 || !activation || activation.hasBeenActive;
          }
          var play = HTMLMediaElement.prototype.play;
          HTMLMediaElement.prototype.play = function () {
            if (!allowed(this)) {
              return Promise.reject(new DOMException("La lecture automatique avec le son attend un geste sur la page.", "NotAllowedError"));
            }
            return play.apply(this, arguments);
          };
          // Son rétabli sans geste pendant la lecture (même hors de la page) : mis en pause, comme Chrome.
          ["muted", "volume"].forEach(function (name) {
            var property = Object.getOwnPropertyDescriptor(HTMLMediaElement.prototype, name);
            if (!property || !property.set) return;
            Object.defineProperty(HTMLMediaElement.prototype, name, {
              configurable: true,
              enumerable: property.enumerable,
              get: property.get,
              set: function (value) {
                property.set.call(this, value);
                if (!this.paused && !allowed(this)) this.pause();
              },
            });
          });
          // Attribut autoplay avec le son : mis en pause dès le départ.
          document.addEventListener("play", function (event) {
            var media = event.target;
            if (media instanceof HTMLMediaElement && !media.paused && !allowed(media)) media.pause();
          }, true);
        })();
    """.trimIndent()

    /** Appui long : menu des liens et des images (comme Chrome). */
    private fun longPress(view: WebView, tab: Tab, browser: Browser): Boolean {
        val hit = view.hitTestResult
        when (hit.type) {
            WebView.HitTestResult.SRC_ANCHOR_TYPE -> {
                browser.linkMenu = LinkMenu(hit.extra, null, tab.incognito, tab.lastTouch?.first, tab.lastTouch?.second)
                return true
            }
            WebView.HitTestResult.IMAGE_TYPE -> {
                browser.linkMenu = LinkMenu(null, hit.extra, tab.incognito, tab.lastTouch?.first, tab.lastTouch?.second)
                return true
            }
            WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE -> {
                val image = hit.extra
                val message = Handler(Looper.getMainLooper()) { msg ->
                    val link = msg.data.getString("url")
                    browser.linkMenu = LinkMenu(link, image, tab.incognito, tab.lastTouch?.first, tab.lastTouch?.second)
                    true
                }.obtainMessage()
                view.requestFocusNodeHref(message)
                return true
            }
        }
        return false
    }

    fun download(context: Context, browser: Browser, url: String, agent: String, disposition: String?, mime: String?, referrer: String? = null) {
        if (!url.startsWith("http")) {
            browser.messages.tryEmit("Ce téléchargement n'est pas pris en charge.")
            return
        }
        val downloader = browser.downloader
        if (downloader != null) {
            // Android 13+ : la notification d'avancement demande une autorisation (une fois).
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                browser.host?.requestAndroidPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS)) {}
            }
            // Fichier .torrent : le torrent lui-même est téléchargé (librqbit).
            val torrent = mime == "application/x-bittorrent" || url.substringBefore('?').lowercase().endsWith(".torrent")
            if (torrent) {
                downloader.torrent(url)
            } else {
                val name = URLUtil.guessFileName(url, disposition, mime)
                val cookies = CookieManager.getInstance().getCookie(url)
                val from = referrer?.takeIf { it.startsWith("http") }
                // « Toujours demander où enregistrer » : nom et dossier choisis avant de commencer.
                if (browser.askDownloads) {
                    browser.downloadPrompt = DownloadPrompt(url, name, from, cookies, agent)
                } else {
                    downloader.http(url, from, cookies, agent, name)
                }
            }
            return
        }
        runCatching {
            val name = URLUtil.guessFileName(url, disposition, mime)
            val request = DownloadManager.Request(Uri.parse(url))
                .setTitle(name)
                .setMimeType(mime)
                .addRequestHeader("User-Agent", agent)
                .setNotificationVisibility(DownloadManager.Request.VISIBILITY_VISIBLE_NOTIFY_COMPLETED)
                .setDestinationInExternalPublicDir(Environment.DIRECTORY_DOWNLOADS, name)
            CookieManager.getInstance().getCookie(url)?.let { request.addRequestHeader("Cookie", it) }
            context.getSystemService(DownloadManager::class.java).enqueue(request)
            browser.messages.tryEmit("Téléchargement de « $name »…")
        }.onFailure { browser.messages.tryEmit("Téléchargement impossible : ${it.message}") }
    }

    /** Origine d'une adresse, comme sur ordinateur : « https://exemple.fr » (port gardé s'il n'est pas celui par défaut). */
    fun originOf(url: String): String {
        val uri = Uri.parse(url)
        val scheme = uri.scheme ?: return url.trimEnd('/')
        val host = uri.host ?: return url.trimEnd('/')
        val port = uri.port.takeIf { it != -1 && !(scheme == "https" && it == 443) && !(scheme == "http" && it == 80) }
        return "$scheme://$host" + (port?.let { ":$it" } ?: "")
    }

    /** Couleur CSS simple (#rgb, #rrggbb, rgb(), nom) en ARGB, sinon null. */
    fun parseCssColor(value: String): Int? {
        val text = value.trim().trim('"').trim().lowercase()
        if (text.isEmpty()) return null
        Regex("""^#([0-9a-f]{3})$""").find(text)?.let { m ->
            val (r, g, b) = m.groupValues[1].map { "$it$it".toInt(16) }
            return Color.rgb(r, g, b)
        }
        Regex("""^rgba?\(\s*(\d+)[\s,]+(\d+)[\s,]+(\d+)""").find(text)?.let { m ->
            val (r, g, b) = m.groupValues.drop(1).map { it.toInt().coerceIn(0, 255) }
            return Color.rgb(r, g, b)
        }
        return runCatching { Color.parseColor(text) }.getOrNull()?.let { it or (0xFF shl 24) }
    }

    /** Couleur dominante d'une icône (à défaut de couleur de thème du site). */
    fun faviconColor(icon: Bitmap): Int? {
        val small = Bitmap.createScaledBitmap(icon, 16, 16, true)
        var r = 0L
        var g = 0L
        var b = 0L
        var weight = 0L
        for (y in 0 until 16) for (x in 0 until 16) {
            val p = small.getPixel(x, y)
            if (Color.alpha(p) < 200) continue
            val hsv = FloatArray(3)
            Color.colorToHSV(p, hsv)
            // Les couleurs vives comptent plus que le blanc, le noir et les gris.
            val w = (hsv[1] * hsv[2] * 100).toLong() + 1
            r += Color.red(p) * w
            g += Color.green(p) * w
            b += Color.blue(p) * w
            weight += w
        }
        if (weight < 200) return null
        return Color.rgb((r / weight).toInt(), (g / weight).toInt(), (b / weight).toInt())
    }

    const val THEME_COLOR_JS =
        "(function(){var m=document.querySelectorAll('meta[name=\"theme-color\"]');" +
            "for(var i=0;i<m.length;i++){var q=m[i].getAttribute('media');" +
            "if(!q||window.matchMedia(q).matches)return m[i].content;}return '';})()"
}

/**
 * Page web. Onglet privé : clavier en mode privé dans les champs de la page
 * (le clavier n'apprend rien de ce qui est tapé), comme Chrome.
 */
private class PageView(context: Context, private val incognito: Boolean, private val onKey: () -> Unit) : WebView(context) {
    override fun dispatchKeyEvent(event: android.view.KeyEvent): Boolean {
        if (event.action == android.view.KeyEvent.ACTION_DOWN) onKey()
        return super.dispatchKeyEvent(event)
    }

    override fun onCreateInputConnection(outAttrs: android.view.inputmethod.EditorInfo): android.view.inputmethod.InputConnection? {
        val connection = super.onCreateInputConnection(outAttrs)
        if (incognito) outAttrs.imeOptions = outAttrs.imeOptions or android.view.inputmethod.EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
        return connection
    }
}

internal class PageClient(private val tab: Tab, private val browser: Browser) : WebViewClient() {
    /** Page qui émet les requêtes (exceptions du bloqueur, requêtes tierces). */
    @Volatile private var page: String = tab.url

    /** Bloqueur de publicités : appelé depuis les fils réseau de la WebView. */
    override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse? {
        val url = request.url.toString()
        if (request.isForMainFrame) {
            page = url
            tab.images.nextPage()
            if (!url.startsWith("http")) return null
            // Fenêtre demandée par une page : refusée avant d'apparaître si elle est publicitaire.
            if (tab.windowOpener != null && browser.checkWindow(tab, url)) {
                return WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))
            }
            // Site bloqué en entier (« Bloquer ce site », sites dangereux) : la page de TitanFox.
            val content = browser.content
            if (content != null && request.method.equals("GET", ignoreCase = true) && content.blocksDocument(url, tab.incognito)) {
                return WebResourceResponse("text/html", "utf-8", ByteArrayInputStream(content.blockedPage(url).toByteArray()))
            }
            // Site public en http : rien n'est envoyé avant l'accord de l'utilisateur.
            val problem = PageProblem.insecure(url, browser.exceptions, tab.incognito) ?: return null
            tab.pendingProblem = problem
            view.post { if (tab.pendingProblem === problem) browser.onProblem(tab, problem) }
            return WebResourceResponse("text/html", "utf-8", ByteArrayInputStream("<!doctype html><title></title>".toByteArray()))
        }
        if (!url.startsWith("http")) return null
        val headers = request.requestHeaders
        val accept = headers["Accept"] ?: headers["accept"].orEmpty()
        val dest = headers["Sec-Fetch-Dest"] ?: headers["sec-fetch-dest"].orEmpty()
        if (browser.content?.shouldBlock(url, page, accept, dest, tab.incognito) != true) return optimizedImage(url, request)
        val media = dest == "image" || dest == "iframe" || accept.startsWith("image/") || accept.startsWith("text/html")
        browser.onBlocked(tab, url, media)
        return WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))
    }

    /** Optimisation réseau : image réduite par le serveur (jamais pour un onglet privé). */
    private fun optimizedImage(url: String, request: WebResourceRequest): WebResourceResponse? {
        val optimizer = browser.optimizer?.takeIf { !tab.incognito && browser.optimizes } ?: return null
        val image = ImageRequest(url, request.requestHeaders, page, browser.thirdPartyCookies)
        if (!image.isPlainImage(request.method)) return null
        val stream = optimizer.open(image, tab.images) { browser.retryImage(tab, url) } ?: return null
        // Le type n'est qu'indicatif : Blink reconnaît une image matricielle à son contenu.
        return WebResourceResponse("image/webp", null, stream)
    }

    override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
        val uri = request.url
        when (uri.scheme?.lowercase()) {
            "http", "https" -> {
                if (request.isForMainFrame) {
                    page = uri.toString()
                    // Redirection vers un site en http : elle ne passe pas par shouldInterceptRequest,
                    // la page est donc demandée à part pour que l'avertissement s'affiche.
                    if (request.isRedirect && PageProblem.insecure(page, browser.exceptions, tab.incognito) != null) {
                        view.loadUrl(page)
                        return true
                    }
                }
                // Script utilisateur, sur un lien touché : montré avant d'être installé.
                if (request.isForMainFrame && request.hasGesture() && browser.offerUserScript(tab, uri.toString())) return true
                // Paramètres de pistage (utm_…, fbclid…) retirés des liens suivis, comme sur ordinateur.
                val cleaned = if (request.isForMainFrame && !request.isRedirect) browser.content?.clean(uri.toString()) else null
                if (cleaned != null && cleaned != uri.toString()) {
                    view.loadUrl(cleaned)
                    return true
                }
                return false
            }
            "about", "data", "javascript", "blob", "file" -> return false
            // Lien magnet : torrent ajouté aux téléchargements de TitanFox.
            "magnet" -> browser.downloader?.let { downloader ->
                downloader.torrent(uri.toString())
                return true
            }
        }
        // Autre application (mail, téléphone, intent://) : seulement après un geste
        // de l'utilisateur ou une redirection (retour de connexion), comme Chrome.
        if (!request.hasGesture() && !request.isRedirect) return true
        val host = browser.host ?: return true
        if (uri.scheme.equals("intent", ignoreCase = true)) {
            val intent = runCatching { Intent.parseUri(uri.toString(), Intent.URI_INTENT_SCHEME) }.getOrNull() ?: return true
            intent.addCategory(Intent.CATEGORY_BROWSABLE)
            intent.component = null
            intent.selector = null
            if (host.openExternal(intent)) return true
            val fallback = intent.getStringExtra("browser_fallback_url")
            if (fallback != null && (fallback.startsWith("https://") || fallback.startsWith("http://"))) {
                view.loadUrl(fallback)
            } else if (intent.`package` != null) {
                host.openExternal(Intent(Intent.ACTION_VIEW, Uri.parse("market://details?id=${intent.`package`}")))
            }
            return true
        }
        if (!host.openExternal(Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE))) {
            browser.messages.tryEmit("Aucune application ne sait ouvrir ce lien.")
        }
        return true
    }

    override fun onPageStarted(view: WebView, url: String, favicon: Bitmap?) {
        page = url
        tab.images.leave()
        tab.blocked = 0
        tab.readerable = false
        tab.readerMode = false
        tab.pageIsDark = false
        tab.darkApplied = false
        // WebView trop ancienne pour les scripts de document : injecté au plus tôt ici.
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT)) {
            browser.content?.script(tab.incognito)?.takeIf { it.isNotEmpty() }?.let { view.evaluateJavascript(it, null) }
        }
        tab.url = url
        tab.loading = true
        val pending = tab.pendingProblem?.takeIf { it.url == url }
        tab.pendingProblem = pending
        tab.problem = pending
        browser.passwords?.onPageStarted(tab)
        browser.notifications.onPageStarted(tab)
        tab.certificateAccepted = url.startsWith("https://") && browser.exceptions.hasCertificate(Uri.parse(url).host.orEmpty(), tab.incognito)
        tab.themeColor = null
        tab.favicon = if (pending == null) favicon else null
        if (view === browser.active?.webView) browser.barsHidden = false
        browser.changed()
    }

    /** La page s'affiche ; elle peut ne jamais finir de charger. */
    override fun onPageCommitVisible(view: WebView, url: String) {
        browser.passwords?.onPageShown(tab, complete = false)
    }

    override fun onPageFinished(view: WebView, url: String) {
        // Première page web chargée : la fenêtre ouverte par une page redevient un onglet ordinaire.
        if (url.startsWith("http")) tab.windowOpener = null
        tab.loading = false
        tab.canGoBack = tab.history.steps() != null
        tab.canGoForward = view.canGoForward()
        // Page d'avertissement ou d'erreur : ni couleur, ni historique.
        if (tab.problem != null) {
            browser.changed()
            return
        }
        view.evaluateJavascript(Pages.THEME_COLOR_JS) { value ->
            val color = value?.let(Pages::parseCssColor)
            tab.themeColor = color ?: tab.favicon?.let(Pages::faviconColor)
        }
        browser.onVisited(tab)
        browser.onPageReady(tab, view)
        browser.passwords?.onPageShown(tab, complete = true)
        browser.changed()
    }

    override fun doUpdateVisitedHistory(view: WebView, url: String, isReload: Boolean) {
        if (tab.url != url) {
            tab.url = url
            browser.changed()
        }
        val list = view.copyBackForwardList()
        val at = list.currentIndex
        if (at >= 0) tab.history.commit(at, list.currentItem?.url, if (at > 0) list.getItemAtIndex(at - 1).url else null)
        tab.canGoBack = tab.history.steps() != null
        tab.canGoForward = view.canGoForward()
    }

    @SuppressLint("WebViewClientOnReceivedSslError")
    override fun onReceivedSslError(view: WebView, handler: SslErrorHandler, error: SslError) {
        val problem = PageProblem.certificate(error)
        // Seulement si l'utilisateur a accepté ce certificat précis pour ce site.
        if (problem.exception != null && browser.exceptions.allows(problem.exception, tab.incognito)) {
            handler.proceed()
            return
        }
        handler.cancel()
        // Image ou script d'un autre site : refusé sans remplacer la page.
        if (error.url == page) {
            tab.pendingProblem = problem
            browser.onProblem(tab, problem)
        }
    }

    /** Site protégé par mot de passe (« htaccess »). Sans réponse, il affiche sa page de refus. */
    override fun onReceivedHttpAuthRequest(view: WebView, handler: HttpAuthHandler, host: String, realm: String?) {
        // `host` peut porter le port. Une image ou un cadre d'un autre site ne
        // demande rien : la question passerait pour celle de la page.
        val address = Uri.parse(page)
        val server = host.substringBefore(':')
        if (!server.equals(address.host, ignoreCase = true)) {
            handler.cancel()
            return
        }
        val (asked, name) = page to realm.orEmpty()
        val refused = !handler.useHttpAuthUsernamePassword()
        val secure = address.scheme == "https"
        val manager = browser.passwords
        fun ask(saved: HttpLoginSecret?) {
            // Le temps de lire le coffre, l'onglet a pu partir ailleurs.
            if (tab.webView !== view || page != asked) return handler.cancel()
            // Seul sans clic : en https, et jamais en navigation privée.
            if (saved != null && !refused && secure && !tab.incognito) return handler.proceed(saved.username, saved.password)
            browser.askLogin(
                LoginPrompt(
                    tab = tab.id,
                    server = address.authority?.substringAfterLast('@') ?: host,
                    realm = name.trim().take(200),
                    refused = refused,
                    secure = secure,
                    saved = saved,
                    canRemember = manager != null && !tab.incognito,
                    onResult = { user, password, remember ->
                        if (!tab.incognito) manager?.rememberServer(asked, name, user, password, remember, known = saved != null)
                        handler.proceed(user, password)
                    },
                    onCancel = { handler.cancel() },
                ),
            )
        }
        if (manager == null) ask(null) else manager.serverLogin(asked, name, ::ask)
    }

    override fun onReceivedError(view: WebView, request: WebResourceRequest, error: android.webkit.WebResourceError) {
        val description = error.description?.toString().orEmpty()
        if (description == "net::ERR_ABORTED") return
        val url = request.url.toString()
        if (!request.isForMainFrame) {
            // Image optimisée que la page a refusée : redemandée une fois, en direct.
            if (browser.optimizer?.failed(url) == true) browser.retryImage(tab, url)
            return
        }
        // Déjà expliqué (certificat refusé, site en http).
        if (tab.pendingProblem?.url == url && tab.pendingProblem?.exception != null) return
        val problem = PageProblem.network(url, description)
        tab.pendingProblem = problem
        browser.onProblem(tab, problem)
    }

    override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
        browser.onCrashed(view)
        return true
    }
}

private class ChromeClient(private val tab: Tab, private val browser: Browser) : WebChromeClient() {
    override fun onProgressChanged(view: WebView, newProgress: Int) {
        tab.progress = newProgress
        tab.loading = newProgress < 100
    }

    override fun onReceivedTitle(view: WebView, title: String?) {
        tab.title = title.orEmpty()
        browser.onTitle(tab)
    }

    override fun onReceivedIcon(view: WebView, icon: Bitmap?) {
        tab.favicon = icon
        if (tab.themeColor == null && icon != null) tab.themeColor = Pages.faviconColor(icon)
        if (icon != null) browser.onFavicon(tab, icon)
    }

    /** Fenêtre surgissante (connexion Google, paiement…) : un onglet, comme Chrome. */
    override fun onCreateWindow(view: WebView, isDialog: Boolean, isUserGesture: Boolean, resultMsg: Message): Boolean {
        if (!isUserGesture) {
            browser.messages.tryEmit("Fenêtre surgissante bloquée.")
            return false
        }
        // Hors des onglets tant que sa première adresse n'est pas jugée (fenêtres publicitaires).
        val page = browser.openWindow(tab, view.context) ?: return false
        (resultMsg.obj as WebView.WebViewTransport).webView = page
        resultMsg.sendToTarget()
        return true
    }

    override fun onCloseWindow(window: WebView) {
        browser.tabOf(window)?.let { browser.close(it, remember = false) } ?: browser.closePendingWindow(window)
    }

    override fun onShowCustomView(view: View, callback: CustomViewCallback) {
        val host = browser.host ?: return callback.onCustomViewHidden()
        browser.fullscreen = true
        host.showFullscreen(view, callback)
    }

    override fun onHideCustomView() {
        browser.fullscreen = false
        browser.host?.hideFullscreen()
    }

    override fun onShowFileChooser(view: WebView, callback: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean =
        browser.host?.chooseFiles(params, callback) ?: false

    override fun onPermissionRequest(request: PermissionRequest) {
        val wanted = request.resources.toSet()
        val granted = mutableListOf<String>()
        val android = mutableListOf<String>()
        val labels = mutableListOf<String>()
        val kinds = mutableListOf<String>()
        if (PermissionRequest.RESOURCE_VIDEO_CAPTURE in wanted) {
            granted += PermissionRequest.RESOURCE_VIDEO_CAPTURE
            android += Manifest.permission.CAMERA
            labels += "la caméra"
            kinds += "camera"
        }
        if (PermissionRequest.RESOURCE_AUDIO_CAPTURE in wanted) {
            granted += PermissionRequest.RESOURCE_AUDIO_CAPTURE
            android += Manifest.permission.RECORD_AUDIO
            labels += "le micro"
            kinds += "microphone"
        }
        // Vidéos protégées (DRM) : accordé, comme dans Chrome.
        if (PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID in wanted) granted += PermissionRequest.RESOURCE_PROTECTED_MEDIA_ID
        if (labels.isEmpty()) {
            if (granted.isEmpty()) request.deny() else request.grant(granted.toTypedArray())
            return
        }
        val origin = Pages.originOf(request.origin.toString())
        browser.askPermission(tab, origin, request.origin.host ?: origin, kinds, labels.joinToString(" et "), android.toTypedArray()) { ok ->
            if (ok) request.grant(granted.toTypedArray()) else request.deny()
        }
    }

    override fun onGeolocationPermissionsShowPrompt(origin: String, callback: GeolocationPermissions.Callback) {
        val key = Pages.originOf(origin)
        browser.askPermission(
            tab, key, Uri.parse(origin).host ?: origin, listOf("geolocation"), "votre position",
            arrayOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION),
        ) { ok -> callback.invoke(origin, ok, false) }
    }
}

/**
 * Android 14+ : la WebView demande les clés d'accès au gestionnaire d'identifiants
 * au nom du site, ce qui exige `CREDENTIAL_MANAGER_SET_ORIGIN` (déclarée dans le
 * manifeste). Sans elle, Android refuse et la WebView plante l'application dès
 * qu'une page demande une clé (page de connexion Google) : les clés sont alors
 * laissées de côté, les sites proposent le mot de passe.
 */
internal fun canRequestPasskeysForSites(context: Context): Boolean =
    Build.VERSION.SDK_INT < Build.VERSION_CODES.UPSIDE_DOWN_CAKE ||
        context.checkSelfPermission("android.permission.CREDENTIAL_MANAGER_SET_ORIGIN") == PackageManager.PERMISSION_GRANTED

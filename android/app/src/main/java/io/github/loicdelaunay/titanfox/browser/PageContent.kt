package io.github.loicdelaunay.titanfox.browser

import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.JSON
import java.io.File
import java.util.Calendar
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.jsonPrimitive
import uniffi.titanfox_core_ffi.AdBlocker
import uniffi.titanfox_core_ffi.Addons
import uniffi.titanfox_core_ffi.blockedPageHtml
import uniffi.titanfox_core_ffi.FilterList
import uniffi.titanfox_core_ffi.cleanUrl
import uniffi.titanfox_core_ffi.darkActive
import uniffi.titanfox_core_ffi.filterCatalog
import uniffi.titanfox_core_ffi.pageLiveScript
import uniffi.titanfox_core_ffi.pageScript
import uniffi.titanfox_core_ffi.requestKind

/** Ce que les pages reçoivent de TitanFox : bloqueur et script injecté. */
interface ContentFilter {
    /**
     * Script de chaque document (mode sombre, anti-flashs blancs, confidentialité,
     * couleur de thème) ; `incognito` : celui de la navigation privée.
     */
    fun script(incognito: Boolean): String
    /** Même réglages, appliqués à une page déjà chargée. */
    fun liveScript(incognito: Boolean): String
    /** Appelé depuis les fils réseau de la WebView. */
    fun shouldBlock(url: String, page: String, accept: String, dest: String, incognito: Boolean): Boolean
    /** Adresse sans paramètres de pistage, si elle en avait (et si c'est demandé). */
    fun clean(url: String): String?
    /** Fenêtre demandée par la page `opener` vers `url` : à refuser avant de l'ouvrir ? */
    fun blocksPopup(url: String, opener: String, incognito: Boolean): Boolean
    /** Site bloqué en entier (« Bloquer ce site », sites dangereux) ? */
    fun blocksDocument(url: String, incognito: Boolean): Boolean
    /** Page de TitanFox affichée à la place d'un site bloqué. */
    fun blockedPage(url: String): String
    /** Addons de TitanFox (absents dans les tests d'interface). */
    val addons: Addons? get() = null
}

/**
 * Bloqueur de publicités et script des pages : le code de l'ordinateur
 * (`titanfox-pages`, dans le cœur Rust), avec les mêmes listes et réglages.
 */
class PageContent(cacheDir: File) : ContentFilter {
    /** Addons : les mêmes fichiers que sur ordinateur, installés dans le dossier privé de l'application. */
    override val addons: Addons? = runCatching { Addons(File(cacheDir, "profile").path) }.getOrNull()

    private val blocker: AdBlocker? = runCatching { AdBlocker(File(cacheDir, "filter-lists").path) }.getOrNull()

    /** Listes proposées (catalogue de l'ordinateur). */
    val catalog: List<FilterList> by lazy { runCatching { filterCatalog() }.getOrDefault(emptyList()) }

    fun defaultLists(): List<String> = catalog.filter { it.defaultEnabled }.map { it.url }

    /** Scripts de la navigation classique, puis de la privée (les mêmes sans réglages propres). */
    @Volatile private var scripts = Scripts("", "")
    @Volatile private var privateScripts = Scripts("", "")

    /** Bloqueur actif en navigation classique, et en navigation privée. */
    @Volatile private var blockNormal = true
    @Volatile private var blockPrivate = true

    @Volatile private var strip = true

    private data class Scripts(val document: String, val live: String)

    override fun script(incognito: Boolean): String = (if (incognito) privateScripts else scripts).document

    override fun liveScript(incognito: Boolean): String = (if (incognito) privateScripts else scripts).live

    /** Mode sombre global actif (manuel ou plage horaire), au dernier calcul. */
    var darkNow = false
        private set

    /** Applique les réglages ; vrai si le script des pages a changé. */
    fun apply(settings: AppSettings): Boolean {
        val private = settings.forTab(incognito = true)
        val addonsChanged = runCatching { addons?.configure(settings.addons.toString()) }.getOrNull() == true
        val filters = settings.userFilters + runCatching { addons?.filters() }.getOrNull().orEmpty()
        // Un addon peut couper ou forcer le mode sombre d'un site ; le choix de l'utilisateur passe avant.
        val addonSites = runCatching { addons?.darkModeSites() }.getOrNull().orEmpty()
            .mapValues { (_, dark) -> io.github.loicdelaunay.titanfox.SiteDarkRule(state = if (dark) "force_on" else "force_off") }
        blockNormal = settings.adblockEnabled
        blockPrivate = private.adblockEnabled
        // Un seul moteur de blocage : chargé si l'une des deux navigations s'en sert.
        blocker?.configure(
            blockNormal || blockPrivate,
            settings.filterLists ?: defaultLists(),
            settings.adblockExceptions,
            filters.joinToString("\n"),
        )
        strip = settings.privacy?.get("strip_tracking_params")?.jsonPrimitive?.booleanOrNull ?: true
        val minutes = nowMinutes().toUShort()
        // Sites sans blocage : les protections du script des pages y sont aussi coupées.
        // Publicités des vidéos YouTube : retirées par le script quand le bloqueur est actif.
        fun privacyFor(s: AppSettings) = kotlinx.serialization.json.JsonObject(
            (settings.privacy ?: kotlinx.serialization.json.JsonObject(emptyMap())) +
                ("exempt_hosts" to kotlinx.serialization.json.JsonArray(settings.adblockExceptions.map { kotlinx.serialization.json.JsonPrimitive(it) })) +
                ("block_video_ads" to kotlinx.serialization.json.JsonPrimitive(s.adblockEnabled)) +
                // Éléments masqués de « Mes filtres » (sélecteur d'éléments, règles `##`).
                (
                    "hidden_elements" to kotlinx.serialization.json.JsonArray(
                        (if (s.adblockEnabled) filters.filter { "##" in it && !it.startsWith("!") } else emptyList())
                            .map { kotlinx.serialization.json.JsonPrimitive(it) },
                    )
                ),
        ).toString()
        val privacy = privacyFor(settings)
        val dark = JSON.encodeToString(settings.darkMode.copy(sites = addonSites + settings.darkMode.sites))
        darkNow = runCatching { darkActive(dark, minutes) }.getOrDefault(false)
        val next = scriptsFor(privacy, dark, minutes, scripts)
        val privatePrivacy = privacyFor(private)
        val privateDark = JSON.encodeToString(private.darkMode.copy(sites = addonSites + private.darkMode.sites))
        val nextPrivate = if (privatePrivacy == privacy && privateDark == dark) next else scriptsFor(privatePrivacy, privateDark, minutes, privateScripts)
        if (next == scripts && nextPrivate == privateScripts) return addonsChanged
        scripts = next
        privateScripts = nextPrivate
        return true
    }

    /** Scripts pour ces réglages ; ceux d'avant s'ils n'ont pas changé (pas de recalcul du script en direct). */
    private fun scriptsFor(privacy: String, dark: String, minutes: UShort, previous: Scripts): Scripts {
        val document = runCatching { pageScript(privacy, dark, minutes) }.getOrDefault("")
        if (document == previous.document) return previous
        return Scripts(document, runCatching { pageLiveScript(privacy, dark, minutes) }.getOrDefault(""))
    }

    override fun shouldBlock(url: String, page: String, accept: String, dest: String, incognito: Boolean): Boolean {
        if (!(if (incognito) blockPrivate else blockNormal)) return false
        val blocker = blocker ?: return false
        return try {
            blocker.shouldBlock(url, page, requestKind(url, accept, dest))
        } catch (_: Exception) {
            false
        }
    }

    override fun clean(url: String): String? = if (strip) runCatching { cleanUrl(url) }.getOrNull() else null

    override fun blocksPopup(url: String, opener: String, incognito: Boolean): Boolean {
        if (!(if (incognito) blockPrivate else blockNormal)) return false
        return runCatching { blocker?.shouldBlockPopup(url, opener) }.getOrNull() == true
    }

    override fun blocksDocument(url: String, incognito: Boolean): Boolean {
        if (!(if (incognito) blockPrivate else blockNormal)) return false
        return runCatching { blocker?.shouldBlockDocument(url) }.getOrNull() == true
    }

    override fun blockedPage(url: String): String = runCatching { blockedPageHtml(url) }.getOrDefault("<h1>Site bloqué</h1>")

    /** Nombre de règles chargées (0 tant que les listes se chargent). */
    fun rules(): Int = blocker?.rules()?.toInt() ?: 0

    /** Télécharge à nouveau les listes. */
    fun refresh() {
        blocker?.refresh()
    }

    private fun nowMinutes(): Int = Calendar.getInstance().let { it.get(Calendar.HOUR_OF_DAY) * 60 + it.get(Calendar.MINUTE) }
}

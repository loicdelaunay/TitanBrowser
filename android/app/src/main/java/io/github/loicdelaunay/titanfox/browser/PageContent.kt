package io.github.loicdelaunay.titanfox.browser

import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.JSON
import java.io.File
import java.util.Calendar
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.jsonPrimitive
import uniffi.titanfox_core_ffi.AdBlocker
import uniffi.titanfox_core_ffi.FilterList
import uniffi.titanfox_core_ffi.cleanUrl
import uniffi.titanfox_core_ffi.darkActive
import uniffi.titanfox_core_ffi.filterCatalog
import uniffi.titanfox_core_ffi.pageLiveScript
import uniffi.titanfox_core_ffi.pageScript
import uniffi.titanfox_core_ffi.requestKind

/** Ce que les pages reçoivent de TitanFox : bloqueur et script injecté. */
interface ContentFilter {
    /** Script de chaque document (mode sombre, anti-flashs blancs, confidentialité, couleur de thème). */
    val script: String
    /** Même réglages, appliqués à une page déjà chargée. */
    val liveScript: String
    /** Appelé depuis les fils réseau de la WebView. */
    fun shouldBlock(url: String, page: String, accept: String, dest: String): Boolean
    /** Adresse sans paramètres de pistage, si elle en avait (et si c'est demandé). */
    fun clean(url: String): String?
}

/**
 * Bloqueur de publicités et script des pages : le code de l'ordinateur
 * (`titanfox-pages`, dans le cœur Rust), avec les mêmes listes et réglages.
 */
class PageContent(cacheDir: File) : ContentFilter {
    private val blocker: AdBlocker? = runCatching { AdBlocker(File(cacheDir, "filter-lists").path) }.getOrNull()

    /** Listes proposées (catalogue de l'ordinateur). */
    val catalog: List<FilterList> by lazy { runCatching { filterCatalog() }.getOrDefault(emptyList()) }

    fun defaultLists(): List<String> = catalog.filter { it.defaultEnabled }.map { it.url }

    @Volatile override var script: String = ""
        private set

    @Volatile override var liveScript: String = ""
        private set

    @Volatile private var strip = true

    /** Mode sombre global actif (manuel ou plage horaire), au dernier calcul. */
    var darkNow = false
        private set

    /** Applique les réglages ; vrai si le script des pages a changé. */
    fun apply(settings: AppSettings): Boolean {
        blocker?.configure(settings.adblockEnabled, settings.filterLists ?: defaultLists(), settings.adblockExceptions)
        strip = settings.privacy?.get("strip_tracking_params")?.jsonPrimitive?.booleanOrNull ?: true
        val minutes = nowMinutes().toUShort()
        // Sites sans blocage : les protections du script des pages y sont aussi coupées.
        val privacy = kotlinx.serialization.json.JsonObject(
            (settings.privacy ?: kotlinx.serialization.json.JsonObject(emptyMap())) +
                ("exempt_hosts" to kotlinx.serialization.json.JsonArray(settings.adblockExceptions.map { kotlinx.serialization.json.JsonPrimitive(it) })),
        ).toString()
        val dark = JSON.encodeToString(settings.darkMode)
        val next = runCatching { pageScript(privacy, dark, minutes) }.getOrDefault("")
        darkNow = runCatching { darkActive(dark, minutes) }.getOrDefault(false)
        if (next == script) return false
        script = next
        liveScript = runCatching { pageLiveScript(privacy, dark, minutes) }.getOrDefault("")
        return true
    }

    override fun shouldBlock(url: String, page: String, accept: String, dest: String): Boolean {
        val blocker = blocker ?: return false
        return try {
            blocker.shouldBlock(url, page, requestKind(url, accept, dest))
        } catch (_: Exception) {
            false
        }
    }

    override fun clean(url: String): String? = if (strip) runCatching { cleanUrl(url) }.getOrNull() else null

    /** Nombre de règles chargées (0 tant que les listes se chargent). */
    fun rules(): Int = blocker?.rules()?.toInt() ?: 0

    /** Télécharge à nouveau les listes. */
    fun refresh() {
        blocker?.refresh()
    }

    private fun nowMinutes(): Int = Calendar.getInstance().let { it.get(Calendar.HOUR_OF_DAY) * 60 + it.get(Calendar.MINUTE) }
}

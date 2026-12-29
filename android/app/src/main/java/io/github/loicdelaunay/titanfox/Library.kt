package io.github.loicdelaunay.titanfox

import io.github.loicdelaunay.titanfox.browser.BrowserStorage
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.titanfox_core_ffi.Bookmark
import uniffi.titanfox_core_ffi.Core
import uniffi.titanfox_core_ffi.HistoryEntry
import uniffi.titanfox_core_ffi.SitePermissionRecord

/** Historique et favoris (base locale du cœur Rust, partagée avec la synchronisation). */
interface Library : BrowserStorage {
    suspend fun history(query: String, limit: Int): List<HistoryEntry>
    suspend fun topSites(limit: Int): List<HistoryEntry>
    suspend fun bookmarks(query: String, limit: Int): List<Bookmark>
    suspend fun isBookmarked(url: String): Boolean
    /** Ajoute ou retire des favoris ; renvoie le nouvel état. */
    suspend fun toggleBookmark(url: String, title: String): Boolean
    suspend fun removeBookmark(url: String)
    suspend fun deleteHistory(id: Long)
    suspend fun clearHistory()

    /** Icône enregistrée d'un site (PNG), clé : l'hôte exact de ses pages. */
    suspend fun favicon(host: String): ByteArray? = null

    suspend fun removePermission(origin: String, kind: String) {}
    suspend fun permissions(): List<SitePermissionRecord> = emptyList()
}

class CoreLibrary(private val core: () -> Core?, private val scope: CoroutineScope, private val onChange: () -> Unit) : Library {
    private suspend fun <T> io(default: T, call: (Core) -> T): T =
        withContext(Dispatchers.IO) { core()?.let { runCatching { call(it) }.getOrNull() } ?: default }

    private fun now() = System.currentTimeMillis() / 1000

    override fun recordVisit(url: String, title: String) {
        scope.launch {
            io(Unit) { it.recordVisit(url, title, now()) }
            onChange()
        }
    }

    override fun setTitle(url: String, title: String) {
        if (title.isBlank()) return
        scope.launch { io(Unit) { it.setHistoryTitle(url, title) } }
    }

    override suspend fun history(query: String, limit: Int) = io(emptyList()) { it.history(query, limit.toUInt()) }
    override suspend fun topSites(limit: Int) = io(emptyList()) { it.topSites(limit.toUInt()) }
    override suspend fun bookmarks(query: String, limit: Int) = io(emptyList()) { it.bookmarks(query, limit.toUInt()) }
    override suspend fun isBookmarked(url: String) = io(false) { it.isBookmarked(url) }

    override suspend fun toggleBookmark(url: String, title: String): Boolean {
        val now = io(false) { core ->
            if (core.isBookmarked(url)) {
                core.removeBookmark(url)
                false
            } else {
                core.addBookmark(url, title.ifBlank { url }, "", now())
                true
            }
        }
        onChange()
        return now
    }

    override suspend fun removeBookmark(url: String) {
        io(Unit) { it.removeBookmark(url) }
        onChange()
    }

    override suspend fun deleteHistory(id: Long) {
        io(Unit) { it.deleteHistoryEntry(id) }
        onChange()
    }

    override suspend fun clearHistory() {
        io(Unit) { it.clearHistory() }
        onChange()
    }

    override fun saveFavicon(host: String, png: ByteArray) {
        scope.launch { io(Unit) { it.setFavicon(host, png) } }
    }

    override suspend fun favicon(host: String): ByteArray? = io(null) { it.favicon(host) }

    override suspend fun permission(origin: String, kind: String): Boolean? = io(null) { it.permission(origin, kind) }

    override suspend fun setPermission(origin: String, kind: String, allow: Boolean) {
        io(Unit) { it.setPermission(origin, kind, allow) }
        onChange()
    }

    override suspend fun removePermission(origin: String, kind: String) {
        io(Unit) { it.removePermission(origin, kind) }
        onChange()
    }

    override suspend fun permissions(): List<SitePermissionRecord> = io(emptyList()) { it.permissions() }
}

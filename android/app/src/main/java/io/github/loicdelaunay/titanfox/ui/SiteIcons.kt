package io.github.loicdelaunay.titanfox.ui

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel

/** Modèle de l'application, pour les composants qui n'en reçoivent pas (icônes des listes). */
val LocalAppModel = androidx.compose.runtime.staticCompositionLocalOf<AppModel?> { null }

/** Icônes des sites lues dans la base, gardées en mémoire (null : pas d'icône connue). */
private object IconCache {
    private val icons = object : LinkedHashMap<String, Bitmap?>(64, 0.75f, true) {
        override fun removeEldestEntry(eldest: MutableMap.MutableEntry<String, Bitmap?>?) = size > 200
    }

    @Synchronized fun contains(host: String) = icons.containsKey(host)
    @Synchronized fun get(host: String): Bitmap? = icons[host]
    @Synchronized fun put(host: String, icon: Bitmap?) {
        icons[host] = icon
    }
}

/**
 * Icône d'un site d'après son adresse : celle d'un onglet ouvert, sinon celle
 * enregistrée par le cœur (pages déjà visitées, ici ou sur ordinateur), sinon
 * l'initiale du site.
 */
@Composable
fun StoredSiteIcon(model: AppModel, url: String, size: Dp = 20.dp, modifier: Modifier = Modifier) {
    val host = remember(url) { runCatching { android.net.Uri.parse(url).host }.getOrNull().orEmpty() }
    val open = model.browser.tabs.firstOrNull { it.favicon != null && !it.incognito && hostOf(it.url) == hostOf(url) }?.favicon
    var stored by remember(host) { mutableStateOf(IconCache.get(host)) }
    LaunchedEffect(host) {
        if (host.isEmpty() || IconCache.contains(host)) return@LaunchedEffect
        // Avec ou sans « www. » : l'icône est enregistrée sous l'hôte exact de la page.
        val alternate = if (host.startsWith("www.")) host.removePrefix("www.") else "www.$host"
        val bytes = model.library.favicon(host) ?: model.library.favicon(alternate)
        val icon = bytes?.let { BitmapFactory.decodeByteArray(it, 0, it.size) }
        IconCache.put(host, icon)
        stored = icon
    }
    SiteIcon(open ?: stored, hostOf(url), modifier, size)
}

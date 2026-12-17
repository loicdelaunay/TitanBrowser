package io.github.loicdelaunay.titanfox.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.net.Uri
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.JSON
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.SEARCH_ENGINES
import io.github.loicdelaunay.titanfox.browser.Address
import io.github.loicdelaunay.titanfox.browser.Tab
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive

/** Une suggestion de la barre d'adresse. */
private data class Suggestion(val icon: Int, val title: String, val subtitle: String?, val target: String)

/**
 * Suggestions pendant la saisie (comme Chrome) : recherche, historique,
 * favoris et suggestions du moteur. Barre en bas : liste inversée, la
 * meilleure suggestion au plus près du pouce.
 */
@Composable
fun Suggestions(model: AppModel, ui: UiState, tab: Tab?, reverse: Boolean, modifier: Modifier = Modifier) {
    val all by model.settings.settings.collectAsState()
    // Onglet privé : moteur et suggestions de la navigation privée (sans suggestions par défaut).
    val settings = all.forTab(tab?.incognito == true)
    // Adresse affichée non modifiée : comme un champ vide (page actuelle, sites fréquents).
    val typed = ui.editText.text.trim()
    val query = if (tab != null && typed == tab.displayUrl) "" else typed
    var local by remember { mutableStateOf(emptyList<Suggestion>()) }
    var remote by remember { mutableStateOf(emptyList<String>()) }
    val keyboard = LocalSoftwareKeyboardController.current
    val context = LocalContext.current

    LaunchedEffect(query) {
        if (query.isEmpty()) {
            local = model.library.topSites(6).map { Suggestion(R.drawable.ic_history, it.title.ifBlank { hostOf(it.url) }, Address.pretty(it.url), it.url) }
            remote = emptyList()
            return@LaunchedEffect
        }
        val history = model.library.history(query, 5).map { Suggestion(R.drawable.ic_history, it.title.ifBlank { hostOf(it.url) }, Address.pretty(it.url), it.url) }
        val marks = model.library.bookmarks(query, 3).map { Suggestion(R.drawable.ic_star, it.title, Address.pretty(it.url), it.url) }
        local = (marks + history).distinctBy { it.target }.take(6)
        if (settings.searchSuggestions && query.length >= 2) {
            delay(180)
            remote = fetchSuggestions(settings.searchEngine, query)
        } else {
            remote = emptyList()
        }
    }

    fun go(target: String) {
        model.browser.navigate(target, tab)
        ui.editing = false
        keyboard?.hide()
    }

    val engine = SEARCH_ENGINES.firstOrNull { it.id == settings.searchEngine } ?: SEARCH_ENGINES[0]
    val items = buildList {
        if (query.isNotEmpty()) {
            val resolved = Address.resolve(query, settings.searchPrefix())
            if (!resolved.startsWith(settings.searchPrefix())) add(Suggestion(R.drawable.ic_public, Address.pretty(resolved), "Ouvrir l'adresse", resolved))
            add(Suggestion(R.drawable.ic_search, query, "Rechercher avec ${engine.name}", settings.searchPrefix() + Uri.encode(query)))
        }
        addAll(remote.filter { !it.equals(query, ignoreCase = true) }.take(4).map { Suggestion(R.drawable.ic_search, it, null, settings.searchPrefix() + Uri.encode(it)) })
        addAll(local)
    }

    Surface(modifier.fillMaxSize(), color = MaterialTheme.colorScheme.surface) {
        LazyColumn(Modifier.fillMaxSize(), reverseLayout = reverse, contentPadding = PaddingValues(vertical = 8.dp)) {
            if (query.isEmpty() && tab != null && !tab.isNewTab) {
                item(key = "current") { CurrentPage(tab, context, onEdit = { ui.editText = ui.editText.copy(selection = androidx.compose.ui.text.TextRange(tab.url.length)) }) }
            }
            items(items, key = { it.icon.toString() + it.target + it.title }) { s ->
                Row(
                    Modifier.fillMaxWidth().clickable { go(s.target) }.padding(horizontal = 16.dp, vertical = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    TfIcon(s.icon, null, tint = MaterialTheme.colorScheme.onSurfaceVariant, size = 20.dp)
                    Spacer(Modifier.width(16.dp))
                    Column(Modifier.weight(1f)) {
                        Text(s.title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
                        s.subtitle?.let { Text(it, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
                    }
                    // Compléter la saisie avec la suggestion (flèche de Chrome).
                    IconButton(onClick = {
                        val text = if (s.subtitle == null || s.icon == R.drawable.ic_search) s.title else s.target
                        ui.editText = androidx.compose.ui.text.input.TextFieldValue(text, androidx.compose.ui.text.TextRange(text.length))
                    }) {
                        TfIcon(R.drawable.ic_arrow_back, "Compléter", Modifier.rotate(if (reverse) -45f else 45f), tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                }
            }
        }
    }
}

@Composable
private fun CurrentPage(tab: Tab, context: Context, onEdit: () -> Unit) {
    Row(Modifier.fillMaxWidth().background(MaterialTheme.colorScheme.surfaceContainerLow).padding(horizontal = 16.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
        SiteIcon(tab.favicon, tab.host, size = 24.dp)
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Text(tab.displayTitle, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            Text(tab.url, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        TfIconButton(R.drawable.ic_content_copy, "Copier l'adresse", {
            context.getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("Adresse", tab.url))
        })
        TfIconButton(R.drawable.ic_edit, "Modifier l'adresse", onEdit)
    }
}

/** Suggestions du moteur de recherche (format OpenSearch, ou celui de Qwant). */
private suspend fun fetchSuggestions(engineId: String, query: String): List<String> = withContext(Dispatchers.IO) {
    val engine = SEARCH_ENGINES.firstOrNull { it.id == engineId } ?: return@withContext emptyList()
    runCatching {
        val connection = (URL(engine.suggest + Uri.encode(query)).openConnection() as HttpURLConnection).apply {
            connectTimeout = 3_000
            readTimeout = 3_000
            setRequestProperty("User-Agent", "TitanFox-Android")
        }
        val text = connection.inputStream.use { it.readBytes().decodeToString() }
        when (val json = JSON.parseToJsonElement(text)) {
            is JsonArray -> json.getOrNull(1)?.jsonArray?.mapNotNull { it.jsonPrimitive.contentOrNull }
                ?: json.mapNotNull { runCatching { it.jsonObject["phrase"]?.jsonPrimitive?.contentOrNull }.getOrNull() }
            is JsonObject -> json["data"]?.jsonObject?.get("items")?.jsonArray?.mapNotNull { it.jsonObject["value"]?.jsonPrimitive?.contentOrNull }
            else -> null
        }.orEmpty()
    }.getOrDefault(emptyList())
}

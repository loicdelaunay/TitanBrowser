package io.github.loicdelaunay.titanfox.ui

import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.Address
import java.text.DateFormat
import java.util.Calendar
import java.util.Date
import kotlinx.coroutines.launch
import uniffi.titanfox_core_ffi.Bookmark
import uniffi.titanfox_core_ffi.HistoryEntry

/** Barre du haut des écrans : retour, titre, recherche facultative, actions. */
@Composable
fun ScreenBar(title: String, onBack: () -> Unit, query: String? = null, onQuery: ((String) -> Unit)? = null, actions: @Composable RowScope.() -> Unit = {}) {
    var searching by remember { mutableStateOf(false) }
    TopAppBar(
        title = {
            if (searching && onQuery != null) {
                TextField(
                    value = query.orEmpty(), onValueChange = onQuery, singleLine = true, placeholder = { Text("Rechercher") },
                    colors = TextFieldDefaults.colors(focusedContainerColor = MaterialTheme.colorScheme.surface, unfocusedContainerColor = MaterialTheme.colorScheme.surface),
                    modifier = Modifier.fillMaxWidth(),
                )
            } else {
                Text(title)
            }
        },
        navigationIcon = { TfIconButton(R.drawable.ic_arrow_back, "Retour", { if (searching) { searching = false; onQuery?.invoke("") } else onBack() }) },
        actions = {
            if (onQuery != null && !searching) TfIconButton(R.drawable.ic_search, "Rechercher", { searching = true })
            actions()
        },
    )
}

/** Jour lisible d'une date (« Aujourd'hui », « Hier », sinon la date). */
private fun dayLabel(seconds: Long): String {
    val day = Calendar.getInstance().apply { timeInMillis = seconds * 1000 }
    val today = Calendar.getInstance()
    fun same(a: Calendar, b: Calendar) = a.get(Calendar.YEAR) == b.get(Calendar.YEAR) && a.get(Calendar.DAY_OF_YEAR) == b.get(Calendar.DAY_OF_YEAR)
    if (same(day, today)) return "Aujourd'hui"
    today.add(Calendar.DAY_OF_YEAR, -1)
    if (same(day, today)) return "Hier"
    return DateFormat.getDateInstance(DateFormat.FULL).format(Date(seconds * 1000)).replaceFirstChar { it.uppercase() }
}

@Composable
fun HistoryScreen(model: AppModel, onClose: () -> Unit) {
    var query by remember { mutableStateOf("") }
    var entries by remember { mutableStateOf(emptyList<HistoryEntry>()) }
    var confirm by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val sync by model.sync.state.collectAsState()
    var revision by remember { mutableIntStateOf(0) }
    LaunchedEffect(query, revision, sync.dataRevision) { entries = model.library.history(query, 300) }

    Column(Modifier.fillMaxSize()) {
        ScreenBar("Historique", onClose, query, { query = it }) {
            TfIconButton(R.drawable.ic_delete, "Effacer l'historique", { confirm = true })
        }
        if (entries.isEmpty()) {
            Empty(if (query.isEmpty()) "L'historique est vide." else "Aucun résultat.")
        } else {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
                entries.groupBy { dayLabel(it.lastVisit) }.forEach { (day, items) ->
                    item(key = "day-$day") { SectionTitle(day, Modifier.padding(start = 16.dp, top = 16.dp, bottom = 4.dp)) }
                    items(items, key = { it.id }) { entry ->
                        LinkRow(entry.title.ifBlank { hostOf(entry.url) }, entry.url, onClick = {
                            model.browser.openUrl(entry.url)
                            onClose()
                        }) {
                            TfIconButton(R.drawable.ic_close, "Supprimer", {
                                scope.launch {
                                    model.library.deleteHistory(entry.id)
                                    revision++
                                }
                            }, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            }
        }
    }
    if (confirm) {
        AlertDialog(
            onDismissRequest = { confirm = false },
            title = { Text("Effacer tout l'historique ?") },
            text = { Text("L'historique est aussi effacé sur vos autres appareils si sa synchronisation est activée.") },
            confirmButton = {
                TextButton(onClick = {
                    confirm = false
                    scope.launch {
                        model.library.clearHistory()
                        revision++
                    }
                }) { Text("Effacer") }
            },
            dismissButton = { TextButton(onClick = { confirm = false }) { Text("Annuler") } },
        )
    }
}

@Composable
fun BookmarksScreen(model: AppModel, onClose: () -> Unit) {
    var query by remember { mutableStateOf("") }
    var marks by remember { mutableStateOf(emptyList<Bookmark>()) }
    val scope = rememberCoroutineScope()
    val sync by model.sync.state.collectAsState()
    var revision by remember { mutableIntStateOf(0) }
    LaunchedEffect(query, revision, sync.dataRevision) { marks = model.library.bookmarks(query, 1000) }

    Column(Modifier.fillMaxSize()) {
        ScreenBar("Favoris", onClose, query, { query = it })
        if (marks.isEmpty()) {
            Empty(if (query.isEmpty()) "Aucun favori.\nAjoutez-en avec l'étoile du menu." else "Aucun résultat.")
        } else {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
                marks.groupBy { it.folder }.toSortedMap().forEach { (folder, items) ->
                    item(key = "folder-$folder") {
                        SectionTitle(folder.ifEmpty { "Favoris" }.replace("/", " › "), Modifier.padding(start = 16.dp, top = 16.dp, bottom = 4.dp))
                    }
                    items(items, key = { it.id }) { mark ->
                        LinkRow(mark.title, mark.url, onClick = {
                            model.browser.openUrl(mark.url)
                            onClose()
                        }) {
                            TfIconButton(R.drawable.ic_delete, "Supprimer", {
                                scope.launch {
                                    model.library.removeBookmark(mark.url)
                                    revision++
                                }
                            }, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                        }
                    }
                }
            }
        }
    }
}

@Composable
fun LinkRow(title: String, url: String, onClick: () -> Unit, trailing: @Composable () -> Unit = {}) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(start = 16.dp, end = 4.dp, top = 6.dp, bottom = 6.dp), verticalAlignment = Alignment.CenterVertically) {
        val model = LocalAppModel.current
        if (model != null) StoredSiteIcon(model, url, size = 32.dp) else SiteIcon(null, hostOf(url), size = 32.dp)
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            Text(Address.pretty(url), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        trailing()
    }
}

@Composable
fun Empty(text: String) {
    Box(Modifier.fillMaxSize().padding(32.dp), contentAlignment = Alignment.Center) {
        Text(text, color = MaterialTheme.colorScheme.onSurfaceVariant, style = MaterialTheme.typography.bodyLarge, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
    }
}

/**
 * Onglets synchronisés : ceux des autres appareils (ouvrir, fermer à
 * distance), les sessions nommées et les instantanés automatiques.
 */
@Composable
fun SyncedTabsScreen(model: AppModel, ui: UiState, onClose: () -> Unit) {
    val sync by model.sync.state.collectAsState()
    val cs = MaterialTheme.colorScheme
    LaunchedEffect(Unit) { model.sync.refreshRemote() }
    Column(Modifier.fillMaxSize()) {
        ScreenBar("Onglets synchronisés", onClose) {
            if (sync.signedIn) TfIconButton(R.drawable.ic_refresh, "Synchroniser", { model.sync.syncNow() })
        }
        if (!sync.signedIn) {
            Column(Modifier.fillMaxSize().padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
                TfIcon(R.drawable.ic_cloud, null, size = 48.dp, tint = cs.primary)
                Spacer(Modifier.height(16.dp))
                Text("Retrouvez les onglets de vos autres appareils", style = MaterialTheme.typography.titleMedium, textAlign = androidx.compose.ui.text.style.TextAlign.Center)
                Spacer(Modifier.height(8.dp))
                Text(
                    "Connectez TitanFox à votre serveur de synchronisation : onglets, historique et favoris vous suivent, chiffrés de bout en bout.",
                    style = MaterialTheme.typography.bodyMedium, color = cs.onSurfaceVariant, textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                )
                Spacer(Modifier.height(24.dp))
                Button(onClick = { ui.open(Screen.SETTINGS, "sync") }) { Text("Se connecter") }
            }
            return@Column
        }
        val remote = sync.remote
        LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (remote.devices.isEmpty() && remote.sessions.isEmpty() && remote.snapshots.isEmpty()) {
                item { Empty("Aucun onglet d'un autre appareil pour l'instant.") }
            }
            items(remote.devices, key = { "d-" + it.id }) { r ->
                SavedCard(
                    icon = if (r.set.platform == "android") R.drawable.ic_smartphone else R.drawable.ic_desktop_windows,
                    title = r.set.device.ifBlank { "Appareil" },
                    subtitle = "${r.set.tabs.size} onglets · ${ago(r.set.updated.takeIf { it > 0 } ?: r.modified)}",
                    tabs = r.set.tabs.map { it.title to it.url },
                    onOpen = { url ->
                        model.browser.openUrl(url)
                        onClose()
                    },
                    onCloseRemote = { url -> model.sync.sendToDevice(r.id, url, close = true) },
                )
            }
            if (remote.sessions.isNotEmpty()) item { SectionTitle("Sessions enregistrées", Modifier.padding(start = 4.dp, top = 8.dp)) }
            items(remote.sessions, key = { "s-" + it.id }) { r ->
                SavedCard(
                    icon = R.drawable.ic_layers,
                    title = r.set.name.ifBlank { "Session" },
                    subtitle = "${r.set.tabs.size} onglets · ${r.set.device} · ${ago(r.set.updated)}",
                    tabs = r.set.tabs.map { it.title to it.url },
                    onOpen = { url ->
                        model.browser.openUrl(url)
                        onClose()
                    },
                    onOpenAll = {
                        r.set.tabs.forEach { model.browser.newTab(it.url, select = false, title = it.title) }
                        onClose()
                    },
                    onDelete = { model.sync.deleteSaved(r.collection, r.id) },
                )
            }
            if (remote.snapshots.isNotEmpty()) item { SectionTitle("Instantanés automatiques", Modifier.padding(start = 4.dp, top = 8.dp)) }
            items(remote.snapshots, key = { "i-" + it.id }) { r ->
                SavedCard(
                    icon = R.drawable.ic_history,
                    title = DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(r.set.updated.takeIf { it > 0 } ?: r.modified)),
                    subtitle = "${r.set.tabs.size} onglets · ${r.set.device}",
                    tabs = r.set.tabs.map { it.title to it.url },
                    onOpen = { url ->
                        model.browser.openUrl(url)
                        onClose()
                    },
                    onOpenAll = {
                        r.set.tabs.forEach { model.browser.newTab(it.url, select = false, title = it.title) }
                        onClose()
                    },
                    onDelete = { model.sync.deleteSaved(r.collection, r.id) },
                    collapsed = true,
                )
            }
        }
    }
}

@Composable
private fun SavedCard(
    icon: Int,
    title: String,
    subtitle: String,
    tabs: List<Pair<String, String>>,
    onOpen: (String) -> Unit,
    onCloseRemote: ((String) -> Unit)? = null,
    onOpenAll: (() -> Unit)? = null,
    onDelete: (() -> Unit)? = null,
    collapsed: Boolean = false,
) {
    var open by remember { mutableStateOf(!collapsed) }
    Surface(shape = RoundedCornerShape(20.dp), color = MaterialTheme.colorScheme.surfaceContainerLow) {
        Column(Modifier.padding(vertical = 8.dp)) {
            Row(Modifier.fillMaxWidth().clickable { open = !open }.padding(start = 16.dp, end = 4.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                TfIcon(icon, null, tint = MaterialTheme.colorScheme.primary)
                Spacer(Modifier.width(16.dp))
                Column(Modifier.weight(1f)) {
                    Text(title, style = MaterialTheme.typography.titleMedium, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 2)
                }
                onOpenAll?.let { TfIconButton(R.drawable.ic_open_in_new, "Tout ouvrir", it) }
                onDelete?.let { TfIconButton(R.drawable.ic_delete, "Supprimer", it) }
                TfIcon(if (open) R.drawable.ic_expand_less else R.drawable.ic_expand_more, null, Modifier.padding(end = 12.dp))
            }
            if (open) {
                tabs.forEach { (tabTitle, url) ->
                    LinkRow(tabTitle.ifBlank { hostOf(url) }, url, onClick = { onOpen(url) }) {
                        onCloseRemote?.let { close -> TfIconButton(R.drawable.ic_close, "Fermer sur cet appareil", { close(url) }, tint = MaterialTheme.colorScheme.onSurfaceVariant) }
                    }
                }
            }
        }
    }
}

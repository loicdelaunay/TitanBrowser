package io.github.loicdelaunay.titanfox.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import uniffi.titanfox_core_ffi.DownloadRecord
import uniffi.titanfox_core_ffi.DownloadStatus

/**
 * Téléchargements de TitanFox : HTTP en plusieurs segments (reprise après
 * pause ou coupure) et torrents, comme sur ordinateur.
 */
@Composable
fun DownloadsScreen(model: AppModel, ui: UiState, onClose: () -> Unit) {
    val center = model.downloads
    val list by (center?.downloads ?: remember { kotlinx.coroutines.flow.MutableStateFlow(emptyList<DownloadRecord>()) }).collectAsState()
    var magnet by remember { mutableStateOf(false) }
    Column(Modifier.fillMaxSize()) {
        ScreenBar("Téléchargements", onClose) {
            TfIconButton(R.drawable.ic_link, "Ajouter un torrent (lien magnet)", { magnet = true })
            if (list.any { it.status is DownloadStatus.Completed }) {
                TfIconButton(R.drawable.ic_delete, "Retirer les téléchargements terminés", { center?.clearFinished() })
            }
            TfIconButton(R.drawable.ic_settings, "Réglages des téléchargements", { ui.open(Screen.SETTINGS, "downloads") })
        }
        if (list.isEmpty()) {
            Empty("Aucun téléchargement.\nLes fichiers sont téléchargés en plusieurs segments à la fois ; les liens magnet et les fichiers .torrent aussi.")
        } else {
            LazyColumn(Modifier.fillMaxSize(), contentPadding = PaddingValues(bottom = 24.dp)) {
                items(list, key = { it.id.toLong() }) { record -> DownloadRow(model, record) }
            }
        }
        center?.folder?.let { folder ->
            Text(
                "Dossier : ${folder.path.substringAfter("/emulated/0/")}",
                Modifier.padding(16.dp), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
    if (magnet) MagnetDialog(onDismiss = { magnet = false }) { link -> center?.torrent(link) }
}

@Composable
private fun DownloadRow(model: AppModel, record: DownloadRecord) {
    val center = model.downloads ?: return
    val context = LocalContext.current
    val cs = MaterialTheme.colorScheme
    var menu by remember { mutableStateOf(false) }
    val total = record.total?.toLong()
    val received = record.received.toLong()
    val fraction = if (total != null && total > 0) (received.toFloat() / total).coerceIn(0f, 1f) else null
    val open = center.openIntent(record)
    Row(
        Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 10.dp, bottom = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TfIcon(if (record.torrent) R.drawable.ic_lan else R.drawable.ic_download, null, tint = cs.onSurfaceVariant)
        Spacer(Modifier.width(16.dp))
        Column(Modifier.weight(1f)) {
            Text(record.name.ifBlank { record.url }, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            Spacer(Modifier.height(4.dp))
            when (record.status) {
                is DownloadStatus.Running, is DownloadStatus.Queued, is DownloadStatus.Paused -> {
                    if (fraction != null) {
                        LinearProgressIndicator(progress = { fraction }, Modifier.fillMaxWidth())
                    } else if (record.status is DownloadStatus.Running) {
                        LinearProgressIndicator(Modifier.fillMaxWidth())
                    }
                    Spacer(Modifier.height(4.dp))
                }
                else -> {}
            }
            Text(describe(record), maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant)
        }
        when (record.status) {
            is DownloadStatus.Running, is DownloadStatus.Queued ->
                TfIconButton(R.drawable.ic_pause, "Pause", { center.pause(record.id) })
            is DownloadStatus.Paused -> TfIconButton(R.drawable.ic_play_arrow, "Reprendre", { center.resume(record.id) })
            is DownloadStatus.Failed -> TfIconButton(R.drawable.ic_refresh, "Réessayer", { center.retry(record.id) })
            else -> if (open != null) TfIconButton(R.drawable.ic_open_in_new, "Ouvrir", { runCatching { context.startActivity(open) } })
        }
        Box {
            TfIconButton(R.drawable.ic_more_vert, "Plus d'actions", { menu = true })
            TfDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                if (open != null) {
                    DropdownMenuItem(text = { Text("Ouvrir") }, leadingIcon = { TfIcon(R.drawable.ic_open_in_new, null) }, onClick = {
                        menu = false
                        runCatching { context.startActivity(open) }
                    })
                }
                if (open != null) {
                    DropdownMenuItem(text = { Text("Ouvrir avec…") }, leadingIcon = { TfIcon(R.drawable.ic_apps, null) }, onClick = {
                        menu = false
                        openWithApp(context, open, excludeSelf = false)
                    })
                }
                DropdownMenuItem(text = { Text("Copier l'adresse") }, leadingIcon = { TfIcon(R.drawable.ic_content_copy, null) }, onClick = {
                    menu = false
                    context.getSystemService(android.content.ClipboardManager::class.java)
                        .setPrimaryClip(android.content.ClipData.newPlainText("Téléchargement", record.url))
                })
                val finished = record.status is DownloadStatus.Completed || record.status is DownloadStatus.Seeding
                DropdownMenuItem(
                    text = { Text(if (finished) "Retirer de la liste" else "Annuler") },
                    leadingIcon = { TfIcon(R.drawable.ic_close, null) },
                    onClick = {
                        menu = false
                        center.cancel(record.id, deleteFiles = !finished)
                    },
                )
                if (finished) {
                    DropdownMenuItem(text = { Text("Supprimer le fichier") }, leadingIcon = { TfIcon(R.drawable.ic_delete, null) }, onClick = {
                        menu = false
                        center.cancel(record.id, deleteFiles = true)
                    })
                }
            }
        }
    }
}

/** « 12,3 Mo sur 40 Mo · 2,1 Mo/s · 8 segments », « Partage · 5 pairs »… */
private fun describe(record: DownloadRecord): String {
    val received = record.received.toLong()
    val total = record.total?.toLong()
    val size = if (total != null && total > 0) "${bytes(received)} sur ${bytes(total)}" else bytes(received)
    val speed = record.speed.toLong().takeIf { it > 0 }?.let { "${bytes(it)}/s" }
    val detail = if (record.torrent) record.peers?.let { "${it} pair${if (it.toInt() > 1) "s" else ""}" } else record.segments.toInt().takeIf { it > 1 }?.let { "$it segments" }
    return when (val status = record.status) {
        is DownloadStatus.Running -> listOfNotNull(size, speed, detail).joinToString(" · ")
        is DownloadStatus.Queued -> "En attente · $size"
        is DownloadStatus.Paused -> "En pause · $size"
        is DownloadStatus.Completed -> if (total != null) "Terminé · ${bytes(total)}" else "Terminé"
        is DownloadStatus.Seeding -> listOfNotNull("Terminé, partagé", record.uploaded?.let { "${bytes(it.toLong())} envoyés" }, detail).joinToString(" · ")
        is DownloadStatus.Failed -> "Échec : ${status.reason}"
    }
}

/** Ajout d'un torrent par son lien magnet. */
@Composable
private fun MagnetDialog(onDismiss: () -> Unit, onAdd: (String) -> Unit) {
    var link by remember { mutableStateOf("") }
    val valid = link.trim().startsWith("magnet:?") || link.trim().startsWith("http")
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text("Ajouter un torrent") },
        text = {
            OutlinedTextField(
                link, { link = it }, Modifier.fillMaxWidth(), singleLine = true,
                label = { Text("Lien magnet ou adresse du .torrent") }, placeholder = { Text("magnet:?xt=urn:btih:…") },
            )
        },
        confirmButton = {
            TextButton(enabled = valid, onClick = {
                onAdd(link.trim())
                onDismiss()
            }) { Text("Ajouter") }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text("Annuler") } },
    )
}

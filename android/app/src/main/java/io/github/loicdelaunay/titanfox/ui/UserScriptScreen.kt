package io.github.loicdelaunay.titanfox.ui

import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.rememberScrollState
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.titanfox_core_ffi.CoreException
import uniffi.titanfox_core_ffi.UserScriptInfo

/** Script utilisateur proposé (adresse en `.user.js`, fichier) : rien n'est installé avant l'accord. */
@Composable
internal fun UserScriptPrompt(model: AppModel) {
    val draft = model.browser.userScript ?: return
    val info = remember(draft) { draft.info() }
    val scope = rememberCoroutineScope()
    val close = { model.browser.userScript = null }
    UserScriptDialog(info, onCancel = close) {
        close()
        scope.launch {
            val message = withContext(Dispatchers.IO) {
                try {
                    val name = model.content?.addons?.installScript(draft)
                    // Un script réinstallé après avoir été coupé reste coupé : c'est l'utilisateur qui l'a voulu.
                    model.content?.apply(model.settings.current)
                    "« $name » installé. Rechargez ses sites pour le voir."
                } catch (error: CoreException.Failed) {
                    "Script refusé : ${error.detail}"
                }
            }
            model.browser.updatePageScripts()
            model.browser.addonsInstalled++
            model.browser.messages.tryEmit(message)
        }
    }
}

@Composable
internal fun UserScriptDialog(info: UserScriptInfo, onCancel: () -> Unit, onInstall: () -> Unit) {
    var code by remember { mutableStateOf(false) }
    // Une page peut faire apparaître cet écran sous un doigt déjà en mouvement.
    var ready by remember { mutableStateOf(false) }
    LaunchedEffect(Unit) {
        delay(700)
        ready = true
    }
    Dialog(onDismissRequest = onCancel, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Surface(Modifier.padding(16.dp).widthIn(max = 640.dp).fillMaxWidth(), shape = MaterialTheme.shapes.extraLarge, color = MaterialTheme.colorScheme.surfaceContainerHigh) {
            Column(Modifier.heightIn(max = 720.dp)) {
                Row(Modifier.padding(start = 24.dp, end = 24.dp, top = 20.dp), verticalAlignment = Alignment.CenterVertically) {
                    TfIcon(R.drawable.ic_extension, null, tint = MaterialTheme.colorScheme.primary)
                    Spacer(Modifier.width(12.dp))
                    Column {
                        Text(if (info.replaces == null) "Installer ce script ?" else "Mettre à jour ce script ?", style = MaterialTheme.typography.titleLarge)
                        Text(
                            info.replaces?.let { "${info.name} : $it → ${info.version}" } ?: "${info.name} ${info.version}",
                            style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }
                if (code) Code(info.code, Modifier.weight(1f, fill = false)) else Summary(info, Modifier.weight(1f, fill = false))
                Row(Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = { code = !code }) { Text(if (code) "Résumé" else "Voir le code") }
                    Spacer(Modifier.weight(1f))
                    TextButton(onClick = onCancel) { Text("Annuler") }
                    Spacer(Modifier.width(4.dp))
                    Button(onClick = onInstall, enabled = ready) { Text(if (info.replaces == null) "Installer" else "Mettre à jour") }
                }
            }
        }
    }
}

@Composable
private fun Summary(info: UserScriptInfo, modifier: Modifier) {
    LazyColumn(modifier.padding(horizontal = 24.dp), contentPadding = PaddingValues(vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (info.description.isNotEmpty()) item { Text(info.description, style = MaterialTheme.typography.bodyMedium) }
        item { Fact("Auteur", info.author.ifEmpty { "Non précisé" }) }
        item { Fact("Origine", info.source.ifEmpty { "Fichier de ce téléphone" }) }
        item {
            Fact(
                "Sites visés",
                if (info.allSites) "Tous les sites" else info.matches.joinToString("\n"),
                strong = info.allSites,
            )
        }
        if (info.exclude.isNotEmpty()) item { Fact("Sauf", info.exclude.joinToString("\n")) }
        item {
            val rights = buildList {
                add("Lire et modifier ces pages : ce que vous y voyez, y tapez et y faites")
                if (info.connect.isNotEmpty()) add("Échanger avec : ${info.connect.joinToString { it.removePrefix("*.") }}")
                if (info.storage) add("Garder des données sur ce téléphone")
            }
            Fact("Il pourra", rights.joinToString("\n") { "• $it" })
        }
        if (info.libraries.isNotEmpty()) {
            item {
                Fact(
                    "Bibliothèques, téléchargées et figées",
                    info.libraries.joinToString("\n") { "${it.url}\nempreinte ${it.sha256.take(16)}…" },
                )
            }
        }
        items(info.warnings) { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.error) }
        item {
            Text(
                "N'installez que des scripts de confiance : TitanFox ne les a pas vérifiés. Ils ne se mettent pas à jour tout seuls.",
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
private fun Fact(title: String, text: String, strong: Boolean = false) {
    Column {
        Text(title, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
        Text(text, style = MaterialTheme.typography.bodyMedium, color = if (strong) MaterialTheme.colorScheme.error else LocalContentColor.current)
    }
}

/** Le code, ligne par ligne : un script peut en avoir des milliers. */
@Composable
private fun Code(code: String, modifier: Modifier) {
    val lines = remember(code) { code.lines().map { it.take(400) } }
    LazyColumn(modifier.padding(horizontal = 16.dp).horizontalScroll(rememberScrollState()), contentPadding = PaddingValues(vertical = 12.dp)) {
        items(lines) { Text(it, style = MaterialTheme.typography.bodySmall, fontFamily = FontFamily.Monospace, softWrap = false) }
    }
}

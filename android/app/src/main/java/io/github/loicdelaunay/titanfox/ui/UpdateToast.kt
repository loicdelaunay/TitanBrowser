package io.github.loicdelaunay.titanfox.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.update.Updater

/**
 * Notification de mise à jour en haut à droite (comme sur ordinateur) :
 * le résumé des nouveautés, « Voir plus » pour tout le journal, puis
 * « Plus tard » ou « Installer ».
 */
@Composable
fun UpdateToast(model: AppModel, modifier: Modifier = Modifier) {
    val release by model.updater.toast.collectAsState()
    val state by model.updater.state.collectAsState()
    var expanded by remember(release?.version) { mutableStateOf(false) }
    AnimatedVisibility(release != null, modifier, enter = fadeIn() + slideInHorizontally { it / 3 }, exit = fadeOut() + slideOutHorizontally { it / 3 }) {
        val r = release ?: return@AnimatedVisibility
        val cs = MaterialTheme.colorScheme
        Surface(
            Modifier.padding(12.dp).widthIn(max = 380.dp),
            shape = RoundedCornerShape(16.dp),
            color = cs.surfaceContainerHigh,
            shadowElevation = 8.dp,
            tonalElevation = 2.dp,
        ) {
            Column(Modifier.padding(16.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.size(36.dp).clip(RoundedCornerShape(10.dp)).background(cs.primaryContainer), contentAlignment = Alignment.Center) {
                        TfIcon(R.drawable.ic_new_releases, null, tint = cs.onPrimaryContainer, size = 20.dp)
                    }
                    Spacer(Modifier.width(12.dp))
                    Column(Modifier.weight(1f)) {
                        Text("TitanFox ${r.version}", style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                        Text("Nouvelle version disponible", style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant)
                    }
                    TfIconButton(R.drawable.ic_close, "Fermer", { model.updater.dismiss() }, tint = cs.onSurfaceVariant)
                }
                if (r.summary.isNotBlank()) {
                    Spacer(Modifier.height(8.dp))
                    Text(r.summary, style = MaterialTheme.typography.bodyMedium, maxLines = if (expanded) Int.MAX_VALUE else 3, overflow = TextOverflow.Ellipsis)
                }
                if (expanded) {
                    Spacer(Modifier.height(8.dp))
                    Column(Modifier.heightIn(max = 280.dp).verticalScroll(rememberScrollState())) {
                        Notes(r.notes)
                    }
                }
                Spacer(Modifier.height(8.dp))
                Row(verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = { expanded = !expanded }) { Text(if (expanded) "Voir moins" else "Voir plus") }
                    Spacer(Modifier.weight(1f))
                    TextButton(onClick = { model.updater.dismiss() }) { Text("Plus tard") }
                    when (val s = state) {
                        is Updater.State.Downloading -> Text("${(s.progress * 100).toInt()} %", style = MaterialTheme.typography.labelLarge, modifier = Modifier.padding(horizontal = 12.dp))
                        is Updater.State.Ready -> Button(onClick = { model.updater.install() }) { Text("Installer") }
                        else -> {}
                    }
                }
            }
        }
    }
}

/** Notes de version (Markdown simple : titres et puces). */
@Composable
fun Notes(markdown: String) {
    markdown.lines().forEach { raw ->
        val line = raw.trimEnd()
        when {
            line.isBlank() -> Spacer(Modifier.height(6.dp))
            line.startsWith("#") -> Text(line.trimStart('#', ' '), style = MaterialTheme.typography.titleSmall, modifier = Modifier.padding(top = 6.dp))
            line.trimStart().startsWith("- ") || line.trimStart().startsWith("* ") ->
                Text("•  " + line.trimStart().drop(2).replace("**", "").replace("`", ""), style = MaterialTheme.typography.bodySmall)
            else -> Text(line.replace("**", "").replace("`", ""), style = MaterialTheme.typography.bodySmall)
        }
    }
}

package io.github.loicdelaunay.titanfox.ui

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager
import android.text.format.DateFormat
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.R
import java.util.Date

/*
 * Bord à bord : la barre d'état d'Android est cachée et la première barre de
 * TitanFox prend sa place, de part et d'autre de la caméra, avec l'heure et la
 * batterie. Un glissement depuis le haut rappelle la barre d'état un instant.
 */

/** Trou de la caméra (ou encoche), depuis le coin haut gauche de l'écran. */
data class CameraHole(val left: Dp, val right: Dp, val bottom: Dp)

/** Marge d'une barre près des coins arrondis de l'écran, et de la caméra. */
internal val CORNER = 12.dp
internal val AROUND_HOLE = 6.dp

/**
 * Haut de l'écran large de `width` : ce que la première barre peut occuper.
 * `left` et `right` : place utile de chaque côté de la caméra.
 */
data class EdgeTop(val width: Dp, val hole: CameraHole?) {
    val left: Dp get() = hole?.left ?: width
    val right: Dp get() = hole?.let { width - it.right } ?: 0.dp

    /** Caméra au milieu : l'adresse d'un côté, les boutons de l'autre. */
    val split: Boolean get() = hole != null && minOf(left, right) >= 140.dp

    /** Caméra dans un coin : toute la barre du côté le plus large. */
    val start: Dp get() = if (hole != null && !split && right > left) hole.right + AROUND_HOLE else CORNER
    val end: Dp get() = if (hole != null && !split && right <= left) width - hole.left + AROUND_HOLE else CORNER

    /** Encoche trop large pour laisser une barre de part et d'autre : la barre d'état garde sa place. */
    val usable: Boolean get() = split || maxOf(left, right) >= 240.dp
    val bottom: Dp get() = hole?.bottom ?: 0.dp
}

/** Caméra simulée (captures d'écran des tests). */
val LocalCameraHole = staticCompositionLocalOf<CameraHole?> { null }

/** Heure et batterie simulées (captures d'écran des tests). */
val LocalStatusPreview = staticCompositionLocalOf<Pair<String, Int?>?> { null }

/** La barre d'état est cachée : les menus, qui sont des fenêtres, doivent la garder ainsi. */
val LocalStatusHidden = compositionLocalOf { false }

/** Haut de l'écran en bord à bord ; null : mode éteint, ou impossible sur cet écran. */
@Composable
fun edgeTop(settings: AppSettings, width: Dp): EdgeTop? {
    if (!settings.edgeToEdge) return null
    val simulated = LocalCameraHole.current
    val view = LocalView.current
    val density = LocalDensity.current
    // Relu quand la caméra change de bord (rotation, pliage).
    val cutout = WindowInsets.displayCutout
    val key = listOf(cutout.getTop(density), cutout.getLeft(density, LocalLayoutDirection.current), width)
    val hole = simulated ?: remember(key) {
        view.rootWindowInsets?.displayCutout?.boundingRectTop?.takeIf { !it.isEmpty }?.let { rect ->
            with(density) { CameraHole(rect.left.toDp(), rect.right.toDp(), rect.bottom.toDp()) }
        }
    }
    return EdgeTop(width, hole).takeIf { it.usable }
}

private data class Status(val clock: String, val battery: Int?)

@Composable
private fun rememberStatus(): Status {
    LocalStatusPreview.current?.let { (clock, battery) -> return Status(clock, battery) }
    val context = LocalContext.current
    fun clock() = DateFormat.getTimeFormat(context).format(Date())
    var status by remember { mutableStateOf(Status(clock(), null)) }
    DisposableEffect(context) {
        val receiver = object : BroadcastReceiver() {
            override fun onReceive(context: Context, intent: Intent) {
                val battery = if (intent.action == Intent.ACTION_BATTERY_CHANGED) {
                    val level = intent.getIntExtra(BatteryManager.EXTRA_LEVEL, -1)
                    val scale = intent.getIntExtra(BatteryManager.EXTRA_SCALE, 100)
                    (level * 100 / scale.coerceAtLeast(1)).takeIf { level >= 0 }
                } else {
                    status.battery
                }
                status = Status(clock(), battery)
            }
        }
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_TIME_TICK)
            addAction(Intent.ACTION_TIME_CHANGED)
            addAction(Intent.ACTION_TIMEZONE_CHANGED)
            addAction(Intent.ACTION_BATTERY_CHANGED)
        }
        // Messages du système seulement ; la batterie répond tout de suite.
        context.registerReceiver(receiver, filter)
        onDispose { context.unregisterReceiver(receiver) }
    }
    return status
}

/** Heure et batterie, à la place de la barre d'état ; sur une ou deux lignes. */
@Composable
fun EdgeStatus(colors: FrameColors, modifier: Modifier = Modifier, stacked: Boolean = true) {
    val status = rememberStatus()
    val battery = status.battery?.let { "$it %" }
    if (stacked) {
        Column(modifier, horizontalAlignment = Alignment.End, verticalArrangement = Arrangement.spacedBy((-3).dp)) {
            Text(status.clock, style = MaterialTheme.typography.labelLarge, color = colors.onFrame, maxLines = 1, softWrap = false)
            if (battery != null) Text(battery, style = MaterialTheme.typography.labelSmall, color = colors.onFrameVariant, maxLines = 1, softWrap = false)
        }
    } else {
        Row(modifier, horizontalArrangement = Arrangement.spacedBy(8.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(status.clock, style = MaterialTheme.typography.labelLarge, color = colors.onFrame, maxLines = 1, softWrap = false)
            if (battery != null) Text(battery, style = MaterialTheme.typography.labelMedium, color = colors.onFrameVariant, maxLines = 1, softWrap = false)
        }
    }
}

/**
 * Première ligne de l'écran quand ce n'est pas la barre d'adresse (barre
 * d'onglets) : `content` du côté le plus large de la caméra, l'heure de l'autre.
 */
@Composable
fun EdgeRow(top: EdgeTop, colors: FrameColors, content: @Composable (Modifier) -> Unit) {
    val hole = top.hole
    Row(
        Modifier.fillMaxWidth().background(colors.strip).heightIn(min = top.bottom),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (hole != null && top.split) {
            Box(Modifier.width(hole.left - AROUND_HOLE).padding(start = CORNER)) { content(Modifier) }
            Spacer(Modifier.width(hole.right - hole.left + AROUND_HOLE * 2))
            Spacer(Modifier.weight(1f))
        } else {
            Spacer(Modifier.width(top.start))
            Box(Modifier.weight(1f)) { content(Modifier) }
        }
        EdgeStatus(colors, Modifier.padding(horizontal = 8.dp), stacked = false)
        Spacer(Modifier.width(if (top.split) CORNER else top.end))
    }
}

/** Menu déroulant qui ne fait pas revenir la barre d'état (un menu est une fenêtre à part). */
@Composable
fun TfDropdownMenu(expanded: Boolean, onDismissRequest: () -> Unit, modifier: Modifier = Modifier, content: @Composable ColumnScope.() -> Unit) {
    DropdownMenu(expanded, onDismissRequest, modifier) {
        if (LocalStatusHidden.current) {
            val view = LocalView.current
            SideEffect { ViewCompat.getWindowInsetsController(view)?.hide(WindowInsetsCompat.Type.statusBars()) }
        }
        content()
    }
}

/** Proposition du mode, une seule fois, après la mise à jour qui l'apporte. */
@Composable
fun EdgePrompt(model: AppModel, ui: UiState, modifier: Modifier = Modifier) {
    val settings by model.settings.settings.collectAsState()
    val update by model.updater.toast.collectAsState()
    val shown = !settings.edgePromptDone && !settings.edgeToEdge && update == null && ui.screen == null && !ui.editing
    AnimatedVisibility(shown, modifier, enter = fadeIn() + slideInHorizontally { it / 3 }, exit = fadeOut() + slideOutHorizontally { it / 3 }) {
        val cs = MaterialTheme.colorScheme
        Surface(
            Modifier.padding(12.dp).widthIn(max = 380.dp),
            shape = RoundedCornerShape(16.dp), color = cs.surfaceContainerHigh, shadowElevation = 8.dp, tonalElevation = 2.dp,
        ) {
            Column(Modifier.padding(16.dp)) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Box(Modifier.size(36.dp).clip(RoundedCornerShape(10.dp)).background(cs.primaryContainer), contentAlignment = Alignment.Center) {
                        TfIcon(R.drawable.ic_new_releases, null, tint = cs.onPrimaryContainer, size = 20.dp)
                    }
                    Spacer(Modifier.width(12.dp))
                    Text("Nouveau : bord à bord", style = MaterialTheme.typography.titleSmall)
                }
                Spacer(Modifier.height(8.dp))
                Text(
                    "TitanFox peut prendre la place de la barre d'état, autour de la caméra : la page gagne cette hauteur. " +
                        "L'heure et la batterie restent affichées ; glissez depuis le haut pour voir vos notifications.",
                    style = MaterialTheme.typography.bodyMedium, color = cs.onSurfaceVariant,
                )
                Text(
                    "Se change dans Réglages › Disposition et pliables.",
                    Modifier.padding(top = 6.dp), style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant,
                )
                Spacer(Modifier.height(8.dp))
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.End) {
                    TextButton(onClick = { model.settings.update { it.copy(edgePromptDone = true) } }) { Text("Non merci") }
                    Spacer(Modifier.width(4.dp))
                    Button(onClick = { model.settings.update { it.copy(edgePromptDone = true, edgeToEdge = true) } }) { Text("Essayer") }
                }
            }
        }
    }
}

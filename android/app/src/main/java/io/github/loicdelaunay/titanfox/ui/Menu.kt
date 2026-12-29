package io.github.loicdelaunay.titanfox.ui

import android.content.Intent
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.MainActivity
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.Shot
import io.github.loicdelaunay.titanfox.browser.Tab
import kotlinx.coroutines.launch

/** Menu principal (⋮), comme celui de Chrome : actions rapides en haut, puis la liste. */
@Composable
fun BrowserMenu(model: AppModel, ui: UiState, tab: Tab?, wide: Boolean) {
    val browser = model.browser
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val sync by model.sync.state.collectAsState()
    var marked by remember(tab?.url) { mutableStateOf(false) }
    LaunchedEffect(tab?.url, ui.menuOpen) { if (tab != null && ui.menuOpen) marked = model.library.isBookmarked(tab.url) }
    val web = tab != null && !tab.isNewTab
    fun close() {
        ui.menuOpen = false
    }

    TfDropdownMenu(expanded = ui.menuOpen, onDismissRequest = ::close, modifier = Modifier.widthIn(min = 248.dp)) {
        if (!wide) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
                TfIconButton(R.drawable.ic_arrow_forward, "Suivante", { browser.forward(); close() }, enabled = tab?.canGoForward == true)
                TfIconButton(
                    if (marked) R.drawable.ic_star_fill else R.drawable.ic_star,
                    if (marked) "Retirer des favoris" else "Ajouter aux favoris",
                    {
                        val t = tab ?: return@TfIconButton
                        scope.launch {
                            marked = model.library.toggleBookmark(t.url, t.title)
                            browser.messages.tryEmit(if (marked) "Ajouté aux favoris." else "Retiré des favoris.")
                        }
                        close()
                    },
                    enabled = web,
                    tint = if (marked) MaterialTheme.colorScheme.primary else LocalContentColor.current,
                )
                TfIconButton(R.drawable.ic_download, "Téléchargements", { ui.open(Screen.DOWNLOADS) })
                if (tab?.loading == true) {
                    TfIconButton(R.drawable.ic_close, "Arrêter", { browser.stop(); close() })
                } else {
                    TfIconButton(R.drawable.ic_refresh, "Recharger", { browser.reload(); close() }, enabled = web)
                }
            }
            HorizontalDivider()
        }
        Item(R.drawable.ic_add, "Nouvel onglet") { browser.newTab(); close() }
        if (browser.incognitoSupported) {
            Item(R.drawable.ic_domino_mask, "Nouvel onglet privé") { browser.newTab(incognito = true); close() }
        }
        HorizontalDivider()
        Item(R.drawable.ic_history, "Historique") { ui.open(Screen.HISTORY) }
        Item(R.drawable.ic_bookmarks, "Favoris") { ui.open(Screen.BOOKMARKS) }
        Item(R.drawable.ic_cloud, "Onglets synchronisés") { ui.open(Screen.SYNCED) }
        if (browser.canUndoClose) Item(R.drawable.ic_tab, "Rouvrir l'onglet fermé") { browser.undoClose(); close() }
        HorizontalDivider()
        if (web) {
            Item(R.drawable.ic_open_in_new, "Partager…") {
                val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, tab.url).putExtra(Intent.EXTRA_SUBJECT, tab.title)
                context.startActivity(Intent.createChooser(send, "Partager").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
                close()
            }
            Item(R.drawable.ic_apps, "Ouvrir avec une application…") { openUrlWithApp(context, tab.url); close() }
            if (sync.signedIn && sync.devices.any { !it.current }) {
                Item(R.drawable.ic_smartphone, "Envoyer vers un appareil") { ui.sendUrl = tab.url; close() }
            }
            var capture by remember(ui.menuOpen) { mutableStateOf(false) }
            DropdownMenuItem(
                text = { Text("Capturer la page") },
                leadingIcon = { TfIcon(R.drawable.ic_photo_camera, null) },
                trailingIcon = { TfIcon(if (capture) R.drawable.ic_expand_less else R.drawable.ic_expand_more, null) },
                onClick = { capture = !capture },
            )
            if (capture) {
                Item(R.drawable.ic_web, "Toute la page") { browser.capture.start(tab, Shot.FULL); close() }
                Item(R.drawable.ic_screenshot_region, "La page visible") { browser.capture.start(tab, Shot.VISIBLE); close() }
                Item(R.drawable.ic_select_window, "Un élément…") { browser.capture.start(tab, Shot.ELEMENT); close() }
            }
            Item(R.drawable.ic_search, "Rechercher dans la page") { browser.openFind(); close() }
            DropdownMenuItem(
                text = { Text("Version pour ordinateur") },
                leadingIcon = { TfIcon(R.drawable.ic_desktop_windows, null) },
                trailingIcon = { Checkbox(checked = tab.desktopMode, onCheckedChange = null) },
                onClick = { browser.toggleDesktop(tab); close() },
            )
            val settings by model.settings.settings.collectAsState()
            DropdownMenuItem(
                text = { Text("Mode sombre des pages") },
                leadingIcon = { TfIcon(R.drawable.ic_dark_mode, null) },
                trailingIcon = { Checkbox(checked = settings.forTab(tab.incognito).darkMode.enabled, onCheckedChange = null) },
                onClick = {
                    // Onglet privé avec réglages propres : le mode sombre de la navigation privée.
                    model.settings.update { it.withDarkPages(tab.incognito, !it.forTab(tab.incognito).darkMode.enabled) }
                    close()
                },
            )
            Item(R.drawable.ic_install_desktop, "Ajouter à l'écran d'accueil") {
                addToHomeScreen(context, tab)
                close()
            }
            // Commandes des addons actifs sur cette page.
            val commands = remember(tab.url, ui.menuOpen) { if (ui.menuOpen) browser.addonCommands(tab) else emptyList() }
            commands.forEach { command ->
                Item(R.drawable.ic_extension, command.title) { browser.runAddonCommand(tab, command); close() }
            }
            HorizontalDivider()
        }
        // Les onglets privés ne passent jamais par le serveur.
        if (tab?.incognito != true) {
            val settings by model.settings.settings.collectAsState()
            DropdownMenuItem(
                text = { Text("Activer l'optimisation réseau") },
                leadingIcon = { TfIcon(R.drawable.ic_rocket_launch, null) },
                trailingIcon = { Checkbox(checked = settings.optimize, onCheckedChange = null) },
                onClick = {
                    val activate = !settings.optimize
                    model.settings.update { it.copy(optimize = activate) }
                    when {
                        !activate -> close()
                        sync.signedIn -> {
                            browser.messages.tryEmit("Les prochaines images seront réduites par votre serveur.")
                            close()
                        }
                        // Sans compte, rien à réduire : la page qui permet de se connecter.
                        else -> {
                            browser.messages.tryEmit("Connectez-vous à votre serveur : c'est lui qui réduit les images.")
                            ui.open(Screen.SETTINGS, "sync")
                        }
                    }
                },
            )
        }
        Item(R.drawable.ic_settings, "Réglages") { ui.open(Screen.SETTINGS) }
    }
}

@Composable
private fun Item(icon: Int, label: String, onClick: () -> Unit) {
    DropdownMenuItem(text = { Text(label) }, leadingIcon = { TfIcon(icon, null) }, onClick = onClick)
}

/** Raccourci sur l'écran d'accueil (ouvre l'adresse dans TitanFox). */
private fun addToHomeScreen(context: android.content.Context, tab: Tab) {
    val intent = Intent(context, MainActivity::class.java)
        .setAction(Intent.ACTION_VIEW)
        .setData(android.net.Uri.parse(tab.url))
    val icon = tab.favicon?.let { IconCompat.createWithBitmap(it) } ?: IconCompat.createWithResource(context, R.mipmap.ic_launcher)
    val info = ShortcutInfoCompat.Builder(context, "site-${tab.url.hashCode()}")
        .setShortLabel(tab.displayTitle.take(24))
        .setLongLabel(tab.displayTitle)
        .setIcon(icon)
        .setIntent(intent)
        .build()
    ShortcutManagerCompat.requestPinShortcut(context, info, null)
}

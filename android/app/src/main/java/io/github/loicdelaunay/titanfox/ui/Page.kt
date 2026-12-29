package io.github.loicdelaunay.titanfox.ui

import android.widget.FrameLayout
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.Tab
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.delay

/**
 * Remplace la WebView dans les captures d'écran de test (Robolectric ne
 * dessine pas les pages) ; null dans l'application.
 */
val LocalPagePlaceholder = staticCompositionLocalOf<(@Composable (Tab) -> Unit)?> { null }

/** La page de l'onglet affiché : WebView, page Nouvel onglet, barre de recherche, erreurs. */
@Composable
fun PageArea(model: AppModel, ui: UiState, tab: Tab?, modifier: Modifier = Modifier) {
    val browser = model.browser
    Box(modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
        when {
            tab == null -> {}
            tab.isNewTab -> NewTabPage(model, ui, tab)
            tab.crashed -> Crashed { browser.reload() }
            else -> {
                val placeholder = LocalPagePlaceholder.current
                if (placeholder != null) {
                    placeholder(tab)
                } else {
                    AndroidView(
                        factory = { context -> FrameLayout(context) },
                        update = { frame -> browser.attach(frame, tab) },
                        modifier = Modifier.fillMaxSize(),
                    )
                }
            }
        }
        // Site en http, certificat refusé, erreur réseau : par-dessus la page de la WebView.
        if (tab != null && !tab.isNewTab && !tab.crashed) tab.problem?.let { ProblemPage(browser, tab, it) }
        // Mode lecture : thème, taille et police de l'article.
        if (tab != null && tab.readerMode && tab.id == browser.activeId && !browser.capture.running) {
            SmallFloatingActionButton(onClick = { ui.readerSheet = true }, Modifier.align(Alignment.BottomEnd).padding(16.dp)) {
                Text("Aa", style = MaterialTheme.typography.titleMedium)
            }
        }
        // Deux pages côte à côte : la recherche est dans celle de l'onglet actif.
        if (tab != null && tab.id == browser.activeId && !browser.capture.running) browser.find?.let { FindBar(model, Modifier.align(Alignment.TopCenter)) }
        // Mots de passe : liste d'un champ de connexion, proposition d'enregistrer.
        if (tab != null && tab.id == browser.activeId && !tab.isNewTab && !browser.capture.running) {
            val bottom = Modifier.align(Alignment.BottomCenter)
            val captured = browser.capture.shown
            if (captured != null) {
                val context = LocalContext.current
                CapturePreview(
                    captured, bottom,
                    onSave = { browser.capture.save(context, captured) },
                    onShare = { browser.capture.share(context, captured) },
                    onClose = browser.capture::dismiss,
                )
            } else {
                PasswordPanels(model, ui, tab, bottom)
            }
        }
    }
}

@Composable
private fun Crashed(onReload: () -> Unit) {
    Column(Modifier.fillMaxSize().padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.Center) {
        TfIcon(R.drawable.ic_error, null, size = 48.dp, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        Spacer(Modifier.height(16.dp))
        Text("Oups, la page s'est arrêtée.", style = MaterialTheme.typography.titleMedium)
        Spacer(Modifier.height(16.dp))
        FilledTonalButton(onClick = onReload) { Text("Recharger") }
    }
}

/** Recherche dans la page. */
@Composable
private fun FindBar(model: AppModel, modifier: Modifier) {
    val browser = model.browser
    val find = browser.find ?: return
    val focus = remember { FocusRequester() }
    Surface(modifier.fillMaxWidth().padding(8.dp), shape = RoundedCornerShape(28.dp), color = MaterialTheme.colorScheme.surfaceContainerHigh, shadowElevation = 3.dp) {
        Row(Modifier.padding(start = 16.dp, end = 4.dp).height(52.dp), verticalAlignment = Alignment.CenterVertically) {
            BasicTextField(
                value = find.query,
                onValueChange = { browser.findText(it) },
                modifier = Modifier.weight(1f).focusRequester(focus),
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = MaterialTheme.colorScheme.onSurface),
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                decorationBox = { inner ->
                    Box { if (find.query.isEmpty()) Text("Rechercher dans la page", color = MaterialTheme.colorScheme.onSurfaceVariant); inner() }
                },
            )
            if (find.query.isNotEmpty()) Text("${find.current}/${find.total}", style = MaterialTheme.typography.labelLarge, color = MaterialTheme.colorScheme.onSurfaceVariant)
            TfIconButton(R.drawable.ic_keyboard_arrow_up, "Précédent", { browser.findNext(false) }, enabled = find.total > 0)
            TfIconButton(R.drawable.ic_keyboard_arrow_down, "Suivant", { browser.findNext(true) }, enabled = find.total > 0)
            TfIconButton(R.drawable.ic_close, "Fermer", { browser.closeFind() })
        }
    }
    LaunchedEffect(Unit) { focus.requestFocus() }
}

/** Raccourci de la page Nouvel onglet. */
private data class Shortcut(val title: String, val url: String)

/**
 * Page Nouvel onglet : le renard, l'heure (comme l'accueil de l'ordinateur),
 * la recherche et les raccourcis (ceux réglés sur ordinateur, puis les plus visités).
 */
@Composable
fun NewTabPage(model: AppModel, ui: UiState, tab: Tab) {
    if (tab.incognito) return PrivateNewTab()
    val cs = MaterialTheme.colorScheme
    val sync by model.sync.state.collectAsState()
    var top by remember { mutableStateOf(emptyList<Shortcut>()) }
    var recent by remember { mutableStateOf(emptyList<uniffi.titanfox_core_ffi.HistoryEntry>()) }
    LaunchedEffect(sync.dataRevision) {
        top = model.library.topSites(12).map { Shortcut(it.title.ifBlank { hostOf(it.url) }, it.url) }
        // Derniers sites visités : un par site.
        recent = model.library.history("", 60).distinctBy { hostOf(it.url) }.take(6)
    }
    val shortcuts = (sync.shortcuts.map { Shortcut(it.first, it.second) } + top).distinctBy { hostOf(it.url) }.take(8)
    var now by remember { mutableStateOf(Date()) }
    LaunchedEffect(Unit) {
        while (true) {
            now = Date()
            delay(15_000)
        }
    }
    BoxWithConstraints(Modifier.fillMaxSize().background(cs.surface)) {
        val compactHeight = maxHeight < 480.dp
        Column(
            Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = if (compactHeight) 16.dp else 48.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Image(painterResource(R.drawable.titanfox_logo), "TitanFox", Modifier.size(if (compactHeight) 48.dp else 72.dp))
            Spacer(Modifier.height(12.dp))
            Text(SimpleDateFormat("HH:mm", Locale.FRANCE).format(now), style = MaterialTheme.typography.displayMedium, fontWeight = FontWeight.Light, color = cs.onSurface)
            Text(
                SimpleDateFormat("EEEE d MMMM", Locale.FRANCE).format(now).replaceFirstChar { it.uppercase() },
                style = MaterialTheme.typography.titleMedium, color = cs.onSurfaceVariant,
            )
            Spacer(Modifier.height(if (compactHeight) 16.dp else 32.dp))
            Row(
                Modifier.widthIn(max = 560.dp).fillMaxWidth().height(52.dp).clip(RoundedCornerShape(26.dp))
                    .background(cs.surfaceContainerHigh).clickable { ui.startEditing(tab) }.padding(horizontal = 18.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TfIcon(R.drawable.ic_search, null, tint = cs.onSurfaceVariant, size = 22.dp)
                Spacer(Modifier.width(14.dp))
                Text("Rechercher ou saisir une adresse", color = cs.onSurfaceVariant, style = MaterialTheme.typography.bodyLarge)
            }
            if (model.browser.incognitoSupported) {
                Spacer(Modifier.height(12.dp))
                // Comme Chrome : la navigation privée en un geste depuis l'accueil.
                OutlinedButton(onClick = { model.browser.newTab(incognito = true) }) {
                    TfIcon(R.drawable.ic_domino_mask, null, size = 18.dp)
                    Spacer(Modifier.width(8.dp))
                    Text("Navigation privée")
                }
            }
            if (shortcuts.isNotEmpty()) {
                Spacer(Modifier.height(32.dp))
                Box(Modifier.widthIn(max = 560.dp).fillMaxWidth().clip(RoundedCornerShape(24.dp)).background(cs.surfaceContainerLow).padding(vertical = 16.dp, horizontal = 8.dp)) {
                    val columns = 4
                    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                        shortcuts.chunked(columns).forEach { row ->
                            Row(Modifier.fillMaxWidth()) {
                                row.forEach { s -> ShortcutTile(model, s, Modifier.weight(1f)) { model.browser.load(tab, s.url) } }
                                repeat(columns - row.size) { Spacer(Modifier.weight(1f)) }
                            }
                        }
                    }
                }
            }
            DefaultBrowserCard(model)
            if (recent.isNotEmpty()) {
                Spacer(Modifier.height(16.dp))
                RecentSites(model, recent) { url -> model.browser.load(tab, url) }
            }
        }
    }
}

/** Accueil : proposer de faire de TitanFox le navigateur par défaut, jusqu'à ce qu'il le soit ou qu'on refuse. */
@Composable
private fun DefaultBrowserCard(model: AppModel) {
    val settings by model.settings.settings.collectAsState()
    val context = androidx.compose.ui.platform.LocalContext.current
    val roles = remember { context.getSystemService(android.app.role.RoleManager::class.java) }
    var held by remember { mutableStateOf(roles?.isRoleHeld(android.app.role.RoleManager.ROLE_BROWSER) != false) }
    val launcher = androidx.activity.compose.rememberLauncherForActivityResult(androidx.activity.result.contract.ActivityResultContracts.StartActivityForResult()) {
        held = roles?.isRoleHeld(android.app.role.RoleManager.ROLE_BROWSER) != false
    }
    if (held || !settings.defaultBrowserCard || roles?.isRoleAvailable(android.app.role.RoleManager.ROLE_BROWSER) != true) return
    val cs = MaterialTheme.colorScheme
    Spacer(Modifier.height(16.dp))
    Row(
        Modifier.widthIn(max = 560.dp).fillMaxWidth().clip(RoundedCornerShape(24.dp)).background(cs.primaryContainer).padding(start = 20.dp, end = 8.dp, top = 12.dp, bottom = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text("TitanFox par défaut", style = MaterialTheme.typography.titleSmall, color = cs.onPrimaryContainer)
            Text("Les liens des autres applications s'ouvriront ici", style = MaterialTheme.typography.bodySmall, color = cs.onPrimaryContainer)
        }
        TextButton(onClick = { launcher.launch(roles.createRequestRoleIntent(android.app.role.RoleManager.ROLE_BROWSER)) }) { Text("Définir") }
        TfIconButton(R.drawable.ic_close, "Ne plus proposer", { model.settings.update { it.copy(defaultBrowserCard = false) } }, tint = cs.onPrimaryContainer)
    }
}

/** Carte « Derniers sites » de l'accueil : un par site, avec son icône et quand. */
@Composable
private fun RecentSites(model: AppModel, entries: List<uniffi.titanfox_core_ffi.HistoryEntry>, open: (String) -> Unit) {
    val cs = MaterialTheme.colorScheme
    Column(Modifier.widthIn(max = 560.dp).fillMaxWidth().clip(RoundedCornerShape(24.dp)).background(cs.surfaceContainerLow).padding(vertical = 8.dp)) {
        Text("Derniers sites", Modifier.padding(horizontal = 20.dp, vertical = 8.dp), style = MaterialTheme.typography.titleSmall, color = cs.onSurfaceVariant)
        entries.forEach { entry ->
            Row(
                Modifier.fillMaxWidth().clickable { open(entry.url) }.padding(horizontal = 20.dp, vertical = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                StoredSiteIcon(model, entry.url, size = 24.dp)
                Spacer(Modifier.width(16.dp))
                Column(Modifier.weight(1f)) {
                    Text(entry.title.ifBlank { hostOf(entry.url) }, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyMedium)
                    Text(hostOf(entry.url), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = cs.onSurfaceVariant)
                }
                Spacer(Modifier.width(8.dp))
                Text(ago(entry.lastVisit * 1000), style = MaterialTheme.typography.labelSmall, color = cs.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun ShortcutTile(model: AppModel, shortcut: Shortcut, modifier: Modifier, onClick: () -> Unit) {
    Column(modifier.clip(RoundedCornerShape(16.dp)).clickable(onClick = onClick).padding(vertical = 8.dp), horizontalAlignment = Alignment.CenterHorizontally) {
        Box(Modifier.size(48.dp).clip(CircleShape).background(MaterialTheme.colorScheme.surfaceContainerHighest), contentAlignment = Alignment.Center) {
            StoredSiteIcon(model, shortcut.url, size = 28.dp)
        }
        Spacer(Modifier.height(6.dp))
        Text(shortcut.title, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelMedium, textAlign = TextAlign.Center, modifier = Modifier.padding(horizontal = 4.dp))
    }
}

@Composable
private fun PrivateNewTab() {
    Column(
        Modifier.fillMaxSize().background(Color(0xFF1D1B20)).verticalScroll(rememberScrollState()).padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        TfIcon(R.drawable.ic_domino_mask, null, size = 56.dp, tint = Color(0xFFE6E0E9))
        Spacer(Modifier.height(16.dp))
        Text("Navigation privée", style = MaterialTheme.typography.headlineSmall, color = Color(0xFFE6E0E9))
        Spacer(Modifier.height(12.dp))
        Text(
            "Les pages ouvertes dans les onglets privés ne restent ni dans l'historique, ni dans les cookies, " +
                "ni dans les onglets synchronisés, une fois tous les onglets privés fermés. Les téléchargements et les favoris sont gardés.",
            style = MaterialTheme.typography.bodyMedium, color = Color(0xFFCAC4D0), textAlign = TextAlign.Center,
            modifier = Modifier.widthIn(max = 480.dp),
        )
    }
}

package io.github.loicdelaunay.titanfox.ui

import android.app.role.RoleManager
import android.content.Intent
import android.net.Uri
import android.webkit.CookieManager
import android.webkit.WebStorage
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AfterClose
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.Autoplay
import io.github.loicdelaunay.titanfox.BarPosition
import io.github.loicdelaunay.titanfox.BookStyle
import io.github.loicdelaunay.titanfox.BookTrigger
import io.github.loicdelaunay.titanfox.LayoutPrefs
import io.github.loicdelaunay.titanfox.OptimizeLevel
import io.github.loicdelaunay.titanfox.PrivatePrefs
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.SEARCH_ENGINES
import io.github.loicdelaunay.titanfox.SEED_PRESETS
import io.github.loicdelaunay.titanfox.Side
import io.github.loicdelaunay.titanfox.TabletopStyle
import io.github.loicdelaunay.titanfox.TabsLayout
import io.github.loicdelaunay.titanfox.browser.NetworkOptimizer
import io.github.loicdelaunay.titanfox.update.Updater
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.titanfox_core_ffi.OptimizeTrouble

/** Rubrique des réglages. */
private data class Section(val id: String, val icon: Int, val title: String, val subtitle: String)

private val SECTIONS = listOf(
    Section("sync", R.drawable.ic_cloud, "Synchronisation", "Compte, appareils, ce qui est synchronisé"),
    Section("appearance", R.drawable.ic_palette, "Apparence", "Thème, couleurs, teinte des sites"),
    Section("adblock", R.drawable.ic_shield, "Bloqueur de publicités", "Listes de filtres, sites sans blocage"),
    Section("dark", R.drawable.ic_dark_mode, "Mode sombre des pages", "Algorithme, luminosité, plage horaire, sites"),
    Section("layout", R.drawable.ic_dock_to_bottom, "Disposition et pliables", "Barre d'adresse, onglets, écran déplié"),
    Section("search", R.drawable.ic_search, "Recherche", "Moteur, suggestions"),
    Section("privacy", R.drawable.ic_shield, "Confidentialité", "Cookies, données des sites, navigateur par défaut"),
    Section("private", R.drawable.ic_domino_mask, "Navigation privée", "Réglages propres aux onglets privés"),
    Section("permissions", R.drawable.ic_shield_lock, "Autorisations des sites", "Caméra, micro, position, notifications, par site"),
    Section("passwords", R.drawable.ic_key, "Mots de passe", "Enregistrés, remplis au toucher, forts, par site"),
    Section("downloads", R.drawable.ic_download, "Téléchargements", "Segments, téléchargements simultanés, dossier"),
    Section("reader", R.drawable.ic_description, "Mode lecture", "Thème, taille du texte, sites ouverts en lecture"),
    Section("performance", R.drawable.ic_memory, "Performances", "Optimisation réseau, onglets en arrière-plan, mémoire"),
    Section("addons", R.drawable.ic_extension, "Addons", "Modules qui modifient les sites, comme sur ordinateur"),
    Section("updates", R.drawable.ic_update, "Mises à jour", "Vérification automatique"),
    Section("about", R.drawable.ic_info, "À propos", "Version, licence"),
)

/**
 * Réglages : liste des rubriques puis la rubrique ; sur écran large (pliable
 * déplié, tablette), les deux côte à côte.
 */
@Composable
fun SettingsScreen(model: AppModel, ui: UiState, onClose: () -> Unit) {
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val twoPanes = maxWidth >= 720.dp
        val current = ui.settingsSection
        if (twoPanes) {
            Row(Modifier.fillMaxSize()) {
                Column(Modifier.width(340.dp).fillMaxHeight()) {
                    ScreenBar("Réglages", onClose)
                    SectionList(current ?: "sync") { ui.settingsSection = it }
                }
                VerticalDivider()
                Column(Modifier.weight(1f).fillMaxHeight()) {
                    val section = SECTIONS.first { it.id == (current ?: "sync") }
                    TopAppBar(title = { Text(section.title) })
                    SectionContent(model, section.id) { ui.settingsSection = it }
                }
            }
        } else if (current == null) {
            Column(Modifier.fillMaxSize()) {
                ScreenBar("Réglages", onClose)
                SectionList(null) { ui.settingsSection = it }
            }
        } else {
            Column(Modifier.fillMaxSize()) {
                ScreenBar(SECTIONS.first { it.id == current }.title, { ui.settingsSection = null })
                SectionContent(model, current) { ui.settingsSection = it }
            }
        }
    }
}

@Composable
private fun SectionList(selected: String?, onSelect: (String) -> Unit) {
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(horizontal = 12.dp, vertical = 4.dp)) {
        SECTIONS.forEach { s ->
            val active = s.id == selected
            Row(
                Modifier.fillMaxWidth().clip(RoundedCornerShape(28.dp))
                    .background(if (active) MaterialTheme.colorScheme.secondaryContainer else Color.Transparent)
                    .clickable { onSelect(s.id) }.padding(horizontal = 16.dp, vertical = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TfIcon(s.icon, null, tint = if (active) MaterialTheme.colorScheme.onSecondaryContainer else MaterialTheme.colorScheme.onSurfaceVariant)
                Spacer(Modifier.width(20.dp))
                Column {
                    Text(s.title, style = MaterialTheme.typography.titleMedium)
                    Text(s.subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
            }
        }
    }
}

@Composable
private fun SectionContent(model: AppModel, id: String, onSection: (String) -> Unit) {
    val settings by model.settings.settings.collectAsState()
    val update: ((AppSettings) -> AppSettings) -> Unit = { model.settings.update(it) }
    Column(Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(bottom = 32.dp)) {
        when (id) {
            "sync" -> SyncSection(model)
            "appearance" -> AppearanceSection(settings, update)
            "adblock" -> AdblockSection(model, settings, update)
            "dark" -> DarkModeSection(settings, update)
            "layout" -> LayoutSection(settings, update)
            "search" -> SearchSection(settings, update)
            "privacy" -> PrivacySection(model, settings, update)
            "private" -> PrivateSection(settings, update)
            "performance" -> {
                OptimizeGroup(model, settings, update, onSection)
                PerformanceSection(model, settings, update)
            }
            "permissions" -> PermissionsSection(model)
            "passwords" -> PasswordsSection(model, settings, update)
            "downloads" -> DownloadsSection(model, settings, update)
            "reader" -> ReaderSection(settings, update)
            "addons" -> AddonsSection(model, settings, update)
            "updates" -> UpdatesSection(model, settings, update)
            "about" -> AboutSection(model)
        }
    }
}

// --- Éléments ------------------------------------------------------------------------

@Composable
fun Group(title: String?, content: @Composable ColumnScope.() -> Unit) {
    if (title != null) SectionTitle(title, Modifier.padding(start = 24.dp, end = 24.dp, top = 20.dp, bottom = 6.dp))
    Surface(Modifier.padding(horizontal = 16.dp).fillMaxWidth(), shape = RoundedCornerShape(20.dp), color = MaterialTheme.colorScheme.surfaceContainerLow) {
        Column(Modifier.padding(vertical = 4.dp), content = content)
    }
}

@Composable
fun SwitchRow(title: String, subtitle: String? = null, checked: Boolean, enabled: Boolean = true, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(enabled = enabled) { onChange(!checked) }.padding(horizontal = 16.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge, color = if (enabled) Color.Unspecified else MaterialTheme.colorScheme.onSurface.copy(alpha = 0.38f))
            subtitle?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        }
        Spacer(Modifier.width(12.dp))
        Switch(checked = checked, onCheckedChange = onChange, enabled = enabled)
    }
}

/** Choix parmi quelques valeurs (boutons segmentés). */
@Composable
fun <T> SegmentRow(title: String, subtitle: String? = null, options: List<Pair<T, String>>, selected: T, onSelect: (T) -> Unit) {
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 10.dp)) {
        Text(title, style = MaterialTheme.typography.bodyLarge)
        subtitle?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        Spacer(Modifier.height(8.dp))
        SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
            options.forEachIndexed { index, (value, label) ->
                SegmentedButton(
                    selected = value == selected,
                    onClick = { onSelect(value) },
                    shape = SegmentedButtonDefaults.itemShape(index, options.size),
                ) { Text(label, maxLines = 1, overflow = TextOverflow.Ellipsis) }
            }
        }
    }
}

/** Choix dans une liste (menu déroulant). */
@Composable
fun <T> ChoiceRow(title: String, options: List<Pair<T, String>>, selected: T, onSelect: (T) -> Unit) {
    var open by remember { mutableStateOf(false) }
    Box {
        Row(Modifier.fillMaxWidth().clickable { open = true }.padding(horizontal = 16.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically) {
            Column(Modifier.weight(1f)) {
                Text(title, style = MaterialTheme.typography.bodyLarge)
                Text(options.firstOrNull { it.first == selected }?.second.orEmpty(), style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.primary)
            }
            TfIcon(R.drawable.ic_expand_more, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        TfDropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            options.forEach { (value, label) ->
                DropdownMenuItem(
                    text = { Text(label) },
                    trailingIcon = { if (value == selected) TfIcon(R.drawable.ic_check, null) },
                    onClick = {
                        open = false
                        onSelect(value)
                    },
                )
            }
        }
    }
}

@Composable
fun ActionRow(title: String, subtitle: String? = null, icon: Int? = null, color: Color = Color.Unspecified, onClick: () -> Unit) {
    Row(Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 14.dp), verticalAlignment = Alignment.CenterVertically) {
        icon?.let {
            TfIcon(it, null, tint = if (color == Color.Unspecified) MaterialTheme.colorScheme.onSurfaceVariant else color)
            Spacer(Modifier.width(16.dp))
        }
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.bodyLarge, color = color)
            subtitle?.let { Text(it, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
        }
    }
}

// --- Rubriques ------------------------------------------------------------------------

@Composable
private fun AppearanceSection(s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    Group("Thème") {
        SegmentRow("Mode", options = listOf("system" to "Système", "light" to "Clair", "dark" to "Sombre"), selected = s.themeMode) { v -> update { it.copy(themeMode = v) } }
    }
    Group("Couleur") {
        Column(Modifier.padding(16.dp)) {
            Text("Couleur source", style = MaterialTheme.typography.bodyLarge)
            Spacer(Modifier.height(12.dp))
            FlowRow(horizontalArrangement = Arrangement.spacedBy(12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Swatch(null, "Fond d'écran", s.seed == null) { update { it.copy(seed = null) } }
                SEED_PRESETS.forEach { (name, seed) -> Swatch(seed, name, s.seed == seed) { update { it.copy(seed = seed) } } }
            }
        }
        ChoiceRow(
            "Style",
            listOf("tonal" to "Tonal", "vibrant" to "Vif", "expressive" to "Expressif", "neutral" to "Neutre", "monochrome" to "Monochrome"),
            s.style,
        ) { v -> update { it.copy(style = v) } }
        SegmentRow("Contraste", options = listOf("standard" to "Standard", "medium" to "Moyen", "high" to "Élevé"), selected = s.contrast) { v -> update { it.copy(contrast = v) } }
    }
    Group("Onglets") {
        SwitchRow("Colorer selon le site", "La barre d'outils et l'onglet actif prennent une teinte légère de la couleur du site", s.tabThemeColor) { v ->
            update { it.copy(tabThemeColor = v) }
        }
    }
}

@Composable
private fun Swatch(seed: Int?, name: String, selected: Boolean, onClick: () -> Unit) {
    val cs = MaterialTheme.colorScheme
    Column(horizontalAlignment = Alignment.CenterHorizontally, modifier = Modifier.width(64.dp).clickable(onClick = onClick)) {
        Box(
            Modifier.size(44.dp).clip(CircleShape)
                .background(if (seed == null) cs.primary else Color(seed or 0xFF000000.toInt()))
                .border(if (selected) 3.dp else 0.dp, if (selected) cs.onSurface else Color.Transparent, CircleShape),
            contentAlignment = Alignment.Center,
        ) {
            if (seed == null) TfIcon(R.drawable.ic_image, null, tint = cs.onPrimary, size = 20.dp)
            else if (selected) TfIcon(R.drawable.ic_check, null, tint = Color.White, size = 20.dp)
        }
        Spacer(Modifier.height(4.dp))
        Text(name, style = MaterialTheme.typography.labelSmall, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun LayoutEditor(prefs: LayoutPrefs, wide: Boolean, onChange: (LayoutPrefs) -> Unit) {
    val thumbs = wide && prefs.thumbBar
    Row(Modifier.fillMaxWidth().padding(16.dp), horizontalArrangement = Arrangement.Center) { LayoutPreview(prefs, wide) }
    if (wide) {
        SwitchRow(
            "À portée de pouce",
            "Tout en bas, sur une seule ligne : les onglets d'un côté, la barre d'adresse de l'autre",
            prefs.thumbBar,
        ) { onChange(prefs.copy(thumbBar = it)) }
    }
    if (!thumbs) {
        SegmentRow("Barre d'adresse", options = listOf(BarPosition.TOP to "En haut", BarPosition.BOTTOM to "En bas"), selected = prefs.bar) { onChange(prefs.copy(bar = it)) }
        SegmentRow(
            "Onglets",
            options = listOf(TabsLayout.GRID to "Grille", TabsLayout.STRIP to "Barre", TabsLayout.SIDE to "Côté"),
            selected = prefs.tabs,
        ) { onChange(prefs.copy(tabs = it)) }
        if (prefs.tabs == TabsLayout.STRIP) {
            SegmentRow("Barre d'onglets", options = listOf(BarPosition.TOP to "En haut", BarPosition.BOTTOM to "En bas"), selected = prefs.tabsPosition) {
                onChange(prefs.copy(tabsPosition = it))
            }
        }
    }
    if (thumbs || prefs.tabs == TabsLayout.SIDE) {
        SegmentRow(
            if (thumbs) "Onglets dans la barre du bas" else "Colonne d'onglets",
            options = listOf(Side.LEFT to "À gauche", Side.RIGHT to "À droite"),
            selected = prefs.tabsSide,
        ) { onChange(prefs.copy(tabsSide = it)) }
    }
}

/** Petit schéma de la disposition choisie. */
@Composable
private fun LayoutPreview(prefs: LayoutPrefs, wide: Boolean) {
    val cs = MaterialTheme.colorScheme
    val width = if (wide) 200.dp else 110.dp
    val height = if (wide) 150.dp else 200.dp
    @Composable
    fun bar(h: Int, color: Color) = Box(Modifier.fillMaxWidth().height(h.dp).background(color))
    Box(Modifier.size(width, height).clip(RoundedCornerShape(14.dp)).border(2.dp, cs.outline, RoundedCornerShape(14.dp)).padding(4.dp)) {
        Column(Modifier.fillMaxSize().clip(RoundedCornerShape(10.dp))) {
            val thumbs = wide && prefs.thumbBar
            val strip = prefs.tabs == TabsLayout.STRIP && !thumbs
            val side = prefs.tabs == TabsLayout.SIDE && !thumbs
            val rail = @Composable { Box(Modifier.fillMaxHeight().width(if (wide) 44.dp else 26.dp).background(cs.surfaceContainerHighest)) }
            if (strip && prefs.tabsPosition == BarPosition.TOP) bar(10, cs.surfaceContainerHighest)
            if (prefs.bar == BarPosition.TOP && !thumbs) bar(18, cs.primaryContainer)
            Row(Modifier.weight(1f)) {
                if (side && prefs.tabsSide == Side.LEFT) rail()
                Box(Modifier.weight(1f).fillMaxHeight().background(cs.surfaceContainerLow), contentAlignment = Alignment.Center) {
                    Text("Page", style = MaterialTheme.typography.labelSmall, color = cs.onSurfaceVariant)
                }
                if (side && prefs.tabsSide == Side.RIGHT) rail()
            }
            if (strip && prefs.tabsPosition == BarPosition.BOTTOM) bar(10, cs.surfaceContainerHighest)
            if (prefs.bar == BarPosition.BOTTOM && !thumbs) bar(18, cs.primaryContainer)
            if (thumbs) {
                Row(Modifier.fillMaxWidth().height(18.dp)) {
                    val tabs = @Composable { Box(Modifier.fillMaxHeight().fillMaxWidth(0.55f).background(cs.surfaceContainerHighest)) }
                    if (prefs.tabsSide == Side.LEFT) tabs()
                    Box(Modifier.weight(1f).fillMaxHeight().background(cs.primaryContainer))
                    if (prefs.tabsSide == Side.RIGHT) tabs()
                }
            }
        }
    }
}

/**
 * « Disposition et pliables ». Avec des réglages propres à la navigation
 * privée, deux onglets règlent la même page : l'un pour la navigation
 * classique, l'autre pour les onglets privés.
 */
@Composable
private fun LayoutSection(s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    var privateTab by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(false) }
    Group(null) {
        SwitchRow(
            "Réglages différents en navigation privée",
            if (s.privateOwnLayout) "Les onglets privés suivent l'onglet « Navigation privée » ci-dessous"
            else "Les onglets privés suivent la même disposition",
            s.privateOwnLayout,
        ) { v ->
            // Première activation : la disposition privée part de la classique.
            update { it.copy(privateOwnLayout = v, privateLayout = it.privateLayout ?: it.layoutSettings()) }
            if (!v) privateTab = false
        }
    }
    Group("Haut de l'écran") {
        SwitchRow(
            "Bord à bord",
            "TitanFox prend la place de la barre d'état, autour de la caméra, avec l'heure et la batterie ; glissez depuis le haut " +
                "pour voir vos notifications",
            s.edgeToEdge,
        ) { v -> update { it.copy(edgeToEdge = v, edgePromptDone = true) } }
    }
    val editingPrivate = s.privateOwnLayout && privateTab
    if (s.privateOwnLayout) {
        SecondaryTabRow(
            selectedTabIndex = if (editingPrivate) 1 else 0,
            modifier = Modifier.padding(horizontal = 16.dp, vertical = 8.dp).clip(RoundedCornerShape(16.dp)),
            containerColor = MaterialTheme.colorScheme.surfaceContainerLow,
        ) {
            Tab(selected = !editingPrivate, onClick = { privateTab = false }, text = { Text("Navigation classique") })
            Tab(selected = editingPrivate, onClick = { privateTab = true }, text = { Text("Navigation privée") })
        }
    }
    if (editingPrivate) {
        // Même page, appliquée à la disposition des onglets privés.
        LayoutPage(s.withLayout(s.privateLayoutOrCopy())) { change ->
            update { it.copy(privateLayout = change(it.withLayout(it.privateLayoutOrCopy())).layoutSettings()) }
        }
    } else {
        LayoutPage(s, update)
    }
}

@Composable
private fun LayoutPage(s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    Group("Écran étroit (téléphone, pliable replié)") {
        LayoutEditor(s.narrow, wide = false) { v -> update { it.copy(narrow = v) } }
    }
    Group("Écran large (pliable déplié, tablette)") {
        SwitchRow(
            "Disposition propre à l'écran déplié",
            "Sinon, l'écran déplié reprend la disposition de l'écran étroit",
            s.wideOwnLayout,
        ) { v -> update { it.copy(wideOwnLayout = v) } }
        if (s.wideOwnLayout) LayoutEditor(s.wide, wide = true) { v -> update { it.copy(wide = v) } }
    }
    Group("Téléphone pliable") {
        SwitchRow("Mode table", "À moitié plié et posé : la page en haut, les commandes en bas", s.tabletop) { v -> update { it.copy(tabletop = v) } }
        if (s.tabletop) {
            SegmentRow(
                "Mode table : moitié basse",
                if (s.tabletopStyle == TabletopStyle.REMOTE) {
                    "Pupitre : barre d'adresse, commandes de la vidéo ou du son de la page, actions et onglets"
                } else {
                    "Barre d'adresse et onglets"
                },
                listOf(TabletopStyle.CLASSIC to "Classique", TabletopStyle.REMOTE to "Pupitre"),
                s.tabletopStyle,
            ) { v -> update { it.copy(tabletopStyle = v) } }
        }
        ChoiceRow(
            "Mode livre : quand l'activer",
            listOf(
                BookTrigger.NEVER to "Jamais",
                BookTrigger.HALF_OPENED to "À moitié plié, tenu comme un livre",
                BookTrigger.UNFOLDED to "Déplié, à plat ou à moitié plié",
                BookTrigger.WIDE to "Sur tout écran large (tablette comprise)",
            ),
            s.bookTrigger,
        ) { v -> update { it.copy(bookTrigger = v) } }
        if (s.bookTrigger != BookTrigger.NEVER) {
            SegmentRow(
                "Mode livre : affichage",
                if (s.bookStyle == BookStyle.SPLIT) {
                    "Deux onglets côte à côte, un de chaque côté de la charnière ; touchez une page pour lui donner la barre d'adresse"
                } else {
                    "Les onglets d'un côté, la page de l'autre, rien sous la charnière"
                },
                listOf(BookStyle.TABS to "Onglets et page", BookStyle.SPLIT to "Deux pages"),
                s.bookStyle,
            ) { v -> update { it.copy(bookStyle = v) } }
            if (s.bookStyle == BookStyle.TABS) {
                // Même réglage que la colonne d'onglets de l'écran déplié.
                val prefs = s.layout(wide = true)
                SegmentRow("Mode livre : onglets", options = listOf(Side.LEFT to "À gauche", Side.RIGHT to "À droite"), selected = prefs.tabsSide) { v ->
                    update { if (it.wideOwnLayout) it.copy(wide = it.wide.copy(tabsSide = v)) else it.copy(narrow = it.narrow.copy(tabsSide = v)) }
                }
            }
        }
    }
    Group("Défilement") {
        SwitchRow("Masquer les barres en défilant", "Plus de place pour la page ; elles reviennent en remontant", s.hideBarsOnScroll) { v -> update { it.copy(hideBarsOnScroll = v) } }
    }
    AdvancedGroup {
        SwitchRow(
            "Clavier sur la barre d'adresse",
            "Un nouvel onglet ouvert met directement le clavier dans la barre d'adresse",
            s.focusAddressOnNewTab,
        ) { v -> update { it.copy(focusAddressOnNewTab = v) } }
        SwitchRow(
            "Glisser pour changer d'onglet",
            "Glisser sur la barre d'adresse vers la gauche ou la droite ouvre l'onglet voisin",
            s.swipeTabs,
        ) { v -> update { it.copy(swipeTabs = v) } }
        SwitchRow(
            "Glisser vers le haut pour fermer l'onglet",
            "Glisser vers le haut sur le bouton des onglets ferme l'onglet affiché",
            s.swipeUpCloseTab,
        ) { v -> update { it.copy(swipeUpCloseTab = v) } }
        SwitchRow(
            "Menu des liens à l'endroit du doigt",
            "Appui long sur un lien ou une image : menu contextuel là où le doigt s'est posé, plutôt que par le bas",
            s.linkMenuAtFinger,
        ) { v -> update { it.copy(linkMenuAtFinger = v) } }
        SwitchRow(
            "Appui long sur les onglets",
            "Menu de l'onglet : afficher à côté, grouper, fermer ; et menu des groupes",
            s.tabLongPress,
        ) { v -> update { it.copy(tabLongPress = v) } }
        SwitchRow(
            "Deux onglets côte à côte",
            "Écran large : « Afficher à côté » partage la page entre deux onglets",
            s.splitView,
        ) { v -> update { it.copy(splitView = v) } }
        SwitchRow(
            "Les onglets ouverts depuis un groupe y entrent",
            "Un lien ouvert depuis un onglet groupé rejoint son groupe",
            s.groupNewTabs,
        ) { v -> update { it.copy(groupNewTabs = v) } }
        SwitchRow(
            "Mode table : commandes du média",
            "Lecture, ±10 secondes, position, vitesse et son de la vidéo ou de la musique de la page",
            s.tabletopMedia,
            enabled = s.tabletop && s.tabletopStyle == TabletopStyle.REMOTE,
        ) { v -> update { it.copy(tabletopMedia = v) } }
        SwitchRow(
            "Mode table : boutons d'action",
            "Précédente, suivante, recharger, faire défiler la page, rechercher dans la page",
            s.tabletopActions,
            enabled = s.tabletop && s.tabletopStyle == TabletopStyle.REMOTE,
        ) { v -> update { it.copy(tabletopActions = v) } }
    }
}

/** Navigateurs que TitanFox peut annoncer (mêmes préréglages que sur ordinateur). */
private val USER_AGENT_CHOICES = listOf(
    "chrome" to "Chrome",
    "edge" to "Edge",
    "firefox" to "Firefox",
    "safari" to "Safari (iPhone)",
    "engine" to "Moteur (sans retouche)",
    "custom" to "Personnalisé",
)

/** Choix de la lecture automatique. */
private val AFTER_CLOSE_CHOICES = listOf(
    AfterClose.AUTO to "La page qui l'avait ouvert, sinon le suivant",
    AfterClose.LAST_USED to "Le dernier utilisé",
    AfterClose.LEFT to "Celui d'avant",
    AfterClose.RIGHT to "Celui d'après",
)

private val AUTOPLAY_CHOICES = listOf(
    Autoplay.MUTED to "Sans son seulement (aperçus des vidéos, comme Chrome)",
    Autoplay.ALWAYS to "Toujours, même avec le son",
    Autoplay.NEVER to "Jamais sans toucher la page",
)

/**
 * Navigation privée : réglages propres aux onglets privés, ou les mêmes
 * que la navigation classique.
 */
@Composable
private fun PrivateSection(s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    val p = s.privateSettings
    fun private(change: (PrivatePrefs) -> PrivatePrefs) = update { it.copy(privateSettings = change(it.privateSettings)) }
    Group(null) {
        SwitchRow(
            "Réglages propres à la navigation privée",
            if (s.privateOwnSettings) "Les onglets privés suivent les réglages ci-dessous"
            else "Les onglets privés suivent les réglages de la navigation classique, sans suggestions de recherche",
            s.privateOwnSettings,
        ) { v -> update { it.copy(privateOwnSettings = v) } }
    }
    if (s.privateOwnSettings) {
        Group("Recherche") {
            ChoiceRow("Moteur de recherche", SEARCH_ENGINES.map { it.id to it.name }, p.searchEngine) { v -> private { it.copy(searchEngine = v) } }
            SwitchRow("Suggestions de recherche", "Le moteur reçoit ce que vous tapez dans les onglets privés", p.searchSuggestions) { v -> private { it.copy(searchSuggestions = v) } }
        }
        Group("Pages") {
            SwitchRow("Bloquer les publicités et les traqueurs", "Mêmes listes et mêmes sites sans blocage que la navigation classique", p.adblockEnabled) { v -> private { it.copy(adblockEnabled = v) } }
            SwitchRow("Mode sombre des pages", "Mêmes algorithme et réglages que la navigation classique", p.darkPages) { v -> private { it.copy(darkPages = v) } }
            SwitchRow("Cookies tiers", "Utiles à certaines connexions intégrées ; aussi au pistage publicitaire", p.thirdPartyCookies) { v -> private { it.copy(thirdPartyCookies = v) } }
            ChoiceRow("Lecture automatique des vidéos", AUTOPLAY_CHOICES, p.autoplay) { v -> private { it.copy(autoplay = v) } }
        }
    }
}

/** Réglages avancés, repliés par défaut. */
@Composable
fun AdvancedGroup(title: String = "Avancé", content: @Composable ColumnScope.() -> Unit) {
    var open by androidx.compose.runtime.saveable.rememberSaveable { mutableStateOf(false) }
    Surface(Modifier.padding(start = 16.dp, end = 16.dp, top = 20.dp).fillMaxWidth(), shape = RoundedCornerShape(20.dp), color = MaterialTheme.colorScheme.surfaceContainerLow) {
        Column {
            Row(
                Modifier.fillMaxWidth().clickable { open = !open }.padding(horizontal = 16.dp, vertical = 14.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TfIcon(R.drawable.ic_tune, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
                Spacer(Modifier.width(16.dp))
                Text(title, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
                TfIcon(if (open) R.drawable.ic_expand_less else R.drawable.ic_expand_more, if (open) "Replier" else "Déplier", tint = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            androidx.compose.animation.AnimatedVisibility(open) {
                Column(Modifier.padding(bottom = 4.dp), content = content)
            }
        }
    }
}

@Composable
private fun SearchSection(s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    Group(null) {
        ChoiceRow("Moteur de recherche", SEARCH_ENGINES.map { it.id to it.name }, s.searchEngine) { v -> update { it.copy(searchEngine = v) } }
        SwitchRow("Suggestions de recherche", "Le moteur reçoit ce que vous tapez dans la barre d'adresse", s.searchSuggestions) { v -> update { it.copy(searchSuggestions = v) } }
    }
}

@Composable
private fun PrivacySection(model: AppModel, s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    val context = LocalContext.current
    var confirm by remember { mutableStateOf(false) }
    val roles = context.getSystemService(RoleManager::class.java)
    var isDefault by remember { mutableStateOf(roles?.isRoleHeld(RoleManager.ROLE_BROWSER) == true) }
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        isDefault = roles?.isRoleHeld(RoleManager.ROLE_BROWSER) == true
    }
    Group("Navigateur par défaut") {
        if (isDefault) {
            ActionRow("TitanFox est votre navigateur par défaut", icon = R.drawable.ic_check_circle) {}
        } else {
            ActionRow("Définir comme navigateur par défaut", "Les liens des autres applications s'ouvriront dans TitanFox", R.drawable.ic_public) {
                roles?.takeIf { it.isRoleAvailable(RoleManager.ROLE_BROWSER) }?.let { launcher.launch(it.createRequestRoleIntent(RoleManager.ROLE_BROWSER)) }
            }
        }
        ActionRow(
            "Applications par défaut d'Android",
            "Fichiers (pages, images, vidéos…) : dans « Ouvrir avec », choisissez TitanFox puis « Toujours »",
            R.drawable.ic_apps,
        ) {
            runCatching { context.startActivity(android.content.Intent(android.provider.Settings.ACTION_MANAGE_DEFAULT_APPS_SETTINGS)) }
        }
    }
    Group("Cookies") {
        SwitchRow("Cookies tiers", "Utiles à certaines connexions intégrées ; aussi au pistage publicitaire", s.thirdPartyCookies) { v ->
            update { it.copy(thirdPartyCookies = v) }
        }
        SwitchRow("Rouvrir les onglets au démarrage", checked = s.restoreSession) { v -> update { it.copy(restoreSession = v) } }
    }
    Group("Médias") {
        ChoiceRow("Après la fermeture d'un onglet, afficher", AFTER_CLOSE_CHOICES, s.afterClose) { v -> update { it.copy(afterClose = v) } }
        ChoiceRow("Lecture automatique des vidéos", AUTOPLAY_CHOICES, s.autoplay) { v -> update { it.copy(autoplay = v) } }
    }
    Group("Paiements") {
        SwitchRow(
            "Paiements sur le Web",
            "Un site peut proposer Google Pay ou une autre application de paiement installée (Payment Request)",
            s.webPayments,
        ) { v -> update { it.copy(webPayments = v) } }
    }
    Group("Navigateur annoncé aux sites") {
        ChoiceRow("Les sites voient", USER_AGENT_CHOICES, s.userAgent) { v -> update { it.copy(userAgent = v) } }
        Text(
            when (s.userAgent) {
                "chrome" -> "Chrome pour Android, le navigateur le plus répandu : le mieux accepté (connexions, sites « réservés à Chrome »)."
                "engine" -> "La WebView d'Android telle quelle : certains sites refusent alors la connexion (« navigateur non sécurisé »)."
                "custom" -> "Agent utilisateur complet, envoyé tel quel ; vide : celui de la WebView."
                else -> "Certains sites servent alors des pages prévues pour ce navigateur, qui peuvent moins bien s'afficher."
            } + " Pris en compte au prochain chargement des pages.",
            Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (s.userAgent == "custom") {
            var text by remember { mutableStateOf(s.customUserAgent) }
            OutlinedTextField(
                value = text,
                onValueChange = { value ->
                    text = value
                    update { it.copy(customUserAgent = value.trim()) }
                },
                modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp),
                label = { Text("Agent utilisateur") },
                placeholder = { Text("Mozilla/5.0 (…) …") },
                singleLine = true,
            )
        }
    }
    Group("Données") {
        ActionRow("Effacer les cookies et les données des sites", "Vous serez déconnecté de la plupart des sites", R.drawable.ic_delete, MaterialTheme.colorScheme.error) { confirm = true }
    }
    if (confirm) {
        AlertDialog(
            onDismissRequest = { confirm = false },
            title = { Text("Effacer les données des sites ?") },
            text = { Text("Cookies, stockage local et cache de tous les sites. L'historique et les favoris sont gardés.") },
            confirmButton = {
                TextButton(onClick = {
                    confirm = false
                    CookieManager.getInstance().removeAllCookies(null)
                    WebStorage.getInstance().deleteAllData()
                    model.browser.tabs.firstNotNullOfOrNull { it.webView }?.clearCache(true)
                    model.optimizer?.clearCache()
                    model.browser.messages.tryEmit("Données des sites effacées.")
                }) { Text("Effacer") }
            },
            dismissButton = { TextButton(onClick = { confirm = false }) { Text("Annuler") } },
        )
    }
}

/** Optimisation réseau : interrupteur, niveau, état et économies. */
@Composable
private fun OptimizeGroup(model: AppModel, s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit, onSection: (String) -> Unit) {
    val sync by model.sync.state.collectAsState()
    Group("Optimisation réseau") {
        SwitchRow(
            "Activer l'optimisation réseau",
            "Connexion lente ou forfait limité : votre serveur de synchronisation réduit les images avant de vous les envoyer",
            s.optimize,
        ) { v -> update { it.copy(optimize = v) } }
        if (s.optimize) {
            SegmentRow(
                "Niveau",
                if (s.optimizeLevel == OptimizeLevel.MAXIMUM) "Le moins de données : images nettement compressées, réduites à 1 280 pixels de large"
                else "Images compressées, dimensions gardées",
                listOf(OptimizeLevel.BALANCED to "Équilibré", OptimizeLevel.MAXIMUM to "Maximum"),
                s.optimizeLevel,
            ) { v -> update { it.copy(optimizeLevel = v) } }
            val optimizer = model.optimizer
            val state = optimizer?.state?.collectAsState()?.value ?: NetworkOptimizer.State()
            // Un arrêt se termine tout seul : l'état est relu tant que la page est affichée.
            LaunchedEffect(optimizer) {
                while (optimizer != null) {
                    withContext(Dispatchers.Default) { optimizer.refresh() }
                    delay(2_000)
                }
            }
            val error = MaterialTheme.colorScheme.error
            when {
                !sync.signedIn || state.trouble == OptimizeTrouble.SIGNED_OUT -> ActionRow(
                    "Se connecter à un serveur de synchronisation",
                    "Les images sont chargées en direct : aucun serveur ne les réduit",
                    R.drawable.ic_cloud,
                    error,
                ) { onSection("sync") }
                state.trouble == OptimizeTrouble.UNSUPPORTED -> ActionRow("Serveur trop ancien", "Images chargées en direct. Mettez à jour votre serveur TitanFox (0.5.23 ou plus récent).", R.drawable.ic_error, error) {}
                state.trouble == OptimizeTrouble.DISABLED -> ActionRow("Coupée par l'administrateur du serveur", "Images chargées en direct", R.drawable.ic_error, error) {}
                state.trouble == OptimizeTrouble.QUOTA -> ActionRow("Volume du jour atteint sur le serveur", "Images chargées en direct ; nouvel essai dans une heure", R.drawable.ic_error, error) {}
                state.trouble == OptimizeTrouble.UNREACHABLE -> ActionRow("Serveur injoignable", "Images chargées en direct ; nouvel essai dans une minute", R.drawable.ic_wifi_off, error) {}
                else -> ActionRow("Active", "Images réduites par ${sync.server.substringAfter("://")}", R.drawable.ic_check_circle) {}
            }
            ActionRow(
                "Données économisées : ${bytes(state.saved)}",
                if (state.original > 0) "${bytes(state.received)} reçus au lieu de ${bytes(state.original)}" else "Le total s'affichera après quelques pages",
                R.drawable.ic_download,
            ) {}
        }
        Text(
            "Le serveur voit l'adresse des images demandées, jamais vos cookies. Les onglets privés et votre réseau local n'y passent pas.",
            Modifier.padding(horizontal = 16.dp, vertical = 8.dp),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

@Composable
private fun PerformanceSection(model: AppModel, s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    Group("Onglets en arrière-plan") {
        ChoiceRow("Mise en veille après", SLEEP_CHOICES, s.sleepBackgroundAfter) { v -> update { it.copy(sleepBackgroundAfter = v) } }
        Text(
            "Toutes les pages d'Android partagent un même fil de rendu : une page lourde laissée active ralentit celle que vous " +
                "regardez. Un onglet endormi garde son historique et se recharge quand vous y revenez.",
            Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        SwitchRow(
            "Économie de mémoire automatique",
            if (model.browser.memorySaver) {
                "Active maintenant (économie d'énergie) : un seul onglet en arrière-plan reste actif, mise en veille après 30 secondes."
            } else {
                "Quand Android est en économie d'énergie : un seul onglet en arrière-plan reste actif, mise en veille après 30 secondes."
            },
            s.memorySaverAuto,
        ) { v -> update { it.copy(memorySaverAuto = v) } }
    }
    AdvancedGroup {
        ChoiceRow("Onglets gardés actifs en arrière-plan", LIVE_PAGES_CHOICES, s.backgroundLivePages) { v -> update { it.copy(backgroundLivePages = v) } }
        SwitchRow(
            "Garder éveillés les onglets qui jouent du son",
            "Musique ou vidéo en cours : l'onglet ne s'endort pas (sauf en mémoire basse)",
            s.keepPlayingTabsAwake,
        ) { v -> update { it.copy(keepPlayingTabsAwake = v) } }
    }
}

/** Délais de mise en veille des onglets en arrière-plan, en secondes. */
private val SLEEP_CHOICES = listOf(
    30 to "30 secondes",
    120 to "2 minutes (recommandé)",
    300 to "5 minutes",
    600 to "10 minutes",
    0 to "Jamais",
)

/** Onglets en arrière-plan gardés actifs. */
private val LIVE_PAGES_CHOICES = listOf(
    0 to "Aucun : seul l'onglet affiché",
    1 to "1",
    2 to "2 (recommandé)",
    3 to "3",
    5 to "5 (plus de mémoire, moins fluide)",
)

@Composable
private fun UpdatesSection(model: AppModel, s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    val state by model.updater.state.collectAsState()
    Group(null) {
        SwitchRow("Rechercher automatiquement", "Au démarrage puis régulièrement ; la nouvelle version se télécharge seule", s.updateCheck) { v ->
            update { it.copy(updateCheck = v) }
        }
        ChoiceRow("Fréquence", listOf(1 to "Toutes les heures", 3 to "Toutes les 3 heures", 6 to "Toutes les 6 heures", 12 to "Toutes les 12 heures", 24 to "Une fois par jour"), s.updateHours) { v ->
            update { it.copy(updateHours = v) }
            model.updater.start()
        }
    }
    Group("Version ${model.updater.currentVersion}") {
        val status = when (val st = state) {
            Updater.State.Idle -> null
            Updater.State.Checking -> "Recherche en cours…"
            Updater.State.UpToDate -> "TitanFox est à jour."
            is Updater.State.Available -> "Version ${st.release.version} disponible."
            is Updater.State.Downloading -> "Téléchargement de la version ${st.release.version} : ${(st.progress * 100).toInt()} %"
            is Updater.State.Ready -> "Version ${st.release.version} prête à installer."
            is Updater.State.Failed -> st.message
        }
        ActionRow("Rechercher une mise à jour", status, R.drawable.ic_refresh) { model.updater.check(manual = true) }
        if (state is Updater.State.Ready) ActionRow("Installer la mise à jour", icon = R.drawable.ic_download, color = MaterialTheme.colorScheme.primary) { model.updater.install() }
        if (state is Updater.State.Available || state is Updater.State.Ready || state is Updater.State.Downloading) {
            ActionRow("Voir les nouveautés", icon = R.drawable.ic_new_releases) { model.updater.showToast() }
        }
    }
}

@Composable
private fun AboutSection(model: AppModel) {
    val context = LocalContext.current
    Group(null) {
        ActionRow("TitanFox ${model.updater.currentVersion}", "Le navigateur TitanFox pour Android : moteur WebView d'Android, même synchronisation que sur ordinateur", R.drawable.ic_info) {}
        ActionRow("Code source et versions", "github.com/loicdelaunay/TitanBrowser", R.drawable.ic_code) {
            context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/loicdelaunay/TitanBrowser")).setPackage(context.packageName))
        }
        ActionRow("Licence", "Mozilla Public License 2.0", R.drawable.ic_description) {}
    }
}

/** Autorisations mémorisées, par site (synchronisées avec l'ordinateur). */
@Composable
private fun PermissionsSection(model: AppModel) {
    val scope = rememberCoroutineScope()
    var revision by remember { mutableIntStateOf(0) }
    var all by remember { mutableStateOf(emptyList<uniffi.titanfox_core_ffi.SitePermissionRecord>()) }
    LaunchedEffect(revision) { all = model.library.permissions() }
    val labels = mapOf("camera" to "Caméra", "microphone" to "Micro", "geolocation" to "Position", "notifications" to "Notifications")
    Group(null) {
        Text(
            "Ce que vous avez répondu aux sites (« Mémoriser pour ce site »). Désactiver bloque, « Oublier » fait redemander. " +
                "Les notifications d'un site n'arrivent que tant que son onglet est ouvert et que TitanFox tourne : Android l'arrête quelque " +
                "temps après que vous l'avez quitté.",
            Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
            style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
    if (all.isEmpty()) {
        Group(null) {
            Text("Aucune autorisation mémorisée.", Modifier.padding(16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        return
    }
    all.groupBy { it.origin }.forEach { (origin, decisions) ->
        Group(android.net.Uri.parse(origin).host ?: origin) {
            decisions.forEach { decision ->
                Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp, top = 4.dp, bottom = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text(labels[decision.kind] ?: decision.kind, style = MaterialTheme.typography.bodyLarge)
                        Text(if (decision.allow) "Autorisé" else "Bloqué", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    Switch(checked = decision.allow, onCheckedChange = { allow ->
                        scope.launch {
                            model.library.setPermission(decision.origin, decision.kind, allow)
                            model.browser.notifications.refresh()
                            revision++
                        }
                    })
                    TextButton(onClick = {
                        scope.launch {
                            model.library.removePermission(decision.origin, decision.kind)
                            model.browser.notifications.refresh()
                            revision++
                        }
                    }) { Text("Oublier") }
                }
            }
        }
    }
}

/** Téléchargements : segments, téléchargements simultanés, dossier. */
@Composable
private fun DownloadsSection(model: AppModel, s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    Group(null) {
        SwitchRow(
            "Toujours demander où enregistrer",
            "Nom et dossier choisis pour chaque fichier ; sinon, il va dans le dossier ci-dessous",
            s.downloadAsk,
        ) { v -> update { it.copy(downloadAsk = v) } }
        ChoiceRow("Dossier des téléchargements", io.github.loicdelaunay.titanfox.download.DownloadCenter.FOLDERS, s.downloadFolder) { v ->
            update { it.copy(downloadFolder = v) }
        }
        SegmentRow(
            "Segments par fichier",
            "Un fichier est téléchargé en plusieurs morceaux à la fois, quand le serveur le permet ; reprise après une coupure",
            listOf(1 to "1", 4 to "4", 8 to "8", 16 to "16"),
            s.downloadSegments,
        ) { v -> update { it.copy(downloadSegments = v) } }
        SegmentRow(
            "Téléchargements simultanés",
            "Les suivants attendent leur tour",
            listOf(1 to "1", 2 to "2", 3 to "3", 5 to "5"),
            s.downloadConcurrent,
        ) { v -> update { it.copy(downloadConcurrent = v) } }
        model.downloads?.folder?.let { folder ->
            Text(
                "Emplacement : ${folder.path.substringAfter("/emulated/0/")}",
                Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
                style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Text(
            "Torrents : liens magnet et fichiers .torrent, ouverts depuis une page ou une autre application. Les fichiers terminés restent partagés tant que TitanFox les garde dans sa liste.",
            Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
            style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
    }
}

/** Mode lecture : apparence et sites ouverts toujours en lecture. */
@Composable
private fun ReaderSection(s: AppSettings, update: ((AppSettings) -> AppSettings) -> Unit) {
    Group(null) {
        Text(
            "Sur un article, le bouton de lecture de la barre d'adresse l'affiche sans publicité ni menu ; « Aa » règle l'apparence.",
            Modifier.padding(horizontal = 16.dp, vertical = 12.dp),
            style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        ReaderOptions(s, update)
    }
    Group("Sites ouverts en mode lecture") {
        if (s.readerSites.isEmpty()) {
            Text("Aucun. Dans un article, « Aa » puis « Toujours ouvrir ce site en mode lecture ».", Modifier.padding(16.dp), color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        s.readerSites.forEach { host ->
            Row(Modifier.fillMaxWidth().padding(start = 16.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                Text(host, Modifier.weight(1f), style = MaterialTheme.typography.bodyLarge)
                TextButton(onClick = { update { it.copy(readerSites = it.readerSites - host) } }) { Text("Retirer") }
            }
        }
    }
}

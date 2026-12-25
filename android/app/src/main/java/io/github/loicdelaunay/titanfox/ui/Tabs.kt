package io.github.loicdelaunay.titanfox.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.BarPosition
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.Browser
import io.github.loicdelaunay.titanfox.browser.Tab
import io.github.loicdelaunay.titanfox.browser.TabGroup
import io.github.loicdelaunay.titanfox.theme.siteColor
import io.github.loicdelaunay.titanfox.theme.tintedTab

/** Élément de la barre ou de la colonne d'onglets : l'étiquette d'un groupe, ou un onglet. */
private sealed interface TabEntry {
    val key: Any

    class GroupItem(val group: TabGroup, val count: Int) : TabEntry {
        override val key: Any get() = "groupe-${group.id}"
    }

    class TabItem(val tab: Tab, val group: TabGroup?) : TabEntry {
        override val key: Any get() = tab.id
    }
}

/**
 * Onglets dans l'ordre, chaque groupe précédé de son étiquette ; un groupe
 * replié ne montre plus que l'onglet actif s'il en fait partie.
 */
private fun tabEntries(browser: Browser, tabs: List<Tab>, activeId: Long?): List<TabEntry> {
    val entries = mutableListOf<TabEntry>()
    var current: Long? = null
    for (tab in tabs) {
        val group = browser.group(tab.groupId)
        if (group != null && group.id != current) entries += TabEntry.GroupItem(group, tabs.count { it.groupId == group.id })
        current = group?.id
        if (group == null || !group.collapsed || tab.id == activeId) entries += TabEntry.TabItem(tab, group)
    }
    return entries
}

/**
 * Barre d'onglets horizontale (écran large) : l'onglet actif a la couleur
 * de la barre d'outils et s'y rattache ; les autres sont des pastilles
 * teintées de la couleur de leur site (style « teinte unie » de l'ordinateur).
 * Le titre reste à la même place, actif ou non. Les groupes ont leur
 * étiquette (toucher : replier) et un filet de leur couleur.
 * `attached` faux : barre posée à côté de la barre d'adresse (à portée de pouce).
 */
@Composable
fun TabStrip(
    model: AppModel,
    ui: UiState,
    colors: FrameColors,
    position: BarPosition,
    modifier: Modifier = Modifier,
    attached: Boolean = true,
) {
    val browser = model.browser
    val settings by model.settings.settings.collectAsState()
    val active = browser.active
    val tabs = browser.tabs.filter { it.incognito == (active?.incognito == true) }
    val entries = tabEntries(browser, tabs, active?.id)
    val state = rememberLazyListState()
    LaunchedEffect(active?.id) {
        // L'élément d'avant reste visible (onglet précédent, ou étiquette du groupe).
        val index = entries.indexOfFirst { it is TabEntry.TabItem && it.tab.id == active?.id }
        if (index >= 0) state.animateScrollToItem((index - 1).coerceAtLeast(0))
    }
    val top = position == BarPosition.TOP
    val longPress = longPressEnabled(model)
    val align = when {
        !attached -> Alignment.CenterVertically
        top -> Alignment.Bottom
        else -> Alignment.Top
    }
    Row(
        modifier.fillMaxWidth().height(if (attached) 44.dp else 56.dp).background(if (attached) colors.strip else colors.frame),
        verticalAlignment = align,
    ) {
        LazyRow(Modifier.weight(1f).fillMaxHeight(), state = state, contentPadding = PaddingValues(horizontal = 6.dp), verticalAlignment = align) {
            items(entries, key = { it.key }) { entry ->
                when (entry) {
                    is TabEntry.GroupItem -> StripGroupChip(model, ui, entry.group, entry.count, colors, longPress)
                    is TabEntry.TabItem -> StripTab(
                        model, ui, entry.tab, entry.group, entry.tab.id == active?.id, colors, settings, top, attached, longPress,
                    )
                }
            }
        }
        CompositionLocalProvider(LocalContentColor provides colors.onFrameVariant) {
            TfIconButton(R.drawable.ic_add, "Nouvel onglet", { browser.newTab(incognito = active?.incognito == true) }, Modifier.align(Alignment.CenterVertically))
        }
    }
}

/** Étiquette d'un groupe dans la barre d'onglets : toucher pour replier, appui long pour son menu. */
@Composable
private fun StripGroupChip(model: AppModel, ui: UiState, group: TabGroup, count: Int, colors: FrameColors, longPress: Boolean) {
    var menu by remember { mutableStateOf(false) }
    val swatch = groupSwatch(group.color)
    Box(Modifier.fillMaxHeight().padding(horizontal = 3.dp), contentAlignment = Alignment.Center) {
        Row(
            Modifier.height(28.dp).widthIn(max = 160.dp).clip(RoundedCornerShape(8.dp)).background(swatch.copy(alpha = 0.28f))
                .tabClicks({ model.browser.toggleCollapsed(group) }, if (longPress) ({ menu = true }) else null)
                .padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            GroupDot(group.color, 10.dp)
            Spacer(Modifier.width(6.dp))
            Text(
                groupLabel(group, count), maxLines = 1, overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.labelLarge, color = colors.onFrame,
            )
            if (group.collapsed) {
                Spacer(Modifier.width(4.dp))
                Text("$count", style = MaterialTheme.typography.labelSmall, color = colors.onFrameVariant)
            }
        }
        GroupMenu(model, ui, group, menu) { menu = false }
    }
}

@Composable
private fun StripTab(
    model: AppModel,
    ui: UiState,
    tab: Tab,
    group: TabGroup?,
    selected: Boolean,
    colors: FrameColors,
    settings: AppSettings,
    top: Boolean,
    attached: Boolean,
    longPress: Boolean,
) {
    val browser = model.browser
    var menu by remember { mutableStateOf(false) }
    val site = if (settings.tabThemeColor && !colors.incognito) siteColor(tab.themeColor) else null
    // Onglet actif : 40 de haut, rattaché à la barre d'outils ; les autres : pastilles de 32.
    val joined = selected && attached
    val shape = when {
        !joined -> RoundedCornerShape(10.dp)
        top -> RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp)
        else -> RoundedCornerShape(bottomStart = 12.dp, bottomEnd = 12.dp)
    }
    val background = when {
        selected && attached -> colors.frame
        selected -> colors.field
        site != null -> tintedTab(colors.strip, site)
        else -> Color.Transparent
    }
    val gap = (40.dp - 32.dp) / 2
    val cell = if (attached) 44.dp else 56.dp
    Box(
        Modifier.width(196.dp).height(cell).padding(horizontal = 2.dp),
        contentAlignment = when {
            !attached -> Alignment.Center
            top -> Alignment.BottomCenter
            else -> Alignment.TopCenter
        },
    ) {
        // Filet du groupe, sur le bord extérieur de la barre.
        if (group != null) {
            Box(
                Modifier.fillMaxWidth().height(3.dp).align(if (top && attached) Alignment.TopCenter else Alignment.BottomCenter)
                    .clip(RoundedCornerShape(2.dp)).background(groupSwatch(group.color)),
            )
        }
        Box(
            Modifier
                .fillMaxWidth()
                .height(if (joined) 40.dp else 32.dp)
                .then(if (!joined && attached) Modifier.padding(if (top) PaddingValues(bottom = gap) else PaddingValues(top = gap)) else Modifier)
                .clip(shape)
                .background(background)
                .tabClicks({ browser.select(tab) }, if (longPress) ({ menu = true }) else null),
        )
        // Contenu posé à hauteur fixe, que l'onglet soit actif ou non.
        Row(
            Modifier.fillMaxWidth().height(40.dp).padding(start = 12.dp, end = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            TabIcon(tab, 16.dp)
            Spacer(Modifier.width(8.dp))
            Text(
                tab.displayTitle, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis,
                style = MaterialTheme.typography.labelLarge,
                color = if (selected) colors.onFrame else colors.onFrameVariant,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            )
            CompositionLocalProvider(LocalContentColor provides colors.onFrameVariant) {
                IconButton(onClick = { browser.close(tab) }, modifier = Modifier.size(32.dp)) { TfIcon(R.drawable.ic_close, "Fermer l'onglet", size = 16.dp) }
            }
        }
        TabMenu(model, ui, tab, menu) { menu = false }
    }
}

@Composable
private fun TabIcon(tab: Tab, size: Dp) {
    if (tab.loading && !tab.isNewTab) {
        CircularProgressIndicator(Modifier.size(size), strokeWidth = 2.dp)
    } else if (tab.isNewTab) {
        TfIcon(R.drawable.ic_add, null, size = size, tint = LocalContentColor.current)
    } else {
        SiteIcon(tab.favicon, tab.host, size = size)
    }
}

/**
 * Colonne d'onglets sur le côté (onglets verticaux de l'ordinateur), avec
 * les groupes (en-tête : toucher pour replier, appui long pour son menu).
 * Avec `onPick`, elle sert à choisir un onglet (mode livre à deux pages) :
 * l'onglet actif n'y figure pas, les groupes non plus.
 */
@Composable
fun TabRail(
    model: AppModel,
    colors: FrameColors,
    modifier: Modifier = Modifier,
    ui: UiState? = null,
    onPick: ((Tab) -> Unit)? = null,
    onNewTab: (() -> Unit)? = null,
) {
    val browser = model.browser
    val settings by model.settings.settings.collectAsState()
    val active = browser.active
    val tabs = browser.tabs.filter { it.incognito == (active?.incognito == true) && (onPick == null || it.id != active?.id) }
    val entries = if (onPick == null) tabEntries(browser, tabs, active?.id) else tabs.map { TabEntry.TabItem(it, null) }
    val longPress = longPressEnabled(model) && onPick == null && ui != null
    Column(modifier.width(248.dp).fillMaxHeight().background(colors.strip)) {
        CompositionLocalProvider(LocalContentColor provides colors.onFrame) {
            Row(
                Modifier.fillMaxWidth().clickable { onNewTab?.invoke() ?: browser.newTab(incognito = active?.incognito == true) }.padding(horizontal = 16.dp, vertical = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TfIcon(R.drawable.ic_add, null, size = 20.dp)
                Spacer(Modifier.width(12.dp))
                Text("Nouvel onglet", style = MaterialTheme.typography.labelLarge)
            }
        }
        LazyColumn(Modifier.weight(1f), contentPadding = PaddingValues(horizontal = 8.dp, vertical = 4.dp)) {
            items(entries, key = { it.key }) { entry ->
                when (entry) {
                    is TabEntry.GroupItem -> RailGroupHeader(model, ui, entry.group, entry.count, colors, longPress)
                    is TabEntry.TabItem -> RailTab(model, ui, entry.tab, entry.group, entry.tab.id == active?.id, colors, settings, longPress, onPick)
                }
            }
        }
    }
}

@Composable
private fun RailGroupHeader(model: AppModel, ui: UiState?, group: TabGroup, count: Int, colors: FrameColors, longPress: Boolean) {
    var menu by remember { mutableStateOf(false) }
    Box {
        Row(
            Modifier.fillMaxWidth().padding(top = 6.dp, bottom = 2.dp).height(36.dp).clip(RoundedCornerShape(10.dp))
                .tabClicks({ model.browser.toggleCollapsed(group) }, if (longPress) ({ menu = true }) else null)
                .padding(start = 12.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            GroupDot(group.color, 12.dp)
            Spacer(Modifier.width(10.dp))
            Text(groupLabel(group, count), Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge, color = colors.onFrame, fontWeight = FontWeight.SemiBold)
            CompositionLocalProvider(LocalContentColor provides colors.onFrameVariant) {
                TfIcon(if (group.collapsed) R.drawable.ic_expand_more else R.drawable.ic_expand_less, if (group.collapsed) "Déplier" else "Replier", size = 18.dp)
            }
        }
        if (ui != null) GroupMenu(model, ui, group, menu) { menu = false }
    }
}

@Composable
private fun RailTab(
    model: AppModel,
    ui: UiState?,
    tab: Tab,
    group: TabGroup?,
    selected: Boolean,
    colors: FrameColors,
    settings: AppSettings,
    longPress: Boolean,
    onPick: ((Tab) -> Unit)?,
) {
    val browser = model.browser
    var menu by remember { mutableStateOf(false) }
    val site = if (settings.tabThemeColor && !colors.incognito) siteColor(tab.themeColor) else null
    val background = when {
        selected -> colors.frame
        site != null -> tintedTab(colors.strip, site)
        else -> Color.Transparent
    }
    Box {
        Row(Modifier.fillMaxWidth().padding(vertical = 2.dp).height(40.dp), verticalAlignment = Alignment.CenterVertically) {
            // Filet du groupe, à gauche de ses onglets.
            if (group != null) {
                Box(Modifier.width(3.dp).fillMaxHeight().clip(RoundedCornerShape(2.dp)).background(groupSwatch(group.color)))
                Spacer(Modifier.width(5.dp))
            }
            Row(
                Modifier.weight(1f).fillMaxHeight().clip(RoundedCornerShape(10.dp)).background(background)
                    .tabClicks({ onPick?.invoke(tab) ?: browser.select(tab) }, if (longPress) ({ menu = true }) else null)
                    .padding(start = 12.dp, end = 2.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                CompositionLocalProvider(LocalContentColor provides if (selected) colors.onFrame else colors.onFrameVariant) {
                    TabIcon(tab, 16.dp)
                    Spacer(Modifier.width(10.dp))
                    Text(tab.displayTitle, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge,
                        fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal)
                    IconButton(onClick = { browser.close(tab) }, modifier = Modifier.size(32.dp)) { TfIcon(R.drawable.ic_close, "Fermer l'onglet", size = 16.dp) }
                }
            }
        }
        if (ui != null) TabMenu(model, ui, tab, menu) { menu = false }
    }
}

/** Élément de la grille : un onglet, ou un groupe (une carte, comme Chrome). */
private sealed interface GridEntry {
    val key: Any

    class TabItem(val tab: Tab) : GridEntry {
        override val key: Any get() = tab.id
    }

    class GroupItem(val group: TabGroup, val members: List<Tab>) : GridEntry {
        override val key: Any get() = "groupe-${group.id}"
    }
}

/**
 * Grille des onglets (comme Chrome sur téléphone) : un aperçu par onglet,
 * l'en-tête teinté de la couleur du site ; onglets normaux ou privés.
 * Un groupe est une carte (mosaïque de ses onglets) qui s'ouvre sur ses onglets.
 */
@Composable
fun TabGrid(model: AppModel, ui: UiState, modifier: Modifier = Modifier) {
    val browser = model.browser
    val settings by model.settings.settings.collectAsState()
    val private = ui.privateTabs
    val openGroup = browser.group(ui.openGroupId)
    val tabs = browser.tabs.filter { it.incognito == private && (openGroup == null || it.groupId == openGroup.id) }
    val cs = MaterialTheme.colorScheme
    var menu by remember { mutableStateOf(false) }
    val sync by model.sync.state.collectAsState()
    val longPress = longPressEnabled(model)
    // Groupe fermé entre-temps : retour à tous les onglets.
    LaunchedEffect(openGroup) { if (openGroup == null) ui.openGroupId = null }
    val entries = buildList {
        val seen = mutableSetOf<Long>()
        for (tab in tabs) {
            val group = if (openGroup == null) browser.group(tab.groupId) else null
            when {
                group == null -> add(GridEntry.TabItem(tab))
                seen.add(group.id) -> add(GridEntry.GroupItem(group, tabs.filter { it.groupId == group.id }))
            }
        }
    }
    val select: (Tab) -> Unit = { tab ->
        browser.select(tab)
        ui.openGroupId = null
        ui.screen = null
    }

    Column(modifier.fillMaxSize().background(if (private) Color(0xFF1D1B20) else cs.surfaceContainerLow)) {
        CompositionLocalProvider(LocalContentColor provides if (private) Color(0xFFE6E0E9) else cs.onSurface) {
            if (openGroup != null) {
                GroupGridHeader(model, ui, openGroup, tabs.size)
            } else {
                Row(Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                    TfIconButton(R.drawable.ic_add, "Nouvel onglet", {
                        browser.newTab(incognito = private)
                        ui.screen = null
                    })
                    Spacer(Modifier.weight(1f))
                    if (browser.incognitoSupported) {
                        SingleChoiceSegmentedButtonRow {
                            SegmentedButton(selected = !private, onClick = { ui.privateTabs = false }, shape = SegmentedButtonDefaults.itemShape(0, 2), icon = {}) {
                                Text("${browser.tabs.count { !it.incognito }} onglets")
                            }
                            SegmentedButton(selected = private, onClick = { ui.privateTabs = true }, shape = SegmentedButtonDefaults.itemShape(1, 2), icon = {}) {
                                TfIcon(R.drawable.ic_domino_mask, "Navigation privée", size = 18.dp)
                            }
                        }
                    } else {
                        Text("${tabs.size} onglets", style = MaterialTheme.typography.titleMedium)
                    }
                    Spacer(Modifier.weight(1f))
                    Box {
                        TfIconButton(R.drawable.ic_more_vert, "Menu", { menu = true })
                        TfDropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            DropdownMenuItem(text = { Text("Fermer tous les onglets") }, leadingIcon = { TfIcon(R.drawable.ic_close, null) }, onClick = {
                                menu = false
                                browser.closeAll(private)
                                ui.screen = null
                            })
                            if (browser.canUndoClose) {
                                DropdownMenuItem(text = { Text("Rouvrir l'onglet fermé") }, leadingIcon = { TfIcon(R.drawable.ic_tab, null) }, onClick = {
                                    menu = false
                                    browser.undoClose()
                                })
                            }
                            if (!private && sync.signedIn) {
                                DropdownMenuItem(text = { Text("Enregistrer comme session…") }, leadingIcon = { TfIcon(R.drawable.ic_cloud, null) }, onClick = {
                                    menu = false
                                    ui.saveSessionDialog = true
                                })
                            }
                            DropdownMenuItem(text = { Text("Onglets synchronisés") }, leadingIcon = { TfIcon(R.drawable.ic_cloud, null) }, onClick = {
                                menu = false
                                ui.open(Screen.SYNCED)
                            })
                        }
                    }
                }
            }
        }
        if (tabs.isEmpty()) {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                Text(
                    if (private) "Aucun onglet privé.\nLes pages ouvertes ici ne laissent ni historique ni cookies." else "Aucun onglet ouvert.",
                    color = if (private) Color(0xFFCAC4D0) else cs.onSurfaceVariant,
                    style = MaterialTheme.typography.bodyLarge,
                    textAlign = androidx.compose.ui.text.style.TextAlign.Center,
                    modifier = Modifier.padding(32.dp),
                )
            }
        } else {
            // Ouverte sur l'onglet actif (ou son groupe), un peu sous le haut de l'écran.
            val gridState = rememberLazyGridState()
            LaunchedEffect(openGroup?.id, private) {
                val index = entries.indexOfFirst { entry ->
                    when (entry) {
                        is GridEntry.TabItem -> entry.tab.id == browser.activeId
                        is GridEntry.GroupItem -> entry.members.any { it.id == browser.activeId }
                    }
                }
                if (index > 0) {
                    gridState.scrollToItem(index)
                    gridState.scrollBy(-gridState.layoutInfo.viewportSize.height / 4f)
                }
            }
            LazyVerticalGrid(
                state = gridState,
                columns = GridCells.Adaptive(164.dp),
                contentPadding = PaddingValues(12.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                items(entries, key = { it.key }) { entry ->
                    when (entry) {
                        is GridEntry.TabItem -> TabCard(model, ui, entry.tab, entry.tab.id == browser.activeId, settings, private, longPress, onSelect = { select(entry.tab) })
                        is GridEntry.GroupItem -> GroupCard(
                            model, ui, entry.group, entry.members, entry.members.any { it.id == browser.activeId }, private, longPress,
                            onOpen = { ui.openGroupId = entry.group.id },
                        )
                    }
                }
            }
        }
    }
}

/** En-tête de la grille quand un groupe est ouvert : retour, nom (à modifier), nouvel onglet, menu. */
@Composable
private fun GroupGridHeader(model: AppModel, ui: UiState, group: TabGroup, count: Int) {
    val browser = model.browser
    var menu by remember { mutableStateOf(false) }
    Row(Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
        TfIconButton(R.drawable.ic_arrow_back, "Tous les onglets", { ui.openGroupId = null })
        Row(
            Modifier.weight(1f).clip(RoundedCornerShape(10.dp)).clickable { ui.editGroupId = group.id }.padding(horizontal = 8.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            GroupDot(group.color, 16.dp)
            Spacer(Modifier.width(10.dp))
            Text(groupLabel(group, count), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.titleMedium)
        }
        TfIconButton(R.drawable.ic_add, "Nouvel onglet dans le groupe", {
            val incognito = browser.tabsIn(group).firstOrNull()?.incognito == true
            browser.moveIntoGroup(browser.newTab(incognito = incognito), group)
            ui.openGroupId = null
            ui.screen = null
        })
        Box {
            TfIconButton(R.drawable.ic_more_vert, "Menu du groupe", { menu = true })
            GroupMenu(model, ui, group, menu) { menu = false }
        }
    }
}

@Composable
private fun TabCard(
    model: AppModel,
    ui: UiState,
    tab: Tab,
    selected: Boolean,
    settings: AppSettings,
    private: Boolean,
    longPress: Boolean,
    onSelect: () -> Unit,
) {
    val cs = MaterialTheme.colorScheme
    var menu by remember { mutableStateOf(false) }
    val site = if (settings.tabThemeColor && !private) siteColor(tab.themeColor) else null
    val base = if (private) Color(0xFF2B2930) else cs.surfaceContainerHighest
    val header = tintedTab(base, site)
    val shape = RoundedCornerShape(16.dp)
    Box {
        Column(
            Modifier
                .aspectRatio(0.74f)
                .clip(shape)
                .background(base)
                .border(if (selected) BorderStroke(3.dp, cs.primary) else BorderStroke(0.dp, Color.Transparent), shape)
                .tabClicks(onSelect, if (longPress) ({ menu = true }) else null),
        ) {
            Row(Modifier.fillMaxWidth().background(header).padding(start = 10.dp, end = 0.dp).height(40.dp), verticalAlignment = Alignment.CenterVertically) {
                CompositionLocalProvider(LocalContentColor provides if (private) Color(0xFFE6E0E9) else cs.onSurface) {
                    TabIcon(tab, 16.dp)
                    Spacer(Modifier.width(8.dp))
                    Text(tab.displayTitle, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge)
                    IconButton(onClick = { model.browser.close(tab) }, modifier = Modifier.size(36.dp)) { TfIcon(R.drawable.ic_close, "Fermer l'onglet", size = 18.dp) }
                }
            }
            Box(Modifier.fillMaxSize().background(if (private) Color(0xFF1D1B20) else cs.surface), contentAlignment = Alignment.Center) {
                TabPreview(tab, Modifier.fillMaxSize(), 48.dp)
            }
        }
        TabMenu(model, ui, tab, menu) { menu = false }
    }
}

/** Aperçu d'un onglet : capture de la page, logo (nouvel onglet) ou icône du site. */
@Composable
private fun TabPreview(tab: Tab, modifier: Modifier, iconSize: Dp) {
    Box(modifier, contentAlignment = Alignment.Center) {
        val thumb = tab.thumbnail
        if (thumb != null) {
            val image = remember(thumb) { thumb.asImageBitmap() }
            Image(image, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alignment = Alignment.TopCenter)
        } else if (tab.isNewTab) {
            Image(androidx.compose.ui.res.painterResource(R.drawable.titanfox_logo), null, Modifier.size(iconSize))
        } else {
            SiteIcon(tab.favicon, tab.host, size = iconSize)
        }
    }
}

/** Carte d'un groupe : sa couleur, son nom et une mosaïque de ses quatre premiers onglets. */
@Composable
private fun GroupCard(
    model: AppModel,
    ui: UiState,
    group: TabGroup,
    members: List<Tab>,
    selected: Boolean,
    private: Boolean,
    longPress: Boolean,
    onOpen: () -> Unit,
) {
    val cs = MaterialTheme.colorScheme
    var menu by remember { mutableStateOf(false) }
    val swatch = groupSwatch(group.color)
    val base = if (private) Color(0xFF2B2930) else cs.surfaceContainerHighest
    val shape = RoundedCornerShape(16.dp)
    Box {
        Column(
            Modifier
                .aspectRatio(0.74f)
                .clip(shape)
                .background(base)
                .border(BorderStroke(if (selected) 3.dp else 2.dp, if (selected) cs.primary else swatch), shape)
                .tabClicks(onOpen, if (longPress) ({ menu = true }) else null),
        ) {
            Row(Modifier.fillMaxWidth().background(swatch.copy(alpha = 0.3f)).padding(horizontal = 12.dp).height(40.dp), verticalAlignment = Alignment.CenterVertically) {
                GroupDot(group.color, 12.dp)
                Spacer(Modifier.width(8.dp))
                Text(groupLabel(group, members.size), Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge, fontWeight = FontWeight.SemiBold)
                Text("${members.size}", style = MaterialTheme.typography.labelMedium, color = cs.onSurfaceVariant)
            }
            Column(Modifier.fillMaxSize().padding(6.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                for (row in 0..1) {
                    Row(Modifier.weight(1f).fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        for (column in 0..1) {
                            val tab = members.getOrNull(row * 2 + column)
                            Box(Modifier.weight(1f).fillMaxHeight().clip(RoundedCornerShape(10.dp)).background(if (private) Color(0xFF1D1B20) else cs.surface)) {
                                if (tab != null) TabPreview(tab, Modifier.fillMaxSize(), 24.dp)
                            }
                        }
                    }
                }
            }
        }
        GroupMenu(model, ui, group, menu) { menu = false }
    }
}

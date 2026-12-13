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
import io.github.loicdelaunay.titanfox.browser.Tab
import io.github.loicdelaunay.titanfox.theme.siteColor
import io.github.loicdelaunay.titanfox.theme.tintedTab

/**
 * Barre d'onglets horizontale (écran large) : l'onglet actif a la couleur
 * de la barre d'outils et s'y rattache ; les autres sont des pastilles
 * teintées de la couleur de leur site (style « teinte unie » de l'ordinateur).
 * Le titre reste à la même place, actif ou non.
 */
@Composable
fun TabStrip(model: AppModel, colors: FrameColors, position: BarPosition, modifier: Modifier = Modifier) {
    val browser = model.browser
    val settings by model.settings.settings.collectAsState()
    val active = browser.active
    val tabs = browser.tabs.filter { it.incognito == (active?.incognito == true) }
    val state = rememberLazyListState()
    LaunchedEffect(active?.id) {
        val index = tabs.indexOfFirst { it.id == active?.id }
        if (index >= 0) state.animateScrollToItem(index)
    }
    val top = position == BarPosition.TOP
    Row(modifier.fillMaxWidth().height(44.dp).background(colors.strip), verticalAlignment = if (top) Alignment.Bottom else Alignment.Top) {
        LazyRow(Modifier.weight(1f).fillMaxHeight(), state = state, contentPadding = PaddingValues(horizontal = 6.dp), verticalAlignment = if (top) Alignment.Bottom else Alignment.Top) {
            items(tabs, key = { it.id }) { tab ->
                StripTab(tab, tab.id == active?.id, colors, settings, top, onSelect = { browser.select(tab) }, onClose = { browser.close(tab) })
            }
        }
        CompositionLocalProvider(LocalContentColor provides colors.onFrameVariant) {
            TfIconButton(R.drawable.ic_add, "Nouvel onglet", { browser.newTab(incognito = active?.incognito == true) }, Modifier.align(Alignment.CenterVertically))
        }
    }
}

@Composable
private fun StripTab(tab: Tab, selected: Boolean, colors: FrameColors, settings: AppSettings, top: Boolean, onSelect: () -> Unit, onClose: () -> Unit) {
    val site = if (settings.tabThemeColor && !colors.incognito) siteColor(tab.themeColor) else null
    // Onglet actif : 40 de haut, rattaché à la barre d'outils ; les autres : pastilles de 32.
    val shape = if (selected) {
        if (top) RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp) else RoundedCornerShape(bottomStart = 12.dp, bottomEnd = 12.dp)
    } else {
        RoundedCornerShape(10.dp)
    }
    val background = when {
        selected -> colors.frame
        site != null -> tintedTab(colors.strip, site)
        else -> Color.Transparent
    }
    val gap = (40.dp - 32.dp) / 2
    Box(
        Modifier.width(196.dp).height(44.dp).padding(horizontal = 2.dp),
        contentAlignment = if (top) Alignment.BottomCenter else Alignment.TopCenter,
    ) {
        Box(
            Modifier
                .fillMaxWidth()
                .height(if (selected) 40.dp else 32.dp)
                .then(if (!selected) Modifier.padding(if (top) PaddingValues(bottom = gap) else PaddingValues(top = gap)) else Modifier)
                .clip(shape)
                .background(background)
                .clickable(onClick = onSelect),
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
                IconButton(onClick = onClose, modifier = Modifier.size(32.dp)) { TfIcon(R.drawable.ic_close, "Fermer l'onglet", size = 16.dp) }
            }
        }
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
 * Colonne d'onglets sur le côté (onglets verticaux de l'ordinateur).
 * Avec `onPick`, elle sert à choisir un onglet (mode livre à deux pages) :
 * l'onglet actif n'y figure pas.
 */
@Composable
fun TabRail(
    model: AppModel,
    colors: FrameColors,
    modifier: Modifier = Modifier,
    onPick: ((Tab) -> Unit)? = null,
    onNewTab: (() -> Unit)? = null,
) {
    val browser = model.browser
    val settings by model.settings.settings.collectAsState()
    val active = browser.active
    val tabs = browser.tabs.filter { it.incognito == (active?.incognito == true) && (onPick == null || it.id != active?.id) }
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
            items(tabs, key = { it.id }) { tab ->
                val selected = tab.id == active?.id
                val site = if (settings.tabThemeColor && !colors.incognito) siteColor(tab.themeColor) else null
                val background = when {
                    selected -> colors.frame
                    site != null -> tintedTab(colors.strip, site)
                    else -> Color.Transparent
                }
                Row(
                    Modifier.fillMaxWidth().padding(vertical = 2.dp).height(40.dp).clip(RoundedCornerShape(10.dp)).background(background)
                        .clickable { onPick?.invoke(tab) ?: browser.select(tab) }.padding(start = 12.dp, end = 2.dp),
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
        }
    }
}

/**
 * Grille des onglets (comme Chrome sur téléphone) : un aperçu par onglet,
 * l'en-tête teinté de la couleur du site ; onglets normaux ou privés.
 */
@Composable
fun TabGrid(model: AppModel, ui: UiState, modifier: Modifier = Modifier) {
    val browser = model.browser
    val settings by model.settings.settings.collectAsState()
    val private = ui.privateTabs
    val tabs = browser.tabs.filter { it.incognito == private }
    val cs = MaterialTheme.colorScheme
    var menu by remember { mutableStateOf(false) }
    val sync by model.sync.state.collectAsState()

    Column(modifier.fillMaxSize().background(if (private) Color(0xFF1D1B20) else cs.surfaceContainerLow)) {
        CompositionLocalProvider(LocalContentColor provides if (private) Color(0xFFE6E0E9) else cs.onSurface) {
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
                    DropdownMenu(expanded = menu, onDismissRequest = { menu = false }) {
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
            LazyVerticalGrid(
                columns = GridCells.Adaptive(164.dp),
                contentPadding = PaddingValues(12.dp),
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                items(tabs, key = { it.id }) { tab ->
                    TabCard(tab, tab.id == browser.activeId, settings, private, onSelect = {
                        browser.select(tab)
                        ui.screen = null
                    }, onClose = { browser.close(tab) })
                }
            }
        }
    }
}

@Composable
private fun TabCard(tab: Tab, selected: Boolean, settings: AppSettings, private: Boolean, onSelect: () -> Unit, onClose: () -> Unit) {
    val cs = MaterialTheme.colorScheme
    val site = if (settings.tabThemeColor && !private) siteColor(tab.themeColor) else null
    val base = if (private) Color(0xFF2B2930) else cs.surfaceContainerHighest
    val header = tintedTab(base, site)
    val shape = RoundedCornerShape(16.dp)
    Column(
        Modifier
            .aspectRatio(0.74f)
            .clip(shape)
            .background(base)
            .border(if (selected) BorderStroke(3.dp, cs.primary) else BorderStroke(0.dp, Color.Transparent), shape)
            .clickable(onClick = onSelect),
    ) {
        Row(Modifier.fillMaxWidth().background(header).padding(start = 10.dp, end = 0.dp).height(40.dp), verticalAlignment = Alignment.CenterVertically) {
            CompositionLocalProvider(LocalContentColor provides if (private) Color(0xFFE6E0E9) else cs.onSurface) {
                TabIcon(tab, 16.dp)
                Spacer(Modifier.width(8.dp))
                Text(tab.displayTitle, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge)
                IconButton(onClick = onClose, modifier = Modifier.size(36.dp)) { TfIcon(R.drawable.ic_close, "Fermer l'onglet", size = 18.dp) }
            }
        }
        Box(Modifier.fillMaxSize().background(if (private) Color(0xFF1D1B20) else cs.surface), contentAlignment = Alignment.Center) {
            val thumb = tab.thumbnail
            if (thumb != null) {
                val image = remember(thumb) { thumb.asImageBitmap() }
                Image(image, null, Modifier.fillMaxSize(), contentScale = ContentScale.Crop, alignment = Alignment.TopCenter)
            } else if (tab.isNewTab) {
                Image(androidx.compose.ui.res.painterResource(R.drawable.titanfox_logo), null, Modifier.size(56.dp))
            } else {
                SiteIcon(tab.favicon, tab.host, size = 48.dp)
            }
        }
    }
}

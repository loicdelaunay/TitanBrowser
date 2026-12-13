package io.github.loicdelaunay.titanfox.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.Density
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.BarPosition
import io.github.loicdelaunay.titanfox.BookStyle
import io.github.loicdelaunay.titanfox.BookTrigger
import io.github.loicdelaunay.titanfox.LayoutPrefs
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.TabsLayout
import io.github.loicdelaunay.titanfox.browser.Tab

/** Largeur à partir de laquelle l'écran est « large » (pliable déplié, tablette). */
val WIDE_SCREEN: Dp = 600.dp

/**
 * Disposition du navigateur selon la largeur de l'écran, les réglages
 * (barre d'adresse en haut ou en bas, onglets en grille, en barre ou sur le
 * côté) et la position du pliable (à plat sur une table, ou en livre).
 */
@Composable
fun BrowserLayout(model: AppModel, ui: UiState, posture: Posture, modifier: Modifier = Modifier) {
    val settings by model.settings.settings.collectAsState()
    val tab = model.browser.active
    val colors = frameColors(tab, settings)
    BoxWithConstraints(modifier.fillMaxSize().background(colors.frame)) {
        val wide = maxWidth >= WIDE_SCREEN
        val layout = settings.layout(wide)
        val density = LocalDensity.current
        val hinge = posture.hinge
        val book = bookSplit(settings.bookTrigger, posture, wide, maxWidth, density)
        when {
            posture.tabletop && settings.tabletop && hinge != null -> {
                val top = with(density) { hinge.top.toDp() }
                val gap = with(density) { hinge.height.toDp() }
                TabletopLayout(model, ui, colors, top, gap)
            }
            book != null && settings.bookStyle == BookStyle.SPLIT -> SplitLayout(model, ui, layout, book.left, book.gap)
            book != null -> BookLayout(model, ui, colors, layout, book.left, book.gap)
            else -> StandardLayout(model, ui, colors, layout, wide)
        }
    }
}

/** Coupure du mode livre : largeur à gauche de la charnière, et largeur de la charnière. */
private data class BookSplit(val left: Dp, val gap: Dp)

/** Où couper l'écran en mode livre, selon le réglage ; null : pas de mode livre. */
private fun bookSplit(trigger: BookTrigger, posture: Posture, wide: Boolean, width: Dp, density: Density): BookSplit? {
    val atHinge = posture.hinge?.takeIf { posture.verticalFold }?.let { hinge ->
        with(density) { BookSplit(hinge.left.toDp(), hinge.width.toDp()) }
    }
    return when (trigger) {
        BookTrigger.NEVER -> null
        BookTrigger.HALF_OPENED -> atHinge?.takeIf { posture.book }
        BookTrigger.UNFOLDED -> atHinge
        // Sans charnière (tablette) : au milieu de l'écran.
        BookTrigger.WIDE -> atHinge ?: BookSplit(width / 2, 0.dp).takeIf { wide }
    }
}

private val topInsets: WindowInsets
    @Composable get() = WindowInsets.systemBars.union(WindowInsets.displayCutout).only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)

private val bottomInsets: WindowInsets
    @Composable get() = WindowInsets.navigationBars.union(WindowInsets.ime).only(WindowInsetsSides.Bottom)

@Composable
private fun StandardLayout(model: AppModel, ui: UiState, colors: FrameColors, layout: LayoutPrefs, wide: Boolean) {
    val browser = model.browser
    val tab = browser.active
    val barTop = layout.bar == BarPosition.TOP
    val strip = layout.tabs == TabsLayout.STRIP
    val stripTop = strip && layout.tabsPosition == BarPosition.TOP
    val visible = !browser.barsHidden || ui.editing
    Column(Modifier.fillMaxSize().windowInsetsPadding(topInsets).windowInsetsPadding(bottomInsets)) {
        AnimatedVisibility(visible, enter = expandVertically(), exit = shrinkVertically()) {
            Column {
                if (stripTop) TabStrip(model, colors, BarPosition.TOP)
                if (barTop) Toolbar(model, ui, tab, colors, wide, layout.tabs == TabsLayout.GRID, BarPosition.TOP)
            }
        }
        Row(Modifier.weight(1f)) {
            if (layout.tabs == TabsLayout.SIDE) TabRail(model, colors)
            Box(Modifier.weight(1f).fillMaxHeight()) {
                PageArea(model, ui, tab)
                if (ui.editing) Suggestions(model, ui, tab, reverse = !barTop)
            }
        }
        AnimatedVisibility(visible, enter = expandVertically(expandFrom = Alignment.Top), exit = shrinkVertically(shrinkTowards = Alignment.Top)) {
            Column {
                // Sous la page : rattachée à la page si la barre d'adresse est en haut,
                // sinon à la barre d'adresse juste dessous.
                if (strip && !stripTop) TabStrip(model, colors, if (barTop) BarPosition.BOTTOM else BarPosition.TOP)
                if (!barTop) Toolbar(model, ui, tab, colors, wide, layout.tabs == TabsLayout.GRID, BarPosition.BOTTOM)
            }
        }
    }
}

/**
 * Pliable à moitié ouvert, posé sur une table (charnière horizontale) :
 * la page au-dessus de la charnière, les commandes et les onglets dessous.
 */
@Composable
private fun TabletopLayout(model: AppModel, ui: UiState, colors: FrameColors, hingeTop: Dp, hingeHeight: Dp) {
    val browser = model.browser
    val tab = browser.active
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxWidth().height(hingeTop).windowInsetsPadding(topInsets)) {
            PageArea(model, ui, tab)
            if (ui.editing) Suggestions(model, ui, tab, reverse = true)
        }
        Spacer(Modifier.height(hingeHeight))
        Column(Modifier.fillMaxWidth().weight(1f).windowInsetsPadding(bottomInsets)) {
            Toolbar(model, ui, tab, colors, wide = true, showTabsButton = true, position = BarPosition.BOTTOM)
            CompositionLocalProvider(LocalContentColor provides colors.onFrame) {
                LazyRow(Modifier.fillMaxWidth().weight(1f), contentPadding = PaddingValues(12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                    items(browser.tabs.filter { it.incognito == (tab?.incognito == true) }, key = { it.id }) { t ->
                        val selected = t.id == tab?.id
                        Column(
                            Modifier.width(160.dp).fillMaxHeight().clip(RoundedCornerShape(16.dp))
                                .background(if (selected) colors.field else colors.strip)
                                .clickable { browser.select(t) }.padding(12.dp),
                        ) {
                            Row(verticalAlignment = Alignment.CenterVertically) {
                                SiteIcon(t.favicon, t.host, size = 20.dp)
                                Spacer(Modifier.weight(1f))
                                IconButton(onClick = { browser.close(t) }, modifier = Modifier.size(28.dp)) { TfIcon(R.drawable.ic_close, "Fermer l'onglet", size = 16.dp) }
                            }
                            Spacer(Modifier.height(6.dp))
                            Text(t.displayTitle, maxLines = 2, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge)
                            t.thumbnail?.let { thumb ->
                                Spacer(Modifier.height(8.dp))
                                val image = remember(thumb) { thumb.asImageBitmap() }
                                androidx.compose.foundation.Image(
                                    image, null, Modifier.fillMaxWidth().weight(1f).clip(RoundedCornerShape(10.dp)),
                                    contentScale = androidx.compose.ui.layout.ContentScale.Crop, alignment = Alignment.TopCenter,
                                )
                            }
                        }
                    }
                    item(key = "new") {
                        Box(
                            Modifier.width(80.dp).fillMaxHeight().clip(RoundedCornerShape(16.dp)).background(colors.strip)
                                .clickable { browser.newTab(incognito = tab?.incognito == true) },
                            contentAlignment = Alignment.Center,
                        ) { TfIcon(R.drawable.ic_add, "Nouvel onglet") }
                    }
                }
            }
        }
    }
}

/**
 * Pliable à moitié ouvert, tenu comme un livre (charnière verticale) :
 * les onglets sur la page de gauche, la page web à droite, rien sous la charnière.
 */
@Composable
private fun BookLayout(model: AppModel, ui: UiState, colors: FrameColors, layout: LayoutPrefs, hingeLeft: Dp, hingeWidth: Dp) {
    val browser = model.browser
    val tab = browser.active
    Row(Modifier.fillMaxSize().windowInsetsPadding(topInsets).windowInsetsPadding(bottomInsets)) {
        TabRail(model, colors, Modifier.width(hingeLeft).fillMaxHeight())
        Spacer(Modifier.width(hingeWidth))
        Column(Modifier.weight(1f)) {
            val barTop = layout.bar == BarPosition.TOP
            if (barTop) Toolbar(model, ui, tab, colors, wide = true, showTabsButton = false, position = BarPosition.TOP)
            Box(Modifier.weight(1f)) {
                PageArea(model, ui, tab)
                if (ui.editing) Suggestions(model, ui, tab, reverse = !barTop)
            }
            if (!barTop) Toolbar(model, ui, tab, colors, wide = true, showTabsButton = false, position = BarPosition.BOTTOM)
        }
    }
}

/**
 * Mode livre à deux pages : un onglet de chaque côté de la charnière.
 * L'onglet actif a la barre d'adresse ; toucher l'autre page lui donne la
 * main. Sans onglet à côté, cette page propose d'en choisir un.
 */
@Composable
private fun SplitLayout(model: AppModel, ui: UiState, layout: LayoutPrefs, splitAt: Dp, gap: Dp) {
    val browser = model.browser
    val active = browser.active
    val beside = browser.splitTab
    val activeLeft = ui.splitActiveLeft
    // L'autre page prend la main : chaque onglet reste de son côté.
    val focus: (Tab) -> Unit = { tab ->
        ui.editing = false
        browser.select(tab)
        ui.splitActiveLeft = !ui.splitActiveLeft
    }
    Row(Modifier.fillMaxSize().windowInsetsPadding(topInsets).windowInsetsPadding(bottomInsets)) {
        SplitPane(model, ui, layout, if (activeLeft) active else beside, activeLeft, focus, Modifier.width(splitAt).fillMaxHeight())
        Spacer(Modifier.width(gap))
        SplitPane(model, ui, layout, if (activeLeft) beside else active, !activeLeft, focus, Modifier.weight(1f).fillMaxHeight())
    }
}

/** Une page du mode livre à deux pages (onglet actif ou onglet d'à côté). */
@Composable
private fun SplitPane(model: AppModel, ui: UiState, layout: LayoutPrefs, tab: Tab?, isActive: Boolean, focus: (Tab) -> Unit, modifier: Modifier) {
    val browser = model.browser
    val settings by model.settings.settings.collectAsState()
    val colors = frameColors(tab ?: browser.active, settings)
    val barTop = layout.bar == BarPosition.TOP
    if (!isActive && tab == null) {
        // Rien à côté : choisir l'onglet à afficher ici, ou en ouvrir un.
        Column(modifier.background(colors.strip)) {
            PaneTitle("Afficher à côté", colors)
            TabRail(
                model, colors, Modifier.fillMaxWidth().weight(1f),
                onPick = { browser.showBeside(it) },
                onNewTab = {
                    val previous = browser.active
                    browser.newTab(incognito = previous?.incognito == true)
                    browser.showBeside(previous)
                    ui.splitActiveLeft = !ui.splitActiveLeft
                },
            )
        }
        return
    }
    Column(modifier.background(colors.frame)) {
        val bar: @Composable (BarPosition) -> Unit = { position ->
            if (isActive) {
                Toolbar(model, ui, tab, colors, wide = false, showTabsButton = true, position = position)
            } else if (tab != null) {
                PaneHeader(tab, colors, position, onFocus = { focus(tab) }, onRemove = { browser.showBeside(null) })
            }
        }
        if (barTop) bar(BarPosition.TOP)
        val takeFocus = if (!isActive && tab != null) {
            // Le toucher va aussi à la page : il n'est qu'observé.
            Modifier.pointerInput(tab.id) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                    focus(tab)
                }
            }
        } else {
            Modifier
        }
        Box(Modifier.weight(1f).then(takeFocus)) {
            PageArea(model, ui, tab)
            if (isActive && ui.editing) Suggestions(model, ui, tab, reverse = !barTop)
        }
        if (!barTop) bar(BarPosition.BOTTOM)
    }
}

/** En-tête de la page d'à côté, à la hauteur de la barre d'adresse : la toucher lui donne la main. */
@Composable
private fun PaneHeader(tab: Tab, colors: FrameColors, position: BarPosition, onFocus: () -> Unit, onRemove: () -> Unit) {
    Box(Modifier.fillMaxWidth().background(colors.frame)) {
        CompositionLocalProvider(LocalContentColor provides colors.onFrame) {
            Row(
                Modifier.fillMaxWidth().height(56.dp).clickable(onClick = onFocus).padding(start = 16.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                SiteIcon(tab.favicon, tab.host, size = 20.dp)
                Spacer(Modifier.width(12.dp))
                Column(Modifier.weight(1f)) {
                    Text(tab.displayTitle, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge)
                    Text(tab.host, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodySmall, color = colors.onFrameVariant)
                }
                IconButton(onClick = onRemove) { TfIcon(R.drawable.ic_close, "Ne plus afficher à côté", size = 20.dp) }
            }
        }
        if (tab.loading && !tab.isNewTab) {
            LinearProgressIndicator(
                progress = { tab.progress / 100f },
                modifier = Modifier.fillMaxWidth().height(2.dp).align(if (position == BarPosition.TOP) Alignment.BottomCenter else Alignment.TopCenter),
            )
        }
    }
}

/** Titre d'une page du mode livre, à la hauteur de la barre d'adresse. */
@Composable
private fun PaneTitle(text: String, colors: FrameColors) {
    Box(Modifier.fillMaxWidth().height(56.dp).padding(horizontal = 16.dp), contentAlignment = Alignment.CenterStart) {
        Text(text, style = MaterialTheme.typography.titleSmall, color = colors.onFrame)
    }
}

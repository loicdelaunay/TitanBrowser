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
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.BarPosition
import io.github.loicdelaunay.titanfox.BookStyle
import io.github.loicdelaunay.titanfox.BookTrigger
import io.github.loicdelaunay.titanfox.LayoutPrefs
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.Side
import io.github.loicdelaunay.titanfox.TabletopStyle
import io.github.loicdelaunay.titanfox.TabsLayout
import io.github.loicdelaunay.titanfox.browser.MediaRemote
import io.github.loicdelaunay.titanfox.browser.MediaState
import io.github.loicdelaunay.titanfox.browser.Tab
import kotlinx.coroutines.delay

/**
 * Réglages de l'onglet affiché : pour un onglet privé, ceux de la
 * navigation privée (sa disposition propre comprise, si elle est activée).
 */
@Composable
fun activeTabSettings(model: AppModel): AppSettings {
    val all by model.settings.settings.collectAsState()
    return all.forTab(model.browser.active?.incognito == true)
}

/** Largeur à partir de laquelle l'écran est « large » (pliable déplié, tablette). */
val WIDE_SCREEN: Dp = 600.dp

/**
 * Disposition du navigateur selon la largeur de l'écran, les réglages
 * (barre d'adresse en haut ou en bas, onglets en grille, en barre ou sur le
 * côté) et la position du pliable (à plat sur une table, ou en livre).
 */
@Composable
fun BrowserLayout(model: AppModel, ui: UiState, posture: Posture, modifier: Modifier = Modifier) {
    val settings = activeTabSettings(model)
    val tab = model.browser.active
    val colors = frameColors(tab, settings)
    BoxWithConstraints(modifier.fillMaxSize().background(colors.frame)) {
        val wide = maxWidth >= WIDE_SCREEN
        val layout = settings.layout(wide)
        val density = LocalDensity.current
        val hinge = posture.hinge
        val book = bookSplit(settings.bookTrigger, posture, wide, maxWidth, density)
        // Onglet affiché à côté (« Afficher à côté ») : deux pages, si l'écran le permet.
        val beside = wide && settings.splitView && model.browser.splitTab != null
        val tabletop = posture.tabletop && settings.tabletop && hinge != null
        // Bord à bord : pas dans les dispositions d'un pliable à moitié plié.
        val edge = if (tabletop || book != null) null else edgeTop(settings, maxWidth)
        SideEffect { ui.statusHidden = edge != null }
        when {
            tabletop && hinge != null -> {
                val top = with(density) { hinge.top.toDp() }
                val gap = with(density) { hinge.height.toDp() }
                TabletopLayout(model, ui, colors, top, gap)
            }
            book != null && (settings.bookStyle == BookStyle.SPLIT || beside) -> SplitLayout(model, ui, layout, book.left, book.gap)
            book != null -> BookLayout(model, ui, colors, layout, book.left, book.gap)
            else -> StandardLayout(model, ui, colors, layout, wide, beside, edge)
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

/** Bord à bord : la barre d'état n'a plus de place réservée. */
private val sideInsets: WindowInsets
    @Composable get() = WindowInsets.navigationBars.union(WindowInsets.displayCutout).only(WindowInsetsSides.Horizontal)

private val bottomInsets: WindowInsets
    @Composable get() = WindowInsets.navigationBars.union(WindowInsets.ime).only(WindowInsetsSides.Bottom)

@Composable
private fun StandardLayout(model: AppModel, ui: UiState, colors: FrameColors, layout: LayoutPrefs, wide: Boolean, beside: Boolean, edge: EdgeTop?) {
    val browser = model.browser
    val tab = browser.active
    // Écran large, tout en bas : onglets d'un côté, barre d'adresse de l'autre.
    val thumbs = wide && layout.thumbBar
    val barTop = layout.bar == BarPosition.TOP && !thumbs
    val strip = layout.tabs == TabsLayout.STRIP && !thumbs
    val stripTop = strip && layout.tabsPosition == BarPosition.TOP
    val side = layout.tabs == TabsLayout.SIDE && !thumbs
    val railLeft = layout.tabsSide == Side.LEFT
    val visible = !browser.barsHidden || ui.editing
    // Rien au-dessus de la page : elle monte jusqu'au bord, sous la caméra.
    // Ce qui est à TitanFox (nouvel onglet, colonne d'onglets…) commence dessous.
    val ownContent = side || beside || tab == null || tab.isNewTab || tab.problem != null
    val guard = if (edge != null && !barTop && !stripTop && ownContent) edge.bottom else 0.dp
    Column(Modifier.fillMaxSize().windowInsetsPadding(if (edge != null) sideInsets else topInsets).windowInsetsPadding(bottomInsets)) {
        AnimatedVisibility(visible, enter = expandVertically(), exit = shrinkVertically()) {
            Column {
                if (stripTop && edge != null) {
                    EdgeRow(edge, colors) { TabStrip(model, ui, colors, BarPosition.TOP, it) }
                } else if (stripTop) {
                    TabStrip(model, ui, colors, BarPosition.TOP)
                }
                if (barTop) Toolbar(model, ui, tab, colors, wide, layout.tabs == TabsLayout.GRID, BarPosition.TOP, edge = edge.takeIf { !stripTop })
            }
        }
        Row(Modifier.weight(1f).padding(top = guard)) {
            if (side && railLeft) TabRail(model, colors, ui = ui)
            PageZone(model, ui, tab, beside, reverseSuggestions = !barTop, Modifier.weight(1f).fillMaxHeight())
            if (side && !railLeft) TabRail(model, colors, ui = ui)
        }
        AnimatedVisibility(visible, enter = expandVertically(expandFrom = Alignment.Top), exit = shrinkVertically(shrinkTowards = Alignment.Top)) {
            if (thumbs) {
                ThumbBar(model, ui, tab, colors, layout.tabsSide)
            } else {
                Column {
                    // Sous la page : rattachée à la page si la barre d'adresse est en haut,
                    // sinon à la barre d'adresse juste dessous.
                    if (strip && !stripTop) TabStrip(model, ui, colors, if (barTop) BarPosition.BOTTOM else BarPosition.TOP)
                    if (!barTop) Toolbar(model, ui, tab, colors, wide, layout.tabs == TabsLayout.GRID, BarPosition.BOTTOM)
                }
            }
        }
    }
}

/**
 * Barre « à portée de pouce » (écran large) : une seule ligne en bas, les
 * onglets d'un côté et la barre d'adresse de l'autre.
 */
@Composable
private fun ThumbBar(model: AppModel, ui: UiState, tab: Tab?, colors: FrameColors, tabsSide: Side) {
    Row(Modifier.fillMaxWidth().height(56.dp).background(colors.frame), verticalAlignment = Alignment.CenterVertically) {
        if (tabsSide == Side.LEFT) TabStrip(model, ui, colors, BarPosition.BOTTOM, Modifier.weight(0.55f), attached = false)
        Toolbar(model, ui, tab, colors, wide = false, showTabsButton = false, position = BarPosition.BOTTOM, modifier = Modifier.weight(0.45f))
        if (tabsSide == Side.RIGHT) TabStrip(model, ui, colors, BarPosition.BOTTOM, Modifier.weight(0.55f), attached = false)
    }
}

/**
 * Zone de la page : la page de l'onglet actif, ou deux pages côte à côte
 * (écran large, « Afficher à côté »). La barre d'adresse sert à la page
 * active, signalée par un filet ; toucher l'autre page lui donne la main.
 */
@Composable
private fun PageZone(model: AppModel, ui: UiState, tab: Tab?, beside: Boolean, reverseSuggestions: Boolean, modifier: Modifier) {
    val browser = model.browser
    val other = browser.splitTab
    if (!beside || other == null || tab == null) {
        Box(modifier) {
            PageArea(model, ui, tab)
            if (ui.editing) Suggestions(model, ui, tab, reverse = reverseSuggestions)
        }
        return
    }
    val activeLeft = ui.splitActiveLeft
    val focus: (Tab) -> Unit = { target ->
        ui.editing = false
        browser.select(target)
        ui.splitActiveLeft = !ui.splitActiveLeft
    }
    Row(modifier) {
        SidePane(model, ui, if (activeLeft) tab else other, activeLeft, reverseSuggestions, focus, Modifier.weight(1f).fillMaxHeight())
        Spacer(Modifier.width(4.dp))
        SidePane(model, ui, if (activeLeft) other else tab, !activeLeft, reverseSuggestions, focus, Modifier.weight(1f).fillMaxHeight())
    }
}

/** Une des deux pages côte à côte : en-tête fin (titre ; ✕ sur la page d'à côté). */
@Composable
private fun SidePane(model: AppModel, ui: UiState, tab: Tab, isActive: Boolean, reverseSuggestions: Boolean, focus: (Tab) -> Unit, modifier: Modifier) {
    val cs = MaterialTheme.colorScheme
    Column(modifier.clip(RoundedCornerShape(topStart = 12.dp, topEnd = 12.dp))) {
        Row(
            Modifier.fillMaxWidth().height(36.dp).background(if (isActive) cs.primaryContainer else cs.surfaceContainerHigh)
                .then(if (isActive) Modifier else Modifier.clickable { focus(tab) })
                .padding(start = 12.dp, end = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            CompositionLocalProvider(LocalContentColor provides if (isActive) cs.onPrimaryContainer else cs.onSurfaceVariant) {
                SiteIcon(tab.favicon, tab.host, size = 16.dp)
                Spacer(Modifier.width(8.dp))
                Text(tab.displayTitle, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.labelLarge)
                if (!isActive) {
                    IconButton(onClick = { model.browser.showBeside(null) }, modifier = Modifier.size(32.dp)) {
                        TfIcon(R.drawable.ic_close, "Ne plus afficher à côté", size = 16.dp)
                    }
                }
            }
        }
        val takeFocus = if (!isActive) {
            Modifier.pointerInput(tab.id) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                    focus(tab)
                }
            }
        } else {
            Modifier
        }
        Box(Modifier.weight(1f).fillMaxWidth().then(takeFocus)) {
            PageArea(model, ui, tab)
            if (isActive && ui.editing) Suggestions(model, ui, tab, reverse = reverseSuggestions)
        }
    }
}

/**
 * Pliable à moitié ouvert, posé sur une table (charnière horizontale) :
 * la page au-dessus de la charnière ; dessous, la barre d'adresse et les
 * onglets, et en mode pupitre les commandes du média de la page et des actions.
 */
@Composable
private fun TabletopLayout(model: AppModel, ui: UiState, colors: FrameColors, hingeTop: Dp, hingeHeight: Dp) {
    val browser = model.browser
    val settings = activeTabSettings(model)
    val tab = browser.active
    val remote = settings.tabletopStyle == TabletopStyle.REMOTE
    Column(Modifier.fillMaxSize()) {
        Box(Modifier.fillMaxWidth().height(hingeTop).windowInsetsPadding(topInsets)) {
            PageArea(model, ui, tab)
            if (ui.editing) Suggestions(model, ui, tab, reverse = true)
        }
        Spacer(Modifier.height(hingeHeight))
        Column(Modifier.fillMaxWidth().weight(1f).windowInsetsPadding(bottomInsets)) {
            // Pupitre avec actions : précédente, suivante et recharger y sont déjà.
            Toolbar(model, ui, tab, colors, wide = !(remote && settings.tabletopActions), showTabsButton = true, position = BarPosition.BOTTOM)
            if (remote && tab != null) RemotePanel(model, tab, colors, settings.tabletopMedia, settings.tabletopActions)
            TabCarousel(model, ui, colors, Modifier.fillMaxWidth().weight(1f))
        }
    }
}

/** Onglets en cartes défilant à l'horizontale (moitié basse du mode table). */
@Composable
private fun TabCarousel(model: AppModel, ui: UiState, colors: FrameColors, modifier: Modifier) {
    val browser = model.browser
    val tab = browser.active
    val longPress = longPressEnabled(model)
    CompositionLocalProvider(LocalContentColor provides colors.onFrame) {
        LazyRow(modifier, contentPadding = PaddingValues(12.dp), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            items(browser.tabs.filter { it.incognito == (tab?.incognito == true) }, key = { it.id }) { t ->
                val selected = t.id == tab?.id
                val group = browser.group(t.groupId)
                var menu by remember { mutableStateOf(false) }
                Box {
                    Column(
                        Modifier.width(160.dp).fillMaxHeight().clip(RoundedCornerShape(16.dp))
                            .background(if (selected) colors.field else colors.strip)
                            .tabClicks({ browser.select(t) }, if (longPress) ({ menu = true }) else null),
                    ) {
                        if (group != null) Box(Modifier.fillMaxWidth().height(4.dp).background(groupSwatch(group.color)))
                        Column(Modifier.padding(12.dp)) {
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
                    TabMenu(model, ui, t, menu) { menu = false }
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

/**
 * Pupitre du mode table : commandes du média de la page (lecture, ±10 s,
 * position, son, vitesse) quand elle en a un, et actions sur la page.
 */
@Composable
private fun RemotePanel(model: AppModel, tab: Tab, colors: FrameColors, media: Boolean, actions: Boolean) {
    val browser = model.browser
    var state by remember(tab.id) { mutableStateOf<MediaState?>(null) }
    // Position en cours de glissement (sinon celle du média).
    var dragging by remember(tab.id) { mutableStateOf<Float?>(null) }
    var refresh by remember { mutableIntStateOf(0) }
    val preview = LocalMediaPreview.current
    if (media) {
        LaunchedEffect(tab.id, refresh) {
            while (true) {
                state = tab.webView?.let { MediaRemote.probe(it) } ?: preview
                delay(700)
            }
        }
    }
    fun command(action: (android.webkit.WebView) -> Unit) {
        tab.webView?.let(action)
        refresh++
    }
    CompositionLocalProvider(LocalContentColor provides colors.onFrame) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 12.dp)) {
            val current = state
            if (media && current != null) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    TextButton(onClick = { command { MediaRemote.seekBy(it, -10) } }) { Text("−10 s", color = colors.onFrame) }
                    FilledIconButton(onClick = { command(MediaRemote::togglePlay) }, modifier = Modifier.size(48.dp)) {
                        TfIcon(if (current.paused) R.drawable.ic_play_arrow else R.drawable.ic_pause, if (current.paused) "Lire" else "Pause")
                    }
                    TextButton(onClick = { command { MediaRemote.seekBy(it, 10) } }) { Text("+10 s", color = colors.onFrame) }
                    Spacer(Modifier.weight(1f))
                    TextButton(onClick = {
                        val next = when {
                            current.rate < 1.24 -> 1.25
                            current.rate < 1.49 -> 1.5
                            current.rate < 1.99 -> 2.0
                            else -> 1.0
                        }
                        command { MediaRemote.setRate(it, next) }
                    }) { Text(rateLabel(current.rate), color = colors.onFrame) }
                    TfIconButton(
                        if (current.muted) R.drawable.ic_volume_off else R.drawable.ic_volume_up,
                        if (current.muted) "Rétablir le son" else "Couper le son",
                        { command(MediaRemote::toggleMute) },
                    )
                }
                if (current.duration > 0) {
                    val position = dragging ?: (current.time / current.duration).toFloat().coerceIn(0f, 1f)
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(clock(position * current.duration), style = MaterialTheme.typography.labelMedium, color = colors.onFrameVariant)
                        Slider(
                            value = position,
                            onValueChange = { dragging = it },
                            onValueChangeFinished = {
                                dragging?.let { value -> command { MediaRemote.seekTo(it, value * current.duration) } }
                                dragging = null
                            },
                            modifier = Modifier.weight(1f).padding(horizontal = 8.dp),
                        )
                        Text(clock(current.duration), style = MaterialTheme.typography.labelMedium, color = colors.onFrameVariant)
                    }
                }
            }
            if (actions) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceEvenly) {
                    TfIconButton(R.drawable.ic_arrow_back, "Précédente", { browser.back() }, enabled = tab.canGoBack || tab.openerId != null)
                    TfIconButton(R.drawable.ic_arrow_forward, "Suivante", { browser.forward() }, enabled = tab.canGoForward)
                    TfIconButton(R.drawable.ic_refresh, "Recharger", { browser.reload() })
                    TfIconButton(R.drawable.ic_keyboard_arrow_up, "Remonter", { tab.webView?.let { MediaRemote.scroll(it, -0.8) } })
                    TfIconButton(R.drawable.ic_keyboard_arrow_down, "Descendre", { tab.webView?.let { MediaRemote.scroll(it, 0.8) } })
                    TfIconButton(R.drawable.ic_search, "Rechercher dans la page", { browser.openFind() })
                }
            }
        }
    }
}

/** Média affiché par le pupitre sans page réelle (captures d'écran des tests). */
val LocalMediaPreview = staticCompositionLocalOf<MediaState?> { null }

/** Durée lisible : 4:05, 1:02:03. */
private fun clock(seconds: Double): String {
    val total = seconds.toLong().coerceAtLeast(0)
    val (h, m, s) = Triple(total / 3600, total % 3600 / 60, total % 60)
    return if (h > 0) "%d:%02d:%02d".format(h, m, s) else "%d:%02d".format(m, s)
}

private fun rateLabel(rate: Double): String = when {
    rate < 1.01 -> "1×"
    rate < 1.26 -> "1,25×"
    rate < 1.51 -> "1,5×"
    else -> "2×"
}

/**
 * Pliable à moitié ouvert, tenu comme un livre (charnière verticale) :
 * les onglets sur la page de gauche, la page web à droite, rien sous la charnière.
 */
@Composable
private fun BookLayout(model: AppModel, ui: UiState, colors: FrameColors, layout: LayoutPrefs, hingeLeft: Dp, hingeWidth: Dp) {
    val browser = model.browser
    val tab = browser.active
    val barTop = layout.bar == BarPosition.TOP
    val page: @Composable (Modifier) -> Unit = { modifier ->
        Column(modifier) {
            if (barTop) Toolbar(model, ui, tab, colors, wide = true, showTabsButton = false, position = BarPosition.TOP)
            Box(Modifier.weight(1f)) {
                PageArea(model, ui, tab)
                if (ui.editing) Suggestions(model, ui, tab, reverse = !barTop)
            }
            if (!barTop) Toolbar(model, ui, tab, colors, wide = true, showTabsButton = false, position = BarPosition.BOTTOM)
        }
    }
    Row(Modifier.fillMaxSize().windowInsetsPadding(topInsets).windowInsetsPadding(bottomInsets)) {
        // Onglets sur la page de gauche, ou de droite (réglage « côté des onglets »).
        if (layout.tabsSide == Side.LEFT) {
            TabRail(model, colors, Modifier.width(hingeLeft).fillMaxHeight(), ui = ui)
            Spacer(Modifier.width(hingeWidth))
            page(Modifier.weight(1f))
        } else {
            page(Modifier.width(hingeLeft).fillMaxHeight())
            Spacer(Modifier.width(hingeWidth))
            TabRail(model, colors, Modifier.weight(1f).fillMaxHeight(), ui = ui)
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

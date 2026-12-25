package io.github.loicdelaunay.titanfox.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.*
import androidx.compose.runtime.*
import kotlinx.coroutines.launch
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.withStyle
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.loicdelaunay.titanfox.AppModel
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.BarPosition
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.Address
import io.github.loicdelaunay.titanfox.browser.Tab
import io.github.loicdelaunay.titanfox.theme.isDark
import io.github.loicdelaunay.titanfox.theme.siteColor
import io.github.loicdelaunay.titanfox.theme.tintedFrame

/** Couleurs du cadre (barre d'outils, onglet actif) pour l'onglet affiché. */
data class FrameColors(
    val frame: Color,
    val onFrame: Color,
    val onFrameVariant: Color,
    val field: Color,
    /** Fond de la barre d'onglets, sous les onglets. */
    val strip: Color,
    val incognito: Boolean,
)

@Composable
fun frameColors(tab: Tab?, settings: AppSettings): FrameColors {
    val cs = MaterialTheme.colorScheme
    val dark = isDark(settings)
    val target = if (tab?.incognito == true) {
        // Navigation privée : cadre sombre, quel que soit le thème (comme Chrome).
        FrameColors(Color(0xFF2B2930), Color(0xFFE6E0E9), Color(0xFFCAC4D0), Color(0xFF3B383E), Color(0xFF1D1B20), true)
    } else {
        val site = if (settings.tabThemeColor) siteColor(tab?.themeColor) else null
        FrameColors(
            frame = tintedFrame(cs.surfaceContainer, site, dark),
            onFrame = cs.onSurface,
            onFrameVariant = cs.onSurfaceVariant,
            field = tintedFrame(cs.surfaceContainerHighest, site, dark),
            strip = cs.surfaceContainerLowest,
            incognito = false,
        )
    }
    val frame by animateColorAsState(target.frame, label = "cadre")
    val field by animateColorAsState(target.field, label = "champ")
    return target.copy(frame = frame, field = field)
}

/**
 * Barre d'outils façon Chrome : champ d'adresse arrondi, bouton des onglets
 * et menu ; sur écran large, les boutons de navigation en plus.
 */
@Composable
fun Toolbar(
    model: AppModel,
    ui: UiState,
    tab: Tab?,
    colors: FrameColors,
    wide: Boolean,
    showTabsButton: Boolean,
    position: BarPosition,
    modifier: Modifier = Modifier,
    /** Bord à bord : la barre est en haut de l'écran, autour de la caméra. */
    edge: EdgeTop? = null,
) {
    val browser = model.browser
    // Saisie : toute la largeur, sous la caméra.
    val split = edge?.takeIf { it.split && !ui.editing }
    val under = if (edge != null && edge.split && ui.editing) edge.bottom else 0.dp
    val leading: @Composable RowScope.() -> Unit = {
        if (wide && !ui.editing) {
            TfIconButton(R.drawable.ic_arrow_back, "Précédente", { browser.back() }, enabled = tab?.canGoBack == true || tab?.openerId != null)
            TfIconButton(R.drawable.ic_arrow_forward, "Suivante", { browser.forward() }, enabled = tab?.canGoForward == true)
            if (tab?.loading == true) {
                TfIconButton(R.drawable.ic_close, "Arrêter", { browser.stop() })
            } else {
                TfIconButton(R.drawable.ic_refresh, "Recharger", { browser.reload() })
            }
        } else if (!ui.editing && tab != null && !tab.isNewTab && position == BarPosition.BOTTOM) {
            // Barre en bas : « accueil » à portée du pouce, comme Chrome.
            TfIconButton(R.drawable.ic_home, "Nouvel onglet", { browser.load(tab, io.github.loicdelaunay.titanfox.browser.NEW_TAB_URL) })
        } else {
            Spacer(Modifier.width(8.dp))
        }
        AddressField(model, ui, tab, colors, wide, compact = split != null, modifier = Modifier.weight(1f).swipeBetweenTabs(model, ui, tab))
    }
    val trailing: @Composable RowScope.() -> Unit = {
        if (!ui.editing) {
            if (edge != null) EdgeStatus(colors, Modifier.padding(start = 8.dp))
            if (showTabsButton) {
                TabsCountButton(browser.tabs.count { it.incognito == (tab?.incognito == true) }, Modifier.swipeUpToClose(model, tab)) {
                    tab?.let(browser::captureThumbnail)
                    ui.privateTabs = tab?.incognito == true
                    ui.open(Screen.TABS)
                }
            }
            Box {
                TfIconButton(R.drawable.ic_more_vert, "Menu", { ui.menuOpen = true })
                BrowserMenu(model, ui, tab, wide)
            }
        } else {
            TextButton(onClick = { ui.editing = false }) { Text("Annuler", color = colors.onFrame) }
        }
    }
    Box(modifier.fillMaxWidth().background(colors.frame).padding(top = under)) {
        CompositionLocalProvider(LocalContentColor provides colors.onFrame) {
            // Les boutons et l'espace avant l'adresse ont déjà leur marge.
            val start = if (edge == null || split != null || edge.start == CORNER) 4.dp else edge.start
            val end = if (edge == null || split != null || edge.end == CORNER) 4.dp else edge.end
            val height = if (edge != null && under == 0.dp) maxOf(56.dp, edge.bottom) else 56.dp
            Row(Modifier.fillMaxWidth().height(height).padding(start = start, end = end), verticalAlignment = Alignment.CenterVertically) {
                val hole = split?.hole
                if (hole != null) {
                    Row(Modifier.width(hole.left - AROUND_HOLE - start), verticalAlignment = Alignment.CenterVertically, content = leading)
                    Spacer(Modifier.width(hole.right - hole.left + AROUND_HOLE * 2))
                    Row(Modifier.weight(1f), horizontalArrangement = Arrangement.End, verticalAlignment = Alignment.CenterVertically, content = trailing)
                } else {
                    leading()
                    trailing()
                }
            }
        }
        if (tab != null && tab.loading && !tab.isNewTab) {
            LinearProgressIndicator(
                progress = { tab.progress / 100f },
                modifier = Modifier.fillMaxWidth().height(2.dp).align(if (position == BarPosition.TOP) Alignment.BottomCenter else Alignment.TopCenter),
                color = MaterialTheme.colorScheme.primary,
                trackColor = Color.Transparent,
                drawStopIndicator = {},
                gapSize = 0.dp,
            )
        }
    }
}

/** Champ d'adresse : affiche l'adresse ; un appui passe en saisie. `compact` : peu de place, à côté de la caméra. */
@Composable
private fun AddressField(model: AppModel, ui: UiState, tab: Tab?, colors: FrameColors, wide: Boolean, compact: Boolean, modifier: Modifier) {
    val settings by model.settings.settings.collectAsState()
    val shape = RoundedCornerShape(24.dp)
    Row(
        modifier
            .height(44.dp)
            .clip(shape)
            .background(colors.field)
            .then(if (ui.editing) Modifier else Modifier.clickable { ui.startEditing(tab) })
            .padding(start = 12.dp, end = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (ui.editing) {
            val focus = remember { FocusRequester() }
            val keyboard = LocalSoftwareKeyboardController.current
            TfIcon(R.drawable.ic_search, null, tint = colors.onFrameVariant, size = 20.dp)
            Spacer(Modifier.width(10.dp))
            BasicTextField(
                value = ui.editText,
                onValueChange = { ui.editText = it },
                modifier = Modifier.weight(1f).focusRequester(focus),
                singleLine = true,
                textStyle = MaterialTheme.typography.bodyLarge.copy(color = colors.onFrame),
                cursorBrush = SolidColor(MaterialTheme.colorScheme.primary),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go, autoCorrectEnabled = false),
                keyboardActions = KeyboardActions(onGo = {
                    model.browser.navigate(ui.editText.text, tab)
                    ui.editing = false
                    keyboard?.hide()
                }),
                decorationBox = { inner ->
                    Box(contentAlignment = Alignment.CenterStart) {
                        if (ui.editText.text.isEmpty()) {
                            Text("Rechercher ou saisir une adresse", color = colors.onFrameVariant, style = MaterialTheme.typography.bodyLarge, maxLines = 1)
                        }
                        inner()
                    }
                },
            )
            if (ui.editText.text.isNotEmpty()) {
                TfIconButton(R.drawable.ic_close, "Effacer", { ui.editText = ui.editText.copy(text = "") }, tint = colors.onFrameVariant)
            }
            LaunchedEffect(Unit) { focus.requestFocus() }
        } else {
            val secure = tab?.isSecure == true
            val icon = when {
                tab == null || tab.isNewTab -> R.drawable.ic_search
                tab.problem?.exception != null || tab.certificateAccepted -> R.drawable.ic_gpp_maybe
                tab.problem != null -> R.drawable.ic_error
                secure -> R.drawable.ic_lock
                else -> R.drawable.ic_info
            }
            TfIcon(icon, if (secure) "Connexion sécurisée" else null, tint = if (tab?.problem?.exception != null || tab?.certificateAccepted == true) MaterialTheme.colorScheme.error else colors.onFrameVariant, size = 18.dp)
            Spacer(Modifier.width(10.dp))
            val terms = tab?.let { Address.searchTerms(it.url, settings.forTab(it.incognito).searchPrefix()) }
            val text = when {
                tab == null || tab.isNewTab -> ""
                terms != null -> terms
                else -> Address.pretty(tab.url)
            }
            if (text.isEmpty()) {
                Text(if (compact) "Rechercher" else "Rechercher ou saisir une adresse", Modifier.weight(1f), color = colors.onFrameVariant, maxLines = 1, overflow = TextOverflow.Ellipsis, style = MaterialTheme.typography.bodyLarge)
            } else {
                // Le domaine en clair, le reste atténué (lisibilité, sécurité).
                val host = tab?.host.orEmpty()
                val styled = buildAnnotatedString {
                    if (terms == null && text.startsWith(host)) {
                        withStyle(SpanStyle(color = colors.onFrame)) { append(host) }
                        if (wide) withStyle(SpanStyle(color = colors.onFrameVariant)) { append(text.removePrefix(host)) }
                    } else {
                        withStyle(SpanStyle(color = colors.onFrame)) { append(text) }
                    }
                }
                Text(
                    styled, Modifier.weight(1f), maxLines = 1, overflow = TextOverflow.Ellipsis,
                    style = if (compact) MaterialTheme.typography.bodyMedium else MaterialTheme.typography.bodyLarge,
                )
            }
            // Mode lecture : proposé sur les articles.
            if (tab != null && (tab.readerable || tab.readerMode)) {
                TfIconButton(
                    R.drawable.ic_description,
                    if (tab.readerMode) "Quitter le mode lecture" else "Mode lecture",
                    { model.browser.toggleReader(tab) },
                    tint = if (tab.readerMode) MaterialTheme.colorScheme.primary else colors.onFrameVariant,
                )
            }
            if (tab != null && !tab.isNewTab && tab.url.startsWith("http")) ShieldButton(tab, settings.forTab(tab.incognito), colors) { ui.siteSheet = true }
            if (wide && tab != null && !tab.isNewTab) BookmarkStar(model, tab, colors)
        }
    }
}

@Composable
private fun BookmarkStar(model: AppModel, tab: Tab, colors: FrameColors) {
    var marked by remember(tab.url) { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(tab.url) { marked = model.library.isBookmarked(tab.url) }
    TfIconButton(
        if (marked) R.drawable.ic_star_fill else R.drawable.ic_star,
        if (marked) "Retirer des favoris" else "Ajouter aux favoris",
        { scope.launch { marked = model.library.toggleBookmark(tab.url, tab.title) } },
        tint = if (marked) MaterialTheme.colorScheme.primary else colors.onFrameVariant,
    )
}

/** Bouclier : publicités bloquées sur la page ; ouvre le panneau du site. */
@Composable
private fun ShieldButton(tab: Tab, settings: AppSettings, colors: FrameColors, onClick: () -> Unit) {
    val active = settings.adblockEnabled && !isExcepted(settings, tab.host)
    Row(
        Modifier.clip(RoundedCornerShape(16.dp)).clickable(onClick = onClick).padding(horizontal = 6.dp, vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        TfIcon(
            if (active) R.drawable.ic_shield_fill else R.drawable.ic_shield,
            "Bloqueur et mode sombre de ce site",
            tint = if (active) MaterialTheme.colorScheme.primary else colors.onFrameVariant,
            size = 20.dp,
        )
        if (active && tab.blocked > 0) {
            Spacer(Modifier.width(3.dp))
            Text(if (tab.blocked > 99) "99+" else tab.blocked.toString(), style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
        }
    }
}

/** Le site est-il dans les exceptions du bloqueur (lui ou un domaine parent) ? */
fun isExcepted(settings: AppSettings, host: String): Boolean {
    val h = host.lowercase().removePrefix("www.")
    return settings.adblockExceptions.any { e -> val x = e.lowercase().removePrefix("www."); h == x || h.endsWith(".$x") }
}

/** Bouton des onglets : leur nombre dans un carré arrondi (comme Chrome). */
@Composable
fun TabsCountButton(count: Int, modifier: Modifier = Modifier, onClick: () -> Unit) {
    IconButton(onClick = onClick, modifier = modifier) {
        val color = LocalContentColor.current
        Box(
            Modifier.size(22.dp).border(2.dp, color, RoundedCornerShape(6.dp)),
            contentAlignment = Alignment.Center,
        ) {
            Text(if (count > 99) ":D" else count.toString(), fontSize = if (count > 9) 10.sp else 12.sp, fontWeight = FontWeight.Bold, color = color)
        }
    }
}

/**
 * Glisser vers le haut sur le bouton des onglets : ferme l'onglet affiché
 * (le bouton suit le doigt et s'efface). Réglable (« glisser vers le haut pour fermer »).
 */
@Composable
private fun Modifier.swipeUpToClose(model: AppModel, tab: Tab?): Modifier {
    val settings = activeTabSettings(model)
    if (!settings.swipeUpCloseTab || tab == null) return this
    val browser = model.browser
    val offset = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val threshold = with(LocalDensity.current) { 36.dp.toPx() }
    return this
        .graphicsLayer {
            translationY = offset.value
            alpha = 1f - (-offset.value / (threshold * 2)).coerceIn(0f, 0.75f)
        }
        .pointerInput(tab.id) {
            var armed = false
            detectVerticalDragGestures(
                onDragStart = { armed = false },
                onDragEnd = {
                    val close = offset.value <= -threshold
                    scope.launch {
                        if (close) {
                            browser.close(tab)
                            if (browser.tabs.isEmpty()) browser.newTab()
                        }
                        offset.animateTo(0f)
                    }
                },
                onDragCancel = { scope.launch { offset.animateTo(0f) } },
            ) { change, amount ->
                change.consume()
                val next = (offset.value + amount * 0.7f).coerceIn(-threshold * 2, 0f)
                // Un retour au doigt au moment où relâcher fermera l'onglet.
                if (!armed && next <= -threshold) {
                    armed = true
                    haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                } else if (next > -threshold) {
                    armed = false
                }
                scope.launch { offset.snapTo(next) }
            }
        }
}

/**
 * Glisser sur la barre d'adresse (comme Chrome) : vers la gauche, l'onglet
 * suivant ; vers la droite, le précédent. Réglable (« glisser pour changer d'onglet »).
 */
@Composable
private fun Modifier.swipeBetweenTabs(model: AppModel, ui: UiState, tab: Tab?): Modifier {
    val settings = activeTabSettings(model)
    if (!settings.swipeTabs || tab == null || ui.editing) return this
    val browser = model.browser
    val offset = remember { Animatable(0f) }
    val scope = rememberCoroutineScope()
    val threshold = with(LocalDensity.current) { 72.dp.toPx() }
    return this
        .graphicsLayer { translationX = offset.value }
        .pointerInput(tab.id) {
            detectHorizontalDragGestures(
                onDragEnd = {
                    val delta = offset.value
                    scope.launch {
                        if (kotlin.math.abs(delta) > threshold) {
                            val tabs = browser.tabs.filter { it.incognito == tab.incognito }
                            val index = tabs.indexOfFirst { it.id == tab.id }
                            tabs.getOrNull(if (delta < 0) index + 1 else index - 1)?.let(browser::select)
                        }
                        offset.animateTo(0f)
                    }
                },
                onDragCancel = { scope.launch { offset.animateTo(0f) } },
            ) { change, amount ->
                change.consume()
                scope.launch { offset.snapTo(offset.value + amount * 0.6f) }
            }
        }
}

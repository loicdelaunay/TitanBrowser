package io.github.loicdelaunay.titanfox.ui

import android.app.Activity
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.layout.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.luminance
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.unit.dp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import io.github.loicdelaunay.titanfox.AppModel

/** Racine de l'interface : le navigateur, les écrans posés dessus, les dialogues. */
@Composable
fun BrowserApp(model: AppModel, posture: Posture, onExit: () -> Unit, ui: UiState = remember { UiState() }) {
    val browser = model.browser
    val snackbar = remember { SnackbarHostState() }
    val settings by model.settings.settings.collectAsState()
    LaunchedEffect(Unit) { browser.messages.collect { snackbar.showSnackbar(it, withDismissAction = true) } }
    // Nouvel onglet : le clavier va directement à la barre d'adresse (réglable).
    LaunchedEffect(Unit) {
        browser.newTabOpened.collect {
            if (model.settings.current.forTab(browser.active?.incognito == true).focusAddressOnNewTab) {
                ui.screen = null
                ui.menuOpen = false
                ui.startEditing(browser.active)
            }
        }
    }

    BackHandler {
        when {
            ui.menuOpen -> ui.menuOpen = false
            ui.editing -> ui.editing = false
            ui.screen == Screen.SETTINGS && ui.settingsSection != null -> ui.settingsSection = null
            ui.screen == Screen.TABS && ui.openGroupId != null -> ui.openGroupId = null
            ui.screen != null -> ui.screen = null
            !browser.back() -> onExit()
        }
    }

    // Icônes de la barre d'état lisibles sur le cadre (teinté, privé…).
    val colors = frameColors(browser.active, settings)
    val view = LocalView.current
    val lightBars = (if (ui.screen != null) MaterialTheme.colorScheme.surface else colors.frame).luminance() > 0.5f
    SideEffect {
        (view.context as? Activity)?.window?.let { window ->
            WindowCompat.getInsetsController(window, view).apply {
                isAppearanceLightStatusBars = lightBars
                isAppearanceLightNavigationBars = lightBars
            }
        }
    }

    // Bord à bord : la barre d'état s'efface ; glisser depuis le haut la rappelle un instant.
    LaunchedEffect(ui.statusHidden, view) {
        browser.statusHidden = ui.statusHidden
        val window = (view.context as? Activity)?.window ?: return@LaunchedEffect
        WindowCompat.getInsetsController(window, view).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            if (ui.statusHidden) hide(WindowInsetsCompat.Type.statusBars()) else if (!browser.fullscreen) show(WindowInsetsCompat.Type.statusBars())
        }
    }

    // Grille des onglets, réglages… : la page est cachée, pas d'aperçu à en prendre.
    SideEffect { browser.pageCovered = { ui.screen != null } }

    // Navigation privée (onglet affiché, ou onglets privés de la grille) : clavier en mode privé.
    val incognitoKeyboard = browser.active?.incognito == true || (ui.screen == Screen.TABS && ui.privateTabs)

    CompositionLocalProvider(LocalAppModel provides model, LocalStatusHidden provides ui.statusHidden) { IncognitoKeyboard(incognitoKeyboard) { Box(Modifier.fillMaxSize()) {
        BrowserLayout(model, ui, posture)
        AnimatedVisibility(ui.screen != null, enter = fadeIn() + slideInVertically { it / 12 }, exit = fadeOut() + slideOutVertically { it / 12 }) {
            val close = { ui.screen = null }
            Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.surface) {
                Box(Modifier.windowInsetsPadding(WindowInsets.safeDrawing)) {
                    when (ui.screen) {
                        Screen.TABS -> TabGrid(model, ui)
                        Screen.HISTORY -> HistoryScreen(model, close)
                        Screen.BOOKMARKS -> BookmarksScreen(model, close)
                        Screen.SYNCED -> SyncedTabsScreen(model, ui, close)
                        Screen.SETTINGS -> SettingsScreen(model, ui, close)
                        Screen.DOWNLOADS -> DownloadsScreen(model, ui, close)
                        null -> {}
                    }
                }
            }
        }
        // Une capture copie l'écran : rien ne doit recouvrir la page.
        if (!browser.capture.running) {
            EdgePrompt(model, ui, Modifier.align(Alignment.TopEnd).windowInsetsPadding(WindowInsets.safeDrawing))
            UpdateToast(model, Modifier.align(Alignment.TopEnd).windowInsetsPadding(WindowInsets.safeDrawing))
            SnackbarHost(snackbar, Modifier.align(Alignment.BottomCenter).windowInsetsPadding(WindowInsets.safeDrawing).padding(bottom = 64.dp))
        }
        Dialogs(model, ui)
        UserScriptPrompt(model)
    } } }
}

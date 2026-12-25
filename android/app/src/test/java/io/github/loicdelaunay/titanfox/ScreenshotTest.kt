package io.github.loicdelaunay.titanfox

import android.app.Application
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.isSelectable
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onLast
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.longClick
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.github.takahirom.roborazzi.captureRoboImage
import com.github.takahirom.roborazzi.captureScreenRoboImage
import io.github.loicdelaunay.titanfox.browser.Browser
import io.github.loicdelaunay.titanfox.browser.NEW_TAB_URL
import io.github.loicdelaunay.titanfox.browser.NetworkOptimizer
import io.github.loicdelaunay.titanfox.browser.Tab
import io.github.loicdelaunay.titanfox.sync.RemoteTabs
import io.github.loicdelaunay.titanfox.sync.RemoteView
import io.github.loicdelaunay.titanfox.sync.SyncManager
import io.github.loicdelaunay.titanfox.sync.TabEntryJson
import io.github.loicdelaunay.titanfox.sync.TabSetJson
import io.github.loicdelaunay.titanfox.theme.TitanFoxTheme
import io.github.loicdelaunay.titanfox.ui.BrowserApp
import io.github.loicdelaunay.titanfox.ui.CameraHole
import io.github.loicdelaunay.titanfox.ui.LocalCameraHole
import io.github.loicdelaunay.titanfox.ui.LocalStatusPreview
import io.github.loicdelaunay.titanfox.browser.MediaState
import io.github.loicdelaunay.titanfox.ui.LocalMediaPreview
import io.github.loicdelaunay.titanfox.ui.LocalPagePlaceholder
import io.github.loicdelaunay.titanfox.ui.Posture
import io.github.loicdelaunay.titanfox.ui.Screen
import io.github.loicdelaunay.titanfox.ui.UiState
import io.github.loicdelaunay.titanfox.update.Release
import io.github.loicdelaunay.titanfox.update.Updater
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import uniffi.titanfox_core_ffi.AccountUsage
import uniffi.titanfox_core_ffi.ServerInfo
import uniffi.titanfox_core_ffi.Bookmark
import uniffi.titanfox_core_ffi.Device
import uniffi.titanfox_core_ffi.HistoryEntry
import uniffi.titanfox_core_ffi.OptimizeSavings
import uniffi.titanfox_core_ffi.OptimizeTrouble

/** Bibliothèque en mémoire pour les captures. */
private class FakeLibrary : Library {
    private val sites = listOf(
        "Wikipédia" to "https://fr.wikipedia.org/", "YouTube" to "https://www.youtube.com/", "Le Monde" to "https://www.lemonde.fr/",
        "GitHub" to "https://github.com/", "Météo-France" to "https://meteofrance.com/", "Twitch" to "https://www.twitch.tv/",
        "Reddit" to "https://www.reddit.com/", "Mozilla" to "https://www.mozilla.org/",
    )
    override fun recordVisit(url: String, title: String) {}
    override fun setTitle(url: String, title: String) {}
    override suspend fun history(query: String, limit: Int) = sites.mapIndexed { i, (t, u) -> HistoryEntry(i.toLong(), u, t, 1_765_600_000L - i * 7_000L, 10L - i) }
        .filter { query.isEmpty() || it.title.contains(query, true) || it.url.contains(query, true) }.take(limit)
    override suspend fun topSites(limit: Int) = history("", limit)
    override suspend fun bookmarks(query: String, limit: Int) = sites.take(4).mapIndexed { i, (t, u) -> Bookmark(i.toLong(), u, t, if (i < 2) "" else "Actualités", 0, i.toLong()) }
    override suspend fun isBookmarked(url: String) = url.contains("android")
    override suspend fun toggleBookmark(url: String, title: String) = true
    override suspend fun removeBookmark(url: String) {}
    override suspend fun deleteHistory(id: Long) {}
    override suspend fun clearHistory() {}
}

/** Fausse page web (Robolectric ne dessine pas les WebView). */
@Composable
private fun FakePage(tab: Tab) {
    val accent = tab.themeColor?.let { Color(it) } ?: Color(0xFF5F6368)
    Column(Modifier.fillMaxSize().background(Color.White)) {
        Box(Modifier.fillMaxWidth().height(120.dp).background(accent), contentAlignment = androidx.compose.ui.Alignment.BottomStart) {
            Text(tab.displayTitle, Modifier.padding(16.dp), color = Color.White, fontSize = 22.sp, fontWeight = FontWeight.Bold)
        }
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
            listOf(0.9f, 0.75f, 0.95f, 0.6f, 0.85f, 0.7f).forEach { w ->
                Box(Modifier.fillMaxWidth(w).height(12.dp).clip(RoundedCornerShape(6.dp)).background(Color(0xFFE3E3E8)))
            }
            Spacer(Modifier.height(8.dp))
            Box(Modifier.fillMaxWidth().height(160.dp).clip(RoundedCornerShape(16.dp)).background(accent.copy(alpha = 0.18f)))
            listOf(0.8f, 0.9f, 0.5f).forEach { w ->
                Box(Modifier.fillMaxWidth(w).height(12.dp).clip(RoundedCornerShape(6.dp)).background(Color(0xFFE3E3E8)))
            }
        }
    }
}

/** Aperçu de page pour la grille des onglets. */
private fun thumbnail(color: Int): Bitmap {
    val bitmap = Bitmap.createBitmap(360, 640, Bitmap.Config.ARGB_8888)
    val canvas = Canvas(bitmap)
    canvas.drawColor(android.graphics.Color.WHITE)
    val paint = Paint().apply { this.color = color }
    canvas.drawRect(0f, 0f, 360f, 150f, paint)
    paint.color = 0xFFE3E3E8.toInt()
    for (i in 0 until 8) canvas.drawRoundRect(24f, 190f + i * 44f, 24f + 300f - (i % 3) * 60f, 214f + i * 44f, 12f, 12f, paint)
    return bitmap
}

@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [36], application = Application::class)
class ScreenshotTest {
    @get:Rule
    val compose = createComposeRule()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    private fun model(settings: AppSettings = AppSettings(), newTab: Boolean = false, private: Boolean = false, optimizer: NetworkOptimizer? = null, prompt: Boolean = false): AppModel {
        val context = RuntimeEnvironment.getApplication()
        val store = SettingsStore(context).also { it.replaceFromSync(if (prompt) settings else settings.copy(edgePromptDone = true)) }
        val library = FakeLibrary()
        val browser = Browser({ store.current }, library)
        fun tab(url: String, title: String, color: Int?, select: Boolean = false, incognito: Boolean = false) =
            browser.newTab(url, select = select, title = title, incognito = incognito).apply {
                themeColor = color
                thumbnail = thumbnail(color ?: 0xFF5F6368.toInt())
            }
        tab("https://fr.wikipedia.org/wiki/Renard_roux", "Renard roux — Wikipédia", null)
        tab("https://developer.android.com/develop/ui/compose", "Jetpack Compose | Android Developers", 0xFF3DDC84.toInt(), select = !newTab)
        tab("https://www.youtube.com/", "YouTube", 0xFFFF0033.toInt())
        tab("https://github.com/loicdelaunay/TitanBrowser", "loicdelaunay/TitanBrowser", 0xFF1F2328.toInt())
        tab("https://www.lemonde.fr/", "Le Monde.fr — Actualités", 0xFF2A303B.toInt())
        if (newTab) browser.newTab(NEW_TAB_URL, select = true)
        if (private) {
            tab("https://www.qwant.com/?q=cadeaux", "cadeaux - Qwant", null, incognito = true)
            browser.newTab(NEW_TAB_URL, select = true, incognito = true)
        }
        val sync = SyncManager(context, { null }, store, browser, scope)
        val updater = Updater(context, store, scope)
        // Catalogue des listes et règles : le cœur Rust (rien n'est téléchargé : pas d'apply()).
        val content = io.github.loicdelaunay.titanfox.browser.PageContent(context.cacheDir)
        return AppModel(store, browser, library, sync, updater, content, optimizer = optimizer)
    }

    private fun show(model: AppModel, posture: Posture = Posture(), ui: UiState = UiState(), media: MediaState? = null, hole: CameraHole? = null) {
        compose.setContent {
            val settings = model.settings.current
            CompositionLocalProvider(LocalPagePlaceholder provides { tab -> FakePage(tab) }, LocalMediaPreview provides media, LocalCameraHole provides hole, LocalStatusPreview provides ("18:42" to 82)) {
                TitanFoxTheme(settings) {
                    Box {
                        BrowserApp(model, posture, onExit = {}, ui = ui)
                        // La caméra, comme sur l'appareil.
                        if (hole != null) Box(Modifier.offset(hole.left, hole.bottom - (hole.right - hole.left)).size(hole.right - hole.left).clip(CircleShape).background(Color.Black))
                    }
                }
            }
        }
        compose.waitForIdle()
    }

    private fun shot(name: String) = compose.onRoot().captureRoboImage("src/test/snapshots/$name.png")

    private fun screen(name: String) = captureScreenRoboImage("src/test/snapshots/$name.png")

    // --- Bord à bord ---------------------------------------------------------------

    private val middle = CameraHole(191.dp, 220.dp, 42.dp)
    private val edge = AppSettings(edgeToEdge = true)

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun edge_phone() {
        show(model(edge), hole = middle)
        shot("edge_phone")
    }

    @Test
    @Config(qualifiers = "w360dp-h780dp-night-xxhdpi")
    fun edge_small_phone() {
        show(model(edge.copy(themeMode = "dark")), hole = CameraHole(166.dp, 194.dp, 38.dp))
        shot("edge_small_phone")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun edge_phone_editing() {
        val model = model(edge)
        show(model, ui = UiState().apply { startEditing(model.browser.active) }, hole = middle)
        shot("edge_phone_editing")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun edge_phone_bottom() {
        show(model(edge.copy(narrow = LayoutPrefs(bar = BarPosition.BOTTOM))), hole = middle)
        shot("edge_phone_bottom")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun edge_unfolded() {
        show(model(edge), hole = CameraHole(785.dp, 812.dp, 40.dp))
        shot("edge_unfolded")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun edge_prompt() {
        val model = model(prompt = true)
        show(model, hole = middle)
        shot("edge_prompt")
        compose.onNodeWithText("Essayer").performClick()
        compose.waitForIdle()
        assertTrue(model.settings.current.edgeToEdge && model.settings.current.edgePromptDone)
    }

    // --- Téléphone ---------------------------------------------------------------

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_top() {
        show(model())
        shot("phone_top")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-night-xxhdpi")
    fun phone_top_dark() {
        show(model(AppSettings(themeMode = "dark")))
        shot("phone_top_dark")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_bottom() {
        show(model(AppSettings(narrow = LayoutPrefs(bar = BarPosition.BOTTOM))))
        shot("phone_bottom")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_new_tab() {
        show(model(newTab = true))
        shot("phone_new_tab")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_tab_grid() {
        show(model(), ui = UiState().apply { screen = Screen.TABS })
        shot("phone_tab_grid")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_private() {
        show(model(private = true))
        shot("phone_private")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_menu() {
        show(model(), ui = UiState().apply { menuOpen = true })
        screen("phone_menu")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_editing() {
        val m = model()
        val ui = UiState()
        show(m, ui = ui)
        compose.runOnUiThread { ui.startEditing(m.browser.active) }
        compose.waitForIdle()
        shot("phone_editing")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_settings_layout() {
        show(model(), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "layout" })
        shot("phone_settings_layout")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_sync_sign_in() {
        show(model(), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "sync" })
        shot("phone_sync_sign_in")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_synced_tabs() {
        val m = model()
        m.sync.preview(
            SyncManager.State(
                signedIn = true, login = "loic", server = "https://sync.exemple.fr",
                remote = RemoteView(
                    devices = listOf(
                        RemoteTabs("tabs", "pc", System.currentTimeMillis() - 120_000, TabSetJson(
                            device = "PC du salon", platform = "windows", updated = System.currentTimeMillis() - 120_000,
                            tabs = listOf(
                                TabEntryJson("https://www.twitch.tv/", "Twitch"),
                                TabEntryJson("https://github.com/loicdelaunay/TitanBrowser", "loicdelaunay/TitanBrowser", active = true),
                                TabEntryJson("https://fr.wikipedia.org/wiki/Renard", "Renard — Wikipédia"),
                            ),
                        )),
                    ),
                    sessions = listOf(RemoteTabs("sessions", "s1", 0, TabSetJson(name = "Vacances en Bretagne", device = "PC du salon", updated = System.currentTimeMillis() - 86_400_000 * 3,
                        tabs = listOf(TabEntryJson("https://www.sncf-connect.com/", "SNCF Connect"), TabEntryJson("https://meteofrance.com/", "Météo-France"))))),
                ),
            ),
        )
        show(m, ui = UiState().apply { screen = Screen.SYNCED })
        shot("phone_synced_tabs")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_sync_account() {
        val m = model()
        m.sync.preview(
            SyncManager.State(
                signedIn = true, login = "loic", server = "https://sync.exemple.fr", status = SyncManager.Status.Synced(System.currentTimeMillis() - 30_000),
                usage = AccountUsage(3_400_000u, 1200u, 200_000_000u),
                info = ServerInfo("Serveur de la maison", "0.5.21", "invite"),
                devices = listOf(
                    Device("a", "Galaxy Z Fold7", "android", System.currentTimeMillis(), true),
                    Device("b", "PC du salon", "windows", System.currentTimeMillis() - 600_000, false),
                ),
            ),
        )
        show(m, ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "sync" })
        shot("phone_sync_account")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_update_toast() {
        val m = model()
        m.updater.preview(Release("0.5.0", "Première version Android de TitanFox, avec la synchronisation et les pliables.\n\n### Nouveautés\n- Application Android\n- Mode table des pliables", "", 0, ""))
        show(m)
        shot("phone_update_toast")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_adblock_settings() {
        show(model(AppSettings(adblockExceptions = listOf("lemonde.fr"), userFilters = listOf("||pub.exemple.fr^", "lemonde.fr##.bandeau-abonnement", "||casino.example^\$document"))), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "adblock" })
        shot("phone_adblock_settings")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_dark_settings() {
        val dark = DarkModePrefs(enabled = true, antiWhiteFlash = true, scheduleEnabled = true, sites = mapOf("github.com" to SiteDarkRule(state = "force_off")))
        show(model(AppSettings(darkMode = dark)), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "dark" })
        shot("phone_dark_settings")
    }

    private fun problem(tab: Tab?, problem: io.github.loicdelaunay.titanfox.browser.PageProblem) {
        tab!!.problem = problem
        tab.url = problem.url
        tab.themeColor = null
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_problem_insecure() {
        val m = model()
        problem(m.browser.active, io.github.loicdelaunay.titanfox.browser.PageProblem.insecure("http://exemple.fr/connexion", m.browser.exceptions, false)!!)
        show(m)
        shot("phone_problem_insecure")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-night-xxhdpi")
    fun phone_problem_offline() {
        val m = model(AppSettings(themeMode = "dark"))
        problem(m.browser.active, io.github.loicdelaunay.titanfox.browser.PageProblem.network("https://www.lemonde.fr/", "net::ERR_INTERNET_DISCONNECTED"))
        show(m)
        shot("phone_problem_offline")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-night-xhdpi")
    fun unfolded_problem_certificate() {
        val m = model(AppSettings(themeMode = "dark"))
        problem(
            m.browser.active,
            io.github.loicdelaunay.titanfox.browser.PageProblem(
                io.github.loicdelaunay.titanfox.browser.ProblemKind.CERTIFICATE, "https://nas.exemple.fr:8443/", "ERR_CERT_INVALID",
                "Son certificat n'est pas signé par une autorité reconnue, ce qui est courant pour une box ou un serveur personnel.", "cert:nas.exemple.fr:ab",
            ),
        )
        show(m)
        shot("unfolded_problem_certificate")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_site_sheet() {
        val m = model()
        m.browser.active?.apply { blocked = 14; pageIsDark = false; darkApplied = true }
        show(m, ui = UiState().apply { siteSheet = true })
        screen("phone_site_sheet")
    }

    // --- Pliable déplié / tablette -------------------------------------------------

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_strip() {
        show(model())
        shot("unfolded_strip")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_strip_bottom() {
        show(model(AppSettings(wide = LayoutPrefs(bar = BarPosition.BOTTOM, tabs = TabsLayout.STRIP, tabsPosition = BarPosition.BOTTOM))))
        shot("unfolded_strip_bottom")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_side() {
        show(model(AppSettings(wide = LayoutPrefs(tabs = TabsLayout.SIDE))))
        shot("unfolded_side")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings() {
        show(model(), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "layout" })
        shot("unfolded_settings")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings_foldable() {
        show(model(AppSettings(bookStyle = BookStyle.SPLIT)), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "layout" })
        compose.onNodeWithText("Masquer les barres en défilant").performScrollTo()
        compose.waitForIdle()
        shot("unfolded_settings_foldable")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_tabletop() {
        // Charnière horizontale au milieu (pixels : densité 2).
        show(model(), Posture(tabletop = true, hinge = Rect(0f, 690f, 1682f, 712f)))
        shot("unfolded_tabletop")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_book() {
        show(model(), Posture(book = true, hinge = Rect(830f, 0f, 852f, 1402f)))
        shot("unfolded_book")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_book_split() {
        // Deux pages : YouTube à côté de l'onglet actif (Compose).
        val m = model(AppSettings(bookStyle = BookStyle.SPLIT))
        m.browser.showBeside(m.browser.tabs.first { it.title == "YouTube" })
        show(m, Posture(book = true, hinge = Rect(830f, 0f, 852f, 1402f)))
        shot("unfolded_book_split")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_book_split_pick() {
        // Déplié à plat, rien à côté encore : choix de l'onglet.
        show(
            model(AppSettings(bookTrigger = BookTrigger.UNFOLDED, bookStyle = BookStyle.SPLIT)),
            Posture(hinge = Rect(841f, 0f, 841f, 1402f), verticalFold = true),
        )
        shot("unfolded_book_split_pick")
    }

    // --- Groupes, appui long, dispositions à portée de pouce, pupitre ----------------

    /** Groupe « Travail » (Compose + GitHub) et groupe replié (Le Monde). */
    private fun grouped(settings: AppSettings = AppSettings()): AppModel {
        val m = model(settings)
        val b = m.browser
        val work = b.newGroup(b.tabs.first { it.title.startsWith("Jetpack") }, "Travail")
        b.moveIntoGroup(b.tabs.first { it.title.startsWith("loicdelaunay") }, work)
        val news = b.newGroup(b.tabs.first { it.title.startsWith("Le Monde") }, "Actu")
        b.toggleCollapsed(news)
        return m
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_groups_strip() {
        show(grouped())
        shot("unfolded_groups_strip")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_side_right() {
        show(grouped(AppSettings(wide = LayoutPrefs(tabs = TabsLayout.SIDE, tabsSide = Side.RIGHT))))
        shot("unfolded_side_right")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_thumbs() {
        show(grouped(AppSettings(wide = LayoutPrefs(thumbBar = true))))
        shot("unfolded_thumbs")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_side_by_side() {
        val m = model()
        m.browser.showBeside(m.browser.tabs.first { it.title == "YouTube" })
        show(m)
        shot("unfolded_side_by_side")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_tabs_groups() {
        show(grouped(), ui = UiState().apply { screen = Screen.TABS })
        shot("phone_tabs_groups")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_tabs_group_open() {
        val m = grouped()
        show(m, ui = UiState().apply { screen = Screen.TABS; openGroupId = m.browser.groups.first().id })
        shot("phone_tabs_group_open")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_tab_menu() {
        show(grouped())
        compose.onNodeWithText("YouTube").performTouchInput { longClick() }
        compose.waitForIdle()
        screen("unfolded_tab_menu")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_tabletop_remote() {
        // Vidéo de la page : 1 min 23 sur 4 min 5, en lecture.
        val media = MediaState(paused = false, time = 83.0, duration = 245.0, muted = false, rate = 1.0, video = true)
        show(grouped(), Posture(tabletop = true, hinge = Rect(0f, 690f, 1682f, 712f)), media = media)
        compose.mainClock.advanceTimeBy(1_000)
        shot("unfolded_tabletop_remote")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings_advanced() {
        show(model(), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "layout" })
        compose.onNodeWithText("Avancé").performScrollTo().performClick()
        compose.waitForIdle()
        compose.onNodeWithText("Mode table : boutons d'action").performScrollTo()
        compose.waitForIdle()
        shot("unfolded_settings_advanced")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_new_tab_focus() {
        val m = model()
        val ui = UiState()
        show(m, ui = ui)
        compose.runOnIdle { m.browser.newTab() }
        compose.waitForIdle()
        // Le nouvel onglet met le clavier dans la barre d'adresse.
        org.junit.Assert.assertTrue("barre d'adresse en saisie", ui.editing)
        compose.runOnIdle {
            m.settings.update { it.copy(focusAddressOnNewTab = false) }
            ui.editing = false
            m.browser.newTab()
        }
        compose.waitForIdle()
        org.junit.Assert.assertFalse("réglage désactivé : pas de saisie", ui.editing)
    }

    // --- Menu au doigt, téléchargements, autorisations, mode lecture ------------------

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_link_menu_finger() {
        val m = model()
        show(m)
        compose.runOnIdle { m.browser.linkMenu = io.github.loicdelaunay.titanfox.browser.LinkMenu("https://fr.wikipedia.org/wiki/Renard_polaire", null, false, 380, 1100) }
        compose.waitForIdle()
        screen("phone_link_menu_finger")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_downloads() {
        show(model(), ui = UiState().apply { screen = Screen.DOWNLOADS })
        shot("phone_downloads")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings_downloads() {
        show(model(AppSettings(downloadAsk = true)), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "downloads" })
        shot("unfolded_settings_downloads")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings_reader() {
        show(model(AppSettings(readerSites = listOf("www.lemonde.fr"))), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "reader" })
        shot("unfolded_settings_reader")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings_private() {
        val private = PrivatePrefs(searchEngine = "qwant", adblockEnabled = false, autoplay = Autoplay.NEVER)
        show(model(AppSettings(privateOwnSettings = true, privateSettings = private)), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "private" })
        shot("unfolded_settings_private")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings_layout_private() {
        val private = AppSettings().layoutSettings().copy(narrow = LayoutPrefs(bar = BarPosition.BOTTOM), wideOwnLayout = false)
        show(model(AppSettings(privateOwnLayout = true, privateLayout = private)), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "layout" })
        // L'onglet, pas l'entrée « Navigation privée » du menu des réglages.
        compose.onNode(hasText("Navigation privée") and isSelectable()).performClick()
        compose.waitForIdle()
        shot("unfolded_settings_layout_private")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings_performance() {
        val ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "performance" }
        show(model(AppSettings(sleepBackgroundAfter = 300, backgroundLivePages = 1)), ui = ui)
        compose.onNodeWithText("Avancé").performScrollTo().performClick()
        compose.waitForIdle()
        shot("unfolded_settings_performance")
    }

    private fun optimized(trouble: OptimizeTrouble?, signedIn: Boolean = true, level: OptimizeLevel = OptimizeLevel.BALANCED): AppModel {
        val optimizer = NetworkOptimizer(FakeImageServer(trouble, OptimizeSavings(48_300_000u, 11_200_000u)))
        optimizer.refresh()
        val m = model(AppSettings(optimize = true, optimizeLevel = level), optimizer = optimizer)
        m.sync.preview(SyncManager.State(signedIn = signedIn, login = "loic", server = "https://sync.exemple.fr"))
        return m
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_optimize() {
        show(optimized(null), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "performance" })
        compose.onNodeWithText("Images réduites par sync.exemple.fr").assertExists()
        shot("phone_optimize")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-night-xxhdpi")
    fun phone_optimize_unreachable_dark() {
        show(optimized(OptimizeTrouble.UNREACHABLE, level = OptimizeLevel.MAXIMUM), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "performance" })
        compose.onNodeWithText("Serveur injoignable").assertExists()
        shot("phone_optimize_unreachable_dark")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_optimize_without_account() {
        val ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "performance" }
        show(optimized(null, signedIn = false), ui = ui)
        shot("phone_optimize_without_account")
        compose.onNodeWithText("Se connecter à un serveur de synchronisation").performClick()
        compose.waitForIdle()
        org.junit.Assert.assertEquals("sync", ui.settingsSection)
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun the_menu_switches_the_optimization_and_leads_to_the_account() {
        val m = model()
        val ui = UiState().apply { menuOpen = true }
        show(m, ui = ui)
        compose.onNodeWithText("Activer l'optimisation réseau").performScrollTo().performClick()
        compose.waitForIdle()
        org.junit.Assert.assertTrue(m.settings.current.optimize)
        org.junit.Assert.assertEquals(Screen.SETTINGS to "sync", ui.screen to ui.settingsSection)
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings_privacy() {
        show(model(AppSettings(userAgent = "custom", customUserAgent = "Mozilla/5.0 (Test)")), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "privacy" })
        shot("unfolded_settings_privacy")
    }

    @Test
    @Config(qualifiers = "w841dp-h701dp-xhdpi")
    fun unfolded_settings_addons() {
        show(model(), ui = UiState().apply { screen = Screen.SETTINGS; settingsSection = "addons" })
        // Le bouton de l'addon, pas le titre de l'écran.
        compose.onAllNodesWithText("Réglages").onLast().performClick()
        compose.waitForIdle()
        shot("unfolded_settings_addons")
    }

    @Test
    @Config(qualifiers = "w411dp-h891dp-xxhdpi")
    fun phone_reader_button() {
        val m = model()
        m.browser.active?.readerable = true
        show(m)
        shot("phone_reader_button")
    }
}

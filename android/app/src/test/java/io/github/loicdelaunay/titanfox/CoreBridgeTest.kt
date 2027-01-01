package io.github.loicdelaunay.titanfox

import io.github.loicdelaunay.titanfox.sync.CycleResponseJson
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import io.github.loicdelaunay.titanfox.browser.Address
import io.github.loicdelaunay.titanfox.update.compareVersions
import uniffi.titanfox_core_ffi.Core
import uniffi.titanfox_core_ffi.CoreException
import uniffi.titanfox_core_ffi.SessionTabRecord
import uniffi.titanfox_core_ffi.accountLogin
import uniffi.titanfox_core_ffi.palette
import uniffi.titanfox_core_ffi.userAgent

/**
 * Le cœur Rust appelé par les mêmes liaisons Kotlin que l'application
 * (bibliothèque compilée pour la machine de test, chargée par JNA).
 */
class CoreBridgeTest {
    @Test
    fun palette_comes_from_rust() {
        val light = palette(0x6750A4u, false, "tonal", "standard")
        val dark = palette(0x6750A4u, true, "tonal", "standard")
        assertEquals(0xFFu, light.primary shr 24)
        assertNotEquals(light.surface, dark.surface)
    }

    @Test
    fun user_agent_presets_come_from_rust() {
        val webview = "Mozilla/5.0 (Linux; Android 16; Pixel 11 Pro Build/X; wv) AppleWebKit/537.36 (KHTML, like Gecko) " +
            "Version/4.0 Chrome/151.0.7000.12 Mobile Safari/537.36"
        val chrome = userAgent("chrome", "", webview, false)!!
        assertEquals("Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/151.0.0.0 Mobile Safari/537.36", chrome.userAgent)
        assertEquals("Google Chrome", chrome.brands.first().brand)
        assertEquals("151.0.0.0", chrome.brands.first().fullVersion)
        assertTrue(chrome.mobile)
        // Version pour ordinateur : Chrome de bureau, sans indices « mobile ».
        val desktop = userAgent("chrome", "", webview, true)!!
        assertTrue(desktop.userAgent.contains("(X11; Linux x86_64)"))
        assertEquals(false, desktop.mobile)
        // Firefox n'a pas d'indices client ; « engine » garde la WebView.
        assertTrue(userAgent("firefox", "", webview, false)!!.brands.isEmpty())
        assertEquals(null, userAgent("engine", "", webview, false))
        assertEquals("Mon/1.0", userAgent("custom", " Mon/1.0 ", webview, false)!!.userAgent)
    }

    @Test
    fun local_database_round_trip() {
        val dir = Files.createTempDirectory("titanfox-core").toFile()
        val core = Core(dir.path)
        core.recordVisit("https://exemple.fr/", "Exemple", 1_700_000_000)
        assertEquals("Exemple", core.history("", 10u).first().title)
        core.addBookmark("https://exemple.fr/", "Exemple", "", 1)
        assertTrue(core.isBookmarked("https://exemple.fr/"))
        core.saveSession(listOf(SessionTabRecord("https://exemple.fr/", "Exemple", true, null)), emptyList())
        assertEquals(1, core.loadSession().size)
        core.updateSharedSettings("""{"theme_mode":"dark"}""")
        assertTrue(core.sharedSettings().contains("dark"))
        dir.deleteRecursively()
    }

    @Test
    fun errors_carry_code_and_french_detail() {
        // Aucun serveur sur ce port : erreur lisible, pas d'exception brute.
        val error = runCatching { accountLogin("http://127.0.0.1:9", "a", "b", "test") }.exceptionOrNull()
        assertTrue(error is CoreException.Failed)
        assertTrue((error as CoreException.Failed).detail.isNotBlank())
    }

    @Test
    fun cycle_response_parses() {
        val json = """{"effects":[{"type":"mirrorNavigate","tabId":3,"url":"https://a/"},{"type":"dataChanged"}],"mirror":{"revision":4,"base":[],"keys":{"k":3}},"again":false,"pulled":2,"pushed":1}"""
        val response = JSON.decodeFromString<CycleResponseJson>(json)
        assertEquals(3L, response.effects.first().tabId)
        assertEquals(mapOf("k" to 3L), response.mirror.keys)
    }
}

/** Barre d'adresse et versions (android.net.Uri : Robolectric). */
@org.junit.runner.RunWith(org.robolectric.RobolectricTestRunner::class)
@org.robolectric.annotation.Config(sdk = [36], application = android.app.Application::class)
class AddressTest {
    @Test
    fun a_long_address_cut_by_a_terminal_still_opens() {
        val address = "https://accounts.google.com/o/oauth2/auth?response_type=code&client_id=32555940559.apps.googleusercontent.com" +
            "&redirect_uri=http%3A%2F%2Flocalhost%3A8085%2F&scope=openid+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fuserinfo.email&state=ENa7&code_challenge=wLuo"
        for (space in listOf(" ", "\n", "\r\n    ")) assertEquals(address, Address.resolve(address.chunked(80).joinToString(space), "https://www.google.com/search?q="))
    }

    @Test
    fun other_entries_keep_their_meaning() {
        assertEquals("https://a.fr/mon%20fichier.pdf", Address.resolve("https://a.fr/mon fichier.pdf", "https://www.google.com/search?q="))
        assertEquals("https://exemple.fr/page", Address.resolve(" exemple.fr/page ", "https://www.google.com/search?q="))
        assertEquals("https://www.google.com/search?q=m%C3%A9t%C3%A9o%20Paris", Address.resolve("météo Paris", "https://www.google.com/search?q="))
    }

    @Test
    fun addresses_and_versions() {
        val search = "https://duckduckgo.com/?q="
        assertEquals("https://exemple.fr", Address.resolve("exemple.fr", search))
        assertEquals("http://192.168.1.10:8787", Address.resolve("192.168.1.10:8787", search))
        assertEquals("http://localhost:3000/a", Address.resolve("localhost:3000/a", search))
        assertEquals(search + "renard%20roux", Address.resolve("renard roux", search))
        assertEquals("exemple.fr/a", Address.pretty("https://www.exemple.fr/a/"))
        assertTrue(compareVersions("0.5.0", "0.4.12") > 0)
        assertTrue(compareVersions("0.5.0", "0.5.0") == 0)
    }
}

/** Groupes d'onglets enregistrés par le cœur Rust et retrouvés au démarrage suivant. */
@org.junit.runner.RunWith(org.robolectric.RobolectricTestRunner::class)
@org.robolectric.annotation.Config(sdk = [36], application = android.app.Application::class)
class TabGroupSessionTest {
    private object NoStorage : io.github.loicdelaunay.titanfox.browser.BrowserStorage {
        override fun recordVisit(url: String, title: String) {}
        override fun setTitle(url: String, title: String) {}
    }

    @Test
    fun closing_a_tab_shows_the_chosen_one() {
        fun shown(choice: AfterClose): String? {
            val browser = io.github.loicdelaunay.titanfox.browser.Browser({ AppSettings(afterClose = choice) }, NoStorage)
            val (a, _, c, d) = listOf("a", "b", "c", "d").map { browser.newTab("https://$it.fr/", title = it, select = false) }
            listOf(d, a, c).forEach(browser::select)
            browser.close(c)
            return browser.active?.title
        }
        assertEquals("d", shown(AfterClose.AUTO))
        assertEquals("d", shown(AfterClose.RIGHT))
        assertEquals("b", shown(AfterClose.LEFT))
        assertEquals("a", shown(AfterClose.LAST_USED))
    }

    @Test
    fun tab_groups_survive_a_restart() {
        val dir = Files.createTempDirectory("titanfox-groups").toFile()
        val first = io.github.loicdelaunay.titanfox.browser.Browser({ AppSettings() }, NoStorage)
        val tab = first.newTab("https://exemple.fr/", title = "Exemple")
        first.newTab("https://autre.fr/", title = "Autre")
        val group = first.newGroup(tab, "Travail")
        first.toggleCollapsed(group)
        val core = Core(dir.path)
        core.saveSession(first.sessionTabs(), first.sessionGroups())

        val second = io.github.loicdelaunay.titanfox.browser.Browser({ AppSettings() }, NoStorage)
        second.restore(core.loadSession(), core.loadSessionGroups())
        val restored = second.groups.single()
        assertEquals("Travail", restored.title)
        assertEquals(group.color, restored.color)
        assertTrue(restored.collapsed)
        assertEquals(listOf("Exemple"), second.tabsIn(restored).map { it.title })
        dir.deleteRecursively()
    }
}

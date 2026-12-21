package io.github.loicdelaunay.titanfox

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/** Réglages propres à la navigation privée. */
class SettingsTest {
    @Test
    fun classic_tabs_use_the_classic_settings() {
        val s = AppSettings(searchEngine = "google", privateOwnSettings = true)
        assertSame(s, s.forTab(incognito = false))
    }

    @Test
    fun private_tabs_without_own_settings_send_nothing_to_the_engine() {
        val p = AppSettings(searchEngine = "google", searchSuggestions = true, adblockEnabled = false).forTab(incognito = true)
        assertEquals("google", p.searchEngine)
        assertFalse(p.searchSuggestions)
        assertFalse(p.adblockEnabled)
    }

    @Test
    fun private_tabs_with_own_layout_follow_it() {
        val classic = AppSettings(narrow = LayoutPrefs(bar = BarPosition.TOP), swipeTabs = true, bookTrigger = BookTrigger.HALF_OPENED)
        // Activation : la disposition privée part d'une copie de la classique.
        val copied = classic.copy(privateOwnLayout = true)
        assertEquals(classic.layoutSettings(), copied.forTab(incognito = true).layoutSettings())
        // Puis elle a ses propres valeurs ; les onglets classiques gardent les leurs.
        val own = copied.copy(
            privateLayout = copied.privateLayoutOrCopy().copy(narrow = LayoutPrefs(bar = BarPosition.BOTTOM), swipeTabs = false, bookTrigger = BookTrigger.NEVER),
        )
        val p = own.forTab(incognito = true)
        assertEquals(BarPosition.BOTTOM, p.layout(wide = false).bar)
        assertFalse(p.swipeTabs)
        assertEquals(BookTrigger.NEVER, p.bookTrigger)
        assertEquals(BarPosition.TOP, own.forTab(incognito = false).layout(wide = false).bar)
        // Sans réglages propres pour le reste, un onglet privé n'envoie toujours rien au moteur.
        assertFalse(own.copy(searchSuggestions = true).forTab(incognito = true).searchSuggestions)
        // Interrupteur coupé : la disposition privée gardée ne s'applique plus.
        assertEquals(BarPosition.TOP, own.copy(privateOwnLayout = false).forTab(incognito = true).layout(wide = false).bar)
        // Aller-retour complet.
        assertEquals(own.privateLayout, own.withLayout(own.privateLayoutOrCopy()).layoutSettings())
    }

    @Test
    fun private_tabs_with_own_settings_follow_them() {
        val s = AppSettings(
            searchEngine = "google",
            adblockEnabled = false,
            thirdPartyCookies = true,
            autoplay = Autoplay.ALWAYS,
            darkMode = DarkModePrefs(enabled = false, mode = "filter"),
            privateOwnSettings = true,
            privateSettings = PrivatePrefs(searchEngine = "qwant", searchSuggestions = true, adblockEnabled = true, darkPages = true, thirdPartyCookies = false, autoplay = Autoplay.NEVER),
        )
        val p = s.forTab(incognito = true)
        assertEquals("https://www.qwant.com/?q=", p.searchPrefix())
        assertTrue(p.searchSuggestions)
        assertTrue(p.adblockEnabled)
        assertFalse(p.thirdPartyCookies)
        assertEquals(Autoplay.NEVER, p.autoplay)
        // Le mode sombre garde ses réglages communs ; seul l'interrupteur change.
        assertTrue(p.darkMode.enabled)
        assertEquals("filter", p.darkMode.mode)
    }

    @Test
    fun the_menu_switches_the_dark_mode_of_its_own_browsing() {
        val s = AppSettings(privateOwnSettings = true)
        val afterPrivate = s.withDarkPages(incognito = true, enabled = true)
        assertTrue(afterPrivate.privateSettings.darkPages)
        assertFalse(afterPrivate.darkMode.enabled)
        val afterClassic = s.withDarkPages(incognito = false, enabled = true)
        assertTrue(afterClassic.darkMode.enabled)
        assertFalse(afterClassic.privateSettings.darkPages)
        // Sans réglages propres, un onglet privé change le mode sombre commun.
        assertTrue(AppSettings().withDarkPages(incognito = true, enabled = true).darkMode.enabled)
    }

    @Test
    fun older_settings_files_still_load() {
        val s = JSON.decodeFromString<AppSettings>("""{"searchEngine":"brave"}""")
        assertEquals(Autoplay.MUTED, s.autoplay)
        assertFalse(s.privateOwnSettings)
        assertTrue(s.swipeUpCloseTab)
    }
}

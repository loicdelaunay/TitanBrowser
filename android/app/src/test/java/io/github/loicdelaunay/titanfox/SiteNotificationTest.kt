package io.github.loicdelaunay.titanfox

import io.github.loicdelaunay.titanfox.browser.NotificationBudget
import io.github.loicdelaunay.titanfox.browser.SiteNotifications
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.titanfox_core_ffi.SiteNotice
import uniffi.titanfox_core_ffi.SiteNotificationMessage
import uniffi.titanfox_core_ffi.siteNotificationMessage
import uniffi.titanfox_core_ffi.siteNotificationScript

class SiteNotificationTest {
    @Test
    fun a_page_cannot_flood_the_phone() {
        var now = 0L
        val budget = NotificationBudget(max = 3, windowMs = 1_000, now = { now })
        repeat(3) { assertTrue(budget.allows("https://a.fr")) }
        assertFalse(budget.allows("https://a.fr"))
        // Un autre site n'en souffre pas, et celui-ci retrouve sa voix.
        assertTrue(budget.allows("https://b.fr"))
        now = 1_000
        assertTrue(budget.allows("https://a.fr"))
    }

    @Test
    fun tags_replace_within_one_site_only() {
        fun notice(id: Int, tag: String) = SiteNotice(id.toULong(), "T", "", tag, false, false)
        val first = SiteNotifications.key("https://a.fr", 1, notice(1, "fil"))
        assertEquals(first, SiteNotifications.key("https://a.fr", 2, notice(2, "fil")))
        assertNotEquals(first, SiteNotifications.key("https://b.fr", 1, notice(1, "fil")))
        assertNotEquals(SiteNotifications.key("https://a.fr", 1, notice(1, "")), SiteNotifications.key("https://a.fr", 1, notice(2, "")))
    }

    @Test
    fun messages_and_decisions_cross_the_bridge() {
        val shown = siteNotificationMessage("""__tf_notify:{"k":"show","i":9007199254740,"t":"Titre","b":"Corps","g":"fil"}""") as SiteNotificationMessage.Show
        assertEquals("Titre" to 9007199254740uL, shown.notice.title to shown.notice.id)
        assertNull(siteNotificationMessage("""{"k":"ask"}"""))
        assertTrue(siteNotificationScript(mapOf("https://a.fr" to true), false).contains(""""https://a.fr":"granted""""))
        // Navigation privée : rien des sites connus n'y figure.
        val private = siteNotificationScript(mapOf("https://a.fr" to true), true)
        assertFalse(private.contains("https://a.fr"))
        assertTrue(private.endsWith("('denied');"))
    }
}

package io.github.loicdelaunay.titanfox

import io.github.loicdelaunay.titanfox.sync.CommandJson
import io.github.loicdelaunay.titanfox.sync.CredentialsInfo
import io.github.loicdelaunay.titanfox.sync.CycleRequestJson
import io.github.loicdelaunay.titanfox.sync.CycleResponseJson
import io.github.loicdelaunay.titanfox.sync.MirrorJson
import io.github.loicdelaunay.titanfox.sync.PendingJson
import io.github.loicdelaunay.titanfox.sync.TabEntryJson
import io.github.loicdelaunay.titanfox.sync.TabSetJson
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import uniffi.titanfox_core_ffi.Core
import uniffi.titanfox_core_ffi.accountLogin
import uniffi.titanfox_core_ffi.accountRegister

/**
 * Synchronisation de bout en bout, avec les formats JSON de l'application,
 * contre un vrai serveur TitanFox (inscription ouverte) :
 * TITANFOX_SYNC_TEST_SERVER=http://127.0.0.1:8797 ./gradlew :app:testDebugUnitTest
 */
class SyncServerTest {
    private val server = System.getenv("TITANFOX_SYNC_TEST_SERVER")

    private fun cycle(core: Core, credentials: String, tabs: TabSetJson?, pending: List<PendingJson> = emptyList(), full: Boolean = false): CycleResponseJson {
        val request = CycleRequestJson(credentials, SyncPrefs(), "Téléphone de test", tabs, null, MirrorJson(), pending, full, System.currentTimeMillis())
        return JSON.decodeFromString(core.syncCycle(JSON.encodeToString(request), null))
    }

    @Test
    fun two_devices_share_tabs_history_and_commands() {
        assumeTrue("Pas de serveur de test", server != null)
        val login = "android-${System.nanoTime()}"
        val a = Core(Files.createTempDirectory("tf-a").toFile().path)
        val b = Core(Files.createTempDirectory("tf-b").toFile().path)
        val credsA = accountRegister(server!!, login, "mot de passe solide", "", "Pixel A").credentials
        val credsB = accountLogin(server, login, "mot de passe solide", "Fold B").credentials
        val deviceB = JSON.decodeFromString<CredentialsInfo>(credsB).deviceId

        // A : deux onglets et une visite.
        a.recordVisit("https://exemple.fr/renard", "Le renard", System.currentTimeMillis() / 1000)
        val tabs = TabSetJson(tabs = listOf(TabEntryJson("https://exemple.fr/renard", "Le renard", active = true), TabEntryJson("https://wikipedia.org/", "Wikipédia")))
        val pushed = cycle(a, credsA, tabs, full = true)
        assertTrue("rien envoyé", pushed.pushed > 0)

        // B reçoit les onglets de A et son historique.
        val pulled = cycle(b, credsB, TabSetJson(), full = true)
        assertTrue(pulled.pulled > 0)
        val remote = b.savedTabs(deviceB).filter { it.collection == "tabs" }
        assertEquals(1, remote.size)
        val set = JSON.decodeFromString<TabSetJson>(remote.first().json)
        assertEquals("Téléphone de test", set.device)
        assertEquals(listOf("Le renard", "Wikipédia"), set.tabs.map { it.title })
        assertEquals("Le renard", b.history("renard", 5u).first().title)

        // A envoie un onglet à B : effet « open » chez B.
        val deviceA = JSON.decodeFromString<CredentialsInfo>(credsA).deviceId
        val command = CommandJson(deviceB, "open", "https://exemple.fr/envoye", deviceA, System.currentTimeMillis())
        cycle(a, credsA, tabs, listOf(PendingJson("commands", "cmd${System.nanoTime()}", JSON.encodeToString(command))))
        val effects = cycle(b, credsB, TabSetJson()).effects
        assertTrue(effects.toString(), effects.any { it.type == "open" && it.url == "https://exemple.fr/envoye" })
    }
}

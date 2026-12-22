package io.github.loicdelaunay.titanfox

import io.github.loicdelaunay.titanfox.browser.PageContent
import java.io.File
import java.nio.file.Files
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import kotlinx.serialization.json.JsonPrimitive
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.titanfox_core_ffi.AddonAction

/** Addons de TitanFox, avec le vrai cœur Rust. */
class AddonsTest {
    private val page = "https://music.youtube.com/watch?v=1"

    @Test
    fun youtube_music_follows_its_settings() {
        val dir = Files.createTempDirectory("titanfox-addons").toFile()
        val content = PageContent(dir)
        // Sans bloqueur : aucune liste n'est téléchargée pendant le test.
        val settings = AppSettings(adblockEnabled = false)
        content.apply(settings)
        val addons = content.addons!!
        assertEquals(1, addons.scripts(false).size)
        // Navigation privée : seulement les addons qui le demandent.
        assertTrue(addons.scripts(true).isEmpty())
        assertTrue(addons.commands(page, false).any { it.command == "player" })
        assertTrue(addons.commands("https://exemple.fr/", false).isEmpty())
        assertTrue(addons.keepsAwake(page, false))
        assertTrue(content.script(false).contains("music.youtube.com"))

        // Réglage changé : les pages ouvertes le reçoivent ; addon coupé : plus rien.
        assertTrue(content.apply(settings.withAddonSetting("youtube-music", "lyrics_size", JsonPrimitive(48))))
        assertTrue(addons.liveScript(false).contains("48"))
        assertTrue(content.apply(settings.withAddon("youtube-music", false)))
        assertTrue(addons.scripts(false).isEmpty())
        dir.deleteRecursively()
    }

    @Test
    fun messages_are_answered_only_for_the_right_page() {
        val dir = Files.createTempDirectory("titanfox-addons").toFile()
        val content = PageContent(dir)
        val addons = content.addons!!
        val token = Regex("\"token\":\"([0-9a-f]+)\"").find(addons.scripts(false).single())!!.groupValues[1]
        val message = """__tf_addon:{"a":"youtube-music","t":"$token","m":"setting","key":"lyrics_size","value":900}"""
        val action = addons.handle(page, message, false)
        assertTrue(action is AddonAction.SaveSetting && action.value == "60.0")
        assertTrue(addons.handle("https://pirate.net/", message, false) is AddonAction.Nothing)
        dir.deleteRecursively()
    }

    @Test
    fun an_archive_is_installed_then_removed() {
        val dir = Files.createTempDirectory("titanfox-addons").toFile()
        val addons = PageContent(dir).addons!!
        val zip = File(dir, "a.zip")
        ZipOutputStream(zip.outputStream()).use { out ->
            out.putNextEntry(ZipEntry("addon.json"))
            out.write("""{"id":"essai","name":"Essai","version":"2","filters":["||pub.test^"]}""".toByteArray())
        }
        assertEquals("Essai 2", addons.install(zip.path))
        assertTrue(addons.filters().contains("||pub.test^"))
        // Catalogue injoignable : une erreur lisible, rien ne change.
        assertTrue(runCatching { addons.readCatalogue("http://127.0.0.1:9/index.json", "0.5.17", true) }.isFailure)
        assertEquals("null", addons.catalogue("0.5.17"))
        addons.remove("essai")
        assertFalse(addons.list().contains("essai"))
        dir.deleteRecursively()
    }
}

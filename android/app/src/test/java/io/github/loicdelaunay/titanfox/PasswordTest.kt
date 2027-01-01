package io.github.loicdelaunay.titanfox

import android.content.ClipDescription
import android.os.Looper
import io.github.loicdelaunay.titanfox.passwords.PasswordRole
import io.github.loicdelaunay.titanfox.passwords.SecretClipboard
import io.github.loicdelaunay.titanfox.passwords.passwordRole
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import uniffi.titanfox_core_ffi.CoreException
import uniffi.titanfox_core_ffi.KeyGuard
import uniffi.titanfox_core_ffi.PasswordEvent
import uniffi.titanfox_core_ffi.Passwords

/** Keystore simulé (Robolectric n'en a pas) : un masque lié au coffre. */
private object FakeGuard : KeyGuard {
    private fun mask(vault: String, bytes: ByteArray) = ByteArray(bytes.size) { (bytes[it].toInt() xor vault[it % vault.length].code).toByte() }
    override fun protect(vault: String, key: ByteArray) = mask(vault, key)
    override fun unprotect(vault: String, kept: ByteArray) = mask(vault, kept)
}

private object LostGuard : KeyGuard {
    override fun protect(vault: String, key: ByteArray): ByteArray? = null
    override fun unprotect(vault: String, kept: ByteArray): ByteArray? = null
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = android.app.Application::class)
class PasswordTest {
    @Test
    fun one_manager_at_a_time() {
        val prefs = PasswordPrefs()
        assertEquals(PasswordRole.ACTIVE, passwordRole(prefs, other = false))
        // Android a déjà un gestionnaire : question posée, puis réponse suivie.
        assertEquals(PasswordRole.ASK, passwordRole(prefs, other = true))
        assertEquals(PasswordRole.ACTIVE, passwordRole(prefs.copy(beside = true), other = true))
        assertEquals(PasswordRole.OFF, passwordRole(prefs.copy(beside = false), other = true))
        // L'autre a disparu : TitanFox reprend sa place.
        assertEquals(PasswordRole.ACTIVE, passwordRole(prefs.copy(beside = false), other = false))
        assertEquals(PasswordRole.OFF, passwordRole(prefs.copy(enabled = false, beside = true), other = false))
        assertFalse("comme sur ordinateur : jamais synchronisés sans le demander", AppSettings().sync.passwords)
    }

    @Test
    fun copied_passwords_are_marked_and_forgotten() {
        val context = RuntimeEnvironment.getApplication()
        val clipboard = context.getSystemService(android.content.ClipboardManager::class.java)
        SecretClipboard.copy(context, "s3cret")
        assertEquals("s3cret", clipboard.primaryClip!!.getItemAt(0).text)
        assertTrue(clipboard.primaryClipDescription!!.extras.getBoolean(ClipDescription.EXTRA_IS_SENSITIVE))
        shadowOf(Looper.getMainLooper()).idleFor(java.time.Duration.ofSeconds(31))
        assertNull(clipboard.primaryClip)
        // Autre chose a été copié : on n'y touche pas.
        SecretClipboard.copy(context, "s3cret")
        clipboard.setPrimaryClip(android.content.ClipData.newPlainText("texte", "autre"))
        shadowOf(Looper.getMainLooper()).idleFor(java.time.Duration.ofSeconds(31))
        assertEquals("autre", clipboard.primaryClip!!.getItemAt(0).text)
    }

    /** Le parcours par les liaisons Kotlin : la clé passe par [KeyGuard] dans les deux sens. */
    @Test
    fun the_vault_works_through_the_bridge() {
        val dir = Files.createTempDirectory("titanfox-coffre").toFile().path
        Passwords(dir, FakeGuard).add("exemple.fr", "camille", "s3cret", "")
        val passwords = Passwords(dir, FakeGuard)
        val focus = """__tf_pw:{"k":"focus","f":3,"t":"current","p":true,"m":0,"u":"","x":10,"y":20,"w":200,"h":32}"""
        val page = "https://exemple.fr/connexion"
        val event = passwords.onMessage(1uL, "https://exemple.fr", page, focus, true, true) as PasswordEvent.Popup
        val popup = event.popup!!
        assertEquals("camille", popup.entries.single().username)
        assertNotNull(passwords.fillScript(popup, popup.entries.single().id, page, false))
        // L'origine que donne la WebView décide, pas la page.
        assertEquals(PasswordEvent.Nothing, passwords.onMessage(1uL, "https://exemple.fr.pirate.test", page, focus, true, true))
        // Site protégé (« htaccess ») : gardé à part, pour ce serveur et ce domaine seulement.
        passwords.rememberHttpLogin(page, "Terrier", "renard", "secret", true)
        assertEquals("renard", passwords.httpLogin("https://exemple.fr/autre", "Terrier")!!.username)
        assertEquals(null, passwords.httpLogin(page, "Archives"))
        assertEquals(null, passwords.httpLogin("http://exemple.fr/", "Terrier"))
        assertEquals(listOf("https://exemple.fr"), passwords.httpLogins().map { it.server })
        assertEquals(1, passwords.list("").logins.size)
        passwords.rememberHttpLogin(page, "Terrier", "renard", "secret", false)
        assertTrue(passwords.httpLogins().isEmpty())
        val lost = runCatching { Passwords(dir, LostGuard).list("") }.exceptionOrNull()
        assertTrue("$lost", (lost as CoreException.Failed).detail.contains("clé"))
    }
}

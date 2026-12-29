package io.github.loicdelaunay.titanfox

import android.graphics.Bitmap
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.*
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.unit.dp
import com.github.takahirom.roborazzi.captureScreenRoboImage
import io.github.loicdelaunay.titanfox.browser.CapturedPage
import io.github.loicdelaunay.titanfox.theme.TitanFoxTheme
import io.github.loicdelaunay.titanfox.ui.CapturePreview
import io.github.loicdelaunay.titanfox.ui.ChooseManager
import io.github.loicdelaunay.titanfox.ui.PasswordList
import io.github.loicdelaunay.titanfox.ui.PasswordOptions
import io.github.loicdelaunay.titanfox.ui.SavePassword
import io.github.loicdelaunay.titanfox.ui.UserScriptDialog
import java.io.File
import java.nio.file.Files
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config
import org.robolectric.annotation.GraphicsMode
import uniffi.titanfox_core_ffi.Addons
import uniffi.titanfox_core_ffi.PasswordEntry
import uniffi.titanfox_core_ffi.PasswordOffer
import uniffi.titanfox_core_ffi.PasswordPopup
import uniffi.titanfox_core_ffi.isUserScriptUrl

/** Panneaux posés sur la page : mots de passe, capture, script utilisateur. */
@RunWith(RobolectricTestRunner::class)
@GraphicsMode(GraphicsMode.Mode.NATIVE)
@Config(sdk = [35], application = android.app.Application::class, qualifiers = "w411dp-h891dp-xxhdpi")
class PanelsTest {
    @get:Rule
    val compose = createComposeRule()

    private fun show(name: String, content: @Composable ColumnScope.() -> Unit) {
        compose.setContent {
            TitanFoxTheme(AppSettings(seed = 0x6750A4)) {
                Column(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface), verticalArrangement = Arrangement.spacedBy(8.dp), content = content)
            }
        }
        compose.waitForIdle()
        captureScreenRoboImage("src/test/snapshots/$name.png")
    }

    private fun popup(entries: List<PasswordEntry>, suggestion: String? = null, insecure: Boolean = false) =
        PasswordPopup("https://exemple.fr", "exemple.fr", insecure, 1u, true, entries, suggestion, "")

    @Test
    fun password_panels() {
        var filled = ""
        var saved = ""
        show("panels_passwords") {
            PasswordList(
                popup(listOf(PasswordEntry("1", "camille@exemple.fr", null), PasswordEntry("2", "", "compte.exemple.fr")), insecure = true),
                onFill = { filled = it }, onSuggestion = {}, onManage = {}, onClose = {},
            )
            PasswordList(popup(emptyList(), "kT4-vq2m.Rw9XbzPa@7n"), onFill = {}, onSuggestion = {}, onManage = {}, onClose = {})
            SavePassword(PasswordOffer("https://exemple.fr", "exemple.fr", "camille", false), onSave = { saved = it }, onLater = {}, onNever = {})
            ChooseManager("Google", onChoice = {})
        }
        compose.onNodeWithText("camille@exemple.fr").performClick()
        compose.onNodeWithText("Enregistrer").performClick()
        assertEquals("1" to "camille", filled to saved)
    }

    /** Sans la fiche d'un identifiant : un champ dans une boîte de dialogue n'est jamais « au repos » sous Robolectric. */
    @Test
    fun password_settings() = show("panels_password_settings") {
        PasswordOptions(AppSettings(), "Google", secured = false) {}
        PasswordOptions(AppSettings(), null, secured = true) {}
    }

    @Test
    fun capture_preview() {
        val image = Bitmap.createBitmap(120, 90, Bitmap.Config.ARGB_8888).apply { eraseColor(0xFF3DDC84.toInt()) }
        show("panels_capture") {
            CapturePreview(CapturedPage(image, File("x.png"), android.net.Uri.EMPTY, "exemple.fr", cut = true), onSave = {}, onShare = {}, onClose = {})
        }
    }

    /** Du texte du script à l'écran qui le montre, puis à l'addon installé. */
    @Test
    fun user_scripts_are_shown_then_installed() {
        val data = Files.createTempDirectory("titanfox-scripts").toFile().path
        val addons = Addons(data)
        val code = """
            // ==UserScript==
            // @name        Confort de lecture
            // @version     2.1
            // @author      Renard
            // @description Élargit les articles et retire les bandeaux.
            // @match       https://*.exemple.fr/*
            // @exclude     https://exemple.fr/compte*
            // @grant       GM_setValue
            // @grant       GM_xmlhttpRequest
            // @grant       GM_download
            // @connect     api.exemple.fr
            // ==/UserScript==
            console.log('bonjour');
        """.trimIndent()
        assertTrue(isUserScriptUrl("https://exemple.fr/confort.user.js"))
        val draft = addons.prepareScript(code, "https://exemple.fr/confort.user.js")
        val info = draft.info()
        assertEquals(listOf("https://*.exemple.fr/*") to listOf("*.api.exemple.fr"), info.matches to info.connect)
        var installed = false
        show("panels_user_script") { UserScriptDialog(info, onCancel = {}) { installed = true } }
        compose.mainClock.advanceTimeBy(1_000)
        compose.onNodeWithText("Installer").performClick()
        assertTrue(installed)
        // Rien n'était posé avant l'accord.
        val before = addons.scripts(false).size
        assertEquals("Confort de lecture 2.1", addons.installScript(draft))
        assertEquals(before + 1, addons.scripts(false).size)
        assertTrue(addons.list().contains("\"script\":true"))
        assertEquals("2.1", addons.prepareScript(code.replace("2.1", "2.2"), "").info().replaces)
    }
}

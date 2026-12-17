package io.github.loicdelaunay.titanfox

import android.app.Application
import android.view.View
import android.view.inputmethod.EditorInfo
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.junit4.createComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import io.github.loicdelaunay.titanfox.ui.IncognitoKeyboard
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Navigation privée : le clavier reçoit le drapeau « pas d'apprentissage personnalisé ». */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class)
class IncognitoKeyboardTest {
    @get:Rule
    val compose = createComposeRule()

    /** Options du clavier pour un champ placé dans `IncognitoKeyboard(incognito)`. */
    private fun imeOptions(incognito: Boolean): Int {
        lateinit var view: View
        compose.setContent {
            view = LocalView.current
            IncognitoKeyboard(incognito) {
                BasicTextField(value = "", onValueChange = {}, modifier = Modifier.testTag("champ"))
            }
        }
        compose.onNodeWithTag("champ").performClick()
        compose.waitForIdle()
        val info = EditorInfo()
        compose.runOnIdle { view.onCreateInputConnection(info) }
        return info.imeOptions and EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
    }

    @Test
    fun private_tabs_use_an_incognito_keyboard() {
        assertEquals(EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING, imeOptions(incognito = true))
    }

    @Test
    fun classic_tabs_keep_the_usual_keyboard() {
        assertEquals(0, imeOptions(incognito = false))
    }
}

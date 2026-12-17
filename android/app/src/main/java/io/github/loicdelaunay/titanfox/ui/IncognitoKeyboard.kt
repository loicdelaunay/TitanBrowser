package io.github.loicdelaunay.titanfox.ui

import android.view.inputmethod.EditorInfo
import android.view.inputmethod.InputConnection
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.platform.InterceptPlatformTextInput
import androidx.compose.ui.platform.PlatformTextInputInterceptor
import androidx.compose.ui.platform.PlatformTextInputMethodRequest
import androidx.compose.ui.platform.PlatformTextInputSession

/**
 * Clavier en mode privé dans les champs de TitanFox (barre d'adresse,
 * recherche dans la page, dialogues) quand `enabled` : comme Chrome en
 * navigation privée, le clavier n'apprend rien et ne garde rien de ce qui
 * est tapé (mode « incognito » de Gboard, de SwiftKey…). Les champs des
 * pages ont le même drapeau (voir `Pages`).
 */
@OptIn(ExperimentalComposeUiApi::class)
@Composable
fun IncognitoKeyboard(enabled: Boolean, content: @Composable () -> Unit) {
    // Toujours le même intercepteur : passer d'un onglet privé à un onglet
    // classique ne recrée pas l'interface ; l'état est lu à l'ouverture du clavier.
    val incognito by rememberUpdatedState(enabled)
    val interceptor = remember {
        object : PlatformTextInputInterceptor {
            override suspend fun interceptStartInputMethod(
                request: PlatformTextInputMethodRequest,
                nextHandler: PlatformTextInputSession,
            ): Nothing {
                val private = incognito
                nextHandler.startInputMethod(
                    object : PlatformTextInputMethodRequest {
                        override fun createInputConnection(outAttributes: EditorInfo): InputConnection {
                            val connection = request.createInputConnection(outAttributes)
                            if (private) outAttributes.imeOptions = outAttributes.imeOptions or EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING
                            return connection
                        }
                    },
                )
            }
        }
    }
    InterceptPlatformTextInput(interceptor, content)
}

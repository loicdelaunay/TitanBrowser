package io.github.loicdelaunay.titanfox

import android.app.Application
import io.github.loicdelaunay.titanfox.browser.Address
import org.junit.Assert.assertEquals
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** Ce qui est tapé ou collé dans la barre d'adresse. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class)
class AddressTest {
    private val search = "https://www.google.com/search?q="

    @Test
    fun a_long_address_cut_by_a_terminal_still_opens() {
        val address = "https://accounts.google.com/o/oauth2/auth?response_type=code&client_id=32555940559.apps.googleusercontent.com" +
            "&redirect_uri=http%3A%2F%2Flocalhost%3A8085%2F&scope=openid+https%3A%2F%2Fwww.googleapis.com%2Fauth%2Fuserinfo.email&state=ENa7&code_challenge=wLuo"
        for (space in listOf(" ", "\n", "\r\n    ")) assertEquals(address, Address.resolve(address.chunked(80).joinToString(space), search))
    }

    @Test
    fun other_entries_keep_their_meaning() {
        assertEquals("https://a.fr/mon%20fichier.pdf", Address.resolve("https://a.fr/mon fichier.pdf", search))
        assertEquals("https://exemple.fr/page", Address.resolve(" exemple.fr/page ", search))
        assertEquals("${search}m%C3%A9t%C3%A9o%20Paris", Address.resolve("météo Paris", search))
    }
}

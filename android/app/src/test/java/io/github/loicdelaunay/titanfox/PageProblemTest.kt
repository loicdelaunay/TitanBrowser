package io.github.loicdelaunay.titanfox

import android.app.Application
import android.content.Context
import io.github.loicdelaunay.titanfox.browser.Browser
import io.github.loicdelaunay.titanfox.browser.BrowserStorage
import io.github.loicdelaunay.titanfox.browser.NEW_TAB_URL
import io.github.loicdelaunay.titanfox.browser.PageProblem
import io.github.loicdelaunay.titanfox.browser.ProblemKind
import io.github.loicdelaunay.titanfox.browser.SecurityExceptions
import io.github.loicdelaunay.titanfox.browser.isLocalHost
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

/** Pages qui ne s'affichent pas : sites en http, certificats, erreurs réseau. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class)
class PageProblemTest {
    private object NoStorage : BrowserStorage {
        override fun recordVisit(url: String, title: String) {}
        override fun setTitle(url: String, title: String) {}
    }

    @Test
    fun the_local_network_opens_without_a_warning() {
        val exceptions = SecurityExceptions()
        for (host in listOf("192.168.1.215", "10.0.0.2", "172.20.1.1", "127.0.0.1", "localhost", "nas", "box.home", "imprimante.local", "[::1]", "[fd00::1]")) {
            assertTrue(host, isLocalHost(host))
            assertNull(host, PageProblem.insecure("http://$host:81/ui/sessions/signin", exceptions, false))
        }
        for (host in listOf("exemple.fr", "192.168.1.215.exemple.fr", "172.32.0.1", "8.8.8.8", "10.exemple.fr", "1234")) assertFalse(host, isLocalHost(host))
        assertNull(PageProblem.insecure("https://exemple.fr/", exceptions, false))
    }

    @Test
    fun an_accepted_site_stays_accepted_for_thirty_days() {
        val prefs = RuntimeEnvironment.getApplication().getSharedPreferences("securite-essai", Context.MODE_PRIVATE)
        var time = 1_000L
        val exceptions = SecurityExceptions(prefs) { time }
        val key = PageProblem.insecure("http://exemple.fr/", exceptions, false)!!.exception!!
        exceptions.allow(key, incognito = false)
        assertNull(PageProblem.insecure("http://exemple.fr/autre", exceptions, false))
        // Un autre site, ou le même en navigation privée : l'avertissement reste.
        assertNotNull(PageProblem.insecure("http://autre.fr/", exceptions, false))
        assertNotNull(PageProblem.insecure("http://exemple.fr/", exceptions, true))
        // Gardé au prochain lancement, jusqu'à la date prévue.
        assertTrue(SecurityExceptions(prefs) { time }.allows(key, false))
        time += 31L * 24 * 3600 * 1000
        assertFalse(exceptions.allows(key, false))
        assertFalse(SecurityExceptions(prefs) { time }.allows(key, false))
    }

    @Test
    fun a_private_choice_leaves_no_trace_and_a_choice_can_be_undone() {
        val prefs = RuntimeEnvironment.getApplication().getSharedPreferences("securite-privee", Context.MODE_PRIVATE)
        val exceptions = SecurityExceptions(prefs)
        exceptions.allow("http:exemple.fr", incognito = true)
        assertTrue(exceptions.allows("http:exemple.fr", true))
        assertTrue(prefs.all.isEmpty())
        exceptions.forgetPrivate()
        assertFalse(exceptions.allows("http:exemple.fr", true))

        exceptions.allow("cert:nas.exemple.fr:ab", incognito = false)
        // Un autre certificat pour ce site n'est pas accepté.
        assertFalse(exceptions.allows("cert:nas.exemple.fr:cd", false))
        assertTrue(exceptions.hasCertificate("nas.exemple.fr", false))
        exceptions.forget("nas.exemple.fr", false)
        assertFalse(exceptions.hasAny("nas.exemple.fr", false))
        assertTrue(prefs.all.isEmpty())
    }

    @Test
    fun network_errors_are_explained() {
        fun kind(code: String) = PageProblem.network("https://exemple.fr/", code).kind
        assertEquals(ProblemKind.OFFLINE, kind("net::ERR_INTERNET_DISCONNECTED"))
        assertEquals(ProblemKind.NOT_FOUND, kind("net::ERR_NAME_NOT_RESOLVED"))
        assertEquals(ProblemKind.REFUSED, kind("net::ERR_CONNECTION_REFUSED"))
        assertEquals(ProblemKind.TIMEOUT, kind("net::ERR_CONNECTION_TIMED_OUT"))
        assertEquals(ProblemKind.OTHER, kind("net::ERR_TOO_MANY_REDIRECTS"))
        assertEquals("ERR_TOO_MANY_REDIRECTS", PageProblem.network("https://exemple.fr/", "net::ERR_TOO_MANY_REDIRECTS").code)
    }

    @Test
    fun continuing_accepts_the_site_and_going_back_leaves_it() {
        val browser = Browser({ AppSettings() }, NoStorage)
        val tab = browser.newTab("http://exemple.fr/a?b=1")
        val problem = PageProblem.insecure(tab.url, browser.exceptions, false)!!
        assertEquals("https://exemple.fr/a?b=1", browser.httpsVersion(problem))
        assertNull(browser.httpsVersion(problem.copy(url = "http://exemple.fr:8080/")))
        tab.problem = problem
        assertFalse(tab.isSecure)

        browser.continueAnyway(tab)
        assertNull(tab.problem)
        assertEquals("http://exemple.fr/a?b=1", tab.url)
        assertNull(PageProblem.insecure(tab.url, browser.exceptions, false))

        // Rien derrière la page : « Retour » mène à l'accueil.
        tab.problem = PageProblem.network(tab.url, "net::ERR_TIMED_OUT")
        assertTrue(browser.back())
        assertEquals(NEW_TAB_URL, tab.url)
        assertNull(tab.problem)
    }
}

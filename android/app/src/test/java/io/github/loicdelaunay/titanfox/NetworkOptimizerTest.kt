package io.github.loicdelaunay.titanfox

import android.app.Application
import android.content.Context
import android.net.Uri
import android.webkit.WebResourceRequest
import android.webkit.WebView
import com.sun.net.httpserver.HttpExchange
import com.sun.net.httpserver.HttpServer
import io.github.loicdelaunay.titanfox.browser.Browser
import io.github.loicdelaunay.titanfox.browser.BrowserStorage
import io.github.loicdelaunay.titanfox.browser.ContentFilter
import io.github.loicdelaunay.titanfox.browser.ImageCookies
import io.github.loicdelaunay.titanfox.browser.ImageRequest
import io.github.loicdelaunay.titanfox.browser.NetworkOptimizer
import io.github.loicdelaunay.titanfox.browser.PageClient
import io.github.loicdelaunay.titanfox.browser.PageImages
import java.io.IOException
import java.io.InputStream
import java.net.InetAddress
import java.net.InetSocketAddress
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import uniffi.titanfox_core_ffi.ImageOptimizer
import uniffi.titanfox_core_ffi.ImageOptimizerInterface
import uniffi.titanfox_core_ffi.OptimizeSavings
import uniffi.titanfox_core_ffi.OptimizeTrouble
import uniffi.titanfox_core_ffi.OptimizedImage

/** Serveur de synchronisation d'essai : `reply` décide de chaque image. */
internal class FakeImageServer(
    private val trouble: OptimizeTrouble? = null,
    private var savings: OptimizeSavings = OptimizeSavings(0u, 0u),
    private val reply: (String) -> OptimizedImage? = { null },
) : ImageOptimizerInterface {
    val asked = CopyOnWriteArrayList<String>()
    override fun clearCache() {}
    override fun configure(credentialsJson: String?, quality: UByte, maxWidth: UInt) {}
    override fun wants(url: String) = true
    override fun trouble() = trouble
    override fun takeSavings() = savings.also { savings = OptimizeSavings(0u, 0u) }
    override fun fetch(url: String, userAgent: String, acceptLanguage: String, referer: String?): OptimizedImage? {
        asked += "$url $userAgent $referer"
        return reply(url)
    }
}

/** Optimisation réseau : quelles images passent par le serveur, et ce qui se passe quand il renonce. */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [36], application = Application::class)
class NetworkOptimizerTest {
    private class Cookies(val known: Map<String, String> = emptyMap()) : ImageCookies {
        val asked = CopyOnWriteArrayList<Pair<String, Boolean>>()
        val received = ConcurrentHashMap<String, String>()
        override fun get(url: String, sameSite: Boolean): String? {
            asked += url to sameSite
            return known.entries.firstOrNull { url.startsWith(it.key) }?.value
        }
        override fun set(url: String, cookie: String) {
            received[url] = cookie
        }
    }

    private val sites = mutableListOf<HttpServer>()

    @After
    fun stop() = sites.forEach { it.stop(0) }

    /** Site d'essai : `answer` rend l'état, les en-têtes et le contenu. */
    private fun site(answer: (HttpExchange) -> Triple<Int, Map<String, String>, ByteArray>): String {
        val server = HttpServer.create(InetSocketAddress(InetAddress.getByName("127.0.0.1"), 0), 0)
        server.createContext("/") { exchange ->
            val (status, headers, body) = answer(exchange)
            headers.forEach { (name, value) -> exchange.responseHeaders.add(name, value) }
            exchange.sendResponseHeaders(status, if (body.isEmpty()) -1 else body.size.toLong())
            exchange.responseBody.use { it.write(body) }
        }
        server.start()
        sites += server
        return "http://127.0.0.1:${server.address.port}"
    }

    private val accept = "image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8"
    private fun image(url: String, headers: Map<String, String> = emptyMap(), page: String = "https://exemple.fr/", thirdParty: Boolean = false) =
        ImageRequest(url, mapOf("Accept" to accept, "User-Agent" to "Essai", "Referer" to "https://exemple.fr/article?id=3") + headers, page, thirdParty)

    private fun optimizer(server: ImageOptimizerInterface, cookies: ImageCookies = Cookies()) =
        NetworkOptimizer(server, null, cookies, stalledMs = 500) { a, b -> a == b }

    private fun webp(text: String) = OptimizedImage("image/webp", text.toByteArray())

    @Test
    fun only_plain_images_are_intercepted() {
        val url = "https://exemple.fr/a.jpg"
        assertTrue(image(url).isPlainImage("GET"))
        assertTrue(image(url, mapOf("Sec-Fetch-Dest" to "image", "Sec-Fetch-Mode" to "no-cors")).isPlainImage("get"))
        assertFalse(image(url).isPlainImage("POST"))
        // Script, page, requête de script qui sait déjà ce qu'elle demande.
        assertFalse(image(url, mapOf("Accept" to "*/*")).isPlainImage("GET"))
        assertFalse(image(url, mapOf("Accept" to "text/html,image/webp")).isPlainImage("GET"))
        assertFalse(image(url, mapOf("sec-fetch-dest" to "empty")).isPlainImage("GET"))
        assertFalse(image(url, mapOf("Sec-Fetch-Dest" to "image", "Sec-Fetch-Mode" to "cors")).isPlainImage("GET"))
        for (header in listOf("Origin", "origin", "Range", "If-None-Match", "If-Modified-Since")) assertFalse(header, image(url, mapOf(header to "x")).isPlainImage("GET"))
        // Le type compte : un SVG ne s'afficherait pas ; un captcha dépend d'un cookie.
        for (other in listOf("https://exemple.fr/logo.svg", "https://exemple.fr/Logo.SVG?v=2", "https://exemple.fr/i?format=svg", "https://exemple.fr/captcha.png")) {
            assertFalse(other, image(other).isPlainImage("GET"))
        }
    }

    @Test
    fun an_address_tells_its_format() {
        for (url in listOf("https://a.fr/a.jpg", "https://a.fr/A.JPEG?w=3", "https://a.fr/_next/image?url=%2Fa.png&w=64", "https://a.fr/x?format=webp", "https://a.fr/f_jpg/x")) assertTrue(url, image(url).looksRaster)
        for (url in listOf("https://a.fr/avatar/12", "https://png.fr/", "https://img.shields.io/badge/a-b", "https://a.fr/captures")) assertFalse(url, image(url).looksRaster)
    }

    @Test
    fun a_slow_server_gets_fewer_images_at_once() {
        var delay = 40L
        val optimizer = NetworkOptimizer(FakeImageServer { Thread.sleep(delay); webp("réduite") }, null, Cookies(), stalledMs = 20_000) { a, b -> a == b }
        fun load(name: String) = optimizer.open(image("https://exemple.fr/$name.jpg"), PageImages()) {}!!.use { it.readBytes() }
        assertEquals("vitesse inconnue : prudence", 6, optimizer.allowance)
        load("a")
        assertEquals("serveur rapide", 24, optimizer.allowance)
        delay = 1_800
        repeat(3) { load("b$it") }
        assertTrue("serveur lent : ${optimizer.allowance}", optimizer.allowance in 9..13)
        // Au-delà, la WebView charge elle-même.
        val open = (0 until 30).mapNotNull { optimizer.open(image("https://exemple.fr/c$it.jpg"), PageImages()) {} }
        assertEquals(optimizer.allowance, open.size)
        open.forEach { it.close() }
    }

    @Test
    fun the_webview_never_waits_before_the_first_read() {
        val release = CountDownLatch(1)
        val server = FakeImageServer { release.await(); webp("réduite") }
        val stream = optimizer(server).open(image("https://exemple.fr/a.jpg"), PageImages()) {}!!
        // Le serveur n'a pas répondu, et pourtant nous voilà. Une taille annoncée tronquerait l'image.
        assertEquals(0, stream.available())
        release.countDown()
        assertEquals('r'.code, stream.read())
        assertTrue(stream.available() > 0)
        assertEquals("éduite", stream.use { String(it.readBytes()) })
        // Le serveur ne reçoit que le site de la page, pas son adresse.
        assertEquals(listOf("https://exemple.fr/a.jpg Essai https://exemple.fr/"), server.asked)
    }

    @Test
    fun a_refusal_loads_the_image_directly_with_its_cookies() {
        val seen = CopyOnWriteArrayList<Map<String, String?>>()
        val body = ByteArray(100_000) { it.toByte() }
        val address = site { exchange ->
            seen += listOf("Cookie", "User-Agent", "Referer", "Accept", "Accept-Language").associateWith { exchange.requestHeaders.getFirst(it) } + ("path" to exchange.requestURI.path)
            if (exchange.requestURI.path == "/a.jpg") Triple(302, mapOf("Location" to "/b.jpg", "Set-Cookie" to "vu=1"), ByteArray(0))
            else Triple(200, mapOf("Content-Type" to "image/jpeg"), body)
        }
        val cookies = Cookies(mapOf(address to "session=abc"))
        val optimizer = optimizer(FakeImageServer(), cookies)
        val request = image("$address/a.jpg", page = "$address/page")
        val stream = optimizer.open(request, PageImages()) { throw AssertionError("rien à redemander") }!!
        assertArrayEquals(body, stream.use { it.readBytes() })
        assertEquals(listOf("/a.jpg", "/b.jpg"), seen.map { it["path"] })
        seen.forEach {
            assertEquals("session=abc", it["Cookie"])
            assertEquals("Essai", it["User-Agent"])
            assertEquals("https://exemple.fr/article?id=3", it["Referer"])
            assertEquals(accept, it["Accept"])
            assertNotNull(it["Accept-Language"])
        }
        assertEquals("vu=1", cookies.received["$address/a.jpg"])
        // La fois suivante, la WebView la charge et la garde dans son cache.
        assertNull(optimizer.open(request, PageImages()) {})
    }

    @Test
    fun a_third_party_image_never_gets_cookies() {
        val seen = CopyOnWriteArrayList<String>()
        val address = site { exchange ->
            seen += exchange.requestHeaders.getFirst("Cookie") ?: "aucun"
            Triple(404, mapOf("Content-Type" to "image/gif", "Set-Cookie" to "pisteur=1"), "GIF".toByteArray())
        }
        val cookies = Cookies(mapOf(address to "c=1"))
        val optimizer = optimizer(FakeImageServer(), cookies)
        // Une image envoyée avec une erreur s'affiche quand même.
        assertEquals("GIF", String(optimizer.open(image("$address/a.gif"), PageImages()) {}!!.readBytes()))
        assertTrue(cookies.asked.isEmpty() && cookies.received.isEmpty())
        assertEquals(listOf("aucun"), seen)
        // Cookies tiers acceptés : la WebView s'en occupe, si elle en a pour cette image.
        assertNull(optimizer.open(image("$address/b.gif", thirdParty = true), PageImages()) {})
        assertNotNull(optimizer.open(image("https://autre.fr/b.gif", thirdParty = true), PageImages()) {})
    }

    @Test
    fun an_unexpected_svg_is_asked_again_directly() {
        val retries = AtomicInteger()
        val optimizer = optimizer(FakeImageServer { OptimizedImage("image/svg+xml", "<svg/>".toByteArray()) })
        val stream = optimizer.open(image("https://badges.fr/etat"), PageImages()) { retries.incrementAndGet() }!!
        assertThrows(IOException::class.java) { stream.read() }
        assertEquals(1, retries.get())
        // Ni elle, ni les autres images de ce site qui ne disent pas leur format.
        assertNull(optimizer.open(image("https://badges.fr/etat"), PageImages()) {})
        assertNull(optimizer.open(image("https://badges.fr/autre"), PageImages()) {})
        assertNotNull(optimizer.open(image("https://badges.fr/photo.jpg"), PageImages()) {})
        // L'échec signalé ensuite par la WebView ne la fait pas redemander deux fois.
        assertFalse(optimizer.failed("https://badges.fr/etat"))
    }

    @Test
    fun an_unreachable_site_is_left_to_the_webview() {
        val address = site { Triple(200, emptyMap(), ByteArray(0)) }
        sites.removeLast().stop(0)
        val retries = AtomicInteger()
        val stream = optimizer(FakeImageServer()).open(image("$address/a.jpg"), PageImages()) { retries.incrementAndGet() }!!
        assertThrows(IOException::class.java) { stream.read() }
        assertEquals(1, retries.get())
    }

    @Test
    fun an_image_that_may_belong_to_a_session_stays_direct() {
        val optimizer = optimizer(FakeImageServer { webp("x") }, Cookies(mapOf("https://exemple.fr/" to "session=1")))
        assertNull(optimizer.open(image("https://exemple.fr/avatar/moi"), PageImages()) {})
        assertNotNull(optimizer.open(image("https://exemple.fr/a.jpg"), PageImages()) {})
        assertNotNull(optimizer.open(image("https://autre.fr/avatar/12"), PageImages()) {})
        // Refusée par la page (accès entre sites) : redemandée une seule fois.
        assertTrue(optimizer.failed("https://exemple.fr/a.jpg"))
        assertFalse(optimizer.failed("https://exemple.fr/a.jpg"))
        assertFalse(optimizer.failed("https://exemple.fr/jamais.jpg"))
    }

    @Test
    fun leaving_the_page_frees_its_images_only() {
        val release = CountDownLatch(1)
        val server = FakeImageServer { url -> if ("rapide" in url) Thread.sleep(40) else release.await(); webp("réduite") }
        val optimizer = optimizer(server)
        // Serveur connu pour être rapide : la file s'allonge.
        optimizer.open(image("https://exemple.fr/rapide.jpg"), PageImages()) {}!!.use { it.readBytes() }
        val images = PageImages()
        images.nextPage()
        val old = (0 until 20).map { optimizer.open(image("https://exemple.fr/$it.jpg"), images) {}!! }
        val failures = AtomicInteger()
        val reader = thread { runCatching { old[0].read() }.onFailure { if (it is IOException) failures.incrementAndGet() } }
        images.nextPage()
        val new = optimizer.open(image("https://exemple.fr/nouvelle.jpg"), images) {}!!
        images.leave()
        // La lecture en attente est libérée sans que le serveur ait répondu.
        reader.join(5_000)
        assertEquals(1, failures.get())
        assertThrows(IOException::class.java) { old[19].also(InputStream::close).read() }
        release.countDown()
        assertEquals("réduite", String(new.readBytes()))
        assertTrue("les demandes en file sont abandonnées", server.asked.size <= 12)
    }

    @Test(timeout = 20_000)
    fun a_silent_server_does_not_hold_the_page() {
        val release = CountDownLatch(1)
        val address = site { Triple(200, emptyMap(), "directe".toByteArray()) }
        val optimizer = optimizer(FakeImageServer { release.await(); null })
        val images = PageImages()
        val first = optimizer.open(image("$address/0.jpg"), images) {}!!
        // Chaque image qui attend occupe un fil de la WebView : au-delà de six (vitesse inconnue), elle se débrouille.
        repeat(5) { assertNotNull(optimizer.open(image("$address/${it + 1}.jpg"), images) {}) }
        assertNull(optimizer.open(image("$address/6.jpg"), images) {})
        // Aucune réponse en une demi-seconde : la lecture n'attend plus le serveur.
        assertEquals("directe", String(first.readBytes()))
        images.closeAll()
        release.countDown()
    }

    @Test
    fun closing_the_tab_cuts_a_direct_download() {
        val started = CountDownLatch(1)
        val release = CountDownLatch(1)
        val address = site { started.countDown(); release.await(20, TimeUnit.SECONDS); Triple(200, emptyMap(), "trop tard".toByteArray()) }
        val images = PageImages()
        val stream = optimizer(FakeImageServer()).open(image("$address/a.jpg"), images) { throw AssertionError("page quittée") }!!
        val failures = AtomicInteger()
        val reader = thread { runCatching { stream.read() }.onFailure { if (it is IOException) failures.incrementAndGet() } }
        started.await()
        images.closeAll()
        reader.join(5_000)
        release.countDown()
        assertEquals(1, failures.get())
    }

    /** Toute la chaîne : le vrai client Rust, une réponse du serveur telle que le protocole la décrit. */
    @Test
    fun the_rust_client_brings_a_smaller_image() {
        val head = """{"status":200,"headers":[["Content-Type","image/webp"]],"originalSize":9000,"location":null}""".toByteArray()
        val frame = byteArrayOf(0) + java.nio.ByteBuffer.allocate(4).putInt(head.size).array() + head + "WEBP".toByteArray()
        var refuse = false
        val address = site {
            if (refuse) Triple(429, mapOf("Content-Type" to "application/json"), "{}".toByteArray())
            else Triple(200, mapOf("Content-Type" to "application/vnd.titanfox.optimized"), frame)
        }
        val account = """{"server":"$address","login":"moi","accountId":"a","deviceId":"d","token":"jeton","master":""}"""
        val cache = java.nio.file.Files.createTempDirectory("tf-images").toFile()
        val optimizer = NetworkOptimizer(ImageOptimizer(cache.path), null, Cookies())
        assertNull("rien sans réglage", optimizer.open(image("https://exemple.fr/a.jpg"), PageImages()) {})
        optimizer.configure(account, OptimizeLevel.MAXIMUM)
        assertNull("réseau local", optimizer.open(image("http://192.168.1.2/a.jpg"), PageImages()) {})
        assertEquals("WEBP", String(optimizer.open(image("https://exemple.fr/a.jpg"), PageImages()) {}!!.readBytes()))
        assertEquals(NetworkOptimizer.State(null, 9_000, frame.size.toLong()), optimizer.state.value)
        // Volume du jour atteint : la raison remonte, et plus rien n'est demandé.
        refuse = true
        val images = PageImages()
        optimizer.open(image("https://exemple.invalid/b.jpg"), images) {}!!.use { runCatching { it.read() } }
        assertEquals(OptimizeTrouble.QUOTA, optimizer.state.value.trouble)
        assertNull(optimizer.open(image("https://exemple.fr/c.jpg"), images) {})
        // Compte déconnecté ou réglage coupé.
        optimizer.configure(null, OptimizeLevel.MAXIMUM)
        assertNull(optimizer.state.value.trouble)
        assertNull(optimizer.open(image("https://exemple.fr/d.jpg"), images) {})
        cache.deleteRecursively()
    }

    @Test
    fun savings_survive_a_restart() {
        val prefs = RuntimeEnvironment.getApplication().getSharedPreferences("optimisation-essai", Context.MODE_PRIVATE)
        val first = NetworkOptimizer(FakeImageServer(OptimizeTrouble.QUOTA, OptimizeSavings(5_000u, 1_000u)), prefs)
        first.refresh(save = true)
        assertEquals(NetworkOptimizer.State(OptimizeTrouble.QUOTA, 5_000, 1_000), first.state.value)
        val second = NetworkOptimizer(FakeImageServer(savings = OptimizeSavings(100u, 300u)), prefs)
        second.refresh()
        assertEquals(NetworkOptimizer.State(null, 5_100, 1_300), second.state.value)
        assertEquals(3_800, second.state.value.saved)
    }

    private object NoStorage : BrowserStorage {
        override fun recordVisit(url: String, title: String) {}
        override fun setTitle(url: String, title: String) {}
    }

    /** Bloqueur d'essai : refuse ce qui vient de « pub.fr ». */
    private object Filter : ContentFilter {
        override fun script(incognito: Boolean) = ""
        override fun liveScript(incognito: Boolean) = ""
        override fun shouldBlock(url: String, page: String, accept: String, dest: String, incognito: Boolean) = "pub.fr" in url
        override fun clean(url: String): String? = null
        override fun blocksPopup(url: String, opener: String, incognito: Boolean) = false
        override fun blocksDocument(url: String, incognito: Boolean) = false
        override fun blockedPage(url: String) = ""
    }

    private fun webRequest(url: String) = object : WebResourceRequest {
        override fun getUrl(): Uri = Uri.parse(url)
        override fun isForMainFrame() = false
        override fun isRedirect() = false
        override fun hasGesture() = false
        override fun getMethod() = "GET"
        override fun getRequestHeaders() = mapOf("Accept" to accept)
    }

    @Test
    fun ads_come_first_and_private_tabs_stay_out() {
        var settings = AppSettings(optimize = true)
        val server = FakeImageServer { webp("réduite") }
        val browser = Browser({ settings }, NoStorage)
        browser.content = Filter
        browser.optimizer = optimizer(server)
        fun load(url: String, incognito: Boolean = false): String? {
            val tab = browser.newTab("https://exemple.fr/", select = false, incognito = incognito)
            return PageClient(tab, browser).shouldInterceptRequest(WebView(RuntimeEnvironment.getApplication()), webRequest(url))?.data?.use { String(it.readBytes()) }
        }
        assertEquals("réduite", load("https://exemple.fr/a.jpg"))
        assertEquals("", load("https://pub.fr/a.jpg"))
        assertNull(load("https://exemple.fr/b.jpg", incognito = true))
        settings = settings.copy(optimize = false)
        assertNull(load("https://exemple.fr/c.jpg"))
        assertEquals(1, server.asked.size)
    }
}

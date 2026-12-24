package io.github.loicdelaunay.titanfox.browser

import android.content.SharedPreferences
import android.os.SystemClock
import android.webkit.CookieManager
import androidx.webkit.CookieManagerCompat
import androidx.webkit.WebViewFeature
import io.github.loicdelaunay.titanfox.OptimizeLevel
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.util.Collections
import java.util.Locale
import java.util.concurrent.CancellationException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.ExecutionException
import java.util.concurrent.FutureTask
import java.util.concurrent.LinkedBlockingDeque
import java.util.concurrent.ThreadPoolExecutor
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import uniffi.titanfox_core_ffi.ImageOptimizerInterface
import uniffi.titanfox_core_ffi.OptimizeTrouble
import uniffi.titanfox_core_ffi.OptimizedImage

/**
 * Demandes menées en même temps : autant que la WebView en lit à la fois. Sur
 * une connexion très lente, davantage ne ferait que retarder la première.
 */
private const val WORKERS = 6

/**
 * Images attendues du serveur en même temps ; les suivantes sont laissées à
 * la WebView. Elle n'a que six à huit fils pour lire les réponses et poser
 * ses questions : une image qui attend en occupe un, et une file trop longue
 * retiendrait les scripts et la page suivante (treize secondes mesurées avec
 * 24 images sur un serveur qui répond en trois secondes). La file permise suit
 * donc la vitesse du serveur : elle doit pouvoir se vider en `DRAIN_MS`.
 */
private const val MAX_PENDING = 24
private const val MIN_PENDING = WORKERS
private const val DRAIN_MS = 3_000L

/**
 * Sans la moindre réponse pendant ce temps, le serveur est laissé de côté ;
 * assez long pour une connexion très lente, où le direct serait pire.
 */
private const val STALLED_MS = 15_000L
private const val MAX_REDIRECTS = 10
private const val CONNECT_TIMEOUT_MS = 10_000
private const val READ_TIMEOUT_MS = 20_000

/** Écart entre deux enregistrements des économies. */
private const val SAVE_EVERY_MS = 5_000L

/** Adresse qui nomme un format d'image matricielle (« a.jpg », « ?format=webp », « f_png »…). */
private val RASTER = Regex("""(^|[^a-z0-9])(jpe?g|jfif|png|webp|gif|avif|bmp|ico)([^a-z0-9]|$)""")

/**
 * En-têtes qui demandent une réponse précise : partie de fichier, vérification
 * d'une copie, accès entre sites (les en-têtes de la réponse compteraient).
 */
private val PRECISE = setOf("origin", "range", "if-range", "if-none-match", "if-modified-since", "authorization")

/** En-têtes que la connexion directe calcule elle-même. */
private val OWN_HEADERS = setOf("accept-encoding", "connection", "content-length", "cookie", "host")

/** Image demandée par une page. */
class ImageRequest(
    val url: String,
    headers: Map<String, String>,
    /** Adresse de la page affichée dans l'onglet. */
    val page: String,
    /** L'utilisateur accepte les cookies tiers. */
    val thirdPartyCookies: Boolean,
) {
    val headers: Map<String, String> = headers.mapKeys { it.key.lowercase() }

    /**
     * La balise d'image d'une page, et rien d'autre. Le type annoncé à la
     * WebView l'est avant d'avoir l'image : sans effet sur une image
     * matricielle (Blink regarde son contenu), mais un SVG ne s'afficherait
     * pas. Une adresse qui en parle reste donc en direct, comme les
     * vérifications « captcha », qui dépendent d'un cookie.
     */
    fun isPlainImage(method: String): Boolean {
        if (!method.equals("GET", ignoreCase = true) || headers.keys.any { it in PRECISE }) return false
        val dest = headers["sec-fetch-dest"]
        val image = if (dest.isNullOrEmpty()) headers["accept"].orEmpty().startsWith("image/") else dest == "image"
        val mode = headers["sec-fetch-mode"]
        val address = url.lowercase()
        return image && (mode.isNullOrEmpty() || mode == "no-cors") && "svg" !in address && "captcha" !in address
    }

    val looksRaster: Boolean get() = RASTER.containsMatchIn(url.lowercase().substringAfter("://").substringAfter('/', ""))
}

/** Cookies des images chargées en direct. */
interface ImageCookies {
    /** `sameSite` : image du même site que la page ; sinon, seuls les cookies permis entre sites. */
    fun get(url: String, sameSite: Boolean): String?
    fun set(url: String, cookie: String)
}

/** Les cookies de la WebView. */
object WebCookies : ImageCookies {
    override fun get(url: String, sameSite: Boolean): String? {
        val manager = CookieManager.getInstance()
        if (sameSite) return manager.getCookie(url)
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.GET_COOKIE_INFO)) return null
        return CookieManagerCompat.getCookieInfo(manager, url)
            .filter { cookie -> cookie.split(';').drop(1).any { it.trim().equals("SameSite=None", ignoreCase = true) } }
            .joinToString("; ") { it.substringBefore(';').trim() }
            .ifEmpty { null }
    }

    override fun set(url: String, cookie: String) = CookieManager.getInstance().setCookie(url, cookie)
}

/** Images d'un onglet en cours de chargement : abandonnées quand la page est quittée. */
class PageImages {
    private val streams = ConcurrentHashMap.newKeySet<OptimizedStream>()
    @Volatile private var page = 0

    /** Une autre page est demandée ; celle-ci reste affichée tant qu'elle n'arrive pas. */
    fun nextPage() {
        page++
    }

    /** La nouvelle page est là : les images des précédentes ne servent plus. */
    fun leave() = close(streams.filter { it.page < page })

    /** Onglet fermé ou endormi. */
    fun closeAll() = close(streams.toList())

    internal fun add(create: (page: Int, onClosed: (OptimizedStream) -> Unit) -> OptimizedStream): OptimizedStream =
        create(page) { streams.remove(it) }.also { streams.add(it) }

    /** Hors du fil de l'interface : fermer une connexion chiffrée écrit sur le réseau. */
    private fun close(streams: List<OptimizedStream>) {
        if (streams.isNotEmpty()) thread(name = "optimisation-fin") { streams.forEach { it.abandon() } }
    }
}

/**
 * Optimisation réseau : les images des pages sont demandées au serveur de
 * synchronisation, qui les réduit ; s'il ne le peut pas, elles se chargent en
 * direct. Le client (cache, serveur en panne, sites refusés) est celui de
 * l'ordinateur (`titanfox-optimize`, dans le cœur Rust).
 */
class NetworkOptimizer(
    private val server: ImageOptimizerInterface?,
    private val prefs: SharedPreferences? = null,
    private val cookies: ImageCookies = WebCookies,
    private val stalledMs: Long = STALLED_MS,
    private val sameSite: (String, String) -> Boolean = { a, b -> runCatching { uniffi.titanfox_core_ffi.sameSite(a, b) }.getOrDefault(a == b) },
) {
    data class State(
        /** Pourquoi rien n'est demandé au serveur en ce moment. */
        val trouble: OptimizeTrouble? = null,
        /** Octets que les sites auraient envoyés, et octets reçus, depuis toujours. */
        val original: Long = 0,
        val received: Long = 0,
    ) {
        val saved: Long get() = (original - received).coerceAtLeast(0)
    }

    private val stateFlow = MutableStateFlow(State(original = prefs?.getLong(ORIGINAL, 0) ?: 0, received = prefs?.getLong(RECEIVED, 0) ?: 0))
    val state: StateFlow<State> = stateFlow
    private var savedAt = 0L

    /** Adresses à ne plus intercepter (jusqu'au prochain lancement) : la WebView les garde alors dans son propre cache. */
    private val direct = recent()
    /** Adresses interceptées, pour reconnaître celles que la WebView n'a pas su afficher. */
    private val asked = recent()
    /** Sites qui servent des SVG sans le dire dans l'adresse. */
    private val svgHosts = ConcurrentHashMap.newKeySet<String>()

    /** La demande la plus récente passe d'abord : c'est celle de la page affichée. */
    private val pool = ThreadPoolExecutor(
        WORKERS, WORKERS, 30, TimeUnit.SECONDS,
        object : LinkedBlockingDeque<Runnable>() {
            override fun offer(e: Runnable): Boolean = offerFirst(e)
        },
    ) { job -> Thread(job, "optimisation").apply { isDaemon = true } }.apply { allowCoreThreadTimeOut(true) }

    /** Demandes sans réponse, et date de la dernière réponse. */
    private val pending = AtomicInteger()
    @Volatile private var lastAnswer = 0L

    /** Durée habituelle d'une réponse ; 0 : pas encore connue. */
    @Volatile private var answerMs = 0L

    /** Images que le serveur peut traiter sans retenir le reste de la page. */
    internal val allowance: Int
        get() = if (answerMs == 0L) MIN_PENDING else (DRAIN_MS * WORKERS / answerMs).coerceIn(MIN_PENDING.toLong(), MAX_PENDING.toLong()).toInt()

    /** Des demandes attendent et plus rien n'arrive (serveur éteint, tunnel…). */
    internal val stalled: Boolean get() = pending.get() > 0 && System.nanoTime() - lastAnswer > stalledMs * 1_000_000

    /** Applique le réglage ; `credentials` : compte de synchronisation (null : optimisation coupée). */
    fun configure(credentials: String?, level: OptimizeLevel) {
        runCatching { server?.configure(credentials, level.quality.toUByte(), level.maxWidth.toUInt()) }
        refresh()
    }

    /**
     * Flux de l'image, ou null s'il faut laisser faire la WebView. Rend la main
     * aussitôt : la WebView a peu de fils pour poser ses questions, une attente
     * ici retiendrait toute la page. C'est la première lecture qui attend.
     *
     * `onRetry` : l'image est à redemander par la page (SVG découvert trop tard).
     */
    fun open(request: ImageRequest, images: PageImages, onRetry: () -> Unit): InputStream? {
        val server = server ?: return null
        val url = request.url
        if (pending.get() >= allowance || stalled || url in direct || runCatching { server.wants(url) }.getOrDefault(false).not()) return null
        val host = hostOf(url)
        // Format inconnu : peut-être un SVG, ou une image propre à la session (jamais demandée sans ses cookies).
        if (!request.looksRaster && (host in svgHosts || cookies.get(url, sameSite = true) != null)) return null
        // Image d'un autre site avec ses cookies : la WebView seule sait si la page a le droit de la lire.
        if (request.thirdPartyCookies && cookies.get(url, sameSite = false) != null && !sameSite(host, hostOf(request.page))) return null
        asked.add(url)
        if (pending.getAndIncrement() == 0) lastAnswer = System.nanoTime()
        val answer = object : FutureTask<OptimizedImage?>({ ask(server, request) }) {
            // Appelé une fois, réponse reçue ou demande abandonnée.
            override fun done() {
                pending.decrementAndGet()
            }
        }
        val stream = images.add { page, onClosed -> OptimizedStream(this, request, answer, page, onRetry, onClosed) }
        pool.execute(answer)
        return stream
    }

    /** L'image `url` ne s'est pas affichée : à redemander en direct (vrai une seule fois) ? */
    fun failed(url: String): Boolean = asked.remove(url) && direct.add(url)

    private fun ask(server: ImageOptimizerInterface, request: ImageRequest): OptimizedImage? {
        val start = System.nanoTime()
        val image = runCatching {
            server.fetch(request.url, request.headers["user-agent"].orEmpty(), language(request), refererOrigin(request.headers["referer"]))
        }.getOrNull()
        lastAnswer = System.nanoTime()
        val took = (lastAnswer - start) / 1_000_000
        // Une image gardée sur le téléphone ne dit rien du serveur.
        if (took >= 20) answerMs = if (answerMs == 0L) took else (answerMs + took) / 2
        refresh()
        return image
    }

    /** Le serveur n'a besoin que du site d'où vient la demande, pas de la page. */
    private fun refererOrigin(referer: String?): String? =
        runCatching { URL(referer).let { "${it.protocol}://${it.authority}/" } }.getOrNull()

    internal fun toDirect(url: String) {
        asked.remove(url)
        direct.add(url)
    }

    internal fun forget(url: String) {
        asked.remove(url)
    }

    internal fun foundSvg(request: ImageRequest) {
        toDirect(request.url)
        if (!request.looksRaster) svgHosts.add(hostOf(request.url))
    }

    internal fun cancel(answer: FutureTask<*>) {
        answer.cancel(false)
        pool.remove(answer)
    }

    /** Met à jour l'état affiché et les économies enregistrées. */
    @Synchronized
    fun refresh(save: Boolean = false) {
        val server = server ?: return
        val (trouble, savings) = runCatching { server.trouble() to server.takeSavings() }.getOrElse { return }
        val old = stateFlow.value
        val new = State(trouble, old.original + savings.original.toLong(), old.received + savings.received.toLong())
        stateFlow.value = new
        val now = SystemClock.elapsedRealtime()
        if (save || (new.original != old.original && now - savedAt >= SAVE_EVERY_MS)) {
            savedAt = now
            prefs?.edit()?.putLong(ORIGINAL, new.original)?.putLong(RECEIVED, new.received)?.apply()
        }
    }

    /** « Effacer les données des sites » : images gardées comprises. */
    fun clearCache() {
        runCatching { server?.clearCache() }
    }

    /** Charge l'image comme la WebView l'aurait fait ; `onConnection` : pour pouvoir l'abandonner. */
    internal fun load(request: ImageRequest, onConnection: (HttpURLConnection) -> Unit): HttpURLConnection {
        var address = URL(request.url)
        val page = hostOf(request.page)
        repeat(MAX_REDIRECTS) {
            val connection = address.openConnection() as HttpURLConnection
            onConnection(connection)
            connection.instanceFollowRedirects = false
            connection.connectTimeout = CONNECT_TIMEOUT_MS
            connection.readTimeout = READ_TIMEOUT_MS
            request.headers.forEach { (name, value) -> if (name !in OWN_HEADERS) connection.setRequestProperty(name, value) }
            connection.setRequestProperty("Accept-Language", language(request))
            // Jamais de cookies pour l'image d'un autre site.
            val own = sameSite(address.host, page)
            if (own) cookies.get(address.toString(), sameSite = true)?.let { connection.setRequestProperty("Cookie", it) }
            val status = connection.responseCode
            if (own) {
                connection.headerFields.filterKeys { it.equals("Set-Cookie", ignoreCase = true) }.values.flatten().forEach { cookies.set(address.toString(), it) }
            }
            val location = connection.getHeaderField("Location")
            if (status !in REDIRECTS || location == null) return connection
            connection.disconnect()
            var next = URL(address, location)
            // D'un site chiffré vers un site qui ne l'est pas : chiffré quand même, comme Chrome.
            if (address.protocol == "https" && next.protocol == "http") next = URL("https" + next.toString().removePrefix("http"))
            if (next.protocol != "http" && next.protocol != "https") throw IOException("Redirection refusée")
            address = next
        }
        throw IOException("Trop de redirections")
    }

    private fun language(request: ImageRequest): String =
        request.headers["accept-language"] ?: Locale.getDefault().let { if (it.country.isEmpty()) it.language else "${it.toLanguageTag()},${it.language};q=0.9" }

    private fun hostOf(url: String): String = runCatching { URL(url).host.lowercase() }.getOrDefault("")

    private companion object {
        const val ORIGINAL = "original"
        const val RECEIVED = "received"
        val REDIRECTS = setOf(301, 302, 303, 307, 308)

        /** Les 2 000 dernières adresses, partagées entre les fils réseau. */
        fun recent(): MutableSet<String> = Collections.synchronizedSet(
            Collections.newSetFromMap(object : LinkedHashMap<String, Boolean>() {
                override fun removeEldestEntry(eldest: Map.Entry<String, Boolean>): Boolean = size > 2_000
            }),
        )
    }
}

/**
 * Image lue par la WebView : réponse du serveur, sinon chargement en direct.
 * Avant la première lecture, `available()` reste à zéro : la WebView prendrait
 * toute autre valeur pour la taille du fichier.
 */
class OptimizedStream internal constructor(
    private val optimizer: NetworkOptimizer,
    private val request: ImageRequest,
    private val answer: FutureTask<OptimizedImage?>,
    internal val page: Int,
    private val onRetry: () -> Unit,
    private val onClosed: (OptimizedStream) -> Unit,
) : InputStream() {
    @Volatile private var source: InputStream? = null
    @Volatile private var connection: HttpURLConnection? = null
    @Volatile private var closed = false
    private var finished = false

    /** Ensuite, il lui dit combien lire d'un coup (sinon, deux kilo-octets). */
    override fun available(): Int = runCatching { source?.available() }.getOrNull() ?: 0

    override fun read(): Int {
        val one = ByteArray(1)
        return if (read(one, 0, 1) < 0) -1 else one[0].toInt() and 0xFF
    }

    override fun read(b: ByteArray, off: Int, len: Int): Int {
        if (len == 0) return 0
        val stream = source ?: open().also { source = it }
        if (closed) throw IOException("Page quittée")
        return stream.read(b, off, len).also { if (it < 0) finished = true }
    }

    private fun open(): InputStream {
        val image = fromServer()
        if (image != null) {
            if (image.mime == SVG) wrongType()
            return ByteArrayInputStream(image.body)
        }
        optimizer.toDirect(request.url)
        val loaded = try {
            optimizer.load(request) {
                connection = it
                if (closed) throw IOException("Page quittée")
            }
        } catch (error: IOException) {
            // Certificat accepté par l'utilisateur, réseau particulier… : la WebView y arrivera peut-être.
            if (!closed) onRetry()
            throw error
        }
        if (loaded.contentType.orEmpty().substringBefore(';').trim().equals(SVG, ignoreCase = true)) wrongType()
        // Une image envoyée avec une erreur s'affiche quand même, comme dans tout navigateur.
        return (if (loaded.responseCode >= 400) loaded.errorStream else loaded.inputStream) ?: ByteArrayInputStream(ByteArray(0))
    }

    /** Réponse du serveur ; null : à charger en direct. */
    private fun fromServer(): OptimizedImage? {
        while (true) {
            try {
                return answer.get(250, TimeUnit.MILLISECONDS)
            } catch (_: TimeoutException) {
                if (!optimizer.stalled) continue
                optimizer.cancel(answer)
                return null
            } catch (_: CancellationException) {
                throw IOException("Page quittée")
            } catch (_: ExecutionException) {
                return null
            }
        }
    }

    /** Un SVG ne s'affiche pas sous un autre type : la page le redemande, en direct cette fois. */
    private fun wrongType(): Nothing {
        optimizer.foundSvg(request)
        if (!closed) onRetry()
        throw IOException("SVG à charger en direct")
    }

    /** Page quittée : l'échec qui suit ne dit rien de l'image. */
    internal fun abandon() {
        optimizer.forget(request.url)
        close()
    }

    override fun close() {
        if (closed) return
        closed = true
        onClosed(this)
        if (!answer.isDone) optimizer.cancel(answer)
        // Lue jusqu'au bout, la connexion peut resservir ; sinon elle est coupée.
        if (finished) runCatching { source?.close() } else runCatching { connection?.disconnect() }
    }

    private companion object {
        const val SVG = "image/svg+xml"
    }
}

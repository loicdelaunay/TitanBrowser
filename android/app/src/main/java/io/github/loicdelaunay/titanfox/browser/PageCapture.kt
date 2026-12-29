package io.github.loicdelaunay.titanfox.browser

import android.app.ActivityManager
import android.content.ClipData
import android.content.ClipboardManager
import android.content.ContentValues
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Paint
import android.graphics.Rect
import android.graphics.RectF
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.provider.MediaStore
import android.view.PixelCopy
import android.webkit.WebView
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.FileProvider
import io.github.loicdelaunay.titanfox.BuildConfig
import io.github.loicdelaunay.titanfox.JSON
import io.github.loicdelaunay.titanfox.ui.activityOf
import java.io.File
import java.io.IOException
import java.util.Locale
import kotlin.coroutines.resume
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import kotlin.math.sqrt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlinx.serialization.Serializable

/** Ce qui est capturé, comme sur ordinateur. */
enum class Shot { FULL, VISIBLE, ELEMENT }

/** Zone de la page, en pixels CSS. */
@Serializable
data class Area(val x: Double, val y: Double, val width: Double, val height: Double)

/** Taille de la page et place de sa partie visible, en pixels CSS. */
@Serializable
data class PageMetrics(
    val x: Double,
    val y: Double,
    val viewWidth: Double,
    val viewHeight: Double,
    val width: Double,
    val height: Double,
    /** Largeur de la page quand elle n'est pas agrandie par deux doigts. */
    val layoutWidth: Double,
) {
    fun shows(area: Area): Boolean =
        area.x >= x - 0.5 && area.y >= y - 0.5 && area.x + area.width <= x + viewWidth + 0.5 && area.y + area.height <= y + viewHeight + 0.5

    /** Partie de la zone (donnée par la page, donc quelconque) qui est dans la page. */
    fun clip(area: Area): Area? {
        if (listOf(area.x, area.y, area.width, area.height).any { !it.isFinite() }) return null
        val left = max(area.x, 0.0)
        val top = max(area.y, 0.0)
        val right = min(area.x + area.width, width)
        val bottom = min(area.y + area.height, height)
        return if (right - left >= 1 && bottom - top >= 1) Area(left, top, right - left, bottom - top) else null
    }
}

/** Réduction de l'image et hauteur gardée. */
data class Fit(val shrink: Double, val height: Double)

/** Une image plus réduite que cela ne se lit plus : elle est coupée. */
private const val MIN_SHRINK = 0.4

/**
 * Mémoire bornée : au-delà de `maxPixels`, l'image est réduite, puis coupée.
 * Une page sans fin ne donne pas une image sans fin. `scale` : pixels de
 * l'écran par pixel CSS.
 */
fun fitCapture(area: Area, scale: Double, maxPixels: Double): Fit {
    val pixels = area.width * area.height * scale * scale
    if (pixels <= maxPixels) return Fit(1.0, area.height)
    val shrink = max(sqrt(maxPixels / pixels), MIN_SHRINK)
    val final = scale * shrink
    return Fit(shrink, min(area.height, maxPixels / (area.width * final * final)))
}

/** Image copiée, affichée un instant avec « Enregistrer » et « Partager ». */
class CapturedPage(val preview: Bitmap, val file: File, val uri: Uri, val host: String, val cut: Boolean) {
    var saved by mutableStateOf(false)
        internal set
}

/**
 * « Capturer la page » : la page entière, sa partie visible ou un élément,
 * copié dans le presse-papiers. Android ne donne que ce qui est à l'écran
 * (PixelCopy) : au-delà, la page défile écran par écran, les images sont
 * assemblées, puis elle revient en place, comme sur Mac.
 */
class PageCapture(private val browser: Browser, private val scope: CoroutineScope) {
    /** Onglet où l'utilisateur choisit un élément. */
    private var picking: Long? = null

    /** Capture en cours : les barres ne bougent pas et rien ne recouvre la page. */
    var running by mutableStateOf(false)
        private set

    var shown by mutableStateOf<CapturedPage?>(null)
        private set

    private val copies by lazy { Handler(HandlerThread("titanfox-captures").apply { start() }.looper) }

    fun start(tab: Tab, shot: Shot) {
        val view = tab.webView ?: return
        shown = null
        if (shot != Shot.ELEMENT) return run(tab, view, shot, null)
        picking = tab.id
        view.evaluateJavascript("window.__tfPickElement && window.__tfPickElement(true)", null)
    }

    /** Réponse du sélecteur ; vrai si elle était pour la capture (sinon : « masquer un élément »). */
    internal fun onPicked(tab: Tab, answer: String): Boolean {
        if (picking != tab.id) return false
        picking = null
        val view = tab.webView ?: return true
        // Vide : l'utilisateur a renoncé.
        if (answer.isEmpty() || answer.length > 500) return true
        val area = runCatching { JSON.decodeFromString<Area>(answer) }.getOrNull() ?: return true
        run(tab, view, Shot.ELEMENT, area)
        return true
    }

    fun forget(tab: Tab) {
        if (picking == tab.id) picking = null
    }

    fun dismiss() {
        shown = null
    }

    private fun run(tab: Tab, view: WebView, shot: Shot, area: Area?) {
        if (running) return
        running = true
        scope.launch {
            val result = try {
                // Le temps que la liste des mots de passe, la recherche… disparaissent.
                frame(view)
                capture(tab, view, shot, area)
            } catch (error: CaptureFailed) {
                browser.messages.tryEmit("Capture impossible : ${error.message}.")
                null
            } catch (_: OutOfMemoryError) {
                browser.messages.tryEmit("Capture impossible : pas assez de mémoire.")
                null
            } finally {
                running = false
            }
            shown = result ?: return@launch
            delay(PREVIEW)
            if (shown === result) shown = null
        }
    }

    private suspend fun capture(tab: Tab, view: WebView, shot: Shot, area: Area?): CapturedPage {
        val context = view.context
        val (image, cut) = if (shot == Shot.VISIBLE) screen(view) to false else assemble(view, shot, area)
        val host = tab.host
        return withContext(Dispatchers.IO) {
            try {
                val file = File(folder(context), "capture-${System.currentTimeMillis()}.png")
                file.outputStream().use { if (!image.compress(Bitmap.CompressFormat.PNG, 100, it)) throw IOException() }
                val uri = FileProvider.getUriForFile(context, "${BuildConfig.APPLICATION_ID}.files", file)
                val clip = ClipData.newUri(context.contentResolver, "Capture de $host", uri)
                withContext(Dispatchers.Main) { context.getSystemService(ClipboardManager::class.java).setPrimaryClip(clip) }
                CapturedPage(preview(image), file, uri, host, cut)
            } catch (_: IOException) {
                throw CaptureFailed("l'image n'a pas pu être écrite")
            } finally {
                image.recycle()
            }
        }
    }

    /** Zone qui dépasse de l'écran. Vrai : l'image est coupée. */
    private suspend fun assemble(view: WebView, shot: Shot, asked: Area?): Pair<Bitmap, Boolean> {
        val before = measure(view)
        // Page agrandie avec deux doigts : elle reprend sa largeur le temps de la capture.
        val zoom = (before.viewWidth / before.layoutWidth).takeIf { it < 0.99 }
        if (zoom != null) {
            view.zoomBy(zoom.toFloat().coerceIn(0.02f, 1f))
            delay(ZOOM)
        }
        try {
            val page = measure(view)
            val area = when (shot) {
                Shot.ELEMENT -> page.clip(asked!!) ?: throw CaptureFailed("l'élément n'a pas de surface visible")
                else -> Area(0.0, 0.0, page.viewWidth, page.height)
            }
            return if (page.shows(area)) crop(screen(view), page, area) to false else scrollThrough(view, page, area)
        } finally {
            eval(view, PIN)
            if (zoom != null) {
                view.zoomBy((1 / zoom).toFloat().coerceIn(1f, 50f))
                delay(ZOOM)
            }
            scroll(view, before.x, before.y)
        }
    }

    private suspend fun scrollThrough(view: WebView, page: PageMetrics, area: Area): Pair<Bitmap, Boolean> {
        var whole: Assembly? = null
        var top = area.y
        var end = area.y + area.height
        while (top < end) {
            scroll(view, area.x, top)
            settle(view)
            val at = measure(view)
            val part = screen(view)
            val canvas = whole ?: run {
                val scale = part.width / at.viewWidth.coerceAtLeast(1.0)
                val fit = fitCapture(area, scale, maxPixels(view.context))
                end = area.y + fit.height
                Assembly(area.copy(height = fit.height), scale * fit.shrink).also { whole = it }
            }
            withContext(Dispatchers.Default) { canvas.paste(part, at) }
            // Une fois le haut pris : les barres qui suivent le défilement se répéteraient.
            if (top == area.y) eval(view, UNPIN)
            // La page ne défile pas plus loin.
            if (at.y + at.viewHeight <= top + 0.5) break
            top = at.y + at.viewHeight
        }
        val image = whole ?: throw CaptureFailed("zone vide")
        return image.bitmap to (end < area.y + area.height - 0.5)
    }

    /** Image assemblée au fil du défilement ; `scale` : ses pixels par pixel CSS. */
    private class Assembly(private val area: Area, private val scale: Double) {
        val bitmap: Bitmap = Bitmap.createBitmap(side(area.width), side(area.height), Bitmap.Config.ARGB_8888)
        private val canvas = Canvas(bitmap)
        private val paint = Paint(Paint.FILTER_BITMAP_FLAG)

        private fun side(length: Double) = (length * scale).roundToInt().coerceAtLeast(1)

        fun paste(screen: Bitmap, at: PageMetrics) {
            val left = ((at.x - area.x) * scale).roundToInt().toFloat()
            val top = ((at.y - area.y) * scale).roundToInt().toFloat()
            canvas.drawBitmap(screen, null, RectF(left, top, left + (at.viewWidth * scale).toFloat(), top + (at.viewHeight * scale).toFloat()), paint)
            screen.recycle()
        }
    }

    private suspend fun crop(screen: Bitmap, page: PageMetrics, area: Area): Bitmap = withContext(Dispatchers.Default) {
        Assembly(area, screen.width / page.viewWidth.coerceAtLeast(1.0)).also { it.paste(screen, page) }.bitmap
    }

    // --- Page ------------------------------------------------------------------------

    private suspend fun eval(view: WebView, script: String): String? = withTimeoutOrNull(ANSWER) {
        suspendCancellableCoroutine { next -> view.evaluateJavascript(script) { if (next.isActive) next.resume(it) } }
    }

    private suspend fun measure(view: WebView): PageMetrics {
        val json = eval(view, MEASURE)?.let { runCatching { JSON.decodeFromString<String>(it) }.getOrNull() }
        return json?.let { runCatching { JSON.decodeFromString<PageMetrics>(it) }.getOrNull() }?.takeIf { it.viewWidth >= 1 && it.layoutWidth >= 1 }
            ?: throw CaptureFailed("la page ne se laisse pas mesurer")
    }

    private suspend fun scroll(view: WebView, x: Double, y: Double) {
        eval(view, String.format(Locale.ROOT, "scrollTo({ left: %f, top: %f, behavior: 'instant' })", x, y))
    }

    /** Laisse la page se dessiner, et les images de l'écran arriver (1,2 s au plus). */
    private suspend fun settle(view: WebView) {
        for (i in 0 until 8) {
            delay(PAINT)
            if (eval(view, LOADED) != "false") break
        }
        frame(view)
    }

    /** Attend que l'état actuel de la page soit celui de l'écran. */
    private suspend fun frame(view: WebView) {
        withTimeoutOrNull(1_000) {
            suspendCancellableCoroutine { next ->
                view.postVisualStateCallback(0, object : WebView.VisualStateCallback() {
                    // Prêt à être dessiné : à l'écran deux images plus tard.
                    override fun onComplete(requestId: Long) = view.postOnAnimation { view.postOnAnimation { if (next.isActive) next.resume(Unit) } }
                })
                view.invalidate()
            }
        }
        delay(50)
    }

    /** Ce que la page montre à l'écran, copié par le processeur graphique (vidéos comprises). */
    private suspend fun screen(view: WebView): Bitmap {
        val window = activityOf(view.context)?.window
        if (window == null || !view.isAttachedToWindow || !view.isShown || view.width <= 0 || view.height <= 0) throw CaptureFailed("la page n'est pas affichée")
        val origin = IntArray(2).also(view::getLocationInWindow)
        val rect = Rect(origin[0], origin[1], origin[0] + view.width, origin[1] + view.height)
        val bitmap = Bitmap.createBitmap(view.width, view.height, Bitmap.Config.ARGB_8888)
        val result = suspendCancellableCoroutine { next ->
            try {
                PixelCopy.request(window, rect, bitmap, { if (next.isActive) next.resume(it) }, copies)
            } catch (_: IllegalArgumentException) {
                next.resume(PixelCopy.ERROR_SOURCE_NO_DATA)
            }
        }
        if (result != PixelCopy.SUCCESS) throw CaptureFailed("Android n'a pas donné l'image de la page")
        return bitmap
    }

    private fun maxPixels(context: Context): Double =
        if (context.getSystemService(ActivityManager::class.java)?.isLowRamDevice == true) 12_000_000.0 else 40_000_000.0

    /** Aperçu : la largeur de l'image, le haut seulement si elle est longue. */
    private fun preview(image: Bitmap): Bitmap {
        val height = min(image.height, image.width * 3 / 4).coerceAtLeast(1)
        val scale = min(1f, 480f / image.width)
        val small = Bitmap.createBitmap((image.width * scale).toInt().coerceAtLeast(1), (height * scale).toInt().coerceAtLeast(1), Bitmap.Config.ARGB_8888)
        Canvas(small).drawBitmap(image, Rect(0, 0, image.width, height), Rect(0, 0, small.width, small.height), Paint(Paint.FILTER_BITMAP_FLAG))
        return small
    }

    // --- Garder et partager ---------------------------------------------------------------

    /** Copie l'image dans Images/TitanFox. */
    fun save(context: Context, captured: CapturedPage) {
        scope.launch {
            val done = withContext(Dispatchers.IO) {
                runCatching {
                    val name = "TitanFox ${captured.host} ${java.text.SimpleDateFormat("yyyy-MM-dd HH.mm.ss", Locale.ROOT).format(java.util.Date())}.png"
                    val values = ContentValues().apply {
                        put(MediaStore.Images.Media.DISPLAY_NAME, name.replace(Regex("""[/\\:*?"<>|]"""), "-"))
                        put(MediaStore.Images.Media.MIME_TYPE, "image/png")
                        put(MediaStore.Images.Media.RELATIVE_PATH, "Pictures/TitanFox")
                    }
                    val uri = context.contentResolver.insert(MediaStore.Images.Media.EXTERNAL_CONTENT_URI, values) ?: throw IOException()
                    context.contentResolver.openOutputStream(uri).use { out -> captured.file.inputStream().use { it.copyTo(out ?: throw IOException()) } }
                }.isSuccess
            }
            captured.saved = done
            browser.messages.tryEmit(if (done) "Image enregistrée dans Images/TitanFox." else "L'image n'a pas pu être enregistrée.")
        }
    }

    fun share(context: Context, captured: CapturedPage) {
        val send = Intent(Intent.ACTION_SEND).setType("image/png").putExtra(Intent.EXTRA_STREAM, captured.uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        send.clipData = ClipData.newRawUri("", captured.uri)
        context.startActivity(Intent.createChooser(send, "Partager la capture").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
    }

    private class CaptureFailed(message: String) : Exception(message)

    companion object {
        private const val ANSWER = 5_000L
        private const val PAINT = 150L
        private const val ZOOM = 400L
        /** Durée de l'aperçu. */
        private const val PREVIEW = 10_000L

        /** Dossier des captures : les précédentes y restent un jour, le temps d'être collées. */
        fun folder(context: Context): File = File(context.cacheDir, "captures").apply {
            mkdirs()
            val old = System.currentTimeMillis() - 24 * 3_600_000L
            val files = listFiles().orEmpty().sortedByDescending { it.lastModified() }
            files.filterIndexed { i, file -> i >= 4 || file.lastModified() < old }.forEach { it.delete() }
        }

        private const val MEASURE =
            "(() => { const r = document.scrollingElement || document.documentElement, b = document.body, v = window.visualViewport; " +
                "const layout = document.documentElement.clientWidth || innerWidth; " +
                "return JSON.stringify({ x: v ? v.pageLeft : scrollX, y: v ? v.pageTop : scrollY, viewWidth: v ? v.width : innerWidth, " +
                "viewHeight: v ? v.height : innerHeight, width: Math.max(r.scrollWidth, layout), " +
                "height: Math.max(r.scrollHeight, b ? b.scrollHeight : 0, innerHeight), layoutWidth: Math.max(layout, 1) }); })()"

        // Mêmes scripts que sur ordinateur (shell/src/browser/page_capture.rs).

        /** Barres qui suivent le défilement : une barre collante reprend sa place, une barre fixe est cachée. */
        private const val UNPIN =
            "(() => { if (window.__tfUnpinned) return; const kept = window.__tfUnpinned = []; " +
                "for (const e of Array.prototype.slice.call(document.querySelectorAll('body *'), 0, 30000)) { " +
                "const p = getComputedStyle(e).position; if (p !== 'fixed' && p !== 'sticky') continue; " +
                "kept.push([e, e.getAttribute('style')]); " +
                "if (p === 'fixed') e.style.setProperty('visibility', 'hidden', 'important'); " +
                "else { e.style.setProperty('position', 'relative', 'important'); e.style.setProperty('inset', 'auto', 'important'); } } })()"
        private const val PIN =
            "(() => { for (const [e, style] of window.__tfUnpinned || []) { " +
                "if (style === null) e.removeAttribute('style'); else e.setAttribute('style', style); } delete window.__tfUnpinned; })()"

        /** Images de l'écran chargées ? */
        private const val LOADED =
            "Array.from(document.images).every((i) => { const r = i.getBoundingClientRect(); return i.complete || r.bottom < 0 || r.top > innerHeight; })"
    }
}

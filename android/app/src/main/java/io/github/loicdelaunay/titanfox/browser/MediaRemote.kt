package io.github.loicdelaunay.titanfox.browser

import android.webkit.WebView
import io.github.loicdelaunay.titanfox.JSON
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.serialization.Serializable
import kotlin.coroutines.resume

/** Média (vidéo ou son) de la page, vu par le pupitre du mode table. */
@Serializable
data class MediaState(
    val paused: Boolean,
    /** Position et durée, en secondes (durée 0 : direct ou inconnue). */
    val time: Double,
    val duration: Double,
    val muted: Boolean,
    val rate: Double,
    val video: Boolean,
)

/**
 * Commandes du média de la page depuis l'interface (mode table) : le script
 * choisit le média en lecture, sinon le plus grand, et le garde pour les
 * commandes suivantes. Seulement le document principal (pas les cadres).
 */
object MediaRemote {
    private const val PROBE = """(() => {
  const all = Array.from(document.querySelectorAll('video, audio'));
  const score = (e) => (e.paused ? 0 : 1e9) + (e.readyState > 0 ? 1e6 : 0) + (e.clientWidth || 0) * (e.clientHeight || 0);
  const m = all.sort((a, b) => score(b) - score(a))[0];
  window.__tfMedia = m || null;
  if (!m || !(m.duration > 0 || !m.paused)) return null;
  return { paused: m.paused, time: m.currentTime || 0, duration: isFinite(m.duration) ? m.duration : 0,
           muted: m.muted, rate: m.playbackRate || 1, video: m.tagName === 'VIDEO' };
})()"""

    /** État du média de la page, ou null s'il n'y en a pas. */
    suspend fun probe(view: WebView): MediaState? = suspendCancellableCoroutine { continuation ->
        view.evaluateJavascript(PROBE) { json ->
            val state = json?.takeIf { it != "null" }?.let { runCatching { JSON.decodeFromString<MediaState>(it) }.getOrNull() }
            if (continuation.isActive) continuation.resume(state)
        }
    }

    private fun run(view: WebView, body: String) =
        view.evaluateJavascript("(() => { const m = window.__tfMedia; if (!m) return; $body })()", null)

    fun togglePlay(view: WebView) = run(view, "if (m.paused) { m.play(); } else { m.pause(); }")

    fun seekBy(view: WebView, seconds: Int) =
        run(view, "m.currentTime = Math.max(0, Math.min(isFinite(m.duration) ? m.duration : 1e9, m.currentTime + ($seconds)));")

    fun seekTo(view: WebView, seconds: Double) = run(view, "m.currentTime = $seconds;")

    fun toggleMute(view: WebView) = run(view, "m.muted = !m.muted;")

    fun setRate(view: WebView, rate: Double) = run(view, "m.playbackRate = $rate;")

    /** Défilement de la page (boutons d'action du pupitre). */
    fun scroll(view: WebView, pages: Double) =
        view.evaluateJavascript("window.scrollBy({ top: window.innerHeight * ($pages), behavior: 'smooth' })", null)
}

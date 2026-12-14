package io.github.loicdelaunay.titanfox.browser

import android.content.Context
import android.content.res.Configuration
import android.webkit.WebView
import io.github.loicdelaunay.titanfox.AppSettings

/**
 * Mode lecture : l'article de la page (Readability, comme le mode lecture de
 * Firefox) affiché sans distraction, avec le thème, la taille et la police
 * choisis. Les scripts sont dans les ressources (`assets/reader`).
 */
object Reader {
    @Volatile private var library: String? = null

    /** Readability et le script de TitanFox, lus une fois. */
    private fun library(context: Context): String = library ?: buildString {
        for (name in listOf("Readability.js", "Readability-readerable.js", "reader.js")) {
            context.assets.open("reader/$name").bufferedReader().use { append(it.readText()).append('\n') }
        }
    }.also { library = it }

    /** Exécute `call` une fois la bibliothèque chargée dans la page. */
    private fun run(view: WebView, call: String, result: ((String?) -> Unit)? = null) {
        val script = "(() => { if (!window.__tfReader) { ${library(view.context)} } return $call; })()"
        view.evaluateJavascript(script) { result?.invoke(it) }
    }

    /** La page ressemble-t-elle à un article ? */
    fun check(view: WebView, done: (Boolean) -> Unit) = run(view, "window.__tfReader.readerable()") { done(it == "true") }

    /** Affiche l'article en mode lecture ; faux s'il n'y a pas d'article. */
    fun enter(view: WebView, settings: AppSettings, done: (Boolean) -> Unit) =
        run(view, "window.__tfReader.enter(${options(view.context, settings)})") { done(it == "true") }

    /** Nouveau thème, taille ou police, sans recharger l'article. */
    fun style(view: WebView, settings: AppSettings) = run(view, "window.__tfReader.style(${options(view.context, settings)})")

    private fun options(context: Context, settings: AppSettings): String {
        val theme = when (settings.readerTheme) {
            "light", "sepia", "dark" -> settings.readerTheme
            // « auto » : le thème de TitanFox (clair ou sombre).
            else -> if (dark(context, settings)) "dark" else "light"
        }
        return """{"theme":"$theme","size":${settings.readerFontSize.coerceIn(12, 32)},"serif":${settings.readerSerif}}"""
    }

    private fun dark(context: Context, settings: AppSettings): Boolean = when (settings.themeMode) {
        "dark" -> true
        "light" -> false
        else -> (context.resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK) == Configuration.UI_MODE_NIGHT_YES
    }
}

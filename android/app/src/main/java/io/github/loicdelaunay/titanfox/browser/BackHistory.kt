package io.github.loicdelaunay.titanfox.browser

/**
 * Où mène « Retour » dans un onglet. Comme Chrome, il saute les pages que
 * personne n'a touchées et qui sont parties toutes seules vers une autre :
 * les pages de redirection (liens de Gemini, de Google…). Revenir dessus
 * renverrait aussitôt en avant, sans jamais pouvoir quitter la page.
 */
class BackHistory {
    /** Places, dans l'historique de la WebView, à sauter. */
    private val skipped = mutableSetOf<Int>()
    private var index = -1
    private var url: String? = null

    /** La page affichée a été touchée, ou l'application la quitte à la demande de l'utilisateur. */
    var touched = false

    /** La WebView affiche l'entrée `newIndex` ; `previousUrl` : adresse de l'entrée juste avant. */
    fun commit(newIndex: Int, newUrl: String?, previousUrl: String?) {
        // Historique plein (50 pages) : la plus ancienne a disparu, tout recule d'une place.
        if (newIndex == index && newUrl != url && previousUrl != null && previousUrl == url) {
            val shifted = skipped.map { it - 1 }
            skipped.clear()
            skipped.addAll(shifted.filter { it >= 0 })
            index--
        }
        if (newIndex > index) {
            if (index >= 0) if (touched) skipped.remove(index) else skipped.add(index)
            skipped.removeAll { it >= newIndex }
        }
        if (newIndex != index) touched = false
        index = newIndex
        url = newUrl
    }

    /** Nombre de pages à reculer ; `null` : rien où revenir dans cet onglet. */
    fun steps(): Int? = (index - 1 downTo 0).firstOrNull { it !in skipped }?.let { it - index }
}

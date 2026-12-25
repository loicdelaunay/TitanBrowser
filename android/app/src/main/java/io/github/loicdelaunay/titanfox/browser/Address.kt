package io.github.loicdelaunay.titanfox.browser

import android.net.Uri

/** Transforme ce qui est tapé dans la barre d'adresse en adresse ou en recherche. */
object Address {
    private val schemes = setOf("http", "https", "about", "data", "javascript", "file", "titanfox", "view-source")
    private val localHost = Regex("""^(localhost|127\.\d+\.\d+\.\d+|10\.\d+\.\d+\.\d+|192\.168\.\d+\.\d+|172\.(1[6-9]|2\d|3[01])\.\d+\.\d+|[\w-]+\.local)(:\d+)?(/.*)?$""", RegexOption.IGNORE_CASE)
    private val hostLike = Regex("""^([\w-]+\.)+[a-z][\w-]*(:\d+)?([/?#].*)?$""", RegexOption.IGNORE_CASE)
    private val ipLike = Regex("""^\d{1,3}(\.\d{1,3}){3}(:\d+)?([/?#].*)?$""")

    /** Adresse à charger ; `searchPrefix` sert quand le texte n'est pas une adresse. */
    fun resolve(input: String, searchPrefix: String): String {
        val text = withoutTerminalSpaces(input.trim())
        if (text.isEmpty()) return NEW_TAB_URL
        val scheme = text.substringBefore(':', "").lowercase()
        if (scheme in schemes && text.contains(':')) return text
        if (!text.contains(' ')) {
            if (localHost.matches(text) || ipLike.matches(text)) return "http://$text"
            if (hostLike.matches(text)) return "https://$text"
        }
        return searchPrefix + Uri.encode(text)
    }

    /**
     * Une longue adresse copiée d'un terminal arrive coupée en lignes (changées
     * en espaces par le champ) : recollée. Un seul espace dans une adresse
     * courte en fait partie. Comme sur ordinateur.
     */
    private fun withoutTerminalSpaces(text: String): String {
        val web = text.startsWith("http://", ignoreCase = true) || text.startsWith("https://", ignoreCase = true)
        if (!web || text.none(Char::isWhitespace)) return text
        val parts = text.split(Regex("""\s+"""))
        return if (text.length > 200 || parts.joinToString(" ") != text) parts.joinToString("") else text.replace(" ", "%20")
    }

    /** Adresse lisible : sans « https:// » ni « www. », ni barre finale. */
    fun pretty(url: String): String {
        if (url == NEW_TAB_URL) return ""
        return url.removePrefix("https://").removePrefix("http://").removePrefix("www.").removeSuffix("/")
    }

    /** Requête de recherche d'une adresse de résultats (pour la réafficher), sinon null. */
    fun searchTerms(url: String, searchPrefix: String): String? =
        if (url.startsWith(searchPrefix)) Uri.parse(url).getQueryParameter(Uri.parse(searchPrefix).queryParameterNames.firstOrNull() ?: "q") else null
}

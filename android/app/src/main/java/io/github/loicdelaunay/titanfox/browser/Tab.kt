package io.github.loicdelaunay.titanfox.browser

import android.graphics.Bitmap
import android.net.Uri
import android.os.Bundle
import android.webkit.WebView
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** Page Nouvel onglet (dessinée par l'application, sans WebView). */
const val NEW_TAB_URL = "titanfox://newtab"

/** Un onglet : son état observable par l'interface et sa WebView (créée à la demande). */
class Tab internal constructor(
    val id: Long,
    url: String,
    title: String = "",
    /** Navigation privée : ni historique, ni session, ni synchronisation. */
    val incognito: Boolean = false,
    /** Onglet qui l'a ouvert (fenêtre surgissante, lien) : on y revient à sa fermeture. */
    val openerId: Long? = null,
) {
    var url by mutableStateOf(url)
    var title by mutableStateOf(title)
    var favicon by mutableStateOf<Bitmap?>(null)
    /** Couleur de thème du site (ARGB), pour teinter le cadre. */
    var themeColor by mutableStateOf<Int?>(null)
    var progress by mutableIntStateOf(100)
    var loading by mutableStateOf(false)
    var canGoBack by mutableStateOf(false)
    /** Où mène « Retour » (pages de redirection sautées). */
    internal var history = BackHistory()
    /** Ouvert par une autre application : « Retour » y ramène et ferme l'onglet, comme Chrome. */
    internal var external = false
    var canGoForward by mutableStateOf(false)
    /** Aperçu de la page pour la grille des onglets. */
    var thumbnail by mutableStateOf<Bitmap?>(null)
    /** Version pour ordinateur demandée. */
    var desktopMode by mutableStateOf(false)
    /** Le moteur de la page s'est arrêté : rechargée à la prochaine visite. */
    var crashed by mutableStateOf(false)
    /** La page ne s'est pas affichée (http, certificat, réseau) : TitanFox montre la sienne. */
    var problem by mutableStateOf<PageProblem?>(null)
    /** Le même, vu des fils réseau : la page qui commence est celle qui a échoué. */
    @Volatile internal var pendingProblem: PageProblem? = null
    /** L'utilisateur a accepté le certificat non valable de ce site. */
    var certificateAccepted by mutableStateOf(false)
    /** La page ressemble à un article : le mode lecture est proposé. */
    var readerable by mutableStateOf(false)
    /** L'article est affiché en mode lecture. */
    var readerMode by mutableStateOf(false)
    /** Dernier endroit touché dans la page, en pixels de la fenêtre (menu d'appui long). */
    internal var lastTouch: Pair<Int, Int>? = null
    /** Groupe d'onglets ([TabGroup.id]) ; null : hors groupe. */
    var groupId by mutableStateOf<Long?>(null)
    var lastActive: Long = System.currentTimeMillis()
    /** Rang de son dernier affichage ; 0 : jamais affiché. */
    var shownOrder = 0L

    /** Publicités et traqueurs bloqués sur la page affichée. */
    var blocked by mutableIntStateOf(0)
    /** Rapport du script de la page : déjà sombre, mode sombre appliqué. */
    var pageIsDark by mutableStateOf(false)
    var darkApplied by mutableStateOf(false)

    /** Script de document enregistré dans la WebView (remplacé quand les réglages changent). */
    internal var scriptHandler: androidx.webkit.ScriptHandler? = null
    internal var addonHandlers: List<androidx.webkit.ScriptHandler> = emptyList()
    /** Script des notifications des sites. */
    internal var notificationHandler: androidx.webkit.ScriptHandler? = null
    /** Script des mots de passe (absent si le gestionnaire n'agit pas dans les pages). */
    internal var passwordHandler: androidx.webkit.ScriptHandler? = null

    /**
     * Fenêtre demandée par une page, pas encore devenue un onglet : adresse
     * de la page qui l'a ouverte (le bloqueur juge sa première adresse).
     */
    @Volatile internal var windowOpener: String? = null

    /** Adresse en `.user.js` qui est en fait une page web : à ouvrir normalement. */
    internal var scriptBypass: String? = null

    /** Garde de la lecture automatique « sans son seulement » (script de document). */
    internal var autoplayHandler: androidx.webkit.ScriptHandler? = null
    /** Images et cadres bloqués, à masquer dans la page. */
    internal val blockedMedia = java.util.concurrent.ConcurrentLinkedQueue<String>()

    /** Images optimisées en cours de chargement. */
    internal val images = PageImages()
    /** Images à redemander par la page (voir [Browser.retryImage]). */
    internal val imageRetries = java.util.concurrent.ConcurrentLinkedQueue<String>()

    internal var webView: WebView? = null
    /** Historique de navigation gardé quand la WebView est libérée (onglet en sommeil). */
    internal var savedState: Bundle? = null

    val isNewTab: Boolean get() = url == NEW_TAB_URL
    val isSecure: Boolean get() = url.startsWith("https://") && !certificateAccepted && problem == null

    val host: String
        get() = runCatching { Uri.parse(url).host }.getOrNull()?.removePrefix("www.").orEmpty().ifEmpty { url }

    val displayTitle: String
        get() = when {
            isNewTab -> "Nouvel onglet"
            problem != null -> host
            title.isNotBlank() -> title
            else -> host
        }

    /** Adresse affichée dans la barre (vide pour la page Nouvel onglet). */
    val displayUrl: String get() = if (isNewTab) "" else url
}

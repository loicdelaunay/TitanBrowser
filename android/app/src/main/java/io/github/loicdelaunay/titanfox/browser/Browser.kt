package io.github.loicdelaunay.titanfox.browser

import android.content.Context
import android.content.MutableContextWrapper
import android.graphics.Bitmap
import android.os.Bundle
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewFeature
import io.github.loicdelaunay.titanfox.AfterClose
import io.github.loicdelaunay.titanfox.AppSettings
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import uniffi.titanfox_core_ffi.SessionGroupRecord
import uniffi.titanfox_core_ffi.SessionTabRecord

/** Profil WebView des onglets privés (cookies et stockage à part, effacés à la fin). */
internal const val INCOGNITO_PROFILE = "titanfox-private"

/** La page joue-t-elle du son (vidéo ou musique en cours, son non coupé) ? */
private const val PLAYING_JS =
    "Array.from(document.querySelectorAll('video,audio')).some(function(m){return !m.paused && !m.muted && m.volume > 0})"

/** Taille des aperçus de la grille des onglets, par rapport à la page. */
private const val THUMBNAIL_SCALE = 0.35f

/** Onglets fermés qu'on peut rouvrir. */
private const val MAX_CLOSED = 25

/**
 * Les onglets et leurs pages. Tout se fait sur le fil principal ; la base
 * locale (historique, session) est appelée par [storage] hors de ce fil.
 */
class Browser(
    private val settings: () -> AppSettings,
    private val storage: BrowserStorage,
) {
    val tabs = mutableStateListOf<Tab>()
    var activeId by mutableStateOf<Long?>(null)
        private set

    /** Groupes d'onglets ; leurs onglets se suivent dans [tabs]. */
    val groups = mutableStateListOf<TabGroup>()
    private var nextGroupId = 1L

    /** Nouvel onglet vide ouvert et affiché (l'interface y met le clavier). */
    val newTabOpened = MutableSharedFlow<Long>(extraBufferCapacity = 4)

    /** Barres masquées pendant le défilement de la page. */
    var barsHidden by mutableStateOf(false)
    /** Bord à bord : la barre d'état reste cachée en sortant d'une vidéo en plein écran. */
    var statusHidden = false

    var fullscreen by mutableStateOf(false)

    /** Économie de mémoire active : moins de pages gardées en mémoire. */
    var memorySaver by mutableStateOf(false)
        private set

    fun enableMemorySaver(active: Boolean) {
        if (active == memorySaver) return
        memorySaver = active
        if (active) sleepExtraPages()
    }
    var find by mutableStateOf<FindState?>(null)
    var linkMenu by mutableStateOf<LinkMenu?>(null)
    var permissionPrompt by mutableStateOf<PermissionPrompt?>(null)
    var loginPrompt by mutableStateOf<LoginPrompt?>(null)
        private set

    /** Une question à la fois : la précédente, sans réponse, est annulée. */
    fun askLogin(prompt: LoginPrompt?) {
        val previous = loginPrompt
        loginPrompt = prompt
        previous?.onCancel()
    }

    /** L'onglet quitte la page qui demandait : la question n'a plus d'objet. */
    private fun forgetLogin(tab: Tab) {
        if (loginPrompt?.tab == tab.id) askLogin(null)
    }

    fun answerLogin(user: String, password: String, remember: Boolean) {
        val prompt = loginPrompt ?: return
        loginPrompt = null
        prompt.onResult(user, password, remember)
    }

    /** Messages brefs (barre en bas de l'écran). */
    val messages = MutableSharedFlow<String>(extraBufferCapacity = 8)

    /** Augmente à chaque changement des onglets (session, synchronisation). */
    private val revisionFlow = MutableStateFlow(0L)
    val revision: StateFlow<Long> = revisionFlow

    var host: BrowserHost? = null

    /** Téléchargements gérés par TitanFox (sinon, le gestionnaire d'Android). */
    var downloader: Downloader? = null

    internal val askDownloads: Boolean get() = settings().downloadAsk

    /** « Toujours demander où enregistrer » : téléchargement en attente du nom et du dossier. */
    var downloadPrompt by mutableStateOf<DownloadPrompt?>(null)

    /** Tâches du navigateur sur le fil principal (autorisations mémorisées…). */
    private val scope = kotlinx.coroutines.MainScope()

    /**
     * Demande d'autorisation d'une page : décision mémorisée pour ce site et ces
     * types (« camera », « microphone », « geolocation », comme sur ordinateur),
     * sinon la question, mémorisée si l'utilisateur le veut (jamais en privé).
     */
    fun askPermission(tab: Tab, origin: String, label: String, kinds: List<String>, what: String, android: Array<String>, note: String? = null, done: (Boolean) -> Unit) {
        scope.launch {
            val known = if (tab.incognito) emptyList() else kinds.map { storage.permission(origin, it) }
            val remembered = known.takeIf { it.isNotEmpty() && it.all { decision -> decision != null } }?.all { it == true }
            when (remembered) {
                true -> host?.requestAndroidPermissions(android, done) ?: done(false)
                false -> done(false)
                null -> permissionPrompt = PermissionPrompt(label, what, android, canRemember = !tab.incognito, note = note) { allow, remember ->
                    scope.launch {
                        if (remember) kinds.forEach { storage.setPermission(origin, it, allow) }
                        done(allow)
                    }
                }
            }
        }
    }

    /** Avertissements de sécurité passés par l'utilisateur (sites en http, certificats). */
    var exceptions = SecurityExceptions()

    /** Bloqueur et script des pages (absent dans les tests). */
    var content: ContentFilter? = null

    /** Gestionnaire de mots de passe (absent dans les tests). */
    var passwords: io.github.loicdelaunay.titanfox.passwords.PasswordManager? = null

    /** Optimisation réseau (absente dans les tests). */
    var optimizer: NetworkOptimizer? = null
    internal val optimizes: Boolean get() = settings().optimize
    internal val thirdPartyCookies: Boolean get() = settings().thirdPartyCookies
    private val main = android.os.Handler(android.os.Looper.getMainLooper())
    private val closed = ArrayDeque<ClosedTab>()
    private var nextId = 1L

    val active: Tab? get() = tabs.firstOrNull { it.id == activeId }

    /** Mode livre à deux pages : l'onglet affiché à côté de l'onglet actif. */
    var splitId by mutableStateOf<Long?>(null)
        private set

    val splitTab: Tab? get() = splitId?.let { id -> tabs.firstOrNull { it.id == id && it.id != activeId } }

    /** Affiche `tab` à côté de l'onglet actif (null : plus rien à côté). */
    fun showBeside(tab: Tab?) {
        val previous = splitTab
        splitId = tab?.takeIf { it.id != activeId }?.id
        if (previous != null && previous.id != splitId) previous.webView?.onPause()
        splitTab?.let {
            it.lastActive = System.currentTimeMillis()
            it.webView?.onResume()
            if (it.crashed) reloadCrashed(it)
        }
    }

    /** Les onglets privés ont leur propre profil WebView (si la WebView du téléphone le permet). */
    val incognitoSupported: Boolean by lazy { runCatching { WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE) }.getOrDefault(false) }

    internal fun changed() {
        revisionFlow.value += 1
    }

    // --- Onglets ---------------------------------------------------------------

    fun newTab(
        url: String = NEW_TAB_URL,
        select: Boolean = true,
        incognito: Boolean = false,
        openerId: Long? = null,
        title: String = "",
    ): Tab {
        val tab = Tab(nextId++, url, title, incognito, openerId)
        insert(tab, select)
        if (select && url == NEW_TAB_URL) newTabOpened.tryEmit(tab.id)
        return tab
    }

    /** Place un onglet : juste après celui qui l'a ouvert (et ses autres enfants), comme Chrome. */
    private fun insert(tab: Tab, select: Boolean) {
        val openerId = tab.openerId
        // Ouvert depuis un onglet groupé : il rejoint le groupe, comme Chrome.
        if (settings().forTab(tab.incognito).groupNewTabs) tab.groupId = openerId?.let { id -> tabs.firstOrNull { it.id == id }?.groupId }
        val opener = openerId?.let { id -> tabs.indexOfFirst { it.id == id } } ?: -1
        val index = if (opener >= 0) {
            var i = opener + 1
            while (i < tabs.size && tabs[i].openerId == openerId) i++
            i
        } else {
            tabs.size
        }
        tabs.add(index, tab)
        if (select || activeId == null) select(tab)
        changed()
    }

    // --- Fenêtres demandées par les pages ---------------------------------------

    /** Fenêtres pas encore devenues des onglets (voir [openWindow]). */
    private val pendingWindows = mutableListOf<Tab>()

    /**
     * Fenêtre demandée par une page (`window.open`, lien `target=_blank`) :
     * sa page est créée hors des onglets le temps de connaître sa première
     * adresse. Une fenêtre publicitaire (domaine des listes, site bloqué) est
     * détruite sans jamais apparaître ; les autres deviennent un onglet, liées
     * à la page d'origine (connexions « avec Google »…).
     */
    internal fun openWindow(opener: Tab, context: Context): WebView? {
        val tab = Tab(nextId++, "", "", opener.incognito, opener.id)
        tab.windowOpener = opener.url
        pendingWindows += tab
        val view = pageFor(tab, context, blank = true) ?: run {
            pendingWindows -= tab
            return null
        }
        // Fenêtre écrite par la page elle-même (sans adresse) : montrée après un court délai.
        main.postDelayed({ revealWindow(tab) }, 1_500)
        return view
    }

    /**
     * Adresse chargée par une fenêtre ouverte par une page, jusqu'à la fin de
     * sa première page (fil réseau de la WebView) : vrai si elle est refusée.
     * Avant d'apparaître, elle est détruite ; après (redirection vers une
     * publicité), son onglet est fermé.
     */
    internal fun checkWindow(tab: Tab, url: String): Boolean {
        val opener = tab.windowOpener ?: return false
        val blocked = content?.blocksPopup(url, opener, tab.incognito) == true
        main.post {
            when {
                !blocked -> revealWindow(tab)
                tab in pendingWindows -> discardWindow(tab, url)
                tab.windowOpener != null -> {
                    tab.windowOpener = null
                    tab.openerId?.let { id -> tabs.firstOrNull { it.id == id } }?.let { onBlocked(it, url, media = false) }
                    close(tab, remember = false)
                }
            }
        }
        return blocked
    }

    private fun revealWindow(tab: Tab) {
        if (tab.windowOpener == null || !pendingWindows.remove(tab)) return
        insert(tab, select = true)
    }

    private fun discardWindow(tab: Tab, url: String?) {
        if (!pendingWindows.remove(tab)) return
        tab.windowOpener = null
        destroyPage(tab)
        // Compté au bouclier de la page d'origine.
        if (url != null) tab.openerId?.let { id -> tabs.firstOrNull { it.id == id } }?.let { onBlocked(it, url, media = false) }
    }

    /** Une fenêtre en attente s'est fermée d'elle-même (`window.close`). */
    internal fun closePendingWindow(view: WebView) {
        pendingWindows.firstOrNull { it.webView === view }?.let { discardWindow(it, null) }
    }

    /** Notifications des sites. */
    val notifications = SiteNotifications(this, storage, scope)

    /** « Capturer la page » : page entière, partie visible ou élément. */
    val capture = PageCapture(this, scope)

    // --- Mes filtres et sélecteur d'éléments ------------------------------------

    /** Ajoute une règle à « Mes filtres » (réglages). */
    var addUserFilter: ((String) -> Unit)? = null

    /** Onglet où le sélecteur d'éléments a été lancé. */
    private var picking: Long? = null

    /** Lance le sélecteur d'éléments dans la page de l'onglet. */
    fun pickElement(tab: Tab) {
        val view = tab.webView ?: return
        picking = tab.id
        view.evaluateJavascript("window.__tfPickElement && window.__tfPickElement()", null)
        messages.tryEmit("Touchez l'élément à masquer, puis « Masquer ».")
    }

    /**
     * Élément choisi : masqué sur ce site (règle `hôte##sélecteur`). Seul le
     * choix demandé est accepté, et l'hôte est celui de l'onglet.
     */
    private fun onElementPicked(tab: Tab, selector: String) {
        if (capture.onPicked(tab, selector)) return
        if (picking != tab.id) return
        picking = null
        val host = runCatching { android.net.Uri.parse(tab.url).host }.getOrNull()?.removePrefix("www.") ?: return
        val clean = selector.trim()
        if (clean.isEmpty() || clean.length > 500 || '\n' in clean) return
        addUserFilter?.invoke("$host##$clean")
        messages.tryEmit("Élément masqué sur $host. Pour l'afficher de nouveau : Réglages › Bloqueur › Mes filtres.")
    }

    // --- Groupes d'onglets -------------------------------------------------------

    fun group(id: Long?): TabGroup? = id?.let { gid -> groups.firstOrNull { it.id == gid } }

    fun tabsIn(group: TabGroup): List<Tab> = tabs.filter { it.groupId == group.id }

    /** Nouveau groupe avec cet onglet, d'une couleur pas encore prise. */
    fun newGroup(tab: Tab, title: String = ""): TabGroup {
        val used = groups.map { it.color }.toSet()
        val color = GroupColor.ORDER.firstOrNull { it !in used } ?: GroupColor.ORDER[groups.size % GroupColor.ORDER.size]
        val group = TabGroup(nextGroupId++, title, color)
        groups.add(group)
        moveIntoGroup(tab, group)
        return group
    }

    /** Met l'onglet dans le groupe, à la suite de ses onglets. */
    fun moveIntoGroup(tab: Tab, group: TabGroup) {
        val members = tabs.filter { it.groupId == group.id && it.id != tab.id }
        tab.groupId = group.id
        if (members.isNotEmpty()) {
            tabs.remove(tab)
            tabs.add(tabs.indexOf(members.last()) + 1, tab)
        }
        group.collapsed = false
        pruneGroups()
        changed()
    }

    /** Sort l'onglet de son groupe ; il se place juste après le groupe. */
    fun removeFromGroup(tab: Tab) {
        val id = tab.groupId ?: return
        tab.groupId = null
        val members = tabs.filter { it.groupId == id }
        if (members.isNotEmpty()) {
            tabs.remove(tab)
            tabs.add(tabs.indexOf(members.last()) + 1, tab)
        }
        pruneGroups()
        changed()
    }

    fun editGroup(group: TabGroup, title: String, color: GroupColor) {
        group.title = title.trim()
        group.color = color
        changed()
    }

    fun toggleCollapsed(group: TabGroup) {
        group.collapsed = !group.collapsed
        changed()
    }

    /** Dissocie le groupe : ses onglets restent ouverts. */
    fun ungroup(group: TabGroup) {
        tabs.filter { it.groupId == group.id }.forEach { it.groupId = null }
        groups.remove(group)
        changed()
    }

    /** Ferme le groupe et tous ses onglets. */
    fun closeGroup(group: TabGroup) {
        val incognito = tabs.firstOrNull { it.groupId == group.id }?.incognito == true
        tabs.filter { it.groupId == group.id }.forEach { close(it) }
        groups.remove(group)
        if (tabs.none { it.incognito == incognito }) newTab(incognito = incognito)
        changed()
    }

    /** Un groupe sans onglet disparaît. */
    private fun pruneGroups() {
        groups.removeAll { group -> tabs.none { it.groupId == group.id } }
    }

    fun select(tab: Tab) {
        if (activeId == tab.id) return
        val previous = active
        // Deux pages côte à côte : l'onglet d'à côté prend la main, l'ancien reste affiché.
        if (tab.id == splitId) splitId = previous?.id
        previous?.let {
            captureThumbnail(it)
            if (it.id != splitId) {
                it.webView?.onPause()
                scheduleSleep(it)
            }
        }
        cancelSleep(tab)
        activeId = tab.id
        tab.lastActive = System.currentTimeMillis()
        tab.shownOrder = tabs.maxOf { it.shownOrder } + 1
        tab.webView?.onResume()
        barsHidden = false
        find = null
        if (tab.crashed) reloadCrashed(tab)
        // Les pages en trop s'endorment une fois l'onglet affiché, pas pendant le changement.
        main.removeCallbacks(sleepLater)
        main.postDelayed(sleepLater, 800)
        changed()
    }

    private val sleepLater = Runnable { sleepExtraPages() }

    fun close(tab: Tab, remember: Boolean = true) {
        val index = tabs.indexOf(tab)
        if (index < 0) return
        cancelSleep(tab)
        if (remember && !tab.isNewTab && !tab.incognito) {
            closed.addLast(ClosedTab(tab.url, tab.title, index))
            while (closed.size > MAX_CLOSED) closed.removeFirst()
        }
        tabs.removeAt(index)
        destroyPage(tab)
        passwords?.onTabClosed(tab)
        capture.forget(tab)
        notifications.onTabClosed(tab)
        pruneGroups()
        if (splitId == tab.id) splitId = null
        if (activeId == tab.id) {
            activeId = null
            tabAfterClose(tab, index)?.let(::select)
        }
        if (tab.incognito && tabs.none { it.incognito }) forgetIncognito()
        changed()
    }

    /** Onglet à afficher quand `closed`, qui était à la place `index`, vient de partir. */
    private fun tabAfterClose(closed: Tab, index: Int): Tab? {
        val choice = settings().afterClose
        if (choice == AfterClose.AUTO) {
            closed.openerId?.let { id -> tabs.firstOrNull { it.id == id } }?.let { return it }
            return tabs.getOrNull(index.coerceAtMost(tabs.lastIndex))
        }
        // Rester en navigation privée, ou en dehors, tant qu'il y a des onglets.
        val same = tabs.withIndex().filter { it.value.incognito == closed.incognito }.ifEmpty { tabs.withIndex().toList() }
        val next = same.firstOrNull { it.index >= index } ?: same.lastOrNull()
        return when (choice) {
            AfterClose.LEFT -> same.lastOrNull { it.index < index } ?: next
            AfterClose.LAST_USED -> same.maxByOrNull { it.value.shownOrder }?.takeIf { it.value.shownOrder > 0 } ?: next
            else -> next
        }?.value
    }

    fun closeAll(incognito: Boolean) {
        tabs.filter { it.incognito == incognito }.forEach { close(it, remember = false) }
        if (tabs.isEmpty()) newTab()
    }

    val canUndoClose: Boolean get() = closed.isNotEmpty()

    fun undoClose() {
        val last = closed.removeLastOrNull() ?: return
        val tab = Tab(nextId++, last.url, last.title)
        tabs.add(last.index.coerceIn(0, tabs.size), tab)
        select(tab)
        changed()
    }

    fun move(from: Int, to: Int) {
        if (from !in tabs.indices || to !in tabs.indices || from == to) return
        tabs.add(to, tabs.removeAt(from))
        changed()
    }

    // --- Navigation ------------------------------------------------------------

    /** Ce qui a été tapé dans la barre d'adresse. */
    fun navigate(input: String, tab: Tab? = active) {
        val url = Address.resolve(input, settings().forTab(tab?.incognito == true).searchPrefix())
        if (offerUserScript(tab, url)) return
        if (tab == null) newTab(url) else load(tab, url)
    }

    fun load(tab: Tab, url: String) {
        // Accueil depuis une page qui a échoué : rien d'utile à retrouver derrière.
        if (url == NEW_TAB_URL && tab.problem != null) destroyPage(tab)
        forgetLogin(tab)
        tab.problem = null
        tab.pendingProblem = null
        tab.certificateAccepted = false
        // Quittée à la demande de l'utilisateur : « Retour » y revient.
        tab.history.touched = true
        tab.external = false
        tab.url = url
        tab.blocked = 0
        if (url == NEW_TAB_URL) {
            // La page reste en mémoire derrière la page Nouvel onglet : « Retour » y revient.
            tab.webView?.onPause()
            tab.title = ""
            tab.favicon = null
            tab.themeColor = null
            tab.loading = false
        } else {
            tab.webView?.loadUrl(url)
        }
        changed()
    }

    fun back(): Boolean {
        val tab = active ?: return false
        if (find != null) {
            closeFind()
            return true
        }
        if (tab.problem != null) {
            leaveProblem(tab)
            return true
        }
        val view = tab.webView
        // Page Nouvel onglet ouverte par « Accueil » : retour à la page d'avant.
        if (tab.isNewTab && view != null && !view.url.isNullOrEmpty()) {
            tab.url = view.url!!
            tab.title = view.title.orEmpty()
            tab.favicon = view.favicon
            view.onResume()
            changed()
            return true
        }
        if (view != null && stepBack(tab, view)) return true
        // Onglet ouvert par un autre (lien, fenêtre) : on y revient.
        if (tab.openerId != null && tabs.any { it.id == tab.openerId }) {
            close(tab, remember = false)
            return true
        }
        return false
    }

    private fun stepBack(tab: Tab, view: WebView): Boolean {
        val steps = tab.history.steps() ?: return false
        if (!view.canGoBackOrForward(steps)) return false
        view.goBackOrForward(steps)
        return true
    }

    /**
     * L'application passe en arrière-plan par « Retour » : l'onglet ouvert
     * par une autre application est fini, il se ferme (« Rouvrir l'onglet
     * fermé » le retrouve).
     */
    fun closeExternal() {
        val tab = active?.takeIf { it.external } ?: return
        // Une fois l'autre application affichée : rien ne bouge à l'écran.
        main.postDelayed({
            if (!tab.external || tab !in tabs) return@postDelayed
            close(tab)
            // Sans ouvrir le clavier, contrairement à [newTab].
            if (tabs.isEmpty()) insert(Tab(nextId++, NEW_TAB_URL), select = true)
        }, 600)
    }

    fun forward() {
        val tab = active ?: return
        tab.history.touched = true
        tab.webView?.takeIf { it.canGoForward() }?.goForward()
    }

    fun reload() {
        val tab = active ?: return
        when {
            tab.crashed -> reloadCrashed(tab)
            tab.problem != null -> retry(tab)
            else -> tab.webView?.reload()
        }
    }

    // --- Pages qui ne s'affichent pas -------------------------------------------

    internal fun onProblem(tab: Tab, problem: PageProblem) {
        tab.problem = problem
        tab.url = problem.url
        tab.loading = false
        tab.favicon = null
        tab.themeColor = null
        barsHidden = false
        changed()
    }

    fun retry(tab: Tab) {
        val problem = tab.problem ?: return
        load(tab, problem.url)
    }

    /** « Continuer quand même » : l'accord est gardé pour ce site, et la page demandée. */
    fun continueAnyway(tab: Tab) {
        val key = tab.problem?.exception ?: return
        exceptions.allow(key, tab.incognito)
        retry(tab)
    }

    /** Même adresse en https (un port précisé est propre au http : rien à proposer). */
    fun httpsVersion(problem: PageProblem): String? {
        val uri = android.net.Uri.parse(problem.url)
        if (problem.kind != ProblemKind.INSECURE || (uri.port != -1 && uri.port != 80)) return null
        return uri.buildUpon().scheme("https").encodedAuthority(uri.host).build().toString()
    }

    /** « Retour » depuis une page qui ne s'est pas affichée. */
    fun leaveProblem(tab: Tab) {
        val problem = tab.problem ?: return
        val view = tab.webView
        val shown = view?.url
        when {
            // La page d'avant est toujours là, sous l'avertissement.
            view != null && !shown.isNullOrEmpty() && shown != "about:blank" && shown != problem.url -> {
                tab.problem = null
                tab.pendingProblem = null
                tab.url = shown
                tab.title = view.title.orEmpty()
                tab.favicon = view.favicon
                changed()
            }
            view != null && stepBack(tab, view) -> {}
            tab.openerId != null && tabs.any { it.id == tab.openerId } -> close(tab, remember = false)
            else -> load(tab, NEW_TAB_URL)
        }
    }

    /** Retire les accords donnés pour le site affiché : l'avertissement revient. */
    fun forgetExceptions(tab: Tab) {
        exceptions.forget(android.net.Uri.parse(tab.url).host.orEmpty(), tab.incognito)
        // La WebView retient aussi les certificats acceptés.
        tab.webView?.clearSslPreferences()
        load(tab, tab.url)
    }

    fun stop() {
        active?.webView?.stopLoading()
    }

    fun toggleDesktop(tab: Tab) {
        tab.desktopMode = !tab.desktopMode
        tab.webView?.let { view ->
            Pages.applyUserAgent(view, tab.desktopMode, settings().forTab(tab.incognito))
            view.settings.loadWithOverviewMode = true
            view.reload()
        }
    }

    /** Télécharge une adresse (image du menu des liens). */
    fun download(url: String) {
        val view = active?.webView ?: return
        Pages.download(view.context, this, url, view.settings.userAgentString, null, null, referrer = active?.url)
    }

    // --- Recherche dans la page -------------------------------------------------

    fun openFind() {
        find = FindState()
    }

    fun findText(query: String) {
        find = FindState(query)
        active?.webView?.findAllAsync(query)
    }

    fun findNext(forward: Boolean) {
        active?.webView?.findNext(forward)
    }

    fun closeFind() {
        find = null
        active?.webView?.clearMatches()
    }

    internal fun onFindResult(current: Int, total: Int) {
        find = find?.copy(current = current, total = total)
    }

    // --- Pages (WebView) ---------------------------------------------------------

    /** Met la page de l'onglet dans `frame` (la crée ou la réveille au besoin). */
    fun attach(frame: FrameLayout, tab: Tab) {
        // Lu ici : une activité qui revient au premier plan reprend ses pages.
        hostChanges
        // Deux activités peuvent exister (TitanFox ouvert aussi dans la tâche d'une autre
        // application) : celle qui n'est plus devant ne doit pas reprendre la page à l'autre.
        val shown = host?.context
        if (shown != null && !isInside(frame.context, shown)) return
        val view = pageFor(tab, frame.context) ?: return
        if (view.parent === frame) return
        (view.parent as? ViewGroup)?.removeView(view)
        frame.removeAllViews()
        frame.addView(view, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
    }

    private fun isInside(context: Context, activity: Context): Boolean {
        var current: Context? = context
        while (current != null) {
            if (current === activity) return true
            current = (current as? android.content.ContextWrapper)?.baseContext
        }
        return false
    }

    /** WebView de l'onglet, créée au besoin ; `blank` : sans rien charger (fenêtre surgissante). */
    internal fun pageFor(tab: Tab, context: Context?, blank: Boolean = false): WebView? {
        tab.webView?.let { return it }
        val base = context ?: host?.context ?: return null
        val view = Pages.create(MutableContextWrapper(base), tab, this, settings())
        tab.webView = view
        val state = tab.savedState
        tab.savedState = null
        when {
            blank -> {}
            state != null && view.restoreState(state) != null -> {}
            // Page neuve : son historique repart de rien.
            !tab.isNewTab && tab.url.isNotEmpty() -> {
                tab.history = BackHistory()
                view.loadUrl(tab.url)
            }
        }
        return view
    }

    /** Change avec l'activité qui montre les pages (TitanFox peut être ouvert dans la tâche d'une autre application). */
    private var hostChanges by mutableIntStateOf(0)

    /** Nouvelle activité (pliage, retour) : les pages gardées en mémoire la suivent. */
    fun rebind(context: Context) {
        hostChanges++
        tabs.forEach { tab -> (tab.webView?.context as? MutableContextWrapper)?.baseContext = context }
    }

    private fun destroyPage(tab: Tab) {
        val view = tab.webView ?: return
        forgetLogin(tab)
        tab.images.closeAll()
        tab.webView = null
        tab.scriptHandler = null
        tab.addonHandlers = emptyList()
        tab.passwordHandler = null
        tab.notificationHandler = null
        tab.autoplayHandler = null
        (view.parent as? ViewGroup)?.removeView(view)
        view.stopLoading()
        view.destroy()
    }

    /** Endort une page : son historique est gardé, la WebView libérée. */
    private fun sleep(tab: Tab) {
        val view = tab.webView ?: return
        // Pas d'aperçu ici : la page est cachée ; celui pris en la quittant reste.
        tab.savedState = Bundle().also { view.saveState(it) }
        destroyPage(tab)
    }

    /**
     * Pages en arrière-plan au-delà du nombre réglé : endormies, les plus
     * anciennes d'abord. Toutes les pages d'Android partagent un même fil de
     * rendu : une page lourde gardée active ralentit celle qui est affichée.
     */
    private fun sleepExtraPages() {
        val keep = if (memorySaver) minOf(1, settings().backgroundLivePages) else settings().backgroundLivePages
        val live = tabs.filter { it.webView != null && it.id != activeId && it.id != splitId && !hasOpenWindow(it) && (memorySaver || !notifications.keepsAwake(it)) }
            .sortedByDescending { it.lastActive }
        live.drop(keep.coerceAtLeast(0)).forEach(::sleep)
    }

    /** Une fenêtre ouverte par cet onglet est encore là (connexion « avec Google »…) : il reste éveillé. */
    private fun hasOpenWindow(tab: Tab): Boolean =
        tabs.any { it.openerId == tab.id && it.webView != null } || pendingWindows.any { it.openerId == tab.id }

    /** Minuteries de mise en veille des onglets passés en arrière-plan. */
    private val sleepTimers = mutableMapOf<Long, Runnable>()

    /** Onglet passé en arrière-plan : endormi après le délai réglé. */
    private fun scheduleSleep(tab: Tab) {
        cancelSleep(tab)
        val seconds = settings().sleepBackgroundAfter
        if (seconds <= 0 || tab.webView == null) return
        // Économie d'énergie : pas plus de 30 secondes.
        val delay = if (memorySaver) minOf(seconds, 30) else seconds
        val timer = Runnable { sleepIfIdle(tab) }
        sleepTimers[tab.id] = timer
        main.postDelayed(timer, delay * 1_000L)
    }

    private fun cancelSleep(tab: Tab) {
        sleepTimers.remove(tab.id)?.let(main::removeCallbacks)
    }

    /** Endort l'onglet s'il est toujours en arrière-plan, sauf s'il joue du son (réglable). */
    private fun sleepIfIdle(tab: Tab) {
        sleepTimers.remove(tab.id)
        if (tab.id == activeId || tab.id == splitId || tab !in tabs) return
        val view = tab.webView ?: return
        if (hasOpenWindow(tab)) {
            scheduleSleep(tab)
            return
        }
        // Site autorisé à prévenir : endormi, il se tairait. Pas en économie d'énergie.
        if (!memorySaver && notifications.keepsAwake(tab)) {
            scheduleSleep(tab)
            return
        }
        // Site qu'un addon veut toujours éveillé (musique).
        if (runCatching { content?.addons?.keepsAwake(tab.url, tab.incognito) }.getOrNull() == true) {
            scheduleSleep(tab)
            return
        }
        if (!settings().keepPlayingTabsAwake) {
            sleep(tab)
            return
        }
        view.evaluateJavascript(PLAYING_JS) { playing ->
            if (tab.id == activeId || tab.id == splitId || tab.webView !== view) return@evaluateJavascript
            // Musique ou vidéo en cours : l'onglet reste éveillé, revu au prochain délai.
            if (playing == "true") scheduleSleep(tab) else sleep(tab)
        }
    }

    /** Mémoire basse : seules la page affichée et les fenêtres ouvertes par d'autres restent. */
    fun trimMemory() {
        tabs.filter { it.id != activeId && it.id != splitId && it.webView != null && tabs.none { other -> other.openerId == it.id } }.forEach(::sleep)
    }

    private fun reloadCrashed(tab: Tab) {
        tab.crashed = false
        destroyPage(tab)
        tab.savedState = null
        changed()
    }

    internal fun onCrashed(view: WebView) {
        val tab = tabs.firstOrNull { it.webView === view } ?: return
        tab.images.closeAll()
        tab.webView = null
        (view.parent as? ViewGroup)?.removeView(view)
        view.destroy()
        tab.crashed = true
        tab.loading = false
        messages.tryEmit("La page « ${tab.displayTitle} » s'est arrêtée. Rechargez-la.")
    }

    internal fun tabOf(view: WebView): Tab? = tabs.firstOrNull { it.webView === view }

    // --- Bloqueur et script des pages ----------------------------------------------

    /** Requête bloquée (depuis un fil réseau de la WebView). */
    internal fun onBlocked(tab: Tab, url: String, media: Boolean) {
        if (media) tab.blockedMedia.add(url)
        main.post {
            tab.blocked += 1
            if (media) hideBlockedMedia(tab)
        }
    }

    /** Masque les images et cadres bloqués (sinon des cases vides restent). */
    private fun hideBlockedMedia(tab: Tab) {
        main.removeCallbacksAndMessages(tab)
        main.postAtTime({
            val urls = generateSequence { tab.blockedMedia.poll() }.take(200).toList()
            if (urls.isEmpty()) return@postAtTime
            val list = kotlinx.serialization.json.JsonArray(urls.map { kotlinx.serialization.json.JsonPrimitive(it) })
            tab.webView?.evaluateJavascript(
                "(u=>{const s=new Set(u);document.querySelectorAll('img[src],iframe[src]').forEach(e=>{if(s.has(e.src))e.style.setProperty('display','none','important')})})($list)",
                null,
            )
        }, tab, android.os.SystemClock.uptimeMillis() + 300)
    }

    /**
     * Image optimisée que la page n'a pas pu afficher (SVG sous un autre type,
     * réponse refusée) : la page la redemande, et la WebView la charge seule.
     */
    internal fun retryImage(tab: Tab, url: String) {
        tab.imageRetries.add(url)
        main.removeCallbacksAndMessages(tab.imageRetries)
        main.postAtTime({
            val urls = generateSequence { tab.imageRetries.poll() }.toList()
            if (urls.isEmpty()) return@postAtTime
            val list = kotlinx.serialization.json.JsonArray(urls.map { kotlinx.serialization.json.JsonPrimitive(it) })
            tab.webView?.evaluateJavascript(
                "(u=>{const s=new Set(u);document.querySelectorAll('img').forEach(e=>{" +
                    "if(s.has((e.currentSrc||e.src).split('#')[0])){if(e.srcset)e.srcset=e.srcset;else e.src=e.src}})})($list)",
                null,
            )
        }, tab.imageRetries, android.os.SystemClock.uptimeMillis() + 200)
    }

    /**
     * Message du script de la page (`window.ipc.postMessage`) ; `origin` : origine
     * de la page qui l'envoie, donnée par la WebView et non par la page.
     */
    internal fun onPageMessage(tab: Tab, message: String, origin: String) {
        when {
            message.startsWith("__tf_notify:") -> notifications.onMessage(tab, origin, message)
            message.startsWith("__tf_pw:") -> passwords?.onMessage(tab, origin, message)
            message.startsWith("__tf_theme_color:") -> {
                val hex = message.removePrefix("__tf_theme_color:").removePrefix("#")
                hex.toLongOrNull(16)?.takeIf { hex.length == 6 }?.let { tab.themeColor = (0xFF000000 or it).toInt() }
            }
            message.startsWith("__tf_addon:") -> onAddonMessage(tab, message)
            message.startsWith("__tf_pick:") -> onElementPicked(tab, message.removePrefix("__tf_pick:"))
            message.startsWith("__tf_dark_report:") -> {
                val parts = message.removePrefix("__tf_dark_report:").split('|')
                if (parts.size >= 3) {
                    tab.pageIsDark = parts[1] == "1"
                    tab.darkApplied = parts[2] == "1"
                }
            }
        }
    }

    /** Réglages du mode sombre ou de la confidentialité changés : toutes les pages suivent. */
    fun updatePageScripts() {
        val content = content ?: return
        tabs.forEach { tab ->
            val view = tab.webView ?: return@forEach
            Pages.installScript(view, tab, content, this)
            val live = content.liveScript(tab.incognito)
            if (live.isNotEmpty()) view.evaluateJavascript(live, null)
            val addons = runCatching { content.addons?.liveScript(tab.incognito) }.getOrNull().orEmpty()
            if (addons.isNotEmpty()) view.evaluateJavascript(addons, null)
            passwords?.let {
                it.applyTo(view)
                view.evaluateJavascript(it.liveScript(tab), null)
            }
        }
    }

    /** Une décision sur les notifications a changé : les prochains documents la connaîtront dès leur début. */
    internal fun updateNotificationScripts() = tabs.forEach { tab -> tab.webView?.let { Pages.installNotifications(it, tab, this) } }

    private var passwordRole: io.github.loicdelaunay.titanfox.passwords.PasswordRole? = null

    /** Retour à TitanFox : le gestionnaire choisi dans Android a pu changer entre-temps. */
    fun refreshPasswordRole() {
        val role = passwords?.role() ?: return
        if (role == passwordRole) return
        passwordRole = role
        updatePageScripts()
    }

    // --- Addons -----------------------------------------------------------------------

    /** Réglage d'un addon changé depuis la page (addon, clé, valeur en JSON). */
    var saveAddonSetting: (String, String, String) -> Unit = { _, _, _ -> }

    /** Script utilisateur (`.user.js`) à montrer avant de l'installer. */
    var userScript by mutableStateOf<uniffi.titanfox_core_ffi.UserScriptDraft?>(null)

    /** Augmente à chaque script installé : la liste des addons se relit. */
    var addonsInstalled by mutableIntStateOf(0)

    /**
     * Adresse en `.user.js` : le script est proposé à l'installation au lieu
     * d'être affiché ; vrai si TitanFox s'en occupe. Une page web qui finit
     * pareil (GitHub) s'ouvre normalement.
     */
    internal fun offerUserScript(tab: Tab?, url: String): Boolean {
        val addons = content?.addons ?: return false
        if (tab?.scriptBypass == url || runCatching { uniffi.titanfox_core_ffi.isUserScriptUrl(url) }.getOrNull() != true) return false
        addonWorkers.execute {
            val result = runCatching { addons.downloadScript(url) }
            main.post {
                val draft = result.getOrNull()
                when {
                    draft != null -> userScript = draft
                    result.isSuccess -> {
                        val target = tab?.takeIf { it in tabs } ?: newTab()
                        target.scriptBypass = url
                        load(target, url)
                    }
                    else -> messages.tryEmit("Script refusé : ${(result.exceptionOrNull() as? uniffi.titanfox_core_ffi.CoreException.Failed)?.detail ?: "erreur inconnue."}")
                }
            }
        }
        return true
    }

    /** Les demandes des addons peuvent attendre le réseau : hors du fil de l'interface. */
    private val addonWorkers by lazy { java.util.concurrent.Executors.newFixedThreadPool(3) }

    private fun onAddonMessage(tab: Tab, message: String) {
        val addons = content?.addons ?: return
        val view = tab.webView ?: return
        val url = view.url ?: return
        addonWorkers.execute {
            val action = runCatching { addons.handle(url, message, tab.incognito) }.getOrNull() ?: return@execute
            main.post {
                when (action) {
                    is uniffi.titanfox_core_ffi.AddonAction.Run -> if (tab.webView === view) view.evaluateJavascript(action.script, null)
                    is uniffi.titanfox_core_ffi.AddonAction.SaveSetting -> saveAddonSetting(action.addon, action.key, action.value)
                    is uniffi.titanfox_core_ffi.AddonAction.OpenTab -> openUrl(action.url)
                    is uniffi.titanfox_core_ffi.AddonAction.Toast -> messages.tryEmit(action.text)
                    is uniffi.titanfox_core_ffi.AddonAction.Nothing -> {}
                }
            }
        }
    }

    /** Commandes des addons actifs sur la page de l'onglet. */
    fun addonCommands(tab: Tab): List<uniffi.titanfox_core_ffi.AddonCommand> =
        runCatching { content?.addons?.commands(tab.url, tab.incognito) }.getOrNull().orEmpty()

    fun runAddonCommand(tab: Tab, command: uniffi.titanfox_core_ffi.AddonCommand) {
        tab.history.touched = true
        val script = runCatching { content?.addons?.commandScript(command.addon, command.command, tab.incognito) }.getOrNull() ?: return
        tab.webView?.evaluateJavascript(script, null)
    }

    /** Lecture automatique ou cookies tiers changés : les pages ouvertes suivent. */
    fun applyTabSettings() {
        val s = settings()
        tabs.forEach { tab -> tab.webView?.let { Pages.applyTabSettings(it, tab, s) } }
        // Nombre d'onglets actifs en arrière-plan peut-être réduit : appliqué tout de suite.
        main.removeCallbacks(sleepLater)
        main.post(sleepLater)
    }

    /** L'interface couvre la page (grille des onglets, réglages…) : rien à capturer. */
    var pageCovered: () -> Boolean = { false }

    /** Fil des aperçus : réduction et conversion hors du fil de l'interface. */
    private val thumbnails by lazy {
        android.os.HandlerThread("titanfox-apercus").apply { start() }.let { android.os.Handler(it.looper) }
    }

    /**
     * Aperçu de la page pour la grille des onglets : copie de ce qui est à
     * l'écran par le processeur graphique (PixelCopy), sans bloquer
     * l'interface (l'ancien dessin de la page en logiciel figeait chaque
     * changement d'onglet). Une page cachée garde son dernier aperçu.
     */
    fun captureThumbnail(tab: Tab) {
        val view = tab.webView ?: return
        if (!view.isAttachedToWindow || !view.isShown || view.width <= 0 || view.height <= 0 || pageCovered()) return
        val window = activityOf(view.context)?.window ?: return
        val decor = window.decorView
        val origin = IntArray(2).also(view::getLocationInWindow)
        val rect = android.graphics.Rect(origin[0], origin[1], origin[0] + view.width, origin[1] + view.height)
        if (!rect.intersect(0, 0, decor.width, decor.height) || rect.isEmpty) return
        val width = (rect.width() * THUMBNAIL_SCALE).toInt().coerceAtLeast(1)
        val height = (rect.height() * THUMBNAIL_SCALE).toInt().coerceAtLeast(1)
        val bitmap = try {
            Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
        } catch (_: OutOfMemoryError) {
            return
        }
        val url = tab.url
        try {
            android.view.PixelCopy.request(window, rect, bitmap, { result ->
                // Moitié moins de mémoire par aperçu (les pages n'ont pas de transparence).
                val small = if (result == android.view.PixelCopy.SUCCESS) bitmap.copy(Bitmap.Config.RGB_565, false) else null
                bitmap.recycle()
                if (small != null) main.post { if (tab.url == url && tab in tabs) tab.thumbnail = small }
            }, thumbnails)
        } catch (_: IllegalArgumentException) {
            // Fenêtre sans surface (en train de se fermer) : l'ancien aperçu reste.
            bitmap.recycle()
        }
    }

    private fun activityOf(context: Context): android.app.Activity? {
        var current: Context? = context
        while (current is android.content.ContextWrapper) {
            if (current is android.app.Activity) return current
            current = current.baseContext
        }
        return null
    }

    private fun forgetIncognito() {
        exceptions.forgetPrivate()
        if (!incognitoSupported) return
        try {
            ProfileStore.getInstance().deleteProfile(INCOGNITO_PROFILE)
        } catch (_: Exception) {
            // Encore utilisé (page pas encore libérée) : effacé à la prochaine fermeture.
        }
    }

    // --- Défilement : barres masquées comme dans Chrome --------------------------

    internal fun onScroll(view: WebView, dy: Int, y: Int) {
        // Une capture fait défiler la page : la place de la page ne doit pas changer.
        if (capture.running || view !== active?.webView || !settings().forTab(active?.incognito == true).hideBarsOnScroll) return
        when {
            y < 24 || dy < -18 -> barsHidden = false
            dy > 18 -> barsHidden = true
        }
    }

    // --- Session ----------------------------------------------------------------

    /** Onglets à garder (les onglets privés ne le sont jamais). */
    /** Onglets gardés pour la prochaine fois (pas les fichiers ouverts depuis une autre application). */
    fun sessionTabs(): List<SessionTabRecord> = tabs.filter { !it.incognito && !it.url.startsWith("content:") }.map {
        SessionTabRecord(url = it.url, title = it.title, active = it.id == activeId, groupId = it.groupId?.toULong())
    }

    /** Groupes des onglets enregistrés dans la session (hors navigation privée). */
    fun sessionGroups(): List<SessionGroupRecord> = groups
        .filter { group -> tabs.any { it.groupId == group.id && !it.incognito } }
        .map { SessionGroupRecord(id = it.id.toULong(), title = it.title, color = it.color.key, collapsed = it.collapsed) }

    private var restored = false

    /** Rouvre les onglets de la dernière fois (avant ceux déjà ouverts par un lien reçu). */
    fun restore(saved: List<SessionTabRecord>, savedGroups: List<SessionGroupRecord> = emptyList()) {
        if (restored) return
        restored = true
        savedGroups.forEach { g ->
            groups.add(TabGroup(g.id.toLong(), g.title, GroupColor.parse(g.color), g.collapsed))
            nextGroupId = maxOf(nextGroupId, g.id.toLong() + 1)
        }
        val previous = saved.map { record ->
            Tab(nextId++, record.url, record.title).also { tab -> tab.groupId = record.groupId?.toLong()?.takeIf { id -> groups.any { it.id == id } } }
        }
        tabs.addAll(0, previous)
        pruneGroups()
        if (activeId == null) activeId = previous.getOrNull(saved.indexOfFirst { it.active })?.id
        if (tabs.isEmpty()) newTab()
        if (activeId == null) activeId = tabs.last().id
        changed()
    }

    /** Ouvre une adresse reçue (autre appareil, autre application). */
    /** Adresse ouverte par une autre application. */
    fun openFromApp(url: String) {
        if (offerUserScript(null, url)) return
        openUrl(url).external = true
    }

    fun openUrl(url: String, select: Boolean = true): Tab {
        val current = active
        if (select && current != null && current.isNewTab && !current.incognito) {
            load(current, url)
            return current
        }
        return newTab(url, select = select)
    }

    // --- Historique et favoris (fil principal → base) -----------------------------

    internal fun onVisited(tab: Tab) {
        if (tab.incognito || tab.isNewTab || !tab.url.startsWith("http")) return
        storage.recordVisit(tab.url, tab.title)
    }

    // --- Mode lecture ----------------------------------------------------------

    /** Page chargée : article ? Ouvert directement en lecture si le site est mémorisé. */
    internal fun onPageReady(tab: Tab, view: android.webkit.WebView) {
        if (!tab.url.startsWith("http")) return
        // Aperçu à jour pour la grille des onglets, une fois la page dessinée.
        main.postDelayed({ if (tab.id == activeId || tab.id == splitId) captureThumbnail(tab) }, 1_200)
        runCatching {
            Reader.check(view) { readerable ->
                tab.readerable = readerable
                val host = runCatching { android.net.Uri.parse(tab.url).host }.getOrNull()
                if (readerable && host != null && host in settings().readerSites) Reader.enter(view, settings()) { tab.readerMode = it }
            }
        }
    }

    /** Entre en mode lecture, ou en sort (la page d'origine est rechargée). */
    fun toggleReader(tab: Tab) {
        val view = tab.webView ?: return
        if (tab.readerMode) {
            tab.readerMode = false
            view.reload()
            return
        }
        Reader.enter(view, settings()) { ok ->
            tab.readerMode = ok
            if (!ok) messages.tryEmit("Aucun article à afficher en mode lecture.")
        }
    }

    /** Thème, taille ou police du mode lecture changés : appliqués aux articles ouverts. */
    fun applyReaderStyle() {
        tabs.filter { it.readerMode }.forEach { tab -> tab.webView?.let { Reader.style(it, settings()) } }
    }

    /** Hôtes dont l'icône a déjà été enregistrée depuis le lancement. */
    private val savedIcons = mutableSetOf<String>()

    /** Icône reçue d'une page : gardée pour la page d'accueil et l'historique (hors navigation privée). */
    internal fun onFavicon(tab: Tab, icon: android.graphics.Bitmap) {
        if (tab.incognito || tab.url.lowercase().substringBefore('?').endsWith(".pdf")) return
        val host = runCatching { android.net.Uri.parse(tab.url).host }.getOrNull() ?: return
        if (!savedIcons.add(host)) return
        val png = java.io.ByteArrayOutputStream().also { icon.compress(android.graphics.Bitmap.CompressFormat.PNG, 100, it) }.toByteArray()
        storage.saveFavicon(host, png)
    }

    internal fun onTitle(tab: Tab) {
        if (tab.incognito || tab.problem != null || !tab.url.startsWith("http")) return
        storage.setTitle(tab.url, tab.title)
        changed()
    }

    private data class ClosedTab(val url: String, val title: String, val index: Int)
}

/** Accès à la base locale (historique) hors du fil principal. */
/** Gestionnaire de téléchargements (multi-segments, torrents). */
interface Downloader {
    /** `dir` : dossier choisi pour ce fichier (sinon le dossier des réglages). */
    fun http(url: String, referrer: String?, cookies: String?, userAgent: String?, filename: String?, dir: String? = null)
    /** Lien magnet, adresse d'un .torrent ou chemin local. */
    fun torrent(source: String)
}

interface BrowserStorage {
    fun recordVisit(url: String, title: String)
    fun setTitle(url: String, title: String)
    /** Icône d'un site, gardée pour la page d'accueil et l'historique. */
    fun saveFavicon(host: String, png: ByteArray) {}

    /** Décision mémorisée (origine « https://exemple.fr », type « camera »…), null : demander. */
    suspend fun permission(origin: String, kind: String): Boolean? = null
    suspend fun setPermission(origin: String, kind: String, allow: Boolean) {}
    /** Toutes les décisions mémorisées. */
    suspend fun permissions(): List<uniffi.titanfox_core_ffi.SitePermissionRecord> = emptyList()
}

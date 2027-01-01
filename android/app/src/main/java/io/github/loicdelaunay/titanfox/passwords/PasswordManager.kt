package io.github.loicdelaunay.titanfox.passwords

import android.content.Context
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.View
import android.view.autofill.AutofillManager
import android.webkit.WebView
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.PasswordPrefs
import io.github.loicdelaunay.titanfox.browser.Tab
import java.util.concurrent.Executor
import java.util.concurrent.Executors
import uniffi.titanfox_core_ffi.HttpLoginSecret
import uniffi.titanfox_core_ffi.CoreException
import uniffi.titanfox_core_ffi.PasswordEvent
import uniffi.titanfox_core_ffi.PasswordOffer
import uniffi.titanfox_core_ffi.PasswordPopup
import uniffi.titanfox_core_ffi.Passwords
import uniffi.titanfox_core_ffi.passwordPageScript
import uniffi.titanfox_core_ffi.passwordStopScript

/** Rôle du gestionnaire de TitanFox dans les pages. */
enum class PasswordRole {
    /** Désactivé, ou en retrait devant celui qui est choisi dans Android. */
    OFF,

    /** Android a déjà un gestionnaire : l'utilisateur doit choisir. */
    ASK,
    ACTIVE,
}

/**
 * Une seule proposition par champ, comme sur ordinateur face à une extension :
 * si Android remplit déjà les mots de passe (`other`), TitanFox ne s'en mêle
 * qu'avec l'accord de l'utilisateur (`beside`, null : pas encore demandé).
 */
fun passwordRole(prefs: PasswordPrefs, other: Boolean): PasswordRole = when {
    !prefs.enabled -> PasswordRole.OFF
    !other || prefs.beside == true -> PasswordRole.ACTIVE
    prefs.beside == null -> PasswordRole.ASK
    else -> PasswordRole.OFF
}

/**
 * Mots de passe dans les pages : liste des identifiants quand un champ de
 * connexion a le focus, proposition d'enregistrer ce qui a été envoyé. Les
 * règles et le coffre sont ceux de l'ordinateur (cœur Rust) ; ici, l'état que
 * l'interface dessine.
 *
 * L'origine d'un message vient de la WebView. Rien ne part vers la page sans un
 * geste dans la liste de TitanFox, dessinée hors de la page ; un geste dans la
 * demi-seconde qui suit son apparition ne compte pas (la page choisit quand
 * elle apparaît, elle pourrait viser un toucher en cours).
 */
class PasswordManager(
    /** Activité affichée ; null : aucune (Android ne répond qu'à une activité sur le remplissage). */
    private val activity: () -> Context?,
    val core: Passwords,
    private val settings: () -> AppSettings,
    /** Le coffre a changé ici (synchronisation). */
    private val onChanged: () -> Unit,
    private val message: (String) -> Unit,
    /** Le coffre attend le disque et le Keystore : hors du fil de l'interface, un message à la fois. */
    private val worker: Executor = Executors.newSingleThreadExecutor(),
    private val now: () -> Long = SystemClock::elapsedRealtime,
) {
    class ShownPopup(val tab: Tab, val content: PasswordPopup, val since: Long, internal val serial: Int)

    private val main = Handler(Looper.getMainLooper())
    private var serial = 0

    var popup by mutableStateOf<ShownPopup?>(null)
        private set

    /** Propositions d'enregistrer, par onglet. */
    val offers = mutableStateMapOf<Long, PasswordOffer>()

    /** Augmente à chaque changement du coffre : la page de gestion se relit. */
    var revision by mutableStateOf(0)
        private set

    /** Onglet où un formulaire attend de savoir qui retient les mots de passe. */
    var askChoice by mutableStateOf<Long?>(null)
        private set

    // --- Qui remplit les mots de passe ? ---------------------------------------

    /** Dernière réponse d'Android. */
    private var other: String? = null

    /** Gestionnaire choisi dans Android (Google, Bitwarden…) ; son nom, vide si Android ne le dit pas. */
    fun otherManager(): String? {
        activity()?.let { other = askAndroid(it) }
        return other
    }

    private fun askAndroid(context: Context): String? = runCatching {
        val manager = context.getSystemService(AutofillManager::class.java)?.takeIf { it.isEnabled } ?: return null
        val name = manager.autofillServiceComponentName ?: return ""
        val packages = context.packageManager
        // Android peut cacher cette application à TitanFox.
        runCatching { packages.getApplicationLabel(packages.getApplicationInfo(name.packageName, 0)).toString() }
            .getOrDefault(if (name.packageName == "com.google.android.gms") "Google" else "")
    }.getOrNull()

    fun role(): PasswordRole = passwordRole(settings().passwords, otherManager() != null)

    /** Enregistrer : jamais en navigation privée. */
    private fun canSave(tab: Tab) = !tab.incognito && settings().passwords.offerSave

    /** Script de document, null si le gestionnaire n'agit pas dans les pages. */
    fun script(tab: Tab): String? = if (role() == PasswordRole.ACTIVE) passwordPageScript(canSave(tab)) else null

    /** Le même pour une page déjà ouverte (réglage changé). */
    fun liveScript(tab: Tab): String = script(tab) ?: passwordStopScript()

    /** Le gestionnaire d'Android se tait dans les pages dont TitanFox s'occupe. */
    fun applyTo(view: WebView) {
        view.importantForAutofill =
            if (role() == PasswordRole.ACTIVE) View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS else View.IMPORTANT_FOR_AUTOFILL_AUTO
    }

    fun choiceMade() {
        askChoice = null
    }

    // --- Messages des pages --------------------------------------------------------

    /** Message du script d'une page ; `source` : son origine, donnée par la WebView. */
    fun onMessage(tab: Tab, source: String, text: String) {
        if (role() != PasswordRole.ACTIVE) return
        val url = tab.webView?.url ?: return
        val save = canSave(tab)
        val suggest = settings().passwords.suggest
        background({ core.onMessage(tab.id.toULong(), source, url, text, save, suggest) }) { event ->
            when (event) {
                is PasswordEvent.Popup -> show(tab, event.popup)
                is PasswordEvent.Hide -> hideSoon(tab)
                is PasswordEvent.Offer -> propose(tab, event.offer)
                // Sans suite, ces identifiants sont oubliés.
                is PasswordEvent.Sent -> main.postDelayed({ background({ core.forgetOld(tab.id.toULong()) }) {} }, SENT_LIFE)
                else -> {}
            }
        }
    }

    private fun propose(tab: Tab, offer: PasswordOffer) {
        offers[tab.id] = offer
        // Laissée sans réponse : le mot de passe n'attend pas en mémoire.
        main.postDelayed({ if (offers[tab.id] === offer) refuse(tab, never = false) }, OFFER_LIFE)
    }

    private fun show(tab: Tab, content: PasswordPopup?) {
        if (content == null) {
            if (popup?.tab === tab) popup = null
            return
        }
        val previous = popup?.takeIf { it.tab === tab && it.content.origin == content.origin && it.content.entries == content.entries && it.content.suggestion == content.suggestion }
        // Même liste : le délai avant de pouvoir la toucher court toujours.
        popup = ShownPopup(tab, content, previous?.since ?: now(), ++serial)
    }

    /** Toucher la liste ôte parfois le focus à la page, qui l'annonce : la liste attend un peu. */
    private fun hideSoon(tab: Tab) {
        val shown = popup?.takeIf { it.tab === tab } ?: return
        main.postDelayed({ if (popup?.serial == shown.serial) popup = null }, BLUR_DELAY)
    }

    fun closePopup() {
        popup = null
    }

    /** L'onglet change de page : la suivante dira si la connexion a réussi. */
    fun onPageStarted(tab: Tab) {
        if (popup?.tab === tab) popup = null
        if (askChoice == tab.id) askChoice = null
        background({ core.onLeaving(tab.id.toULong()) }) {}
    }

    /** Page affichée (`complete` : entièrement chargée) : a-t-elle redemandé le mot de passe ? */
    fun onPageShown(tab: Tab, complete: Boolean) {
        main.postDelayed({
            background({ if (core.awaitsPage(tab.id.toULong())) core.onSuccess(tab.id.toULong(), canSave(tab)) else null }) { offer ->
                if (offer != null) propose(tab, offer)
            }
        }, if (complete) AFTER_LOAD else AFTER_LOAD * 4)
        if (complete) lookForLogin(tab)
    }

    /** Première page de connexion alors qu'Android a déjà un gestionnaire : la question est posée une fois. */
    private fun lookForLogin(tab: Tab) {
        if (tab.incognito || role() != PasswordRole.ASK) return
        tab.webView?.evaluateJavascript("!!document.querySelector('input[type=password]')") { found ->
            if (found == "true" && role() == PasswordRole.ASK) askChoice = tab.id
        }
    }

    fun onTabClosed(tab: Tab) {
        offers.remove(tab.id)
        if (popup?.tab === tab) popup = null
        if (askChoice == tab.id) askChoice = null
        background({ core.forgetTab(tab.id.toULong()) }) {}
    }

    // --- Gestes dans les panneaux de TitanFox ------------------------------------------

    /** La liste, si elle est affichée depuis assez longtemps pour que le geste la vise. */
    private fun takePopup(): ShownPopup? {
        val shown = popup ?: return null
        if (now() - shown.since < TOUCH_GUARD) return null
        popup = null
        return shown
    }

    /** Identifiant choisi : envoyé au formulaire. L'origine est revérifiée par le cœur, puis par la page. */
    fun fill(id: String) {
        val shown = takePopup() ?: return
        val view = shown.tab.webView ?: return
        val url = view.url ?: return
        background({ core.fillScript(shown.content, id, url, shown.tab.incognito) }) { script -> run(shown.tab, view, script) }
    }

    /** Mot de passe fort choisi : écrit, et proposé tout de suite à l'enregistrement (il serait perdu sinon). */
    fun useSuggestion() {
        val shown = takePopup() ?: return
        val view = shown.tab.webView ?: return
        val url = view.url ?: return
        background({
            core.suggestionScript(shown.content, url)?.let { it to core.offerSuggestion(shown.tab.id.toULong(), shown.content) }
        }) { result ->
            run(shown.tab, view, result?.first)
            result?.second?.let { propose(shown.tab, it) }
        }
    }

    private fun run(tab: Tab, view: WebView, script: String?) {
        if (script != null && tab.webView === view) view.evaluateJavascript(script, null)
    }

    fun accept(tab: Tab, username: String) = background({ core.acceptOffer(tab.id.toULong(), username.trim()) }) {
        offers.remove(tab.id)
        changed()
        message("Mot de passe enregistré.")
    }

    fun refuse(tab: Tab, never: Boolean) {
        offers.remove(tab.id)
        background({ core.refuseOffer(tab.id.toULong(), never) }) { if (never) changed() }
    }

    // --- Serveurs protégés (« htaccess ») ----------------------------------------

    /** Identifiants gardés pour le serveur de `url` ; `then` est toujours appelé, sur le fil de l'interface. */
    fun serverLogin(url: String, realm: String, then: (HttpLoginSecret?) -> Unit) = worker.execute {
        val saved = runCatching { core.httpLogin(url, realm) }.getOrNull()
        main.post { then(saved) }
    }

    /** Garde ces identifiants, ou oublie ceux qui étaient connus. */
    fun rememberServer(url: String, realm: String, user: String, password: String, remember: Boolean, known: Boolean) {
        if (remember || known) background({ core.rememberHttpLogin(url, realm, user, password, remember) }) { changed() }
    }

    fun changed() {
        revision++
        onChanged()
    }

    /** Le coffre a changé par la synchronisation. */
    fun onSynced() {
        revision++
    }

    /** Fait `work` hors du fil de l'interface ; une erreur s'affiche, sans rien dire de son contenu. */
    private fun <T> background(work: () -> T, then: (T) -> Unit) {
        worker.execute {
            val result = runCatching(work)
            main.post {
                result.onSuccess(then).onFailure { error -> (error as? CoreException.Failed)?.let { message(it.detail) } }
            }
        }
    }

    private companion object {
        const val TOUCH_GUARD = 500L
        const val BLUR_DELAY = 250L
        /** La page ouverte après un envoi a ce temps pour redemander le mot de passe. */
        const val AFTER_LOAD = 1_500L
        const val SENT_LIFE = 90_000L
        const val OFFER_LIFE = 5 * 60_000L
    }
}

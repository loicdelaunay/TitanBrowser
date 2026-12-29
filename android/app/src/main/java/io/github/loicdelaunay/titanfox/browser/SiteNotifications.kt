package io.github.loicdelaunay.titanfox.browser

import android.Manifest
import android.annotation.SuppressLint
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.SystemClock
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import io.github.loicdelaunay.titanfox.MainActivity
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.TitanFoxApp
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch
import uniffi.titanfox_core_ffi.SiteNotice
import uniffi.titanfox_core_ffi.SiteNotificationMessage
import uniffi.titanfox_core_ffi.siteNotificationEvent
import uniffi.titanfox_core_ffi.siteNotificationMessage
import uniffi.titanfox_core_ffi.siteNotificationPermission
import uniffi.titanfox_core_ffi.siteNotificationScript

/** Nom de l'autorisation, le même que sur ordinateur (elle est synchronisée). */
private const val KIND = "notifications"

/** Au-delà, les notifications d'un site sont ignorées un moment : une page ne noie pas le téléphone. */
internal class NotificationBudget(private val max: Int = 10, private val windowMs: Long = 30_000, private val now: () -> Long = SystemClock::elapsedRealtime) {
    private val sent = HashMap<String, ArrayDeque<Long>>()

    fun allows(origin: String): Boolean {
        val times = sent.getOrPut(origin) { ArrayDeque() }
        val at = now()
        while (times.isNotEmpty() && at - times.first() >= windowMs) times.removeFirst()
        if (times.size >= max) return false
        times.addLast(at)
        return true
    }
}

/**
 * Notifications des sites. La WebView n'a pas l'API `Notification` : un
 * script la fournit aux pages (`shared/pages/assets/notifications.js`), et ses
 * messages arrivent ici. L'origine est celle que donne la WebView ; le site
 * doit être autorisé. Seulement tant que l'onglet est ouvert : pas de
 * « push ». Jamais en navigation privée (le script y répond « refusé »).
 */
class SiteNotifications(private val browser: Browser, private val storage: BrowserStorage, private val scope: CoroutineScope) {
    /** Décisions mémorisées, et accords donnés sans être mémorisés (oubliés à l'arrêt de TitanFox). */
    private var decisions = emptyMap<String, Boolean>()
    private val session = mutableMapOf<String, Boolean>()

    private var scripts: Pair<String, String>? = null
    private val budget = NotificationBudget()

    /** Pages où la question est restée sans suite : elle n'est pas reposée avant leur prochain chargement. */
    private val refused = mutableMapOf<Long, String>()

    /** Notifications affichées : étiquette Android → onglet et numéro dans sa page. */
    private val live = mutableMapOf<String, Pair<Long, ULong>>()

    private fun allowed(origin: String): Boolean? = decisions[origin] ?: session[origin]

    /** Script de document (vide si le cœur Rust manque). */
    fun script(incognito: Boolean): String {
        val known = scripts ?: runCatching {
            siteNotificationScript(session + decisions, false) to siteNotificationScript(emptyMap(), true)
        }.getOrDefault("" to "").also { scripts = it }
        return if (incognito) known.second else known.first
    }

    /** Relit les décisions (démarrage, réglages, autre appareil) ; les pages ouvertes suivent. */
    fun refresh() {
        scope.launch {
            val now = storage.permissions().filter { it.kind == KIND }.associate { it.origin to it.allow }
            if (now != decisions) changed { decisions = now }
        }
    }

    private fun changed(change: () -> Unit) {
        val before = session + decisions
        change()
        scripts = null
        val after = session + decisions
        browser.updateNotificationScripts()
        for (tab in browser.tabs) {
            val origin = tab.webView?.url?.let(Pages::originOf) ?: continue
            if (!tab.incognito && before[origin] != after[origin]) answer(tab, after[origin])
        }
    }

    private fun answer(tab: Tab, allow: Boolean?) {
        tab.webView?.evaluateJavascript(siteNotificationPermission(allow), null)
    }

    private fun event(tab: Tab, id: ULong, name: String) {
        tab.webView?.evaluateJavascript(siteNotificationEvent(id, name), null)
    }

    /** Ces onglets restent éveillés : endormis, ils ne préviendraient plus de rien. */
    fun keepsAwake(tab: Tab): Boolean =
        !tab.incognito && tab.webView != null && allowed(Pages.originOf(tab.url)) == true &&
            browser.tabs.filter { !it.incognito && it.webView != null && allowed(Pages.originOf(it.url)) == true }
                .sortedByDescending { it.lastActive }.take(MAX_AWAKE).any { it === tab }

    internal fun onPageStarted(tab: Tab) {
        refused.remove(tab.id)
    }

    /** Message du script d'une page ; `source` : son origine, donnée par la WebView. */
    internal fun onMessage(tab: Tab, source: String, text: String) {
        if (tab.incognito) return
        val origin = Pages.originOf(source)
        if (!origin.startsWith("http")) return
        when (val message = runCatching { siteNotificationMessage(text) }.getOrNull()) {
            is SiteNotificationMessage.Ask -> ask(tab, origin)
            is SiteNotificationMessage.Show -> show(tab, origin, message.notice)
            is SiteNotificationMessage.Close -> live.entries.firstOrNull { it.value == tab.id to message.id }?.key?.let(::cancel)
            null -> {}
        }
    }

    private fun ask(tab: Tab, origin: String) {
        allowed(origin)?.let { return answer(tab, it) }
        if (refused[tab.id] == origin) return answer(tab, false)
        val android = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) arrayOf(Manifest.permission.POST_NOTIFICATIONS) else emptyArray()
        browser.askPermission(
            tab, origin, Uri.parse(origin).host ?: origin, listOf(KIND), "les notifications", android,
            note = "Elles arrivent tant que son onglet est ouvert et que TitanFox tourne ; Android l'arrête quelque temps après que vous l'avez quitté.",
        ) { ok ->
            if (ok) changed { session[origin] = true } else refused[tab.id] = origin
            // Un refus sans suite vaut pour cette page : elle pourra redemander à son prochain chargement.
            answer(tab, ok)
            refresh()
        }
    }

    @SuppressLint("MissingPermission") // Vérifiée par areNotificationsEnabled.
    private fun show(tab: Tab, origin: String, notice: SiteNotice) {
        val context = browser.host?.context?.applicationContext ?: appContext ?: return
        val manager = NotificationManagerCompat.from(context)
        if (allowed(origin) != true || !manager.areNotificationsEnabled() || !budget.allows(origin)) {
            event(tab, notice.id, "error")
            return
        }
        createChannel(context)
        val key = key(origin, tab.id, notice)
        val replaces = key in live
        live[key] = tab.id to notice.id
        val open = Intent(context, MainActivity::class.java).setAction(MainActivity.ACTION_SITE_NOTIFICATION).fill(key, tab, notice)
        val closed = Intent(context, SiteNotificationReceiver::class.java).fill(key, tab, notice)
        val flags = PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        val notification = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_notifications)
            .setLargeIcon(tab.favicon)
            .setContentTitle(notice.title.ifBlank { tab.displayTitle })
            .setContentText(notice.body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(notice.body))
            // Toujours le vrai site : le titre et le texte sont ceux de la page.
            .setSubText(Uri.parse(origin).authority)
            .setAutoCancel(true)
            .setSilent(notice.silent)
            .setOnlyAlertOnce(replaces && !notice.renotify)
            .setGroup(origin)
            .setContentIntent(PendingIntent.getActivity(context, 0, open, flags))
            .setDeleteIntent(PendingIntent.getBroadcast(context, 0, closed, flags))
            .build()
        runCatching { manager.notify(key, NOTIFICATION, notification) }
            .onSuccess { event(tab, notice.id, "show") }
            .onFailure { event(tab, notice.id, "error") }
    }

    private fun Intent.fill(key: String, tab: Tab, notice: SiteNotice): Intent =
        // L'adresse distingue les intentions entre elles, sinon Android les confondrait.
        setData(Uri.fromParts("titanfox-notification", key, null))
            .putExtra(EXTRA_KEY, key).putExtra(EXTRA_ID, notice.id.toLong()).putExtra(EXTRA_URL, tab.url)

    /** Notification touchée : l'onglet revient, et la page l'apprend. */
    fun onClicked(intent: Intent) {
        val key = intent.getStringExtra(EXTRA_KEY) ?: return
        val url = intent.getStringExtra(EXTRA_URL)?.takeIf { it.startsWith("https://") || it.startsWith("http://") }
        val shown = live.remove(key)
        val tab = shown?.let { (id, _) -> browser.tabs.firstOrNull { it.id == id } }
        if (tab != null) {
            browser.select(tab)
            event(tab, shown.second, "click")
            return
        }
        // TitanFox a été arrêté depuis : l'onglet du même site, sinon sa page.
        val origin = Pages.originOf(url ?: return)
        browser.tabs.firstOrNull { !it.incognito && Pages.originOf(it.url) == origin }?.let(browser::select) ?: browser.openUrl(url)
    }

    /** Notification balayée. */
    fun onDismissed(intent: Intent) {
        val (tabId, id) = intent.getStringExtra(EXTRA_KEY)?.let(live::remove) ?: return
        if (id.toLong() != intent.getLongExtra(EXTRA_ID, -1)) return
        browser.tabs.firstOrNull { it.id == tabId }?.let { event(it, id, "close") }
    }

    /** Onglet fermé : ses notifications ne mèneraient plus nulle part. */
    internal fun onTabClosed(tab: Tab) {
        refused.remove(tab.id)
        live.filterValues { it.first == tab.id }.keys.forEach(::cancel)
    }

    private fun cancel(key: String) {
        live.remove(key)
        val context = browser.host?.context ?: appContext ?: return
        NotificationManagerCompat.from(context).cancel(key, NOTIFICATION)
    }

    /** Pour prévenir quand aucune activité n'est affichée. */
    var appContext: Context? = null

    private fun createChannel(context: Context) {
        val channel = NotificationChannel(CHANNEL, "Notifications des sites", NotificationManager.IMPORTANCE_DEFAULT)
        context.getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
    }

    companion object {
        private const val CHANNEL = "sites"
        private const val NOTIFICATION = 9_100
        private const val MAX_AWAKE = 3
        private const val EXTRA_KEY = "cle"
        private const val EXTRA_ID = "numero"
        private const val EXTRA_URL = "adresse"

        /** Une étiquette remplace la précédente du même site ; sans elle, chaque notification est à part. */
        internal fun key(origin: String, tab: Long, notice: SiteNotice): String =
            if (notice.tag.isNotEmpty()) "$origin#${notice.tag}" else "$origin $tab ${notice.id}"
    }
}

/** Notification d'un site balayée par l'utilisateur. */
class SiteNotificationReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        (context.applicationContext as? TitanFoxApp)?.model?.browser?.notifications?.onDismissed(intent)
    }
}

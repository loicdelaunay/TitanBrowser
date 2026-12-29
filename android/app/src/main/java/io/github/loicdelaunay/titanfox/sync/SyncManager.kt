package io.github.loicdelaunay.titanfox.sync

import android.content.Context
import android.os.Build
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.DarkModePrefs
import io.github.loicdelaunay.titanfox.JSON
import io.github.loicdelaunay.titanfox.SettingsStore
import io.github.loicdelaunay.titanfox.browser.Browser
import io.github.loicdelaunay.titanfox.browser.NEW_TAB_URL
import java.security.SecureRandom
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.decodeFromJsonElement
import kotlinx.serialization.json.encodeToJsonElement
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import uniffi.titanfox_core_ffi.AccountSession
import uniffi.titanfox_core_ffi.AccountUsage
import uniffi.titanfox_core_ffi.CoreException
import uniffi.titanfox_core_ffi.Core
import uniffi.titanfox_core_ffi.Device
import uniffi.titanfox_core_ffi.LiveConnection
import uniffi.titanfox_core_ffi.LiveListener
import uniffi.titanfox_core_ffi.ServerInfo
import uniffi.titanfox_core_ffi.accountChangePassword
import uniffi.titanfox_core_ffi.accountDelete
import uniffi.titanfox_core_ffi.accountDevices
import uniffi.titanfox_core_ffi.accountLogin
import uniffi.titanfox_core_ffi.accountLogout
import uniffi.titanfox_core_ffi.accountNewRecoveryKey
import uniffi.titanfox_core_ffi.accountRecover
import uniffi.titanfox_core_ffi.accountRegister
import uniffi.titanfox_core_ffi.accountRemoveDevice
import uniffi.titanfox_core_ffi.accountRenameDevice
import uniffi.titanfox_core_ffi.accountReset
import uniffi.titanfox_core_ffi.accountUsage

/** Explication lisible d'une erreur (celles du cœur Rust sont en français). */
fun Throwable.readable(): String = (this as? CoreException.Failed)?.detail ?: message ?: "Erreur inconnue."

/** Collections du protocole (voir server/PROTOCOLE.md). */
object Collections {
    const val TABS = "tabs"
    const val COMMANDS = "commands"
    const val SNAPSHOTS = "snapshots"
    const val SESSIONS = "sessions"
}

/** Envoi groupé après un changement local. */
private const val DEBOUNCE_MS = 3_000L

/** Filet de sécurité quand le temps réel est coupé. */
private const val PERIODIC_MS = 5 * 60_000L

/**
 * Synchronisation avec le serveur TitanFox : chiffrée de bout en bout par le
 * cœur Rust (le même que sur ordinateur), qui fait tout le travail ; ici on
 * lui fournit les onglets et on applique ce qu'il rapporte.
 */
class SyncManager(
    private val context: Context,
    private val core: () -> Core?,
    private val store: SettingsStore,
    private val browser: Browser,
    private val scope: CoroutineScope,
) {
    sealed interface Status {
        data object Off : Status
        data object Running : Status
        data class Synced(val at: Long) : Status
        data class Failed(val message: String) : Status
    }

    data class State(
        val signedIn: Boolean = false,
        val login: String = "",
        val server: String = "",
        val deviceId: String = "",
        val status: Status = Status.Off,
        val devices: List<Device> = emptyList(),
        val usage: AccountUsage? = null,
        /** Nom et version du serveur. */
        val info: ServerInfo? = null,
        val remote: RemoteView = RemoteView(),
        /** Message à afficher (erreur ou confirmation) ; `first` : erreur. */
        val message: Pair<Boolean, String>? = null,
        /** Clé de secours à montrer une seule fois. */
        val recoveryKey: String? = null,
        /** Raccourcis de la page d'accueil (réglés sur ordinateur). */
        val shortcuts: List<Pair<String, String>> = emptyList(),
        /** Augmente quand l'historique ou les favoris ont changé. */
        val dataRevision: Long = 0,
    )

    private val stateFlow = MutableStateFlow(State())
    val state: StateFlow<State> = stateFlow

    private val accountFlow = MutableStateFlow<String?>(null)
    /** Connexion au compte, pour les autres services du serveur (optimisation réseau) ; null : pas de compte. */
    internal val accountCredentials: StateFlow<String?> = accountFlow
    private var credentials by accountFlow::value
    private var mirror = MirrorJson()
    private val pending = mutableListOf<PendingJson>()
    private var full = false
    private var running = false
    private var again = false
    private var debounce: Job? = null
    private var periodic: Job? = null
    private var live: LiveConnection? = null
    private var foreground = false

    fun start() {
        credentials = Vault.load(context)
        credentials?.let(::info)?.let { info ->
            stateFlow.update { it.copy(signedIn = true, login = info.login, server = info.server, deviceId = info.deviceId) }
        }
        store.onChanged = ::onSettingsChanged
        scope.launch { readSharedSettings(apply = false) }
        refreshRemote()
    }

    private fun info(json: String): CredentialsInfo? = runCatching { JSON.decodeFromString<CredentialsInfo>(json) }.getOrNull()

    fun deviceName(): String = store.current.sync.deviceName.ifBlank {
        val maker = Build.MANUFACTURER.replaceFirstChar { it.uppercase() }
        if (Build.MODEL.startsWith(maker, ignoreCase = true)) Build.MODEL else "$maker ${Build.MODEL}"
    }

    // --- Premier plan / arrière-plan --------------------------------------------

    fun onForeground() {
        foreground = true
        if (credentials == null) return
        startLive()
        syncNow()
        periodic?.cancel()
        periodic = scope.launch {
            while (true) {
                delay(PERIODIC_MS)
                syncNow()
            }
        }
    }

    /** L'application passe en arrière-plan : on envoie les derniers onglets. */
    fun onBackground() {
        foreground = false
        periodic?.cancel()
        stopLive()
        if (credentials != null) syncNow()
    }

    private fun startLive() {
        val creds = credentials ?: return
        if (live != null) return
        scope.launch {
            live = withContext(Dispatchers.IO) {
                runCatching { LiveConnection.start(creds, Listener()) }.getOrNull()
            }
        }
    }

    private fun stopLive() {
        live?.let { connection -> scope.launch(Dispatchers.IO) { connection.stop() } }
        live = null
    }

    private inner class Listener : LiveListener {
        override fun onEvent(kind: String, revision: Long, device: String?) {
            scope.launch {
                when (kind) {
                    "changed" -> if (device != stateFlow.value.deviceId) schedule(400)
                    "connected" -> schedule(400)
                    "signedOut" -> signedOut("Cet appareil a été déconnecté du compte.")
                }
            }
        }
    }

    // --- Cycles -------------------------------------------------------------------

    /** Changement local : envoi groupé un peu plus tard. */
    fun schedule(delayMs: Long = DEBOUNCE_MS) {
        if (credentials == null) return
        debounce?.cancel()
        debounce = scope.launch {
            delay(delayMs)
            syncNow()
        }
    }

    fun syncNow(fullSync: Boolean = false) {
        val creds = credentials ?: return
        full = full || fullSync
        if (running) {
            again = true
            return
        }
        val core = core() ?: return
        running = true
        stateFlow.update { it.copy(status = Status.Running) }
        val settings = store.current.sync
        val sent = pending.toList()
        pending.clear()
        val sentFull = full
        full = false
        val request = CycleRequestJson(
            credentials = creds,
            settings = settings,
            deviceName = deviceName(),
            tabs = if (settings.tabs == "devices") tabSet() else null,
            mirrorTabs = if (settings.tabs == "mirror") mirrorTabs() else null,
            mirror = mirror,
            pending = sent,
            full = sentFull,
            now = System.currentTimeMillis(),
        )
        scope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching { JSON.decodeFromString<CycleResponseJson>(core.syncCycle(JSON.encodeToString(request), browser.passwords?.core)) }
            }
            running = false
            result.onSuccess { response ->
                // Les rattachements faits pendant le cycle (onglets miroir ouverts) sont gardés.
                mirror = response.mirror.copy(keys = response.mirror.keys + mirror.keys.filterKeys { it !in response.mirror.keys })
                stateFlow.update { it.copy(status = Status.Synced(System.currentTimeMillis())) }
                response.effects.forEach(::apply)
                refreshRemote()
                if (response.pushed > 0 || response.pulled > 0) refreshAccount()
                if (response.again) again = true
            }.onFailure { error ->
                // Rien n'est perdu : ce qui devait partir repartira.
                pending.addAll(0, sent)
                full = full || sentFull
                val code = (error as? CoreException.Failed)?.code
                if (code == "unauthorized" || code == "account_disabled") {
                    signedOut(if (code == "account_disabled") error.readable() else "La connexion au compte a expiré : reconnectez-vous.")
                    return@launch
                }
                stateFlow.update { it.copy(status = Status.Failed(error.readable())) }
            }
            if (again) {
                again = false
                syncNow()
            }
        }
    }

    private fun tabSet(): TabSetJson {
        val active = browser.activeId
        val tabs = browser.tabs.filter { !it.incognito && it.url.isNotEmpty() && it.url != NEW_TAB_URL }
        return TabSetJson(tabs = tabs.map { TabEntryJson(url = it.url, title = it.title, active = it.id == active) })
    }

    private fun mirrorTabs(): List<MirrorLocalTabJson> =
        browser.tabs.filter { !it.incognito && it.url.startsWith("http") }.map { MirrorLocalTabJson(it.id, it.url, it.title) }

    private fun apply(effect: EffectJson) {
        when (effect.type) {
            "dataChanged" -> {
                stateFlow.update { it.copy(dataRevision = it.dataRevision + 1) }
                // Les autorisations des sites voyagent avec le reste.
                browser.notifications.refresh()
            }
            "passwordsChanged" -> browser.passwords?.onSynced()
            "settingsChanged" -> scope.launch { readSharedSettings(apply = true) }
            "open" -> effect.url?.let {
                browser.openUrl(it, select = false)
                browser.messages.tryEmit("Onglet reçu d'un autre appareil.")
            }
            "close" -> effect.url?.let { url -> browser.tabs.filter { it.url == url && !it.incognito }.forEach { browser.close(it, remember = false) } }
            "mirrorOpen" -> {
                val key = effect.key ?: return
                val tab = browser.newTab(effect.url ?: return, select = false)
                mirror = mirror.copy(keys = mirror.keys + (key to tab.id))
            }
            "mirrorClose" -> browser.tabs.firstOrNull { it.id == effect.tabId }?.let { browser.close(it, remember = false) }
            "mirrorNavigate" -> {
                val tab = browser.tabs.firstOrNull { it.id == effect.tabId } ?: return
                effect.url?.let { browser.load(tab, it) }
            }
        }
    }

    // --- Onglets d'ailleurs, sessions, actions à distance -------------------------------

    fun refreshRemote() {
        val core = core() ?: return
        val own = stateFlow.value.deviceId.ifEmpty { null }
        scope.launch {
            val saved = withContext(Dispatchers.IO) { runCatching { core.savedTabs(own) }.getOrDefault(emptyList()) }
            val all = saved.mapNotNull { s ->
                runCatching { RemoteTabs(s.collection, s.id, s.modified, JSON.decodeFromString<TabSetJson>(s.json)) }.getOrNull()
            }.sortedByDescending { it.modified }
            stateFlow.update {
                it.copy(
                    remote = RemoteView(
                        devices = all.filter { r -> r.collection == Collections.TABS && r.set.tabs.isNotEmpty() },
                        sessions = all.filter { r -> r.collection == Collections.SESSIONS },
                        snapshots = all.filter { r -> r.collection == Collections.SNAPSHOTS },
                    ),
                )
            }
        }
    }

    /** Enregistre les onglets ouverts sous un nom (sessions nommées). */
    fun saveSession(name: String) {
        val core = core() ?: return
        val device = stateFlow.value.deviceId.ifEmpty { return }
        val set = tabSet().copy(name = name, deviceId = device, device = deviceName(), updated = System.currentTimeMillis())
        val id = randomId()
        val json = JSON.encodeToString(set)
        scope.launch {
            withContext(Dispatchers.IO) { runCatching { core.keepSavedTabs(Collections.SESSIONS, id, device, set.updated, json) } }
            pending += PendingJson(Collections.SESSIONS, id, json)
            refreshRemote()
            syncNow()
        }
    }

    /** Supprime une session nommée ou un instantané. */
    fun deleteSaved(collection: String, id: String) {
        val core = core() ?: return
        scope.launch {
            withContext(Dispatchers.IO) { runCatching { core.forgetSavedTabs(collection, id) } }
            pending += PendingJson(collection, id, null)
            refreshRemote()
            syncNow()
        }
    }

    /** Ouvre (ou ferme) une adresse sur un autre appareil. */
    fun sendToDevice(target: String, url: String, close: Boolean = false) {
        val from = stateFlow.value.deviceId.ifEmpty { return }
        val command = CommandJson(target, if (close) "close" else "open", url, from, System.currentTimeMillis())
        pending += PendingJson(Collections.COMMANDS, randomId(), JSON.encodeToString(command))
        syncNow()
        if (!close) browser.messages.tryEmit("Onglet envoyé.")
    }

    private fun randomId(): String = ByteArray(12).also(SecureRandom()::nextBytes).joinToString("") { "%02x".format(it) }

    // --- Réglages partagés (thème, recherche…) --------------------------------------------

    private fun shared(s: AppSettings): Map<String, JsonElement> = mapOf(
        "theme_mode" to JsonPrimitive(s.themeMode),
        "color" to (s.seed?.let { seed -> buildJsonObject { put("seed", JsonPrimitive(seed)) } } ?: JsonPrimitive("system")),
        "style" to JsonPrimitive(s.style),
        "contrast" to JsonPrimitive(s.contrast),
        "search_engine" to JsonPrimitive(s.searchEngine),
        "search_suggestions" to JsonPrimitive(s.searchSuggestions),
        "tab_theme_color" to JsonPrimitive(s.tabThemeColor),
        "adblock_enabled" to JsonPrimitive(s.adblockEnabled),
        "adblock_exceptions" to JsonArray(s.adblockExceptions.map(::JsonPrimitive)),
        "dark_mode" to JSON.encodeToJsonElement(s.darkMode),
        "addons" to s.addons,
    ) + (s.filterLists?.let { mapOf("filter_lists" to JsonArray(it.map(::JsonPrimitive))) } ?: emptyMap())

    private fun onSettingsChanged(before: AppSettings, after: AppSettings) {
        if (before.sync != after.sync) {
            if (before.sync.server != after.sync.server) return
            syncNow(fullSync = true)
        }
        val old = shared(before)
        val changed = shared(after).filter { (key, value) -> old[key] != value }
        if (changed.isEmpty()) return
        val core = core() ?: return
        scope.launch {
            withContext(Dispatchers.IO) { runCatching { core.updateSharedSettings(JsonObject(changed).toString()) } }
            if (after.sync.settings) schedule()
        }
    }

    /** Lit les réglages reçus des autres appareils ; `apply` : les adopte. */
    private suspend fun readSharedSettings(apply: Boolean) {
        val core = core() ?: return
        val text = withContext(Dispatchers.IO) { runCatching { core.sharedSettings() }.getOrNull() } ?: return
        val json = runCatching { JSON.parseToJsonElement(text).jsonObject }.getOrNull() ?: return
        val shortcuts = runCatching {
            json["home"]?.jsonObject?.get("custom_shortcuts")?.jsonArray?.mapNotNull { item ->
                val o = item.jsonObject
                val url = o["url"]?.jsonPrimitive?.contentOrNull ?: return@mapNotNull null
                (o["title"]?.jsonPrimitive?.contentOrNull ?: url) to url
            }
        }.getOrNull().orEmpty()
        stateFlow.update { it.copy(shortcuts = shortcuts) }
        if (!apply || !store.current.sync.settings) return
        var s = store.current
        json["theme_mode"]?.jsonPrimitive?.contentOrNull?.let { s = s.copy(themeMode = it) }
        json["color"]?.let { color ->
            s = when {
                color is JsonPrimitive -> s.copy(seed = null)
                else -> color.jsonObject["seed"]?.jsonPrimitive?.intOrNull?.let { seed -> s.copy(seed = seed) } ?: s
            }
        }
        json["style"]?.jsonPrimitive?.contentOrNull?.let { s = s.copy(style = it) }
        json["contrast"]?.jsonPrimitive?.contentOrNull?.let { s = s.copy(contrast = it) }
        json["search_engine"]?.jsonPrimitive?.contentOrNull?.let { s = s.copy(searchEngine = it) }
        json["search_suggestions"]?.jsonPrimitive?.booleanOrNull?.let { s = s.copy(searchSuggestions = it) }
        json["tab_theme_color"]?.jsonPrimitive?.booleanOrNull?.let { s = s.copy(tabThemeColor = it) }
        json["adblock_enabled"]?.jsonPrimitive?.booleanOrNull?.let { s = s.copy(adblockEnabled = it) }
        strings(json["filter_lists"])?.let { s = s.copy(filterLists = it) }
        strings(json["adblock_exceptions"])?.let { s = s.copy(adblockExceptions = it) }
        json["dark_mode"]?.let { runCatching { JSON.decodeFromJsonElement<DarkModePrefs>(it) }.getOrNull() }?.let { s = s.copy(darkMode = it) }
        (json["addons"] as? JsonObject)?.let { s = s.copy(addons = it) }
        (json["privacy"] as? JsonObject)?.let { s = s.copy(privacy = it) }
        store.replaceFromSync(s)
    }

    private fun strings(element: JsonElement?): List<String>? =
        runCatching { element?.jsonArray?.mapNotNull { it.jsonPrimitive.contentOrNull } }.getOrNull()

    // --- Compte ---------------------------------------------------------------------------

    suspend fun serverInfo(server: String): Result<ServerInfo> =
        withContext(Dispatchers.IO) { runCatching { uniffi.titanfox_core_ffi.serverInfo(server) } }

    suspend fun register(server: String, login: String, password: String, invite: String): Result<Unit> =
        signIn(server) { accountRegister(server, login, password, invite, deviceName()) }

    suspend fun login(server: String, login: String, password: String): Result<Unit> =
        signIn(server) { accountLogin(server, login, password, deviceName()) }

    suspend fun recover(server: String, login: String, key: String, password: String): Result<Unit> =
        signIn(server) { accountRecover(server, login, key, password, deviceName()) }

    suspend fun reset(server: String, login: String, code: String, password: String): Result<Unit> =
        signIn(server) { accountReset(server, login, code, password, deviceName()) }

    private suspend fun signIn(server: String, call: () -> AccountSession): Result<Unit> {
        val core = core() ?: return Result.failure(IllegalStateException("Cœur de TitanFox indisponible."))
        return withContext(Dispatchers.IO) {
            runCatching {
                val session = call()
                val info = info(session.credentials) ?: error("Connexion illisible.")
                val previous = credentials?.let(::info)
                // Autre compte (ou autre serveur) : on repart d'un état vierge.
                if (previous == null || previous.login != info.login || previous.server != info.server) core.clearSync()
                Vault.save(context, session.credentials)
                session to info
            }
        }.map { (session, info) ->
            credentials = session.credentials
            mirror = MirrorJson()
            store.update { it.copy(sync = it.sync.copy(server = info.server)) }
            stateFlow.update {
                it.copy(
                    signedIn = true, login = info.login, server = info.server, deviceId = info.deviceId,
                    recoveryKey = session.recoveryKey, message = null, status = Status.Off,
                )
            }
            if (foreground) startLive()
            syncNow(fullSync = true)
            refreshAccount()
        }
    }

    /** Captures d'écran de test : état imposé. */
    internal fun preview(state: State) {
        stateFlow.value = state
    }

    fun dismissRecoveryKey() = stateFlow.update { it.copy(recoveryKey = null) }

    fun dismissMessage() = stateFlow.update { it.copy(message = null) }

    fun refreshAccount() {
        val creds = credentials ?: return
        scope.launch {
            val devices = withContext(Dispatchers.IO) { runCatching { accountDevices(creds) }.getOrNull() }
            val usage = withContext(Dispatchers.IO) { runCatching { accountUsage(creds) }.getOrNull() }
            val info = serverInfo(state.value.server).getOrNull()
            stateFlow.update { it.copy(devices = devices ?: it.devices, usage = usage ?: it.usage, info = info ?: it.info) }
        }
    }

    suspend fun renameDevice(id: String, name: String): Result<Unit> = account { accountRenameDevice(it, id, name) }.onSuccess { refreshAccount() }

    suspend fun removeDevice(id: String): Result<Unit> = account { accountRemoveDevice(it, id) }.onSuccess { refreshAccount() }

    suspend fun changePassword(current: String, new: String): Result<Unit> = account { accountChangePassword(it, current, new) }

    suspend fun newRecoveryKey(password: String): Result<Unit> =
        account { accountNewRecoveryKey(it, password) }.map { key -> stateFlow.update { it.copy(recoveryKey = key) } }

    suspend fun deleteAccount(password: String): Result<Unit> =
        account { accountDelete(it, password) }.map { signedOut("Compte supprimé.") }

    suspend fun logout() {
        val creds = credentials ?: return
        withContext(Dispatchers.IO) { runCatching { accountLogout(creds) } }
        signedOut("Déconnecté du compte.")
    }

    private suspend fun <T> account(call: (String) -> T): Result<T> {
        val creds = credentials ?: return Result.failure(IllegalStateException("Pas de compte connecté."))
        return withContext(Dispatchers.IO) { runCatching { call(creds) } }
    }

    private fun signedOut(reason: String?) {
        stopLive()
        periodic?.cancel()
        credentials = null
        pending.clear()
        mirror = MirrorJson()
        Vault.forget(context)
        val core = core()
        scope.launch(Dispatchers.IO) {
            try {
                core?.clearSync()
            } catch (_: Exception) {
            }
        }
        stateFlow.update { State(message = reason?.let { false to it }, shortcuts = it.shortcuts) }
    }
}

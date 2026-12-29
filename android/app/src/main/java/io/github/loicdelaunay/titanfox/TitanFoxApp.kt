package io.github.loicdelaunay.titanfox

import android.app.Application
import android.content.ComponentCallbacks2
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import io.github.loicdelaunay.titanfox.browser.Browser
import io.github.loicdelaunay.titanfox.browser.NetworkOptimizer
import io.github.loicdelaunay.titanfox.browser.PageContent
import io.github.loicdelaunay.titanfox.passwords.KeystoreGuard
import io.github.loicdelaunay.titanfox.passwords.PasswordManager
import io.github.loicdelaunay.titanfox.sync.SyncManager
import io.github.loicdelaunay.titanfox.update.Updater
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.titanfox_core_ffi.Core
import uniffi.titanfox_core_ffi.ImageOptimizer
import uniffi.titanfox_core_ffi.Passwords

/** Ce que l'interface utilise : réglages, onglets, bibliothèque, synchronisation, mises à jour. */
class AppModel(
    val settings: SettingsStore,
    val browser: Browser,
    val library: Library,
    val sync: SyncManager,
    val updater: Updater,
    /** Bloqueur et script des pages (absent dans les tests d'interface). */
    val content: PageContent? = null,
    /** Téléchargements multi-segments et torrents (absent dans les tests d'interface). */
    val downloads: io.github.loicdelaunay.titanfox.download.DownloadCenter? = null,
    /** Optimisation réseau (absente dans les tests d'interface). */
    val optimizer: NetworkOptimizer? = null,
)

class TitanFoxApp : Application() {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    lateinit var model: AppModel
        private set

    /** Cœur Rust : base locale et synchronisation (null s'il n'a pas pu se charger). */
    private val core: Core? by lazy {
        runCatching { Core(File(filesDir, "profile").apply { mkdirs() }.path) }.getOrNull()
    }

    @OptIn(FlowPreview::class)
    override fun onCreate() {
        super.onCreate()
        val settings = SettingsStore(this)
        lateinit var sync: SyncManager
        val library = CoreLibrary({ core }, scope) { sync.schedule() }
        val browser = Browser({ settings.current }, library)
        // Bloqueur et mode sombre des pages : le code de l'ordinateur, réglé comme lui.
        val content = PageContent(filesDir)
        content.apply(settings.current)
        browser.content = content
        browser.notifications.appContext = this
        browser.notifications.refresh()
        browser.passwords = runCatching { Passwords(File(filesDir, "profile").path, KeystoreGuard) }.getOrNull()?.let { vault ->
            PasswordManager(
                activity = { browser.host?.context },
                core = vault,
                settings = { settings.current },
                onChanged = { if (settings.current.sync.passwords) sync.schedule() },
                message = { browser.messages.tryEmit(it) },
            )
        }
        browser.exceptions = io.github.loicdelaunay.titanfox.browser.SecurityExceptions(getSharedPreferences("securite", MODE_PRIVATE))
        browser.addUserFilter = { rule -> settings.update { s -> if (rule in s.userFilters) s else s.copy(userFilters = s.userFilters + rule) } }
        browser.saveAddonSetting = { addon, key, value ->
            runCatching { JSON.parseToJsonElement(value) }.getOrNull()?.let { json -> settings.update { it.withAddonSetting(addon, key, json) } }
        }
        sync = SyncManager(this, { core }, settings, browser, scope)
        val updater = Updater(this, settings, scope)
        val downloads = io.github.loicdelaunay.titanfox.download.DownloadCenter(this, scope)
        downloads.apply(settings.current)
        browser.downloader = downloads
        scope.launch { downloads.messages.collect { browser.messages.tryEmit(it) } }
        scope.launch { settings.settings.drop(1).collect { downloads.apply(it) } }
        scope.launch { settings.settings.drop(1).collect { browser.applyReaderStyle() } }
        scope.launch { settings.settings.map { it.passwords }.distinctUntilChanged().drop(1).collect { browser.updatePageScripts() } }
        // Lecture automatique et cookies tiers (classiques ou privés) : les pages ouvertes suivent.
        scope.launch { settings.settings.drop(1).collect { browser.applyTabSettings() } }
        // Optimisation réseau : suit le réglage et le compte de synchronisation.
        val optimizer = NetworkOptimizer(
            runCatching { ImageOptimizer(File(cacheDir, "images").path) }.getOrNull(),
            getSharedPreferences("optimisation", MODE_PRIVATE),
        )
        browser.optimizer = optimizer
        scope.launch {
            combine(settings.settings, sync.accountCredentials) { s, account -> account.takeIf { s.optimize } to s.optimizeLevel }
                .distinctUntilChanged()
                .collect { (account, level) -> withContext(Dispatchers.Default) { optimizer.configure(account, level) } }
        }
        model = AppModel(settings, browser, library, sync, updater, content, downloads, optimizer)

        scope.launch {
            settings.settings.drop(1).collect { s ->
                if (withContext(Dispatchers.Default) { content.apply(s) }) browser.updatePageScripts()
            }
        }
        // Addons : nouvelles versions cherchées un peu après le démarrage, puis toutes les six heures.
        scope.launch {
            delay(30_000)
            while (true) {
                val s = settings.current
                if (s.addonsAutoUpdate) {
                    val changed = withContext(Dispatchers.IO) {
                        runCatching { content.addons?.readCatalogue(s.addonsCatalogue, updater.currentVersion, true) }.getOrNull().orEmpty()
                    }
                    if (changed.isNotEmpty()) {
                        withContext(Dispatchers.Default) { content.apply(settings.current) }
                        browser.updatePageScripts()
                    }
                }
                delay(6 * 3_600_000L)
            }
        }
        // Plage horaire du mode sombre : vérifiée chaque minute.
        scope.launch {
            while (true) {
                delay(60_000)
                if (withContext(Dispatchers.Default) { content.apply(settings.current) }) browser.updatePageScripts()
            }
        }

        // Onglets de la dernière fois, puis session enregistrée à chaque changement.
        scope.launch {
            val (saved, savedGroups) = if (settings.current.restoreSession) {
                withContext(Dispatchers.IO) {
                    val tabs = runCatching { core?.loadSession() }.getOrNull().orEmpty()
                    val groups = runCatching { core?.loadSessionGroups() }.getOrNull().orEmpty()
                    tabs to groups
                }
            } else {
                emptyList<uniffi.titanfox_core_ffi.SessionTabRecord>() to emptyList()
            }
            browser.restore(saved, savedGroups)
            sync.start()
            browser.revision.drop(1).debounce(1_000).collect {
                val tabs = browser.sessionTabs()
                val groups = browser.sessionGroups()
                withContext(Dispatchers.IO) { runCatching { core?.saveSession(tabs, groups) } }
                sync.schedule()
            }
        }
        updater.start()

        // Économie de mémoire automatique : suit l'économiseur d'énergie d'Android.
        val power = getSystemService(android.os.PowerManager::class.java)
        fun applyPowerState() = browser.enableMemorySaver(settings.current.memorySaverAuto && power.isPowerSaveMode)
        applyPowerState()
        registerReceiver(
            object : android.content.BroadcastReceiver() {
                override fun onReceive(context: android.content.Context, intent: android.content.Intent) = applyPowerState()
            },
            android.content.IntentFilter(android.os.PowerManager.ACTION_POWER_SAVE_MODE_CHANGED),
        )
        scope.launch { settings.settings.drop(1).collect { applyPowerState() } }

        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) = sync.onForeground()
            override fun onStop(owner: LifecycleOwner) {
                sync.onBackground()
                optimizer.refresh(save = true)
            }
        })
    }

    /** En arrière-plan, Android demande de libérer de la mémoire : les onglets cachés s'endorment. */
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND) model.browser.trimMemory()
    }
}

package io.github.loicdelaunay.titanfox

import android.app.Application
import android.content.ComponentCallbacks2
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import androidx.lifecycle.ProcessLifecycleOwner
import io.github.loicdelaunay.titanfox.browser.Browser
import io.github.loicdelaunay.titanfox.sync.SyncManager
import io.github.loicdelaunay.titanfox.update.Updater
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.FlowPreview
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.debounce
import kotlinx.coroutines.flow.drop
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.titanfox_core_ffi.Core

/** Ce que l'interface utilise : réglages, onglets, bibliothèque, synchronisation, mises à jour. */
class AppModel(
    val settings: SettingsStore,
    val browser: Browser,
    val library: Library,
    val sync: SyncManager,
    val updater: Updater,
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
        sync = SyncManager(this, { core }, settings, browser, scope)
        val updater = Updater(this, settings, scope)
        model = AppModel(settings, browser, library, sync, updater)

        // Onglets de la dernière fois, puis session enregistrée à chaque changement.
        scope.launch {
            val saved = if (settings.current.restoreSession) {
                withContext(Dispatchers.IO) { runCatching { core?.loadSession() }.getOrNull() }.orEmpty()
            } else {
                emptyList()
            }
            browser.restore(saved)
            sync.start()
            browser.revision.drop(1).debounce(1_000).collect {
                val tabs = browser.sessionTabs()
                withContext(Dispatchers.IO) { runCatching { core?.saveSession(tabs, emptyList()) } }
                sync.schedule()
            }
        }
        updater.start()

        ProcessLifecycleOwner.get().lifecycle.addObserver(object : DefaultLifecycleObserver {
            override fun onStart(owner: LifecycleOwner) = sync.onForeground()
            override fun onStop(owner: LifecycleOwner) = sync.onBackground()
        })
    }

    /** En arrière-plan, Android demande de libérer de la mémoire : les onglets cachés s'endorment. */
    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND) model.browser.trimMemory()
    }
}

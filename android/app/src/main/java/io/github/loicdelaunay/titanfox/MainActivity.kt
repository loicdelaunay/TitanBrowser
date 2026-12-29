package io.github.loicdelaunay.titanfox

import android.app.KeyguardManager
import android.app.SearchManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.hardware.biometrics.BiometricManager
import android.hardware.biometrics.BiometricPrompt
import android.net.Uri
import android.os.Bundle
import android.os.CancellationSignal
import android.view.View
import android.view.ViewGroup
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.geometry.Rect
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import androidx.window.layout.FoldingFeature
import androidx.window.layout.WindowInfoTracker
import io.github.loicdelaunay.titanfox.browser.BrowserHost
import io.github.loicdelaunay.titanfox.theme.TitanFoxTheme
import io.github.loicdelaunay.titanfox.ui.BrowserApp
import io.github.loicdelaunay.titanfox.ui.Posture
import io.github.loicdelaunay.titanfox.ui.Screen
import io.github.loicdelaunay.titanfox.ui.UiState
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** L'unique activité : le navigateur. */
class MainActivity : ComponentActivity(), BrowserHost {
    private val model: AppModel get() = (application as TitanFoxApp).model
    /** État de l'interface, gardé ici pour y répondre aux intentions (notification des téléchargements). */
    private val ui = UiState()
    private val posture = MutableStateFlow(Posture())

    private var fullscreenView: View? = null
    private var fullscreenCallback: WebChromeClient.CustomViewCallback? = null
    private var fileCallback: ValueCallback<Array<Uri>>? = null
    private var permissionCallback: ((Boolean) -> Unit)? = null

    private val files = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        fileCallback?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(result.resultCode, result.data))
        fileCallback = null
    }

    private val permissions = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { result ->
        permissionCallback?.invoke(result.values.any { it })
        permissionCallback = null
    }

    override val context: Context get() = this

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        val browser = model.browser
        browser.host = this
        browser.rebind(this)

        // Position du pliable : à plat, sur une table, en livre.
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                WindowInfoTracker.getOrCreate(this@MainActivity).windowLayoutInfo(this@MainActivity).collect { info ->
                    val fold = info.displayFeatures.filterIsInstance<FoldingFeature>().firstOrNull()
                    val half = fold?.state == FoldingFeature.State.HALF_OPENED
                    posture.value = Posture(
                        tabletop = half && fold.orientation == FoldingFeature.Orientation.HORIZONTAL,
                        book = half && fold.orientation == FoldingFeature.Orientation.VERTICAL,
                        hinge = fold?.bounds?.let { Rect(it.left.toFloat(), it.top.toFloat(), it.right.toFloat(), it.bottom.toFloat()) },
                        verticalFold = fold?.orientation == FoldingFeature.Orientation.VERTICAL,
                    )
                }
            }
        }

        setContent {
            val settings by model.settings.settings.collectAsState()
            val current by posture.collectAsState()
            TitanFoxTheme(settings) {
                BrowserApp(model, current, onExit = ::leave, ui = ui)
            }
        }
        // Rouvert depuis les applications récentes : le lien d'alors ne doit pas revenir.
        val fromRecents = intent.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY != 0
        if (savedInstanceState == null && !fromRecents) handle(intent)
    }

    /**
     * « Retour » sans rien derrière. Ouvert dans la tâche d'une autre
     * application (elle attend un résultat) : on la rend, sinon les deux
     * partiraient en arrière-plan et la rouvrir remontrerait TitanFox.
     */
    private fun leave() {
        if (isTaskRoot) moveTaskToBack(true) else finish()
        model.browser.closeExternal()
    }

    override fun onStart() {
        super.onStart()
        takeOver()
    }

    /** Une autre activité de TitanFox a pu prendre la main entre-temps : celle-ci reprend les pages. */
    private fun takeOver() {
        val browser = model.browser
        if (browser.host !== this) {
            browser.host = this
            browser.rebind(this)
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    /** Adresse ou recherche reçue d'une autre application. */
    private fun handle(intent: Intent?) {
        intent ?: return
        val browser = model.browser
        when (intent.action) {
            ACTION_SHOW_DOWNLOADS -> ui.open(Screen.DOWNLOADS)
            ACTION_SITE_NOTIFICATION -> {
                ui.screen = null
                browser.notifications.onClicked(intent)
            }
            Intent.ACTION_VIEW -> {
                val data = intent.dataString
                when {
                    data == null -> {}
                    data.startsWith("http://") || data.startsWith("https://") -> browser.openFromApp(data)
                    // Lien magnet ou fichier .torrent ouvert depuis une autre application.
                    data.startsWith("magnet:") -> {
                        browser.downloader?.torrent(data)
                        ui.open(Screen.DOWNLOADS)
                    }
                    data.startsWith("content:") -> {
                        // Fichier ouvert avec TitanFox : un .torrent va aux téléchargements, le reste dans un onglet.
                        val type = intent.type ?: runCatching { contentResolver.getType(intent.data!!) }.getOrNull()
                        if (type == "application/x-bittorrent" || data.substringBefore('?').lowercase().endsWith(".torrent")) {
                            openTorrentFile(intent)
                        } else {
                            browser.openFromApp(data)
                        }
                    }
                    data.startsWith("file:") -> openTorrentFile(intent)
                }
            }
            Intent.ACTION_WEB_SEARCH -> intent.getStringExtra(SearchManager.QUERY)?.let { browser.navigate(it, null) }
            Intent.ACTION_SEND -> intent.getStringExtra(Intent.EXTRA_TEXT)?.let { text ->
                val url = Regex("""https?://\S+""").find(text)?.value
                if (url != null) browser.openFromApp(url) else browser.navigate(text, null)
            }
        }
    }

    /** Fichier .torrent reçu : copié dans le cache, puis ajouté aux téléchargements. */
    private fun openTorrentFile(intent: Intent) {
        val uri = intent.data ?: return
        lifecycleScope.launch {
            val file = withContext(kotlinx.coroutines.Dispatchers.IO) {
                runCatching {
                    val target = java.io.File(cacheDir, "torrent-${System.currentTimeMillis()}.torrent")
                    contentResolver.openInputStream(uri)?.use { input -> target.outputStream().use { input.copyTo(it) } }
                    target
                }.getOrNull()
            }
            if (file != null && file.length() > 0) {
                model.browser.downloader?.torrent(file.path)
                ui.open(Screen.DOWNLOADS)
            }
        }
    }

    override fun onResume() {
        super.onResume()
        takeOver()
        model.browser.active?.webView?.onResume()
        model.browser.refreshPasswordRole()
    }

    override fun onPause() {
        model.browser.active?.webView?.onPause()
        android.webkit.CookieManager.getInstance().flush()
        super.onPause()
    }

    override fun onDestroy() {
        hideFullscreen()
        val browser = model.browser
        // Les pages gardées en mémoire ne retiennent plus cette activité.
        if (browser.host === this) {
            browser.host = null
            browser.rebind(applicationContext)
        }
        super.onDestroy()
    }

    // --- BrowserHost ---------------------------------------------------------------

    override fun showFullscreen(view: View, callback: WebChromeClient.CustomViewCallback) {
        hideFullscreen()
        val decor = window.decorView as ViewGroup
        val frame = FrameLayout(this).apply {
            setBackgroundColor(Color.BLACK)
            addView(view, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        }
        decor.addView(frame, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
        fullscreenView = frame
        fullscreenCallback = callback
        WindowCompat.getInsetsController(window, decor).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
        onBackPressedDispatcher.addCallback(this, fullscreenBack)
        fullscreenBack.isEnabled = true
    }

    private val fullscreenBack = object : androidx.activity.OnBackPressedCallback(false) {
        override fun handleOnBackPressed() {
            fullscreenCallback?.onCustomViewHidden()
            hideFullscreen()
        }
    }

    override fun hideFullscreen() {
        val frame = fullscreenView ?: return
        fullscreenView = null
        fullscreenBack.isEnabled = false
        fullscreenBack.remove()
        (window.decorView as ViewGroup).removeView(frame)
        (frame as ViewGroup).removeAllViews()
        val bars = if (model.browser.statusHidden) WindowInsetsCompat.Type.navigationBars() else WindowInsetsCompat.Type.systemBars()
        WindowCompat.getInsetsController(window, window.decorView).show(bars)
        model.browser.fullscreen = false
        fullscreenCallback = null
    }

    override fun chooseFiles(params: WebChromeClient.FileChooserParams, callback: ValueCallback<Array<Uri>>): Boolean {
        fileCallback?.onReceiveValue(null)
        fileCallback = callback
        return try {
            files.launch(params.createIntent())
            true
        } catch (_: ActivityNotFoundException) {
            fileCallback = null
            false
        }
    }

    override fun requestAndroidPermissions(permissions: Array<String>, onResult: (Boolean) -> Unit) {
        val missing = permissions.filter { ContextCompat.checkSelfPermission(this, it) != PackageManager.PERMISSION_GRANTED }
        if (missing.isEmpty()) return onResult(true)
        permissionCallback = onResult
        this.permissions.launch(missing.toTypedArray())
    }

    override fun unlock(reason: String, onResult: (Boolean) -> Unit) {
        // Sans verrouillage, Android n'a rien à demander (la page des mots de passe le dit).
        if (!getSystemService(KeyguardManager::class.java).isDeviceSecure) return onResult(true)
        val prompt = BiometricPrompt.Builder(this)
            .setTitle("Mots de passe de TitanFox")
            .setSubtitle(reason)
            .setAllowedAuthenticators(BiometricManager.Authenticators.BIOMETRIC_WEAK or BiometricManager.Authenticators.DEVICE_CREDENTIAL)
            .build()
        prompt.authenticate(
            CancellationSignal(), mainExecutor,
            object : BiometricPrompt.AuthenticationCallback() {
                override fun onAuthenticationSucceeded(result: BiometricPrompt.AuthenticationResult) = onResult(true)
                override fun onAuthenticationError(code: Int, message: CharSequence) = onResult(false)
            },
        )
    }

    override fun openExternal(intent: Intent): Boolean = try {
        startActivity(intent)
        true
    } catch (_: ActivityNotFoundException) {
        false
    } catch (_: SecurityException) {
        false
    }

    companion object {
        /** Notification des téléchargements : ouvre leur écran. */
        const val ACTION_SHOW_DOWNLOADS = "io.github.loicdelaunay.titanfox.SHOW_DOWNLOADS"

        /** Notification d'un site : revient à son onglet. */
        const val ACTION_SITE_NOTIFICATION = "io.github.loicdelaunay.titanfox.SITE_NOTIFICATION"
    }
}

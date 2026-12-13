package io.github.loicdelaunay.titanfox

import android.app.SearchManager
import android.content.ActivityNotFoundException
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Bundle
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
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.launch

/** L'unique activité : le navigateur. */
class MainActivity : ComponentActivity(), BrowserHost {
    private val model: AppModel get() = (application as TitanFoxApp).model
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
                BrowserApp(model, current, onExit = { moveTaskToBack(true) })
            }
        }
        if (savedInstanceState == null) handle(intent)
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
            Intent.ACTION_VIEW -> intent.dataString?.takeIf { it.startsWith("http://") || it.startsWith("https://") }?.let { browser.openUrl(it) }
            Intent.ACTION_WEB_SEARCH -> intent.getStringExtra(SearchManager.QUERY)?.let { browser.navigate(it, null) }
            Intent.ACTION_SEND -> intent.getStringExtra(Intent.EXTRA_TEXT)?.let { text ->
                val url = Regex("""https?://\S+""").find(text)?.value
                if (url != null) browser.openUrl(url) else browser.navigate(text, null)
            }
        }
    }

    override fun onResume() {
        super.onResume()
        model.browser.active?.webView?.onResume()
    }

    override fun onPause() {
        model.browser.active?.webView?.onPause()
        android.webkit.CookieManager.getInstance().flush()
        super.onPause()
    }

    override fun onDestroy() {
        hideFullscreen()
        val browser = model.browser
        if (browser.host === this) browser.host = null
        // Les pages gardées en mémoire ne retiennent plus cette activité.
        browser.rebind(applicationContext)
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
        WindowCompat.getInsetsController(window, window.decorView).show(WindowInsetsCompat.Type.systemBars())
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

    override fun openExternal(intent: Intent): Boolean = try {
        startActivity(intent)
        true
    } catch (_: ActivityNotFoundException) {
        false
    } catch (_: SecurityException) {
        false
    }
}

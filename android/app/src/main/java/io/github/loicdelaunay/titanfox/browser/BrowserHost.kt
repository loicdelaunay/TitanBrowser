package io.github.loicdelaunay.titanfox.browser

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.view.View
import android.webkit.ValueCallback
import android.webkit.WebChromeClient

/** Ce que les pages demandent à l'activité (plein écran, fichiers, autorisations…). */
interface BrowserHost {
    val context: Context
    fun showFullscreen(view: View, callback: WebChromeClient.CustomViewCallback)
    fun hideFullscreen()
    fun chooseFiles(params: WebChromeClient.FileChooserParams, callback: ValueCallback<Array<Uri>>): Boolean
    /** Autorisations Android à obtenir avant d'accorder une demande de la page. */
    fun requestAndroidPermissions(permissions: Array<String>, onResult: (Boolean) -> Unit)
    /** Ouvre une autre application ; faux si aucune ne sait le faire. */
    fun openExternal(intent: Intent): Boolean
}

/** Menu d'un appui long sur un lien ou une image. */
data class LinkMenu(val link: String?, val image: String?, val incognito: Boolean)

/** Demande d'autorisation d'une page (caméra, micro, position). */
class PermissionPrompt(
    val origin: String,
    val what: String,
    val androidPermissions: Array<String>,
    val onResult: (Boolean) -> Unit,
)

/** Recherche dans la page. */
data class FindState(val query: String = "", val current: Int = 0, val total: Int = 0)

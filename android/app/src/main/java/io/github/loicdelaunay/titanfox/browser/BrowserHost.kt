package io.github.loicdelaunay.titanfox.browser

import uniffi.titanfox_core_ffi.HttpLoginSecret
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
    /**
     * Demande de déverrouiller l'appareil (empreinte, visage ou code) avant de
     * montrer un mot de passe. Sans verrouillage d'écran, rien n'est demandé.
     */
    fun unlock(reason: String, onResult: (Boolean) -> Unit) = onResult(false)
    /** Ouvre une autre application ; faux si aucune ne sait le faire. */
    fun openExternal(intent: Intent): Boolean
}

/**
 * Menu d'un appui long sur un lien ou une image ; `x`, `y` : où le doigt
 * s'est posé, en pixels de la fenêtre (menu contextuel à cet endroit).
 */
data class LinkMenu(val link: String?, val image: String?, val incognito: Boolean, val x: Int? = null, val y: Int? = null)

/**
 * Demande d'autorisation d'une page (caméra, micro, position) ; `canRemember` :
 * la décision peut être mémorisée pour ce site (pas en navigation privée).
 */
class PermissionPrompt(
    val origin: String,
    val what: String,
    val androidPermissions: Array<String>,
    val canRemember: Boolean = false,
    /** Ce qu'il faut savoir avant de répondre. */
    val note: String? = null,
    val onResult: (allow: Boolean, remember: Boolean) -> Unit,
)

/**
 * Identifiants demandés par le serveur `server` (protection HTTP, « htaccess ») ;
 * `realm` : ce que le site en dit ; `refused` : les précédents ne vont pas.
 */
class LoginPrompt(
    val tab: Long,
    val server: String,
    val realm: String,
    val refused: Boolean,
    val secure: Boolean,
    /** Identifiants dont TitanFox se souvient, à confirmer d'un toucher. */
    val saved: HttpLoginSecret? = null,
    /** Propose de s'en souvenir (jamais en navigation privée). */
    val canRemember: Boolean = false,
    val onResult: (user: String, password: String, remember: Boolean) -> Unit,
    val onCancel: () -> Unit,
)

/** Téléchargement à confirmer : nom proposé, puis dossier choisi. */
data class DownloadPrompt(val url: String, val name: String, val referrer: String?, val cookies: String?, val userAgent: String?)

/** Recherche dans la page. */
data class FindState(val query: String = "", val current: Int = 0, val total: Int = 0)

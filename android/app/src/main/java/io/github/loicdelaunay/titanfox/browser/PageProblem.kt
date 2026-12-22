package io.github.loicdelaunay.titanfox.browser

import android.content.SharedPreferences
import android.net.Uri
import android.net.http.SslError
import java.security.MessageDigest
import java.util.concurrent.ConcurrentHashMap

/** Pourquoi une page ne s'affiche pas. */
enum class ProblemKind { INSECURE, CERTIFICATE, OFFLINE, NOT_FOUND, REFUSED, TIMEOUT, OTHER }

/**
 * Page qui ne s'est pas affichée : TitanFox montre la sienne à la place de
 * celle de la WebView. `exception` : ce qu'il faut accepter pour continuer
 * (null : rien à accepter, seulement réessayer).
 */
data class PageProblem(
    val kind: ProblemKind,
    val url: String,
    /** Code de Chromium (« ERR_NAME_NOT_RESOLVED »), montré dans les détails. */
    val code: String = "",
    /** Ce qui ne va pas, en clair (certificat). */
    val detail: String = "",
    val exception: String? = null,
) {
    val host: String get() = Uri.parse(url).host.orEmpty().ifEmpty { url }

    companion object {
        /** Site public en `http://`, sans accord de l'utilisateur ; null : la page peut s'ouvrir. */
        fun insecure(url: String, exceptions: SecurityExceptions, incognito: Boolean): PageProblem? {
            val uri = Uri.parse(url)
            if (!uri.scheme.equals("http", ignoreCase = true)) return null
            val host = uri.host?.lowercase()?.takeIf { it.isNotEmpty() } ?: return null
            // Box, NAS, imprimante, serveur de développement : rarement en HTTPS, et rien ne sort du réseau.
            if (isLocalHost(host)) return null
            val key = "http:$host"
            if (exceptions.allows(key, incognito)) return null
            return PageProblem(ProblemKind.INSECURE, url, exception = key)
        }

        fun certificate(error: SslError): PageProblem {
            val host = Uri.parse(error.url).host.orEmpty().lowercase()
            val detail = when (error.primaryError) {
                SslError.SSL_EXPIRED -> "Son certificat a expiré."
                SslError.SSL_IDMISMATCH -> "Son certificat est au nom d'un autre site."
                SslError.SSL_NOTYETVALID -> "Son certificat n'est pas encore valable. Vérifiez la date du téléphone."
                SslError.SSL_UNTRUSTED -> "Son certificat n'est pas signé par une autorité reconnue, ce qui est courant pour une box ou un serveur personnel."
                else -> "Son certificat n'est pas valable."
            }
            // L'accord vaut pour ce certificat précis : un autre fait revenir l'avertissement.
            val encoded = runCatching { error.certificate.x509Certificate?.encoded }.getOrNull()
            val exception = encoded?.let { bytes ->
                val digest = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
                "cert:$host:$digest"
            }
            return PageProblem(ProblemKind.CERTIFICATE, error.url, "ERR_CERT_INVALID", detail, exception)
        }

        /** Erreur de chargement de la WebView (`description` : « net::ERR_… »). */
        fun network(url: String, description: String): PageProblem {
            val code = description.removePrefix("net::")
            val kind = when (code) {
                "ERR_INTERNET_DISCONNECTED", "ERR_NETWORK_CHANGED", "ERR_NETWORK_IO_SUSPENDED" -> ProblemKind.OFFLINE
                "ERR_NAME_NOT_RESOLVED", "ERR_NAME_RESOLUTION_FAILED", "ERR_DNS_TIMED_OUT" -> ProblemKind.NOT_FOUND
                "ERR_CONNECTION_REFUSED", "ERR_CONNECTION_RESET", "ERR_CONNECTION_CLOSED", "ERR_CONNECTION_FAILED",
                "ERR_ADDRESS_UNREACHABLE", "ERR_EMPTY_RESPONSE",
                -> ProblemKind.REFUSED
                "ERR_TIMED_OUT", "ERR_CONNECTION_TIMED_OUT" -> ProblemKind.TIMEOUT
                else -> ProblemKind.OTHER
            }
            return PageProblem(kind, url, code)
        }
    }
}

/** Adresse du réseau local ou de l'appareil : jamais un site public. */
fun isLocalHost(host: String): Boolean {
    val name = host.lowercase().removeSurrounding("[", "]").trimEnd('.')
    if (name == "localhost" || LOCAL_SUFFIXES.any(name::endsWith)) return true
    if (':' in name) return name == "::1" || name.startsWith("fc") || name.startsWith("fd") || name.startsWith("fe80:")
    val parts = name.split('.')
    // Nom d'appareil sans domaine (« http://nas/ »).
    if (parts.size == 1) return name.isNotEmpty() && name.any(Char::isLetter)
    val ip = parts.map { part -> part.toIntOrNull()?.takeIf { it in 0..255 } ?: return false }
    if (ip.size != 4) return false
    return ip[0] == 10 || ip[0] == 127 || (ip[0] == 192 && ip[1] == 168) || (ip[0] == 172 && ip[1] in 16..31) ||
        (ip[0] == 169 && ip[1] == 254) || (ip[0] == 100 && ip[1] in 64..127)
}

private val LOCAL_SUFFIXES = listOf(".localhost", ".local", ".lan", ".home", ".internal", ".home.arpa")

/**
 * Avertissements de sécurité que l'utilisateur a choisi de passer, par site.
 * Gardés 30 jours sur l'appareil ; en navigation privée, jusqu'à la fermeture
 * des onglets privés, et sans rien reprendre de la navigation classique.
 * Lus depuis les fils réseau de la WebView.
 */
class SecurityExceptions(private val prefs: SharedPreferences? = null, private val now: () -> Long = System::currentTimeMillis) {
    private val kept = ConcurrentHashMap<String, Long>()
    private val private = ConcurrentHashMap.newKeySet<String>()

    init {
        prefs?.all?.forEach { (key, until) -> if (until is Long && until > now()) kept[key] = until }
    }

    fun allows(key: String, incognito: Boolean): Boolean =
        if (incognito) key in private else (kept[key] ?: 0L) > now()

    fun allow(key: String, incognito: Boolean) {
        if (incognito) {
            private.add(key)
            return
        }
        val until = now() + KEEP_MS
        kept[key] = until
        prefs?.edit()?.putLong(key, until)?.apply()
    }

    /** Un certificat refusé d'office a été accepté pour ce site. */
    fun hasCertificate(host: String, incognito: Boolean): Boolean = keys(host, incognito).any { it.startsWith("cert:") }

    fun hasAny(host: String, incognito: Boolean): Boolean = keys(host, incognito).isNotEmpty()

    fun forget(host: String, incognito: Boolean) {
        val keys = keys(host, incognito)
        if (incognito) {
            private.removeAll(keys.toSet())
            return
        }
        keys.forEach(kept::remove)
        prefs?.edit()?.apply { keys.forEach(::remove) }?.apply()
    }

    fun forgetPrivate() = private.clear()

    private fun keys(host: String, incognito: Boolean): List<String> {
        val name = host.lowercase()
        val all = if (incognito) private.toList() else kept.filterValues { it > now() }.keys.toList()
        return all.filter { it == "http:$name" || it.startsWith("cert:$name:") }
    }

    private companion object {
        const val KEEP_MS = 30L * 24 * 3600 * 1000
    }
}

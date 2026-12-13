package io.github.loicdelaunay.titanfox.update

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.pm.PackageInstaller
import android.net.Uri
import android.provider.Settings
import io.github.loicdelaunay.titanfox.BuildConfig
import io.github.loicdelaunay.titanfox.JSON
import io.github.loicdelaunay.titanfox.SettingsStore
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.SerialName

/** Dépôt des versions publiées (Releases GitHub). */
private const val RELEASES = "https://api.github.com/repos/loicdelaunay/TitanBrowser/releases?per_page=15"

/** Nom de l'APK joint aux Releases construites pour Android. */
const val APK_ASSET = "TitanFox-android.apk"

@Serializable
private data class GitHubAsset(val name: String, @SerialName("browser_download_url") val url: String, val size: Long = 0)

@Serializable
private data class GitHubRelease(
    @SerialName("tag_name") val tag: String,
    val body: String? = null,
    val draft: Boolean = false,
    val prerelease: Boolean = false,
    @SerialName("html_url") val page: String = "",
    val assets: List<GitHubAsset> = emptyList(),
)

/** Version disponible. */
data class Release(val version: String, val notes: String, val apkUrl: String, val size: Long, val page: String) {
    /** Premier paragraphe des notes : le résumé montré dans la notification. */
    val summary: String
        get() = notes.lineSequence().map(String::trim).dropWhile { it.isEmpty() || it.startsWith("#") }
            .takeWhile { it.isNotEmpty() && !it.startsWith("#") }.joinToString(" ")
}

/**
 * Mises à jour intégrées, comme sur ordinateur : vérification au démarrage
 * puis toutes les N heures, téléchargement de l'APK de la dernière Release
 * qui en contient un, installation par l'installateur d'Android (qui vérifie
 * que la signature est la même).
 */
class Updater(private val context: Context, private val store: SettingsStore, private val scope: CoroutineScope) {
    sealed interface State {
        data object Idle : State
        data object Checking : State
        data object UpToDate : State
        data class Available(val release: Release) : State
        data class Downloading(val release: Release, val progress: Float) : State
        data class Ready(val release: Release, val file: File) : State
        data class Failed(val message: String) : State
    }

    private val stateFlow = MutableStateFlow<State>(State.Idle)
    val state: StateFlow<State> = stateFlow

    /** Notification de mise à jour à afficher (fermée par « Plus tard »). */
    private val toastFlow = MutableStateFlow<Release?>(null)
    val toast: StateFlow<Release?> = toastFlow

    private val prefs = context.getSharedPreferences("titanfox-update", Context.MODE_PRIVATE)
    private var loop: Job? = null

    val currentVersion: String = BuildConfig.VERSION_NAME.substringBefore('-')

    fun start() {
        loop?.cancel()
        loop = scope.launch {
            while (isActive) {
                if (store.current.updateCheck) check(manual = false)
                delay(store.current.updateHours.coerceIn(1, 24) * 3_600_000L)
            }
        }
    }

    fun check(manual: Boolean = true) {
        if (stateFlow.value is State.Checking || stateFlow.value is State.Downloading) return
        stateFlow.value = State.Checking
        scope.launch {
            val result = withContext(Dispatchers.IO) { runCatching { latest() } }
            result.onSuccess { release ->
                if (release == null) {
                    stateFlow.value = State.UpToDate
                } else {
                    stateFlow.value = State.Available(release)
                    if (manual || prefs.getString("dismissed", null) != release.version) toastFlow.value = release
                    // Téléchargée d'avance : il ne restera qu'à installer.
                    download(release)
                }
            }.onFailure {
                stateFlow.value = if (manual) State.Failed("Vérification impossible : ${it.message}") else State.Idle
            }
        }
    }

    private fun latest(): Release? {
        val connection = (URL(RELEASES).openConnection() as HttpURLConnection).apply {
            setRequestProperty("Accept", "application/vnd.github+json")
            setRequestProperty("User-Agent", "TitanFox-Android")
            connectTimeout = 15_000
            readTimeout = 20_000
        }
        val releases = connection.inputStream.use { JSON.decodeFromString<List<GitHubRelease>>(it.readBytes().decodeToString()) }
        val release = releases.firstOrNull { !it.draft && !it.prerelease && it.assets.any { a -> a.name == APK_ASSET } } ?: return null
        val version = release.tag.removePrefix("v")
        if (compareVersions(version, currentVersion) <= 0) return null
        val asset = release.assets.first { it.name == APK_ASSET }
        return Release(version, release.body.orEmpty(), asset.url, asset.size, release.page)
    }

    private fun download(release: Release) {
        val dir = File(context.cacheDir, "updates").apply { mkdirs() }
        val file = File(dir, "TitanFox-${release.version}.apk")
        if (file.exists() && (release.size == 0L || file.length() == release.size)) {
            stateFlow.value = State.Ready(release, file)
            return
        }
        dir.listFiles()?.forEach { it.delete() }
        stateFlow.value = State.Downloading(release, 0f)
        scope.launch {
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    val tmp = File(dir, file.name + ".part")
                    val connection = (URL(release.apkUrl).openConnection() as HttpURLConnection).apply {
                        setRequestProperty("User-Agent", "TitanFox-Android")
                        connectTimeout = 15_000
                        readTimeout = 30_000
                    }
                    val total = connection.contentLengthLong.takeIf { it > 0 } ?: release.size
                    connection.inputStream.use { input ->
                        tmp.outputStream().use { output ->
                            val buffer = ByteArray(64 * 1024)
                            var done = 0L
                            var last = 0L
                            while (true) {
                                val n = input.read(buffer)
                                if (n < 0) break
                                output.write(buffer, 0, n)
                                done += n
                                if (total > 0 && done - last > 256 * 1024) {
                                    last = done
                                    stateFlow.value = State.Downloading(release, done.toFloat() / total)
                                }
                            }
                        }
                    }
                    tmp.renameTo(file)
                    file
                }
            }
            stateFlow.value = result.fold({ State.Ready(release, it) }, { State.Failed("Téléchargement impossible : ${it.message}") })
        }
    }

    /** Captures d'écran de test : version proposée. */
    internal fun preview(release: Release) {
        toastFlow.value = release
        stateFlow.value = State.Ready(release, File(context.cacheDir, "preview.apk"))
    }

    /** « Plus tard » : la notification ne revient pas pour cette version. */
    fun dismiss() {
        toastFlow.value?.let { prefs.edit().putString("dismissed", it.version).apply() }
        toastFlow.value = null
    }

    fun showToast() {
        when (val s = stateFlow.value) {
            is State.Available -> toastFlow.value = s.release
            is State.Downloading -> toastFlow.value = s.release
            is State.Ready -> toastFlow.value = s.release
            else -> check(manual = true)
        }
    }

    /** Installe l'APK téléchargé (Android demande confirmation). */
    fun install() {
        val ready = stateFlow.value as? State.Ready ?: return
        val packages = context.packageManager
        if (!packages.canRequestPackageInstalls()) {
            // Première fois : autoriser TitanFox à installer ses mises à jour.
            context.startActivity(
                Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:${context.packageName}"))
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK),
            )
            return
        }
        runCatching {
            val installer = packages.packageInstaller
            val params = PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL).apply {
                setAppPackageName(context.packageName)
                setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED)
            }
            val id = installer.createSession(params)
            installer.openSession(id).use { session ->
                session.openWrite("TitanFox.apk", 0, ready.file.length()).use { out ->
                    ready.file.inputStream().use { it.copyTo(out) }
                    session.fsync(out)
                }
                val intent = Intent(context, InstallReceiver::class.java)
                val pending = PendingIntent.getBroadcast(context, id, intent, PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE)
                session.commit(pending.intentSender)
            }
        }.onFailure { stateFlow.value = State.Failed("Installation impossible : ${it.message}") }
    }
}

/** Compare deux versions « 1.2.3 » ; négatif si a < b. */
fun compareVersions(a: String, b: String): Int {
    val pa = a.split('.').map { it.takeWhile(Char::isDigit).toIntOrNull() ?: 0 }
    val pb = b.split('.').map { it.takeWhile(Char::isDigit).toIntOrNull() ?: 0 }
    for (i in 0 until maxOf(pa.size, pb.size)) {
        val d = pa.getOrElse(i) { 0 } - pb.getOrElse(i) { 0 }
        if (d != 0) return d
    }
    return 0
}

/** Réponse de l'installateur : il demande la confirmation de l'utilisateur. */
class InstallReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.getIntExtra(PackageInstaller.EXTRA_STATUS, -1) == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            @Suppress("DEPRECATION")
            val confirm = intent.getParcelableExtra<Intent>(Intent.EXTRA_INTENT) ?: return
            context.startActivity(confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        }
    }
}

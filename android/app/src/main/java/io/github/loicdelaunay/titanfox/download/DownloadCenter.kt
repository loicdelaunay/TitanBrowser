package io.github.loicdelaunay.titanfox.download

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.media.MediaScannerConnection
import android.os.Environment
import android.webkit.MimeTypeMap
import androidx.core.app.NotificationCompat
import androidx.core.content.FileProvider
import io.github.loicdelaunay.titanfox.AppSettings
import io.github.loicdelaunay.titanfox.R
import io.github.loicdelaunay.titanfox.browser.Downloader
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import uniffi.titanfox_core_ffi.DownloadRecord
import uniffi.titanfox_core_ffi.DownloadStatus
import uniffi.titanfox_core_ffi.Downloads

/**
 * Téléchargements : le gestionnaire de l'ordinateur (cœur Rust : HTTP en
 * segments parallèles avec reprise, torrents), un service au premier plan
 * pendant qu'ils tournent, une notification à la fin. Les fichiers vont dans
 * Download/TitanFox (sinon dans le dossier propre à l'application).
 */
class DownloadCenter(private val context: Context, private val scope: CoroutineScope) : Downloader {
    /** Dossier des fichiers téléchargés (celui des réglages). */
    var folder: File = folderFor("titanfox")
        private set

    private val engine: Downloads? = runCatching {
        Downloads(File(context.filesDir, "downloads").apply { mkdirs() }.path, folder.path)
    }.getOrNull()

    private val state = MutableStateFlow<List<DownloadRecord>>(emptyList())
    val downloads: StateFlow<List<DownloadRecord>> = state

    /** Messages pour l'interface (« Téléchargement de … »). */
    val messages = MutableSharedFlow<String>(extraBufferCapacity = 8)

    /** Téléchargements déjà vus terminés (pour ne notifier qu'une fois). */
    private val finished = mutableSetOf<ULong>()
    private var watching = false

    init {
        createChannel()
        // Téléchargements repris au lancement (en cours la dernière fois).
        scope.launch {
            val list = refresh()
            list.filter { it.status is DownloadStatus.Completed || it.status is DownloadStatus.Seeding }.forEach { finished += it.id }
            if (list.any { it.active }) watch()
        }
    }

    fun apply(settings: AppSettings) {
        val chosen = folderFor(settings.downloadFolder)
        if (chosen != folder) {
            folder = chosen
            engine?.setDefaultDir(chosen.path)
        }
        engine?.setMaxSegments(settings.downloadSegments.coerceIn(1, 16).toUByte())
        engine?.setMaxConcurrent(settings.downloadConcurrent.coerceIn(1, 10).toUInt())
    }

    override fun http(url: String, referrer: String?, cookies: String?, userAgent: String?, filename: String?, dir: String?) {
        val engine = engine ?: return
        scope.launch {
            withContext(Dispatchers.IO) { engine.addHttp(url, referrer, cookies, userAgent, filename, dir) }
            messages.tryEmit("Téléchargement de « ${filename ?: url.substringAfterLast('/').substringBefore('?').ifBlank { url }} »…")
            watch()
        }
    }

    override fun torrent(source: String) {
        val engine = engine ?: return
        scope.launch {
            withContext(Dispatchers.IO) { engine.addTorrent(source) }
            messages.tryEmit("Torrent ajouté aux téléchargements.")
            watch()
        }
    }

    fun pause(id: ULong) = act { it.pause(id) }
    fun resume(id: ULong) = act { it.resume(id) }.also { watch() }
    fun retry(id: ULong) = act { it.retry(id) }.also { watch() }
    fun cancel(id: ULong, deleteFiles: Boolean) = act { it.cancel(id, deleteFiles) }
    fun clearFinished() = act { it.clearFinished() }

    private fun act(call: (Downloads) -> Unit) {
        val engine = engine ?: return
        scope.launch {
            withContext(Dispatchers.IO) { call(engine) }
            refresh()
        }
    }

    private suspend fun refresh(): List<DownloadRecord> {
        val list = withContext(Dispatchers.IO) { engine?.list().orEmpty() }.sortedByDescending { it.createdAt }
        state.value = list
        list.filter { (it.status is DownloadStatus.Completed || it.status is DownloadStatus.Seeding) && finished.add(it.id) }.forEach(::onFinished)
        return list
    }

    /** Suit les téléchargements tant qu'il y en a en cours, avec le service au premier plan. */
    private fun watch() {
        if (watching) return
        watching = true
        DownloadService.start(context)
        scope.launch {
            try {
                while (true) {
                    val list = refresh()
                    val active = list.filter { it.active }
                    DownloadService.update(context, active)
                    if (active.isEmpty()) break
                    delay(1_000)
                }
            } finally {
                watching = false
                DownloadService.stop(context)
            }
        }
    }

    /** Fichier terminé : visible dans Fichiers, et une notification qui l'ouvre. */
    private fun onFinished(record: DownloadRecord) {
        val file = File(record.path)
        if (file.isFile) MediaScannerConnection.scanFile(context, arrayOf(file.path), null, null)
        messages.tryEmit("« ${record.name} » téléchargé.")
        val open = openIntent(record) ?: return
        val pending = PendingIntent.getActivity(context, record.id.toInt(), open, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        val notification = NotificationCompat.Builder(context, CHANNEL)
            .setSmallIcon(R.drawable.ic_download)
            .setContentTitle(record.name)
            .setContentText("Téléchargement terminé")
            .setContentIntent(pending)
            .setAutoCancel(true)
            .build()
        runCatching { context.getSystemService(NotificationManager::class.java).notify(DONE_BASE + record.id.toInt(), notification) }
    }

    /** Ouvre un fichier téléchargé avec l'application qui sait le lire (null : rien à ouvrir). */
    fun openIntent(record: DownloadRecord): Intent? {
        val file = File(record.path)
        if (!file.isFile) return null
        val uri = runCatching { FileProvider.getUriForFile(context, "${context.packageName}.files", file) }.getOrNull() ?: return null
        val mime = MimeTypeMap.getSingleton().getMimeTypeFromExtension(file.extension.lowercase()) ?: "*/*"
        return Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
    }

    fun shutdown() {
        engine?.shutdown()
    }

    private fun createChannel() {
        val channel = NotificationChannel(CHANNEL, "Téléchargements", NotificationManager.IMPORTANCE_LOW)
        context.getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
    }

    /**
     * Dossier d'un choix des réglages : « titanfox » (Téléchargements/TitanFox),
     * « download » (Téléchargements) ou « documents » ; sinon, ou si Android
     * n'y laisse pas écrire, le dossier propre à l'application.
     */
    fun folderFor(choice: String): File = publicFolder(choice)
        ?: File(context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS), "TitanFox").apply { mkdirs() }

    /** Dossier public, si l'application peut y écrire (Android 11 et plus). */
    private fun publicFolder(choice: String): File? = runCatching {
        val dir = when (choice) {
            "download" -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
            "documents" -> Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOCUMENTS)
            else -> File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "TitanFox")
        }
        dir.mkdirs()
        // Vérifie qu'on peut vraiment y créer un fichier.
        val probe = File(dir, ".titanfox")
        probe.writeText("")
        probe.delete()
        dir
    }.getOrNull()

    companion object {
        /** Dossiers proposés (réglages et « demander où enregistrer »). */
        val FOLDERS = listOf("titanfox" to "Téléchargements/TitanFox", "download" to "Téléchargements", "documents" to "Documents")
        const val CHANNEL = "downloads"
        private const val DONE_BASE = 10_000
    }
}

/** En cours ou en attente (les torrents partagés après la fin ne comptent pas). */
val DownloadRecord.active: Boolean
    get() = status is DownloadStatus.Running || status is DownloadStatus.Queued

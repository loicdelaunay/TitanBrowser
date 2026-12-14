package io.github.loicdelaunay.titanfox.download

import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import androidx.core.app.NotificationCompat
import io.github.loicdelaunay.titanfox.MainActivity
import io.github.loicdelaunay.titanfox.R
import uniffi.titanfox_core_ffi.DownloadRecord

/**
 * Service au premier plan pendant les téléchargements : Android garde
 * l'application en vie, la notification montre l'avancement.
 */
class DownloadService : Service() {
    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        runCatching {
            startForeground(NOTIFICATION, progress(this, emptyList()), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        }.onFailure { stopSelf() }
        return START_NOT_STICKY
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        // Android limite la durée des services de synchronisation : on s'arrête,
        // les téléchargements reprendront au prochain lancement.
        stopSelf()
    }

    companion object {
        private const val NOTIFICATION = 9_001

        fun start(context: Context) {
            // Refusé si l'application est en arrière-plan : les téléchargements continuent tant qu'elle vit.
            runCatching { context.startForegroundService(Intent(context, DownloadService::class.java)) }
        }

        fun stop(context: Context) {
            runCatching { context.stopService(Intent(context, DownloadService::class.java)) }
        }

        fun update(context: Context, active: List<DownloadRecord>) {
            if (active.isEmpty()) return
            runCatching { context.getSystemService(NotificationManager::class.java).notify(NOTIFICATION, progress(context, active)) }
        }

        private fun progress(context: Context, active: List<DownloadRecord>): Notification {
            val total = active.sumOf { it.total?.toLong() ?: 0L }
            val received = active.sumOf { it.received.toLong() }
            val known = active.isNotEmpty() && active.all { it.total != null }
            val title = when (active.size) {
                0 -> "Téléchargements"
                1 -> active.first().name
                else -> "${active.size} téléchargements en cours"
            }
            val open = PendingIntent.getActivity(
                context, 0,
                Intent(context, MainActivity::class.java).setAction(MainActivity.ACTION_SHOW_DOWNLOADS),
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            return NotificationCompat.Builder(context, DownloadCenter.CHANNEL)
                .setSmallIcon(R.drawable.ic_download)
                .setContentTitle(title)
                .setContentText(if (known && total > 0) "${received * 100 / total} %" else "En cours…")
                .setProgress(100, if (known && total > 0) (received * 100 / total).toInt() else 0, !known)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setContentIntent(open)
                .build()
        }
    }
}

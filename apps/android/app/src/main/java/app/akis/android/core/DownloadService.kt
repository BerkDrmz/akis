package app.akis.android.core

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import app.akis.android.MainActivity
import app.akis.android.R
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch

/**
 * Q01: İndirme sürerken çalışan ön plan hizmeti (`dataSync`).
 *
 * Android uygulama arka plana geçip önbelleğe alınınca sürecin ağını keser ve süreci dondurur;
 * bu hizmet bir indirme sürdükçe süreci ön planda tutar ve ilerlemeyi bildirimde gösterir.
 * Süren indirme kalmayınca kendini kapatır. Zamanlanmış kuyruk tam alarmla başladığı için
 * arka plandan da başlatılabilir.
 */
class DownloadService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val repo = AkisRepository.get(this)
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
        } else {
            0
        }
        ServiceCompat.startForeground(this, NOTIFICATION_ID, build(repo.state.value), type)
        scope.coroutineContext[kotlinx.coroutines.Job]?.children?.forEach { it.cancel() }
        scope.launch {
            repo.state
                .map { s -> s.downloads.filter { it.status == DownloadStatus.RUNNING }.map { Triple(it.id, it.downloadedBytes, it.totalBytes) } }
                .distinctUntilChanged()
                .collect { running ->
                    if (running.isEmpty()) {
                        ServiceCompat.stopForeground(this@DownloadService, ServiceCompat.STOP_FOREGROUND_REMOVE)
                        stopSelf()
                    } else {
                        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
                        nm.notify(NOTIFICATION_ID, build(repo.state.value))
                    }
                }
        }
        return START_NOT_STICKY
    }

    /** Android 15: `dataSync` hizmetinin günlük süresi dolunca. */
    override fun onTimeout(startId: Int, fgsType: Int) {
        stopSelf()
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun build(state: AppState): Notification {
        ensureChannel(this)
        val running = state.downloads.filter { it.status == DownloadStatus.RUNNING }
        val waiting = state.downloads.count { it.status == DownloadStatus.QUEUED }
        val done = running.sumOf { it.downloadedBytes }
        val totals = running.map { it.totalBytes }
        val total = if (totals.isNotEmpty() && totals.all { it != null && it > 0 }) totals.sumOf { it!! } else null
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val title = if (running.size == 1) running.first().name else getString(R.string.running_count, running.size)
        return NotificationCompat.Builder(this, CHANNEL_PROGRESS)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle(title)
            .setContentText(if (waiting > 0) getString(R.string.waiting_count, waiting) else null)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
            .setContentIntent(open)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .apply {
                if (total != null) {
                    setProgress(1000, ((done * 1000) / total).toInt().coerceIn(0, 1000), false)
                } else {
                    setProgress(0, 0, true)
                }
            }
            .build()
    }

    companion object {
        const val CHANNEL_PROGRESS = "akis_progress"
        private const val NOTIFICATION_ID = 7001

        fun ensureChannel(context: Context) {
            val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_PROGRESS, context.getString(R.string.channel_progress), NotificationManager.IMPORTANCE_LOW),
            )
        }

        /** Süren indirme varken çağrılır; Android izin vermezse (arka plandan başlatma yasağı) sessizce geçer. */
        fun start(context: Context) {
            runCatching {
                ContextCompat.startForegroundService(context, Intent(context, DownloadService::class.java))
            }
        }
    }
}

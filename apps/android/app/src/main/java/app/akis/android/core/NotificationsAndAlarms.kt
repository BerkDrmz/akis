package app.akis.android.core

import android.app.AlarmManager
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.provider.Settings
import androidx.core.app.NotificationCompat
import app.akis.android.R
import java.util.Calendar

/** Q01: Biten ve başarısız indirmeler için Android bildirim kanalları. */
object NotificationHelper {
    const val CHANNEL_DONE = "akis_done"
    const val CHANNEL_FAILED = "akis_failed"

    fun ensureChannels(context: Context) {
        val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL_DONE, context.getString(R.string.channel_done), NotificationManager.IMPORTANCE_DEFAULT),
        )
        nm.createNotificationChannel(
            NotificationChannel(CHANNEL_FAILED, context.getString(R.string.channel_failed), NotificationManager.IMPORTANCE_HIGH),
        )
    }

    fun notifyDownloadFinished(context: Context, item: DownloadItem) {
        ensureChannels(context)
        val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val notif = NotificationCompat.Builder(context, CHANNEL_DONE)
            .setSmallIcon(android.R.drawable.stat_sys_download_done)
            .setContentTitle(item.name)
            .setContentText(context.getString(R.string.download_complete))
            .setAutoCancel(true)
            .build()
        nm.notify(item.id.toInt(), notif)
    }

    fun notifyDownloadFailed(context: Context, item: DownloadItem) {
        ensureChannels(context)
        val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val notif = NotificationCompat.Builder(context, CHANNEL_FAILED)
            .setSmallIcon(android.R.drawable.stat_notify_error)
            .setContentTitle(item.name)
            .setContentText(item.errorMessage ?: context.getString(R.string.download_failed))
            .setAutoCancel(true)
            .build()
        nm.notify(item.id.toInt(), notif)
    }
}

/** Q01: Kuyruk zamanlaması için sistem tam alarm izni ve kurulumu (`SCHEDULE_EXACT_ALARM`). */
object QueueAlarmScheduler {
    fun canScheduleExact(context: Context): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.S) return true
        val am = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
        return am.canScheduleExactAlarms()
    }

    fun exactAlarmSettingsIntent(context: Context): Intent =
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            Intent(Settings.ACTION_REQUEST_SCHEDULE_EXACT_ALARM).apply {
                data = Uri.parse("package:${context.packageName}")
            }
        } else {
            Intent(Settings.ACTION_SETTINGS)
        }

    fun scheduleQueue(context: Context, queueId: Long, hour: Int, minute: Int): Boolean {
        if (!canScheduleExact(context)) return false
        val am = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
        val pi = pendingIntent(context, queueId)
        val cal = Calendar.getInstance().apply {
            set(Calendar.HOUR_OF_DAY, hour)
            set(Calendar.MINUTE, minute)
            set(Calendar.SECOND, 0)
            if (timeInMillis <= System.currentTimeMillis()) add(Calendar.DAY_OF_YEAR, 1)
        }
        am.setExactAndAllowWhileIdle(AlarmManager.RTC_WAKEUP, cal.timeInMillis, pi)
        return true
    }

    fun cancelQueue(context: Context, queueId: Long) {
        val am = context.getSystemService(Context.ALARM_SERVICE) as AlarmManager
        am.cancel(pendingIntent(context, queueId))
    }

    private fun pendingIntent(context: Context, queueId: Long): PendingIntent {
        val intent = Intent(context, QueueAlarmReceiver::class.java).putExtra("queue_id", queueId)
        return PendingIntent.getBroadcast(
            context,
            queueId.toInt(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }
}

/** Zamanı gelen kuyruğu başlatır ve ertesi gün için yeniden kurar. */
class QueueAlarmReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val queueId = intent.getLongExtra("queue_id", -1L)
        val repo = AkisRepository.get(context)
        val queue = repo.state.value.queues.firstOrNull { it.id == queueId } ?: return
        val h = queue.scheduledHour
        val m = queue.scheduledMinute
        if (h == null || m == null) return
        repo.startQueue(queueId)
        QueueAlarmScheduler.scheduleQueue(context, queueId, h, m)
        NotificationHelper.ensureChannels(context)
        val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        val n = NotificationCompat.Builder(context, NotificationHelper.CHANNEL_DONE)
            .setSmallIcon(android.R.drawable.stat_sys_download)
            .setContentTitle(context.getString(R.string.app_name))
            .setContentText(context.getString(R.string.queue_started, queue.displayName(context)))
            .setAutoCancel(true)
            .build()
        nm.notify(9000 + queueId.toInt(), n)
    }
}

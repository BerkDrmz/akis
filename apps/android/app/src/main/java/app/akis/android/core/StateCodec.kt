package app.akis.android.core

import org.json.JSONArray
import org.json.JSONObject

/**
 * Q01: İndirme listesi ve kuyrukların JSON biçimi (`files/akis-state.json`).
 * Oturum açma bilgileri ve anlık hız yazılmaz. Bilinmeyen durum adı ya da bozuk alan öğeyi
 * atlatmaz, güvenli bir değere düşer; dosyanın tamamı bozuksa boş durumla açılır.
 */
object StateCodec {
    const val VERSION = 1

    fun encode(state: AppState): String {
        val root = JSONObject()
        root.put("version", VERSION)
        root.put("queues", JSONArray().apply {
            for (q in state.queues) {
                put(JSONObject().apply {
                    put("id", q.id)
                    put("name", q.name)
                    put("maxConcurrent", q.maxConcurrent)
                    put("running", q.running)
                    q.scheduledHour?.let { put("scheduledHour", it) }
                    q.scheduledMinute?.let { put("scheduledMinute", it) }
                })
            }
        })
        root.put("downloads", JSONArray().apply {
            for (d in state.downloads) {
                put(JSONObject().apply {
                    put("id", d.id)
                    put("url", d.url)
                    put("name", d.name)
                    put("status", d.status.name)
                    put("downloadedBytes", d.downloadedBytes)
                    d.totalBytes?.let { put("totalBytes", it) }
                    put("queueId", d.queueId)
                    put("isPrivate", d.isPrivate)
                    d.localPath?.let { put("localPath", it) }
                    d.contentUri?.let { put("contentUri", it) }
                    d.validator?.let { put("validator", it) }
                    d.errorMessage?.let { put("errorMessage", it) }
                    put("createdAtMillis", d.createdAtMillis)
                })
            }
        })
        return root.toString()
    }

    fun decode(text: String): AppState {
        val root = runCatching { JSONObject(text) }.getOrNull() ?: return AppState()
        val queues = mutableListOf<QueueItem>()
        root.optJSONArray("queues")?.let { arr ->
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                val id = o.optLong("id", -1L)
                if (id <= 0L || queues.any { it.id == id }) continue
                queues += QueueItem(
                    id = id,
                    name = if (id == QueueEngine.MAIN_QUEUE_ID) "" else o.optString("name", "").ifBlank { "#$id" },
                    maxConcurrent = o.optInt("maxConcurrent", 2).coerceIn(1, QueueEngine.MAX_CONCURRENT_LIMIT),
                    running = o.optBoolean("running", false),
                    scheduledHour = o.optIntOrNull("scheduledHour")?.takeIf { it in 0..23 },
                    scheduledMinute = o.optIntOrNull("scheduledMinute")?.takeIf { it in 0..59 },
                )
            }
        }
        val downloads = mutableListOf<DownloadItem>()
        root.optJSONArray("downloads")?.let { arr ->
            for (i in 0 until arr.length()) {
                val o = arr.optJSONObject(i) ?: continue
                val id = o.optLong("id", -1L)
                val url = o.optString("url", "")
                if (id <= 0L || url.isBlank() || downloads.any { it.id == id }) continue
                val status = runCatching { DownloadStatus.valueOf(o.optString("status")) }
                    .getOrDefault(DownloadStatus.PAUSED)
                downloads += DownloadItem(
                    id = id,
                    url = url,
                    name = o.optString("name", "").ifBlank { "indirme-$id" },
                    status = status,
                    downloadedBytes = o.optLong("downloadedBytes", 0L).coerceAtLeast(0L),
                    totalBytes = o.optLongOrNull("totalBytes"),
                    queueId = o.optLong("queueId", QueueEngine.MAIN_QUEUE_ID),
                    isPrivate = o.optBoolean("isPrivate", false),
                    localPath = o.optStringOrNull("localPath"),
                    contentUri = o.optStringOrNull("contentUri")?.takeIf { it.startsWith("content://") },
                    validator = o.optStringOrNull("validator"),
                    errorMessage = o.optStringOrNull("errorMessage"),
                    createdAtMillis = o.optLong("createdAtMillis", 0L),
                )
            }
        }
        return AppState(downloads, queues)
    }

    private fun JSONObject.optIntOrNull(key: String): Int? = if (has(key) && !isNull(key)) optInt(key) else null
    private fun JSONObject.optLongOrNull(key: String): Long? = if (has(key) && !isNull(key)) optLong(key) else null
    private fun JSONObject.optStringOrNull(key: String): String? =
        if (has(key) && !isNull(key)) optString(key) else null
}

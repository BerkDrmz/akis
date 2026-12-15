package app.akis.android.core

/** Q01: İndirme listesi ve kuyrukların kalıcı durumu. */
data class AppState(
    val downloads: List<DownloadItem> = emptyList(),
    val queues: List<QueueItem> = emptyList(),
)

/**
 * Q01: Kuyruk kuralları (Android çerçevesine bağlı değil; birim testlerle sınanır).
 *
 * - Çalışan bir kuyruk, sıradaki (`QUEUED`) öğelerini eklenme sırasıyla, aynı anda en çok
 *   `maxConcurrent` indirme olacak şekilde başlatır.
 * - Sırada ve sürende öğesi kalmayan kuyruk kendiliğinden durur (masaüstündeki gibi).
 * - Uygulama kapanınca yarıda kalan indirmeler bir sonraki açılışta: kuyruğu çalışıyorsa sıraya
 *   döner, değilse duraklatılmış görünür. Henüz kaldığı yerden devam yok; baştan indirilir.
 */
object QueueEngine {
    const val MAIN_QUEUE_ID = 1L
    const val MAX_CONCURRENT_LIMIT = 10

    /** Şimdi başlatılması gereken öğelerin kimlikleri, başlatılma sırasıyla. */
    fun toStart(state: AppState): List<Long> {
        val out = mutableListOf<Long>()
        for (q in state.queues) {
            if (!q.running) continue
            val inQueue = state.downloads.filter { it.queueId == q.id }
            val running = inQueue.count { it.status == DownloadStatus.RUNNING }
            val free = q.maxConcurrent.coerceIn(1, MAX_CONCURRENT_LIMIT) - running
            if (free <= 0) continue
            inQueue
                .filter { it.status == DownloadStatus.QUEUED }
                .sortedWith(compareBy({ it.createdAtMillis }, { it.id }))
                .take(free)
                .forEach { out += it.id }
        }
        return out
    }

    /** Sırada ya da sürende öğesi kalmayan çalışan kuyrukları durdurur. */
    fun stopFinishedQueues(state: AppState): AppState {
        val busy = state.downloads
            .filter { it.status == DownloadStatus.QUEUED || it.status == DownloadStatus.RUNNING }
            .map { it.queueId }
            .toSet()
        val queues = state.queues.map { if (it.running && it.id !in busy) it.copy(running = false) else it }
        return if (queues == state.queues) state else state.copy(queues = queues)
    }

    /** Açılışta: yarıda kalan indirmeler ve var olmayan kuyruğa bağlı öğeler. */
    fun recoverAfterRestart(state: AppState): AppState {
        // Ana kuyruğun adı kaydedilmez (boş); arayüz cihazın dilinde gösterir.
        val queues = when {
            state.queues.isEmpty() -> listOf(QueueItem(MAIN_QUEUE_ID, "", maxConcurrent = 3))
            state.queues.none { it.id == MAIN_QUEUE_ID } -> listOf(QueueItem(MAIN_QUEUE_ID, "", maxConcurrent = 3)) + state.queues
            else -> state.queues
        }
        val running = queues.filter { it.running }.map { it.id }.toSet()
        val known = queues.map { it.id }.toSet()
        val downloads = state.downloads.map { d ->
            val q = if (d.queueId in known) d.queueId else MAIN_QUEUE_ID
            val st = if (d.status == DownloadStatus.RUNNING) {
                if (q in running) DownloadStatus.QUEUED else DownloadStatus.PAUSED
            } else {
                d.status
            }
            if (q == d.queueId && st == d.status && d.speedBps == 0L) d
            else d.copy(queueId = q, status = st, speedBps = 0L)
        }
        return stopFinishedQueues(AppState(downloads, queues))
    }

    /** Kuyruk silinince öğeleri ana kuyruğa taşır; ana kuyruk silinemez. */
    fun deleteQueue(state: AppState, queueId: Long): AppState {
        if (queueId == MAIN_QUEUE_ID) return state
        return state.copy(
            queues = state.queues.filterNot { it.id == queueId },
            downloads = state.downloads.map { if (it.queueId == queueId) it.copy(queueId = MAIN_QUEUE_ID) else it },
        )
    }

    fun nextDownloadId(state: AppState): Long = (state.downloads.maxOfOrNull { it.id } ?: 0L) + 1L

    fun nextQueueId(state: AppState): Long = (state.queues.maxOfOrNull { it.id } ?: MAIN_QUEUE_ID) + 1L

    /** URL'den dosya adı; boşsa `indirme-<kimlik>`. Dosya sisteminde sorun çıkaran karakterler `_` olur. */
    fun inferName(url: String, custom: String, id: Long): String {
        val raw = custom.trim().ifEmpty {
            val path = url.trim().substringAfter("://").substringAfter('/', "")
            val last = path.substringBefore('#').substringBefore('?').trimEnd('/').substringAfterLast('/')
            runCatching { java.net.URLDecoder.decode(last.replace("+", "%2B"), "UTF-8") }.getOrDefault(last)
        }
        return raw.replace(Regex("[\\\\/:*?\"<>|\\u0000-\\u001f]"), "_").trim()
            .takeUnless { it.isBlank() || it.all { c -> c == '.' } } ?: "indirme-$id"
    }
}

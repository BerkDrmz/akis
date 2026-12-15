package app.akis.android.core

import android.content.Context
import android.util.AtomicFile
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.FileOutputStream

/**
 * Q01: Uygulama süreci boyunca yaşayan indirme listesi, kuyruklar ve indirme işleri.
 *
 * Durum `files/akis-state.json` dosyasına her değişiklikte (ilerleme sayaçları hariç) atomik
 * olarak yazılır; ekran döndürülse ya da uygulama kapatılıp açılsa da liste ve kuyruklar kalır.
 * İndirmeler ekranın değil sürecin ömrüne bağlıdır; bir şey inerken [DownloadService] süreci ön
 * planda tutar. Yarım dosya [DownloadTargets]'ta kalır ve `Range` + `If-Range` ile kaldığı yerden
 * sürer (duraklatma, hata, uygulamanın kapanması); sunucu desteklemiyorsa baştan iner.
 */
class AkisRepository private constructor(context: Context) {
    private val app = context.applicationContext
    private val store = AtomicFile(File(app.filesDir, STATE_FILE))
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @OptIn(ExperimentalCoroutinesApi::class)
    private val saver = Dispatchers.IO.limitedParallelism(1)
    private val lock = Any()
    private val jobs = HashMap<Long, Job>()

    /** 401 sonrası girilen oturum bilgisi; yalnızca bellekte, diske yazılmaz. */
    private val authHeaders = HashMap<Long, String>()
    private val http = OkHttpClient()
    val targets = DownloadTargets(app)

    private val _state = MutableStateFlow(load())
    val state: StateFlow<AppState> = _state.asStateFlow()

    private val _authNeeded = MutableSharedFlow<Long>(extraBufferCapacity = 8)

    /** 401 dönen indirmenin kimliği; arayüz oturum açma penceresini gösterir. */
    val authNeeded: SharedFlow<Long> = _authNeeded.asSharedFlow()

    init {
        // İlerleme sayaçları diske her an yazılmaz; yarım dosyaların gerçek boyu okunur.
        _state.value = _state.value.copy(downloads = _state.value.downloads.map { d ->
            if (d.status == DownloadStatus.DONE || (d.contentUri == null && d.localPath == null)) {
                d
            } else {
                val size = targets.size(d)
                if (size >= 0 && size != d.downloadedBytes) d.copy(downloadedBytes = size) else d
            }
        })
        // Bir önceki oturumda çalışan kuyruklar kaldığı yerden sürer; zamanlamalar yeniden kurulur.
        mutate { it }
        for (q in _state.value.queues) {
            val h = q.scheduledHour
            val m = q.scheduledMinute
            if (h != null && m != null) QueueAlarmScheduler.scheduleQueue(app, q.id, h, m)
        }
    }

    // ---- İndirmeler ----

    /** Yeni indirme ekler; `startNow` değilse kuyruğun sırasına girer. Eklenen öğeyi döndürür. */
    fun add(url: String, customName: String, queueId: Long, isPrivate: Boolean, startNow: Boolean): DownloadItem {
        var added: DownloadItem? = null
        mutate { s ->
            val id = QueueEngine.nextDownloadId(s)
            val q = if (s.queues.any { it.id == queueId }) queueId else QueueEngine.MAIN_QUEUE_ID
            val item = DownloadItem(
                id = id,
                url = url.trim(),
                name = QueueEngine.inferName(url, customName, id),
                status = if (startNow) DownloadStatus.RUNNING else DownloadStatus.QUEUED,
                queueId = q,
                isPrivate = isPrivate,
            )
            added = item
            s.copy(downloads = listOf(item) + s.downloads)
        }
        val item = added!!
        if (startNow) launchJob(item.id)
        return item
    }

    /** Duraklatılmış, hatalı ya da sıradaki öğeyi hemen başlatır (kuyruk sınırını beklemeden). */
    fun start(id: Long, basicAuthHeader: String? = null) {
        if (basicAuthHeader != null) synchronized(lock) { authHeaders[id] = basicAuthHeader }
        var ok = false
        mutate { s ->
            s.copy(downloads = s.downloads.map {
                if (it.id == id && it.status != DownloadStatus.RUNNING && it.status != DownloadStatus.DONE) {
                    ok = true
                    it.copy(status = DownloadStatus.RUNNING, errorMessage = null)
                } else {
                    it
                }
            })
        }
        if (ok) launchJob(id)
    }

    fun pause(id: Long) {
        cancelJob(id)
        mutate { s ->
            s.copy(downloads = s.downloads.map {
                if (it.id == id && (it.status == DownloadStatus.RUNNING || it.status == DownloadStatus.QUEUED)) {
                    it.copy(status = DownloadStatus.PAUSED, speedBps = 0L)
                } else {
                    it
                }
            })
        }
    }

    /** Listeden kaldırır; bitmemiş indirmenin yarım dosyasını siler. Kaldırılanları döndürür (geri al için). */
    fun remove(ids: Set<Long>): List<DownloadItem> {
        ids.forEach(::cancelJob)
        var removed = emptyList<DownloadItem>()
        mutate { s ->
            removed = s.downloads.filter { it.id in ids }
            s.copy(downloads = s.downloads.filterNot { it.id in ids })
        }
        for (d in removed) {
            if (d.status != DownloadStatus.DONE) targets.delete(d)
        }
        return removed
    }

    /** "Geri al": kaldırılan öğeleri duraklatılmış olarak geri koyar. */
    fun restore(items: List<DownloadItem>) {
        mutate { s ->
            val have = s.downloads.map { it.id }.toSet()
            val back = items.filter { it.id !in have }.map {
                when {
                    it.status == DownloadStatus.DONE -> it
                    // Yarım dosyası kaldırılırken silindi; yeniden başlatılınca yeni hedef açılır.
                    else -> it.copy(
                        status = if (it.status == DownloadStatus.RUNNING || it.status == DownloadStatus.QUEUED) DownloadStatus.PAUSED else it.status,
                        downloadedBytes = 0L,
                        speedBps = 0L,
                        localPath = null,
                        contentUri = null,
                        validator = null,
                    )
                }
            }
            s.copy(downloads = (back + s.downloads).sortedByDescending { it.createdAtMillis })
        }
    }

    // ---- Kuyruklar ----

    fun startQueue(queueId: Long) {
        mutate { s ->
            s.copy(
                queues = s.queues.map { if (it.id == queueId) it.copy(running = true) else it },
                // Hatalı ve duraklatılmış öğeler kuyrukla birlikte yeniden sıraya girer.
                downloads = s.downloads.map {
                    if (it.queueId == queueId && (it.status == DownloadStatus.PAUSED || it.status == DownloadStatus.FAILED)) {
                        it.copy(status = DownloadStatus.QUEUED, errorMessage = null)
                    } else {
                        it
                    }
                },
            )
        }
    }

    /** Kuyruğu durdurur; süren indirmeleri sıraya geri koyar. */
    fun stopQueue(queueId: Long) {
        val running = _state.value.downloads.filter { it.queueId == queueId && it.status == DownloadStatus.RUNNING }
        running.forEach { cancelJob(it.id) }
        mutate { s ->
            s.copy(
                queues = s.queues.map { if (it.id == queueId) it.copy(running = false) else it },
                downloads = s.downloads.map {
                    if (it.queueId == queueId && it.status == DownloadStatus.RUNNING) {
                        it.copy(status = DownloadStatus.QUEUED, speedBps = 0L)
                    } else {
                        it
                    }
                },
            )
        }
    }

    fun addQueue(name: String) {
        val clean = name.trim()
        if (clean.isEmpty()) return
        mutate { s -> s.copy(queues = s.queues + QueueItem(QueueEngine.nextQueueId(s), clean, maxConcurrent = 2)) }
    }

    fun deleteQueue(queueId: Long) {
        if (queueId == QueueEngine.MAIN_QUEUE_ID) return
        stopQueue(queueId)
        QueueAlarmScheduler.cancelQueue(app, queueId)
        mutate { s -> QueueEngine.deleteQueue(s, queueId) }
    }

    fun setMaxConcurrent(queueId: Long, n: Int) {
        val v = n.coerceIn(1, QueueEngine.MAX_CONCURRENT_LIMIT)
        mutate { s -> s.copy(queues = s.queues.map { if (it.id == queueId) it.copy(maxConcurrent = v) else it }) }
    }

    /** Günlük başlama saatini kurar; tam alarm izni yoksa `false`. */
    fun setSchedule(queueId: Long, hour: Int, minute: Int): Boolean {
        if (!QueueAlarmScheduler.scheduleQueue(app, queueId, hour, minute)) return false
        mutate { s ->
            s.copy(queues = s.queues.map {
                if (it.id == queueId) it.copy(scheduledHour = hour, scheduledMinute = minute) else it
            })
        }
        return true
    }

    fun clearSchedule(queueId: Long) {
        QueueAlarmScheduler.cancelQueue(app, queueId)
        mutate { s ->
            s.copy(queues = s.queues.map {
                if (it.id == queueId) it.copy(scheduledHour = null, scheduledMinute = null) else it
            })
        }
    }

    // ---- İç işler ----

    /**
     * Durumu değiştirir, çalışan kuyrukların sıradaki öğelerini başlatır, işi bitmiş kuyrukları
     * durdurur ve dosyaya yazar.
     */
    private fun mutate(persist: Boolean = true, f: (AppState) -> AppState) {
        val toLaunch: List<Long>
        synchronized(lock) {
            var s = f(_state.value)
            toLaunch = QueueEngine.toStart(s)
            if (toLaunch.isNotEmpty()) {
                val set = toLaunch.toSet()
                s = s.copy(downloads = s.downloads.map {
                    if (it.id in set) it.copy(status = DownloadStatus.RUNNING, errorMessage = null) else it
                })
            }
            s = QueueEngine.stopFinishedQueues(s)
            _state.value = s
        }
        toLaunch.forEach(::launchJob)
        if (persist) save()
    }

    private fun save() {
        scope.launch(saver) {
            val text = StateCodec.encode(_state.value)
            val out: FileOutputStream = runCatching { store.startWrite() }.getOrNull() ?: return@launch
            try {
                out.write(text.toByteArray(Charsets.UTF_8))
                store.finishWrite(out)
            } catch (e: Exception) {
                store.failWrite(out)
            }
        }
    }

    private fun load(): AppState {
        val text = runCatching { String(store.readFully(), Charsets.UTF_8) }.getOrNull()
        val decoded = text?.let(StateCodec::decode) ?: AppState()
        return QueueEngine.recoverAfterRestart(decoded)
    }

    private fun item(id: Long): DownloadItem? = _state.value.downloads.firstOrNull { it.id == id }

    private fun cancelJob(id: Long) {
        val j = synchronized(lock) { jobs.remove(id) }
        j?.cancel()
    }

    private fun launchJob(id: Long) {
        val job = scope.launch(start = CoroutineStart.LAZY) {
            val start = item(id) ?: return@launch
            val result = try {
                transfer(start)
            } catch (e: CancellationException) {
                throw e
            } catch (e: Exception) {
                (item(id) ?: start).copy(status = DownloadStatus.FAILED, errorMessage = e.message ?: e.javaClass.simpleName)
            }
            ensureActive()
            val me = coroutineContext[Job]
            synchronized(lock) { if (jobs[id] === me) jobs.remove(id) }
            mutate { s -> s.copy(downloads = s.downloads.map { if (it.id == id) result.copy(speedBps = 0L) else it }) }
            when (result.status) {
                DownloadStatus.DONE -> NotificationHelper.notifyDownloadFinished(app, result)
                DownloadStatus.FAILED -> NotificationHelper.notifyDownloadFailed(app, result)
                DownloadStatus.AUTH_REQUIRED -> _authNeeded.tryEmit(id)
                else -> {}
            }
        }
        synchronized(lock) { jobs.put(id, job)?.cancel() }
        job.start()
        // Süreç arka planda dondurulup ağı kesilmesin diye ön plan hizmeti.
        DownloadService.start(app)
    }

    /** Öğeyi durumda günceller (diske yazarak) ve güncel hâlini döndürür. */
    private fun update(id: Long, persist: Boolean = true, f: (DownloadItem) -> DownloadItem): DownloadItem? {
        var out: DownloadItem? = null
        mutate(persist) { s ->
            s.copy(downloads = s.downloads.map { if (it.id == id) f(it).also { n -> out = n } else it })
        }
        return out
    }

    private suspend fun transfer(start: DownloadItem): DownloadItem {
        val taken = _state.value.downloads.filter { it.id != start.id }.mapNotNull { it.localPath }.toSet()
        val prepared = targets.ensure(start, taken)
        var item = if (prepared != start) {
            update(start.id) { it.copy(contentUri = prepared.contentUri, localPath = prepared.localPath, validator = prepared.validator, downloadedBytes = prepared.downloadedBytes) }
                ?: return prepared
        } else {
            start
        }
        var offset = targets.size(item).coerceAtLeast(0L)
        // Sunucu Range isteğini ofsetle uyuşmayan biçimde yanıtlarsa bir kez de baştan denenir.
        for (attempt in 0..1) {
            val req = Request.Builder().url(item.url)
            synchronized(lock) { authHeaders[item.id] }?.let { req.header("Authorization", it) }
            if (offset > 0) {
                req.header("Range", "bytes=$offset-")
                item.validator?.let { req.header("If-Range", it) }
            }
            val result: DownloadItem? = http.newCall(req.build()).execute().use { resp ->
                if (resp.code == 401) {
                    return item.copy(status = DownloadStatus.AUTH_REQUIRED, errorMessage = "HTTP 401", downloadedBytes = offset)
                }
                if (!resp.isSuccessful && resp.code != 416) {
                    return item.copy(status = DownloadStatus.FAILED, errorMessage = "HTTP ${resp.code}", downloadedBytes = offset)
                }
                val body = resp.body
                val outcome = Resume.outcome(offset, resp.code, resp.header("Content-Range"), body?.contentLength() ?: -1L)
                when (outcome) {
                    RangeOutcome.AlreadyComplete -> complete(item, offset)
                    RangeOutcome.RetryWithoutRange -> {
                        if (attempt > 0 || offset == 0L) {
                            return item.copy(status = DownloadStatus.FAILED, errorMessage = "HTTP ${resp.code}", downloadedBytes = offset)
                        }
                        null
                    }
                    is RangeOutcome.Append, is RangeOutcome.Restart -> {
                        val append = outcome is RangeOutcome.Append
                        val total = if (outcome is RangeOutcome.Append) outcome.total else (outcome as RangeOutcome.Restart).total
                        if (!append) offset = 0L
                        val validator = Resume.validator(resp.header("ETag"), resp.header("Last-Modified"))
                        if (!append || validator != null) {
                            item = update(item.id) { it.copy(validator = validator ?: it.validator, totalBytes = total, downloadedBytes = offset) } ?: item
                        }
                        val stream = body?.byteStream() ?: return item.copy(status = DownloadStatus.FAILED, errorMessage = "boş yanıt")
                        write(item, stream, append, offset, total)
                    }
                }
            }
            if (result != null) return result
            // Range olmadan baştan.
            offset = 0L
        }
        return item.copy(status = DownloadStatus.FAILED, errorMessage = "Range")
    }

    /** Gövdeyi hedefe yazar; iptal ya da hata olursa yarım dosya devam için kalır. */
    private suspend fun write(item: DownloadItem, input: java.io.InputStream, append: Boolean, offset: Long, total: Long?): DownloadItem {
        var written = offset
        var lastTick = System.nanoTime()
        var lastBytes = written
        input.use { inp ->
            targets.open(item, append).use { out ->
                val buf = ByteArray(64 * 1024)
                while (true) {
                    kotlin.coroutines.coroutineContext.ensureActive()
                    val n = inp.read(buf)
                    if (n < 0) break
                    out.write(buf, 0, n)
                    written += n
                    val now = System.nanoTime()
                    if (now - lastTick >= 500_000_000L) {
                        val bps = (written - lastBytes) * 1_000_000_000L / (now - lastTick)
                        lastTick = now
                        lastBytes = written
                        val w = written
                        update(item.id, persist = false) { it.copy(downloadedBytes = w, totalBytes = total, speedBps = bps) }
                    }
                }
            }
        }
        if (total != null && written < total) {
            // Bağlantı erken kapandı: yarım dosya kalır, yeniden başlatınca devam eder.
            return item.copy(status = DownloadStatus.FAILED, errorMessage = "eksik: $written / $total", downloadedBytes = written)
        }
        return complete(item, written)
    }

    private fun complete(item: DownloadItem, size: Long): DownloadItem {
        synchronized(lock) { authHeaders.remove(item.id) }
        val done = targets.finish(item)
        return done.copy(
            status = DownloadStatus.DONE,
            downloadedBytes = size,
            totalBytes = size,
            errorMessage = null,
        )
    }

    companion object {
        const val STATE_FILE = "akis-state.json"

        @Volatile
        private var instance: AkisRepository? = null

        fun get(context: Context): AkisRepository =
            instance ?: synchronized(this) {
                instance ?: AkisRepository(context).also { instance = it }
            }
    }
}

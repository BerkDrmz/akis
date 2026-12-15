package app.akis.android

import app.akis.android.core.*
import org.junit.Assert.*
import org.junit.Test

class QueueEngineTest {
    private fun d(id: Long, status: DownloadStatus, queue: Long = 1L, at: Long = id) =
        DownloadItem(id = id, url = "https://ornek.test/$id.bin", name = "$id.bin", status = status, queueId = queue, createdAtMillis = at)

    @Test
    fun runningQueueStartsOldestQueuedUpToLimit() {
        val s = AppState(
            downloads = listOf(
                d(1, DownloadStatus.RUNNING),
                d(2, DownloadStatus.QUEUED, at = 30),
                d(3, DownloadStatus.QUEUED, at = 10),
                d(4, DownloadStatus.QUEUED, at = 20),
                d(5, DownloadStatus.PAUSED),
            ),
            queues = listOf(QueueItem(1, "Ana kuyruk", maxConcurrent = 3, running = true)),
        )
        assertEquals(listOf(3L, 4L), QueueEngine.toStart(s))
    }

    @Test
    fun stoppedQueueStartsNothingAndQueuesAreIndependent() {
        val s = AppState(
            downloads = listOf(d(1, DownloadStatus.QUEUED, queue = 1), d(2, DownloadStatus.QUEUED, queue = 2)),
            queues = listOf(
                QueueItem(1, "Ana kuyruk", maxConcurrent = 1, running = false),
                QueueItem(2, "Gece", maxConcurrent = 1, running = true),
            ),
        )
        assertEquals(listOf(2L), QueueEngine.toStart(s))
    }

    @Test
    fun queueWithNothingLeftStopsItself() {
        val s = AppState(
            downloads = listOf(d(1, DownloadStatus.DONE), d(2, DownloadStatus.QUEUED, queue = 2)),
            queues = listOf(QueueItem(1, "Ana", running = true), QueueItem(2, "Gece", running = true)),
        )
        val out = QueueEngine.stopFinishedQueues(s)
        assertFalse(out.queues.first { it.id == 1L }.running)
        assertTrue(out.queues.first { it.id == 2L }.running)
    }

    @Test
    fun restartRequeuesOrPausesInterruptedDownloads() {
        val s = AppState(
            downloads = listOf(
                d(1, DownloadStatus.RUNNING, queue = 1),
                d(2, DownloadStatus.RUNNING, queue = 2),
                d(3, DownloadStatus.DONE, queue = 9),
            ),
            queues = listOf(QueueItem(1, "Ana", running = true), QueueItem(2, "Gece", running = false)),
        )
        val out = QueueEngine.recoverAfterRestart(s)
        assertEquals(DownloadStatus.QUEUED, out.downloads.first { it.id == 1L }.status)
        assertEquals(DownloadStatus.PAUSED, out.downloads.first { it.id == 2L }.status)
        // Silinmiş kuyruğa bağlı öğe ana kuyruğa taşınır.
        assertEquals(QueueEngine.MAIN_QUEUE_ID, out.downloads.first { it.id == 3L }.queueId)
        assertTrue(out.queues.first { it.id == 1L }.running)
    }

    @Test
    fun firstLaunchHasOnlyTheMainQueue() {
        val out = QueueEngine.recoverAfterRestart(AppState())
        assertEquals(listOf(QueueItem(1, "", maxConcurrent = 3)), out.queues)
        // Ana kuyruk kayıttan düşmüşse geri gelir, diğerleri korunur.
        val back = QueueEngine.recoverAfterRestart(AppState(queues = listOf(QueueItem(2, "Gece"))))
        assertEquals(listOf(1L, 2L), back.queues.map { it.id })
    }

    @Test
    fun deletingQueueMovesItemsToMainAndMainCannotBeDeleted() {
        val s = AppState(
            downloads = listOf(d(1, DownloadStatus.QUEUED, queue = 2)),
            queues = listOf(QueueItem(1, "Ana"), QueueItem(2, "Gece")),
        )
        val out = QueueEngine.deleteQueue(s, 2)
        assertEquals(listOf(1L), out.queues.map { it.id })
        assertEquals(1L, out.downloads.single().queueId)
        assertSame(s, QueueEngine.deleteQueue(s, QueueEngine.MAIN_QUEUE_ID))
    }

    @Test
    fun namesComeFromUrlAndAreSafe() {
        assertEquals("robots.txt", QueueEngine.inferName("https://ornek.test/robots.txt?x=1#y", "", 4))
        assertEquals("indirme-4", QueueEngine.inferName("https://ornek.test/", "", 4))
        assertEquals("indirme-4", QueueEngine.inferName("https://ornek.test", "", 4))
        assertEquals("yıl sonu+rapor.pdf", QueueEngine.inferName("https://ornek.test/a/y%C4%B1l%20sonu+rapor.pdf", "", 4))
        assertEquals("a_b_c.txt", QueueEngine.inferName("https://ornek.test/x", "a/b:c.txt", 4))
        assertEquals("x", QueueEngine.inferName("https://ornek.test/x", "   ", 7))
        assertEquals("indirme-7", QueueEngine.inferName("https://ornek.test/%2E%2E", "", 7))
        assertEquals("_etc_passwd", QueueEngine.inferName("https://ornek.test/%2Fetc%2Fpasswd", "", 7))
    }

    @Test
    fun stateSurvivesEncodeDecode() {
        val s = AppState(
            downloads = listOf(
                d(1, DownloadStatus.DONE).copy(totalBytes = 10, downloadedBytes = 10, localPath = "/a/1.bin", isPrivate = true),
                d(2, DownloadStatus.FAILED).copy(errorMessage = "HTTP 404", queueId = 2),
            ),
            queues = listOf(
                QueueItem(1, "", maxConcurrent = 3, running = true),
                QueueItem(2, "Gece kuyruğu", maxConcurrent = 2, scheduledHour = 2, scheduledMinute = 30),
            ),
        )
        assertEquals(s, StateCodec.decode(StateCodec.encode(s)))
    }

    @Test
    fun brokenOrForeignDataDoesNotCrash() {
        assertEquals(AppState(), StateCodec.decode("bozuk {"))
        val out = StateCodec.decode(
            """{"version":1,"queues":[{"id":1,"name":"A","maxConcurrent":99,"scheduledHour":30}],
               "downloads":[{"id":5,"url":"https://x/y","status":"YENI_DURUM"},{"id":6,"url":""},{"id":5,"url":"https://x/z"}]}""",
        )
        assertEquals(QueueEngine.MAX_CONCURRENT_LIMIT, out.queues.single().maxConcurrent)
        assertNull(out.queues.single().scheduledHour)
        assertEquals(1, out.downloads.size)
        assertEquals(DownloadStatus.PAUSED, out.downloads.single().status)
    }
}

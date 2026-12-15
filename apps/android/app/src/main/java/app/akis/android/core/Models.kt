package app.akis.android.core

enum class DownloadStatus {
    QUEUED,
    RUNNING,
    PAUSED,
    DONE,
    FAILED,
    AUTH_REQUIRED,
}

data class DownloadItem(
    val id: Long,
    val url: String,
    val name: String,
    val status: DownloadStatus = DownloadStatus.QUEUED,
    val downloadedBytes: Long = 0L,
    val totalBytes: Long? = null,
    val speedBps: Long = 0L,
    val queueId: Long = 1L,
    val isPrivate: Boolean = false,
    /** Android 8–9: uygulama klasöründeki dosya. */
    val localPath: String? = null,
    /** Android 10+: İndirilenler/Akış içindeki MediaStore kaydı (yarımken bekleyen). */
    val contentUri: String? = null,
    /** Kaldığı yerden devam için `If-Range` doğrulayıcısı (güçlü ETag ya da Last-Modified). */
    val validator: String? = null,
    val errorMessage: String? = null,
    val createdAtMillis: Long = System.currentTimeMillis(),
)

data class QueueItem(
    val id: Long,
    val name: String,
    val maxConcurrent: Int = 2,
    val running: Boolean = false,
    val scheduledHour: Int? = null,
    val scheduledMinute: Int? = null,
) {
    /** Ana kuyruğun kayıtlı adı boştur; cihazın dilindeki "Ana kuyruk" gösterilir. */
    fun displayName(context: android.content.Context): String =
        name.ifBlank { context.getString(app.akis.android.R.string.main_queue) }
}

enum class MediaStreamKind { HLS, DASH, VIDEO, AUDIO }

data class DetectedMedia(
    val url: String,
    val kind: MediaStreamKind,
    val title: String,
    val drmProtected: Boolean = false,
)

data class BrowserTab(
    val id: Long,
    val url: String,
    val title: String,
    val incognito: Boolean = false,
    val detectedMedia: List<DetectedMedia> = emptyList(),
)

data class CertInfo(
    val host: String,
    val isHttps: Boolean,
    val issuedTo: String?,
    val issuedBy: String?,
    val validFromMillis: Long?,
    val validUntilMillis: Long?,
)

enum class SearchEngine(val label: String, val queryTemplate: String) {
    DUCKDUCKGO("DuckDuckGo", "https://duckduckgo.com/?q=%s"),
    GOOGLE("Google", "https://www.google.com/search?q=%s"),
    STARTPAGE("Startpage", "https://www.startpage.com/do/search?q=%s"),
    BRAVE("Brave Search", "https://search.brave.com/search?q=%s"),
    ECOSIA("Ecosia", "https://www.ecosia.org/search?q=%s"),
}

data class PairedServer(
    val id: String,
    val name: String,
    val baseUrl: String,
    val fingerprint: String,
    val token: String,
    val pairedAtMillis: Long = System.currentTimeMillis(),
)

data class DiscoveredDevice(
    val serviceName: String,
    val host: String,
    val port: Int,
)

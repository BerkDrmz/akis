package app.akis.android.core

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import android.os.Handler
import android.os.Looper
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import org.json.JSONObject
import java.io.File
import java.net.URI
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.TimeUnit

/**
 * Q03 / N03: Telefon ↔ bilgisayar açık protokol istemcisi (`/api/about`, `/api/pair`,
 * `/api/forget-self`, `/api/downloads`, `/api/add`, 4 MiB parçalı + kaldığı yerden devam eden
 * + SHA-256 doğrulamalı `/api/file`).
 */
class RemoteSyncClient(
    private val http: OkHttpClient = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(30, TimeUnit.SECONDS)
        .build(),
) {
    data class ParsedQr(
        val baseUrl: String,
        val code: String,
        val fingerprint: String?,
    )

    companion object {
        const val CHUNK_BYTES: Int = 4 * 1024 * 1024 // 4 MiB (N03)
        const val SERVICE_TYPE: String = "_akis._tcp."
        const val DISCOVERY_LINGER_MS: Long = 60_000L
        private val JSON_MEDIA = "application/json; charset=utf-8".toMediaType()
        private val OCTET_MEDIA = "application/octet-stream".toMediaType()

        /** `akis://pair?host=192.168.1.5&port=8463&code=123456&fp=AA:BB...` ayrıştırıcısı. */
        fun parsePairingUri(uriText: String): ParsedQr? {
            val uri = runCatching { URI(uriText.trim()) }.getOrNull() ?: return null
            if (!uri.scheme.equals("akis", ignoreCase = true) || uri.host != "pair") return null
            val params = (uri.rawQuery ?: "")
                .split('&')
                .mapNotNull { kv ->
                    val i = kv.indexOf('=')
                    if (i <= 0) null else kv.substring(0, i) to kv.substring(i + 1)
                }
                .toMap()
            val host = params["host"]?.takeIf { it.isNotBlank() } ?: return null
            val port = params["port"]?.toIntOrNull() ?: 8463
            val code = params["code"]?.takeIf { it.length == 6 } ?: return null
            return ParsedQr(
                baseUrl = "http://$host:$port",
                code = code,
                fingerprint = params["fp"],
            )
        }

        fun sha256Hex(file: File): String = file.inputStream().use(::sha256Hex)

        fun sha256Hex(inp: java.io.InputStream): String {
            val md = MessageDigest.getInstance("SHA-256")
            val buf = ByteArray(64 * 1024)
            while (true) {
                val n = inp.read(buf)
                if (n < 0) break
                md.update(buf, 0, n)
            }
            return md.digest().joinToString("") { "%02x".format(it) }
        }

        /** Arabelleği doldurana dek ya da dosya sonuna dek okur (akışlar kısa okuyabilir). */
        internal fun readFully(inp: java.io.InputStream, buf: ByteArray): Int {
            var n = 0
            while (n < buf.size) {
                val k = inp.read(buf, n, buf.size - n)
                if (k < 0) break
                n += k
            }
            return n
        }
    }

    suspend fun pair(
        baseUrl: String,
        code: String,
        deviceName: String,
        expectedFingerprint: String? = null,
    ): Result<PairedServer> = withContext(Dispatchers.IO) {
        runCatching {
            val clean = baseUrl.trim().trimEnd('/')
            val payload = JSONObject()
                .put("code", code.trim())
                .put("name", deviceName.ifBlank { "Android" })
                .toString()
            val req = Request.Builder()
                .url("$clean/api/pair")
                .post(payload.toRequestBody(JSON_MEDIA))
                .build()
            http.newCall(req).execute().use { resp ->
                val body = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) error("HTTP ${resp.code}: $body")
                val j = JSONObject(body)
                val fp = j.optString("fingerprint", "")
                if (!expectedFingerprint.isNullOrBlank() && !fp.equals(expectedFingerprint, ignoreCase = true)) {
                    error("Sertifika parmak izi uyuşmuyor")
                }
                PairedServer(
                    id = j.getString("device_id"),
                    name = j.optString("device_name", clean),
                    baseUrl = clean,
                    fingerprint = fp,
                    token = j.getString("token"),
                )
            }
        }
    }

    suspend fun forgetSelf(server: PairedServer): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val req = Request.Builder()
                .url("${server.baseUrl}/api/forget-self")
                .header("Authorization", "Bearer ${server.token}")
                .post("{}".toRequestBody(JSON_MEDIA))
                .build()
            http.newCall(req).execute().close()
        }
    }

    suspend fun sendUrlOrMagnet(server: PairedServer, target: String): Result<String> = withContext(Dispatchers.IO) {
        runCatching {
            val trimmed = target.trim()
            val body = if (trimmed.startsWith("magnet:?", ignoreCase = true)) {
                JSONObject().put("magnet", trimmed)
            } else {
                JSONObject().put("url", trimmed)
            }
            val req = Request.Builder()
                .url("${server.baseUrl}/api/add")
                .header("Authorization", "Bearer ${server.token}")
                .post(body.toString().toRequestBody(JSON_MEDIA))
                .build()
            http.newCall(req).execute().use { resp ->
                val txt = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) error("HTTP ${resp.code}: $txt")
                txt
            }
        }
    }

    /** N03: 4 MiB'lık parçalarla kaldığı ofsetten devam eden + SHA-256 doğrulamalı dosya gönderimi. */
    suspend fun sendFileChunked(server: PairedServer, file: File): Result<String> =
        sendFileChunked(server, file.name, file.length()) { file.inputStream() }

    /** Aynısı, akıştan (Android 10+ İndirilenler'deki MediaStore dosyası için). */
    suspend fun sendFileChunked(
        server: PairedServer,
        fileName: String,
        total: Long,
        open: () -> java.io.InputStream,
    ): Result<String> = withContext(Dispatchers.IO) {
        runCatching {
            val sha = open().use(::sha256Hex)
            val txId = "tx-${sha.take(16)}"

            // Alıcıda yarım kalmış aktarım varsa ofseti sor (`GET /api/file/{id}`).
            var offset = 0L
            val resumeReq = Request.Builder()
                .url("${server.baseUrl}/api/file/$txId")
                .header("Authorization", "Bearer ${server.token}")
                .get()
                .build()
            runCatching {
                http.newCall(resumeReq).execute().use { r ->
                    if (r.isSuccessful) {
                        val j = JSONObject(r.body?.string().orEmpty())
                        offset = j.optLong("received_bytes", 0L).coerceIn(0L, total)
                    }
                }
            }

            var finalResult = ""
            open().use { inp ->
                var skipped = 0L
                while (skipped < offset) {
                    val k = inp.skip(offset - skipped)
                    if (k <= 0) error("skip")
                    skipped += k
                }
                val buf = ByteArray(CHUNK_BYTES)
                while (offset < total || (total == 0L && offset == 0L)) {
                    val n = readFully(inp, buf)
                    val chunk = if (n == buf.size) buf else buf.copyOf(n)
                    val req = Request.Builder()
                        .url("${server.baseUrl}/api/file")
                        .header("Authorization", "Bearer ${server.token}")
                        .header("X-Transfer-Id", txId)
                        .header("X-File-Name", fileName)
                        .header("X-Total-Size", total.toString())
                        .header("X-Chunk-Offset", offset.toString())
                        .header("X-File-Sha256", sha)
                        .post(chunk.toRequestBody(OCTET_MEDIA))
                        .build()
                    http.newCall(req).execute().use { resp ->
                        val txt = resp.body?.string().orEmpty()
                        if (!resp.isSuccessful) error("HTTP ${resp.code}: $txt")
                        finalResult = txt
                    }
                    offset += n
                    if (total == 0L) break
                }
            }
            finalResult
        }
    }
}

/**
 * N03 / Q03: LAN DNS-SD keşfi (`_akis._tcp.`).
 * Her açılışta değişen geçici kimlik; yalnızca gönderme penceresi açıkken + 60 sn etkin.
 */
class NsdDiscoveryController(context: Context) {
    private val nsd = context.getSystemService(Context.NSD_SERVICE) as? NsdManager
    private val handler = Handler(Looper.getMainLooper())
    val ephemeralId: String = "akis-${UUID.randomUUID().toString().take(8)}"
    private var listener: NsdManager.DiscoveryListener? = null
    private var stopRunnable: Runnable? = null

    fun startDiscovery(onFound: (DiscoveredDevice) -> Unit) {
        stopRunnable?.let { handler.removeCallbacks(it) }
        val manager = nsd ?: return
        if (listener != null) return
        val dl = object : NsdManager.DiscoveryListener {
            override fun onDiscoveryStarted(serviceType: String) {}
            override fun onServiceFound(serviceInfo: NsdServiceInfo) {
                @Suppress("DEPRECATION")
                manager.resolveService(serviceInfo, object : NsdManager.ResolveListener {
                    override fun onResolveFailed(info: NsdServiceInfo, errorCode: Int) {}
                    override fun onServiceResolved(info: NsdServiceInfo) {
                        val host = info.host?.hostAddress ?: return
                        onFound(DiscoveredDevice(info.serviceName, host, info.port))
                    }
                })
            }
            override fun onServiceLost(serviceInfo: NsdServiceInfo) {}
            override fun onDiscoveryStopped(serviceType: String) {}
            override fun onStartDiscoveryFailed(serviceType: String, errorCode: Int) { stopNow() }
            override fun onStopDiscoveryFailed(serviceType: String, errorCode: Int) { stopNow() }
        }
        listener = dl
        runCatching { manager.discoverServices(RemoteSyncClient.SERVICE_TYPE, NsdManager.PROTOCOL_DNS_SD, dl) }
    }

    /** Gönderme penceresi kapanınca 60 sn sonra keşfi durdur (N03). */
    fun scheduleStopAfterLinger() {
        stopRunnable?.let { handler.removeCallbacks(it) }
        val r = Runnable { stopNow() }
        stopRunnable = r
        handler.postDelayed(r, RemoteSyncClient.DISCOVERY_LINGER_MS)
    }

    fun stopNow() {
        val l = listener ?: return
        listener = null
        runCatching { nsd?.stopServiceDiscovery(l) }
    }
}

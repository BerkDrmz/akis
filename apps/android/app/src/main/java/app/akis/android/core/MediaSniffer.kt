package app.akis.android.core

import java.net.URI

/**
 * Q02: Uygulama içi tarayıcının oynattığı HLS/DASH akışlarını ve doğrudan medyayı algılar;
 * DRM (EME/Widevine) korumalı akışları "Korumalı" olarak işaretler.
 */
object MediaSniffer {
    fun inspectRequest(
        rawUrl: String,
        contentType: String = "",
        pageTitle: String = "",
        headBytes: String = "",
        drmProtected: Boolean = false,
    ): DetectedMedia? {
        val u = rawUrl.trim()
        if (!u.startsWith("http://", true) && !u.startsWith("https://", true)) return null
        val lower = u.lowercase()
        val mime = contentType.substringBefore(';').trim().lowercase()
        val head = headBytes.trimStart()

        val kind = when {
            lower.contains(".m3u8") || mime.contains("mpegurl") || head.startsWith("#EXTM3U") ->
                MediaStreamKind.HLS
            lower.contains(".mpd") || mime.contains("dash+xml") || head.startsWith("<MPD") ->
                MediaStreamKind.DASH
            mime.startsWith("video/") || Regex("\\.(mp4|mkv|webm|mov|m4v)(\\?|#|$)").containsMatchIn(lower) ->
                MediaStreamKind.VIDEO
            mime.startsWith("audio/") || Regex("\\.(mp3|m4a|flac|opus|ogg|wav)(\\?|#|$)").containsMatchIn(lower) ->
                MediaStreamKind.AUDIO
            else -> return null
        }

        val drm = drmProtected || head.contains("urn:mpeg:dash:mp4protection", ignoreCase = true) ||
            head.contains("KEYFORMAT=\"urn:uuid:", ignoreCase = true)
        val title = buildLabel(u, pageTitle, kind)
        return DetectedMedia(url = u, kind = kind, title = title, drmProtected = drm)
    }

    private fun buildLabel(rawUrl: String, pageTitle: String, kind: MediaStreamKind): String {
        val seg = runCatching {
            URI(rawUrl).path?.substringAfterLast('/')?.takeIf { it.isNotBlank() }
        }.getOrNull()
        val generic = seg == null || Regex("^(index|master|playlist|manifest|stream|video)(\\.[a-z0-9]+)?$", RegexOption.IGNORE_CASE).matches(seg)
        val cleanPage = pageTitle.replace(Regex("[\\\\/:*?\"<>|]+"), " ").trim().take(72)
        return if (!generic) {
            seg!!
        } else if (cleanPage.isNotEmpty()) {
            val ext = if (kind == MediaStreamKind.AUDIO) "m4a" else "mp4"
            "$cleanPage.$ext"
        } else {
            "akis-media.${if (kind == MediaStreamKind.AUDIO) "m4a" else "mp4"}"
        }
    }
}

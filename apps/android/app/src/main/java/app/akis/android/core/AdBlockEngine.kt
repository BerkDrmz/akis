package app.akis.android.core

import java.net.URI
import java.util.concurrent.atomic.AtomicInteger

/**
 * Q02: Uygulama içi tarayıcı için reklam ve izleyici engelleyici.
 * EasyList / EasyPrivacy tarzı alan adı (`||domain^`) ve yol kurallarını destekler;
 * güncelleme listesi ağdan veya yerel önbellekten yüklenebilir.
 */
class AdBlockEngine(initialDomains: Set<String> = DEFAULT_BLOCKED_DOMAINS) {
    @Volatile
    private var blockedDomains: Set<String> = initialDomains

    @Volatile
    private var pathPatterns: Set<String> = DEFAULT_PATH_PATTERNS

    @Volatile
    var enabled: Boolean = true

    @Volatile
    var lastUpdatedMillis: Long = 0L
        private set

    private val blockedCounter = AtomicInteger(0)

    fun blockedCount(): Int = blockedCounter.get()
    fun ruleCount(): Int = blockedDomains.size + pathPatterns.size

    fun shouldBlock(rawUrl: String): Boolean {
        if (!enabled) return false
        val uri = runCatching { URI(rawUrl) }.getOrNull() ?: return false
        val host = uri.host?.lowercase() ?: return false
        val path = (uri.path ?: "").lowercase()

        val domainHit = blockedDomains.any { d -> host == d || host.endsWith(".$d") }
        val pathHit = pathPatterns.any { p -> path.contains(p) }
        if (domainHit || pathHit) {
            blockedCounter.incrementAndGet()
            return true
        }
        return false
    }

    /** EasyList / hosts / satır başına alan adı biçimindeki listeyi ayrıştırıp uygular. */
    fun updateFromFilterText(rawText: String, nowMillis: Long = System.currentTimeMillis()): Int {
        val domains = HashSet<String>(DEFAULT_BLOCKED_DOMAINS)
        val patterns = HashSet<String>(DEFAULT_PATH_PATTERNS)
        for (line in rawText.lineSequence()) {
            val s = line.trim()
            if (s.isEmpty() || s.startsWith("!") || s.startsWith("#") || s.startsWith("[")) continue
            if (s.startsWith("||")) {
                val host = s.removePrefix("||").substringBefore("^").substringBefore("/").lowercase()
                if (host.contains('.') && !host.contains('*')) domains.add(host)
            } else if (s.startsWith("0.0.0.0 ") || s.startsWith("127.0.0.1 ")) {
                val host = s.substringAfter(' ').trim().lowercase()
                if (host.contains('.')) domains.add(host)
            } else if (s.startsWith("/") && s.length >= 6) {
                patterns.add(s.lowercase())
            }
        }
        blockedDomains = domains
        pathPatterns = patterns
        lastUpdatedMillis = nowMillis
        return ruleCount()
    }

    companion object {
        val DEFAULT_BLOCKED_DOMAINS = setOf(
            "doubleclick.net",
            "googlesyndication.com",
            "googleadservices.com",
            "google-analytics.com",
            "googletagmanager.com",
            "adservice.google.com",
            "ads.yahoo.com",
            "adnxs.com",
            "taboola.com",
            "outbrain.com",
            "scorecardresearch.com",
            "criteo.com",
            "pubmatic.com",
            "rubiconproject.com",
            "facebook.net",
            "hotjar.com",
            "mixpanel.com",
            "segment.io",
        )

        val DEFAULT_PATH_PATTERNS = setOf(
            "/pagead/",
            "/adserver/",
            "/pixel/track",
            "/analytics.js",
            "/gtag/js",
        )
    }
}

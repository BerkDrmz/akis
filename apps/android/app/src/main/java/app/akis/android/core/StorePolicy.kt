package app.akis.android.core

import java.net.URI

/**
 * Q03: Mağaza sürümü politikası (`playStore` vs `direct` derleme türü).
 * Mağaza sürümünde mağaza politikasının yasakladığı video kaynakları engellenir;
 * kullanıcı eşleşmiş masaüstü Akış üzerinden indirip dosyayı N03 ile telefona aktarabilir.
 */
object StorePolicy {
    private val storeRestrictedHosts = setOf(
        "youtube.com",
        "youtu.be",
        "music.youtube.com",
        "m.youtube.com",
        "youtube-nocookie.com",
    )

    fun isBlockedInStoreBuild(rawUrl: String, isStoreFlavor: Boolean): Boolean {
        if (!isStoreFlavor) return false
        val host = extractHost(rawUrl) ?: return false
        return storeRestrictedHosts.any { blocked ->
            host == blocked || host.endsWith(".$blocked")
        }
    }

    internal fun extractHost(rawUrl: String): String? = runCatching {
        URI(rawUrl.trim()).host?.lowercase()
    }.getOrNull()
}

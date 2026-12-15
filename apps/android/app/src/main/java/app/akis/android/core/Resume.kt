package app.akis.android.core

/** Sunucunun `Range` isteğine verdiği yanıta göre ne yapılacağı. */
sealed interface RangeOutcome {
    /** Gövde yarım dosyanın sonuna eklenir. */
    data class Append(val total: Long?) : RangeOutcome

    /** Sunucu dosyanın tamamını gönderiyor (Range desteklemiyor ya da dosya değişmiş): baştan yazılır. */
    data class Restart(val total: Long?) : RangeOutcome

    /** Yarım dosya zaten tam (`416`, toplam boyut ofsete eşit). */
    data object AlreadyComplete : RangeOutcome

    /** Yanıt ofsetle uyuşmuyor; Range olmadan yeniden istenmeli. */
    data object RetryWithoutRange : RangeOutcome
}

/** Q01: Kaldığı yerden devam kararları (ağ ve dosya erişimi yok, birim testli). */
object Resume {
    private val CONTENT_RANGE = Regex("""^\s*bytes\s+(?:(\d+)-(\d+)|\*)/(\d+|\*)\s*$""", RegexOption.IGNORE_CASE)

    // `Content-Range: bytes 100-199/1000` → (100, 199, 1000); `bytes */1000` → (null, null, 1000).
    fun parseContentRange(header: String?): Triple<Long?, Long?, Long?>? {
        val m = CONTENT_RANGE.matchEntire(header ?: return null) ?: return null
        val start = m.groupValues[1].toLongOrNull()
        val end = m.groupValues[2].toLongOrNull()
        if (start != null && end != null && end < start) return null
        return Triple(start, end, m.groupValues[3].toLongOrNull())
    }

    /**
     * @param offset istenen başlangıç (yarım dosyanın boyu); 0 ise Range gönderilmemiştir.
     * @param contentLength gövde uzunluğu, bilinmiyorsa -1.
     */
    fun outcome(offset: Long, code: Int, contentRange: String?, contentLength: Long): RangeOutcome {
        val length = contentLength.takeIf { it >= 0 }
        return when (code) {
            206 -> {
                val cr = parseContentRange(contentRange) ?: return RangeOutcome.RetryWithoutRange
                if (cr.first != offset) return RangeOutcome.RetryWithoutRange
                RangeOutcome.Append(cr.third ?: length?.let { offset + it })
            }
            416 -> {
                val total = parseContentRange(contentRange)?.third
                if (offset > 0 && total == offset) RangeOutcome.AlreadyComplete else RangeOutcome.RetryWithoutRange
            }
            in 200..299 -> RangeOutcome.Restart(length)
            else -> RangeOutcome.RetryWithoutRange
        }
    }

    /**
     * `If-Range` için doğrulayıcı: güçlü ETag, yoksa Last-Modified. Zayıf ETag (`W/`) If-Range'de
     * kullanılamaz.
     */
    fun validator(etag: String?, lastModified: String?): String? =
        etag?.trim()?.takeIf { it.isNotEmpty() && !it.startsWith("W/") } ?: lastModified?.trim()?.takeIf { it.isNotEmpty() }
}

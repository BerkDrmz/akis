package app.akis.android

import app.akis.android.core.DownloadItem
import app.akis.android.core.DownloadStatus
import app.akis.android.core.RangeOutcome
import app.akis.android.core.Resume
import app.akis.android.core.StateCodec
import app.akis.android.core.AppState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class ResumeTest {
    @Test
    fun contentRangeParsing() {
        assertEquals(Triple(100L, 199L, 1000L), Resume.parseContentRange("bytes 100-199/1000"))
        assertEquals(Triple(100L, 199L, null), Resume.parseContentRange("bytes 100-199/*"))
        assertEquals(Triple(null, null, 1000L), Resume.parseContentRange("bytes */1000"))
        assertNull(Resume.parseContentRange("bytes 200-100/1000"))
        assertNull(Resume.parseContentRange("items 0-1/2"))
        assertNull(Resume.parseContentRange(null))
    }

    @Test
    fun serverHonoursRange() {
        assertEquals(RangeOutcome.Append(1000L), Resume.outcome(400, 206, "bytes 400-999/1000", 600))
        // Toplam bilinmiyorsa gövde uzunluğundan.
        assertEquals(RangeOutcome.Append(1000L), Resume.outcome(400, 206, "bytes 400-999/*", 600))
    }

    @Test
    fun serverIgnoresRangeOrFileChanged() {
        // Range desteklenmiyor ya da If-Range tutmadı: tam dosya gelir, baştan yazılır.
        assertEquals(RangeOutcome.Restart(1000L), Resume.outcome(400, 200, null, 1000))
        assertEquals(RangeOutcome.Restart(null), Resume.outcome(0, 200, null, -1))
    }

    @Test
    fun mismatchedOrUnsatisfiableRange() {
        assertEquals(RangeOutcome.RetryWithoutRange, Resume.outcome(400, 206, "bytes 0-999/1000", 1000))
        assertEquals(RangeOutcome.RetryWithoutRange, Resume.outcome(400, 206, null, 600))
        assertEquals(RangeOutcome.AlreadyComplete, Resume.outcome(1000, 416, "bytes */1000", 0))
        // Yerel yarım dosya sunucudakinden büyük: dosya değişmiş.
        assertEquals(RangeOutcome.RetryWithoutRange, Resume.outcome(1200, 416, "bytes */1000", 0))
    }

    @Test
    fun validatorPrefersStrongEtag() {
        assertEquals("\"abc\"", Resume.validator("\"abc\"", "Wed, 16 Dec 2026 00:00:00 GMT"))
        assertEquals("Wed, 16 Dec 2026 00:00:00 GMT", Resume.validator("W/\"abc\"", "Wed, 16 Dec 2026 00:00:00 GMT"))
        assertNull(Resume.validator("W/\"abc\"", null))
        assertNull(Resume.validator(null, " "))
    }

    @Test
    fun targetAndValidatorSurviveRestart() {
        val d = DownloadItem(
            id = 1, url = "https://example.com/a.bin", name = "a.bin", status = DownloadStatus.PAUSED,
            downloadedBytes = 400, totalBytes = 1000,
            contentUri = "content://media/external_primary/downloads/42", validator = "\"abc\"",
        )
        val back = StateCodec.decode(StateCodec.encode(AppState(listOf(d), emptyList()))).downloads.single()
        assertEquals(d.contentUri, back.contentUri)
        assertEquals(d.validator, back.validator)
        assertEquals(400L, back.downloadedBytes)
        // Bozuk adres yok sayılır.
        val bad = StateCodec.decode(StateCodec.encode(AppState(listOf(d.copy(contentUri = "file:///etc/passwd")), emptyList())))
        assertNull(bad.downloads.single().contentUri)
    }
}

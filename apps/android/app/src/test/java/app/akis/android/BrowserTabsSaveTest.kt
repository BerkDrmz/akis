package app.akis.android

import app.akis.android.core.BrowserTab
import app.akis.android.core.DetectedMedia
import app.akis.android.core.MediaStreamKind
import app.akis.android.ui.tabsFromSaveable
import app.akis.android.ui.tabsToSaveable
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class BrowserTabsSaveTest {
    @Test
    fun tabsSurviveRoundTripWithoutDetectedMedia() {
        val media = DetectedMedia("https://a.example/v.m3u8", MediaStreamKind.HLS, "Video")
        val tabs = listOf(
            BrowserTab(1L, "https://duckduckgo.com/", "DuckDuckGo", incognito = false, detectedMedia = listOf(media)),
            BrowserTab(7L, "https://example.org/", "Gizli sekme", incognito = true),
        )
        val back = tabsFromSaveable(tabsToSaveable(tabs))
        assertEquals(tabs.map { it.copy(detectedMedia = emptyList()) }, back)
    }

    @Test
    fun brokenPiecesAreSkippedAndEmptyGivesNull() {
        val flat = listOf<Any?>(1L, "https://a.example/", "A", false, "bozuk", null, "B", true)
        assertEquals(listOf(BrowserTab(1L, "https://a.example/", "A", false)), tabsFromSaveable(flat))
        assertNull(tabsFromSaveable(emptyList()))
    }
}

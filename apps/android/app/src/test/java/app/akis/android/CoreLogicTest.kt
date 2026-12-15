package app.akis.android

import app.akis.android.core.*
import org.junit.Assert.*
import org.junit.Test
import java.io.File

class CoreLogicTest {
    @Test
    fun q03_storePolicyBlocksRestrictedSourcesOnlyInStoreBuild() {
        val yt = "https://www.youtube.com/watch?v=dQw4w9WgXcQ"
        assertTrue(StorePolicy.isBlockedInStoreBuild(yt, isStoreFlavor = true))
        assertTrue(StorePolicy.isBlockedInStoreBuild("https://youtu.be/abc", isStoreFlavor = true))
        assertFalse(StorePolicy.isBlockedInStoreBuild(yt, isStoreFlavor = false))
        assertFalse(StorePolicy.isBlockedInStoreBuild("https://archive.org/download/a/b.zip", isStoreFlavor = true))
    }

    @Test
    fun q02_adBlockEngineFiltersDefaultAndUpdatedRules() {
        val engine = AdBlockEngine()
        assertTrue(engine.shouldBlock("https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js"))
        assertFalse(engine.shouldBlock("https://cdn.example.org/app-1.0.apk"))
        engine.updateFromFilterText("||tracker.custom.example^\n0.0.0.0 metrics.bad.net\n")
        assertTrue(engine.shouldBlock("https://sub.tracker.custom.example/ping"))
        assertTrue(engine.shouldBlock("https://metrics.bad.net/collect"))
    }

    @Test
    fun q02_mediaSnifferDetectsHlsDashAndDrm() {
        val hls = MediaSniffer.inspectRequest(
            rawUrl = "https://cdn.example/live/master.m3u8",
            pageTitle = "Belgesel",
        )
        assertNotNull(hls)
        assertEquals(MediaStreamKind.HLS, hls!!.kind)
        assertEquals("Belgesel.mp4", hls.title)
        assertFalse(hls.drmProtected)

        val drmDash = MediaSniffer.inspectRequest(
            rawUrl = "https://cdn.example/stream/manifest.mpd",
            headBytes = "<MPD><ContentProtection schemeIdUri=\"urn:mpeg:dash:mp4protection:2011\"/></MPD>",
        )
        assertNotNull(drmDash)
        assertEquals(MediaStreamKind.DASH, drmDash!!.kind)
        assertTrue(drmDash.drmProtected)
    }

    @Test
    fun q03_pairingUriParserAndSha256() {
        val parsed = RemoteSyncClient.parsePairingUri(
            "akis://pair?host=192.168.1.25&port=8463&code=482910&fp=" + "AB:".repeat(31) + "AB",
        )
        assertNotNull(parsed)
        assertEquals("https://192.168.1.25:8463", parsed!!.baseUrl)
        assertEquals("482910", parsed.code)
        assertEquals("ab".repeat(32), parsed.fingerprint)
        // Bozuk parmak izi kabul edilmez.
        assertEquals(null, RemoteSyncClient.parsePairingUri("akis://pair?host=h&code=482910&fp=AA:BB")!!.fingerprint)

        val tmp = File.createTempFile("akis-sha", ".bin")
        try {
            tmp.writeBytes("akis-n03".toByteArray())
            val h = RemoteSyncClient.sha256Hex(tmp)
            assertEquals(64, h.length)
        } finally {
            tmp.delete()
        }
    }
}

package app.akis.android

import app.akis.android.core.RemoteSyncClient
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeWriter
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

/** Q03: Masaüstünün gösterdiği eşleştirme QR'ı tarayıcının kullandığı ZXing ile çözülüp ayrıştırılır. */
class PairingQrScanTest {
    private val fp = (1..32).joinToString(":") { "%02X".format(it) }

    private fun encodeThenDecode(text: String): String {
        val matrix = QRCodeWriter().encode(text, BarcodeFormat.QR_CODE, 400, 400)
        val pixels = IntArray(matrix.width * matrix.height) { i ->
            if (matrix.get(i % matrix.width, i / matrix.width)) 0xFF000000.toInt() else 0xFFFFFFFF.toInt()
        }
        val bitmap = BinaryBitmap(HybridBinarizer(RGBLuminanceSource(matrix.width, matrix.height, pixels)))
        val hints = mapOf(DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE))
        return MultiFormatReader().decode(bitmap, hints).text
    }

    @Test
    fun desktopPairingQrRoundTripsThroughScanner() {
        val uri = "akis://pair?host=192.168.1.5&port=8463&code=062771&fp=$fp"
        val scanned = encodeThenDecode(uri)
        assertEquals(uri, scanned)
        val parsed = RemoteSyncClient.parsePairingUri(scanned)!!
        assertEquals("https://192.168.1.5:8463", parsed.baseUrl)
        assertEquals("062771", parsed.code)
        assertEquals(fp.replace(":", "").lowercase(), parsed.fingerprint)
    }

    @Test
    fun otherQrCodesAreNotTakenAsPairing() {
        assertNull(RemoteSyncClient.parsePairingUri(encodeThenDecode("https://example.com/akis")))
    }
}

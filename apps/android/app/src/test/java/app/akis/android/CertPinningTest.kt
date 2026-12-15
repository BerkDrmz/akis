package app.akis.android

import app.akis.android.core.CertPinning
import app.akis.android.core.RemoteSyncClient
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test
import java.security.cert.CertificateException
import java.security.cert.CertificateFactory
import java.security.cert.X509Certificate
import java.util.Base64

class CertPinningTest {
    // Kendinden imzalı ECDSA P-256 test sertifikası (yalnızca test; özel anahtarı saklanmadı).
    private val der = Base64.getDecoder().decode("MIIBFzCBvgIJANWlr8cKznLnMAoGCCqGSM49BAMCMBQxEjAQBgNVBAMMCUFraXMgdGVzdDAeFw0yNjEyMTUyMTQ3MjBaFw0zNjEyMTIyMTQ3MjBaMBQxEjAQBgNVBAMMCUFraXMgdGVzdDBZMBMGByqGSM49AgEGCCqGSM49AwEHA0IABJdhUlmIsU9Us8dUbRxrq1ArYhC/sfIVkOz9cBsqk4qFng1zaOmX2JH/oovUBaMMkStlQqItJfUd20PQC5sMqnIwCgYIKoZIzj0EAwIDSAAwRQIhAJMGVDGpyXSeDWNxqlfMiviqVoVo4UIRd/X563bYNuVBAiAUZJv41yuYXDH2eaPgqHSaaYlrxLWkvdkQCFJzb2aZLQ==")
    private val fp = "17e45af50038b6dc4b6056d61efdcbd80d763d67b47776ff8109ddea6b05bca3"
    private val cert = CertificateFactory.getInstance("X.509").generateCertificate(der.inputStream()) as X509Certificate

    @Test
    fun normalizeAcceptsDisplayAndPlainForms() {
        val display = CertPinning.display(fp)
        assertEquals(95, display.length)
        assertEquals(fp, CertPinning.normalize(display))
        assertEquals(fp, CertPinning.normalize(fp.uppercase()))
        assertNull(CertPinning.normalize("AA:BB"))
        assertNull(CertPinning.normalize("zz".repeat(32)))
        assertNull(CertPinning.normalize(null))
    }

    @Test
    fun trustsOnlyTheLeafWithMatchingFingerprint() {
        CertPinning.PinnedTrustManager(CertPinning.display(fp)).checkServerTrusted(arrayOf(cert), "ECDHE_ECDSA")
        val other = CertPinning.PinnedTrustManager("00".repeat(32))
        assertThrows(CertificateException::class.java) { other.checkServerTrusted(arrayOf(cert), "ECDHE_ECDSA") }
        assertThrows(CertificateException::class.java) {
            CertPinning.PinnedTrustManager(fp).checkServerTrusted(emptyArray(), "ECDHE_ECDSA")
        }
        assertThrows(IllegalArgumentException::class.java) { CertPinning.PinnedTrustManager("AA:BB") }
    }

    @Test
    fun manualAddressBecomesHttps() {
        assertEquals("https://192.168.1.5:8463", RemoteSyncClient.normalizeBaseUrl("192.168.1.5"))
        assertEquals("https://192.168.1.5:9000", RemoteSyncClient.normalizeBaseUrl("http://192.168.1.5:9000/"))
        assertEquals("https://[fe80::1]:8463", RemoteSyncClient.normalizeBaseUrl("[fe80::1]"))
        assertEquals("https://[fe80::1]:8463", RemoteSyncClient.httpsBase("fe80::1", 8463))
        assertNull(RemoteSyncClient.normalizeBaseUrl("ftp://x"))
        assertNull(RemoteSyncClient.normalizeBaseUrl("https://x/api"))
        assertNull(RemoteSyncClient.normalizeBaseUrl(" "))
    }
}

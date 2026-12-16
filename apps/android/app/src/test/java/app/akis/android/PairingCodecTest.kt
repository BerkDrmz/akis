package app.akis.android

import app.akis.android.core.AesGcmTokenCipher
import app.akis.android.core.PairedServer
import app.akis.android.core.PairingCodec
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey

class PairingCodecTest {
    private fun newKey(): SecretKey = KeyGenerator.getInstance("AES").apply { init(256) }.generateKey()

    private val fp = (1..32).joinToString(":") { "%02X".format(it) }
    private val server = PairedServer(
        id = "dev-1",
        name = "Masaüstü",
        baseUrl = "https://192.168.1.5:8463",
        fingerprint = fp,
        token = "gizli-belirtec-123",
        pairedAtMillis = 42L,
    )

    @Test
    fun roundTripKeepsServerAndNeverWritesTokenInPlain() {
        val key = newKey()
        val cipher = AesGcmTokenCipher { key }
        val text = PairingCodec.encode(listOf(server), cipher)
        assertFalse(text.contains("gizli-belirtec"))
        assertEquals(listOf(server), PairingCodec.decode(text, cipher))
    }

    @Test
    fun changedAddressOrFingerprintDropsEntry() {
        val key = newKey()
        val cipher = AesGcmTokenCipher { key }
        val root = JSONObject(PairingCodec.encode(listOf(server), cipher))
        val moved = JSONObject(root.toString()).also {
            it.getJSONArray("servers").getJSONObject(0).put("baseUrl", "https://10.0.0.9:8463")
        }
        assertTrue(PairingCodec.decode(moved.toString(), cipher).isEmpty())
        val otherFp = JSONObject(root.toString()).also {
            it.getJSONArray("servers").getJSONObject(0).put("fingerprint", fp.replace("01", "FF"))
        }
        assertTrue(PairingCodec.decode(otherFp.toString(), cipher).isEmpty())
    }

    @Test
    fun wrongKeyHttpAddressOrBrokenFileGiveEmptyList() {
        val text = PairingCodec.encode(listOf(server), AesGcmTokenCipher(newKey().let { k -> { k } }))
        val other = AesGcmTokenCipher(newKey().let { k -> { k } })
        assertTrue(PairingCodec.decode(text, other).isEmpty())
        assertTrue(PairingCodec.decode("{bozuk", other).isEmpty())

        val key = newKey()
        val cipher = AesGcmTokenCipher { key }
        val plain = PairingCodec.encode(listOf(server.copy(baseUrl = "http://192.168.1.5:8463")), cipher)
        assertTrue(PairingCodec.decode(plain, cipher).isEmpty())
    }
}

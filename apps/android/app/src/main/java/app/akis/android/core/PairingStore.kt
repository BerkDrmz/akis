package app.akis.android.core

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.security.KeyStore
import java.util.Base64
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Q03: Eşleştirme belirtecini şifreleyen AES-256-GCM. Çıktı `iv uzunluğu | iv | şifreli metin`.
 * Ek doğrulama verisi (AAD) belirteci ait olduğu bilgisayara bağlar: dosyada adres ya da parmak
 * izi değiştirilirse çözme başarısız olur ve belirteç başka bir sunucuya hiç gönderilmez.
 */
class AesGcmTokenCipher(private val key: () -> SecretKey) {
    fun encrypt(plain: ByteArray, aad: ByteArray): ByteArray {
        val c = Cipher.getInstance(TRANSFORMATION)
        c.init(Cipher.ENCRYPT_MODE, key())
        c.updateAAD(aad)
        val ct = c.doFinal(plain)
        val iv = c.iv
        return byteArrayOf(iv.size.toByte()) + iv + ct
    }

    fun decrypt(blob: ByteArray, aad: ByteArray): ByteArray {
        val ivLen = blob.firstOrNull()?.toInt() ?: error("boş")
        require(ivLen in 12..16 && blob.size > 1 + ivLen) { "bozuk" }
        val c = Cipher.getInstance(TRANSFORMATION)
        c.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(128, blob, 1, ivLen))
        c.updateAAD(aad)
        return c.doFinal(blob, 1 + ivLen, blob.size - 1 - ivLen)
    }

    private companion object {
        const val TRANSFORMATION = "AES/GCM/NoPadding"
    }
}

/**
 * Q03: Eşleşmelerin dosya biçimi (`files/pairings.json`). Belirteç yalnızca şifreli yazılır.
 * Çözülemeyen, adresi `https://` olmayan ya da parmak izi bozuk kayıt atlanır (yeniden eşleştirilir);
 * dosyanın tamamı bozuksa liste boş açılır.
 */
object PairingCodec {
    const val VERSION = 1

    fun encode(servers: List<PairedServer>, cipher: AesGcmTokenCipher): String {
        val arr = JSONArray()
        for (s in servers) {
            val blob = cipher.encrypt(s.token.toByteArray(Charsets.UTF_8), aad(s.id, s.baseUrl, s.fingerprint))
            arr.put(JSONObject().apply {
                put("id", s.id)
                put("name", s.name)
                put("baseUrl", s.baseUrl)
                put("fingerprint", s.fingerprint)
                put("pairedAt", s.pairedAtMillis)
                put("token", Base64.getEncoder().encodeToString(blob))
            })
        }
        return JSONObject().put("version", VERSION).put("servers", arr).toString()
    }

    fun decode(text: String, cipher: AesGcmTokenCipher): List<PairedServer> {
        val arr = runCatching { JSONObject(text).getJSONArray("servers") }.getOrNull() ?: return emptyList()
        val out = ArrayList<PairedServer>()
        for (i in 0 until arr.length()) {
            runCatching {
                val o = arr.getJSONObject(i)
                val id = o.getString("id")
                val baseUrl = o.getString("baseUrl")
                val fp = o.getString("fingerprint")
                require(baseUrl.startsWith("https://") && CertPinning.normalize(fp) != null)
                val blob = Base64.getDecoder().decode(o.getString("token"))
                val token = String(cipher.decrypt(blob, aad(id, baseUrl, fp)), Charsets.UTF_8)
                PairedServer(
                    id = id,
                    name = o.optString("name", baseUrl),
                    baseUrl = baseUrl,
                    fingerprint = fp,
                    token = token,
                    pairedAtMillis = o.optLong("pairedAt", 0L),
                )
            }.getOrNull()?.let(out::add)
        }
        return out
    }

    private fun aad(id: String, baseUrl: String, fingerprint: String): ByteArray =
        "akis-pairing-v1\n$id\n$baseUrl\n$fingerprint".toByteArray(Charsets.UTF_8)
}

/**
 * Q03: Bilgisayar eşleşmeleri uygulama kapanıp açılınca da kalır. Belirteç Android Keystore'da
 * üretilen ve cihazdan çıkarılamayan bir AES anahtarıyla şifrelenir; dosya yedeğe girmez
 * (`allowBackup=false`). Keystore kullanılamazsa eşleşme yalnızca bellekte tutulur, belirteç asla
 * düz metin yazılmaz.
 */
class PairingStore private constructor(context: Context) {
    private val file = AtomicFile(File(context.applicationContext.filesDir, FILE))
    private val cipher = AesGcmTokenCipher(::keystoreKey)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @OptIn(ExperimentalCoroutinesApi::class)
    private val saver = Dispatchers.IO.limitedParallelism(1)

    private val _servers = MutableStateFlow(load())
    val servers: StateFlow<List<PairedServer>> = _servers.asStateFlow()

    /**
     * Eşleşmeyi ekler. Aynı bilgisayarla (aynı parmak izi) önceki eşleşme yenisiyle değişir;
     * değişenler döner ki bilgisayardaki eski kayıt da silinebilsin.
     */
    fun add(server: PairedServer): List<PairedServer> {
        var replaced = emptyList<PairedServer>()
        _servers.update { list ->
            val (same, rest) = list.partition { it.fingerprint == server.fingerprint || it.id == server.id }
            replaced = same
            rest + server
        }
        save()
        return replaced
    }

    fun remove(id: String) {
        _servers.update { list -> list.filterNot { it.id == id } }
        save()
    }

    private fun save() {
        scope.launch(saver) {
            val text = runCatching { PairingCodec.encode(_servers.value, cipher) }.getOrNull() ?: return@launch
            val out = runCatching { file.startWrite() }.getOrNull() ?: return@launch
            try {
                out.write(text.toByteArray(Charsets.UTF_8))
                file.finishWrite(out)
            } catch (e: Exception) {
                file.failWrite(out)
            }
        }
    }

    private fun load(): List<PairedServer> {
        val text = runCatching { String(file.readFully(), Charsets.UTF_8) }.getOrNull() ?: return emptyList()
        return runCatching { PairingCodec.decode(text, cipher) }.getOrDefault(emptyList())
    }

    companion object {
        const val FILE = "pairings.json"
        private const val KEY_ALIAS = "akis.pairing.token.v1"

        @Volatile
        private var instance: PairingStore? = null

        fun get(context: Context): PairingStore =
            instance ?: synchronized(this) {
                instance ?: PairingStore(context).also { instance = it }
            }

        @Synchronized
        private fun keystoreKey(): SecretKey {
            val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            (ks.getKey(KEY_ALIAS, null) as? SecretKey)?.let { return it }
            val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
            gen.init(
                KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build(),
            )
            return gen.generateKey()
        }
    }
}

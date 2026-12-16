package app.akis.android.core

import okhttp3.OkHttpClient
import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.SSLContext
import javax.net.ssl.X509TrustManager

/**
 * N01 / Q03: Bilgisayarın uzaktan kontrol sunucusu yalnızca TLS konuşur ve kendinden imzalı
 * (ECDSA P-256) sertifika kullanır. Güven sistem zincirinden değil, eşleştirme QR'ındaki parmak
 * izinden gelir: yaprak sertifikanın DER baytlarının SHA-256'sı.
 *
 * `CertificatePinner` burada kullanılamaz: SPKI özetine bakar ve önce sistem zincirinin
 * doğrulanmasını ister, kendinden imzalı sertifikada başarısız olur.
 */
object CertPinning {
    /** `AB:CD:…`, boşluklu ya da düz onaltılık parmak izini küçük harf 64 karaktere çevirir. */
    fun normalize(raw: String?): String? {
        val hex = raw?.lowercase()?.filterNot { it == ':' || it == ' ' } ?: return null
        return hex.takeIf { it.length == 64 && it.all { c -> c in '0'..'9' || c in 'a'..'f' } }
    }

    /** Gösterim ve saklama biçimi: iki noktalı, büyük harf. */
    fun display(hex: String): String = hex.uppercase().chunked(2).joinToString(":")

    fun sha256Hex(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    /** Sunucunun sertifikası QR'daki parmak iziyle tutmuyor; arayüz bunu ayrı bir metinle gösterir. */
    class PinMismatchException : CertificateException("Sertifika parmak izi eşleşmedi")

    /** Yalnızca yaprak sertifikası verilen parmak izine eşitse kabul eder. */
    class PinnedTrustManager(fingerprint: String) : X509TrustManager {
        private val expected: String = normalize(fingerprint)
            ?: throw IllegalArgumentException("Geçersiz parmak izi")

        override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            val leaf = chain?.firstOrNull() ?: throw CertificateException("Sertifika yok")
            if (sha256Hex(leaf.encoded) != expected) {
                throw PinMismatchException()
            }
        }

        override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) {
            throw CertificateException("İstemci sertifikası beklenmiyor")
        }

        override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
    }

    /**
     * Yalnızca bu parmak izine güvenen istemci. Ana bilgisayar adı denetimi kapalıdır çünkü
     * sunucunun kimliği parmak iziyle doğrulanır (sertifika IP / ad içermeyebilir); bu ayar
     * yalnızca bu sabitli istemcide geçerlidir, uygulamanın diğer bağlantılarına dokunmaz.
     */
    fun client(base: OkHttpClient, fingerprint: String): OkHttpClient {
        val tm = PinnedTrustManager(fingerprint)
        val ctx = SSLContext.getInstance("TLS").apply { init(null, arrayOf(tm), null) }
        return base.newBuilder()
            .sslSocketFactory(ctx.socketFactory, tm)
            .hostnameVerifier { _, _ -> true }
            .build()
    }
}

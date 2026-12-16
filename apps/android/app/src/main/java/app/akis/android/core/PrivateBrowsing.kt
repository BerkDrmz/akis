package app.akis.android.core

import android.webkit.WebView
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature

/**
 * Q02: Gizli sekmeler ayrı bir WebView profilinde çalışır; çerezleri ve site verisi normal
 * sekmelerden ayrıdır. Profil verisi silinir: tarayıcı her süreçte ilk açıldığında (önceki
 * oturumdan kalan olursa), son gizli sekme kapanınca ve "Geçmişi ve çerezleri temizle" ile.
 * WebView bu özelliği desteklemiyorsa gizli sekme hiç açılmaz; ortak profilde "gizli" görünen
 * bir sekme açılmaz. Hepsi ana iş parçacığında çağrılmalı.
 */
object PrivateBrowsing {
    const val PROFILE = "akis-private"
    private var cleanedThisProcess = false

    fun isSupported(): Boolean = WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)

    /** Önceki süreçten kalmış gizli profil verisini bir kez siler. */
    fun cleanLeftoversOnce() {
        if (cleanedThisProcess) return
        cleanedThisProcess = true
        wipe()
    }

    /** WebView'ı gizli profile bağlar; WebView'da başka hiçbir şey yapılmadan önce çağrılmalı. */
    fun attach(web: WebView) {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) {
            cleanLeftoversOnce()
            WebViewCompat.setProfile(web, PROFILE)
        } else {
            // Ortak profille "gizli" sekme açmaktansa hiç açma.
            error("Gizli profil desteklenmiyor")
        }
    }

    /**
     * Profili siler. Açık bir gizli WebView onu kullanıyorsa silinemez; o zaman çerezleri ve site
     * depolaması temizlenir.
     */
    fun wipe() {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE)) return
        val store = ProfileStore.getInstance()
        // Hiç oluşturulmamış profile dokunulmaz (WebView 124 boş profilin çerezlerinde çöküyor).
        if (PROFILE !in store.allProfileNames) return
        try {
            store.deleteProfile(PROFILE)
        } catch (inUse: IllegalStateException) {
            runCatching {
                store.getProfile(PROFILE)?.let { p ->
                    p.cookieManager.removeAllCookies(null)
                    p.webStorage.deleteAllData()
                }
            }
        }
    }
}

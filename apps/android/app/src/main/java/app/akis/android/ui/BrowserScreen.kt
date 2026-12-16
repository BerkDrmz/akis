package app.akis.android.ui

import android.annotation.SuppressLint
import android.net.http.SslCertificate
import android.webkit.CookieManager
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebStorage
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.compose.foundation.layout.*
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowForward
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import app.akis.android.R
import app.akis.android.core.*
import java.io.ByteArrayInputStream
import java.net.URLEncoder
import java.text.DateFormat
import java.util.Date

/**
 * Q02: Uygulama içi tarayıcı.
 * - HLS/DASH akış algılama ("Video bulundu") + DRM "Korumalı" etiketi
 * - Kilit simgesinden bağlantı & TLS sertifika ayrıntıları alt sayfası
 * - Çoklu sekme + gizli sekme (çerez/geçmiş/önbellek saklamadan)
 * - Reklam/izleyici engelleyici, arama motoru, ana sayfa, geçmiş/çerez temizleme
 */
/**
 * Sekmeleri kayıtlı duruma (Bundle) yazılabilen düz listeye çevirir: her sekme için kimlik, adres,
 * başlık, gizli mi. Bulunan medya yazılmaz; sayfa yeniden yüklenince yeniden bulunur.
 */
internal fun tabsToSaveable(tabs: List<BrowserTab>): List<Any> =
    tabs.flatMap { listOf(it.id, it.url, it.title, it.incognito) }

/** [tabsToSaveable]'ın tersi; bozuk bir parça sekmeyi atlatır, liste boş kalırsa null döner. */
internal fun tabsFromSaveable(flat: List<Any?>): List<BrowserTab>? =
    flat.chunked(4).mapNotNull { p ->
        val id = p.getOrNull(0) as? Long ?: return@mapNotNull null
        val url = p.getOrNull(1) as? String ?: return@mapNotNull null
        val title = p.getOrNull(2) as? String ?: return@mapNotNull null
        val incognito = p.getOrNull(3) as? Boolean ?: return@mapNotNull null
        BrowserTab(id, url, title, incognito)
    }.ifEmpty { null }

private val TabsSaver = listSaver<List<BrowserTab>, Any>(
    save = { tabsToSaveable(it) },
    restore = { tabsFromSaveable(it) },
)

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BrowserScreen(
    adBlock: AdBlockEngine,
    searchEngine: SearchEngine,
    homepage: String,
    onDownloadRequested: (url: String, title: String, incognito: Boolean) -> Unit,
) {
    // Sekme başlıkları sayfa yüklenince sayfanın kendi başlığıyla değişir; bunlar yalnızca ilk ad.
    val homeTitle = stringResource(R.string.homepage)
    val newTabTitle = stringResource(R.string.browser_new_tab)
    val privateTabTitle = stringResource(R.string.browser_private_tab)
    // Sekmeler ekran dönünce, dil değişince, alt çubukta başka sekmeye geçince ve süreç arka planda
    // kapatılınca da kalır (kayıtlı durum; AkisApp her alt sekmenin kayıtlı durumunu ayrı tutar).
    var tabs by rememberSaveable(stateSaver = TabsSaver) {
        mutableStateOf(listOf(BrowserTab(1L, homepage, homeTitle, incognito = false)))
    }
    var activeTabId by rememberSaveable { mutableLongStateOf(1L) }
    val currentTab = tabs.find { it.id == activeTabId } ?: tabs.first()

    // Gizli sekmeler ayrı WebView profilinde; WebView desteklemiyorsa hiç açılmaz.
    val privateSupported = remember { PrivateBrowsing.isSupported().also { if (it) PrivateBrowsing.cleanLeftoversOnce() } }
    LaunchedEffect(privateSupported) {
        if (!privateSupported && tabs.any { it.incognito }) {
            tabs = tabs.filterNot { it.incognito }.ifEmpty { listOf(BrowserTab(1L, homepage, homeTitle, incognito = false)) }
            if (tabs.none { it.id == activeTabId }) activeTabId = tabs.first().id
        }
    }
    // Son gizli sekme kapanınca (gizli WebView o ana kadar yok edilmiştir) profil verisi silinir.
    val hasPrivateTabs = tabs.any { it.incognito }
    LaunchedEffect(hasPrivateTabs) {
        if (!hasPrivateTabs && privateSupported) PrivateBrowsing.wipe()
    }

    /** WebView'ın geri çağrıları her an etkin olan sekmeyi okur (ilk bileşimdeki değeri değil). */
    fun activeTab(): BrowserTab = tabs.find { it.id == activeTabId } ?: tabs.first()

    // WebView'da şu an hangi sekmenin sayfası var; etkin sekme değişince onun adresi yüklenir.
    var shownTabId by remember { mutableStateOf<Long?>(null) }

    var addressInput by remember(activeTabId, currentTab.url) { mutableStateOf(currentTab.url) }
    var currentCert by remember { mutableStateOf<CertInfo?>(null) }
    var showCertSheet by remember { mutableStateOf(false) }
    var showMediaSheet by remember { mutableStateOf(false) }
    var showTabsSheet by remember { mutableStateOf(false) }
    var webViewRef by remember { mutableStateOf<WebView?>(null) }

    fun navigateTo(raw: String) {
        val trimmed = raw.trim()
        val dest = if (trimmed.startsWith("http://", true) || trimmed.startsWith("https://", true)) {
            trimmed
        } else if (trimmed.contains('.') && !trimmed.contains(' ')) {
            "https://$trimmed"
        } else {
            searchEngine.queryTemplate.format(URLEncoder.encode(trimmed, "UTF-8"))
        }
        tabs = tabs.map { if (it.id == currentTab.id) it.copy(url = dest, detectedMedia = emptyList()) else it }
        webViewRef?.loadUrl(dest)
    }

    LaunchedEffect(activeTabId, webViewRef) {
        val web = webViewRef ?: return@LaunchedEffect
        if (shownTabId != activeTabId) {
            web.loadUrl(currentTab.url)
            shownTabId = activeTabId
        }
    }

    Column(Modifier.fillMaxSize()) {
        // Üst adres çubuğu + kilit simgesi + sekme düğmesi + gizli sekme rozeti
        Row(
            Modifier.fillMaxWidth().padding(horizontal = 8.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            IconButton(onClick = { showCertSheet = true }) {
                Icon(
                    if (currentTab.url.startsWith("https://", true)) Icons.Default.Lock else Icons.Default.LockOpen,
                    contentDescription = stringResource(R.string.browser_cert_details),
                )
            }
            OutlinedTextField(
                value = addressInput,
                onValueChange = { addressInput = it },
                singleLine = true,
                placeholder = { Text(stringResource(if (currentTab.incognito) R.string.browser_private_hint else R.string.browser_address_hint)) },
                modifier = Modifier.weight(1f),
                trailingIcon = {
                    IconButton(onClick = { navigateTo(addressInput) }) {
                        Icon(Icons.AutoMirrored.Filled.ArrowForward, contentDescription = stringResource(R.string.browser_go))
                    }
                },
            )
            IconButton(onClick = { showTabsSheet = true }) {
                BadgedBox(badge = { Badge { Text("${tabs.size}") } }) {
                    Icon(
                        if (currentTab.incognito) Icons.Default.VisibilityOff else Icons.Default.Tab,
                        contentDescription = stringResource(R.string.browser_tabs),
                    )
                }
            }
        }

        // Q02: Sayfada HLS/DASH video bulununca öneri çubuğu
        if (currentTab.detectedMedia.isNotEmpty()) {
            Surface(color = MaterialTheme.colorScheme.primaryContainer, modifier = Modifier.fillMaxWidth()) {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween,
                ) {
                    Text(
                        stringResource(R.string.video_found, currentTab.detectedMedia.size),
                        style = MaterialTheme.typography.labelLarge,
                    )
                    FilledTonalButton(onClick = { showMediaSheet = true }) {
                        Text(stringResource(R.string.browser_pick_download))
                    }
                }
            }
        }

        // WebView: normal ve gizli sekmeler ayrı WebView'da (gizlisi ayrı profilde). Kip değişince
        // eski WebView yok edilir, yenisi etkin sekmenin adresini yükler.
        val privateMode = currentTab.incognito
        key(privateMode) {
            AndroidView(
                modifier = Modifier.weight(1f).fillMaxWidth(),
                onRelease = { web ->
                    if (webViewRef === web) webViewRef = null
                    web.destroy()
                },
                factory = { ctx ->
                    @SuppressLint("SetJavaScriptEnabled")
                    WebView(ctx).apply {
                        // Profil, WebView'da başka hiçbir şey yapılmadan önce seçilmeli.
                        if (privateMode) PrivateBrowsing.attach(this)
                        settings.javaScriptEnabled = true
                        settings.domStorageEnabled = true
                        setDownloadListener { dlUrl, _, _, _, _ ->
                            onDownloadRequested(dlUrl, title ?: "", activeTab().incognito)
                        }
                        webViewClient = object : WebViewClient() {
                            override fun shouldInterceptRequest(
                                view: WebView?,
                                request: WebResourceRequest?,
                            ): WebResourceResponse? {
                                val reqUrl = request?.url?.toString() ?: return null
                                if (adBlock.shouldBlock(reqUrl)) {
                                    return WebResourceResponse("text/plain", "utf-8", ByteArrayInputStream(ByteArray(0)))
                                }
                                val media = MediaSniffer.inspectRequest(
                                    rawUrl = reqUrl,
                                    contentType = request.requestHeaders["Accept"] ?: "",
                                    pageTitle = activeTab().title,
                                )
                                if (media != null) {
                                    view?.post {
                                        val id = activeTabId
                                        tabs = tabs.map { t ->
                                            if (t.id == id && t.detectedMedia.none { it.url == media.url }) {
                                                t.copy(detectedMedia = t.detectedMedia + media)
                                            } else t
                                        }
                                    }
                                }
                                return super.shouldInterceptRequest(view, request)
                            }

                            override fun onPageFinished(view: WebView?, url: String?) {
                                val cert: SslCertificate? = view?.certificate
                                // Yarıda kesilen yükleme boş adres bildirir; sekmenin adresi silinmesin.
                                val u = url?.takeIf { it.isNotBlank() && it != "about:blank" } ?: activeTab().url
                                currentCert = CertInfo(
                                    host = runCatching { java.net.URI(u).host ?: u }.getOrDefault(u),
                                    isHttps = u.startsWith("https://", true),
                                    issuedTo = cert?.issuedTo?.cName,
                                    issuedBy = cert?.issuedBy?.oName ?: cert?.issuedBy?.cName,
                                    validFromMillis = cert?.validNotBeforeDate?.time,
                                    validUntilMillis = cert?.validNotAfterDate?.time,
                                )
                                val id = activeTabId
                                tabs = tabs.map {
                                    if (it.id == id) it.copy(url = u, title = view?.title ?: u) else it
                                }
                            }
                        }
                        loadUrl(activeTab().url)
                        shownTabId = activeTabId
                        webViewRef = this
                    }
                },
            )
        }
    }

    // Q02: Kilit simgesinden bağlantı & sertifika ayrıntıları
    if (showCertSheet) {
        val df = DateFormat.getDateInstance(DateFormat.MEDIUM)
        ModalBottomSheet(onDismissRequest = { showCertSheet = false }) {
            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(stringResource(R.string.browser_cert_title), style = MaterialTheme.typography.titleMedium)
                val c = currentCert
                if (c == null) {
                    Text(stringResource(R.string.browser_not_loaded))
                } else {
                    Text(stringResource(R.string.browser_cert_host, c.host))
                    Text(stringResource(if (c.isHttps) R.string.browser_cert_https else R.string.browser_cert_http))
                    c.issuedTo?.let { Text(stringResource(R.string.browser_cert_issued_to, it)) }
                    c.issuedBy?.let { Text(stringResource(R.string.browser_cert_issuer, it)) }
                    c.validUntilMillis?.let { Text(stringResource(R.string.browser_cert_valid_until, df.format(Date(it)))) }
                }
                Text(pluralStringResource(R.plurals.browser_blocked, adBlock.ruleCount(), adBlock.blockedCount(), adBlock.ruleCount()))
                Spacer(Modifier.height(16.dp))
            }
        }
    }

    // Q02: Bulunan HLS/DASH videoları listesi
    if (showMediaSheet) {
        ModalBottomSheet(onDismissRequest = { showMediaSheet = false }) {
            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(stringResource(R.string.browser_media_title), style = MaterialTheme.typography.titleMedium)
                for (m in currentTab.detectedMedia) {
                    ListItem(
                        headlineContent = { Text(m.title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        supportingContent = {
                            Text(if (m.drmProtected) "${m.kind.name} · ${stringResource(R.string.drm_protected)}" else m.kind.name)
                        },
                        trailingContent = {
                            if (!m.drmProtected) {
                                Button(onClick = {
                                    showMediaSheet = false
                                    onDownloadRequested(m.url, m.title, currentTab.incognito)
                                }) { Text(stringResource(R.string.browser_download)) }
                            }
                        },
                    )
                }
                Spacer(Modifier.height(16.dp))
            }
        }
    }

    // Q02: Sekmeler (normal + gizli sekme + geçmiş/çerez temizleme)
    if (showTabsSheet) {
        ModalBottomSheet(onDismissRequest = { showTabsSheet = false }) {
            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    Button(onClick = {
                        val id = (tabs.maxOfOrNull { it.id } ?: 0L) + 1L
                        tabs = tabs + BrowserTab(id, homepage, newTabTitle, incognito = false)
                        activeTabId = id
                        showTabsSheet = false
                    }, modifier = Modifier.weight(1f)) { Text(newTabTitle) }
                    OutlinedButton(onClick = {
                        val id = (tabs.maxOfOrNull { it.id } ?: 0L) + 1L
                        tabs = tabs + BrowserTab(id, homepage, privateTabTitle, incognito = true)
                        activeTabId = id
                        showTabsSheet = false
                    }, enabled = privateSupported, modifier = Modifier.weight(1f)) { Text(privateTabTitle) }
                }
                if (!privateSupported) {
                    Text(stringResource(R.string.browser_private_unsupported), style = MaterialTheme.typography.bodySmall)
                }
                for (tab in tabs) {
                    ListItem(
                        headlineContent = { Text(tab.title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        supportingContent = { Text(if (tab.incognito) stringResource(R.string.browser_private_entry, tab.url) else tab.url, maxLines = 1) },
                        trailingContent = {
                            Row {
                                TextButton(onClick = {
                                    if (activeTabId == tab.id) webViewRef?.loadUrl(tab.url) else activeTabId = tab.id
                                    showTabsSheet = false
                                }) { Text(stringResource(R.string.browser_open)) }
                                if (tabs.size > 1) {
                                    IconButton(onClick = {
                                        tabs = tabs.filterNot { it.id == tab.id }
                                        if (activeTabId == tab.id) activeTabId = tabs.first().id
                                    }) { Icon(Icons.Default.Close, contentDescription = stringResource(R.string.browser_close_tab)) }
                                }
                            }
                        },
                    )
                }
                TextButton(onClick = {
                    CookieManager.getInstance().removeAllCookies(null)
                    WebStorage.getInstance().deleteAllData()
                    if (privateSupported) PrivateBrowsing.wipe()
                    webViewRef?.clearHistory()
                    webViewRef?.clearCache(true)
                    showTabsSheet = false
                }) { Text(stringResource(R.string.browser_clear_data)) }
                Spacer(Modifier.height(16.dp))
            }
        }
    }
}

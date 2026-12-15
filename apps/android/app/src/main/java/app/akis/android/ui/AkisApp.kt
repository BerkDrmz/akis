package app.akis.android.ui

import android.text.format.DateFormat
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.Send
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import app.akis.android.BuildConfig
import app.akis.android.R
import app.akis.android.core.*
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.Credentials
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.util.Date

private enum class BottomTab { DOWNLOADS, BROWSER, QUEUES, SETTINGS }

/**
 * Q01: Ana Android uygulaması.
 * - Alt çubuk: İndirmeler / Tarayıcı / Kuyruklar / Ayarlar (TalkBack erişilebilir)
 * - Alt sayfa (ModalBottomSheet) olarak ekleme akışı
 * - Çoklu seçim kipi, arama, silmede "Geri al" Snackbar'ı, 401 oturum açma diyaloğu,
 *   telefonun bölgesel tarih biçimi ve bildirimler.
 */
@OptIn(ExperimentalMaterial3Api::class, ExperimentalFoundationApi::class)
@Composable
fun AkisApp(
    initialSharedUrl: String?,
    onConsumedSharedUrl: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbarHostState = remember { SnackbarHostState() }
    val http = remember { OkHttpClient() }
    val adBlock = remember { AdBlockEngine() }
    val remoteClient = remember { RemoteSyncClient(http) }

    var activeTab by remember { mutableStateOf(BottomTab.DOWNLOADS) }
    var searchQuery by remember { mutableStateOf("") }
    var downloads by remember { mutableStateOf<List<DownloadItem>>(emptyList()) }
    var selectedIds by remember { mutableStateOf<Set<Long>>(emptySet()) }
    var showAddSheet by remember { mutableStateOf(false) }
    var draftUrl by remember { mutableStateOf("") }
    var authPromptFor by remember { mutableStateOf<DownloadItem?>(null) }

    var queues by remember {
        mutableStateOf(
            listOf(
                QueueItem(1L, "Ana kuyruk", maxConcurrent = 3),
                QueueItem(2L, "Gece kuyruğu", maxConcurrent = 2, scheduledHour = 2, scheduledMinute = 0),
            ),
        )
    }
    var pairedServers by remember { mutableStateOf<List<PairedServer>>(emptyList()) }
    var searchEngine by remember { mutableStateOf(SearchEngine.DUCKDUCKGO) }
    var homepage by remember { mutableStateOf("https://duckduckgo.com") }

    // Paylaşım niyeti (ACTION_SEND) gelince alt sayfayı aç.
    LaunchedEffect(initialSharedUrl) {
        if (!initialSharedUrl.isNullOrBlank()) {
            draftUrl = initialSharedUrl
            showAddSheet = true
            onConsumedSharedUrl()
        }
    }

    fun startHttpDownload(item: DownloadItem, basicAuthHeader: String? = null) {
        scope.launch {
            downloads = downloads.map {
                if (it.id == item.id) it.copy(status = DownloadStatus.RUNNING, errorMessage = null) else it
            }
            val result = withContext(Dispatchers.IO) {
                runCatching {
                    val reqBuilder = Request.Builder().url(item.url)
                    if (basicAuthHeader != null) reqBuilder.header("Authorization", basicAuthHeader)
                    http.newCall(reqBuilder.build()).execute().use { resp ->
                        if (resp.code == 401) {
                            return@runCatching item.copy(
                                status = DownloadStatus.AUTH_REQUIRED,
                                errorMessage = "HTTP 401",
                            )
                        }
                        if (!resp.isSuccessful) {
                            return@runCatching item.copy(
                                status = DownloadStatus.FAILED,
                                errorMessage = "HTTP ${resp.code}",
                            )
                        }
                        val total = resp.body?.contentLength()?.takeIf { it > 0 }
                        val outDir = context.getExternalFilesDir(null) ?: context.filesDir
                        val safeName = item.name.replace(Regex("[\\\\/:*?\"<>|]"), "_").ifBlank { "dosya.bin" }
                        val dest = File(outDir, safeName)
                        var copied = 0L
                        resp.body?.byteStream()?.use { inp ->
                            dest.outputStream().use { out ->
                                val buf = ByteArray(32 * 1024)
                                while (true) {
                                    val n = inp.read(buf)
                                    if (n <= 0) break
                                    out.write(buf, 0, n)
                                    copied += n
                                }
                            }
                        }
                        item.copy(
                            status = DownloadStatus.DONE,
                            downloadedBytes = copied,
                            totalBytes = total ?: copied,
                            localPath = dest.absolutePath,
                        )
                    }
                }.getOrElse { err ->
                    item.copy(status = DownloadStatus.FAILED, errorMessage = err.message ?: "Hata")
                }
            }
            downloads = downloads.map { if (it.id == item.id) result else it }
            when (result.status) {
                DownloadStatus.DONE -> NotificationHelper.notifyDownloadFinished(context, result)
                DownloadStatus.FAILED -> NotificationHelper.notifyDownloadFailed(context, result)
                DownloadStatus.AUTH_REQUIRED -> authPromptFor = result
                else -> {}
            }
        }
    }

    fun addDownload(url: String, customName: String, queueId: Long, isPrivate: Boolean, startNow: Boolean) {
        val clean = url.trim()
        if (clean.isEmpty()) return
        // Q03: Mağaza sürümü politikası kontrolü.
        if (StorePolicy.isBlockedInStoreBuild(clean, BuildConfig.IS_STORE_FLAVOR)) {
            scope.launch {
                snackbarHostState.showSnackbar(context.getString(R.string.store_blocked_source))
            }
            return
        }
        val nextId = (downloads.maxOfOrNull { it.id } ?: 0L) + 1L
        val inferred = customName.trim().ifEmpty {
            clean.substringAfterLast('/').substringBefore('?').ifBlank { "indirme-$nextId" }
        }
        val rec = DownloadItem(
            id = nextId,
            url = clean,
            name = inferred,
            status = if (startNow) DownloadStatus.RUNNING else DownloadStatus.QUEUED,
            queueId = queueId,
            isPrivate = isPrivate,
        )
        downloads = listOf(rec) + downloads
        if (startNow) startHttpDownload(rec)
    }

    fun deleteWithUndo(ids: Set<Long>) {
        if (ids.isEmpty()) return
        val removed = downloads.filter { it.id in ids }
        downloads = downloads.filterNot { it.id in ids }
        selectedIds = emptySet()
        scope.launch {
            val res = snackbarHostState.showSnackbar(
                message = context.getString(R.string.deleted_count, removed.size),
                actionLabel = context.getString(R.string.undo),
                duration = SnackbarDuration.Long,
            )
            if (res == SnackbarResult.ActionPerformed) {
                downloads = (removed + downloads).sortedByDescending { it.createdAtMillis }
            }
        }
    }

    val filtered = remember(downloads, searchQuery) {
        val q = searchQuery.trim().lowercase()
        if (q.isEmpty()) downloads else downloads.filter {
            it.name.lowercase().contains(q) || it.url.lowercase().contains(q)
        }
    }
    val dateFmt = remember(context) { DateFormat.getMediumDateFormat(context) }

    Scaffold(
        snackbarHost = { SnackbarHost(snackbarHostState) },
        floatingActionButton = {
            if (activeTab == BottomTab.DOWNLOADS) {
                val addLabel = stringResource(R.string.add_download)
                FloatingActionButton(
                    onClick = { showAddSheet = true },
                    modifier = Modifier.semantics { contentDescription = addLabel },
                ) {
                    Icon(Icons.Default.Add, contentDescription = null)
                }
            }
        },
        bottomBar = {
            NavigationBar {
                val tabs = listOf(
                    Triple(BottomTab.DOWNLOADS, R.string.tab_downloads, Icons.Default.Download),
                    Triple(BottomTab.BROWSER, R.string.tab_browser, Icons.Default.Public),
                    Triple(BottomTab.QUEUES, R.string.tab_queues, Icons.Default.Queue),
                    Triple(BottomTab.SETTINGS, R.string.tab_settings, Icons.Default.Settings),
                )
                for ((tab, titleRes, icon) in tabs) {
                    val title = stringResource(titleRes)
                    NavigationBarItem(
                        selected = activeTab == tab,
                        onClick = { activeTab = tab },
                        icon = { Icon(icon, contentDescription = null) },
                        label = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        modifier = Modifier.semantics { contentDescription = title },
                    )
                }
            }
        },
    ) { padding ->
        Box(Modifier.fillMaxSize().padding(padding)) {
            when (activeTab) {
                BottomTab.DOWNLOADS -> Column(Modifier.fillMaxSize()) {
                    if (selectedIds.isNotEmpty()) {
                        TopAppBar(
                            title = { Text("${selectedIds.size} seçili") },
                            navigationIcon = {
                                IconButton(onClick = { selectedIds = emptySet() }) {
                                    Icon(Icons.Default.Close, contentDescription = "Seçimi kapat")
                                }
                            },
                            actions = {
                                IconButton(onClick = { deleteWithUndo(selectedIds) }) {
                                    Icon(Icons.Default.Delete, contentDescription = "Sil")
                                }
                            },
                        )
                    } else {
                        OutlinedTextField(
                            value = searchQuery,
                            onValueChange = { searchQuery = it },
                            placeholder = { Text(stringResource(R.string.search_hint)) },
                            leadingIcon = { Icon(Icons.Default.Search, contentDescription = null) },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth().padding(12.dp),
                        )
                    }

                    if (filtered.isEmpty()) {
                        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                            Text("Henüz indirme yok · + ile ekleyin", style = MaterialTheme.typography.bodyMedium)
                        }
                    } else {
                        LazyColumn(Modifier.fillMaxSize()) {
                            items(filtered, key = { it.id }) { item ->
                                val isSelected = item.id in selectedIds
                                ListItem(
                                    modifier = Modifier
                                        .combinedClickable(
                                            onClick = {
                                                if (selectedIds.isNotEmpty()) {
                                                    selectedIds = if (isSelected) selectedIds - item.id else selectedIds + item.id
                                                } else if (item.status == DownloadStatus.AUTH_REQUIRED) {
                                                    authPromptFor = item
                                                }
                                            },
                                            onLongClick = { selectedIds = selectedIds + item.id },
                                        )
                                        .semantics {
                                            contentDescription = "${item.name}, ${item.status.name}"
                                        },
                                    headlineContent = { Text(item.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                                    supportingContent = {
                                        Text(
                                            "${item.status.name} · ${dateFmt.format(Date(item.createdAtMillis))}" +
                                                (item.errorMessage?.let { " · $it" } ?: ""),
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                        )
                                    },
                                    leadingContent = {
                                        if (selectedIds.isNotEmpty()) {
                                            Checkbox(
                                                checked = isSelected,
                                                onCheckedChange = { checked ->
                                                    selectedIds = if (checked) selectedIds + item.id else selectedIds - item.id
                                                },
                                            )
                                        } else {
                                            Icon(
                                                if (item.isPrivate) Icons.Default.VisibilityOff else Icons.Default.Description,
                                                contentDescription = null,
                                            )
                                        }
                                    },
                                    trailingContent = {
                                        Row {
                                            if (item.status == DownloadStatus.FAILED || item.status == DownloadStatus.PAUSED || item.status == DownloadStatus.QUEUED) {
                                                IconButton(onClick = { startHttpDownload(item) }) {
                                                    Icon(Icons.Default.PlayArrow, contentDescription = "Başlat")
                                                }
                                            }
                                            if (pairedServers.isNotEmpty()) {
                                                IconButton(onClick = {
                                                    scope.launch {
                                                        val srv = pairedServers.first()
                                                        val res = if (item.status == DownloadStatus.DONE && item.localPath != null) {
                                                            remoteClient.sendFileChunked(srv, File(item.localPath))
                                                        } else {
                                                            remoteClient.sendUrlOrMagnet(srv, item.url)
                                                        }
                                                        snackbarHostState.showSnackbar(
                                                            if (res.isSuccess) "${srv.name} cihazına gönderildi"
                                                            else "Gönderilemedi: ${res.exceptionOrNull()?.message}",
                                                        )
                                                    }
                                                }) {
                                                    Icon(Icons.AutoMirrored.Filled.Send, contentDescription = "Bilgisayara gönder")
                                                }
                                            }
                                            IconButton(onClick = { deleteWithUndo(setOf(item.id)) }) {
                                                Icon(Icons.Default.Delete, contentDescription = "Kaldır")
                                            }
                                        }
                                    },
                                )
                                HorizontalDivider()
                            }
                        }
                    }
                }

                BottomTab.BROWSER -> BrowserScreen(
                    adBlock = adBlock,
                    searchEngine = searchEngine,
                    homepage = homepage,
                    onDownloadRequested = { url, title, incognito ->
                        addDownload(url, title, 1L, incognito, true)
                        activeTab = BottomTab.DOWNLOADS
                    },
                )

                BottomTab.QUEUES -> QueuesScreen(
                    queues = queues,
                    onToggleQueue = { q ->
                        queues = queues.map { if (it.id == q.id) it.copy(running = !it.running) else it }
                    },
                    onScheduleQueue = { q, hour, min ->
                        val ok = QueueAlarmScheduler.scheduleQueue(context, q.id, hour, min)
                        if (ok) {
                            queues = queues.map {
                                if (it.id == q.id) it.copy(scheduledHour = hour, scheduledMinute = min) else it
                            }
                        }
                        ok
                    },
                )

                BottomTab.SETTINGS -> SettingsAndPairingScreen(
                    remoteClient = remoteClient,
                    pairedServers = pairedServers,
                    searchEngine = searchEngine,
                    homepage = homepage,
                    adBlock = adBlock,
                    onSearchEngineChange = { searchEngine = it },
                    onHomepageChange = { homepage = it },
                    onPaired = { srv -> pairedServers = pairedServers + srv },
                    onForgetServer = { srv ->
                        scope.launch {
                            remoteClient.forgetSelf(srv)
                            pairedServers = pairedServers.filterNot { it.id == srv.id }
                        }
                    },
                    onNotify = { msg -> scope.launch { snackbarHostState.showSnackbar(msg) } },
                )
            }
        }
    }

    // Q01: Alt sayfa (ModalBottomSheet) ekleme akışı
    if (showAddSheet) {
        var name by remember { mutableStateOf("") }
        var priv by remember { mutableStateOf(false) }
        var queueId by remember { mutableStateOf(1L) }
        ModalBottomSheet(onDismissRequest = { showAddSheet = false }) {
            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(stringResource(R.string.add_download), style = MaterialTheme.typography.titleMedium)
                OutlinedTextField(
                    value = draftUrl,
                    onValueChange = { draftUrl = it },
                    label = { Text("URL / magnet:?") },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("Dosya adı (isteğe bağlı)") },
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(checked = priv, onCheckedChange = { priv = it })
                    Text("Gizli indirme (çerezleri saklama)")
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = {
                            addDownload(draftUrl, name, queueId, priv, startNow = false)
                            draftUrl = ""
                            showAddSheet = false
                        },
                        modifier = Modifier.weight(1f),
                    ) { Text("Kuyruğa ekle") }
                    Button(
                        onClick = {
                            addDownload(draftUrl, name, queueId, priv, startNow = true)
                            draftUrl = ""
                            showAddSheet = false
                        },
                        modifier = Modifier.weight(1f),
                    ) { Text("Hemen indir") }
                }
                Spacer(Modifier.height(16.dp))
            }
        }
    }

    // Q01: 401 veren dosyada oturum açıp yeniden deneme
    authPromptFor?.let { target ->
        var user by remember { mutableStateOf("") }
        var pass by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { authPromptFor = null },
            title = { Text(stringResource(R.string.sign_in_title)) },
            text = {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(target.name, style = MaterialTheme.typography.bodySmall)
                    OutlinedTextField(value = user, onValueChange = { user = it }, label = { Text("Kullanıcı adı") })
                    OutlinedTextField(
                        value = pass,
                        onValueChange = { pass = it },
                        label = { Text("Parola") },
                        visualTransformation = PasswordVisualTransformation(),
                    )
                }
            },
            confirmButton = {
                Button(onClick = {
                    val header = Credentials.basic(user, pass)
                    authPromptFor = null
                    startHttpDownload(target, basicAuthHeader = header)
                }) { Text("Giriş yap ve yeniden dene") }
            },
            dismissButton = {
                TextButton(onClick = { authPromptFor = null }) { Text("Vazgeç") }
            },
        )
    }
}

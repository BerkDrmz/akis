package app.akis.android.ui

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.os.Build
import android.text.format.DateFormat
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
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
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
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
import kotlinx.coroutines.launch
import okhttp3.Credentials
import okhttp3.OkHttpClient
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
    val repo = remember { AkisRepository.get(context) }
    val appState by repo.state.collectAsState()
    val downloads = appState.downloads
    val queues = appState.queues

    var activeTab by rememberSaveable { mutableStateOf(BottomTab.DOWNLOADS) }
    // Her alt sekmenin kayıtlı durumu (ör. tarayıcı sekmeleri) başka sekmeye geçince de saklanır.
    val screenStates = rememberSaveableStateHolder()
    var searchQuery by remember { mutableStateOf("") }
    var selectedIds by remember { mutableStateOf<Set<Long>>(emptySet()) }
    var showAddSheet by remember { mutableStateOf(false) }
    var draftUrl by remember { mutableStateOf("") }
    var authPromptFor by remember { mutableStateOf<DownloadItem?>(null) }

    // Q03: Eşleşmeler kalıcı; belirteç Keystore anahtarıyla şifreli saklanır.
    val pairing = remember { PairingStore.get(context) }
    val pairedServers by pairing.servers.collectAsState()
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

    // 401 dönen indirme için oturum açma penceresi.
    LaunchedEffect(repo) {
        repo.authNeeded.collect { id -> authPromptFor = repo.state.value.downloads.firstOrNull { it.id == id } }
    }

    val notifPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { }

    fun addDownload(url: String, customName: String, queueId: Long, isPrivate: Boolean, startNow: Boolean) {
        val clean = url.trim()
        if (clean.isEmpty()) return
        // Biten / başarısız indirme ve ilerleme bildirimleri için (Android 13+); izin yoksa sorulur, iki retten sonra sistem artık sormaz.
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            notifPermission.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
        // Q03: Mağaza sürümü politikası kontrolü.
        if (StorePolicy.isBlockedInStoreBuild(clean, BuildConfig.IS_STORE_FLAVOR)) {
            scope.launch {
                snackbarHostState.showSnackbar(context.getString(R.string.store_blocked_source))
            }
            return
        }
        repo.add(clean, customName, queueId, isPrivate, startNow)
    }

    fun deleteWithUndo(ids: Set<Long>) {
        if (ids.isEmpty()) return
        val removed = repo.remove(ids)
        selectedIds = emptySet()
        scope.launch {
            val res = snackbarHostState.showSnackbar(
                message = context.getString(R.string.deleted_count, removed.size),
                actionLabel = context.getString(R.string.undo),
                duration = SnackbarDuration.Long,
            )
            if (res == SnackbarResult.ActionPerformed) repo.restore(removed)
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
            screenStates.SaveableStateProvider(activeTab.name) {
                when (activeTab) {
                    BottomTab.DOWNLOADS -> Column(Modifier.fillMaxSize()) {
                        if (selectedIds.isNotEmpty()) {
                            TopAppBar(
                                title = { Text(stringResource(R.string.selected_count, selectedIds.size)) },
                                navigationIcon = {
                                    IconButton(onClick = { selectedIds = emptySet() }) {
                                        Icon(Icons.Default.Close, contentDescription = stringResource(R.string.close_selection))
                                    }
                                },
                                actions = {
                                    IconButton(onClick = { deleteWithUndo(selectedIds) }) {
                                        Icon(Icons.Default.Delete, contentDescription = stringResource(R.string.delete))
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
                                Text(stringResource(R.string.empty_list), style = MaterialTheme.typography.bodyMedium)
                            }
                        } else {
                            LazyColumn(Modifier.fillMaxSize()) {
                                items(filtered, key = { it.id }) { item ->
                                    val isSelected = item.id in selectedIds
                                    val statusText = statusLabel(item)
                                    ListItem(
                                        modifier = Modifier
                                            .combinedClickable(
                                                onClick = {
                                                    if (selectedIds.isNotEmpty()) {
                                                        selectedIds = if (isSelected) selectedIds - item.id else selectedIds + item.id
                                                    } else if (item.status == DownloadStatus.AUTH_REQUIRED) {
                                                        authPromptFor = item
                                                    } else if (item.status == DownloadStatus.DONE) {
                                                        val uri = repo.targets.shareUri(item)
                                                        val opened = uri != null && runCatching {
                                                            context.startActivity(
                                                                Intent(Intent.ACTION_VIEW)
                                                                    .setDataAndType(uri, repo.targets.mimeType(item))
                                                                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK),
                                                            )
                                                        }.isSuccess
                                                        if (!opened) {
                                                            scope.launch {
                                                                snackbarHostState.showSnackbar(
                                                                    context.getString(if (uri == null) R.string.file_missing else R.string.no_app_to_open),
                                                                )
                                                            }
                                                        }
                                                    }
                                                },
                                                onLongClick = { selectedIds = selectedIds + item.id },
                                            )
                                            .semantics {
                                                contentDescription = "${item.name}, $statusText"
                                            },
                                        headlineContent = { Text(item.name, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                                        supportingContent = {
                                            Column {
                                                Text(
                                                    "$statusText · ${dateFmt.format(Date(item.createdAtMillis))}" +
                                                        (item.errorMessage?.let { " · $it" } ?: ""),
                                                    maxLines = 1,
                                                    overflow = TextOverflow.Ellipsis,
                                                )
                                                if (item.status == DownloadStatus.RUNNING) {
                                                    val total = item.totalBytes
                                                    if (total != null && total > 0) {
                                                        LinearProgressIndicator(
                                                            progress = { (item.downloadedBytes.toFloat() / total).coerceIn(0f, 1f) },
                                                            modifier = Modifier.fillMaxWidth().padding(top = 4.dp),
                                                        )
                                                    } else {
                                                        LinearProgressIndicator(Modifier.fillMaxWidth().padding(top = 4.dp))
                                                    }
                                                }
                                            }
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
                                                    IconButton(onClick = { repo.start(item.id) }) {
                                                        Icon(Icons.Default.PlayArrow, contentDescription = stringResource(R.string.start))
                                                    }
                                                }
                                                if (item.status == DownloadStatus.RUNNING) {
                                                    IconButton(onClick = { repo.pause(item.id) }) {
                                                        Icon(Icons.Default.Pause, contentDescription = stringResource(R.string.pause))
                                                    }
                                                }
                                                if (pairedServers.isNotEmpty()) {
                                                    IconButton(onClick = {
                                                        scope.launch {
                                                            val srv = pairedServers.first()
                                                            val size = repo.targets.size(item)
                                                            val res = if (item.status == DownloadStatus.DONE && size >= 0) {
                                                                remoteClient.sendFileChunked(srv, item.name, size) {
                                                                    repo.targets.openInput(item) ?: throw java.io.FileNotFoundException(item.name)
                                                                }
                                                            } else {
                                                                remoteClient.sendUrlOrMagnet(srv, item.url)
                                                            }
                                                            snackbarHostState.showSnackbar(
                                                                if (res.isSuccess) context.getString(R.string.send_done, srv.name)
                                                                else context.getString(R.string.send_failed, remoteErrorText(context, res.exceptionOrNull())),
                                                            )
                                                        }
                                                    }) {
                                                        Icon(Icons.AutoMirrored.Filled.Send, contentDescription = "Bilgisayara gönder")
                                                    }
                                                }
                                                IconButton(onClick = { deleteWithUndo(setOf(item.id)) }) {
                                                    Icon(Icons.Default.Delete, contentDescription = stringResource(R.string.remove))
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
                            addDownload(url, title, QueueEngine.MAIN_QUEUE_ID, incognito, true)
                            activeTab = BottomTab.DOWNLOADS
                        },
                    )

                    BottomTab.QUEUES -> QueuesScreen(
                        queues = queues,
                        downloads = downloads,
                        onToggleQueue = { q -> if (q.running) repo.stopQueue(q.id) else repo.startQueue(q.id) },
                        onScheduleQueue = { q, hour, min -> repo.setSchedule(q.id, hour, min) },
                        onClearSchedule = { q -> repo.clearSchedule(q.id) },
                        onMaxConcurrent = { q, n -> repo.setMaxConcurrent(q.id, n) },
                        onAddQueue = { name -> repo.addQueue(name) },
                        onDeleteQueue = { q -> repo.deleteQueue(q.id) },
                    )

                    BottomTab.SETTINGS -> SettingsAndPairingScreen(
                        remoteClient = remoteClient,
                        pairedServers = pairedServers,
                        searchEngine = searchEngine,
                        homepage = homepage,
                        adBlock = adBlock,
                        onSearchEngineChange = { searchEngine = it },
                        onHomepageChange = { homepage = it },
                        onPaired = { srv ->
                            // Aynı bilgisayarla eski eşleşme varsa onun kaydı bilgisayardan da silinir.
                            val replaced = pairing.add(srv)
                            replaced.filter { it.id != srv.id }.forEach { old -> scope.launch { remoteClient.forgetSelf(old) } }
                        },
                        onForgetServer = { srv ->
                            pairing.remove(srv.id)
                            scope.launch { remoteClient.forgetSelf(srv) }
                        },
                        onNotify = { msg -> scope.launch { snackbarHostState.showSnackbar(msg) } },
                    )
                }
            }
        }
    }

    // Q01: Alt sayfa (ModalBottomSheet) ekleme akışı
    if (showAddSheet) {
        var name by remember { mutableStateOf("") }
        var priv by remember { mutableStateOf(false) }
        var queueId by remember { mutableStateOf(QueueEngine.MAIN_QUEUE_ID) }
        ModalBottomSheet(onDismissRequest = { showAddSheet = false }) {
            Column(Modifier.fillMaxWidth().padding(16.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(stringResource(R.string.add_download), style = MaterialTheme.typography.titleMedium)
                OutlinedTextField(
                    value = draftUrl,
                    onValueChange = { draftUrl = it },
                    label = { Text(stringResource(R.string.url_label)) },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text(stringResource(R.string.file_name_optional)) },
                    modifier = Modifier.fillMaxWidth(),
                )
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(checked = priv, onCheckedChange = { priv = it })
                    Text(stringResource(R.string.private_download))
                }
                if (queues.size > 1) {
                    Text(stringResource(R.string.queue_label), style = MaterialTheme.typography.labelLarge)
                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        for (q in queues) {
                            FilterChip(
                                selected = queueId == q.id,
                                onClick = { queueId = q.id },
                                label = { Text(q.displayName(context), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                            )
                        }
                    }
                }
                Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(
                        onClick = {
                            addDownload(draftUrl, name, queueId, priv, startNow = false)
                            draftUrl = ""
                            showAddSheet = false
                        },
                        modifier = Modifier.weight(1f),
                    ) { Text(stringResource(R.string.add_to_queue)) }
                    Button(
                        onClick = {
                            addDownload(draftUrl, name, queueId, priv, startNow = true)
                            draftUrl = ""
                            showAddSheet = false
                        },
                        modifier = Modifier.weight(1f),
                    ) { Text(stringResource(R.string.download_now)) }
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
                    OutlinedTextField(value = user, onValueChange = { user = it }, label = { Text(stringResource(R.string.user_name)) })
                    OutlinedTextField(
                        value = pass,
                        onValueChange = { pass = it },
                        label = { Text(stringResource(R.string.password)) },
                        visualTransformation = PasswordVisualTransformation(),
                    )
                }
            },
            confirmButton = {
                Button(onClick = {
                    val header = Credentials.basic(user, pass)
                    authPromptFor = null
                    repo.start(target.id, basicAuthHeader = header)
                }) { Text(stringResource(R.string.sign_in_retry)) }
            },
            dismissButton = {
                TextButton(onClick = { authPromptFor = null }) { Text(stringResource(R.string.cancel)) }
            },
        )
    }
}

private fun partialPercent(item: DownloadItem): Int? {
    val total = item.totalBytes ?: return null
    if (total <= 0 || item.downloadedBytes <= 0 || item.downloadedBytes >= total) return null
    return (item.downloadedBytes * 100 / total).toInt()
}

@Composable
private fun statusLabel(item: DownloadItem): String = when (item.status) {
    DownloadStatus.QUEUED -> stringResource(R.string.status_queued)
    DownloadStatus.RUNNING -> {
        val total = item.totalBytes
        if (total != null && total > 0) {
            stringResource(R.string.status_running_percent, (item.downloadedBytes * 100 / total).toInt())
        } else {
            stringResource(R.string.status_running)
        }
    }
    DownloadStatus.PAUSED -> partialPercent(item)?.let { stringResource(R.string.status_paused_percent, it) }
        ?: stringResource(R.string.status_paused)
    DownloadStatus.DONE -> stringResource(R.string.status_done)
    DownloadStatus.FAILED -> partialPercent(item)?.let { stringResource(R.string.status_failed_percent, it) }
        ?: stringResource(R.string.status_failed)
    DownloadStatus.AUTH_REQUIRED -> stringResource(R.string.status_auth)
}

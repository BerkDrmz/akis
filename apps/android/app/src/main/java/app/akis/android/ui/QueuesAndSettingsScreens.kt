package app.akis.android.ui

import android.content.pm.PackageManager
import android.Manifest
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.akis.android.BuildConfig
import app.akis.android.R
import app.akis.android.core.*
import com.google.zxing.client.android.Intents
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import kotlinx.coroutines.launch

/** Q01: Kuyruklar: başlat / durdur, aynı anda indirme sayısı, günlük başlama saati, ekle / sil. */
@Composable
fun QueuesScreen(
    queues: List<QueueItem>,
    downloads: List<DownloadItem>,
    onToggleQueue: (QueueItem) -> Unit,
    onScheduleQueue: (QueueItem, Int, Int) -> Boolean,
    onClearSchedule: (QueueItem) -> Unit,
    onMaxConcurrent: (QueueItem, Int) -> Unit,
    onAddQueue: (String) -> Unit,
    onDeleteQueue: (QueueItem) -> Unit,
) {
    val context = LocalContext.current
    var hasExactAlarm by remember { mutableStateOf(QueueAlarmScheduler.canScheduleExact(context)) }
    // Ayarlardan izin verilip dönülünce kartı gizle.
    val lifecycle = androidx.lifecycle.compose.LocalLifecycleOwner.current.lifecycle
    DisposableEffect(lifecycle) {
        val obs = androidx.lifecycle.LifecycleEventObserver { _, e ->
            if (e == androidx.lifecycle.Lifecycle.Event.ON_RESUME) {
                hasExactAlarm = QueueAlarmScheduler.canScheduleExact(context)
            }
        }
        lifecycle.addObserver(obs)
        onDispose { lifecycle.removeObserver(obs) }
    }
    var showNewQueue by remember { mutableStateOf(false) }
    var deleting by remember { mutableStateOf<QueueItem?>(null) }

    Column(Modifier.fillMaxSize().padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (!hasExactAlarm) {
            Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer)) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(stringResource(R.string.exact_alarm_required), style = MaterialTheme.typography.bodyMedium)
                    Button(onClick = {
                        context.startActivity(QueueAlarmScheduler.exactAlarmSettingsIntent(context))
                    }) { Text(stringResource(R.string.grant_alarm)) }
                }
            }
        }
        LazyColumn(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            items(queues, key = { it.id }) { q ->
                val inQueue = downloads.filter { it.queueId == q.id }
                val waiting = inQueue.count { it.status == DownloadStatus.QUEUED }
                val running = inQueue.count { it.status == DownloadStatus.RUNNING }
                Card(Modifier.fillMaxWidth()) {
                    Column(Modifier.fillMaxWidth().padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Column(Modifier.weight(1f)) {
                                Text(q.displayName(context), style = MaterialTheme.typography.titleMedium)
                                Text(
                                    stringResource(R.string.queue_counts, running, waiting),
                                    style = MaterialTheme.typography.bodySmall,
                                )
                            }
                            if (q.id != QueueEngine.MAIN_QUEUE_ID) {
                                IconButton(onClick = { deleting = q }) {
                                    Icon(Icons.Default.Delete, contentDescription = stringResource(R.string.delete_queue))
                                }
                            }
                            Button(onClick = { onToggleQueue(q) }) {
                                Text(stringResource(if (q.running) R.string.stop else R.string.start))
                            }
                        }
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                            Text(
                                stringResource(R.string.max_concurrent, q.maxConcurrent),
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.weight(1f),
                            )
                            val less = stringResource(R.string.decrease)
                            val more = stringResource(R.string.increase)
                            IconButton(
                                onClick = { onMaxConcurrent(q, q.maxConcurrent - 1) },
                                enabled = q.maxConcurrent > 1,
                            ) { Icon(Icons.Default.Remove, contentDescription = less) }
                            IconButton(
                                onClick = { onMaxConcurrent(q, q.maxConcurrent + 1) },
                                enabled = q.maxConcurrent < QueueEngine.MAX_CONCURRENT_LIMIT,
                            ) { Icon(Icons.Default.Add, contentDescription = more) }
                        }
                        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            val h = q.scheduledHour
                            val m = q.scheduledMinute
                            Text(
                                if (h != null && m != null) {
                                    stringResource(
                                        R.string.scheduled_at,
                                        android.text.format.DateFormat.getTimeFormat(context).format(
                                            java.util.Calendar.getInstance().apply {
                                                set(java.util.Calendar.HOUR_OF_DAY, h)
                                                set(java.util.Calendar.MINUTE, m)
                                            }.time,
                                        ),
                                    )
                                } else {
                                    stringResource(R.string.not_scheduled)
                                },
                                style = MaterialTheme.typography.bodyMedium,
                                modifier = Modifier.weight(1f),
                            )
                            OutlinedButton(
                                enabled = hasExactAlarm,
                                onClick = {
                                    android.app.TimePickerDialog(
                                        context,
                                        { _, hour, minute -> onScheduleQueue(q, hour, minute) },
                                        h ?: 2,
                                        m ?: 0,
                                        android.text.format.DateFormat.is24HourFormat(context),
                                    ).show()
                                },
                            ) {
                                Icon(Icons.Default.Alarm, contentDescription = null)
                                Spacer(Modifier.width(6.dp))
                                Text(stringResource(R.string.set_time))
                            }
                            if (h != null && m != null) {
                                TextButton(onClick = { onClearSchedule(q) }) { Text(stringResource(R.string.clear_schedule)) }
                            }
                        }
                    }
                }
            }
        }
        OutlinedButton(onClick = { showNewQueue = true }, modifier = Modifier.fillMaxWidth()) {
            Icon(Icons.Default.Add, contentDescription = null)
            Spacer(Modifier.width(6.dp))
            Text(stringResource(R.string.new_queue))
        }
    }

    if (showNewQueue) {
        var name by remember { mutableStateOf("") }
        AlertDialog(
            onDismissRequest = { showNewQueue = false },
            title = { Text(stringResource(R.string.new_queue)) },
            text = {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text(stringResource(R.string.queue_name)) },
                    singleLine = true,
                )
            },
            confirmButton = {
                Button(
                    enabled = name.isNotBlank(),
                    onClick = {
                        onAddQueue(name)
                        showNewQueue = false
                    },
                ) { Text(stringResource(R.string.create)) }
            },
            dismissButton = { TextButton(onClick = { showNewQueue = false }) { Text(stringResource(R.string.cancel)) } },
        )
    }

    deleting?.let { q ->
        AlertDialog(
            onDismissRequest = { deleting = null },
            title = { Text(stringResource(R.string.delete_queue)) },
            text = { Text(stringResource(R.string.delete_queue_body, q.displayName(context))) },
            confirmButton = {
                Button(onClick = {
                    onDeleteQueue(q)
                    deleting = null
                }) { Text(stringResource(R.string.delete)) }
            },
            dismissButton = { TextButton(onClick = { deleting = null }) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

/** Q01 + Q02 + Q03: Ayarlar, Tarayıcı Politikaları ve Bilgisayarla Eşleştirme / Cihaza Gönder (N03). */
/**
 * Bilgisayara bağlanırken çıkan hatanın kullanıcıya gösterilecek metni. Bilinen nedenler
 * (parmak izi uyuşmazlığı, yeniden eşleştirme gereği, bilgisayara ulaşılamaması) dile göre
 * yazılır; diğerlerinde hatanın kendi iletisi gösterilir.
 */
fun remoteErrorText(context: android.content.Context, err: Throwable?): String {
    var e = err
    while (e != null) {
        when (e) {
            is CertPinning.PinMismatchException -> return context.getString(R.string.remote_err_pin_mismatch)
            is RemoteSyncClient.RepairNeededException -> return context.getString(R.string.remote_err_repair)
            is java.net.ConnectException, is java.net.SocketTimeoutException, is java.net.UnknownHostException,
            is java.net.NoRouteToHostException -> return context.getString(R.string.remote_err_unreachable)
        }
        e = e.cause
    }
    return err?.message ?: err?.javaClass?.simpleName.orEmpty()
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsAndPairingScreen(
    remoteClient: RemoteSyncClient,
    pairedServers: List<PairedServer>,
    searchEngine: SearchEngine,
    homepage: String,
    adBlock: AdBlockEngine,
    onSearchEngineChange: (SearchEngine) -> Unit,
    onHomepageChange: (String) -> Unit,
    onPaired: (PairedServer) -> Unit,
    onForgetServer: (PairedServer) -> Unit,
    onNotify: (String) -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val discovery = remember { NsdDiscoveryController(context) }

    var discovered by remember { mutableStateOf<List<DiscoveredDevice>>(emptyList()) }
    var serverUrl by remember { mutableStateOf("") }
    var pairingCode by remember { mutableStateOf("") }
    var fingerprint by remember { mutableStateOf("") }
    var qrUriInput by remember { mutableStateOf("") }
    var adBlockOn by remember { mutableStateOf(adBlock.enabled) }
    var homeInput by remember(homepage) { mutableStateOf(homepage) }

    /** QR bağlantısı Akış eşleştirme bağlantısıysa alanları doldurur. */
    fun applyPairingQr(text: String): Boolean {
        val parsed = RemoteSyncClient.parsePairingUri(text) ?: return false
        serverUrl = parsed.baseUrl
        pairingCode = parsed.code
        parsed.fingerprint?.let { fp -> fingerprint = CertPinning.display(fp) }
        return true
    }

    // Q03: QR kamerayla okunur (ZXing). Kamera izni yalnızca taramaya basılınca istenir; okunan
    // bilgiler alanlara dolar, eşleştirmeyi kullanıcı parmak izine bakıp kendisi başlatır.
    val hasCamera = remember { context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY) }
    val scanLauncher = rememberLauncherForActivityResult(ScanContract()) { result ->
        val text = result.contents
        when {
            text == null && result.originalIntent?.hasExtra(Intents.Scan.MISSING_CAMERA_PERMISSION) == true ->
                onNotify(context.getString(R.string.pair_scan_no_permission))
            text == null -> Unit
            applyPairingQr(text) -> {
                qrUriInput = text
                onNotify(context.getString(R.string.pair_scan_done))
            }
            else -> onNotify(context.getString(R.string.pair_scan_not_akis))
        }
    }
    fun scanOptions() = ScanOptions()
        .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
        .setPrompt(context.getString(R.string.pair_scan_prompt))
        .setBeepEnabled(false)
        .setOrientationLocked(false)
    // İzni tarayıcıdan önce biz isteriz; reddedilirse kitaplığın yanıltıcı "kamera sorunu" uyarısı çıkmaz.
    val cameraPermission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        if (granted) scanLauncher.launch(scanOptions()) else onNotify(context.getString(R.string.pair_scan_no_permission))
    }

    // N03: Yalnızca gönderme/eşleştirme ekranı açıkken LAN keşfi başlat; kapanınca 60 sn sonra durdur.
    DisposableEffect(Unit) {
        discovery.startDiscovery { dev ->
            if (discovered.none { it.host == dev.host && it.port == dev.port }) {
                discovered = discovered + dev
            }
        }
        onDispose { discovery.scheduleStopAfterLinger() }
    }

    Column(
        Modifier.fillMaxSize().verticalScroll(rememberScrollState()).padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp),
    ) {
        // Sürüm ve mağaza politikası bilgisi (Q03)
        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text("Akış Android ${BuildConfig.VERSION_NAME}", style = MaterialTheme.typography.titleMedium)
                Text(
                    if (BuildConfig.IS_STORE_FLAVOR) {
                        stringResource(R.string.settings_flavor_store)
                    } else {
                        stringResource(R.string.settings_flavor_direct)
                    },
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        }

        // Q03 / N03: Bilgisayarla Eşleştir ve Gönder
        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(stringResource(R.string.pair_computer), style = MaterialTheme.typography.titleMedium)
                Text(
                    stringResource(R.string.pair_discovery_id, discovery.ephemeralId),
                    style = MaterialTheme.typography.bodySmall,
                )

                if (discovered.isNotEmpty()) {
                    for (d in discovered) {
                        OutlinedButton(onClick = { serverUrl = RemoteSyncClient.httpsBase(d.host, d.port) }) {
                            Text("${d.serviceName} (${d.host}:${d.port})")
                        }
                    }
                }

                if (hasCamera) {
                    FilledTonalButton(onClick = {
                        val granted = ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                            PackageManager.PERMISSION_GRANTED
                        if (granted) scanLauncher.launch(scanOptions()) else cameraPermission.launch(Manifest.permission.CAMERA)
                    }) {
                        Icon(Icons.Default.QrCodeScanner, contentDescription = null)
                        Spacer(Modifier.width(8.dp))
                        Text(stringResource(R.string.pair_scan))
                    }
                }
                OutlinedTextField(
                    value = qrUriInput,
                    onValueChange = {
                        qrUriInput = it
                        applyPairingQr(it)
                    },
                    label = { Text(stringResource(R.string.pair_qr_uri)) },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = serverUrl,
                    onValueChange = { serverUrl = it },
                    label = { Text(stringResource(R.string.pair_address)) },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = pairingCode,
                    onValueChange = { pairingCode = it },
                    label = { Text(stringResource(R.string.pair_code)) },
                    modifier = Modifier.fillMaxWidth(),
                )
                // N01: Bağlantı bu parmak izine sabitlenir; QR yapıştırılınca kendiliğinden dolar.
                OutlinedTextField(
                    value = fingerprint,
                    onValueChange = { fingerprint = it },
                    label = { Text(stringResource(R.string.pair_fingerprint)) },
                    supportingText = { Text(stringResource(R.string.pair_fingerprint_hint)) },
                    isError = fingerprint.isNotBlank() && CertPinning.normalize(fingerprint) == null,
                    textStyle = MaterialTheme.typography.bodySmall,
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(
                    onClick = {
                        scope.launch {
                            val res = remoteClient.pair(serverUrl, pairingCode, context.getString(R.string.pair_device_name), fingerprint)
                            res.onSuccess { srv ->
                                onPaired(srv)
                                pairingCode = ""
                                qrUriInput = ""
                                fingerprint = ""
                                onNotify(context.getString(R.string.pair_done, srv.name))
                            }.onFailure { err ->
                                onNotify(context.getString(R.string.pair_failed, remoteErrorText(context, err)))
                            }
                        }
                    },
                    enabled = RemoteSyncClient.normalizeBaseUrl(serverUrl) != null && pairingCode.length == 6 &&
                        CertPinning.normalize(fingerprint) != null,
                ) { Text(stringResource(R.string.pair_button)) }

                for (srv in pairedServers) {
                    HorizontalDivider()
                    Row(
                        Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text(srv.name, style = MaterialTheme.typography.bodyMedium)
                            Text(srv.baseUrl, style = MaterialTheme.typography.bodySmall)
                        }
                        TextButton(onClick = { onForgetServer(srv) }) {
                            Text(stringResource(R.string.forget_device))
                        }
                    }
                }
            }
        }

        // Q02: Tarayıcı ayarları (arama motoru, ana sayfa, reklam engelleyici)
        Card(Modifier.fillMaxWidth()) {
            Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                Text(stringResource(R.string.browser_settings), style = MaterialTheme.typography.titleMedium)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Switch(checked = adBlockOn, onCheckedChange = {
                        adBlockOn = it
                        adBlock.enabled = it
                    })
                    Spacer(Modifier.width(8.dp))
                    Text(pluralStringResource(R.plurals.adblock_with_rules, adBlock.ruleCount(), adBlock.ruleCount()))
                }
                OutlinedTextField(
                    value = homeInput,
                    onValueChange = { homeInput = it },
                    label = { Text(stringResource(R.string.homepage)) },
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(onClick = {
                    onHomepageChange(homeInput.trim())
                    onNotify(context.getString(R.string.homepage_saved))
                }) { Text(stringResource(R.string.homepage_save)) }

                Text(stringResource(R.string.search_engine), style = MaterialTheme.typography.labelLarge)
                // Dar ekranda sığmayan seçenekler alt satıra geçer.
                FlowRow(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    for (engine in SearchEngine.entries) {
                        FilterChip(
                            selected = searchEngine == engine,
                            onClick = { onSearchEngineChange(engine) },
                            label = { Text(engine.label) },
                        )
                    }
                }
            }
        }
    }
}

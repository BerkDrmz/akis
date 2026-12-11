package app.akis.android.ui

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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import app.akis.android.BuildConfig
import app.akis.android.R
import app.akis.android.core.*
import kotlinx.coroutines.launch

/** Q01: Kuyruklar ve tam alarm izniyle zamanlama ekranı. */
@Composable
fun QueuesScreen(
    queues: List<QueueItem>,
    onToggleQueue: (QueueItem) -> Unit,
    onScheduleQueue: (QueueItem, Int, Int) -> Boolean,
) {
    val context = LocalContext.current
    val hasExactAlarm = remember { QueueAlarmScheduler.canScheduleExact(context) }

    Column(Modifier.fillMaxSize().padding(12.dp), verticalArrangement = Arrangement.spacedBy(10.dp)) {
        if (!hasExactAlarm) {
            Card(colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.secondaryContainer)) {
                Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(stringResource(R.string.exact_alarm_required), style = MaterialTheme.typography.bodyMedium)
                    Button(onClick = {
                        context.startActivity(QueueAlarmScheduler.exactAlarmSettingsIntent(context))
                    }) { Text("Alarm izni ver") }
                }
            }
        }
        LazyColumn(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            items(queues, key = { it.id }) { q ->
                Card(Modifier.fillMaxWidth()) {
                    Row(
                        Modifier.fillMaxWidth().padding(12.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween,
                    ) {
                        Column(Modifier.weight(1f)) {
                            Text(q.name, style = MaterialTheme.typography.titleMedium)
                            val sched = if (q.scheduledHour != null && q.scheduledMinute != null) {
                                " · Zamanlı %02d:%02d".format(q.scheduledHour, q.scheduledMinute)
                            } else ""
                            Text("Aynı anda: ${q.maxConcurrent}$sched", style = MaterialTheme.typography.bodySmall)
                        }
                        Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                            OutlinedButton(onClick = { onScheduleQueue(q, 2, 0) }) {
                                Icon(Icons.Default.Alarm, contentDescription = null)
                            }
                            Button(onClick = { onToggleQueue(q) }) {
                                Text(if (q.running) "Durdur" else "Başlat")
                            }
                        }
                    }
                }
            }
        }
    }
}

/** Q01 + Q02 + Q03: Ayarlar, Tarayıcı Politikaları ve Bilgisayarla Eşleştirme / Cihaza Gönder (N03). */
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
    var serverUrl by remember { mutableStateOf("http://192.168.1.10:8463") }
    var pairingCode by remember { mutableStateOf("") }
    var qrUriInput by remember { mutableStateOf("") }
    var adBlockOn by remember { mutableStateOf(adBlock.enabled) }
    var homeInput by remember(homepage) { mutableStateOf(homepage) }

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
                        "Dağıtım: Mağaza sürümü (kısıtlı video kaynakları engelli; bilgisayardan dosya aktarımı açık)"
                    } else {
                        "Dağıtım: Doğrudan sürüm (tüm kaynaklar açık)"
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
                    "LAN keşif kimliği (bu oturuma özel): ${discovery.ephemeralId} (_akis._tcp)",
                    style = MaterialTheme.typography.bodySmall,
                )

                if (discovered.isNotEmpty()) {
                    for (d in discovered) {
                        OutlinedButton(onClick = { serverUrl = "http://${d.host}:${d.port}" }) {
                            Text("${d.serviceName} (${d.host}:${d.port})")
                        }
                    }
                }

                OutlinedTextField(
                    value = qrUriInput,
                    onValueChange = {
                        qrUriInput = it
                        RemoteSyncClient.parsePairingUri(it)?.let { parsed ->
                            serverUrl = parsed.baseUrl
                            pairingCode = parsed.code
                        }
                    },
                    label = { Text("QR URI yapıştır (akis://pair?...)") },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = serverUrl,
                    onValueChange = { serverUrl = it },
                    label = { Text("Bilgisayar adresi") },
                    modifier = Modifier.fillMaxWidth(),
                )
                OutlinedTextField(
                    value = pairingCode,
                    onValueChange = { pairingCode = it },
                    label = { Text("6 haneli eşleştirme kodu") },
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(
                    onClick = {
                        scope.launch {
                            val parsedFp = RemoteSyncClient.parsePairingUri(qrUriInput)?.fingerprint
                            val res = remoteClient.pair(serverUrl, pairingCode, "Android Telefon", parsedFp)
                            res.onSuccess { srv ->
                                onPaired(srv)
                                pairingCode = ""
                                qrUriInput = ""
                                onNotify("${srv.name} ile eşleştirildi")
                            }.onFailure { err ->
                                onNotify("Eşleştirme başarısız: ${err.message}")
                            }
                        }
                    },
                    enabled = serverUrl.isNotBlank() && pairingCode.length == 6,
                ) { Text("Eşleştir") }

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
                Text("Uygulama içi tarayıcı (Q02)", style = MaterialTheme.typography.titleMedium)
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Switch(checked = adBlockOn, onCheckedChange = {
                        adBlockOn = it
                        adBlock.enabled = it
                    })
                    Spacer(Modifier.width(8.dp))
                    Text("Reklam ve izleyici engelleyici (${adBlock.ruleCount()} kural)")
                }
                OutlinedTextField(
                    value = homeInput,
                    onValueChange = { homeInput = it },
                    label = { Text("Ana sayfa") },
                    modifier = Modifier.fillMaxWidth(),
                )
                Button(onClick = {
                    onHomepageChange(homeInput.trim())
                    onNotify("Ana sayfa kaydedildi")
                }) { Text("Ana sayfayı kaydet") }

                Text("Arama motoru", style = MaterialTheme.typography.labelLarge)
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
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

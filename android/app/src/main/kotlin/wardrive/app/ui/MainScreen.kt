package wardrive.app.ui

import android.annotation.SuppressLint
import android.content.Intent
import android.location.LocationManager
import android.net.Uri
import android.os.PowerManager
import android.os.SystemClock
import android.provider.Settings
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import wardrive.app.GpsState
import wardrive.app.Live
import wardrive.app.Snapshot
import wardrive.app.SyncStatus
import wardrive.app.WardriveService
import wardrive.core.Ap
import wardrive.core.Filter
import wardrive.core.Sort
import wardrive.core.channel
import wardrive.core.clean
import wardrive.core.displaySsid
import wardrive.core.security
import wardrive.core.utcStamp
import wardrive.core.visible

@Composable
fun MainScreen(
    permissionProblem: String?,
    onStart: () -> Unit,
    onAction: (String) -> Unit,
    onSettings: () -> Unit,
    onShare: () -> Unit,
    onOpenAppSettings: () -> Unit,
) {
    val snap by Live.state.collectAsState()
    var sort by rememberSaveable { mutableStateOf(Sort.SIGNAL) }
    var filter by rememberSaveable { mutableStateOf(Filter.ALL) }
    var detail by remember { mutableStateOf<String?>(null) }
    var confirmStop by remember { mutableStateOf(false) }
    var resumed by remember { mutableIntStateOf(0) }
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { resumed++ }

    val ctx = LocalContext.current
    val batteryRestricted = remember(resumed) {
        !ctx.getSystemService(PowerManager::class.java).isIgnoringBatteryOptimizations(ctx.packageName)
    }
    val locationOff = remember(resumed, snap.running) {
        !ctx.getSystemService(LocationManager::class.java).isLocationEnabled
    }
    val aps = remember(snap.aps, sort, filter) { visible(snap.aps, sort, filter) }

    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        Column(Modifier.safeDrawingPadding()) {
            Status(snap)

            FlowRow(
                Modifier.padding(horizontal = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                when {
                    snap.stopping -> Button(onClick = {}, enabled = false) { Text("Stopping…") }
                    snap.running -> Button(
                        onClick = { confirmStop = true },
                        colors = ButtonDefaults.buttonColors(containerColor = MaterialTheme.colorScheme.error),
                    ) { Text("Stop") }
                    else -> Button(onClick = onStart) { Text("Start") }
                }
                if (snap.running && !snap.stopping) {
                    FilledTonalButton(onClick = { onAction(WardriveService.PAUSE) }) {
                        Text(if (snap.paused) "Resume" else "Pause")
                    }
                    if (snap.sync != SyncStatus.Off) {
                        FilledTonalButton(
                            onClick = { onAction(WardriveService.SYNC) },
                            enabled = snap.sync != SyncStatus.Running,
                        ) { Text("Sync now") }
                    }
                }
                OutlinedButton(onClick = onShare) { Text("Share CSVs") }
                OutlinedButton(onClick = onSettings) { Text("Settings") }
            }

            permissionProblem?.let { Banner(it, "App settings", onOpenAppSettings) }
            if (locationOff) {
                Banner("Location is off. Android hides Wi-Fi scans and GPS without it.", "Turn on") {
                    ctx.startActivity(Intent(Settings.ACTION_LOCATION_SOURCE_SETTINGS))
                }
            }
            if (batteryRestricted) {
                Banner("Battery optimisation may stop logging with the screen off.", "Allow") {
                    @SuppressLint("BatteryLife") // sideloaded logging tool: this is the point
                    val i = Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS, Uri.parse("package:${ctx.packageName}"))
                    ctx.startActivity(i)
                }
            }

            Row(
                Modifier.padding(horizontal = 12.dp, vertical = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(onClick = { sort = sort.next() }) { Text("Sort: ${sort.label}") }
                TextButton(onClick = { filter = filter.next() }) { Text("Filter: ${filter.label}") }
                Spacer(Modifier.weight(1f))
                Text("${aps.size} shown", style = MaterialTheme.typography.labelMedium)
            }
            HorizontalDivider()
            if (aps.isEmpty()) {
                Text(
                    when {
                        snap.running -> "No access points yet."
                        else -> "Tap Start to log Wi-Fi access points with their GPS position."
                    },
                    Modifier.padding(16.dp),
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
            LazyColumn(Modifier.fillMaxSize()) {
                items(aps, key = { it.bssid }) { ap -> ApRow(ap) { detail = ap.bssid } }
            }
        }
    }

    detail?.let { b ->
        val ap = snap.aps.firstOrNull { it.bssid == b }
        if (ap == null) detail = null else ApDetail(ap) { detail = null }
    }
    if (confirmStop) {
        AlertDialog(
            onDismissRequest = { confirmStop = false },
            title = { Text("Stop logging?") },
            text = { Text(if (snap.sync != SyncStatus.Off) "A final sync runs first (at most 30 s)." else "The CSV file is kept.") },
            confirmButton = {
                TextButton(onClick = { confirmStop = false; onAction(WardriveService.STOP) }) { Text("Stop") }
            },
            dismissButton = { TextButton(onClick = { confirmStop = false }) { Text("Keep logging") } },
        )
    }
}

@Composable
private fun Status(s: Snapshot) {
    val red = MaterialTheme.colorScheme.error
    Card(
        Modifier.fillMaxWidth().padding(12.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
    ) {
        Column(Modifier.padding(12.dp), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            if (!s.running) {
                Text("wardrive", style = MaterialTheme.typography.titleMedium)
                Text(s.summary ?: "Not logging.", style = MaterialTheme.typography.bodyMedium)
                if (s.sync is SyncStatus.Failed) Text("Sync ✗ ${clean(s.sync.message)}", color = red)
                return@Column
            }
            Row(verticalAlignment = Alignment.CenterVertically) {
                if (s.paused) {
                    Text(
                        " PAUSED ",
                        color = Color.Black,
                        fontWeight = FontWeight.Bold,
                        modifier = Modifier.padding(end = 8.dp).then(Modifier),
                        style = MaterialTheme.typography.labelLarge.copy(background = Amber),
                    )
                }
                val secs = (SystemClock.elapsedRealtime() - s.startedElapsedMs) / 1000
                Text(
                    "${s.name}  %02d:%02d:%02d".format(secs / 3600, secs / 60 % 60, secs % 60),
                    style = MaterialTheme.typography.titleMedium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            when (val g = s.gps) {
                is GpsState.HasFix -> Text("GPS ● fix ±%.0f m  %.5f, %.5f".format(g.fix.accuracy, g.fix.lat, g.fix.lon))
                GpsState.Searching -> Text("GPS ○ searching")
                is GpsState.Error -> Text("GPS ✗ ${g.message}", color = red)
            }
            if (s.scanError != null) {
                Text("✗ ${s.scanError}", color = red)
            } else {
                val st = s.stats
                val scan = st.scanAgeS?.let { "scan ${it}s ago" } ?: "no scan yet"
                Text("APs ${st.seen}  +${st.newPerMin}/min  unlocated ${st.unlocated}  rows ${st.rows}  $scan")
            }
            when (val y = s.sync) {
                SyncStatus.Off -> {}
                SyncStatus.Never -> Text("Sync never → ${clean(s.syncDest)}")
                SyncStatus.Running -> Text("Sync …")
                is SyncStatus.Ok -> Text(
                    "Sync ✓ ${(SystemClock.elapsedRealtime() - y.atElapsedMs) / 1000}s ago (${y.files} sent) → ${clean(s.syncDest)}",
                )
                is SyncStatus.Failed -> Text("Sync ✗ ${clean(y.message)}", color = red)
            }
        }
    }
}

@Composable
private fun Banner(text: String, action: String, onAction: () -> Unit) {
    Card(
        Modifier.fillMaxWidth().padding(horizontal = 12.dp, vertical = 4.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.tertiaryContainer),
    ) {
        Row(Modifier.padding(start = 12.dp, end = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(text, Modifier.weight(1f).padding(vertical = 8.dp), style = MaterialTheme.typography.bodyMedium)
            TextButton(onClick = onAction) { Text(action) }
        }
    }
}

private fun barColour(rssi: Int) = when {
    rssi >= -67 -> Good
    rssi >= -78 -> Weak
    else -> Bad
}

private fun bars(rssi: Int) = "▂▄▆█".take(
    when {
        rssi >= -55 -> 4
        rssi >= -67 -> 3
        rssi >= -78 -> 2
        else -> 1
    },
).padEnd(4, ' ')

@Composable
private fun ApRow(ap: Ap, onClick: () -> Unit) {
    val sec = security(ap.capabilities)
    val mono = MaterialTheme.typography.bodyMedium.copy(fontFamily = FontFamily.Monospace)
    Row(
        Modifier.fillMaxWidth().clickable(onClick = onClick).padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            displaySsid(ap.ssid),
            Modifier.weight(1f),
            color = if (sec.isOpen) Amber else MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text("%4d %3d ".format(ap.rssi, channel(ap.frequencyMhz)), style = mono)
        Text(
            sec.label.padEnd(5),
            style = mono,
            fontWeight = FontWeight.Bold,
            color = if (sec.isOpen) Amber else MaterialTheme.colorScheme.onSurface,
        )
        Text(bars(ap.rssi), style = mono, color = barColour(ap.rssi))
        // "?" = not located yet: no row written for it.
        Text(if (ap.best == null) "?" else " ", Modifier.width(12.dp), style = mono)
    }
}

@Composable
private fun ApDetail(ap: Ap, onClose: () -> Unit) {
    AlertDialog(
        onDismissRequest = onClose,
        title = { Text(displaySsid(ap.ssid), maxLines = 2, overflow = TextOverflow.Ellipsis) },
        text = {
            SelectionContainer {
                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                    Text("BSSID  ${ap.bssid}")
                    Text("Security  ${clean(ap.capabilities).ifEmpty { "(none)" }}")
                    Text("Frequency  ${ap.frequencyMhz} MHz, channel ${channel(ap.frequencyMhz)}")
                    Text("Signal now  ${ap.rssi} dBm")
                    Text("First seen  ${utcStamp(ap.firstSeen)} UTC")
                    Text("Last seen  ${utcStamp(ap.lastSeen)} UTC")
                    val b = ap.best
                    if (b == null) {
                        Text("Not located yet: no fix within 10 s of a sighting.")
                    } else {
                        Text(
                            "Strongest  ${b.rssi} dBm at %.5f, %.5f (±%.0f m), %s UTC"
                                .format(b.fix.lat, b.fix.lon, b.fix.accuracy, utcStamp(b.unix)),
                        )
                    }
                }
            }
        },
        confirmButton = { TextButton(onClick = onClose) { Text("Close") } },
    )
}

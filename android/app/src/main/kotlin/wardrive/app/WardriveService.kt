package wardrive.app

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.location.Location
import android.location.LocationListener
import android.location.LocationManager
import android.net.wifi.WifiManager
import android.os.Bundle
import android.os.Handler
import android.os.HandlerThread
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.android.asCoroutineDispatcher
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import wardrive.core.Fix
import wardrive.core.RawAp
import wardrive.core.Session
import wardrive.core.SshConfig
import wardrive.core.SshRemote
import wardrive.core.Wigle
import wardrive.core.sessionFileName
import wardrive.core.syncOnce
import java.io.File
import java.io.FileOutputStream
import java.io.IOException

private const val NOTIFICATION_ID = 1
private const val FINAL_SYNC_WAIT_MS = 30_000L
private const val FIX_STALE_US = 10_000_000L

/** µs since boot including deep sleep: the clock of ScanResult.timestamp and Location fixes. */
private fun bootUs() = SystemClock.elapsedRealtimeNanos() / 1000
private fun unixNow() = System.currentTimeMillis() / 1000

/**
 * The logging session. Runs as a foreground service of type "location", so Android keeps it and
 * its GPS going with the screen off. All session state lives on one thread ([worker]); only the
 * sync runs elsewhere.
 */
class WardriveService : Service() {
    companion object {
        const val START = "start"
        const val STOP = "stop"
        const val PAUSE = "pause"
        const val SYNC = "sync"

        fun send(context: Context, action: String) {
            val i = Intent(context, WardriveService::class.java).setAction(action)
            if (action == START) context.startForegroundService(i) else context.startService(i)
        }
    }

    private val worker = HandlerThread("wardrive").apply { start() }
    private val handler = Handler(worker.looper)
    private val scope = CoroutineScope(SupervisorJob() + handler.asCoroutineDispatcher())
    private val io = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val wifi by lazy { applicationContext.getSystemService(WifiManager::class.java) }
    private val location by lazy { getSystemService(LocationManager::class.java) }

    // Set in begin(), used only on the worker thread.
    private var session: Session? = null
    private var out: FileOutputStream? = null
    private var stopping = false
    private lateinit var fileName: String
    private lateinit var name: String
    private var startedMs = 0L
    private var gps: GpsState = GpsState.Searching
    private var lastFixUs = 0L
    private var scanError: String? = null
    private var wakeLock: PowerManager.WakeLock? = null
    private val jobs = mutableListOf<Job>()

    // Sync: runs on io; status read by the worker.
    private var ssh: SshConfig? = null
    @Volatile private var syncStatus: SyncStatus = SyncStatus.Off
    private val syncNow = Channel<Unit>(Channel.CONFLATED)
    private val syncLock = Mutex()

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            START -> start()
            STOP -> scope.launch { stop() }
            PAUSE -> scope.launch { togglePause() }
            SYNC -> if (syncStatus != SyncStatus.Running) syncNow.trySend(Unit)
        }
        return START_NOT_STICKY
    }

    private fun start() {
        // Must happen promptly after startForegroundService, on this (main) thread.
        try {
            startForeground(NOTIFICATION_ID, notification("Starting…"), ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION)
        } catch (e: Exception) {
            Live.state.value = Live.state.value.copy(summary = "Cannot start: ${e.message}")
            stopSelf()
            return
        }
        scope.launch {
            if (session != null) return@launch
            try {
                begin()
            } catch (e: Exception) {
                Live.state.value = Snapshot(summary = "Cannot start: ${e.message ?: e}")
                end()
            }
        }
    }

    @SuppressLint("MissingPermission") // checked by the activity before starting; failures are caught
    private fun begin() {
        stopping = false
        jobs.clear()
        gps = GpsState.Searching
        scanError = null
        val prefs = Prefs(this)
        val dir = Paths.out(this)
        name = prefs.deviceName(dir)
        fileName = sessionFileName(name, unixNow())
        val file = File(dir, fileName)
        val o = FileOutputStream(file, true)
        out = o
        o.write(Wigle.header(deviceInfo(), BuildConfig.VERSION_NAME).toByteArray())
        session = Session(o)
        startedMs = SystemClock.elapsedRealtime()

        wakeLock = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "wardrive:logging")
            .apply { acquire() }

        ContextCompat.registerReceiver(
            this, scanReceiver, IntentFilter(WifiManager.SCAN_RESULTS_AVAILABLE_ACTION),
            null, handler, ContextCompat.RECEIVER_NOT_EXPORTED,
        )
        if (checkSelfPermission(Manifest.permission.ACCESS_FINE_LOCATION) != PackageManager.PERMISSION_GRANTED) {
            gps = GpsState.Error("no location permission")
        } else {
            location.requestLocationUpdates(LocationManager.GPS_PROVIDER, 1000L, 0f, gpsListener, worker.looper)
            if (!location.isProviderEnabled(LocationManager.GPS_PROVIDER)) gps = GpsState.Error("Location is off")
        }

        val pollMs = prefs.pollSecs * 1000
        jobs += scope.launch {
            while (isActive) {
                if (session?.paused == false) {
                    @Suppress("DEPRECATION") // still the only way; throttling is off on the test phone
                    runCatching { wifi.startScan() }
                }
                readScan()
                delay(pollMs)
            }
        }
        jobs += scope.launch {
            var n = 0
            while (isActive) {
                if (gps is GpsState.HasFix && bootUs() - lastFixUs > FIX_STALE_US) gps = GpsState.Searching
                publish()
                if (n++ % 5 == 0) updateNotification()
                delay(1000)
            }
        }

        ssh = prefs.sshConfig()
        ssh?.let { cfg ->
            syncStatus = cfg.problem()?.let { SyncStatus.Failed("settings: $it") } ?: SyncStatus.Never
            val everyMs = prefs.syncEverySecs * 1000
            jobs += io.launch {
                while (isActive) {
                    withTimeoutOrNull(everyMs) { syncNow.receive() }
                    runSync(cfg)
                }
            }
        }
        publish()
    }

    private val scanReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context, intent: Intent) = readScan()
    }

    private val gpsListener = object : LocationListener {
        override fun onLocationChanged(l: Location) {
            val fix = Fix(l.latitude, l.longitude, if (l.hasAltitude()) l.altitude else 0.0, l.accuracy.toDouble())
            lastFixUs = l.elapsedRealtimeNanos / 1000
            session?.onFix(lastFixUs, fix)
            gps = GpsState.HasFix(fix)
        }
        // Implemented explicitly: these are not default methods before Android 11.
        override fun onProviderDisabled(provider: String) { gps = GpsState.Error("Location is off") }
        override fun onProviderEnabled(provider: String) { gps = GpsState.Searching }
        @Deprecated("Deprecated in Java")
        override fun onStatusChanged(provider: String?, status: Int, extras: Bundle?) {}
    }

    /** Reads Android's latest scan results; repeated results are skipped by the session. */
    private fun readScan() {
        val s = session ?: return
        if (stopping) return
        val results = try {
            wifi.scanResults
        } catch (e: SecurityException) {
            scanError = "no permission to read Wi-Fi scans"
            return
        }
        if (!location.isLocationEnabled) {
            scanError = "Location is off: Android hides Wi-Fi scans without it"
            return
        }
        if (!wifi.isWifiEnabled && !wifi.isScanAlwaysAvailable) {
            scanError = "Wi-Fi is off and \"Wi-Fi scanning\" is disabled"
            return
        }
        @Suppress("DEPRECATION") // SSID: plain text; the newer WifiSsid adds quotes or hex
        val raws = results.mapNotNull { r ->
            RawAp(r.BSSID ?: return@mapNotNull null, r.SSID ?: "", r.level, r.frequency, r.timestamp, r.capabilities ?: "")
        }
        try {
            s.onScan(bootUs(), unixNow(), raws)
            scanError = null
        } catch (e: IOException) {
            scanError = "writing $fileName: ${e.message}"
        }
    }

    private suspend fun runSync(cfg: SshConfig): String = syncLock.withLock {
        cfg.problem()?.let {
            syncStatus = SyncStatus.Failed("settings: $it")
            return "sync failed: settings: $it"
        }
        syncStatus = SyncStatus.Running
        val ctx = applicationContext
        val r = runCatching {
            syncOnce(Paths.out(ctx), cfg.remoteDir) { SshRemote.connect(cfg, Paths.key(ctx), Paths.knownHosts(ctx)) }
        }
        r.fold(
            { syncStatus = SyncStatus.Ok(SystemClock.elapsedRealtime(), it); "sync sent $it file(s)" },
            { syncStatus = SyncStatus.Failed(it.message ?: "$it"); "sync failed: ${it.message}" },
        )
    }

    private fun togglePause() {
        val s = session ?: return
        s.setPaused(!s.paused, bootUs())
        publish()
        updateNotification()
    }

    private fun publish() {
        val s = session ?: return
        Live.state.value = Snapshot(
            running = true,
            stopping = stopping,
            paused = s.paused,
            name = name,
            fileName = fileName,
            startedElapsedMs = startedMs,
            gps = gps,
            scanError = scanError,
            sync = if (ssh == null) SyncStatus.Off else syncStatus,
            syncDest = ssh?.let { "${it.user}@${it.host}:${it.remoteDir}" } ?: "",
            stats = s.stats(bootUs(), unixNow()),
            aps = s.snapshot(),
        )
    }

    /** Stops scanning and GPS at once, then runs the final sync (capped) and ends the service. */
    private suspend fun stop() {
        val s = session ?: run { end(); return }
        if (stopping) return
        stopping = true
        jobs.forEach { it.cancel() }
        runCatching { unregisterReceiver(scanReceiver) }
        location.removeUpdates(gpsListener)
        publish()
        updateNotification()

        val cfg = ssh
        val finalSync = if (cfg == null) {
            "sync off"
        } else {
            // Not a child of this coroutine: the timeout must not wait for blocking network I/O.
            val d: Deferred<String> = io.async { runSync(cfg) }
            "final " + (withTimeoutOrNull(FINAL_SYNC_WAIT_MS) { d.await() } ?: "sync timed out")
        }
        val st = s.stats(bootUs(), unixNow())
        Live.state.value = Live.state.value.copy(
            running = false,
            stopping = false,
            sync = syncStatus.takeIf { cfg != null } ?: SyncStatus.Off,
            summary = "${st.seen} APs seen, ${st.rows} rows written to $fileName; $finalSync",
        )
        end()
    }

    private fun end() {
        runCatching { out?.close() }
        out = null
        session = null
        wakeLock?.takeIf { it.isHeld }?.release()
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        // Normally after stop(); if Android ends us some other way, still release GPS and the file.
        runCatching { location.removeUpdates(gpsListener) }
        runCatching { unregisterReceiver(scanReceiver) }
        runCatching { out?.close() }
        wakeLock?.takeIf { it.isHeld }?.release()
        if (Live.state.value.running) Live.state.value = Live.state.value.copy(running = false, stopping = false)
        scope.cancel()
        io.cancel()
        worker.quitSafely()
        super.onDestroy()
    }

    private fun updateNotification() {
        val text = when {
            stopping -> "Stopping…"
            else -> {
                val st = session?.stats(bootUs(), unixNow()) ?: return
                val g = when (val g = gps) {
                    is GpsState.HasFix -> "GPS ±%.0f m".format(g.fix.accuracy)
                    GpsState.Searching -> "GPS searching"
                    is GpsState.Error -> "GPS: ${g.message}"
                }
                (if (session?.paused == true) "PAUSED · " else "") + "${st.seen} APs · ${st.rows} rows · $g"
            }
        }
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, notification(text))
    }

    private fun notification(text: String): Notification {
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val stop = PendingIntent.getService(
            this, 1, Intent(this, WardriveService::class.java).setAction(STOP), PendingIntent.FLAG_IMMUTABLE,
        )
        return Notification.Builder(this, WardriveApp.CHANNEL)
            .setSmallIcon(R.drawable.ic_stat)
            .setContentTitle("wardrive is logging")
            .setContentText(text)
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .addAction(Notification.Action.Builder(null, "Stop", stop).build())
            .build()
    }
}

package wardrive.app

import android.content.Context
import android.os.Build
import wardrive.core.DeviceInfo
import wardrive.core.SshConfig
import wardrive.core.deviceName
import wardrive.core.sanitizeName
import java.io.File

/** Settings, saved as soon as they are edited; a running session keeps the values it started with. */
class Prefs(context: Context) {
    private val p = context.getSharedPreferences("wardrive", Context.MODE_PRIVATE)

    private fun str(k: String, d: String = "") = p.getString(k, d) ?: d
    private fun put(k: String, v: String) = p.edit().putString(k, v).apply()

    var name: String get() = str("name"); set(v) = put("name", v)
    var poll: String get() = str("poll", "3"); set(v) = put("poll", v)
    var syncOn: Boolean
        get() = p.getBoolean("syncOn", false)
        set(v) = p.edit().putBoolean("syncOn", v).apply()
    var user: String get() = str("user"); set(v) = put("user", v)
    var host: String get() = str("host"); set(v) = put("host", v)
    var port: String get() = str("port", "22"); set(v) = put("port", v)
    var remoteDir: String get() = str("remoteDir"); set(v) = put("remoteDir", v)
    var syncEvery: String get() = str("syncEvery", "300"); set(v) = put("syncEvery", v)

    val pollSecs: Long get() = poll.toLongOrNull()?.coerceAtLeast(1) ?: 3
    val syncEverySecs: Long get() = syncEvery.toLongOrNull()?.coerceAtLeast(1) ?: 300

    /** Null when sync is off. The config may still be invalid: see [SshConfig.problem]. */
    fun sshConfig(): SshConfig? =
        if (!syncOn) null else SshConfig(user.trim(), host.trim(), port.trim().toIntOrNull() ?: -1, remoteDir.trim())

    fun deviceName(outDir: File): String =
        if (name.isBlank()) deviceName(outDir, Build.MODEL) else sanitizeName(name)
}

object Paths {
    /** Where CSVs go: Android/data/wardrive.app/files, reachable over USB. */
    fun out(context: Context): File = (context.getExternalFilesDir(null) ?: context.filesDir).also { it.mkdirs() }
    fun key(context: Context) = File(context.filesDir, "ssh/id_ed25519")
    fun knownHosts(context: Context) = File(context.filesDir, "ssh/known_hosts")
}

fun deviceInfo() = DeviceInfo(
    model = Build.MODEL,
    release = Build.VERSION.RELEASE,
    device = Build.DEVICE,
    display = Build.DISPLAY,
    board = Build.BOARD,
    brand = Build.BRAND,
)

package wardrive.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.core.content.FileProvider
import wardrive.app.ui.MainScreen
import wardrive.app.ui.SettingsScreen
import wardrive.app.ui.WardriveTheme

class MainActivity : ComponentActivity() {
    private var showSettings by mutableStateOf(false)
    private var permissionProblem by mutableStateOf<String?>(null)

    private val needed: Array<String>
        get() = buildList {
            add(Manifest.permission.ACCESS_FINE_LOCATION)
            add(Manifest.permission.ACCESS_COARSE_LOCATION)
            if (Build.VERSION.SDK_INT >= 33) {
                add(Manifest.permission.NEARBY_WIFI_DEVICES)
                add(Manifest.permission.POST_NOTIFICATIONS)
            }
        }.toTypedArray()

    private val askPermissions =
        registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { granted ->
            val fine = granted[Manifest.permission.ACCESS_FINE_LOCATION] == true
            val nearby = Build.VERSION.SDK_INT < 33 || granted[Manifest.permission.NEARBY_WIFI_DEVICES] == true
            if (fine && nearby) {
                permissionProblem = null
                WardriveService.send(this, WardriveService.START)
            } else {
                permissionProblem = "wardrive needs precise location and nearby devices: " +
                    "Android hides Wi-Fi scans from apps without them."
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        setContent {
            WardriveTheme {
                if (showSettings) {
                    BackHandler { showSettings = false }
                    SettingsScreen(onBack = { showSettings = false })
                } else {
                    MainScreen(
                        permissionProblem = permissionProblem,
                        onStart = ::start,
                        onAction = { WardriveService.send(this, it) },
                        onSettings = { showSettings = true },
                        onShare = ::shareFiles,
                        onOpenAppSettings = {
                            startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:$packageName")))
                        },
                    )
                }
            }
        }
    }

    private fun start() {
        val missing = needed.filter {
            checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED &&
                it != Manifest.permission.POST_NOTIFICATIONS
        }
        if (missing.isEmpty()) {
            permissionProblem = null
            WardriveService.send(this, WardriveService.START)
        } else {
            askPermissions.launch(needed)
        }
    }

    private fun shareFiles() {
        val files = Paths.out(this).listFiles { f -> f.isFile && f.name.endsWith(".csv") }
            ?.sortedBy { it.name }.orEmpty()
        if (files.isEmpty()) return
        val uris = ArrayList(files.map { FileProvider.getUriForFile(this, "$packageName.files", it) })
        val send = Intent(Intent.ACTION_SEND_MULTIPLE)
            .setType("text/csv")
            .putParcelableArrayListExtra(Intent.EXTRA_STREAM, uris)
            .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        startActivity(Intent.createChooser(send, "Share ${files.size} CSV file(s)"))
    }
}

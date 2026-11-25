package wardrive.app.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import wardrive.app.Live
import wardrive.app.Paths
import wardrive.app.Prefs
import wardrive.core.SshRemote
import wardrive.core.generateEd25519
import wardrive.core.publicLineOf
import wardrive.core.syncOnce

private const val KEY_COMMENT = "wardrive-android"

@Composable
fun SettingsScreen(onBack: () -> Unit) {
    val ctx = LocalContext.current
    val prefs = remember { Prefs(ctx) }
    val running = Live.state.collectAsState().value.running
    val scope = rememberCoroutineScope()

    var name by remember { mutableStateOf(prefs.name) }
    var poll by remember { mutableStateOf(prefs.poll) }
    var syncOn by remember { mutableStateOf(prefs.syncOn) }
    var user by remember { mutableStateOf(prefs.user) }
    var host by remember { mutableStateOf(prefs.host) }
    var port by remember { mutableStateOf(prefs.port) }
    var dir by remember { mutableStateOf(prefs.remoteDir) }
    var every by remember { mutableStateOf(prefs.syncEvery) }

    val keyFile = remember { Paths.key(ctx) }
    val knownHosts = remember { Paths.knownHosts(ctx) }
    var keyVersion by remember { mutableIntStateOf(0) }
    val publicLine = remember(keyVersion) {
        if (keyFile.isFile) publicLineOf(keyFile, KEY_COMMENT) else null
    }
    var hasKnownHost by remember { mutableStateOf(knownHosts.isFile) }
    var confirmNewKey by remember { mutableStateOf(false) }
    var message by remember { mutableStateOf<String?>(null) }
    var syncing by remember { mutableStateOf(false) }

    fun makeKey() {
        keyFile.parentFile?.mkdirs()
        keyFile.writeText(generateEd25519(KEY_COMMENT).privateOpenSsh)
        keyVersion++
    }

    val importKey = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@rememberLauncherForActivityResult
        val bytes = runCatching { ctx.contentResolver.openInputStream(uri)!!.use { it.readBytes() } }.getOrNull()
        if (bytes == null || bytes.size > 64 * 1024) {
            message = "Cannot read that file."
            return@rememberLauncherForActivityResult
        }
        val tmp = keyFile.resolveSibling("import.tmp").apply { parentFile?.mkdirs(); writeBytes(bytes) }
        if (publicLineOf(tmp, "").isSuccess) {
            tmp.renameTo(keyFile)
            keyVersion++
            message = "Key imported."
        } else {
            tmp.delete()
            message = "Not a usable private key. Encrypted keys are not supported."
        }
    }

    Surface(Modifier.fillMaxSize(), color = MaterialTheme.colorScheme.background) {
        Column(
            Modifier.safeDrawingPadding().verticalScroll(rememberScrollState()).padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Row(verticalAlignment = Alignment.CenterVertically) {
                TextButton(onClick = onBack) { Text("‹ Back") }
                Text("Settings", style = MaterialTheme.typography.titleLarge)
            }
            if (running) {
                Text(
                    "Logging is running: changes apply from the next Start.",
                    color = MaterialTheme.colorScheme.tertiary,
                )
            }

            Text("Logging", style = MaterialTheme.typography.titleMedium)
            OutlinedTextField(
                name, { name = it; prefs.name = it },
                Modifier.fillMaxWidth(),
                label = { Text("Device name (used in file names)") },
                placeholder = { Text("phone model + 4 random hex digits") },
                singleLine = true,
            )
            NumberField(poll, "Seconds between scans", 1) { poll = it; prefs.poll = it }

            HorizontalDivider()
            Row(verticalAlignment = Alignment.CenterVertically) {
                Text("Copy files to my server over SSH", Modifier.weight(1f), style = MaterialTheme.typography.titleMedium)
                Switch(syncOn, { syncOn = it; prefs.syncOn = it })
            }
            if (syncOn) {
                OutlinedTextField(user, { user = it; prefs.user = it }, Modifier.fillMaxWidth(),
                    label = { Text("User") }, singleLine = true)
                OutlinedTextField(host, { host = it; prefs.host = it }, Modifier.fillMaxWidth(),
                    label = { Text("Host") }, singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri))
                NumberField(port, "Port", 1, 65535) { port = it; prefs.port = it }
                OutlinedTextField(dir, { dir = it; prefs.remoteDir = it }, Modifier.fillMaxWidth(),
                    label = { Text("Remote directory") }, singleLine = true,
                    supportingText = { Text("Absolute, or relative to the login directory. ~ is not expanded.") })
                NumberField(every, "Seconds between syncs", 1) { every = it; prefs.syncEvery = it }
                Text(
                    "The account needs a normal shell (mkdir, head, wc, mv). Each file is uploaded as " +
                        "NAME.part and renamed only once every byte arrived.",
                    style = MaterialTheme.typography.bodySmall,
                )

                Text("SSH key", style = MaterialTheme.typography.titleSmall)
                when {
                    publicLine == null -> Text("No key yet. Make one, or import an unencrypted private key.")
                    publicLine.isFailure -> Text(
                        "The saved key cannot be read: make or import another one.",
                        color = MaterialTheme.colorScheme.error,
                    )
                    else -> {
                        Text("Add this line to ~/.ssh/authorized_keys on the server:", style = MaterialTheme.typography.bodySmall)
                        SelectionContainer {
                            Text(publicLine.getOrThrow(), fontFamily = FontFamily.Monospace, style = MaterialTheme.typography.bodySmall)
                        }
                    }
                }
                FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    publicLine?.getOrNull()?.let { line ->
                        Button(onClick = {
                            ctx.getSystemService(ClipboardManager::class.java)
                                .setPrimaryClip(ClipData.newPlainText("SSH public key", line))
                            message = "Public key copied."
                        }) { Text("Copy") }
                        OutlinedButton(onClick = {
                            val send = Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, line)
                            ctx.startActivity(Intent.createChooser(send, "Share public key"))
                        }) { Text("Share") }
                    }
                    OutlinedButton(onClick = { if (keyFile.isFile) confirmNewKey = true else makeKey() }) {
                        Text(if (keyFile.isFile) "New key" else "Make key")
                    }
                    OutlinedButton(onClick = { importKey.launch(arrayOf("*/*")) }) { Text("Import…") }
                }

                if (hasKnownHost) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(
                            "The server's key is remembered; a changed key is refused.",
                            Modifier.weight(1f),
                            style = MaterialTheme.typography.bodySmall,
                        )
                        TextButton(onClick = { knownHosts.delete(); hasKnownHost = false; message = "Server key forgotten." }) {
                            Text("Forget")
                        }
                    }
                }

                Button(
                    enabled = !running && !syncing,
                    onClick = {
                        syncing = true
                        message = "Sending…"
                        scope.launch {
                            val cfg = prefs.sshConfig()!!
                            val r = withContext(Dispatchers.IO) {
                                runCatching {
                                    syncOnce(Paths.out(ctx), cfg.remoteDir) { SshRemote.connect(cfg, keyFile, knownHosts) }
                                }
                            }
                            message = r.fold({ "Sent $it file(s)." }, { "Failed: ${it.message}" })
                            hasKnownHost = knownHosts.isFile
                            syncing = false
                        }
                    },
                ) { Text(if (running) "Send files now (use Sync now while logging)" else "Send files now") }
            }
            message?.let { Text(it, color = MaterialTheme.colorScheme.primary) }
            Text(
                "CSV files: ${Paths.out(ctx).path}",
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }

    if (confirmNewKey) {
        AlertDialog(
            onDismissRequest = { confirmNewKey = false },
            title = { Text("Replace the SSH key?") },
            text = { Text("The server will refuse the app until you add the new public key to authorized_keys.") },
            confirmButton = { TextButton(onClick = { confirmNewKey = false; makeKey(); message = "New key made." }) { Text("Replace") } },
            dismissButton = { TextButton(onClick = { confirmNewKey = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun NumberField(value: String, label: String, min: Long, max: Long = Long.MAX_VALUE, onChange: (String) -> Unit) {
    val n = value.trim().toLongOrNull()
    OutlinedTextField(
        value,
        { v -> if (v.all { it.isDigit() } && v.length <= 6) onChange(v) },
        Modifier.fillMaxWidth(),
        label = { Text(label) },
        singleLine = true,
        isError = n == null || n !in min..max,
        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
    )
}

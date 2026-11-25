package wardrive.core

import net.schmizz.keepalive.KeepAliveProvider
import net.schmizz.keepalive.KeepAliveRunner
import net.schmizz.sshj.DefaultConfig
import net.schmizz.sshj.SSHClient
import net.schmizz.sshj.common.Buffer
import net.schmizz.sshj.common.KeyType
import net.schmizz.sshj.transport.verification.HostKeyVerifier
import net.schmizz.sshj.userauth.UserAuthException
import org.bouncycastle.crypto.generators.Ed25519KeyPairGenerator
import org.bouncycastle.crypto.params.Ed25519KeyGenerationParameters
import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.util.OpenSSHPrivateKeyUtil
import org.bouncycastle.crypto.util.OpenSSHPublicKeyUtil
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.InputStream
import java.security.MessageDigest
import java.security.PublicKey
import java.security.SecureRandom
import java.util.Base64
import java.util.concurrent.TimeUnit
import kotlin.concurrent.thread

data class SshConfig(val user: String, val host: String, val port: Int, val remoteDir: String) {
    /** Null when usable, else what is wrong. */
    fun problem(): String? = when {
        user.isBlank() -> "user is empty"
        host.isBlank() -> "host is empty"
        host.startsWith("-") || host.any { it.isWhitespace() } -> "host is not valid"
        port !in 1..65535 -> "port must be 1–65535"
        remoteDir.isBlank() -> "remote directory is empty"
        else -> null
    }
}

/** OpenSSH-style "SHA256:..." fingerprint of an SSH public key blob. */
fun fingerprint(blob: ByteArray): String =
    "SHA256:" + Base64.getEncoder().withoutPadding()
        .encodeToString(MessageDigest.getInstance("SHA-256").digest(blob))

private fun blobOf(key: PublicKey): ByteArray = Buffer.PlainBuffer().putPublicKey(key).compactData

/**
 * Trust on first use, like `StrictHostKeyChecking=accept-new`: the first key a server shows is
 * saved to [file]; a different key later is refused. One line per server: `host:port type base64`.
 */
class TofuVerifier(private val file: File) : HostKeyVerifier {
    /** Set when a connection was refused because the key changed: the new key's fingerprint. */
    var changedTo: String? = null
        private set

    override fun verify(hostname: String, port: Int, key: PublicKey): Boolean {
        val id = "$hostname:$port"
        val blob = blobOf(key)
        val saved = file.takeIf { it.exists() }?.readLines()
            ?.map { it.split(' ') }
            ?.firstOrNull { it.size == 3 && it[0] == id }
        if (saved == null) {
            file.parentFile?.mkdirs()
            file.appendText("$id ${KeyType.fromKey(key)} ${Base64.getEncoder().encodeToString(blob)}\n")
            return true
        }
        if (Base64.getDecoder().decode(saved[2]).contentEquals(blob)) return true
        changedTo = fingerprint(blob)
        return false
    }

    override fun findExistingAlgorithms(hostname: String, port: Int): List<String> = emptyList()
}

/** A generated Ed25519 key: the private key in OpenSSH format and the `authorized_keys` line. */
class GeneratedKey(val privateOpenSsh: String, val publicLine: String)

fun generateEd25519(comment: String): GeneratedKey {
    val gen = Ed25519KeyPairGenerator().apply { init(Ed25519KeyGenerationParameters(SecureRandom())) }
    val kp = gen.generateKeyPair()
    val body = Base64.getEncoder()
        .encodeToString(OpenSSHPrivateKeyUtil.encodePrivateKey(kp.private as Ed25519PrivateKeyParameters))
        .chunked(70).joinToString("\n")
    val pub = Base64.getEncoder().encodeToString(OpenSSHPublicKeyUtil.encodePublicKey(kp.public))
    return GeneratedKey(
        "-----BEGIN OPENSSH PRIVATE KEY-----\n$body\n-----END OPENSSH PRIVATE KEY-----\n",
        "ssh-ed25519 $pub $comment".trim(),
    )
}

/** The `authorized_keys` line for an unencrypted private key file, or an error message. */
fun publicLineOf(keyFile: File, comment: String): Result<String> = runCatching {
    SSHClient(DefaultConfig()).use { c ->
        val pub = c.loadKeys(keyFile.path).public
        "${KeyType.fromKey(pub)} ${Base64.getEncoder().encodeToString(blobOf(pub))} $comment".trim()
    }
}

class SshRemote private constructor(private val client: SSHClient) : Remote {
    companion object {
        /** Connects and authenticates; throws [SyncException] with a short reason on failure. */
        fun connect(cfg: SshConfig, keyFile: File, knownHosts: File): SshRemote {
            cfg.problem()?.let { throw SyncException(it) }
            if (!keyFile.isFile) throw SyncException("no SSH key: make or import one in Settings")
            val config = DefaultConfig().apply { keepAliveProvider = KeepAliveProvider.KEEP_ALIVE }
            val client = SSHClient(config)
            val verifier = TofuVerifier(knownHosts)
            client.addHostKeyVerifier(verifier)
            client.connectTimeout = 10_000
            client.timeout = 30_000
            try {
                client.connect(cfg.host, cfg.port)
                (client.connection.keepAlive as KeepAliveRunner).apply {
                    keepAliveInterval = 5
                    maxAliveCount = 2
                }
                val keys = try {
                    client.loadKeys(keyFile.path)
                } catch (e: Exception) {
                    throw SyncException("cannot read SSH key (encrypted keys are not supported)")
                }
                client.authPublickey(cfg.user, keys)
                return SshRemote(client)
            } catch (e: Exception) {
                runCatching { client.close() }
                verifier.changedTo?.let {
                    throw SyncException("server key changed (now $it); forget it in Settings if expected")
                }
                throw when (e) {
                    is SyncException -> e
                    is UserAuthException -> SyncException("Permission denied (publickey)")
                    is java.net.UnknownHostException -> SyncException("unknown host ${cfg.host}")
                    is java.net.SocketTimeoutException -> SyncException("connection timed out")
                    else -> SyncException(e.message?.let(::clean) ?: e.javaClass.simpleName)
                }
            }
        }
    }

    override fun run(command: String, input: InputStream, timeoutSec: Long) {
        client.startSession().use { s ->
            val cmd = s.exec(command)
            val err = ByteArrayOutputStream()
            val readers = listOf(
                thread(isDaemon = true) { runCatching { cmd.errorStream.copyTo(err) } },
                thread(isDaemon = true) { runCatching { cmd.inputStream.copyTo(ByteArrayOutputStream()) } },
            )
            cmd.outputStream.use { input.copyTo(it) } // closing sends EOF
            cmd.join(timeoutSec, TimeUnit.SECONDS)
            readers.forEach { it.join(1000) }
            val status = cmd.exitStatus
            if (status != 0) {
                val last = String(err.toByteArray()).lines().map { it.trim() }.lastOrNull { it.isNotEmpty() }
                throw SyncException(last?.let(::clean) ?: "remote command failed (exit $status)")
            }
        }
    }

    override fun close() = client.close()
}

/**
 * Android ships a cut-down provider named "BC" that lacks what sshj needs (Ed25519 among it).
 * Call once at app start, before any SSH use, to replace it with the full BouncyCastle.
 */
fun installBouncyCastle() {
    java.security.Security.removeProvider("BC")
    java.security.Security.addProvider(org.bouncycastle.jce.provider.BouncyCastleProvider())
}

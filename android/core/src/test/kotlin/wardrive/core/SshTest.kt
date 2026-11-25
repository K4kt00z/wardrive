package wardrive.core

import org.apache.sshd.common.config.keys.AuthorizedKeyEntry
import org.apache.sshd.common.config.keys.KeyUtils
import org.apache.sshd.common.config.keys.PublicKeyEntryResolver
import org.apache.sshd.server.Environment
import org.apache.sshd.server.ExitCallback
import org.apache.sshd.server.SshServer
import org.apache.sshd.server.channel.ChannelSession
import org.apache.sshd.server.command.Command
import org.apache.sshd.server.keyprovider.SimpleGeneratorHostKeyProvider
import java.io.File
import java.io.InputStream
import java.io.OutputStream
import java.nio.file.Files
import kotlin.concurrent.thread
import kotlin.test.AfterTest
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** Runs each exec request with the local `sh -c`, as an OpenSSH server would. */
private class ShCommand(private val cmd: String) : Command {
    private lateinit var input: InputStream
    private lateinit var out: OutputStream
    private lateinit var err: OutputStream
    private lateinit var exit: ExitCallback
    override fun setInputStream(i: InputStream) { input = i }
    override fun setOutputStream(o: OutputStream) { out = o }
    override fun setErrorStream(e: OutputStream) { err = e }
    override fun setExitCallback(c: ExitCallback) { exit = c }
    override fun start(channel: ChannelSession, env: Environment) {
        thread {
            val p = ProcessBuilder("sh", "-c", cmd).start()
            thread { runCatching { p.outputStream.use { input.copyTo(it) } } }
            val o = thread { p.inputStream.copyTo(out); out.flush() }
            val e = thread { p.errorStream.copyTo(err); err.flush() }
            p.waitFor()
            o.join(); e.join()
            exit.onExit(p.exitValue())
        }
    }
    override fun destroy(channel: ChannelSession) {}
}

class SshTest {
    private val tmp = Files.createTempDirectory("ssh").toFile()
    private val key = generateEd25519("test@wardrive")
    private val keyFile = File(tmp, "id_ed25519").apply { writeText(key.privateOpenSsh) }
    private val knownHosts = File(tmp, "known_hosts")
    private val out = File(tmp, "out").apply { mkdir() }
    private val remote = File(tmp, "remote")

    private val server = SshServer.setUpDefaultServer().apply {
        port = 0
        keyPairProvider = SimpleGeneratorHostKeyProvider(File(tmp, "hostkey").toPath())
        val allowed = AuthorizedKeyEntry.parseAuthorizedKeyEntry(key.publicLine)
            .resolvePublicKey(null, PublicKeyEntryResolver.FAILING)
        setPublickeyAuthenticator { user, k, _ -> user == "u" && KeyUtils.compareKeys(k, allowed) }
        setCommandFactory { _, command -> ShCommand(command) }
        start()
    }
    private val cfg = SshConfig("u", "localhost", server.port, remote.path)

    @AfterTest
    fun stop() = server.stop(true)

    @Test
    fun uploadsOverRealSsh() {
        File(out, "a.csv").writeText("WigleWifi-1.6\nrow,1\n")
        File(out, "b.csv").writeText("x".repeat(300_000))
        assertEquals(2, syncOnce(out, cfg.remoteDir) { SshRemote.connect(cfg, keyFile, knownHosts) })
        assertEquals("WigleWifi-1.6\nrow,1\n", File(remote, "a.csv").readText())
        assertEquals(300_000, File(remote, "b.csv").length())
        assertFalse(File(remote, "a.csv.part").exists())
        assertTrue(knownHosts.readText().startsWith("localhost:${server.port} "))
        // A second pass trusts the saved host key and has nothing to send.
        File(out, "a.csv").appendText("row,2\n")
        assertEquals(1, syncOnce(out, cfg.remoteDir) { SshRemote.connect(cfg, keyFile, knownHosts) })
        assertEquals("WigleWifi-1.6\nrow,1\nrow,2\n", File(remote, "a.csv").readText())
    }

    @Test
    fun publicLineMatchesGeneratedKey() {
        assertEquals(key.publicLine, publicLineOf(keyFile, "test@wardrive").getOrThrow())
        assertTrue(publicLineOf(File(tmp, "missing"), "").isFailure)
    }

    @Test
    fun wrongKeyIsDenied() {
        File(out, "a.csv").writeText("x")
        val other = File(tmp, "other").apply { writeText(generateEd25519("").privateOpenSsh) }
        val e = assertFailsWith<SyncException> {
            syncOnce(out, cfg.remoteDir) { SshRemote.connect(cfg, other, knownHosts) }
        }
        assertEquals("Permission denied (publickey)", e.message)
    }

    @Test
    fun changedHostKeyIsRefused() {
        File(out, "a.csv").writeText("x")
        val bogus = key.publicLine.split(' ')
        knownHosts.writeText("localhost:${server.port} ${bogus[0]} ${bogus[1]}\n")
        val e = assertFailsWith<SyncException> {
            syncOnce(out, cfg.remoteDir) { SshRemote.connect(cfg, keyFile, knownHosts) }
        }
        assertTrue(e.message!!.startsWith("server key changed (now SHA256:"), e.message)
        assertFalse(File(remote, "a.csv").exists())
    }

    @Test
    fun remoteFailureShowsServerError() {
        File(out, "a.csv").writeText("x")
        val bad = cfg.copy(remoteDir = "/proc/wardrive-cannot-exist")
        val e = assertFailsWith<SyncException> {
            syncOnce(out, bad.remoteDir) { SshRemote.connect(bad, keyFile, knownHosts) }
        }
        assertTrue(e.message!!.endsWith("(a.csv)") && "mkdir" in e.message!!, e.message)
        assertEquals(1, pending(out).size)
    }

    @Test
    fun badConfigIsRejectedBeforeConnecting() {
        val e = assertFailsWith<SyncException> {
            SshRemote.connect(cfg.copy(host = "-oProxyCommand=x"), keyFile, knownHosts)
        }
        assertEquals("host is not valid", e.message)
    }
}

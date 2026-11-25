package wardrive.core

import java.io.File
import java.io.InputStream
import java.nio.file.Files
import java.util.concurrent.TimeUnit
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertFalse
import kotlin.test.assertTrue

/** Runs the remote command with the local `sh`, like the server would; can cut the input short. */
class LocalRemote(private val cutAfter: Int? = null) : Remote {
    var connections = 0
    override fun run(command: String, input: InputStream, timeoutSec: Long) {
        val p = ProcessBuilder("sh", "-c", command).redirectErrorStream(false).start()
        val data = input.readBytes()
        p.outputStream.use { it.write(if (cutAfter == null) data else data.copyOf(minOf(cutAfter, data.size))) }
        p.waitFor(timeoutSec, TimeUnit.SECONDS)
        if (p.exitValue() != 0) {
            throw SyncException(p.errorStream.bufferedReader().readText().trim().ifEmpty { "failed" })
        }
    }
    override fun close() {}
}

class SyncTest {
    private fun dirs(remoteName: String = "remote"): Pair<File, File> {
        val t = Files.createTempDirectory("sync").toFile()
        return File(t, "out").apply { mkdir() } to File(t, remoteName)
    }

    @Test
    fun quoting() {
        assertEquals("'it'\\''s'", shellQuote("it's"))
        assertEquals(
            "mkdir -p -- '/srv/w' && head -c 42 > '/srv/w/a.csv.part' " +
                "&& [ \"$(wc -c < '/srv/w/a.csv.part')\" -eq 42 ] " +
                "&& mv '/srv/w/a.csv.part' '/srv/w/a.csv'",
            remoteCommand("/srv/w", "a.csv", 42),
        )
    }

    @Test
    fun timeoutGrowsWithSize() {
        assertEquals(120, uploadTimeoutSec(0))
        assertEquals(720, uploadTimeoutSec(4096L * 600))
    }

    @Test
    fun uploadsThenSkipsThenResendsGrownFile() {
        val (out, remote) = dirs()
        val a = File(out, "a.csv").apply { writeText("one\n") }
        val r = LocalRemote()
        val connect = { r.also { it.connections++ } }
        assertEquals(1, syncOnce(out, remote.path, connect))
        assertEquals("one\n", File(remote, "a.csv").readText())
        assertFalse(File(remote, "a.csv.part").exists())
        assertEquals(0, syncOnce(out, remote.path, connect))
        assertEquals(1, r.connections) // nothing pending: no connection at all
        a.writeText("one\ntwo\n")
        assertEquals(1, syncOnce(out, remote.path, connect))
        assertEquals("one\ntwo\n", File(remote, "a.csv").readText())
    }

    @Test
    fun earlierFilesAreSentOthersIgnored() {
        val (out, remote) = dirs()
        for (n in listOf("old.csv", "new.csv", "notes.txt", "bad name.csv", "device-id")) File(out, n).writeText("x")
        assertEquals(2, syncOnce(out, remote.path) { LocalRemote() })
        assertTrue(File(remote, "old.csv").exists() && File(remote, "new.csv").exists())
        assertFalse(File(remote, "notes.txt").exists() || File(remote, "bad name.csv").exists())
    }

    @Test
    fun failureLeavesStateUnchanged() {
        val (out, remote) = dirs()
        File(out, "a.csv").writeText("x")
        val failing = object : Remote {
            override fun run(command: String, input: InputStream, timeoutSec: Long) =
                throw SyncException("Permission denied (publickey).")
            override fun close() {}
        }
        val e = assertFailsWith<SyncException> { syncOnce(out, remote.path) { failing } }
        assertEquals("Permission denied (publickey). (a.csv)", e.message)
        assertEquals(1, pending(out).size)
        assertEquals(1, syncOnce(out, remote.path) { LocalRemote() })
    }

    @Test
    fun connectFailureIsReported() {
        val (out, remote) = dirs()
        File(out, "a.csv").writeText("x")
        val e = assertFailsWith<SyncException> {
            syncOnce(out, remote.path) { throw java.net.ConnectException("Connection refused") }
        }
        assertEquals("Connection refused", e.message)
    }

    @Test
    fun truncatedUploadIsNotRenamed() {
        val (out, remote) = dirs()
        File(out, "a.csv").writeText("one\ntwo\n")
        // The connection drops after 2 bytes: the remote side sees a normal EOF.
        assertFailsWith<SyncException> { syncOnce(out, remote.path) { LocalRemote(cutAfter = 2) } }
        assertFalse(File(remote, "a.csv").exists())
        assertEquals(1, pending(out).size)
    }

    @Test
    fun remoteDirWithSpaceAndQuote() {
        val (out, remote) = dirs("it's a dir")
        File(out, "a.csv").writeText("data")
        assertEquals(1, syncOnce(out, remote.path) { LocalRemote() })
        assertEquals("data", File(remote, "a.csv").readText())
    }

    @Test
    fun corruptStateFileIsTreatedAsEmpty() {
        val (out, remote) = dirs()
        File(out, "a.csv").writeText("x")
        File(out, STATE_FILE).writeBytes(byteArrayOf(0xff.toByte(), 0xfe.toByte()) + "garbage\na.csv\tnope\n".toByteArray())
        assertEquals(1, syncOnce(out, remote.path) { LocalRemote() })
    }
}

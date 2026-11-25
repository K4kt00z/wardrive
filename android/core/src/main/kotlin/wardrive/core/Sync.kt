package wardrive.core

import java.io.Closeable
import java.io.File
import java.io.InputStream
import java.util.SortedMap

const val STATE_FILE = ".sync-state"

class SyncException(message: String) : Exception(message)

/** A connection that can run a shell command on the server with a file as its stdin. */
interface Remote : Closeable {
    /** Throws [SyncException] (or any exception) if the command did not exit 0. */
    fun run(command: String, input: InputStream, timeoutSec: Long)
}

fun shellQuote(s: String) = "'" + s.replace("'", "'\\''") + "'"

/**
 * Uploads to `<name>.part` and renames only once all [size] bytes arrived, so the final name
 * never holds a partial file (a dropped connection looks like a normal EOF to the server).
 */
fun remoteCommand(remoteDir: String, name: String, size: Long): String {
    val fin = shellQuote("$remoteDir/$name")
    val part = shellQuote("$remoteDir/$name.part")
    return "mkdir -p -- ${shellQuote(remoteDir)} && head -c $size > $part && " +
        "[ \"$(wc -c < $part)\" -eq $size ] && mv $part $fin"
}

/** 120 s plus 4 KB/s, so a big file on a weak link is not cut off forever. */
fun uploadTimeoutSec(size: Long) = 120 + size / 4096

/** Corrupt lines (or an unreadable file) are skipped, so the worst case is a re-upload. */
fun loadState(outDir: File): SortedMap<String, Long> {
    val text = runCatching { File(outDir, STATE_FILE).readText() }.getOrDefault("")
    return text.lineSequence()
        .mapNotNull { l ->
            val tab = l.indexOf('\t')
            if (tab < 0) return@mapNotNull null
            val size = l.substring(tab + 1).toLongOrNull() ?: return@mapNotNull null
            l.substring(0, tab) to size
        }
        .toMap()
        .toSortedMap()
}

private fun saveState(outDir: File, state: Map<String, Long>) {
    val tmp = File(outDir, "$STATE_FILE.tmp")
    tmp.writeText(state.entries.joinToString("") { "${it.key}\t${it.value}\n" })
    if (!tmp.renameTo(File(outDir, STATE_FILE))) throw SyncException("cannot save $STATE_FILE")
}

private val SAFE_NAME = Regex("[A-Za-z0-9_.-]+\\.csv")

/** CSV files whose size differs from what was last sent, sorted by name. */
fun pending(outDir: File, state: Map<String, Long> = loadState(outDir)): List<File> =
    (outDir.listFiles() ?: emptyArray())
        .filter { it.isFile && SAFE_NAME.matches(it.name) && state[it.name] != it.length() }
        .sortedBy { it.name }

/**
 * Uploads every pending file over one connection, opened only if something is pending.
 * Returns the number of files sent. On the first failure throws [SyncException] naming the file;
 * files already sent in this pass stay recorded.
 */
fun syncOnce(outDir: File, remoteDir: String, connect: () -> Remote): Int {
    val state = loadState(outDir)
    val files = pending(outDir, state)
    if (files.isEmpty()) return 0
    val remote = try {
        connect()
    } catch (e: Exception) {
        throw SyncException(describe(e))
    }
    var sent = 0
    remote.use {
        for (f in files) {
            try {
                f.inputStream().use { input ->
                    // Size is taken once: rows appended meanwhile wait for the next pass.
                    val size = input.channel.size()
                    remote.run(remoteCommand(remoteDir, f.name, size), input.bounded(size), uploadTimeoutSec(size))
                    state[f.name] = size
                }
                saveState(outDir, state)
            } catch (e: Exception) {
                throw SyncException("${describe(e)} (${f.name})")
            }
            sent++
        }
    }
    return sent
}

private fun describe(e: Exception): String = when {
    e is SyncException -> e.message!!
    e.message.isNullOrBlank() -> e.javaClass.simpleName
    else -> clean(e.message!!.lines().first { it.isNotBlank() })
}

/** At most [limit] bytes of this stream. */
private fun InputStream.bounded(limit: Long): InputStream = object : InputStream() {
    var left = limit
    override fun read(): Int {
        if (left <= 0) return -1
        return this@bounded.read().also { if (it >= 0) left-- }
    }
    override fun read(b: ByteArray, off: Int, len: Int): Int {
        if (left <= 0) return -1
        val n = this@bounded.read(b, off, minOf(len.toLong(), left).toInt())
        if (n > 0) left -= n
        return n
    }
}

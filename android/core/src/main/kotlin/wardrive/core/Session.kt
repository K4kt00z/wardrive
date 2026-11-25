package wardrive.core

import java.io.IOException
import java.io.OutputStream
import kotlin.math.abs

const val FIX_MAX_SKEW_US = 10_000_000L // a fix must be within 10 s of the sighting
const val FIX_HISTORY_US = 120_000_000L // fixes kept for 2 minutes

data class Best(val rssi: Int, val fix: Fix, val unix: Long)

data class Ap(
    val bssid: String,
    var ssid: String,
    var capabilities: String,
    var frequencyMhz: Int,
    var rssi: Int, // most recent
    val firstSeen: Long, // unix seconds, time heard
    var lastSeen: Long,
    var lastTimestampUs: Long,
    var best: Best?,
)

data class Stats(
    val seen: Int = 0,
    val located: Int = 0,
    val unlocated: Int = 0,
    val rows: Long = 0,
    val newPerMin: Int = 0,
    val scanAgeS: Long? = null,
)

/**
 * The logging rules: one row the first time an AP is seen with a fix taken within 10 s of the
 * sighting, and a new row only when it is seen stronger than its strongest row so far.
 *
 * Not thread-safe: call it from one thread. The caller has already written the header to [out].
 * Each row is written straight to [out] (no buffering) so it survives a crash of the app.
 */
class Session(private val out: OutputStream) {
    private val aps = HashMap<String, Ap>()
    private val fixes = ArrayDeque<Pair<Long, Fix>>()
    private var resumedUs = 0L
    private var maxTsUs: Long? = null
    var rows = 0L
        private set
    var paused = false
        private set

    fun onFix(bootUs: Long, fix: Fix) {
        fixes.addLast(bootUs to fix)
        val newest = fixes.maxOf { it.first }
        fixes.removeAll { newest - it.first > FIX_HISTORY_US }
    }

    private fun nearestFix(ts: Long): Fix? =
        fixes.minByOrNull { abs(it.first - ts) }
            ?.takeIf { abs(it.first - ts) <= FIX_MAX_SKEW_US }
            ?.second

    /** Returns the BSSIDs written to the file for the first time. */
    @Throws(IOException::class)
    fun onScan(bootUs: Long, unixNow: Long, raws: List<RawAp>): List<String> {
        val firstWritten = mutableListOf<String>()
        if (paused) return firstWritten
        for (raw in raws) {
            if (raw.timestampUs < resumedUs) continue
            if (aps[raw.bssid]?.lastTimestampUs == raw.timestampUs) continue
            maxTsUs = maxOf(maxTsUs ?: raw.timestampUs, raw.timestampUs)
            val ageS = maxOf(0L, bootUs - raw.timestampUs) / 1_000_000
            val heard = unixNow - ageS
            val fix = nearestFix(raw.timestampUs)
            val ap = aps.getOrPut(raw.bssid) {
                Ap(raw.bssid, "", "", 0, raw.rssi, heard, heard, 0, null)
            }
            ap.ssid = raw.ssid
            ap.capabilities = raw.capabilities
            ap.frequencyMhz = raw.frequencyMhz
            ap.rssi = raw.rssi
            ap.lastSeen = heard
            val better = ap.best.let { it == null || raw.rssi > it.rssi }
            if (fix != null && better) {
                // On error the timestamp stays old, so the same cached sighting is retried.
                out.write(Wigle.row(raw, heard, fix).toByteArray(Charsets.UTF_8))
                rows++
                val first = ap.best == null
                ap.best = Best(raw.rssi, fix, heard)
                if (first) firstWritten += raw.bssid
            }
            ap.lastTimestampUs = raw.timestampUs
        }
        return firstWritten
    }

    fun setPaused(paused: Boolean, bootUs: Long) {
        if (this.paused && !paused) resumedUs = bootUs
        this.paused = paused
    }

    /** Copies, safe to hand to another thread. */
    fun snapshot(): List<Ap> = aps.values.map { it.copy() }

    operator fun get(bssid: String): Ap? = aps[bssid]

    fun stats(bootUs: Long, unixNow: Long): Stats {
        val located = aps.values.count { it.best != null }
        return Stats(
            seen = aps.size,
            located = located,
            unlocated = aps.size - located,
            rows = rows,
            newPerMin = aps.values.count { it.firstSeen > unixNow - 60 },
            scanAgeS = maxTsUs?.let { maxOf(0L, bootUs - it) / 1_000_000 },
        )
    }
}

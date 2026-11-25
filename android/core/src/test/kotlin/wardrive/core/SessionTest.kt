package wardrive.core

import java.io.ByteArrayOutputStream
import java.io.IOException
import java.io.OutputStream
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFailsWith
import kotlin.test.assertNotNull
import kotlin.test.assertNull
import kotlin.test.assertTrue

class SessionTest {
    private val s = 1_000_000L
    private val t0 = 1_700_000_000L
    private val fix = Fix(48.20831, 16.3725, 170.0, 4.0)
    private val fix2 = Fix(48.3, 16.4, 171.0, 5.0)

    private fun raw(bssid: String, rssi: Int, ts: Long) = RawAp(bssid, "n", rssi, 2437, ts, "[ESS]")
    private fun lines(o: ByteArrayOutputStream) = o.toString(Charsets.UTF_8).lines().filter { it.isNotEmpty() }

    @Test
    fun newApWithFixIsWrittenOnce() {
        val o = ByteArrayOutputStream()
        val ss = Session(o)
        ss.onFix(100 * s, fix)
        assertEquals(listOf("a"), ss.onScan(101 * s, t0, listOf(raw("a", -60, 100 * s))))
        assertEquals(1, lines(o).size)
        assertTrue("2023-11-14 22:13:19" in o.toString()) // heard 1 s before unixNow
        assertTrue(ss.onScan(104 * s, t0 + 3, listOf(raw("a", -60, 100 * s))).isEmpty())
        assertEquals(1, lines(o).size)
    }

    @Test
    fun strongerSightingAppendsWeakerDoesNot() {
        val o = ByteArrayOutputStream()
        val ss = Session(o)
        ss.onFix(100 * s, fix)
        ss.onScan(100 * s, t0, listOf(raw("a", -60, 100 * s)))
        ss.onFix(105 * s, fix2)
        assertTrue(ss.onScan(105 * s, t0 + 5, listOf(raw("a", -70, 105 * s))).isEmpty())
        assertEquals(1, lines(o).size)
        assertTrue(ss.onScan(106 * s, t0 + 6, listOf(raw("a", -50, 106 * s))).isEmpty())
        assertEquals(2, lines(o).size)
        assertEquals(-50, ss["a"]!!.best!!.rssi)
        assertEquals(-50, ss["a"]!!.rssi)
    }

    @Test
    fun noFixIsUnlocatedThenWrittenWhenFixArrives() {
        val ss = Session(ByteArrayOutputStream())
        assertTrue(ss.onScan(100 * s, t0, listOf(raw("a", -60, 100 * s))).isEmpty())
        assertEquals(Stats(1, 0, 1, 0, 1, 0), ss.stats(100 * s, t0))
        ss.onFix(130 * s, fix)
        assertEquals(listOf("a"), ss.onScan(131 * s, t0 + 31, listOf(raw("a", -80, 130 * s))))
        assertEquals(0, ss.stats(131 * s, t0 + 31).unlocated)
    }

    @Test
    fun staleSightingIsUnlocated() {
        val o = ByteArrayOutputStream()
        val ss = Session(o)
        ss.onFix(200 * s, fix)
        assertTrue(ss.onScan(200 * s, t0, listOf(raw("a", -60, 110 * s))).isEmpty())
        assertEquals(0, o.size())
        assertEquals(t0 - 90, ss["a"]!!.firstSeen)
    }

    @Test
    fun nearestFixIsUsedAndSkewLimitHolds() {
        val ss = Session(ByteArrayOutputStream())
        ss.onFix(100 * s, fix)
        ss.onFix(108 * s, fix2)
        ss.onScan(109 * s, t0, listOf(raw("a", -60, 107 * s)))
        assertEquals(fix2, ss["a"]!!.best!!.fix)
        assertTrue(ss.onScan(125 * s, t0 + 16, listOf(raw("b", -60, 119 * s))).isEmpty())
        ss.onScan(126 * s, t0 + 17, listOf(raw("c", -60, 118 * s)))
        assertNotNull(ss["c"]!!.best)
    }

    @Test
    fun pauseIgnoresSightingsHeardWhilePaused() {
        val ss = Session(ByteArrayOutputStream())
        ss.onFix(100 * s, fix)
        ss.setPaused(true, 100 * s)
        assertTrue(ss.paused)
        assertTrue(ss.onScan(101 * s, t0, listOf(raw("a", -60, 101 * s))).isEmpty())
        assertEquals(0, ss.stats(101 * s, t0).seen)
        ss.onFix(104 * s, fix)
        ss.setPaused(false, 105 * s)
        assertTrue(ss.onScan(106 * s, t0 + 5, listOf(raw("a", -60, 104 * s))).isEmpty())
        assertEquals(0, ss.stats(106 * s, t0 + 5).seen)
        ss.onFix(106 * s, fix)
        assertEquals(1, ss.onScan(107 * s, t0 + 6, listOf(raw("a", -60, 106 * s))).size)
    }

    @Test
    fun writeErrorIsThrownAndRetried() {
        val failOnce = object : OutputStream() {
            var failed = false
            override fun write(b: Int) = write(byteArrayOf(b.toByte()), 0, 1)
            override fun write(b: ByteArray, off: Int, len: Int) {
                if (!failed) {
                    failed = true
                    throw IOException("boom")
                }
            }
        }
        val ss = Session(failOnce)
        ss.onFix(100 * s, fix)
        assertFailsWith<IOException> { ss.onScan(100 * s, t0, listOf(raw("a", -60, 100 * s))) }
        assertNull(ss["a"]!!.best)
        // the same cached sighting, re-submitted, is written this time
        assertEquals(1, ss.onScan(103 * s, t0 + 3, listOf(raw("a", -60, 100 * s))).size)
    }

    @Test
    fun oldFixesAreDroppedAndFutureTimestampIsAgeZero() {
        val ss = Session(ByteArrayOutputStream())
        ss.onFix(100 * s, fix)
        ss.onFix(300 * s, fix2)
        assertTrue(ss.onScan(300 * s, t0, listOf(raw("a", -60, 101 * s))).isEmpty())
        ss.onScan(300 * s, t0, listOf(raw("b", -60, 301 * s)))
        assertEquals(t0, ss["b"]!!.firstSeen)
    }

    @Test
    fun snapshotIsACopy() {
        val ss = Session(ByteArrayOutputStream())
        ss.onScan(100 * s, t0, listOf(raw("a", -60, 100 * s)))
        val snap = ss.snapshot()
        ss.onScan(101 * s, t0 + 1, listOf(raw("a", -40, 101 * s)))
        assertEquals(-60, snap.single().rssi)
    }
}

package wardrive.core

import java.io.File
import java.nio.file.Files
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class FormatTest {
    private fun ap(ssid: String) = RawAp("aa:bb:cc:dd:ee:ff", ssid, -48, 2437, 1, "[WPA2-PSK-CCMP][ESS]")
    private val fix = Fix(48.20831, 16.3725, 170.0, 4.0)

    @Test
    fun headerLines() {
        val h = Wigle.header(DeviceInfo("Pixel 7, Pro", "16", "panther", "", "", "google"), "1.0")
        val l = h.split("\n")
        assertEquals(
            "WigleWifi-1.6,appRelease=1.0,model=Pixel 7  Pro,release=16,device=panther," +
                "display=,board=,brand=google,star=Sol,body=3,subBody=0",
            l[0],
        )
        assertEquals(
            "MAC,SSID,AuthMode,FirstSeen,Channel,Frequency,RSSI,CurrentLatitude," +
                "CurrentLongitude,AltitudeMeters,AccuracyMeters,RCOIs,MfgrId,Type",
            l[1],
        )
        assertEquals(listOf(""), l.drop(2))
    }

    @Test
    fun plainRow() {
        assertEquals(
            "aa:bb:cc:dd:ee:ff,Home,[WPA2-PSK-CCMP][ESS],2023-11-14 22:13:20,6,2437,-48," +
                "48.208310,16.372500,170.0,4.0,,,WIFI\n",
            Wigle.row(ap("Home"), 1_700_000_000, fix),
        )
    }

    @Test
    fun escapeHostileFields() {
        assertEquals("plain", Wigle.escape("plain"))
        assertEquals("\"a,b\"", Wigle.escape("a,b"))
        assertEquals("\"say \"\"hi\"\"\"", Wigle.escape("say \"hi\""))
        assertEquals("\"two\nlines\"", Wigle.escape("two\nlines"))
        val r = Wigle.row(ap("x,\"y\"\n\u001b[2J"), 0, fix)
        assertTrue(r.startsWith("aa:bb:cc:dd:ee:ff,\"x,\"\"y\"\"\n\u001b[2J\",[WPA2"))
        assertTrue(r.endsWith(",,,WIFI\n"))
    }

    @Test
    fun stamps() {
        assertEquals("1970-01-01 00:00:00", utcStamp(0))
        assertEquals("2023-11-14 22:13:20", utcStamp(1_700_000_000))
        assertEquals("2000-02-29 00:00:00", utcStamp(951_782_400))
        assertEquals("2000-02-29 23:59:59", utcStamp(951_868_799))
        assertEquals("20231114-221320", fileStamp(1_700_000_000))
        assertEquals("p-20231114-221320.csv", sessionFileName("p", 1_700_000_000))
    }

    @Test
    fun channels() {
        for ((f, c) in listOf(2412 to 1, 2437 to 6, 2472 to 13, 2484 to 14, 5180 to 36, 5825 to 165,
            5955 to 1, 6115 to 33, 900 to 0, 0 to 0)) {
            assertEquals(c, channel(f), "$f")
        }
    }

    @Test
    fun securities() {
        for ((caps, sec) in listOf(
            "[WPA2-PSK-CCMP][RSN-PSK-CCMP][ESS][WPS]" to Security.WPA2,
            "[RSN-SAE-CCMP][ESS]" to Security.WPA3,
            "[RSN-PSK+SAE-CCMP][ESS]" to Security.WPA3,
            "[WPA-PSK-TKIP][ESS]" to Security.WPA,
            "[WPA2-EAP-CCMP][ESS]" to Security.EAP,
            "[WEP][ESS]" to Security.WEP,
            "[RSN-OWE-CCMP][ESS]" to Security.OPEN,
            "[ESS]" to Security.OPEN,
            "" to Security.OPEN,
        )) {
            assertEquals(sec, security(caps), caps)
        }
        assertTrue(Security.OPEN.isOpen && !Security.WPA2.isOpen)
        assertEquals("WPA3", Security.WPA3.label)
    }

    @Test
    fun displaySsidHidesControlChars() {
        assertEquals("<hidden>", displaySsid(""))
        assertEquals("a?[2Jb?c", displaySsid("a\u001b[2Jb\nc"))
        assertEquals("Café 📶", displaySsid("Café 📶"))
    }

    @Test
    fun names() {
        assertEquals("Pixel-7-Pro", sanitizeName("Pixel 7 Pro"))
        assertEquals("etc", sanitizeName("../../etc"))
        assertEquals("device", sanitizeName("!!!"))
        val d = Files.createTempDirectory("names").toFile()
        val a = deviceName(d, "Pixel 7")
        assertTrue(a.startsWith("Pixel-7-") && a.length == "Pixel-7-".length + 4, a)
        assertEquals(a, deviceName(d, "Pixel 7"))
        File(d, "device-id").writeText("zz\n")
        assertTrue(deviceName(d, "x") != "x-zz")
    }

    @Test
    fun sortAndFilter() {
        fun ap(b: String, ssid: String, rssi: Int, first: Long, caps: String) =
            Ap(b, ssid, caps, 2437, rssi, first, first, 0, null)
        val aps = listOf(
            ap("1", "b", -70, 10, "[ESS]"),
            ap("2", "A", -50, 30, "[WPA2-PSK-CCMP]"),
            ap("3", "", -60, 20, "[RSN-SAE-CCMP]"),
        )
        fun ids(sort: Sort, filter: Filter = Filter.ALL) = visible(aps, sort, filter).map { it.bssid }
        assertEquals(listOf("2", "3", "1"), ids(Sort.SIGNAL))
        assertEquals(listOf("2", "3", "1"), ids(Sort.NEWEST))
        assertEquals(listOf("3", "2", "1"), ids(Sort.NAME)) // "<hidden>" < "a" < "b"
        assertEquals(listOf("1"), ids(Sort.NAME, Filter.OPEN))
        assertEquals(listOf("3", "2"), ids(Sort.NAME, Filter.SECURED))
        assertEquals(Sort.SIGNAL, Sort.NAME.next())
        assertEquals(Filter.OPEN, Filter.ALL.next())
    }
}

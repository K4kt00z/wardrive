package wardrive.core

/** One access point from one Android scan result. `timestampUs` is µs since boot (incl. sleep). */
data class RawAp(
    val bssid: String,
    val ssid: String,
    val rssi: Int,
    val frequencyMhz: Int,
    val timestampUs: Long,
    val capabilities: String,
)

/** A GPS fix. When it was taken is passed alongside it, as µs since boot. */
data class Fix(val lat: Double, val lon: Double, val alt: Double, val accuracy: Double)

/** Wi-Fi channel number for a frequency; 0 = unknown. */
fun channel(f: Int): Int = when (f) {
    in 2412..2472 -> (f - 2407) / 5
    2484 -> 14
    in 5000..5895 -> (f - 5000) / 5
    in 5955..7115 -> (f - 5950) / 5
    else -> 0
}

enum class Security(val label: String) {
    OPEN("OPEN"), WEP("WEP"), WPA("WPA"), WPA2("WPA2"), WPA3("WPA3"), EAP("EAP");

    val isOpen: Boolean get() = this == OPEN
}

fun security(caps: String): Security = when {
    "EAP" in caps -> Security.EAP
    "SAE" in caps -> Security.WPA3
    "OWE" in caps -> Security.OPEN
    "WPA2" in caps || "RSN" in caps -> Security.WPA2
    "WPA" in caps -> Security.WPA
    "WEP" in caps -> Security.WEP
    else -> Security.OPEN
}

/** SSID safe to show: hidden networks get a label, control characters become '?'. */
fun displaySsid(ssid: String): String =
    if (ssid.isEmpty()) "<hidden>" else clean(ssid)

/** Text from the air or from a server: no control characters reach the screen. */
fun clean(s: String): String = buildString(s.length) {
    for (c in s) append(if (c.isISOControl()) '?' else c)
}

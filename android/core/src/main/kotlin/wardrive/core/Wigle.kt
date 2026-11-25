package wardrive.core

import java.time.Instant
import java.time.ZoneOffset
import java.time.format.DateTimeFormatter
import java.util.Locale

data class DeviceInfo(
    val model: String = "",
    val release: String = "",
    val device: String = "",
    val display: String = "",
    val board: String = "",
    val brand: String = "",
)

/** WiGLE CSV 1.6. */
object Wigle {
    private fun headerField(s: String) =
        buildString { for (c in s) append(if (c == ',' || c.isISOControl()) ' ' else c) }

    /** The two WiGLE header lines, each ending in a newline. */
    fun header(info: DeviceInfo, appRelease: String): String =
        "WigleWifi-1.6,appRelease=${headerField(appRelease)},model=${headerField(info.model)}," +
            "release=${headerField(info.release)},device=${headerField(info.device)}," +
            "display=${headerField(info.display)},board=${headerField(info.board)}," +
            "brand=${headerField(info.brand)},star=Sol,body=3,subBody=0\n" +
            "MAC,SSID,AuthMode,FirstSeen,Channel,Frequency,RSSI,CurrentLatitude,CurrentLongitude," +
            "AltitudeMeters,AccuracyMeters,RCOIs,MfgrId,Type\n"

    /** Quote a CSV field if it contains a comma, quote or line break. */
    fun escape(field: String): String =
        if (field.any { it == ',' || it == '"' || it == '\n' || it == '\r' }) {
            "\"" + field.replace("\"", "\"\"") + "\""
        } else {
            field
        }

    /** One WiGLE record, ending in a newline. */
    fun row(ap: RawAp, unix: Long, fix: Fix): String =
        listOf(
            escape(ap.bssid),
            escape(ap.ssid),
            escape(ap.capabilities),
            utcStamp(unix),
            channel(ap.frequencyMhz).toString(),
            ap.frequencyMhz.toString(),
            ap.rssi.toString(),
            "%.6f".format(Locale.ROOT, fix.lat),
            "%.6f".format(Locale.ROOT, fix.lon),
            "%.1f".format(Locale.ROOT, fix.alt),
            "%.1f".format(Locale.ROOT, fix.accuracy),
            "",
            "",
            "WIFI",
        ).joinToString(",") + "\n"
}

private val UTC_STAMP = DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm:ss", Locale.ROOT)
    .withZone(ZoneOffset.UTC)
private val FILE_STAMP = DateTimeFormatter.ofPattern("yyyyMMdd-HHmmss", Locale.ROOT)
    .withZone(ZoneOffset.UTC)

/** "YYYY-MM-DD HH:MM:SS" in UTC. */
fun utcStamp(unix: Long): String = UTC_STAMP.format(Instant.ofEpochSecond(unix))

/** "YYYYMMDD-HHMMSS" in UTC, for file names. */
fun fileStamp(unix: Long): String = FILE_STAMP.format(Instant.ofEpochSecond(unix))

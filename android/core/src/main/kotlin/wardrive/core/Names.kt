package wardrive.core

import java.io.File
import java.security.SecureRandom

/** Letters, digits and '_' kept; runs of anything else become one '-'. */
fun sanitizeName(s: String): String {
    val out = StringBuilder()
    for (c in s) {
        val m = if ((c in 'a'..'z') || (c in 'A'..'Z') || (c in '0'..'9') || c == '_') c else '-'
        if (m != '-' || !out.endsWith('-')) out.append(m)
    }
    return out.trim('-').toString().ifEmpty { "device" }
}

/** `<model>-<4 hex digits>`; the digits are generated once and kept in `<dir>/device-id`. */
fun deviceName(dir: File, model: String): String {
    val f = File(dir, "device-id")
    val valid = Regex("[0-9a-f]{4}")
    val kept = runCatching { f.readText().trim() }.getOrNull()
    val id = if (kept != null && valid.matches(kept)) {
        kept
    } else {
        val b = ByteArray(2).also { SecureRandom().nextBytes(it) }
        "%02x%02x".format(b[0], b[1]).also { f.writeText("$it\n") }
    }
    return "${sanitizeName(model)}-$id"
}

/** The CSV file name for a session started at [unix]. */
fun sessionFileName(name: String, unix: Long) = "$name-${fileStamp(unix)}.csv"

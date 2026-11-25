package wardrive.app

import kotlinx.coroutines.flow.MutableStateFlow
import wardrive.core.Ap
import wardrive.core.Fix
import wardrive.core.Stats

sealed interface GpsState {
    data object Searching : GpsState
    data class HasFix(val fix: Fix) : GpsState
    data class Error(val message: String) : GpsState
}

sealed interface SyncStatus {
    data object Off : SyncStatus
    data object Never : SyncStatus
    data object Running : SyncStatus
    data class Ok(val atElapsedMs: Long, val files: Int) : SyncStatus
    data class Failed(val message: String) : SyncStatus
}

/** Everything the screen shows; the service publishes a new one about once a second. */
data class Snapshot(
    val running: Boolean = false,
    val stopping: Boolean = false,
    val paused: Boolean = false,
    val name: String = "",
    val fileName: String? = null,
    val startedElapsedMs: Long = 0,
    val gps: GpsState = GpsState.Searching,
    val scanError: String? = null,
    val sync: SyncStatus = SyncStatus.Off,
    val syncDest: String = "",
    val stats: Stats = Stats(),
    val aps: List<Ap> = emptyList(),
    /** One line about the last finished session. */
    val summary: String? = null,
)

/** Process-wide state shared by the service (writer) and the UI (reader). */
object Live {
    val state = MutableStateFlow(Snapshot())
}

package wardrive.core

enum class Sort(val label: String) {
    SIGNAL("signal"), NEWEST("newest"), NAME("name");

    fun next() = entries[(ordinal + 1) % entries.size]
}

enum class Filter(val label: String) {
    ALL("all"), OPEN("open"), SECURED("secured");

    fun next() = entries[(ordinal + 1) % entries.size]
}

/** The APs to list, filtered and sorted; ties are broken by BSSID so the order is stable. */
fun visible(aps: Collection<Ap>, sort: Sort, filter: Filter): List<Ap> {
    val kept = aps.filter {
        when (filter) {
            Filter.ALL -> true
            Filter.OPEN -> security(it.capabilities).isOpen
            Filter.SECURED -> !security(it.capabilities).isOpen
        }
    }
    return when (sort) {
        Sort.SIGNAL -> kept.sortedWith(compareBy({ -it.rssi }, { it.bssid }))
        Sort.NEWEST -> kept.sortedWith(compareBy({ -it.firstSeen }, { it.bssid }))
        Sort.NAME -> kept.sortedWith(compareBy({ displaySsid(it.ssid).lowercase() }, { it.bssid }))
    }
}

use crate::app::{App, Event, GpsState, SyncStatus};
use crate::scan::{channel, display_ssid, security};
use crate::tui::view::clean;
use crate::{clock, session::Ap};
use std::io::Write;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

const STATUS_EVERY: Duration = Duration::from_secs(60);

fn ap_line(ap: &Ap) -> String {
    format!(
        "{:>4} dBm  ch {:>3}  {:<4}  {}  {}",
        ap.rssi,
        channel(ap.frequency_mhz),
        security(&ap.capabilities).label(),
        ap.bssid,
        display_ssid(&ap.ssid)
    )
}

fn status_line(app: &App) -> String {
    let st = app.session.stats(clock::boot_us(), clock::unix_now());
    let gps = match &app.gps {
        GpsState::Searching => "searching".to_string(),
        GpsState::Fix(f) => format!("fix ±{:.0}m", f.accuracy),
        GpsState::Error(e) => format!("error: {e}"),
    };
    let scan = st.scan_age_s.map_or("no scan yet".to_string(), |s| format!("scan {s}s ago"));
    let mut line = format!(
        "{} APs, {} rows, {} unlocated, GPS {gps}, {scan}",
        st.seen, st.rows, st.unlocated
    );
    match &app.sync {
        SyncStatus::Off => {}
        SyncStatus::Never => line.push_str(", sync never"),
        SyncStatus::Running => line.push_str(", sync running"),
        SyncStatus::Ok { at, files } => {
            line += &format!(", sync ok ({files} sent) {}s ago", at.elapsed().as_secs());
        }
        SyncStatus::Failed(e) => line += &format!(", sync failed: {e}"),
    }
    if let Some(e) = &app.scan_error {
        line += &format!(", scan error: {e}");
    }
    line
}

/// Default mode: prints newly written APs and status lines until `Event::Quit`.
pub fn run(app: &mut App, rx: &Receiver<Event>) {
    let say = |s: String| {
        let _ = writeln!(std::io::stdout(), "{}", clean(&s));
    };
    let mut last = Instant::now();
    let mut shown = (app.scan_error.clone(), app.sync.clone());
    loop {
        match rx.recv_timeout(STATUS_EVERY.saturating_sub(last.elapsed())) {
            Ok(Event::Quit) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(ev) => {
                for b in app.handle(ev) {
                    if let Some(ap) = app.session.get(&b) {
                        say(ap_line(ap));
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
        }
        // "Running" alone is not worth a line; its outcome is.
        let changed = app.scan_error != shown.0
            || (app.sync != shown.1 && app.sync != SyncStatus::Running);
        if changed || last.elapsed() >= STATUS_EVERY {
            say(status_line(app));
            last = Instant::now();
            shown = (app.scan_error.clone(), app.sync.clone());
        }
    }
}

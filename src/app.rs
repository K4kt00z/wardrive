use crate::config::{Config, SyncConfig, device_info, preflight};
use crate::gps::{Fix, parse_fix};
use crate::scan::{RawAp, parse_scan};
use crate::session::Session;
use crate::{clock, cmd, headless, sync, timefmt, tui, wigle};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

pub const FINAL_SYNC_WAIT: Duration = Duration::from_secs(30);

pub enum Event {
    Scan(Result<Vec<RawAp>, String>),
    Fix(Result<Option<Fix>, String>),
    SyncStarted,
    SyncDone(Result<usize, String>),
    Input(ratatui::crossterm::event::Event), // sent only by the TUI input thread
    Quit,                                    // SIGINT / SIGTERM / SIGHUP
}

#[derive(Debug, Clone, PartialEq)]
pub enum GpsState {
    Searching,
    Fix(Fix),
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum SyncStatus {
    Off,
    Never,
    Running,
    Ok { at: Instant, files: usize },
    Failed(String),
}

pub(crate) enum SyncCmd {
    Now,
    Final,
}

pub struct App {
    pub cfg: Config,
    pub session: Session<std::fs::File>,
    pub gps: GpsState,
    pub scan_error: Option<String>, // last scan or file-write error; cleared by the next good scan
    pub sync: SyncStatus,
    pub started: Instant,
    pub file_name: String,
    pub(crate) sync_tx: Option<Sender<SyncCmd>>,
}

impl App {
    /// Applies a worker event; returns BSSIDs written for the first time. Ignores Input and Quit.
    pub fn handle(&mut self, ev: Event) -> Vec<String> {
        match ev {
            Event::Scan(Ok(raws)) => {
                match self.session.on_scan(clock::boot_us(), clock::unix_now(), raws) {
                    Ok(first) => {
                        self.scan_error = None;
                        return first;
                    }
                    Err(e) => self.scan_error = Some(format!("writing {}: {e}", self.file_name)),
                }
            }
            // Seen on a real phone: Termux:API serves nothing else while a GPS request waits for a fix.
            Event::Scan(Err(e)) if e.contains("timed out") && !matches!(self.gps, GpsState::Fix(_)) => {
                self.scan_error = Some("scans blocked until GPS gets a fix (Termux:API limit)".into())
            }
            Event::Scan(Err(e)) => self.scan_error = Some(e),
            Event::Fix(Ok(Some(fix))) => {
                self.session.on_fix(clock::boot_us().saturating_sub(fix.age_ms * 1000), fix);
                self.gps = GpsState::Fix(fix);
            }
            Event::Fix(Ok(None)) => self.gps = GpsState::Searching,
            Event::Fix(Err(e)) => self.gps = GpsState::Error(e),
            Event::SyncStarted => self.sync = SyncStatus::Running,
            Event::SyncDone(Ok(files)) => self.sync = SyncStatus::Ok { at: Instant::now(), files },
            Event::SyncDone(Err(e)) => self.sync = SyncStatus::Failed(e),
            Event::Input(_) | Event::Quit => {}
        }
        Vec::new()
    }

    pub fn toggle_pause(&mut self) {
        let paused = !self.session.paused();
        self.session.set_paused(paused, clock::boot_us());
    }

    /// No-op when sync is off or already running (taps must not queue passes ahead of exit).
    pub fn sync_now(&self) {
        if self.sync == SyncStatus::Running {
            return;
        }
        if let Some(tx) = &self.sync_tx {
            let _ = tx.send(SyncCmd::Now);
        }
    }
}

fn spawn_scan(tx: Sender<Event>, poll: Duration, scan_cmd: Option<String>) {
    let t = Duration::from_secs(15);
    thread::spawn(move || {
        loop {
            if let Some(c) = &scan_cmd {
                let _ = cmd::run("sh", &["-c", c], None, t);
            }
            let r =
                cmd::run("termux-wifi-scaninfo", &[], None, t).and_then(|o| parse_scan(&o.stdout));
            if tx.send(Event::Scan(r)).is_err() {
                return;
            }
            thread::sleep(poll);
        }
    });
}

/// Process group of the running GPS keep-alive, 0 when none.
static GPS_KEEPALIVE: AtomicI32 = AtomicI32::new(0);

/// Kills the GPS keep-alive so the phone stops powering GPS after we exit.
pub fn stop_gps() {
    let pg = GPS_KEEPALIVE.swap(0, Ordering::SeqCst);
    if pg > 0 {
        // SAFETY: plain syscall; the keep-alive was started as leader of its own group.
        unsafe { libc::kill(-pg, libc::SIGKILL) };
    }
}

/// Measured on a real phone: `-r once` takes ~40 s per fix and Termux:API serves no scan
/// meanwhile, while a streaming `-r updates` request keeps GPS on and `-r last` then returns a
/// fresh fix in ~2 s without blocking scans. So: poll `last`, and start `updates` when it is stale.
// shortcut: SIGKILL of wardrive leaves the keep-alive running; add PR_SET_PDEATHSIG if that bites.
fn spawn_gps(tx: Sender<Event>) {
    thread::spawn(move || {
        let mut keep: Option<Child> = None;
        loop {
            let r = cmd::run("termux-location", &["-p", "gps", "-r", "last"], None, Duration::from_secs(15))
                .and_then(|o| parse_fix(&o.stdout));
            // The streaming request exits after its first fix but Android keeps GPS on. Restart
            // it only when fixes went stale: each start blocks Termux:API until its first fix.
            let running = keep.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
            if !running && !matches!(r, Ok(Some(_))) {
                keep = Command::new("termux-location")
                    .args(["-p", "gps", "-r", "updates"])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .process_group(0)
                    .spawn()
                    .ok();
                GPS_KEEPALIVE.store(keep.as_ref().map_or(0, |c| c.id() as i32), Ordering::SeqCst);
            }
            if tx.send(Event::Fix(r)).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(1));
        }
    });
}

/// Returns the command sender and the channel that carries the final sync's result.
fn spawn_sync(
    tx: Sender<Event>,
    cfg: SyncConfig,
    out: PathBuf,
    every: Duration,
) -> (Sender<SyncCmd>, Receiver<Result<usize, String>>) {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    thread::spawn(move || {
        loop {
            let last = match cmd_rx.recv_timeout(every) {
                Ok(SyncCmd::Now) | Err(RecvTimeoutError::Timeout) => false,
                Ok(SyncCmd::Final) => true,
                Err(RecvTimeoutError::Disconnected) => return,
            };
            let _ = tx.send(Event::SyncStarted);
            let r = sync::sync_once("ssh", &cfg, &out);
            let _ = tx.send(Event::SyncDone(r.clone()));
            if last {
                let _ = done_tx.send(r);
                return;
            }
        }
    });
    (cmd_tx, done_rx)
}

fn spawn_signals(tx: Sender<Event>) -> Result<(), String> {
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    let mut signals = signal_hook::iterator::Signals::new([SIGINT, SIGTERM, SIGHUP])
        .map_err(|e| format!("cannot install signal handlers: {e}"))?;
    thread::spawn(move || {
        for _ in signals.forever() {
            let _ = tx.send(Event::Quit);
        }
    });
    Ok(())
}

pub fn run(cfg: Config) -> Result<(), String> {
    preflight(&cfg)?;
    let file_name = format!("{}-{}.csv", cfg.name, timefmt::file_stamp(clock::unix_now()));
    let path = cfg.out.join(&file_name);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| format!("cannot create {}: {e}", path.display()))?;
    file.write_all(wigle::header(&device_info()).as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let _ = cmd::run("termux-wake-lock", &[], None, Duration::from_secs(5));

    let (tx, rx) = mpsc::channel();
    spawn_signals(tx.clone())?;
    spawn_scan(tx.clone(), cfg.poll, cfg.scan_cmd.clone());
    spawn_gps(tx.clone());
    let (sync_tx, done_rx) = match cfg.sync.clone() {
        Some(s) => {
            let (c, d) = spawn_sync(tx.clone(), s, cfg.out.clone(), cfg.sync_every);
            (Some(c), Some(d))
        }
        None => (None, None),
    };
    let mut app = App {
        sync: if sync_tx.is_some() { SyncStatus::Never } else { SyncStatus::Off },
        cfg,
        session: Session::new(file),
        gps: GpsState::Searching,
        scan_error: None,
        started: Instant::now(),
        file_name,
        sync_tx,
    };

    let result = if app.cfg.tui {
        tui::run(&mut app, tx, &rx)
    } else {
        headless::run(&mut app, &rx);
        Ok(())
    };

    // Shutdown: the final sync queues behind any running one; the whole wait is capped.
    let final_sync = match (&app.sync_tx, done_rx) {
        (Some(c), Some(done)) => {
            let _ = c.send(SyncCmd::Final);
            let _ = writeln!(std::io::stdout(), "final sync…");
            match done.recv_timeout(FINAL_SYNC_WAIT) {
                Ok(Ok(n)) => format!("final sync sent {n} file(s)"),
                Ok(Err(e)) => format!("final sync failed: {e}"),
                Err(_) => "final sync timed out".to_string(),
            }
        }
        _ => "sync off".to_string(),
    };
    stop_gps();
    let _ = cmd::run("termux-wake-unlock", &[], None, Duration::from_secs(5));
    let st = app.session.stats(clock::boot_us(), clock::unix_now());
    let summary = format!(
        "{} APs seen, {} rows written to {}; {final_sync}",
        st.seen,
        st.rows,
        path.display()
    );
    let _ = writeln!(std::io::stdout(), "{}", tui::view::clean(&summary));
    result
}

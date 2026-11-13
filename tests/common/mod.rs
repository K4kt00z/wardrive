#![allow(dead_code)]

use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

pub const BSSID: &str = "aa:bb:cc:dd:ee:ff";

pub fn script(dir: &Path, name: &str, body: &str) {
    let p = dir.join(name);
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
}

/// Fake Termux commands, `getprop` and an `ssh` that runs the remote command locally.
pub fn fake_bin(dir: &Path) {
    script(
        dir,
        "termux-wifi-scaninfo",
        r#"ts=$(awk '{printf "%d", $1*1000000}' /proc/uptime)
printf '[{"bssid":"aa:bb:cc:dd:ee:ff","ssid":"Te,st","frequency_mhz":2437,"rssi":-50,'
printf '"timestamp":%s,"capabilities":"[WPA2-PSK-CCMP][ESS]"}]\n' "$ts""#,
    );
    // The real command blocks about a second with a lock; the sleep keeps the GPS loop calm.
    script(
        dir,
        "termux-location",
        r#"sleep 0.5
echo '{"latitude":48.20831,"longitude":16.3725,"altitude":170.0,"accuracy":4.0,'\
'"bearing":0.0,"speed":0.0,"elapsedMs":12,"provider":"gps"}'"#,
    );
    script(dir, "getprop", r#"[ "$1" = ro.product.model ] && echo 'Pixel 7'; exit 0"#);
    script(dir, "termux-wake-lock", "exit 0");
    script(dir, "termux-wake-unlock", "exit 0");
    script(dir, "ssh", "for a; do last=$a; done\nexec sh -c \"$last\"");
}

/// Runs the built binary with only `dir` (plus the base system) on PATH; stdout and stderr piped.
pub fn spawn(dir: &Path, args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_wardrive"))
        .args(args)
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", dir.display()))
        .env("HOME", dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

pub fn signal(child: &Child, sig: i32) {
    // SAFETY: plain syscall on our own child's pid.
    unsafe { libc::kill(child.id() as i32, sig) };
}

/// Waits for exit; kills the child and panics if it takes longer than `limit`.
pub fn wait_within(child: &mut Child, limit: Duration) -> ExitStatus {
    let start = Instant::now();
    loop {
        if let Some(s) = child.try_wait().unwrap() {
            return s;
        }
        if start.elapsed() > limit {
            let _ = child.kill();
            panic!("did not exit within {limit:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn read_all(r: Option<impl std::io::Read>) -> String {
    let mut s = String::new();
    if let Some(mut r) = r {
        r.read_to_string(&mut s).unwrap();
    }
    s
}

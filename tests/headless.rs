mod common;

use common::*;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn csvs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "csv"))
        .collect();
    v.sort();
    v
}

/// Bin dir, output dir, remote dir and key file inside one temp dir.
fn setup() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let t = tempfile::tempdir().unwrap();
    fake_bin(t.path());
    let (out, remote, key) = (t.path().join("o"), t.path().join("remote"), t.path().join("k"));
    std::fs::write(&key, "key").unwrap();
    (t, out, remote, key)
}

fn sync_args<'a>(out: &'a str, key: &'a str, dest: &'a str) -> Vec<&'a str> {
    vec![
        "--out", out, "--name", "t", "--poll", "1", "--ssh-key", key, "--ssh-dest", dest,
        "--sync-every", "1",
    ]
}

fn assert_synced(out: &Path, remote: &Path) -> String {
    let files = csvs(out);
    assert_eq!(files.len(), 1, "{files:?}");
    let name = files[0].file_name().unwrap();
    assert!(name.to_str().unwrap().starts_with("t-"), "{name:?}");
    let local = std::fs::read(&files[0]).unwrap();
    assert_eq!(std::fs::read(remote.join(name)).unwrap(), local);
    for e in std::fs::read_dir(remote).unwrap() {
        let n = e.unwrap().file_name();
        assert!(!n.to_str().unwrap().ends_with(".part"), "{n:?}");
    }
    String::from_utf8(local).unwrap()
}

#[test]
fn logs_and_syncs_then_exits_on_sigint() {
    let (t, out, remote, key) = setup();
    let dest = format!("u@h:{}", remote.display());
    let (o, k) = (out.to_str().unwrap(), key.to_str().unwrap());
    let mut c = spawn(t.path(), &sync_args(o, k, &dest));
    std::thread::sleep(Duration::from_secs(4));
    signal(&c, libc::SIGINT);
    let status = wait_within(&mut c, Duration::from_secs(35));
    let stdout = read_all(c.stdout.take());
    assert!(status.success(), "{status:?} {}", read_all(c.stderr.take()));
    let csv = assert_synced(&out, &remote);
    let lines: Vec<&str> = csv.lines().collect();
    assert!(lines[0].starts_with("WigleWifi-1.6,"), "{csv}");
    assert!(lines[1].starts_with("MAC,SSID,"), "{csv}");
    assert!(
        lines.iter().any(|l| l.starts_with(r#"aa:bb:cc:dd:ee:ff,"Te,st",[WPA2-PSK-CCMP][ESS],"#)
            && l.ends_with(",48.208310,16.372500,170.0,4.0,,,WIFI")),
        "{csv}"
    );
    assert!(stdout.contains(BSSID), "{stdout}");
}

#[test]
fn sighup_with_closed_stdout_still_syncs() {
    let (t, out, remote, key) = setup();
    let dest = format!("u@h:{}", remote.display());
    let (o, k) = (out.to_str().unwrap(), key.to_str().unwrap());
    let mut c = spawn(t.path(), &sync_args(o, k, &dest));
    drop(c.stdout.take());
    std::thread::sleep(Duration::from_secs(4));
    signal(&c, libc::SIGHUP);
    let status = wait_within(&mut c, Duration::from_secs(35));
    assert!(status.success(), "{status:?} {}", read_all(c.stderr.take()));
    assert!(assert_synced(&out, &remote).contains(BSSID));
}

#[test]
fn hanging_scan_command_does_not_block_exit() {
    let (t, out, _, _) = setup();
    script(t.path(), "termux-wifi-scaninfo", "sleep 20");
    let mut c = spawn(t.path(), &["--out", out.to_str().unwrap(), "--name", "t"]);
    std::thread::sleep(Duration::from_secs(2));
    signal(&c, libc::SIGINT);
    assert!(wait_within(&mut c, Duration::from_secs(5)).success());
}

#[test]
fn missing_termux_api_gives_install_hint() {
    let (t, out, _, _) = setup();
    std::fs::remove_file(t.path().join("termux-wifi-scaninfo")).unwrap();
    let mut c = spawn(t.path(), &["--out", out.to_str().unwrap(), "--name", "t"]);
    let status = wait_within(&mut c, Duration::from_secs(10));
    let stderr = read_all(c.stderr.take());
    assert_eq!(status.code(), Some(1));
    assert!(stderr.contains("pkg install termux-api"), "{stderr}");
}

#[test]
fn without_ssh_flags_ssh_is_never_run() {
    let (t, out, _, _) = setup();
    let marker = t.path().join("ssh-was-run");
    script(t.path(), "ssh", &format!("touch '{}'", marker.display()));
    let mut c = spawn(t.path(), &["--out", out.to_str().unwrap(), "--name", "t", "--poll", "1"]);
    std::thread::sleep(Duration::from_secs(3));
    signal(&c, libc::SIGINT);
    assert!(wait_within(&mut c, Duration::from_secs(10)).success());
    assert!(!marker.exists());
}

#[test]
fn api_error_is_reported_not_fatal() {
    let (t, out, _, _) = setup();
    let msg = r#"{"API_ERROR":"Location needs to be enabled on the device"}"#;
    script(t.path(), "termux-wifi-scaninfo", &format!("echo '{msg}'"));
    let mut c = spawn(t.path(), &["--out", out.to_str().unwrap(), "--name", "t", "--poll", "1"]);
    std::thread::sleep(Duration::from_secs(3));
    signal(&c, libc::SIGINT);
    let status = wait_within(&mut c, Duration::from_secs(10));
    let stdout = read_all(c.stdout.take());
    assert!(status.success(), "{status:?}");
    assert!(stdout.contains("Location needs to be enabled"), "{stdout}");
}

#[test]
fn control_characters_never_reach_stdout() {
    let (t, out, _, _) = setup();
    let msg = r#"{"API_ERROR":"bad\u001b[2Jthing"}"#;
    script(t.path(), "termux-wifi-scaninfo", &format!("printf '%s\\n' '{msg}'"));
    let mut c = spawn(t.path(), &["--out", out.to_str().unwrap(), "--name", "t", "--poll", "1"]);
    std::thread::sleep(Duration::from_secs(3));
    signal(&c, libc::SIGINT);
    assert!(wait_within(&mut c, Duration::from_secs(10)).success());
    let stdout = read_all(c.stdout.take());
    assert!(stdout.contains("bad?[2Jthing"), "{stdout}");
    assert!(!stdout.contains('\x1b'), "{stdout:?}");
}

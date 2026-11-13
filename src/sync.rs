use crate::cmd;
use crate::config::SyncConfig;
use std::collections::BTreeMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const STATE_FILE: &str = ".sync-state";

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Uploads to `<name>.part` and renames only once all `size` bytes arrived, so the final name
/// never holds a partial file (a dropped connection looks like a normal EOF to the server).
pub fn remote_command(remote_dir: &str, name: &str, size: u64) -> String {
    let dir = remote_dir;
    let fin = shell_quote(&format!("{dir}/{name}"));
    let part = shell_quote(&format!("{dir}/{name}.part"));
    format!(
        "mkdir -p -- {} && head -c {size} > {part} && [ \"$(wc -c < {part})\" -eq {size} ] \
         && mv {part} {fin}",
        shell_quote(dir)
    )
}

/// 120 s plus 4 KB/s, so a big file on a weak link is not cut off forever.
fn upload_timeout(size: u64) -> Duration {
    Duration::from_secs(120 + size / 4096)
}

pub fn ssh_args(cfg: &SyncConfig, remote_cmd: &str) -> Vec<String> {
    let mut a: Vec<String> = vec!["-i".into(), cfg.key.display().to_string()];
    a.extend(["-p".into(), cfg.port.to_string()]);
    for o in [
        "BatchMode=yes",
        "IdentitiesOnly=yes",
        "StrictHostKeyChecking=accept-new",
        "ConnectTimeout=10",
        "ServerAliveInterval=5",
        "ServerAliveCountMax=2",
    ] {
        a.extend(["-o".into(), o.into()]);
    }
    a.extend(["--".into(), cfg.host.clone(), remote_cmd.into()]);
    a
}

/// Corrupt lines (or an unreadable file) are skipped, so the worst case is a re-upload.
fn load_state(out_dir: &Path) -> BTreeMap<String, u64> {
    let text = std::fs::read(out_dir.join(STATE_FILE)).unwrap_or_default();
    String::from_utf8_lossy(&text)
        .lines()
        .filter_map(|l| {
            let (name, size) = l.split_once('\t')?;
            Some((name.to_string(), size.parse().ok()?))
        })
        .collect()
}

fn save_state(out_dir: &Path, state: &BTreeMap<String, u64>) -> std::io::Result<()> {
    let text: String = state.iter().map(|(n, s)| format!("{n}\t{s}\n")).collect();
    let tmp = out_dir.join(format!("{STATE_FILE}.tmp"));
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, out_dir.join(STATE_FILE))
}

fn pending_with(
    out_dir: &Path,
    state: &BTreeMap<String, u64>,
) -> std::io::Result<Vec<(PathBuf, u64)>> {
    let mut v = Vec::new();
    for e in std::fs::read_dir(out_dir)? {
        let e = e?;
        let Ok(name) = e.file_name().into_string() else { continue };
        let ok = name.ends_with(".csv")
            && name.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
        if !ok || !e.file_type()?.is_file() {
            continue;
        }
        let size = e.metadata()?.len();
        if state.get(&name) != Some(&size) {
            v.push((e.path(), size));
        }
    }
    v.sort();
    Ok(v)
}

pub fn pending(out_dir: &Path) -> std::io::Result<Vec<(PathBuf, u64)>> {
    pending_with(out_dir, &load_state(out_dir))
}

/// Uploads every pending file using `ssh_program`. Ok(n) = files uploaded. On the first failure
/// returns Err(reason); files already uploaded in this pass stay recorded.
pub fn sync_once(ssh_program: &str, cfg: &SyncConfig, out_dir: &Path) -> Result<usize, String> {
    let mut state = load_state(out_dir);
    let files = pending_with(out_dir, &state).map_err(|e| format!("reading dir: {e}"))?;
    let mut sent = 0;
    for (path, _) in files {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        let fail = |why: String| format!("{why} ({name})");
        let file = File::open(&path).map_err(|e| fail(e.to_string()))?;
        let size = file.metadata().map_err(|e| fail(e.to_string()))?.len();
        let args = ssh_args(cfg, &remote_command(&cfg.remote_dir, &name, size));
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = cmd::run(ssh_program, &args, Some(file), upload_timeout(size)).map_err(fail)?;
        if !out.success {
            let line = out.stderr.lines().rev().map(str::trim).find(|l| !l.is_empty());
            return Err(fail(line.unwrap_or("ssh failed").to_string()));
        }
        state.insert(name.clone(), size);
        save_state(out_dir, &state).map_err(|e| fail(format!("saving state: {e}")))?;
        sent += 1;
    }
    Ok(sent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(dir: &Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        std::fs::write(&p, body).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.to_str().unwrap().to_string()
    }
    fn fake_ssh(dir: &Path) -> String {
        script(dir, "fake-ssh", "#!/bin/sh\nfor a; do last=$a; done\nexec sh -c \"$last\"\n")
    }
    fn failing_ssh(dir: &Path) -> String {
        script(
            dir,
            "failing-ssh",
            "#!/bin/sh\ncat >/dev/null; echo \"Permission denied (publickey).\" >&2; exit 255\n",
        )
    }
    fn cfg(remote: &Path) -> SyncConfig {
        SyncConfig {
            key: "/k".into(),
            host: "u@h".into(),
            remote_dir: remote.to_str().unwrap().into(),
            port: 22,
        }
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(
            remote_command("/srv/w", "a.csv", 42),
            "mkdir -p -- '/srv/w' && head -c 42 > '/srv/w/a.csv.part' \
             && [ \"$(wc -c < '/srv/w/a.csv.part')\" -eq 42 ] \
             && mv '/srv/w/a.csv.part' '/srv/w/a.csv'"
        );
    }
    #[test]
    fn timeout_grows_with_size() {
        assert_eq!(upload_timeout(0), Duration::from_secs(120));
        assert_eq!(upload_timeout(4096 * 600), Duration::from_secs(720));
    }
    #[test]
    fn args_are_exact() {
        let c =
            SyncConfig { key: "/k".into(), host: "u@h".into(), remote_dir: "/d".into(), port: 2222 };
        assert_eq!(
            ssh_args(&c, "CMD"),
            [
                "-i", "/k", "-p", "2222", "-o", "BatchMode=yes", "-o", "IdentitiesOnly=yes", "-o",
                "StrictHostKeyChecking=accept-new", "-o", "ConnectTimeout=10", "-o",
                "ServerAliveInterval=5", "-o", "ServerAliveCountMax=2", "--", "u@h", "CMD"
            ]
        );
    }
    #[test]
    fn uploads_then_skips_then_resends_grown_file() {
        let t = tempfile::tempdir().unwrap();
        let (out, remote) = (t.path().join("out"), t.path().join("remote"));
        std::fs::create_dir(&out).unwrap();
        let ssh = fake_ssh(t.path());
        let c = cfg(&remote);
        let a = out.join("a.csv");
        std::fs::write(&a, "one\n").unwrap();
        assert_eq!(sync_once(&ssh, &c, &out), Ok(1));
        assert_eq!(std::fs::read_to_string(remote.join("a.csv")).unwrap(), "one\n");
        assert!(!remote.join("a.csv.part").exists());
        assert_eq!(sync_once(&ssh, &c, &out), Ok(0));
        std::fs::write(&a, "one\ntwo\n").unwrap();
        assert_eq!(sync_once(&ssh, &c, &out), Ok(1));
        assert_eq!(std::fs::read_to_string(remote.join("a.csv")).unwrap(), "one\ntwo\n");
    }
    #[test]
    fn earlier_files_are_sent() {
        let t = tempfile::tempdir().unwrap();
        let (out, remote) = (t.path().join("out"), t.path().join("remote"));
        std::fs::create_dir(&out).unwrap();
        for n in ["old.csv", "new.csv", "notes.txt", "bad name.csv"] {
            std::fs::write(out.join(n), "x").unwrap();
        }
        assert_eq!(sync_once(&fake_ssh(t.path()), &cfg(&remote), &out), Ok(2));
        assert!(remote.join("old.csv").exists() && remote.join("new.csv").exists());
        assert!(!remote.join("notes.txt").exists() && !remote.join("bad name.csv").exists());
    }
    #[test]
    fn failure_leaves_state_unchanged() {
        let t = tempfile::tempdir().unwrap();
        let (out, remote) = (t.path().join("out"), t.path().join("remote"));
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("a.csv"), "x").unwrap();
        let e = sync_once(&failing_ssh(t.path()), &cfg(&remote), &out).unwrap_err();
        assert_eq!(e, "Permission denied (publickey). (a.csv)");
        assert_eq!(pending(&out).unwrap().len(), 1);
        assert_eq!(sync_once(&fake_ssh(t.path()), &cfg(&remote), &out), Ok(1));
    }
    #[test]
    fn truncated_upload_is_not_renamed() {
        let t = tempfile::tempdir().unwrap();
        let (out, remote) = (t.path().join("out"), t.path().join("remote"));
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("a.csv"), "one\ntwo\n").unwrap();
        // The connection drops after 2 bytes: the remote side sees a normal EOF.
        let body = "#!/bin/sh\nfor a; do last=$a; done\nhead -c 2 | sh -c \"$last\"\n";
        let ssh = script(t.path(), "truncating-ssh", body);
        assert!(sync_once(&ssh, &cfg(&remote), &out).is_err());
        assert!(!remote.join("a.csv").exists());
        assert_eq!(pending(&out).unwrap().len(), 1);
    }
    #[test]
    fn remote_dir_with_space_and_quote() {
        let t = tempfile::tempdir().unwrap();
        let (out, remote) = (t.path().join("out"), t.path().join("it's a dir"));
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("a.csv"), "data").unwrap();
        assert_eq!(sync_once(&fake_ssh(t.path()), &cfg(&remote), &out), Ok(1));
        assert_eq!(std::fs::read_to_string(remote.join("a.csv")).unwrap(), "data");
    }
    #[test]
    fn corrupt_state_file_is_treated_as_empty() {
        let t = tempfile::tempdir().unwrap();
        let (out, remote) = (t.path().join("out"), t.path().join("remote"));
        std::fs::create_dir(&out).unwrap();
        std::fs::write(out.join("a.csv"), "x").unwrap();
        std::fs::write(out.join(STATE_FILE), b"\xff\xfegarbage\na.csv\tnope\n").unwrap();
        assert_eq!(sync_once(&fake_ssh(t.path()), &cfg(&remote), &out), Ok(1));
    }
}

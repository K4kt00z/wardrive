use std::fs::File;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub struct Output {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
}

fn drain<R: Read + Send + 'static>(mut r: R) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = r.read_to_end(&mut buf);
        let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
    });
    rx
}

/// Kills the child's whole process group, so grandchildren cannot hold the pipes open.
fn kill_group(child: &mut Child) {
    // SAFETY: plain syscall; the child was started as leader of its own group.
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    let _ = child.kill();
}

/// Runs `program` (looked up on PATH) with a hard timeout. On timeout the child's process group
/// is killed and Err("<program> timed out after <n>s") is returned. Spawn failure gives Err
/// naming the program.
pub fn run(
    program: &str,
    args: &[&str],
    stdin: Option<File>,
    timeout: Duration,
) -> Result<Output, String> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(stdin.map_or_else(Stdio::null, Stdio::from))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    let out = drain(child.stdout.take().ok_or("no stdout pipe")?);
    let err = drain(child.stderr.take().ok_or("no stderr pipe")?);
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s,
            Ok(None) if start.elapsed() < timeout => thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                kill_group(&mut child);
                let _ = child.wait();
                return Err(format!("{program} timed out after {}s", timeout.as_secs()));
            }
            Err(e) => return Err(format!("waiting for {program}: {e}")),
        }
    };
    // The child is gone; a leftover grandchild may still hold the pipes. Give EOF a short grace,
    // then kill the group so the readers finish.
    let grace = timeout.saturating_sub(start.elapsed()).min(Duration::from_millis(200));
    let (stdout, stderr) = match (out.recv_timeout(grace), err.recv_timeout(grace)) {
        (Ok(o), Ok(e)) => (o, e),
        _ => {
            kill_group(&mut child);
            let last = Duration::from_secs(1);
            (out.recv_timeout(last).unwrap_or_default(), err.recv_timeout(last).unwrap_or_default())
        }
    };
    Ok(Output { stdout, stderr, success: status.success() })
}

pub fn on_path(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::env::var_os("PATH").is_some_and(|p| {
        std::env::split_paths(&p).any(|d| {
            std::fs::metadata(d.join(program))
                .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Seek, Write};
    use std::time::{Duration, Instant};

    #[test]
    fn run_captures_output() {
        let o = run("sh", &["-c", "echo hi; echo err >&2; exit 3"], None, Duration::from_secs(5))
            .unwrap();
        assert_eq!((o.stdout.as_str(), o.stderr.as_str(), o.success), ("hi\n", "err\n", false));
    }
    #[test]
    fn run_times_out() {
        let t = Instant::now();
        let e = run("sh", &["-c", "sleep 30"], None, Duration::from_millis(300)).unwrap_err();
        assert!(e.contains("timed out"), "{e}");
        assert!(t.elapsed() < Duration::from_secs(3));
    }
    #[test]
    fn run_large_output_does_not_deadlock() {
        let o = run(
            "sh",
            &["-c", "head -c 300000 /dev/zero | tr '\\0' x"],
            None,
            Duration::from_secs(10),
        )
        .unwrap();
        assert_eq!(o.stdout.len(), 300000);
    }
    #[test]
    fn run_returns_despite_lingering_grandchild() {
        let t = Instant::now();
        let o = run("sh", &["-c", "sleep 30 & echo hi"], None, Duration::from_secs(1)).unwrap();
        assert_eq!(o.stdout, "hi\n");
        assert!(t.elapsed() < Duration::from_secs(3));
    }
    #[test]
    fn run_missing_program() {
        assert!(run("no-such-program-xyz", &[], None, Duration::from_secs(1)).is_err());
    }
    #[test]
    fn run_feeds_stdin() {
        let mut f = tempfile::tempfile().unwrap();
        f.write_all(b"abc").unwrap();
        f.rewind().unwrap();
        let o = run("cat", &[], Some(f), Duration::from_secs(5)).unwrap();
        assert_eq!(o.stdout, "abc");
    }
    #[test]
    fn on_path_works() {
        assert!(on_path("sh"));
        assert!(!on_path("no-such-program-xyz"));
    }
}

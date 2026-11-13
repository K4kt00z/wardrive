use crate::cmd;
use crate::wigle::DeviceInfo;
use clap::Parser;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct SyncConfig {
    pub key: PathBuf,
    pub host: String,
    pub remote_dir: String,
    pub port: u16,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub tui: bool,
    pub out: PathBuf,
    pub name: String,
    pub poll: Duration,
    pub scan_cmd: Option<String>,
    pub sync: Option<SyncConfig>,
    pub sync_every: Duration,
}

#[derive(Parser)]
#[command(version, about = "Log Wi-Fi access points with GPS position to WiGLE CSV")]
struct Cli {
    /// Show the touch TUI
    #[arg(long)]
    tui: bool,
    /// Output directory [default: ~/wardrive]
    #[arg(long)]
    out: Option<PathBuf>,
    /// Device name [default: phone model plus a random suffix]
    #[arg(long)]
    name: Option<String>,
    /// Seconds between scan reads
    #[arg(long, default_value_t = 3, value_parser = clap::value_parser!(u64).range(1..))]
    poll: u64,
    /// Shell command run before each poll to make Android scan
    #[arg(long)]
    scan_cmd: Option<String>,
    /// SSH private key for syncing (requires --ssh-dest)
    #[arg(long)]
    ssh_key: Option<PathBuf>,
    /// Sync destination USER@HOST:/remote/dir (requires --ssh-key)
    #[arg(long)]
    ssh_dest: Option<String>,
    #[arg(long, default_value_t = 22)]
    ssh_port: u16,
    /// Seconds between syncs
    #[arg(long, default_value_t = 300, value_parser = clap::value_parser!(u64).range(1..))]
    sync_every: u64,
}

/// Splits "user@host:/dir" at the first ':' into (host part, dir).
pub fn parse_dest(s: &str) -> Result<(String, String), String> {
    let bad = || format!("invalid --ssh-dest {s:?}: expected USER@HOST:/remote/dir");
    let (host, dir) = s.split_once(':').ok_or_else(bad)?;
    if host.is_empty()
        || dir.is_empty()
        || host.starts_with('-')
        || host.chars().any(char::is_whitespace)
    {
        return Err(bad());
    }
    Ok((host.into(), dir.into()))
}

pub fn sanitize_name(s: &str) -> String {
    let mapped: String =
        s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '-' }).collect();
    let mut out = String::new();
    for c in mapped.chars() {
        if c != '-' || !out.ends_with('-') {
            out.push(c);
        }
    }
    let t = out.trim_matches('-');
    if t.is_empty() { "device".into() } else { t.into() }
}

/// `<model>-<4 hex digits>`; the digits are generated once and kept in `<out>/device-id`.
pub fn device_name(out: &Path, model: &str) -> std::io::Result<String> {
    let path = out.join("device-id");
    let valid = |s: &str| s.len() == 4 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    let id = match std::fs::read_to_string(&path).map(|s| s.trim().to_string()) {
        Ok(s) if valid(&s) => s,
        _ => {
            let mut b = [0u8; 2];
            std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
            let id = format!("{:02x}{:02x}", b[0], b[1]);
            std::fs::write(&path, format!("{id}\n"))?;
            id
        }
    };
    Ok(format!("{}-{id}", sanitize_name(model)))
}

fn getprop(key: &str) -> Option<String> {
    let o = cmd::run("getprop", &[key], None, Duration::from_secs(5)).ok()?;
    let v = o.stdout.trim();
    (o.success && !v.is_empty()).then(|| v.to_string())
}

pub fn device_info() -> DeviceInfo {
    let p = |k| getprop(k).unwrap_or_default();
    DeviceInfo {
        model: p("ro.product.model"),
        release: p("ro.build.version.release"),
        device: p("ro.product.device"),
        display: p("ro.build.display.id"),
        board: p("ro.product.board"),
        brand: p("ro.product.brand"),
    }
}

pub fn parse_args<I: IntoIterator<Item = String>>(args: I) -> Result<Config, String> {
    let cli = Cli::try_parse_from(args).map_err(|e| {
        use clap::error::ErrorKind::{DisplayHelp, DisplayVersion};
        if matches!(e.kind(), DisplayHelp | DisplayVersion) {
            e.exit(); // prints to stdout, exits 0
        }
        e.to_string()
    })?;
    let sync = match (cli.ssh_key, cli.ssh_dest) {
        (None, None) => None,
        (Some(key), Some(dest)) => {
            if !key.is_file() {
                return Err(format!("--ssh-key {} is not a file", key.display()));
            }
            let (host, remote_dir) = parse_dest(&dest)?;
            Some(SyncConfig { key, host, remote_dir, port: cli.ssh_port })
        }
        _ => return Err("--ssh-key and --ssh-dest must be given together".into()),
    };
    let out = cli.out.unwrap_or_else(|| {
        let home = std::env::var_os("HOME").unwrap_or_default();
        Path::new(&home).join("wardrive")
    });
    std::fs::create_dir_all(&out)
        .map_err(|e| format!("cannot create {}: {e}", out.display()))?;
    let name = match cli.name {
        Some(n) => sanitize_name(&n),
        None => {
            let model = getprop("ro.product.model").unwrap_or_default();
            device_name(&out, &model).map_err(|e| format!("cannot write device-id: {e}"))?
        }
    };
    Ok(Config {
        tui: cli.tui,
        out,
        name,
        poll: Duration::from_secs(cli.poll),
        scan_cmd: cli.scan_cmd,
        sync,
        sync_every: Duration::from_secs(cli.sync_every),
    })
}

pub fn preflight(cfg: &Config) -> Result<(), String> {
    let termux = "Run: pkg install termux-api  (and install the Termux:API app)";
    for p in ["termux-wifi-scaninfo", "termux-location"] {
        if !cmd::on_path(p) {
            return Err(format!("{p} not found. {termux}"));
        }
    }
    if cfg.sync.is_some() && !cmd::on_path("ssh") {
        return Err("ssh not found. Run: pkg install openssh".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn dest_parsing() {
        assert_eq!(
            parse_dest("me@box:/srv/war drive"),
            Ok(("me@box".into(), "/srv/war drive".into()))
        );
        assert_eq!(parse_dest("box:rel"), Ok(("box".into(), "rel".into())));
        for bad in ["box", ":/x", "box:", "-oProxyCommand=x:/d", "a b@box:/d"] {
            assert!(parse_dest(bad).is_err(), "{bad}");
        }
    }
    #[test]
    fn names() {
        assert_eq!(sanitize_name("Pixel 7 Pro"), "Pixel-7-Pro");
        assert_eq!(sanitize_name("../../etc"), "etc");
        assert_eq!(sanitize_name("!!!"), "device");
        let d = tempfile::tempdir().unwrap();
        let a = device_name(d.path(), "Pixel 7").unwrap();
        assert!(a.starts_with("Pixel-7-") && a.len() == "Pixel-7-".len() + 4);
        assert_eq!(device_name(d.path(), "Pixel 7").unwrap(), a);
    }
    #[test]
    fn device_info_degrades() {
        // Must not panic whether or not getprop exists.
        let _ = device_info();
    }
    #[test]
    fn arg_validation() {
        let d = tempfile::tempdir().unwrap();
        let out = d.path().join("o");
        let key = d.path().join("k");
        std::fs::write(&key, "x").unwrap();
        let a = |v: &[&str]| {
            parse_args(std::iter::once("wardrive").chain(v.iter().copied()).map(String::from))
        };
        let o = out.to_str().unwrap();
        let k = key.to_str().unwrap();
        let c = a(&["--out", o, "--name", "my phone"]).unwrap();
        assert_eq!(
            (c.tui, c.name.as_str(), c.poll, c.sync_every, c.sync.is_none()),
            (false, "my-phone", Duration::from_secs(3), Duration::from_secs(300), true)
        );
        assert!(out.is_dir());
        let c = a(&[
            "--tui", "--out", o, "--name", "n", "--ssh-key", k, "--ssh-dest", "u@h:/d",
            "--ssh-port", "2222",
        ])
        .unwrap();
        assert_eq!(
            c.sync,
            Some(SyncConfig {
                key: key.clone(),
                host: "u@h".into(),
                remote_dir: "/d".into(),
                port: 2222
            })
        );
        let together = "must be given together";
        assert!(a(&["--out", o, "--name", "n", "--ssh-key", k]).unwrap_err().contains(together));
        assert!(a(&["--out", o, "--name", "n", "--ssh-dest", "u@h:/d"])
            .unwrap_err()
            .contains(together));
        assert!(a(&["--out", o, "--name", "n", "--ssh-key", "/nonexistent", "--ssh-dest", "u@h:/d"])
            .is_err());
        assert!(a(&["--out", o, "--name", "n", "--poll", "0"]).is_err());
    }
}

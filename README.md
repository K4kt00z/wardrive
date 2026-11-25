# wardrive

Logs the Wi-Fi access points your Android phone sees, with GPS position, to
[WiGLE](https://wigle.net) CSV files. It runs in Termux, needs no root, and can
copy each file to your own server over SSH while you drive. Without SSH flags it
never touches the network.

There is also a native Android app with the same logging rules and no Termux
needed: see [`android/`](android/README.md).

## Install in Termux

1. Install the **Termux:API** app (from the same source as Termux, e.g. F-Droid).
2. In Android settings, give Termux:API the location permission
   **"Allow all the time"**, so GPS keeps working with the screen off.
3. In Termux:

   ```sh
   pkg install rust termux-api openssh git
   git clone <this repository> && cd wardrive
   cargo build --release
   ```

   The binary is `target/release/wardrive`.

## Usage

```sh
wardrive [--tui] [--out DIR] [--name NAME] [--poll SECS] [--scan-cmd CMD]
         [--ssh-key FILE --ssh-dest USER@HOST:/remote/dir] [--ssh-port N]
         [--sync-every SECS]
```

| Flag | Default | Meaning |
|------|---------|---------|
| `--tui` | off | Full-screen touch interface instead of plain output. |
| `--out DIR` | `~/wardrive` | Where CSV files are written. |
| `--name NAME` | phone model + 4 random hex digits (kept in `DIR/device-id`) | Device name, used in file names. |
| `--poll SECS` | 3 | Seconds between reads of Android's scan results. |
| `--scan-cmd CMD` | none | Shell command run before each read to make Android scan (see below). |
| `--ssh-key FILE` | none | Private key for syncing. Needs `--ssh-dest`. |
| `--ssh-dest USER@HOST:/dir` | none | Where files are copied. Needs `--ssh-key`. |
| `--ssh-port N` | 22 | SSH port. |
| `--sync-every SECS` | 300 | Seconds between syncs. |
| `--help`, `--version` | | |

By default it prints one line per newly logged access point and a status line
every minute (and whenever a scan error or sync result changes): APs seen, rows
written, unlocated APs, GPS state, seconds since Android's last fresh scan, and
the last sync result.

Ctrl-C, `kill` (SIGTERM) and closing the Termux session (SIGHUP) all stop it
cleanly: it runs a final sync (waiting at most 30 s), releases the wake lock and
prints a summary. While running it holds a Termux wake lock so Android does not
suspend it.

## Touch interface (`--tui`)

`wardrive --tui` shows a full-screen view made for a phone held in portrait.
Everything works by touch alone; a keyboard is optional.

At the top: device name and running time (and **PAUSED** while paused), the GPS
state with accuracy and position, AP counts (seen, new per minute, unlocated,
seconds since the last fresh scan) or the current scan error, and the sync
state when sync is on. Below that, the list of APs: SSID, signal in dBm,
channel, security and a signal bar. Open networks are highlighted and labelled
`OPEN`; a trailing `?` marks an AP not yet located (no row written).

| Button | Tap | Key |
|--------|-----|-----|
| `Sort:` | cycle signal → newest → name | `s` |
| `Filter:` | cycle all → open → secured | `f` |
| `Pause` / `Resume` | stop / restart logging; APs heard while paused are ignored | `p` |
| `Sync now` (only with SSH flags) | start a sync immediately | `y` |
| `Quit` | arms; tap again (`Tap again`) within 3 s to quit | `q` twice |

- **Swipe** up or down on the list to scroll (`↑`/`↓` one line, `PgUp`/`PgDn` one page).
- **Tap an AP** to see its details: BSSID, full capabilities, frequency and
  channel, first and last seen (UTC), and where it was strongest. **Tap
  anywhere** to close it (`Enter` opens the top AP, `Esc` closes).
- `Ctrl-C` quits immediately. Quitting runs the same final sync and summary as
  the plain mode.

## Server setup (optional sync)

1. On the server, create a user (or use an existing one) and the target
   directory, e.g. `/srv/wardrive`, writable by that user.
2. On the phone, make a key: `ssh-keygen -t ed25519 -f ~/.ssh/wardrive -N ''`.
3. Append `~/.ssh/wardrive.pub` to the server user's `~/.ssh/authorized_keys`.
4. Run `wardrive --ssh-key ~/.ssh/wardrive --ssh-dest user@server:/srv/wardrive`.

The account **needs a normal shell**: each upload runs `mkdir`, `head`, `wc` and
`mv` remotely. Restricted sftp-only accounts are **not supported**.

The remote directory is used as given: `~` is **not** expanded. Use an absolute
path, or a path relative to the login directory (`user@server:wardrive`).

Each file is uploaded as `NAME.part`, its size is checked on the server, and it
is renamed only when every byte arrived, so the server never shows a partial
file under its real name, even if the connection drops mid-upload. Every `.csv` in the output
directory whose size changed since it was last sent is uploaded, including files
from earlier runs. The first connection trusts and remembers the server's host
key; a changed key is refused. A failed sync is reported and retried at the next
interval; scanning never stops.

What has been sent is remembered in `DIR/.sync-state`. If you wipe the server
folder, delete that file and the next sync resends everything.

## Start-up pause

Expect about 30 seconds of "scans blocked until GPS gets a fix" after starting
outdoors: Termux:API answers nothing else while it waits for the first GPS
fix. Indoors, with no fix, scans stay blocked.

## After a session: stop GPS

Termux:API keeps GPS switched on after `wardrive` exits, and Termux cannot
stop it. To save battery, force-stop the **Termux:API** app (Settings → Apps)
when you are done.

## Getting frequent scans

Without root the tool cannot make Android scan; it reads whatever Android last
found. How often Android scans decides how much you log. To scan often:

- keep the screen on;
- stay disconnected from Wi-Fi (Android scans less while connected);
- turn off **"Wi-Fi scan throttling"** in Developer options;
- optionally pass `--scan-cmd` with a command that triggers a scan on your
  device; it runs before every read (15 s timeout, failures ignored). Helpers
  it leaves running in the background are killed shortly after it exits.

The status line's "scan Ns ago" shows when Android last delivered a fresh
result, so a starved session is obvious.

## Output

One file per run: `DIR/<name>-<YYYYMMDD-HHMMSS>.csv` (UTC start time), in WiGLE
CSV 1.6 format: a `WigleWifi-1.6,...` line with phone details, the column
header line, then one row per sighting. `FirstSeen` is the UTC time the AP was
heard; `AuthMode` is Android's raw capabilities string.

A row is written only with a real GPS fix taken within 10 s of the moment the
AP was heard. An AP gets a row the first time it is seen with a fix, and a new
row only when it is seen **stronger** than its strongest row so far. So the
last row per MAC is the closest the phone got to it. APs seen without a usable
fix are counted as "unlocated" and written once seen again with one. Rows are
appended one at a time and handed to the system immediately, so they survive
a crash of the tool (a crash loses at most one row), but not necessarily a
sudden power loss.

## On-device checklist

1. **First run:** `wardrive` starts without errors (a missing Termux:API prints
   an install hint and exits).
2. **GPS fix appears:** outdoors, within a minute the status line shows
   `GPS fix ±Nm`.
3. **AP rows appear:** lines with signal, channel, security, MAC and SSID are
   printed, and `tail ~/wardrive/*.csv` shows matching rows.
4. **Sync lands on the server:** with SSH flags, the file appears in the remote
   directory with the same content and no `.part` left behind.
5. **Closing the session still syncs:** close the Termux session (swipe it
   away or `exit`) while running; the server copy afterwards matches the phone's
   file.
6. **Touch interface:** with `--tui`, tap a row (its details open; tap again to
   close), swipe the list up and down, rotate the phone (the layout follows),
   and double-tap `Quit` (the first tap shows `Tap again`; the second quits).
7. **Losing signal:** with SSH flags, turn on airplane mode (or drive out of
   coverage) through a sync; a sync failure is shown and scanning continues.
   Get the signal back; at the next sync the file arrives on the server
   complete, with no `.part` left behind.

# wardrive — design

Date: 2026-11-13. Status: approved 2026-11-13.

## Intent

A Rust command-line tool for Termux (Android, no root) that logs every Wi-Fi
access point the phone sees, with where it was seen. Several phones run it
independently; each periodically pushes its log files over SSH to one central
server, so all the data ends up in one easily accessible folder.

The owner asked for something well made, not a quick script: it should behave
sensibly when GPS is missing, signal drops, or the phone kills the process.

## Goals

- Log access points with position to WiGLE-format CSV files on the phone.
- Headless by default; `--tui` opens a full-screen interface that is fully
  usable by touch alone (no keyboard needed for anything).
- If an SSH key and destination are given, sync log files to the server
  periodically and on exit. Losing signal must never lose data.
- Many phones can push to the same server folder without ever colliding.
- Builds on the phone itself with `cargo build --release` in Termux.

## Non-goals

- Root-only features (monitor mode, direct `iw` scans, packet capture).
- Bluetooth or cell-tower logging.
- A server-side component, viewer, map, or merge tool. The server only needs
  `sshd` and a writable directory.
- Uploading to wigle.net (the files are compatible; the user can upload them).
- Live streaming of individual sightings.

## Anti-goals

- Silently losing sightings (crash, full sync failure, no signal).
- A half-written file ever being visible under its final name on the server.
- A TUI control that can only be reached with a keyboard.
- Blocking scanning while a sync or a GPS request hangs.

## Constraints (verified against the Termux:API source, 2026-11-13)

- **Scans cannot be triggered.** `termux-wifi-scaninfo` only returns Android's
  cached results (`WifiManager.getScanResults()`); it never starts a scan.
  New data appears only when Android itself scans. The tool therefore polls
  and uses each result's `timestamp` (microseconds since boot when that AP was
  last heard) to tell fresh sightings from stale cache.
- Scan output is a JSON array of objects: `bssid`, `frequency_mhz`, `rssi`,
  `ssid`, `timestamp`, `channel_bandwidth_mhz` (string), and optionally
  `center_frequency_mhz`, `capabilities`, `operator_name`, `venue_name`.
  On failure it is a single object `{"API_ERROR": "..."}` (for example when
  device location is switched off) or `{"error": "..."}` (missing permission).
- `termux-location -p gps -r once` blocks until the next fix, at most 30 s.
  With no fix it prints **nothing**. Output: `latitude`, `longitude`,
  `altitude`, `accuracy`, optional `vertical_accuracy`, `bearing`, `speed`,
  `elapsedMs`, `provider`; or `{"API_ERROR": "..."}`. On Android 11+ it
  requires Termux:API to have location permission "Allow all the time".
- Android 16, no root. Packages needed: `rust`, `termux-api` (plus the
  Termux:API app), and `openssh` only if syncing.

## Approaches

Storage:

- **A. WiGLE CSV, one file per device per session — chosen.** Files from
  different phones never collide, nothing needs merging, and the format is
  read by WiGLE, QGIS, and plain text tools.
- B. SQLite per phone. Richer on-device queries, but the server would need a
  merge step. Rejected: more machinery, same result.

Transport:

- **1. Termux's own `ssh` binary with the user's key — chosen.** Little code,
  trusted implementation, honours `known_hosts`.
- 2. An SSH library compiled into the binary. Rejected: long phone compiles,
  much more code.
- 3. Streaming only new lines. Rejected: a dropped connection mid-append can
  duplicate or lose lines; files are small enough to resend whole.

The owner picked A + 1.

## Decided by the owner

- Rust, runs in Termux.
- TUI is optional behind `--tui` and must work on a touchscreen.
- SSH sync happens only if a key is provided.
- Purpose of sync: several devices feed one central server.
- Periodic whole-file sync is enough.
- Storage A, transport 1 (above).

Everything below is the designer's call unless marked otherwise, and open to
correction.

## Command line

```
wardrive [--tui]
         [--out DIR]            default: ~/wardrive
         [--name DEVICE]        default: device model from `getprop ro.product.model`
                                (fallback "device"), sanitised to [A-Za-z0-9_-],
                                plus a random 4-hex-digit suffix generated once
                                and kept in the output directory, so two phones
                                of the same model never share a name
         [--poll SECS]          how often to read scan results; default 3
         [--scan-cmd CMD]       optional shell command run before each poll to
                                make Android scan (for users with root/adb,
                                e.g. "su -c 'cmd wifi start-scan'")
         [--ssh-key PATH --ssh-dest USER@HOST:/remote/dir]
         [--ssh-port N]         default 22
         [--sync-every SECS]    default 300
```

`--ssh-key` and `--ssh-dest` must be given together; either alone is a usage
error. Without them the tool never touches the network.

At start-up the tool checks that the commands it needs exist
(`termux-wifi-scaninfo`, `termux-location`, and `ssh` if syncing) and exits
with a plain-language message naming the package to install if not.

## Scanning and positioning

Three independent workers, so none can stall another:

- **Scan worker:** every `--poll` seconds (after running `--scan-cmd` if set)
  reads `termux-wifi-scaninfo`. A result is a *fresh sighting* if its
  `(bssid, timestamp)` pair has not been processed before.
- **GPS worker:** reads `termux-location -p gps -r last` every few seconds and
  dates each fix by its `elapsedMs` age; a fix older than 10 s, empty output
  or an error means "no fix". When there is no fresh fix it starts one
  `termux-location -p gps -r updates`, which makes Android keep GPS on.
  (Changed after testing on a real phone, 2026-11-13: `-r once` took ~40 s
  per fix and Termux:API served no scan meanwhile.)
- **Sync worker:** see below.

A fix is *usable* for a sighting if it was received within 10 seconds of the
moment the AP was actually heard (the result's `timestamp`, compared on the
since-boot clock), not of the moment the tool read the cache. The tool keeps
the last two minutes of fixes for this. This stops stale cache entries (for
example at start-up) from being logged at the wrong place. `FirstSeen` is
likewise the time the AP was heard.
Starting the streaming request blocks every Termux:API call until its first
fix (about 30 s outdoors); after that calls take about 2 s. GPS is the only provider: no fallback to network
location or last-known position, so every written row has a real fix.

**Accepted limit:** because scans cannot be triggered without root, how much
is logged depends on how often Android scans. With the screen off in a
pocket that can be rare. This is accepted; the README explains how to get
frequent scans (screen on, not connected to Wi-Fi, `--scan-cmd`). The TUI
and the headless status line show the time since Android's last fresh scan
so a starved session is obvious.

`API_ERROR` responses, missing fields, and unparsable output are reported
(status line / TUI) and retried; they never crash the tool.

The tool runs `termux-wake-lock` at start and `termux-wake-unlock` on exit so
Android does not suspend it; failure of either is ignored.

## What gets written

One file per run: `<out>/<device>-<YYYYMMDD-HHMMSS>.csv` (UTC start time).

Format: WiGLE CSV 1.6.

```
WigleWifi-1.6,appRelease=<version>,model=<model>,release=<android release>,device=<device>,display=,board=,brand=<brand>,star=Sol,body=3,subBody=0
MAC,SSID,AuthMode,FirstSeen,Channel,Frequency,RSSI,CurrentLatitude,CurrentLongitude,AltitudeMeters,AccuracyMeters,RCOIs,MfgrId,Type
```

- `AuthMode` is the raw `capabilities` string (e.g. `[WPA2-PSK-CCMP][ESS]`).
- `FirstSeen` is the UTC time of the sighting, `YYYY-MM-DD HH:MM:SS`.
- `Channel` is derived from the frequency (2.4, 5 and 6 GHz bands).
- `RCOIs` and `MfgrId` are empty; `Type` is `WIFI`.
- Fields are CSV-quoted when they contain commas, quotes or newlines.
- The format was written from memory (wigle.net was unreachable while
  designing); the builder should confirm the header against the WiGLE spec.

**When a row is written:** the file is append-only. A row is appended for a
fresh sighting with a usable fix when the AP has not been written in this
session yet, or when its signal is stronger than the strongest row already
written for it. The last row for a MAC is therefore the best estimate of
where the AP is, the file stays small, and a crash can lose at most the row
being written. Each row is flushed to disk as it is written.

This is intended for mapping while moving: the strongest sighting is the
closest the phone got to the AP, so a later, weaker sighting further along
the drive must not replace it.

Each run starts from scratch with a new file; nothing is resumed from
earlier files, and old files are never pruned on the phone or the server.

Header values come from `getprop` (`ro.product.model`,
`ro.build.version.release`, `ro.product.device`, `ro.build.display.id`,
`ro.product.board`, `ro.product.brand`); any that are unavailable are left
empty.

APs seen without a usable fix are tracked in memory and shown as
"unlocated"; they are written as soon as they are sighted again with a fix.

## Sync

Only when `--ssh-key` and `--ssh-dest` are given. Every `--sync-every`
seconds, on demand from the TUI, and once more at exit:

- Every `.csv` in the output directory whose current size differs from the
  size last successfully sent is uploaded — including files from earlier runs
  that never made it. What has been sent is remembered in a small state file
  in the output directory.
- Upload is a single SSH connection per file: the file is streamed to
  `<remote dir>/<name>.part`, its size is verified on the server, and it is
  renamed to `<name>` only after the transfer completes with every byte, so
  the server never shows a partial file under its real name (a dropped
  connection looks like a normal end of input to the server).
- SSH runs non-interactively (`BatchMode=yes`), with a 10 s connect timeout,
  `IdentitiesOnly=yes`, and `StrictHostKeyChecking=accept-new` (first
  connection to a new server is trusted and remembered; a changed host key is
  refused).
- The remote directory comes from the user and is passed to a remote shell;
  it must be quoted safely. File names only ever contain `[A-Za-z0-9_.-]`.
- The server account is assumed to have an ordinary POSIX shell (the upload
  runs `mkdir`, `head`, `wc` and `mv` remotely). Restricted sftp-only accounts are not
  supported; the README says so.
- Sync state is local only. If the server folder is wiped, deleting the
  state file makes the next sync resend everything (documented in README).
- Checking which files changed is a size comparison per file, so a folder
  with many old files costs nothing noticeable.
- A failed sync is reported with the reason and retried at the next interval.
  It never stops scanning. The exit-time sync gets a bounded wait (30 s) so
  quitting with no signal does not hang.

## Headless mode (default)

Prints one line per newly written AP and a status line once a minute
(APs logged, unlocated, GPS state, last sync result). Ctrl-C finishes the
current row, runs the final sync, prints a summary, and exits.

Shutdown is the same in both modes: Ctrl-C, SIGTERM and SIGHUP (Termux
session closed) all take the clean exit path above. In the TUI, Ctrl-C quits
immediately without the double-tap. If a sync is already running at exit,
it is allowed to finish within the same 30 s bound rather than started twice.

## TUI (`--tui`)

Designed for a portrait phone, roughly 40–55 columns wide; must stay usable
down to 36 columns and reflow when the terminal is resized or rotated.

```
┌ wardrive · pixel7 ──────────── 00:14:32 ┐
│ GPS  ● fix ±4m    48.20831, 16.37250    │
│ APs  412   +9/min   unlocated 3         │
│ Sync ✓ 2m ago → box:/srv/wardrive       │
├─────────────────────────────────────────┤
│ SSID               dBm  CH  SEC         │
│ FRITZ!Box 7590     -48   6  WPA2  ▂▄▆█  │
│ <hidden>           -71  36  WPA3  ▂▄    │
│ eduroam            -80 100  EAP   ▂     │
│ …                                       │
├─────────────────────────────────────────┤
│ ┌───────────┐ ┌───────────┐ ┌─────────┐ │
│ │Sort:signal│ │Filter: all│ │  Pause  │ │
│ └───────────┘ └───────────┘ └─────────┘ │
│ ┌───────────┐               ┌─────────┐ │
│ │ Sync now  │               │  Quit   │ │
│ └───────────┘               └─────────┘ │
└─────────────────────────────────────────┘
```

- **Status block:** GPS state (fix with accuracy / searching / error),
  counts, and sync state (never / in progress / ok with age / failed with
  reason). Hidden sync line when sync is not configured. Errors from the scan
  command appear here too.
- **List:** every AP seen this session. Swipe (Termux reports swipes as
  scroll events) or drag to scroll. Tap a row to open a detail panel: SSID,
  BSSID, full capabilities, frequency and channel, first and last seen,
  strongest signal and its position. Tap anywhere to close it.
- **Buttons** are three rows tall so they are easy to hit with a finger.
  - *Sort* cycles: signal, newest, name.
  - *Filter* cycles: all, open, secured.
  - *Pause* stops logging without quitting (button becomes *Resume*).
  - *Sync now* runs a sync immediately; hidden when sync is not configured.
  - *Quit* must be tapped twice within a few seconds (first tap turns it
    into "Tap again"), to survive a stray touch in a pocket.
- Every button also has a key (s, f, p, y, q; arrows/PgUp/PgDn scroll;
  Enter opens details; Esc closes) for use with a keyboard.
- Security shown as a short label derived from capabilities: OPEN, WEP, WPA,
  WPA2, WPA3, EAP. Colour marks open networks and signal strength; nothing
  relies on colour alone.
- The terminal is always restored (mouse reporting off, cursor back) on
  exit, including on panic.

## Testing

The tool must be testable on an ordinary Linux machine: the Termux commands
are found via `PATH`, so tests supply fake `termux-wifi-scaninfo`,
`termux-location` and `ssh` scripts. Required coverage: parsing of scan and
location output including error and empty cases; freshness and
"new or stronger" row logic; CSV escaping and channel derivation; sync
(changed-size detection, `.part`-then-rename command, failure leaves state
unchanged); and TUI hit-testing (a tap at given coordinates activates the
right button or row at more than one terminal size).

It cannot be tested on the real phone from the development machine; the
README carries a short on-device checklist for the owner.

## Deliverables

- A cargo project at `/home/anon/agent/wardrive` (its own git repository).
- `README.md`: Termux install steps (packages, Termux:API app, permissions
  including "Allow all the time" location), usage, server setup (a user, a
  directory, the public key), tips for more frequent scans (screen on, phone
  not connected to Wi-Fi, "Wi-Fi scan throttling" off in developer options,
  `--scan-cmd` for root/adb users), and the on-device checklist.

## Left to the builder

- Crate choices. Expectation: `ratatui` + `crossterm` for the TUI, `serde_json`
  for parsing, plain threads and channels rather than an async runtime, and
  as few dependencies as practical because it compiles on a phone.
- Module layout, internal types, exact wording of messages.
- Exact colours and column widths, within the layout above.

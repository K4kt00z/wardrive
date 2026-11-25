# wardrive for Android

A native Android app that does what the Termux tool in the parent directory does.
It logs the Wi-Fi access points the phone sees, with GPS position, to WiGLE CSV
files, and can copy them to your own server over SSH. It needs no root and no
Termux.

## What changes compared with the Termux version

| Termux tool | App |
|---|---|
| `termux-wifi-scaninfo` + `--scan-cmd` | The app calls `WifiManager.startScan()` itself every poll interval and reads results when Android announces them. Turn off **Wi-Fi scan throttling** in Developer options, or Android allows 4 scans per 2 minutes. |
| `termux-location` keep-alive and the 30 s start-up pause | GPS updates come straight from `LocationManager`, once a second. Scans never wait for GPS. GPS turns off as soon as you press Stop. |
| Termux wake lock | A foreground service of type `location` (persistent notification with a Stop button) plus a partial wake lock while logging. |
| `ssh` binary | [sshj](https://github.com/hierynomus/sshj) in the app, with an Ed25519 key the app makes for you (or one you import). The server side is unchanged: same `mkdir`/`head`/`wc`/`mv` command, same `.part` then rename. |
| CLI flags | Settings screen. Changes apply at the next Start. |
| `--tui` | The main screen: status, Start/Stop, Pause, Sync now, sort/filter, tap an AP for details. |

The rules for what gets written are unchanged. A row is written the first time an AP
is seen with a fix taken within 10 s of the sighting, and again only when the AP is
seen stronger. The ported unit tests check this.

## Module layout

```
android/
├── core/                      pure Kotlin/JVM, no Android: unit-tested with plain JUnit
│   └── src/main/kotlin/wardrive/core/
│       ├── Scan.kt            RawAp, Fix, channel(), security(), displaySsid()   ← scan.rs, gps.rs
│       ├── Session.kt         dedupe, strongest-row rule, fix matching, pause    ← session.rs
│       ├── Wigle.kt           WiGLE CSV 1.6 header/rows, UTC stamps              ← wigle.rs, timefmt.rs
│       ├── Names.kt           device name + persisted device-id                  ← config.rs
│       ├── ApList.kt          sort / filter for the list                         ← tui/state.rs
│       ├── Sync.kt            .sync-state, pending files, remote command, syncOnce ← sync.rs
│       └── Ssh.kt             sshj connection, trust-on-first-use host keys, Ed25519 keygen
│   └── src/test/kotlin/…      the Rust tests, ported; SshTest uploads to an in-process SSH server
└── app/                       Android: everything that touches the platform
    └── src/main/kotlin/wardrive/app/
        ├── WardriveService.kt foreground service: Wi-Fi scans, GPS, session, sync loop, notification
        ├── Live.kt            Snapshot published by the service, read by the UI (StateFlow)
        ├── Prefs.kt           settings (SharedPreferences), file locations, Build → DeviceInfo
        ├── WardriveApp.kt     installs full BouncyCastle (Android's built-in one lacks what SSH needs)
        ├── MainActivity.kt    permissions, Share CSVs, switches between the two screens
        └── ui/                Compose: MainScreen, SettingsScreen, Theme
```

`core` holds every rule that decides what ends up in a file or on the server, so it
can be tested without a phone. `app` is the platform glue: it turns
`ScanResult`/`Location` into `RawAp`/`Fix` and feeds them to the `Session` on a
single worker thread.

## Build

Needs JDK 17+ and the Android SDK (platform 35). Android Studio, or:

```sh
cd android
echo "sdk.dir=$HOME/Android/Sdk" > local.properties   # wherever your SDK is
./gradlew :core:test            # unit tests, no phone needed
./gradlew :app:assembleDebug    # app/build/outputs/apk/debug/app-debug.apk
adb install -r app/build/outputs/apk/debug/app-debug.apk
```

## First run on the phone

1. Tap **Start**. Allow **precise location** ("While using the app" is enough,
   because the foreground service keeps that access with the screen off) and
   **Nearby devices** (Android 13+). Allow notifications so you can see the
   logging notification.
2. If the yellow banner says battery optimisation is on, tap **Allow**.
3. Keep Location on: Android hides Wi-Fi scan results from all apps without it.

CSV files are in `Android/data/wardrive.app/files/` (reachable over USB). Use
**Share CSVs** to send them anywhere. Uninstalling the app deletes that folder.

## SSH sync (optional)

1. Settings → turn on **Copy files to my server over SSH**. Fill in user, host,
   port and remote directory.
2. Tap **Make key**, then **Copy** or **Share** the public key line and append it
   to `~/.ssh/authorized_keys` on the server. Or use **Import…** with an existing
   *unencrypted* OpenSSH/PEM private key.
3. Tap **Send files now** to test. The first connection remembers the server's key;
   a changed key is refused until you tap **Forget**.

The server requirements are the same as for the Termux tool: a normal shell
account, not sftp-only. `~` is not expanded.

While logging, sync runs every *N* seconds and on **Sync now**. On Stop, a final
sync runs, capped at 30 s.

## On-device checklist

1. Start outdoors: within a minute the status shows `GPS ● fix ±N m`.
2. AP rows appear, and `scan Ns ago` stays at a few seconds with throttling off.
3. With the screen off for 5 minutes, the row count keeps growing.
4. Pause: the counts stop growing; Resume: they continue.
5. With sync on: the file lands on the server with no `.part`; airplane mode during
   a sync shows `Sync ✗ …` while logging continues; the next sync completes.
6. Stop: the notification disappears and the GPS icon goes away at once.

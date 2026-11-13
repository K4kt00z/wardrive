use crate::gps::Fix;
use crate::scan::RawAp;
use crate::wigle;
use std::collections::{HashMap, VecDeque};
use std::io::{self, Write};

pub const FIX_MAX_SKEW_US: u64 = 10_000_000; // fix must be within 10 s of the sighting
pub const FIX_HISTORY_US: u64 = 120_000_000; // fixes kept for 2 minutes

#[derive(Debug, Clone, PartialEq)]
pub struct Best {
    pub rssi: i32,
    pub fix: Fix,
    pub unix: i64,
}

#[derive(Debug, Clone)]
pub struct Ap {
    pub bssid: String,
    pub ssid: String,
    pub capabilities: String,
    pub frequency_mhz: u32,
    pub rssi: i32, // most recent
    pub first_seen: i64,
    pub last_seen: i64, // unix seconds, time heard
    pub last_timestamp_us: u64,
    pub best: Option<Best>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stats {
    pub seen: usize,
    pub located: usize,
    pub unlocated: usize,
    pub rows: u64,
    pub new_per_min: usize,
    pub scan_age_s: Option<u64>,
}

pub struct Session<W: Write> {
    out: W,
    aps: HashMap<String, Ap>,
    fixes: VecDeque<(u64, Fix)>,
    paused: bool,
    resumed_us: u64,
    max_ts_us: Option<u64>,
    rows: u64,
}

impl<W: Write> Session<W> {
    /// The caller has already written the header to `out`.
    pub fn new(out: W) -> Self {
        Session {
            out,
            aps: HashMap::new(),
            fixes: VecDeque::new(),
            paused: false,
            resumed_us: 0,
            max_ts_us: None,
            rows: 0,
        }
    }

    pub fn on_fix(&mut self, boot_us: u64, fix: Fix) {
        self.fixes.push_back((boot_us, fix));
        let newest = self.fixes.iter().map(|f| f.0).max().unwrap_or(boot_us);
        self.fixes.retain(|f| newest - f.0 <= FIX_HISTORY_US);
    }

    fn nearest_fix(&self, ts: u64) -> Option<Fix> {
        self.fixes
            .iter()
            .min_by_key(|f| f.0.abs_diff(ts))
            .filter(|f| f.0.abs_diff(ts) <= FIX_MAX_SKEW_US)
            .map(|f| f.1)
    }

    /// Returns the BSSIDs written to the file for the first time.
    pub fn on_scan(
        &mut self,
        boot_us: u64,
        unix_now: i64,
        raws: Vec<RawAp>,
    ) -> io::Result<Vec<String>> {
        let mut first_written = Vec::new();
        if self.paused {
            return Ok(first_written);
        }
        for raw in raws {
            if raw.timestamp_us < self.resumed_us {
                continue;
            }
            if self.aps.get(&raw.bssid).is_some_and(|a| a.last_timestamp_us == raw.timestamp_us) {
                continue;
            }
            self.max_ts_us = self.max_ts_us.max(Some(raw.timestamp_us));
            let age_s = (boot_us.saturating_sub(raw.timestamp_us) / 1_000_000) as i64;
            let heard = unix_now - age_s;
            let fix = self.nearest_fix(raw.timestamp_us);
            let ap = self.aps.entry(raw.bssid.clone()).or_insert_with(|| Ap {
                bssid: raw.bssid.clone(),
                ssid: String::new(),
                capabilities: String::new(),
                frequency_mhz: 0,
                rssi: raw.rssi,
                first_seen: heard,
                last_seen: heard,
                last_timestamp_us: 0, // set below, once this sighting is handled
                best: None,
            });
            ap.ssid.clone_from(&raw.ssid);
            ap.capabilities.clone_from(&raw.capabilities);
            ap.frequency_mhz = raw.frequency_mhz;
            ap.rssi = raw.rssi;
            ap.last_seen = heard;
            let better = ap.best.as_ref().is_none_or(|b| raw.rssi > b.rssi);
            if let Some(fix) = fix.filter(|_| better) {
                // On error the timestamp stays old, so the same cached sighting is retried.
                self.out.write_all(wigle::row(&raw, heard, &fix).as_bytes())?;
                self.rows += 1;
                if ap.best.replace(Best { rssi: raw.rssi, fix, unix: heard }).is_none() {
                    first_written.push(raw.bssid.clone());
                }
            }
            ap.last_timestamp_us = raw.timestamp_us;
        }
        Ok(first_written)
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    pub fn set_paused(&mut self, paused: bool, boot_us: u64) {
        if self.paused && !paused {
            self.resumed_us = boot_us;
        }
        self.paused = paused;
    }

    pub fn aps(&self) -> impl Iterator<Item = &Ap> {
        self.aps.values()
    }

    pub fn get(&self, bssid: &str) -> Option<&Ap> {
        self.aps.get(bssid)
    }

    pub fn stats(&self, boot_us: u64, unix_now: i64) -> Stats {
        let located = self.aps.values().filter(|a| a.best.is_some()).count();
        Stats {
            seen: self.aps.len(),
            located,
            unlocated: self.aps.len() - located,
            rows: self.rows,
            new_per_min: self.aps.values().filter(|a| a.first_seen > unix_now - 60).count(),
            scan_age_s: self.max_ts_us.map(|t| boot_us.saturating_sub(t) / 1_000_000),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const S: u64 = 1_000_000;
    const T0: i64 = 1_700_000_000;
    const FIX: Fix = Fix { lat: 48.20831, lon: 16.3725, alt: 170.0, accuracy: 4.0, age_ms: 0 };
    const FIX2: Fix = Fix { lat: 48.3, lon: 16.4, alt: 171.0, accuracy: 5.0, age_ms: 0 };

    fn raw(bssid: &str, rssi: i32, ts: u64) -> RawAp {
        RawAp {
            bssid: bssid.into(),
            ssid: "n".into(),
            rssi,
            frequency_mhz: 2437,
            timestamp_us: ts,
            capabilities: "[ESS]".into(),
        }
    }
    fn out(s: &Session<Vec<u8>>) -> String {
        String::from_utf8(s.out.clone()).unwrap()
    }
    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[derive(Default)]
    struct FailOnce(bool);
    impl Write for FailOnce {
        fn write(&mut self, b: &[u8]) -> io::Result<usize> {
            if !self.0 {
                self.0 = true;
                return Err(io::Error::other("boom"));
            }
            Ok(b.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn new_ap_with_fix_is_written_once() {
        let mut s = Session::new(Vec::new());
        s.on_fix(100 * S, FIX);
        assert_eq!(s.on_scan(101 * S, T0, vec![raw("a", -60, 100 * S)]).unwrap(), names(&["a"]));
        assert_eq!(out(&s).lines().count(), 1);
        assert!(out(&s).contains("2023-11-14 22:13:19")); // heard 1 s before unix_now
        assert!(s.on_scan(104 * S, T0 + 3, vec![raw("a", -60, 100 * S)]).unwrap().is_empty());
        assert_eq!(out(&s).lines().count(), 1);
    }

    #[test]
    fn stronger_sighting_appends_weaker_does_not() {
        let mut s = Session::new(Vec::new());
        s.on_fix(100 * S, FIX);
        s.on_scan(100 * S, T0, vec![raw("a", -60, 100 * S)]).unwrap();
        s.on_fix(105 * S, FIX2);
        assert!(s.on_scan(105 * S, T0 + 5, vec![raw("a", -70, 105 * S)]).unwrap().is_empty());
        assert_eq!(out(&s).lines().count(), 1);
        assert!(s.on_scan(106 * S, T0 + 6, vec![raw("a", -50, 106 * S)]).unwrap().is_empty());
        assert_eq!(out(&s).lines().count(), 2);
        assert_eq!(s.get("a").unwrap().best.as_ref().unwrap().rssi, -50);
        assert_eq!(s.get("a").unwrap().rssi, -50);
    }

    #[test]
    fn no_fix_is_unlocated_then_written_when_fix_arrives() {
        let mut s = Session::new(Vec::new());
        assert!(s.on_scan(100 * S, T0, vec![raw("a", -60, 100 * S)]).unwrap().is_empty());
        assert_eq!(
            s.stats(100 * S, T0),
            Stats {
                seen: 1,
                located: 0,
                unlocated: 1,
                rows: 0,
                new_per_min: 1,
                scan_age_s: Some(0)
            }
        );
        s.on_fix(130 * S, FIX);
        let w = s.on_scan(131 * S, T0 + 31, vec![raw("a", -80, 130 * S)]).unwrap();
        assert_eq!(w, names(&["a"]));
        assert_eq!(s.stats(131 * S, T0 + 31).unlocated, 0);
    }

    #[test]
    fn stale_sighting_is_unlocated() {
        let mut s = Session::new(Vec::new());
        s.on_fix(200 * S, FIX);
        assert!(s.on_scan(200 * S, T0, vec![raw("a", -60, 110 * S)]).unwrap().is_empty());
        assert!(out(&s).is_empty());
        assert_eq!(s.get("a").unwrap().first_seen, T0 - 90);
    }

    #[test]
    fn nearest_fix_is_used_and_skew_limit_holds() {
        let mut s = Session::new(Vec::new());
        s.on_fix(100 * S, FIX);
        s.on_fix(108 * S, FIX2);
        s.on_scan(109 * S, T0, vec![raw("a", -60, 107 * S)]).unwrap();
        assert_eq!(s.get("a").unwrap().best.as_ref().unwrap().fix, FIX2);
        assert!(s.on_scan(125 * S, T0 + 16, vec![raw("b", -60, 119 * S)]).unwrap().is_empty());
        s.on_scan(126 * S, T0 + 17, vec![raw("c", -60, 118 * S)]).unwrap();
        assert!(s.get("c").unwrap().best.is_some());
    }

    #[test]
    fn pause_ignores_sightings_heard_while_paused() {
        let mut s = Session::new(Vec::new());
        s.on_fix(100 * S, FIX);
        s.set_paused(true, 100 * S);
        assert!(s.paused());
        assert!(s.on_scan(101 * S, T0, vec![raw("a", -60, 101 * S)]).unwrap().is_empty());
        assert_eq!(s.stats(101 * S, T0).seen, 0);
        s.on_fix(104 * S, FIX);
        s.set_paused(false, 105 * S);
        assert!(s.on_scan(106 * S, T0 + 5, vec![raw("a", -60, 104 * S)]).unwrap().is_empty());
        assert_eq!(s.stats(106 * S, T0 + 5).seen, 0);
        s.on_fix(106 * S, FIX);
        assert_eq!(s.on_scan(107 * S, T0 + 6, vec![raw("a", -60, 106 * S)]).unwrap().len(), 1);
    }

    #[test]
    fn write_error_is_returned_and_retried() {
        let mut s = Session::new(FailOnce::default());
        s.on_fix(100 * S, FIX);
        assert!(s.on_scan(100 * S, T0, vec![raw("a", -60, 100 * S)]).is_err());
        assert!(s.get("a").unwrap().best.is_none());
        // the same cached sighting, re-submitted, is written this time
        assert_eq!(s.on_scan(103 * S, T0 + 3, vec![raw("a", -60, 100 * S)]).unwrap().len(), 1);
    }

    #[test]
    fn old_fixes_are_dropped_and_future_timestamp_is_age_zero() {
        let mut s = Session::new(Vec::new());
        s.on_fix(100 * S, FIX);
        s.on_fix(300 * S, FIX2);
        assert!(s.on_scan(300 * S, T0, vec![raw("a", -60, 101 * S)]).unwrap().is_empty());
        s.on_scan(300 * S, T0, vec![raw("b", -60, 301 * S)]).unwrap();
        assert_eq!(s.get("b").unwrap().first_seen, T0);
    }
}

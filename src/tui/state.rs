use super::layout::{Button, Hit};
use crate::scan::{display_ssid, security};
use crate::session::Ap;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Signal,
    Newest,
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Open,
    Secured,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    None,
    TogglePause,
    SyncNow,
    Quit,
}

pub const QUIT_ARM: Duration = Duration::from_secs(3);

pub struct UiState {
    pub sort: Sort,
    pub filter: Filter,
    pub scroll: usize,
    pub detail: Option<String>, // BSSID shown in the detail panel
    pub quit_armed_at: Option<Instant>,
}

impl Default for UiState {
    fn default() -> Self {
        Self::new()
    }
}

impl UiState {
    pub fn new() -> Self {
        UiState {
            sort: Sort::Signal,
            filter: Filter::All,
            scroll: 0,
            detail: None,
            quit_armed_at: None,
        }
    }

    pub fn visible<'a>(&self, aps: impl Iterator<Item = &'a Ap>) -> Vec<&'a Ap> {
        let mut v: Vec<&Ap> = aps
            .filter(|a| match self.filter {
                Filter::All => true,
                Filter::Open => security(&a.capabilities).is_open(),
                Filter::Secured => !security(&a.capabilities).is_open(),
            })
            .collect();
        match self.sort {
            Sort::Signal => v.sort_by_key(|a| (std::cmp::Reverse(a.rssi), a.bssid.clone())),
            Sort::Newest => v.sort_by_key(|a| (std::cmp::Reverse(a.first_seen), a.bssid.clone())),
            Sort::Name => {
                v.sort_by_cached_key(|a| (display_ssid(&a.ssid).to_lowercase(), a.bssid.clone()))
            }
        }
        v
    }

    /// `visible` = BSSIDs in display order.
    pub fn on_tap(&mut self, hit: Hit, visible: &[String], now: Instant) -> Action {
        if self.detail.take().is_some() {
            self.quit_armed_at = None;
            return Action::None;
        }
        let was_armed = self.quit_armed(now);
        self.quit_armed_at = None;
        match hit {
            Hit::Button(Button::Sort) => {
                self.sort = match self.sort {
                    Sort::Signal => Sort::Newest,
                    Sort::Newest => Sort::Name,
                    Sort::Name => Sort::Signal,
                };
                self.scroll = 0;
            }
            Hit::Button(Button::Filter) => {
                self.filter = match self.filter {
                    Filter::All => Filter::Open,
                    Filter::Open => Filter::Secured,
                    Filter::Secured => Filter::All,
                };
                self.scroll = 0;
            }
            Hit::Button(Button::Pause) => return Action::TogglePause,
            Hit::Button(Button::Sync) => return Action::SyncNow,
            Hit::Button(Button::Quit) => {
                if was_armed {
                    return Action::Quit;
                }
                self.quit_armed_at = Some(now);
            }
            Hit::Row(i) => self.detail = visible.get(self.scroll.saturating_add(i)).cloned(),
            Hit::None => {}
        }
        Action::None
    }

    /// `total` = number of visible entries; `page` = number of row lines on screen.
    pub fn on_scroll(&mut self, delta: i32, total: usize, page: usize) {
        let max = total.saturating_sub(page);
        let s = (self.scroll as i64 + delta as i64).clamp(0, max as i64);
        self.scroll = s as usize;
    }

    pub fn quit_armed(&self, now: Instant) -> bool {
        self.quit_armed_at.is_some_and(|t| now.saturating_duration_since(t) <= QUIT_ARM)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ap(bssid: &str, ssid: &str, rssi: i32, first_seen: i64, caps: &str) -> Ap {
        Ap {
            bssid: bssid.into(),
            ssid: ssid.into(),
            capabilities: caps.into(),
            frequency_mhz: 2437,
            rssi,
            first_seen,
            last_seen: first_seen,
            last_timestamp_us: 0,
            best: None,
        }
    }

    #[test]
    fn sort_and_filter() {
        let aps = [
            ap("1", "b", -70, 10, "[ESS]"),
            ap("2", "A", -50, 30, "[WPA2-PSK-CCMP]"),
            ap("3", "", -60, 20, "[RSN-SAE-CCMP]"),
        ];
        let ids = |s: &UiState| {
            s.visible(aps.iter()).iter().map(|a| a.bssid.clone()).collect::<Vec<_>>()
        };
        let mut s = UiState::new();
        assert_eq!(ids(&s), ["2", "3", "1"]);
        s.sort = Sort::Newest;
        assert_eq!(ids(&s), ["2", "3", "1"]);
        s.sort = Sort::Name;
        assert_eq!(ids(&s), ["3", "2", "1"]); // "<hidden>" < "a" < "b"
        s.filter = Filter::Open;
        assert_eq!(ids(&s), ["1"]);
        s.filter = Filter::Secured;
        assert_eq!(ids(&s), ["3", "2"]);
    }

    #[test]
    fn quit_needs_two_taps_within_window() {
        let t = Instant::now();
        let q = Hit::Button(Button::Quit);
        let mut s = UiState::new();
        assert_eq!(s.on_tap(q, &[], t), Action::None);
        assert!(s.quit_armed(t + Duration::from_secs(2)));
        assert_eq!(s.on_tap(q, &[], t + Duration::from_secs(2)), Action::Quit);
        let mut s = UiState::new();
        s.on_tap(q, &[], t);
        // expired: re-arms
        assert_eq!(s.on_tap(q, &[], t + Duration::from_secs(4)), Action::None);
        assert!(s.quit_armed(t + Duration::from_secs(5)));
        let mut s = UiState::new();
        s.on_tap(q, &[], t);
        s.on_tap(Hit::None, &[], t); // stray tap disarms
        assert_eq!(s.on_tap(q, &[], t + Duration::from_secs(1)), Action::None);
    }

    #[test]
    fn buttons_rows_and_detail() {
        let t = Instant::now();
        let v = vec!["a".to_string(), "b".into(), "c".into()];
        let mut s = UiState::new();
        assert_eq!(s.on_tap(Hit::Button(Button::Pause), &v, t), Action::TogglePause);
        assert_eq!(s.on_tap(Hit::Button(Button::Sync), &v, t), Action::SyncNow);
        s.scroll = 1;
        s.on_tap(Hit::Row(1), &v, t);
        assert_eq!(s.detail.as_deref(), Some("c"));
        assert_eq!(s.on_tap(Hit::Button(Button::Pause), &v, t), Action::None); // closes detail only
        assert_eq!(s.detail, None);
        s.on_tap(Hit::Row(5), &v, t);
        assert_eq!(s.detail, None); // past the end
        s.on_tap(Hit::Button(Button::Sort), &v, t);
        assert_eq!((s.sort, s.scroll), (Sort::Newest, 0));
        s.on_tap(Hit::Button(Button::Filter), &v, t);
        assert_eq!(s.filter, Filter::Open);
    }

    #[test]
    fn scroll_clamps() {
        let mut s = UiState::new();
        s.on_scroll(-3, 50, 10);
        assert_eq!(s.scroll, 0);
        s.on_scroll(7, 50, 10);
        assert_eq!(s.scroll, 7);
        s.on_scroll(100, 50, 10);
        assert_eq!(s.scroll, 40);
        s.on_scroll(1, 5, 10);
        assert_eq!(s.scroll, 0);
    }
}

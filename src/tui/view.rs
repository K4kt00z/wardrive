use super::layout::{self, Button};
use super::state::{Filter, Sort, UiState};
use crate::app::{App, GpsState, SyncStatus};
use crate::scan::{channel, display_ssid, security};
use crate::session::Ap;
use crate::{clock, timefmt};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph, Wrap};
use std::time::Instant;

/// Width of everything right of the SSID column: " -48  11 WPA2 ▂▄▆█?".
const TAIL: usize = 20;

/// Text from the air or from external commands: no control characters reach the terminal.
pub(crate) fn clean(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { '?' } else { c }).collect()
}

/// `s` cut and padded to exactly `w` display columns.
fn fit(s: &str, w: usize) -> String {
    let mut out = String::new();
    for c in s.chars() {
        out.push(c);
        if Span::raw(out.as_str()).width() > w {
            out.pop();
            break;
        }
    }
    let pad = w.saturating_sub(Span::raw(out.as_str()).width());
    out + &" ".repeat(pad)
}

fn bar(rssi: i32) -> Span<'static> {
    let (n, colour) = match rssi {
        r if r >= -55 => (4, Color::Green),
        r if r >= -67 => (3, Color::Green),
        r if r >= -78 => (2, Color::Yellow),
        _ => (1, Color::Red),
    };
    let s = format!("{:<4}", "▂▄▆█".chars().take(n).collect::<String>());
    Span::styled(s, Style::new().fg(colour))
}

fn ap_line(ap: &Ap, w: usize) -> Line<'static> {
    let sec = security(&ap.capabilities);
    let style = if sec.is_open() { Style::new().fg(Color::Yellow) } else { Style::new() };
    Line::from(vec![
        Span::styled(fit(&display_ssid(&ap.ssid), w), style),
        Span::raw(format!(" {:>4} {:>3} ", ap.rssi, channel(ap.frequency_mhz))),
        Span::styled(format!("{:<4} ", sec.label()), style.bold()),
        bar(ap.rssi),
        Span::raw(if ap.best.is_some() { " " } else { "?" }),
    ])
    .style(Style::new())
}

fn status_lines(app: &App, now: Instant) -> Vec<Line<'static>> {
    let red = Style::new().fg(Color::Red);
    let secs = now.saturating_duration_since(app.started).as_secs();
    let mut title = vec![];
    if app.session.paused() {
        title.push(Span::styled(" PAUSED ", Style::new().reversed().bold().fg(Color::Yellow)));
        title.push(Span::raw(" "));
    }
    title.push(Span::raw(format!(
        "wardrive · {}  {:02}:{:02}:{:02}",
        clean(&app.cfg.name),
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )));
    let gps = match &app.gps {
        GpsState::Fix(f) => Line::raw(format!(
            "GPS ● fix ±{:.0}m  {:.5}, {:.5}",
            f.accuracy, f.lat, f.lon
        )),
        GpsState::Searching => Line::raw("GPS ○ searching"),
        GpsState::Error(e) => Line::styled(format!("GPS ✗ {}", clean(e)), red),
    };
    let aps = match &app.scan_error {
        Some(e) => Line::styled(format!("✗ {}", clean(e)), red),
        None => {
            let st = app.session.stats(clock::boot_us(), clock::unix_now());
            let scan = st.scan_age_s.map_or("no scan yet".into(), |s| format!("scan {s}s ago"));
            Line::raw(format!(
                "APs {} +{}/m unloc {} {scan}",
                st.seen, st.new_per_min, st.unlocated
            ))
        }
    };
    let mut v = vec![Line::from(title), gps, aps];
    let dest = app.cfg.sync.as_ref().map_or(String::new(), |s| {
        format!("{}:{}", clean(&s.host), clean(&s.remote_dir))
    });
    v.push(match &app.sync {
        SyncStatus::Off => return v,
        SyncStatus::Never => Line::raw("Sync never"),
        SyncStatus::Running => Line::raw("Sync …"),
        SyncStatus::Ok { at, .. } => Line::raw(format!(
            "Sync ✓ {}s ago → {dest}",
            now.saturating_duration_since(*at).as_secs()
        )),
        SyncStatus::Failed(e) => Line::styled(format!("Sync ✗ {}", clean(e)), red),
    });
    v
}

/// Longest of `labels` that fits `w` columns (the last one otherwise).
fn label(labels: &[String], w: u16) -> String {
    let fits = |l: &&String| Span::raw(l.as_str()).width() <= w as usize;
    labels.iter().find(fits).or(labels.last()).cloned().unwrap_or_default()
}

fn draw_button(f: &mut Frame, b: Button, r: Rect, app: &App, ui: &UiState, now: Instant) {
    let (sort, filter) = (
        match ui.sort {
            Sort::Signal => "signal",
            Sort::Newest => "newest",
            Sort::Name => "name",
        },
        match ui.filter {
            Filter::All => "all",
            Filter::Open => "open",
            Filter::Secured => "secured",
        },
    );
    let labels = match b {
        Button::Sort => vec![format!("Sort:{sort}"), sort.into()],
        Button::Filter => vec![format!("Filter: {filter}"), filter.into()],
        Button::Pause if app.session.paused() => vec!["Resume".into()],
        Button::Pause => vec!["Pause".into()],
        Button::Sync => vec!["Sync now".into()],
        Button::Quit if ui.quit_armed(now) => vec!["Tap again".into()],
        Button::Quit => vec!["Quit".into()],
    };
    let p = if r.height >= 3 {
        let p = Paragraph::new(label(&labels, r.width.saturating_sub(2)));
        p.block(Block::bordered())
    } else {
        Paragraph::new(label(&labels, r.width)).reversed()
    };
    f.render_widget(p.centered().bold(), r);
}

fn draw_detail(f: &mut Frame, ap: &Ap, area: Rect) {
    let best = match &ap.best {
        Some(b) => format!("best {} dBm at {:.5}, {:.5}", b.rssi, b.fix.lat, b.fix.lon),
        None => "not located yet".into(),
    };
    let caps = clean(&ap.capabilities);
    let lines = vec![
        Line::raw(display_ssid(&ap.ssid)).bold(),
        Line::raw(clean(&ap.bssid)),
        Line::raw(caps.clone()),
        Line::raw(format!("{} MHz  ch {}", ap.frequency_mhz, channel(ap.frequency_mhz))),
        Line::raw(format!("first {}", timefmt::utc_stamp(ap.first_seen))),
        Line::raw(format!("last  {}", timefmt::utc_stamp(ap.last_seen))),
        Line::raw(best),
        Line::raw(""),
        Line::raw("tap anywhere to close").italic(),
    ];
    // Full width: a wide character half-covered by the border would be drawn over it.
    let inner_w = area.width.saturating_sub(2).max(1) as usize;
    let caps_extra = Span::raw(caps.as_str()).width() / inner_w;
    let h = (lines.len() + caps_extra + 2).min(area.height as usize) as u16;
    let r = Rect { y: area.y + (area.height - h) / 2, height: h, ..area };
    f.render_widget(Clear, r);
    let p = Paragraph::new(lines).wrap(Wrap { trim: false }).block(Block::bordered());
    f.render_widget(p, r);
}

pub fn draw(f: &mut Frame, app: &App, ui: &UiState, now: Instant) {
    let l = layout::compute(f.area(), app.sync != SyncStatus::Off);
    f.render_widget(Paragraph::new(status_lines(app, now)), l.status);
    let w = (l.rows.width as usize).saturating_sub(TAIL);
    let header = format!("{} {:>4} {:>3} {:<4}", fit("SSID", w), "dBm", "CH", "SEC");
    f.render_widget(Paragraph::new(header).bold().underlined(), l.list_header);
    let visible = ui.visible(app.session.aps());
    let rows: Vec<Line> = visible
        .iter()
        .skip(ui.scroll)
        .take(l.rows.height as usize)
        .map(|ap| ap_line(ap, w))
        .collect();
    f.render_widget(Paragraph::new(rows), l.rows);
    for (b, r) in &l.buttons {
        draw_button(f, *b, *r, app, ui, now);
    }
    if let Some(ap) = ui.detail.as_deref().and_then(|b| app.session.get(b)) {
        let top = l.list_header.y;
        draw_detail(f, ap, Rect { y: top, height: l.rows.bottom() - top, ..f.area() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::{App, GpsState, SyncStatus};
    use crate::config::{Config, SyncConfig};
    use crate::gps::Fix;
    use crate::scan::RawAp;
    use crate::session::Session;
    use crate::tui::layout::{self, Button, Hit};
    use crate::clock;
    use crate::tui::state::UiState;
    use ratatui::Terminal;
    use ratatui::style::Color;
    use ratatui::backend::TestBackend;
    use ratatui::layout::Rect;
    use ratatui::text::Span;
    use std::path::Path;
    use std::time::{Duration, Instant};

    const S: u64 = 1_000_000;
    const T0: i64 = 1_700_000_000;
    const FIX: Fix = Fix { lat: 48.20831, lon: 16.3725, alt: 170.0, accuracy: 4.0, age_ms: 0 };
    const HOME: &str = "aa:bb:cc:dd:ee:01";

    fn raw(bssid: &str, ssid: &str, rssi: i32, ts: u64, caps: &str) -> RawAp {
        RawAp {
            bssid: bssid.into(),
            ssid: ssid.into(),
            rssi,
            frequency_mhz: 2437,
            timestamp_us: ts,
            capabilities: caps.into(),
        }
    }

    fn test_app(dir: &Path, sync: SyncStatus) -> App {
        let file = std::fs::File::create(dir.join("t.csv")).unwrap();
        App {
            cfg: Config {
                tui: true,
                out: dir.into(),
                name: "Pixel 7-ab12".into(),
                poll: Duration::from_secs(3),
                scan_cmd: None,
                sync: Some(SyncConfig {
                    key: dir.join("k"),
                    host: "u@srv".into(),
                    remote_dir: "/srv/w".into(),
                    port: 22,
                }),
                sync_every: Duration::from_secs(300),
            },
            session: Session::new(file),
            gps: GpsState::Searching,
            scan_error: None,
            sync,
            started: Instant::now(),
            file_name: "t.csv".into(),
            sync_tx: None,
        }
    }

    /// "Home" (-48, WPA2, located) and a hidden open AP (-80, never located).
    fn with_aps(app: &mut App) {
        let s = &mut app.session;
        s.on_scan(100 * S, T0, vec![raw("aa:bb:cc:dd:ee:02", "", -80, 50 * S, "[ESS]")]).unwrap();
        s.on_fix(100 * S, FIX);
        s.on_scan(100 * S, T0, vec![raw(HOME, "Home", -48, 100 * S, "[WPA2-PSK-CCMP][ESS]")])
            .unwrap();
        app.gps = GpsState::Fix(FIX);
    }

    #[test]
    fn scan_timeout_without_fix_explains_the_gps_block() {
        use crate::app::Event;
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path(), SyncStatus::Off);
        app.handle(Event::Scan(Err("termux-wifi-scaninfo timed out after 15s".into())));
        assert!(app.scan_error.as_deref().unwrap().contains("blocked until GPS"));
        app.gps = GpsState::Fix(FIX);
        app.handle(Event::Scan(Err("termux-wifi-scaninfo timed out after 15s".into())));
        assert!(app.scan_error.as_deref().unwrap().contains("timed out"));
    }

    fn render(app: &App, ui: &UiState, w: u16, h: u16) -> Terminal<TestBackend> {
        let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
        t.draw(|f| draw(f, app, ui, Instant::now())).unwrap();
        t
    }

    /// One string per row; cells hidden behind a wide character are skipped.
    fn lines(t: &Terminal<TestBackend>) -> Vec<String> {
        let buf = t.backend().buffer();
        (0..buf.area.height)
            .map(|y| {
                let mut line = String::new();
                let mut x = 0;
                while x < buf.area.width {
                    let sym = buf[(x, y)].symbol();
                    line.push_str(sym);
                    x += Span::raw(sym).width().max(1) as u16;
                }
                line
            })
            .collect()
    }

    fn screen(t: &Terminal<TestBackend>) -> String {
        lines(t).join("\n")
    }

    /// Cell where `s` starts; assumes single-width characters before it on its line.
    fn find(t: &Terminal<TestBackend>, s: &str) -> (u16, u16) {
        let ls = lines(t);
        let y = ls.iter().position(|l| l.contains(s)).unwrap_or_else(|| panic!("{s} not drawn"));
        let x = ls[y][..ls[y].find(s).unwrap()].chars().count();
        (x as u16, y as u16)
    }

    #[test]
    fn renders_core_elements_at_phone_size() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path(), SyncStatus::Ok { at: Instant::now(), files: 1 });
        with_aps(&mut app);
        let s = screen(&render(&app, &UiState::new(), 45, 30));
        for want in [
            "wardrive",
            "Home",
            "<hidden>",
            "WPA2",
            "OPEN",
            "-48",
            "fix",
            "Sort:signal",
            "Filter: all",
            "Pause",
            "Sync now",
            "Quit",
        ] {
            assert!(s.contains(want), "{want} missing in\n{s}");
        }
        assert!(s.contains("48.20831, 16.37250"), "{s}");
        assert!(s.contains("u@srv:/srv/w"), "{s}");
        let hidden = s.lines().find(|l| l.contains("<hidden>")).unwrap();
        assert!(hidden.trim_end().ends_with('?'), "{hidden}");
        let home = s.lines().find(|l| l.contains("Home")).unwrap();
        assert!(home.contains("▂▄▆█") && !home.trim_end().ends_with('?'), "{home}");
    }

    #[test]
    fn render_hostile_ssid() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path(), SyncStatus::Never);
        let wide = "📶".repeat(32);
        let bad = vec![
            raw("aa:bb:cc:dd:ee:03", "a\x1b[2J\nb", -50, 100 * S, "[ESS]\x07"),
            raw("aa:bb:cc:dd:ee:04", &wide, -60, 100 * S, "[WPA2]"),
        ];
        app.session.on_scan(100 * S, T0, bad).unwrap();
        app.gps = GpsState::Error("bad\x1b]0;x\x07thing".into());
        app.scan_error = Some("err\r\nx".into());
        let mut ui = UiState::new();
        for detail in [None, Some("aa:bb:cc:dd:ee:03".to_string())] {
            ui.detail = detail;
            let t = render(&app, &ui, 36, 22);
            let buf = t.backend().buffer();
            assert!(buf.content().iter().all(|c| !c.symbol().contains(char::is_control)));
            let s = screen(&t);
            assert!(s.contains("a?[2J?b"), "{s}");
            assert!(s.contains("bad?]0;x?thing") && s.contains("err??x"), "{s}");
            for l in lines(&t) {
                assert!(Span::raw(l.as_str()).width() <= 36, "{l}");
            }
        }
    }

    #[test]
    fn renders_at_every_size_without_panic() {
        let dir = tempfile::tempdir().unwrap();
        for sync in [SyncStatus::Off, SyncStatus::Running] {
            let mut app = test_app(dir.path(), sync);
            with_aps(&mut app);
            for detail in [None, Some(HOME.to_string())] {
                let ui = UiState { detail, ..UiState::new() };
                for (w, h) in [(1, 1), (10, 3), (36, 10), (36, 22), (80, 24), (200, 60)] {
                    render(&app, &ui, w, h);
                }
            }
        }
    }

    #[test]
    fn states_are_visible() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path(), SyncStatus::Failed("auth".into()));
        let now = Instant::now();
        app.toggle_pause();
        let ui = UiState { quit_armed_at: Some(now), ..UiState::new() };
        let s = screen(&render(&app, &ui, 45, 30));
        for want in ["PAUSED", "Resume", "Tap again", "auth", "searching"] {
            assert!(s.contains(want), "{want} missing in\n{s}");
        }
        app.scan_error = Some("Location needs to be enabled".into());
        app.sync = SyncStatus::Off;
        let s = screen(&render(&app, &UiState::new(), 45, 30));
        assert!(s.contains("Location needs to be enabled"), "{s}");
        assert!(!s.contains("Sync now") && s.contains("PAUSED"), "{s}");
        assert!(s.contains("Quit") && !s.contains("Tap again"), "{s}");
    }

    #[test]
    fn detail_panel_shows_ap() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path(), SyncStatus::Off);
        with_aps(&mut app);
        let ui = UiState { detail: Some(HOME.to_string()), ..UiState::new() };
        let s = screen(&render(&app, &ui, 45, 30));
        for want in [HOME, "[WPA2-PSK-CCMP]", "2437", "tap anywhere to close", "48.20831"] {
            assert!(s.contains(want), "{want} missing in\n{s}");
        }
        let ui = UiState { detail: Some("aa:bb:cc:dd:ee:02".into()), ..UiState::new() };
        assert!(screen(&render(&app, &ui, 45, 30)).contains("not located yet"));
    }

    #[test]
    fn scan_age_fits_at_36_columns() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path(), SyncStatus::Never);
        let now = clock::boot_us();
        let aps = (0..120).map(|i| raw(&format!("aa:bb:cc:dd:{i:02}:01"), "x", -60, now, ""));
        app.session.on_scan(now, T0, aps.collect()).unwrap();
        let s = screen(&render(&app, &UiState::new(), 36, 22));
        assert!(s.contains("scan 0s ago") || s.contains("scan 1s ago"), "{s}");
    }

    #[test]
    fn signal_bar_colour_follows_level() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path(), SyncStatus::Never);
        with_aps(&mut app);
        let t = render(&app, &UiState::new(), 45, 30);
        let fg = |name: &str| {
            let (_, y) = find(&t, name);
            let l = &lines(&t)[y as usize];
            let x = l[..l.find('▂').unwrap()].chars().count() as u16;
            t.backend().buffer()[(x, y)].fg
        };
        assert_eq!((fg("Home"), fg("<hidden>")), (Color::Green, Color::Red));
    }

    #[test]
    fn sync_now_is_ignored_while_running() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path(), SyncStatus::Running);
        let (tx, rx) = std::sync::mpsc::channel();
        app.sync_tx = Some(tx);
        app.sync_now();
        assert!(rx.try_recv().is_err());
        app.sync = SyncStatus::Never;
        app.sync_now();
        assert!(rx.try_recv().is_ok());
    }

    #[test]
    fn tap_on_drawn_button_matches_layout() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = test_app(dir.path(), SyncStatus::Never);
        with_aps(&mut app);
        let t = render(&app, &UiState::new(), 45, 30);
        let l = layout::compute(Rect::new(0, 0, 45, 30), true);
        for (text, want) in [
            ("Quit", Hit::Button(Button::Quit)),
            ("Pause", Hit::Button(Button::Pause)),
            ("Home", Hit::Row(0)),
        ] {
            let (x, y) = find(&t, text);
            assert_eq!(layout::hit(&l, x, y), want, "{text}");
        }
    }
}

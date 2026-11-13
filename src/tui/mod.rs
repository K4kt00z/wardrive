pub mod layout;
pub mod state;
pub mod view;

use crate::app::{App, Event, SyncStatus};
use layout::{Button, Hit, Layout};
use ratatui::crossterm::event::{
    self, Event as CEvent, KeyCode, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use ratatui::crossterm::{cursor, execute, terminal};
use ratatui::layout::Rect;
use state::{Action, UiState};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(250);

/// A finger on the screen, from `Down(Left)` until `Up(Left)`.
struct Touch {
    col: u16,
    row: u16,
    last_row: u16,
    dragged: bool,
}

/// Maps one terminal input event to UI changes. A tap is a Down + Up without a Drag in
/// between, so a swipe only scrolls.
fn on_input(
    ui: &mut UiState,
    ev: CEvent,
    l: &Layout,
    vis: &[String],
    touch: &mut Option<Touch>,
    now: Instant,
) -> Action {
    let page = l.rows.height as usize;
    let scroll = |ui: &mut UiState, d: i32| ui.on_scroll(d, vis.len(), page);
    let tap = |ui: &mut UiState, hit| ui.on_tap(hit, vis, now);
    match ev {
        CEvent::Mouse(m) => match m.kind {
            MouseEventKind::Down(MouseButton::Left) => {
                *touch = Some(Touch { col: m.column, row: m.row, last_row: m.row, dragged: false });
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(t) = touch {
                    scroll(ui, t.last_row as i32 - m.row as i32);
                    t.last_row = m.row;
                    t.dragged = true;
                }
            }
            MouseEventKind::Up(MouseButton::Left) => {
                if let Some(t) = touch.take().filter(|t| !t.dragged) {
                    return tap(ui, layout::hit(l, t.col, t.row));
                }
            }
            MouseEventKind::ScrollUp => scroll(ui, -3),
            MouseEventKind::ScrollDown => scroll(ui, 3),
            _ => {}
        },
        CEvent::Key(k) if k.kind != KeyEventKind::Release => match k.code {
            KeyCode::Char('c') if k.modifiers.contains(KeyModifiers::CONTROL) => {
                return Action::Quit;
            }
            KeyCode::Char('s') => return tap(ui, Hit::Button(Button::Sort)),
            KeyCode::Char('f') => return tap(ui, Hit::Button(Button::Filter)),
            KeyCode::Char('p') => return tap(ui, Hit::Button(Button::Pause)),
            KeyCode::Char('y') => return tap(ui, Hit::Button(Button::Sync)),
            KeyCode::Char('q') => return tap(ui, Hit::Button(Button::Quit)),
            KeyCode::Enter => return tap(ui, Hit::Row(0)),
            KeyCode::Esc => ui.detail = None,
            KeyCode::Up => scroll(ui, -1),
            KeyCode::Down => scroll(ui, 1),
            KeyCode::PageUp => scroll(ui, -(page as i32)),
            KeyCode::PageDown => scroll(ui, page as i32),
            _ => {}
        },
        _ => {}
    }
    Action::None
}

fn restore() {
    let _ = terminal::disable_raw_mode();
    let _ = execute!(
        std::io::stdout(),
        event::DisableMouseCapture,
        terminal::LeaveAlternateScreen,
        cursor::Show
    );
}

/// Runs the touch TUI until the user quits or a signal arrives. `tx` feeds terminal input
/// into the same channel as the workers.
pub fn run(app: &mut App, tx: Sender<Event>, rx: &Receiver<Event>) -> Result<(), String> {
    let err = |e: std::io::Error| format!("cannot start the TUI: {e}");
    terminal::enable_raw_mode().map_err(err)?; // nothing to undo if this fails
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore();
        hook(info);
    }));
    let mut out = std::io::stdout();
    let entered =
        execute!(out, terminal::EnterAlternateScreen, event::EnableMouseCapture, cursor::Hide);
    let result = entered.map_err(err).and_then(|()| run_loop(app, tx, rx));
    restore();
    result
}

fn run_loop(app: &mut App, tx: Sender<Event>, rx: &Receiver<Event>) -> Result<(), String> {
    let backend = ratatui::backend::CrosstermBackend::new(std::io::stdout());
    let mut term = ratatui::Terminal::new(backend).map_err(|e| format!("terminal: {e}"))?;
    std::thread::spawn(move || {
        while let Ok(ev) = event::read() {
            if tx.send(Event::Input(ev)).is_err() {
                return;
            }
        }
        // A dead terminal gives no more input: quit (with the final sync) rather than hang.
        let _ = tx.send(Event::Quit);
    });
    let mut ui = UiState::new();
    let mut touch = None;
    let mut area = Rect::default();
    loop {
        let now = Instant::now();
        term.draw(|f| {
            area = f.area();
            view::draw(f, app, &ui, now);
        })
        .map_err(|e| format!("terminal: {e}"))?;
        let ev = match rx.recv_timeout(TICK) {
            Ok(ev) => ev,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        };
        let l = layout::compute(area, app.sync != SyncStatus::Off);
        let action = match ev {
            Event::Quit => return Ok(()),
            Event::Input(input) => {
                let vis = ui.visible(app.session.aps());
                let vis: Vec<String> = vis.iter().map(|a| a.bssid.clone()).collect();
                on_input(&mut ui, input, &l, &vis, &mut touch, Instant::now())
            }
            ev => {
                app.handle(ev);
                Action::None
            }
        };
        match action {
            Action::TogglePause => app.toggle_pause(),
            Action::SyncNow => app.sync_now(),
            Action::Quit => return Ok(()),
            Action::None => {}
        }
        let total = ui.visible(app.session.aps()).len();
        ui.on_scroll(0, total, l.rows.height as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use layout::{Hit, compute};
    use ratatui::crossterm::event::{
        Event as CEvent, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
    };
    use ratatui::layout::Rect;
    use state::{Action, UiState};
    use std::time::Instant;

    fn key(c: KeyCode, m: KeyModifiers) -> CEvent {
        CEvent::Key(KeyEvent::new(c, m))
    }
    fn mouse(kind: MouseEventKind, column: u16, row: u16) -> CEvent {
        CEvent::Mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE })
    }

    #[test]
    fn input_maps_keys_and_touch() {
        let l = compute(Rect::new(0, 0, 45, 30), true);
        let vis: Vec<String> = (0..50).map(|i| i.to_string()).collect();
        let now = Instant::now();
        let mut ui = UiState::new();
        let mut touch = None;
        let mut go = |ui: &mut UiState, ev| on_input(ui, ev, &l, &vis, &mut touch, now);
        let q = key(KeyCode::Char('q'), KeyModifiers::NONE);
        assert_eq!(go(&mut ui, q.clone()), Action::None);
        assert_eq!(go(&mut ui, q), Action::Quit);
        let ctrl_c = key(KeyCode::Char('c'), KeyModifiers::CONTROL);
        assert_eq!(go(&mut UiState::new(), ctrl_c), Action::Quit);
        assert_eq!(go(&mut ui, key(KeyCode::Char('p'), KeyModifiers::NONE)), Action::TogglePause);
        assert_eq!(go(&mut ui, key(KeyCode::Char('y'), KeyModifiers::NONE)), Action::SyncNow);

        go(&mut ui, mouse(MouseEventKind::ScrollDown, 1, 10));
        assert_eq!(ui.scroll, 3);
        go(&mut ui, key(KeyCode::PageDown, KeyModifiers::NONE));
        assert_eq!(ui.scroll, 3 + l.rows.height as usize);
        go(&mut ui, key(KeyCode::Up, KeyModifiers::NONE));
        go(&mut ui, mouse(MouseEventKind::ScrollUp, 1, 10));
        assert_eq!(ui.scroll, l.rows.height as usize - 1);
        ui.scroll = 10;
        let down = MouseEventKind::Down(MouseButton::Left);
        let up = MouseEventKind::Up(MouseButton::Left);
        // tap = Down + Up, hit-tested at the Down position
        assert_eq!(go(&mut ui, mouse(down, 1, l.rows.y + 6)), Action::None);
        assert_eq!(ui.detail, None);
        go(&mut ui, mouse(up, 1, l.rows.y + 6));
        assert_eq!(ui.detail.as_deref(), Some("16"));
        go(&mut ui, key(KeyCode::Esc, KeyModifiers::NONE));
        assert_eq!(ui.detail, None);
        // swipe: finger moves up 4 rows, list moves forward 4, nothing opens
        go(&mut ui, mouse(down, 1, l.rows.y + 6));
        go(&mut ui, mouse(MouseEventKind::Drag(MouseButton::Left), 1, l.rows.y + 4));
        go(&mut ui, mouse(MouseEventKind::Drag(MouseButton::Left), 1, l.rows.y + 2));
        go(&mut ui, mouse(up, 1, l.rows.y + 2));
        assert_eq!((ui.scroll, ui.detail.as_ref()), (14, None));
        // Up without a recorded Down is ignored
        go(&mut ui, mouse(up, 1, l.rows.y + 2));
        assert_eq!(ui.detail, None);
        go(&mut ui, key(KeyCode::Enter, KeyModifiers::NONE));
        assert_eq!(ui.detail.as_deref(), Some("14"));
        // any tap closes the detail panel
        let (_, quit) = l.buttons.last().copied().unwrap();
        go(&mut ui, mouse(down, quit.x, quit.y));
        go(&mut ui, mouse(up, quit.x, quit.y));
        assert_eq!((ui.detail.as_ref(), ui.quit_armed(now)), (None, false));
        go(&mut ui, mouse(down, quit.x, quit.y));
        go(&mut ui, mouse(up, quit.x, quit.y));
        assert!(ui.quit_armed(now));
        assert_eq!(layout::hit(&l, quit.x, quit.y), Hit::Button(layout::Button::Quit));
        go(&mut ui, key(KeyCode::Char('s'), KeyModifiers::NONE));
        go(&mut ui, key(KeyCode::Char('f'), KeyModifiers::NONE));
        assert_eq!((ui.sort, ui.filter), (state::Sort::Newest, state::Filter::Open));
    }
}

use ratatui::layout::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Sort,
    Filter,
    Pause,
    Sync,
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub status: Rect,
    pub list_header: Rect,
    pub rows: Rect,
    pub buttons: Vec<(Button, Rect)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Button(Button),
    Row(usize), // index within the visible rows area
    None,
}

/// Lays out the screen top to bottom; everything is clamped so any size (even 0x0) is safe.
pub fn compute(area: Rect, sync_enabled: bool) -> Layout {
    let status_h = (if sync_enabled { 4 } else { 3 }).min(area.height);
    let header_h = 1.min(area.height - status_h);
    let left = area.height - status_h - header_h;
    let bh = (if area.height >= 22 { 3 } else { 1 }).min(left / 2);
    let mut y = area.y;
    let mut take = |h: u16| {
        let r = Rect::new(area.x, y, area.width, h);
        y += h;
        r
    };
    let status = take(status_h);
    let list_header = take(header_h);
    let rows = take(left - 2 * bh);
    let row1 = take(bh);
    let row2 = take(bh);
    let col = |i: u32, band: Rect| {
        let edge = |n: u32| (area.width as u32 * n / 3) as u16;
        Rect::new(area.x + edge(i), band.y, edge(i + 1) - edge(i), band.height)
    };
    let mut buttons = vec![
        (Button::Sort, col(0, row1)),
        (Button::Filter, col(1, row1)),
        (Button::Pause, col(2, row1)),
    ];
    if sync_enabled {
        buttons.push((Button::Sync, col(0, row2)));
    }
    buttons.push((Button::Quit, col(2, row2)));
    Layout { status, list_header, rows, buttons }
}

fn inside(r: Rect, col: u16, row: u16) -> bool {
    col >= r.x && col < r.right() && row >= r.y && row < r.bottom()
}

pub fn hit(l: &Layout, col: u16, row: u16) -> Hit {
    if let Some((b, _)) = l.buttons.iter().find(|(_, r)| inside(*r, col, row)) {
        Hit::Button(*b)
    } else if inside(l.rows, col, row) {
        Hit::Row((row - l.rows.y) as usize)
    } else {
        Hit::None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_panics_and_stays_inside() {
        for (w, h) in [(0, 0), (1, 1), (36, 10), (36, 22), (40, 20), (55, 40), (100, 30), (200, 5)]
        {
            for sync in [true, false] {
                let area = Rect::new(0, 0, w, h);
                let l = compute(area, sync);
                let mut all = vec![l.status, l.list_header, l.rows];
                all.extend(l.buttons.iter().map(|b| b.1));
                for r in &all {
                    assert!(r.right() <= w && r.bottom() <= h, "{w}x{h} {r:?}");
                }
                for (i, a) in all.iter().enumerate() {
                    for b in &all[i + 1..] {
                        assert!(
                            a.area() == 0 || b.area() == 0 || !a.intersects(*b),
                            "{w}x{h} {a:?} {b:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn buttons_are_finger_sized_and_hit_correctly() {
        for (w, h) in [(36, 22), (45, 30), (55, 40)] {
            let l = compute(Rect::new(0, 0, w, h), true);
            assert_eq!(l.buttons.len(), 5);
            for (b, r) in &l.buttons {
                assert_eq!(r.height, 3);
                assert!(r.width >= 10, "{b:?} {r:?}");
                assert_eq!(hit(&l, r.x + r.width / 2, r.y + 1), Hit::Button(*b));
                assert_eq!(hit(&l, r.x, r.y), Hit::Button(*b));
                assert_eq!(hit(&l, r.right() - 1, r.bottom() - 1), Hit::Button(*b));
            }
            assert!(l.rows.height >= 5);
            assert_eq!(hit(&l, 3, l.rows.y + 2), Hit::Row(2));
            assert_eq!(hit(&l, 0, 0), Hit::None);
        }
    }

    #[test]
    fn short_terminal_uses_one_line_buttons_and_no_sync_hides_button() {
        let l = compute(Rect::new(0, 0, 40, 14), false);
        assert_eq!(l.buttons.len(), 4);
        assert!(l.buttons.iter().all(|(b, r)| r.height == 1 && *b != Button::Sync));
        assert_eq!(l.status.height, 3);
        assert!(l.rows.height >= 3);
    }
}

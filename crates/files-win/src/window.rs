//! Keeping a restored window on a monitor that still exists. Pure geometry, no Win32
//! calls of its own.

/// A rectangle in screen pixels; as with Win32's RECT, `right` and `bottom` lie just
/// outside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl Rect {
    pub fn width(&self) -> i32 {
        self.right - self.left
    }

    pub fn height(&self) -> i32 {
        self.bottom - self.top
    }

    /// The area two rectangles share; 0 when they don't meet.
    fn overlap(&self, other: &Rect) -> i64 {
        let w = (self.right.min(other.right) - self.left.max(other.left)).max(0);
        let h = (self.bottom.min(other.bottom) - self.top.max(other.top)).max(0);
        i64::from(w) * i64::from(h)
    }
}

/// How much of a window's top counts as its titlebar.
const TITLE_HEIGHT: i32 = 32;
/// How much titlebar must show on some monitor for the window to be grabbed and moved.
const MIN_TITLE_SHOWN: i32 = 160;

/// Where a window saved at `saved` should open. It stays put while enough of its
/// titlebar shows on the monitors (across two of them counts); otherwise it moves onto
/// the monitor it overlaps most, or the first one, shrunk to fit if it is bigger.
pub fn visible_rect(saved: Rect, monitors: &[Rect]) -> Rect {
    let Some(first) = monitors.first() else {
        return saved;
    };
    let title_height = TITLE_HEIGHT.min(saved.height()).max(1);
    let title = Rect {
        bottom: saved.top + title_height,
        ..saved
    };
    let shown: i64 = monitors.iter().map(|m| title.overlap(m)).sum();
    let needed = i64::from(MIN_TITLE_SHOWN.min(saved.width())) * i64::from(title_height);
    if shown >= needed {
        return saved;
    }
    let target = monitors
        .iter()
        .filter(|m| saved.overlap(m) > 0)
        .max_by_key(|m| saved.overlap(m))
        .unwrap_or(first);
    let width = saved.width().min(target.width());
    let height = saved.height().min(target.height());
    let left = saved.left.max(target.left).min(target.right - width);
    let top = saved.top.max(target.top).min(target.bottom - height);
    Rect {
        left,
        top,
        right: left + width,
        bottom: top + height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn restores_offscreen_window_onto_a_visible_monitor() {
        let r = visible_rect(rect(3000, 100, 4000, 800), &[rect(0, 0, 2560, 1440)]);
        assert!(r.right <= 2560 && r.left >= 0);
        assert_eq!((r.right - r.left, r.bottom - r.top), (1000, 700));
    }

    #[test]
    fn a_window_that_can_be_seen_stays_where_it_was() {
        let saved = rect(120, 80, 1720, 1080);
        assert_eq!(visible_rect(saved, &[rect(0, 0, 2560, 1440)]), saved);
    }

    #[test]
    fn a_window_spanning_two_monitors_stays() {
        let monitors = [rect(0, 0, 2560, 1440), rect(2560, 0, 4480, 1080)];
        let saved = rect(2000, 100, 3200, 900);
        assert_eq!(visible_rect(saved, &monitors), saved);
    }

    #[test]
    fn a_window_bigger_than_its_monitor_shrinks_to_fit() {
        let r = visible_rect(rect(-500, -400, 3500, 2400), &[rect(0, 0, 1920, 1080)]);
        assert_eq!(r, rect(0, 0, 1920, 1080));
    }

    #[test]
    fn a_titlebar_above_the_screen_comes_down() {
        let r = visible_rect(rect(100, -600, 1100, 400), &[rect(0, 0, 1920, 1080)]);
        assert_eq!(r, rect(100, 0, 1100, 1000));
    }

    #[test]
    fn with_no_monitors_known_nothing_moves() {
        let saved = rect(5000, 5000, 6000, 6000);
        assert_eq!(visible_rect(saved, &[]), saved);
    }
}

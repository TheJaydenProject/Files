//! The region picker's logic (DESIGN Part II, Capture studio): over the frozen screens,
//! the window under the pointer is offered as it moves (hover snapping), a drag picks a
//! rectangle, arrow keys nudge what is shown a pixel at a time (ten with Shift), Enter
//! takes it, Esc cancels. Drawing it is files-win's; deciding is here, where it is tested.

/// A rectangle in physical pixels of the virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// A point in physical pixels of the virtual desktop.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// Keys the picker answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKey {
    Left,
    Right,
    Up,
    Down,
    Enter,
    Escape,
}

/// What happened over the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerInput {
    Move(Point),
    Press(Point),
    Release(Point),
    Key { key: PickerKey, shift: bool },
}

/// Where picking stands after an input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerOutcome {
    Picking,
    Picked(Rect),
    Cancelled,
}

/// The monitor layout `monitors` make (`[x, y, width, height]` each), as state.toml's
/// `[captures] last_layout` keeps it (B-35): a hash of the rectangles in a fixed order, so
/// the order Windows lists them in doesn't count. FNV-1a, 64 bits, in hex.
pub fn layout_key(monitors: &[[i32; 4]]) -> String {
    let mut sorted = monitors.to_vec();
    sorted.sort_unstable();
    let text: Vec<String> = sorted
        .iter()
        .map(|[x, y, w, h]| format!("{x},{y},{w},{h}"))
        .collect();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.join(";").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// The monitors now (`[x, y, width, height]` each), as a capture keeps them with its region
/// (13A fix X25); none when Windows can't say.
pub fn screens_now() -> Vec<[i32; 4]> {
    files_win::monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| [m.rect.left, m.rect.top, m.rect.width(), m.rect.height()])
        .collect()
}

/// The monitors among `monitors` that `region` overlaps, in their order. Counted in 64
/// bits.
pub fn monitors_under(region: [i32; 4], monitors: &[[i32; 4]]) -> Vec<[i32; 4]> {
    let [x, y, width, height] = region.map(i64::from);
    monitors
        .iter()
        .filter(|m| {
            let [mx, my, mw, mh] = m.map(i64::from);
            x < mx + mw && mx < x + width && y < my + mh && my < y + height
        })
        .copied()
        .collect()
}

/// A region (`[x, y, width, height]`: `[captures] last`, or one main sends) as the
/// screens can take it: clipped to the rectangle every monitor fits in, and None when it
/// has no size or touches no monitor (DESIGN Review Focus 4: a hand-edited value never
/// asks for a picture of its size, nor records nothing). Counted in 64 bits, so no
/// value can overflow.
pub fn region_on_screen(region: [i32; 4], monitors: &[[i32; 4]]) -> Option<[i32; 4]> {
    let [x, y, width, height] = region.map(i64::from);
    if width <= 0 || height <= 0 {
        return None;
    }
    let (right, bottom) = (x + width, y + height);
    let edges = |m: &[i32; 4]| {
        let [mx, my, mw, mh] = m.map(i64::from);
        (mx, my, mx + mw, my + mh)
    };
    let touches = monitors
        .iter()
        .map(edges)
        .any(|(left, top, far_right, far_bottom)| {
            x < far_right && right > left && y < far_bottom && bottom > top
        });
    if !touches {
        return None;
    }
    let left = monitors.iter().map(|m| edges(m).0).min()?;
    let top = monitors.iter().map(|m| edges(m).1).min()?;
    let far_right = monitors.iter().map(|m| edges(m).2).max()?;
    let far_bottom = monitors.iter().map(|m| edges(m).3).max()?;
    let (x, y) = (x.max(left), y.max(top));
    let (right, bottom) = (right.min(far_right), bottom.min(far_bottom));
    let clipped = [x, y, right - x, bottom - y].map(|v| i32::try_from(v).unwrap_or(i32::MAX));
    (right > x && bottom > y).then_some(clipped)
}

impl Rect {
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.x + self.width && p.y < self.y + self.height
    }

    /// The part of this rectangle inside `other`; None when they don't meet.
    pub fn intersect(&self, other: Rect) -> Option<Rect> {
        let left = self.x.max(other.x);
        let top = self.y.max(other.y);
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        (right > left && bottom > top).then_some(Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }

    /// The rectangle between two corners, whichever way it was dragged.
    pub fn between(a: Point, b: Point) -> Rect {
        Rect {
            x: a.x.min(b.x),
            y: a.y.min(b.y),
            width: (a.x - b.x).abs(),
            height: (a.y - b.y).abs(),
        }
    }

    /// Moved by `dx, dy`, but kept inside `bounds` whole (where it fits).
    fn nudged(self, dx: i32, dy: i32, bounds: Rect) -> Rect {
        let max_x = (bounds.x + bounds.width - self.width).max(bounds.x);
        let max_y = (bounds.y + bounds.height - self.height).max(bounds.y);
        Rect {
            x: (self.x + dx).clamp(bounds.x, max_x),
            y: (self.y + dy).clamp(bounds.y, max_y),
            ..self
        }
    }
}

/// How far the pointer must move with the button down before it is a drag, not a click.
const DRAG_SLOP: i32 = 4;
/// How far Shift+arrow nudges.
const BIG_NUDGE: i32 = 10;

/// The region picker over one capture's frozen screens.
#[derive(Debug, Clone)]
pub struct RegionPicker {
    bounds: Rect,
    windows: Vec<Rect>,
    pointer: Point,
    /// Where the button went down, while it is down.
    press: Option<Point>,
    dragged: Option<Rect>,
    /// A rectangle the arrow keys moved: it stays put while the pointer moves on.
    nudged: Option<Rect>,
}

impl RegionPicker {
    /// A picker over `bounds` (every monitor), offering `windows` (front first; each
    /// monitor's own rectangle last, so empty desktop offers its monitor), with the
    /// pointer at `pointer`.
    pub fn new(bounds: Rect, windows: Vec<Rect>, pointer: Point) -> RegionPicker {
        RegionPicker {
            bounds,
            windows,
            pointer,
            press: None,
            dragged: None,
            nudged: None,
        }
    }

    pub fn input(&mut self, input: PickerInput) -> PickerOutcome {
        match input {
            PickerInput::Move(at) => {
                self.pointer = at;
                if let Some(press) = self.press {
                    let far =
                        (at.x - press.x).abs() > DRAG_SLOP || (at.y - press.y).abs() > DRAG_SLOP;
                    if far || self.dragged.is_some() {
                        self.dragged = Rect::between(press, at).intersect(self.bounds);
                        self.nudged = None;
                    }
                }
                PickerOutcome::Picking
            }
            PickerInput::Press(at) => {
                self.pointer = at;
                self.press = Some(at);
                self.dragged = None;
                self.nudged = None;
                PickerOutcome::Picking
            }
            PickerInput::Release(at) => {
                self.input(PickerInput::Move(at));
                if self.press.take().is_none() {
                    return PickerOutcome::Picking;
                }
                match self.dragged.take().or_else(|| self.window_under(at)) {
                    Some(picked) => PickerOutcome::Picked(picked),
                    None => PickerOutcome::Picking,
                }
            }
            PickerInput::Key { key, shift } => {
                let step = if shift { BIG_NUDGE } else { 1 };
                let (dx, dy) = match key {
                    PickerKey::Escape => return PickerOutcome::Cancelled,
                    PickerKey::Enter => {
                        return self
                            .shown()
                            .map_or(PickerOutcome::Picking, PickerOutcome::Picked);
                    }
                    PickerKey::Left => (-step, 0),
                    PickerKey::Right => (step, 0),
                    PickerKey::Up => (0, -step),
                    PickerKey::Down => (0, step),
                };
                if let Some(shown) = self.shown() {
                    self.nudged = Some(shown.nudged(dx, dy, self.bounds));
                    self.dragged = None;
                }
                PickerOutcome::Picking
            }
        }
    }

    /// The rectangle drawn now: the one dragged or nudged, else the window under the
    /// pointer.
    pub fn shown(&self) -> Option<Rect> {
        self.nudged
            .or(self.dragged)
            .or_else(|| self.window_under(self.pointer))
    }

    /// The shown rectangle's size, as the readout beside it says: "1920 × 1080".
    pub fn readout(&self) -> String {
        self.shown()
            .map(|r| format!("{} × {}", r.width, r.height))
            .unwrap_or_default()
    }

    pub fn pointer(&self) -> Point {
        self.pointer
    }

    /// The front window under `at`, kept inside the screens.
    fn window_under(&self, at: Point) -> Option<Rect> {
        self.windows
            .iter()
            .find(|window| window.contains(at))
            .and_then(|window| window.intersect(self.bounds))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_is_clipped_to_the_screens_and_refused_off_them() {
        // Wherever a region is read ([captures] last, a request from main) it is clipped to
        // the desktop, and one on no monitor is refused (A-M6, B-2).
        let screens = [[0, 0, 2560, 1440], [-1920, 200, 1920, 1080]];
        assert_eq!(
            region_on_screen([0, 0, 192_000, 108_000], &screens),
            Some([0, 0, 2560, 1440])
        );
        assert_eq!(
            region_on_screen([-1920, 240, 640, 480], &screens),
            Some([-1920, 240, 640, 480])
        );
        assert_eq!(
            region_on_screen([-1920, 0, 640, 100], &screens),
            None,
            "in the desktop's rectangle but on no monitor"
        );
        assert_eq!(region_on_screen([5_000, 5_000, 640, 480], &screens), None);
        assert_eq!(region_on_screen([0, 0, 0, 480], &screens), None, "no size");
        assert_eq!(region_on_screen([0, 0, 640, 480], &[]), None, "no screens");
    }

    const SCREEN: Rect = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1080,
    };
    const WINDOW: Rect = Rect {
        x: 100,
        y: 100,
        width: 300,
        height: 200,
    };

    fn pt(x: i32, y: i32) -> Point {
        Point { x, y }
    }

    fn picker() -> RegionPicker {
        RegionPicker::new(SCREEN, vec![WINDOW, SCREEN], pt(960, 540))
    }

    #[test]
    fn dragging_picks_the_dragged_rectangle() {
        let mut p = picker();
        assert_eq!(
            p.input(PickerInput::Press(pt(10, 10))),
            PickerOutcome::Picking
        );
        p.input(PickerInput::Move(pt(110, 60)));
        assert_eq!(
            p.shown(),
            Some(Rect {
                x: 10,
                y: 10,
                width: 100,
                height: 50
            })
        );
        assert_eq!(
            p.input(PickerInput::Release(pt(110, 60))),
            PickerOutcome::Picked(Rect {
                x: 10,
                y: 10,
                width: 100,
                height: 50
            })
        );
        // Dragged up and left: the same rectangle.
        let mut p = picker();
        p.input(PickerInput::Press(pt(110, 60)));
        p.input(PickerInput::Move(pt(10, 10)));
        assert_eq!(
            p.input(PickerInput::Release(pt(10, 10))),
            PickerOutcome::Picked(Rect {
                x: 10,
                y: 10,
                width: 100,
                height: 50
            })
        );
    }

    #[test]
    fn hovering_offers_the_window_and_a_click_takes_it() {
        let mut p = picker();
        p.input(PickerInput::Move(pt(150, 150)));
        assert_eq!(p.shown(), Some(WINDOW), "hover snaps to the window");
        p.input(PickerInput::Press(pt(150, 150)));
        // A hand's tremble isn't a drag.
        p.input(PickerInput::Move(pt(152, 151)));
        assert_eq!(
            p.input(PickerInput::Release(pt(152, 151))),
            PickerOutcome::Picked(WINDOW)
        );
        // Empty desktop offers its monitor.
        let mut p = picker();
        p.input(PickerInput::Move(pt(10, 10)));
        assert_eq!(p.shown(), Some(SCREEN));
        p.input(PickerInput::Press(pt(10, 10)));
        assert_eq!(
            p.input(PickerInput::Release(pt(10, 10))),
            PickerOutcome::Picked(SCREEN)
        );
    }

    #[test]
    fn arrow_keys_nudge_and_enter_takes_it() {
        let mut p = picker();
        p.input(PickerInput::Move(pt(150, 150)));
        let key = |key, shift| PickerInput::Key { key, shift };
        p.input(key(PickerKey::Right, false));
        p.input(key(PickerKey::Down, true));
        let moved = Rect {
            x: 101,
            y: 110,
            ..WINDOW
        };
        assert_eq!(p.shown(), Some(moved));
        // The pointer moving on doesn't lose a nudged rectangle.
        p.input(PickerInput::Move(pt(5, 5)));
        assert_eq!(p.shown(), Some(moved));
        assert_eq!(
            p.input(key(PickerKey::Enter, false)),
            PickerOutcome::Picked(moved)
        );
        // Nudging stops at the screens' edge.
        let mut p = picker();
        p.input(PickerInput::Move(pt(10, 10)));
        p.input(key(PickerKey::Left, true));
        assert_eq!(p.shown(), Some(SCREEN));
    }

    #[test]
    fn esc_cancels() {
        let mut p = picker();
        p.input(PickerInput::Press(pt(10, 10)));
        p.input(PickerInput::Move(pt(300, 300)));
        assert_eq!(
            p.input(PickerInput::Key {
                key: PickerKey::Escape,
                shift: false
            }),
            PickerOutcome::Cancelled
        );
    }

    #[test]
    fn a_drag_is_clipped_to_the_screens() {
        let mut p = picker();
        p.input(PickerInput::Press(pt(1800, 1000)));
        p.input(PickerInput::Move(pt(2500, 1300)));
        assert_eq!(
            p.input(PickerInput::Release(pt(2500, 1300))),
            PickerOutcome::Picked(Rect {
                x: 1800,
                y: 1000,
                width: 120,
                height: 80
            })
        );
    }

    #[test]
    fn the_readout_gives_the_size() {
        let mut p = picker();
        assert_eq!(p.readout(), "1920 × 1080", "the monitor under the pointer");
        p.input(PickerInput::Move(pt(150, 150)));
        assert_eq!(p.readout(), "300 × 200");
    }
}

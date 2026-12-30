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

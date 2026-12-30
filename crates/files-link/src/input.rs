//! The viewer's keyboard and mouse on the host (DESIGN 7.9): Win+L and Ctrl+Alt+Del are
//! refused with the reason, since Windows only takes those from the real keyboard; the
//! rest goes to Windows through an `InputSink`, which tests replace with a recorder.

use std::io;

use files_win::{Rect, SentButton, SentInput};

use crate::codec::{InputEvent, MouseButton};

/// Why a key the viewer sent didn't reach Windows.
pub const REFUSED: &str = "Windows only takes this from the real keyboard.";

/// Scan codes (set 1) the guard watches; the Win keys and right Ctrl and Alt are extended.
const L: u16 = 0x26;
const DELETE: u16 = 0x53;
const CTRL: u16 = 0x1D;
const ALT: u16 = 0x38;
const LEFT_WIN: u16 = 0x5B;
const RIGHT_WIN: u16 = 0x5C;

/// Watches the modifiers the viewer holds, to refuse Win+L and Ctrl+Alt+Del.
#[derive(Debug, Default)]
pub struct ComboGuard {
    left_win: bool,
    right_win: bool,
    left_ctrl: bool,
    right_ctrl: bool,
    left_alt: bool,
    right_alt: bool,
}

impl ComboGuard {
    /// Whether `event` may reach Windows; the L of Win+L and the Del of Ctrl+Alt+Del
    /// (either Delete key) are refused, with the reason.
    pub fn check(&mut self, event: &InputEvent) -> Result<(), &'static str> {
        let InputEvent::Key {
            scan,
            extended,
            down,
        } = *event
        else {
            return Ok(());
        };
        match (scan, extended) {
            (LEFT_WIN, true) => self.left_win = down,
            (RIGHT_WIN, true) => self.right_win = down,
            (CTRL, false) => self.left_ctrl = down,
            (CTRL, true) => self.right_ctrl = down,
            (ALT, false) => self.left_alt = down,
            (ALT, true) => self.right_alt = down,
            (L, false) if down && (self.left_win || self.right_win) => return Err(REFUSED),
            (DELETE, _)
                if down
                    && (self.left_ctrl || self.right_ctrl)
                    && (self.left_alt || self.right_alt) =>
            {
                return Err(REFUSED);
            }
            _ => {}
        }
        Ok(())
    }
}

/// Where the viewer's keyboard and mouse go.
pub trait InputSink: Send {
    fn apply(&mut self, event: &InputEvent) -> io::Result<()>;
}

/// A point the viewer sent (0 to 65535 across `screen`) as SendInput's coordinates on the
/// whole virtual desktop (0 to 65535 across `desktop`), so it lands on the right pixel.
pub fn to_virtual_desk(x: u16, y: u16, screen: Rect, desktop: Rect) -> (i32, i32) {
    let pixel = |v: u16, from: i32, size: i32| {
        from + ((i64::from(v) * i64::from((size - 1).max(0)) + 32_767) / 65_535) as i32
    };
    // Windows truncates a normalised coordinate back to a pixel: round up to land on it.
    let normal = |p: i32, from: i32, size: i32| {
        let size = i64::from(size.max(1));
        ((i64::from(p - from) * 65_536 + size - 1) / size).clamp(0, 65_535) as i32
    };
    (
        normal(
            pixel(x, screen.left, screen.width()),
            desktop.left,
            desktop.width(),
        ),
        normal(
            pixel(y, screen.top, screen.height()),
            desktop.top,
            desktop.height(),
        ),
    )
}

/// The viewer's input into this PC through SendInput. No test uses it: it would drive the
/// PC the tests run on.
pub struct WindowsInput {
    screen: Rect,
    desktop: Rect,
}

impl WindowsInput {
    /// Input on `screen`, a monitor of the virtual `desktop`.
    pub fn new(screen: Rect, desktop: Rect) -> WindowsInput {
        WindowsInput { screen, desktop }
    }
}

fn button_of(button: MouseButton) -> SentButton {
    match button {
        MouseButton::Left => SentButton::Left,
        MouseButton::Right => SentButton::Right,
        MouseButton::Middle => SentButton::Middle,
        MouseButton::Back => SentButton::Back,
        MouseButton::Forward => SentButton::Forward,
    }
}

impl InputSink for WindowsInput {
    fn apply(&mut self, event: &InputEvent) -> io::Result<()> {
        let sent = match *event {
            InputEvent::Key {
                scan,
                extended,
                down,
            } => vec![SentInput::Key {
                scan,
                extended,
                down,
            }],
            InputEvent::Mouse { x, y, button, down } => {
                let (x, y) = to_virtual_desk(x, y, self.screen, self.desktop);
                let mut sent = vec![SentInput::MoveTo { x, y }];
                if let Some(button) = button {
                    sent.push(SentInput::Button {
                        button: button_of(button),
                        down,
                    });
                }
                sent
            }
            InputEvent::Wheel { delta, horizontal } => vec![SentInput::Wheel { delta, horizontal }],
        };
        files_win::send_input(&sent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(scan: u16, extended: bool, down: bool) -> InputEvent {
        InputEvent::Key {
            scan,
            extended,
            down,
        }
    }

    const LWIN: (u16, bool) = (0x5B, true);
    const RWIN: (u16, bool) = (0x5C, true);
    const LCTRL: (u16, bool) = (0x1D, false);
    const RALT: (u16, bool) = (0x38, true);
    const DEL: (u16, bool) = (0x53, true);
    const NUMPAD_DEL: (u16, bool) = (0x53, false);
    const L: (u16, bool) = (0x26, false);
    const R: (u16, bool) = (0x13, false);

    fn press(guard: &mut ComboGuard, (scan, extended): (u16, bool)) -> Result<(), &'static str> {
        guard.check(&key(scan, extended, true))
    }

    fn release(guard: &mut ComboGuard, (scan, extended): (u16, bool)) -> Result<(), &'static str> {
        guard.check(&key(scan, extended, false))
    }

    #[test]
    fn win_l_and_ctrl_alt_del_are_refused_and_others_pass() {
        let mut guard = ComboGuard::default();
        // Win+L: the Win key goes through, the L doesn't, and the reason comes back.
        assert_eq!(press(&mut guard, LWIN), Ok(()));
        assert_eq!(press(&mut guard, L), Err(REFUSED));
        assert_eq!(REFUSED, "Windows only takes this from the real keyboard.");
        assert_eq!(release(&mut guard, L), Ok(()));
        assert_eq!(release(&mut guard, LWIN), Ok(()));
        assert_eq!(press(&mut guard, L), Ok(()), "L alone is typing");
        assert_eq!(release(&mut guard, L), Ok(()));
        // The right Win key too.
        assert_eq!(press(&mut guard, RWIN), Ok(()));
        assert_eq!(press(&mut guard, L), Err(REFUSED));
        assert_eq!(release(&mut guard, RWIN), Ok(()));
        // Ctrl+Alt+Del, with either Delete key and either Alt.
        assert_eq!(press(&mut guard, LCTRL), Ok(()));
        assert_eq!(press(&mut guard, RALT), Ok(()));
        assert_eq!(press(&mut guard, DEL), Err(REFUSED));
        assert_eq!(press(&mut guard, NUMPAD_DEL), Err(REFUSED));
        assert_eq!(release(&mut guard, RALT), Ok(()));
        assert_eq!(press(&mut guard, DEL), Ok(()), "Ctrl+Del deletes a word");
        assert_eq!(release(&mut guard, LCTRL), Ok(()));
        // The combos the pill sends go through: Win+R here.
        assert_eq!(press(&mut guard, LWIN), Ok(()));
        assert_eq!(press(&mut guard, R), Ok(()));
        // The mouse and wheel are never refused.
        let click = InputEvent::Mouse {
            x: 10,
            y: 10,
            button: Some(crate::MouseButton::Left),
            down: true,
        };
        assert_eq!(guard.check(&click), Ok(()));
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> files_win::Rect {
        files_win::Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn coordinates_map_onto_the_virtual_desktop() {
        // The main screen at 0,0 and a second one to its left.
        let screen = rect(0, 0, 2560, 1440);
        let desktop = rect(-1920, 0, 2560, 1440);
        // Windows turns a normalised coordinate back into a pixel by truncating.
        let pixel = |dx: i32, dy: i32| {
            (
                desktop.left + (i64::from(dx) * i64::from(desktop.width()) / 65_536) as i32,
                desktop.top + (i64::from(dy) * i64::from(desktop.height()) / 65_536) as i32,
            )
        };
        for (x, y, wanted) in [
            (0, 0, (0, 0)),
            (65_535, 65_535, (2559, 1439)),
            (32_768, 32_768, (1280, 720)),
        ] {
            let (dx, dy) = to_virtual_desk(x, y, screen, desktop);
            assert!((0..=65_535).contains(&dx) && (0..=65_535).contains(&dy));
            assert_eq!(pixel(dx, dy), wanted, "{x},{y}");
        }
    }
}

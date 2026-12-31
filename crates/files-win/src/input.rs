//! Input into this PC's desktop, for Link (DESIGN 7.9): keys by scan code, the pointer in
//! virtual-desktop coordinates, buttons and the wheel, through SendInput. No test calls
//! it: it would drive the PC the tests run on. Windows keeps such input out of windows
//! that run as administrator unless Files does too, and never lets it make Win+L or
//! Ctrl+Alt+Del.

use std::io;

use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBD_EVENT_FLAGS, KEYBDINPUT,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSE_EVENT_FLAGS,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};

/// XBUTTON1 and XBUTTON2: back and forward.
const XBUTTON1: u32 = 1;
const XBUTTON2: u32 = 2;

/// A mouse button SendInput presses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

/// One event SendInput makes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SentInput {
    /// A key by its scan code (set 1).
    Key {
        scan: u16,
        extended: bool,
        down: bool,
    },
    /// The pointer to `x`, `y`: 0 to 65535 across the whole virtual desktop.
    MoveTo { x: i32, y: i32 },
    /// A button pressed or let go where the pointer is.
    Button { button: SentButton, down: bool },
    /// The wheel turned by `delta` (120 a notch).
    Wheel { delta: i32, horizontal: bool },
}

fn mouse(dx: i32, dy: i32, data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn input_of(event: SentInput) -> INPUT {
    match event {
        SentInput::Key {
            scan,
            extended,
            down,
        } => {
            let mut flags = KEYEVENTF_SCANCODE;
            if extended {
                flags |= KEYEVENTF_EXTENDEDKEY;
            }
            if !down {
                flags |= KEYEVENTF_KEYUP;
            }
            INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0),
                        wScan: scan,
                        dwFlags: KEYBD_EVENT_FLAGS(flags.0),
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            }
        }
        SentInput::MoveTo { x, y } => mouse(
            x,
            y,
            0,
            MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
        ),
        SentInput::Button { button, down } => {
            let (flags, data) = match (button, down) {
                (SentButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
                (SentButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
                (SentButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
                (SentButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
                (SentButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
                (SentButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
                (SentButton::Back, true) => (MOUSEEVENTF_XDOWN, XBUTTON1),
                (SentButton::Back, false) => (MOUSEEVENTF_XUP, XBUTTON1),
                (SentButton::Forward, true) => (MOUSEEVENTF_XDOWN, XBUTTON2),
                (SentButton::Forward, false) => (MOUSEEVENTF_XUP, XBUTTON2),
            };
            mouse(0, 0, data, flags)
        }
        SentInput::Wheel { delta, horizontal } => mouse(
            0,
            0,
            // mouseData carries the signed delta in its bits.
            delta as u32,
            if horizontal {
                MOUSEEVENTF_HWHEEL
            } else {
                MOUSEEVENTF_WHEEL
            },
        ),
    }
}

/// Makes `events`, in order, as one batch.
pub fn send_input(events: &[SentInput]) -> io::Result<()> {
    let inputs: Vec<INPUT> = events.iter().copied().map(input_of).collect();
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: a slice of fully built INPUTs, each the size SendInput is told.
    let sent = unsafe { SendInput(&inputs, size_of::<INPUT>() as i32) };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

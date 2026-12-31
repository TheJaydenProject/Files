//! Windows switching desktops: Ctrl+Alt+Del shows the secure desktop, and coming back from
//! it (Cancel, Lock, Switch user) is another switch. While a Link session blanks this PC
//! and ignores its own input, the first switch tells the app, which takes the black
//! windows and the input block down, so Ctrl+Alt+Del then Cancel always gives the PC back
//! to the person at it. A WinEvent hook only hears of the switch: it swallows nothing. No
//! test installs it; the decision it feeds (files-link's `blank_plan`) is tested on its
//! own.

use std::cell::RefCell;
use std::io;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EVENT_SYSTEM_DESKTOPSWITCH, GetMessageW, MSG, PostThreadMessageW,
    TranslateMessage, WINEVENT_OUTOFCONTEXT, WM_QUIT,
};

type OnSwitch = Box<dyn Fn() + Send>;

thread_local! {
    static ON_SWITCH: RefCell<Option<OnSwitch>> = const { RefCell::new(None) };
}

/// Hears each desktop switch, on a thread of its own, until dropped.
pub struct DesktopSwitchWatch {
    thread: u32,
    joined: Option<JoinHandle<()>>,
}

impl DesktopSwitchWatch {
    /// Calls `on_switch` (on the watch's thread) at each desktop switch.
    pub fn start(on_switch: impl Fn() + Send + 'static) -> io::Result<DesktopSwitchWatch> {
        let (ready, hear_ready) = mpsc::channel::<io::Result<u32>>();
        let on_switch: OnSwitch = Box::new(on_switch);
        let joined = thread::Builder::new()
            .name("desktop-switch".into())
            .spawn(move || {
                ON_SWITCH.with(|slot| *slot.borrow_mut() = Some(on_switch));
                // SAFETY (whole block): the hook procedure is a plain function reading this
                // thread's ON_SWITCH; the hook is removed on this thread before it ends,
                // and its message loop is what delivers the out-of-context events.
                unsafe {
                    let hook = SetWinEventHook(
                        EVENT_SYSTEM_DESKTOPSWITCH,
                        EVENT_SYSTEM_DESKTOPSWITCH,
                        None,
                        Some(heard),
                        0,
                        0,
                        WINEVENT_OUTOFCONTEXT,
                    );
                    if hook.is_invalid() {
                        let _ = ready.send(Err(io::Error::last_os_error()));
                        return;
                    }
                    let _ = ready.send(Ok(GetCurrentThreadId()));
                    let mut message = MSG::default();
                    while GetMessageW(&raw mut message, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&raw const message);
                        DispatchMessageW(&raw const message);
                    }
                    let _ = UnhookWinEvent(hook);
                }
            })?;
        match hear_ready.recv() {
            Ok(Ok(thread)) => Ok(DesktopSwitchWatch {
                thread,
                joined: Some(joined),
            }),
            Ok(Err(e)) => {
                let _ = joined.join();
                Err(e)
            }
            Err(_) => Err(io::Error::other("the desktop switch watch's thread ended")),
        }
    }
}

impl Drop for DesktopSwitchWatch {
    fn drop(&mut self) {
        // SAFETY: posting WM_QUIT to a thread that's gone fails harmlessly.
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(joined) = self.joined.take() {
            // Dropped from its own callback, the thread can't wait for itself.
            if joined.thread().id() != thread::current().id() {
                let _ = joined.join();
            }
        }
    }
}

unsafe extern "system" fn heard(
    _hook: HWINEVENTHOOK,
    event: u32,
    _window: HWND,
    _object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_SYSTEM_DESKTOPSWITCH {
        ON_SWITCH.with(|slot| {
            if let Some(on_switch) = slot.borrow().as_ref() {
                on_switch();
            }
        });
    }
}

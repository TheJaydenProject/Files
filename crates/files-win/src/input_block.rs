//! Ignoring this PC's own keyboard and mouse while a viewer drives it (DESIGN 7.9,
//! `blank.ignore_input`): low-level hooks drop every event that didn't come from SendInput,
//! so the viewer's keys and clicks, which Files injects, still go through. It keeps the
//! person at this PC from getting in the way, and is no lock: Ctrl+Alt+Del never reaches a
//! hook, so they can always get back, and any program may inject. Never installed by
//! tests: a hook that drops input takes the owner's keyboard and mouse.

use std::io;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, HHOOK, KBDLLHOOKSTRUCT,
    LLKHF_INJECTED, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WINDOWS_HOOK_ID, WM_QUIT,
};

/// One event the hooks see, with the flags Windows gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalEvent {
    /// A key, with KBDLLHOOKSTRUCT's flags.
    Key { flags: u32 },
    /// A mouse move, button or wheel, with MSLLHOOKSTRUCT's flags.
    Mouse { flags: u32 },
}

/// Whether `event` goes on while this PC's own input is ignored: only injected events do.
pub fn passes_input_block(event: LocalEvent) -> bool {
    match event {
        LocalEvent::Key { flags } => flags & LLKHF_INJECTED.0 != 0,
        LocalEvent::Mouse { flags } => flags & LLMHF_INJECTED != 0,
    }
}

/// The two hooks, on a thread of their own; dropping this removes them.
pub struct InputBlock {
    thread: u32,
    joined: Option<JoinHandle<()>>,
}

impl InputBlock {
    /// From now until this is dropped, only injected keys and mouse events reach Windows.
    pub fn install() -> io::Result<InputBlock> {
        let (ready, hear_ready) = mpsc::channel::<io::Result<u32>>();
        let joined = thread::Builder::new()
            .name("input-block".into())
            .spawn(move || {
                // SAFETY (whole block): the procedures are plain functions; both hooks are
                // removed on this thread before it ends, and its message loop is what lets
                // Windows call them.
                unsafe {
                    let hook = |id: WINDOWS_HOOK_ID, procedure| -> io::Result<HHOOK> {
                        let module = GetModuleHandleW(None)?;
                        Ok(SetWindowsHookExW(
                            id,
                            Some(procedure),
                            Some(module.into()),
                            0,
                        )?)
                    };
                    let keyboard = match hook(WH_KEYBOARD_LL, keyboard_procedure) {
                        Ok(keyboard) => keyboard,
                        Err(e) => {
                            let _ = ready.send(Err(e));
                            return;
                        }
                    };
                    let mouse = match hook(WH_MOUSE_LL, mouse_procedure) {
                        Ok(mouse) => mouse,
                        Err(e) => {
                            let _ = UnhookWindowsHookEx(keyboard);
                            let _ = ready.send(Err(e));
                            return;
                        }
                    };
                    let _ = ready.send(Ok(GetCurrentThreadId()));
                    let mut message = MSG::default();
                    while GetMessageW(&raw mut message, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&raw const message);
                        DispatchMessageW(&raw const message);
                    }
                    let _ = UnhookWindowsHookEx(mouse);
                    let _ = UnhookWindowsHookEx(keyboard);
                }
            })?;
        match hear_ready.recv() {
            Ok(Ok(thread)) => Ok(InputBlock {
                thread,
                joined: Some(joined),
            }),
            Ok(Err(e)) => {
                let _ = joined.join();
                Err(e)
            }
            Err(_) => Err(io::Error::other("the input block's thread ended")),
        }
    }
}

impl Drop for InputBlock {
    fn drop(&mut self) {
        // SAFETY: posting WM_QUIT to a thread that's gone fails harmlessly.
        unsafe {
            let _ = PostThreadMessageW(self.thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        if let Some(joined) = self.joined.take() {
            let _ = joined.join();
        }
    }
}

unsafe extern "system" fn keyboard_procedure(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lparam points at the KBDLLHOOKSTRUCT Windows passes.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        if !passes_input_block(LocalEvent::Key {
            flags: info.flags.0,
        }) {
            return LRESULT(1);
        }
    }
    // SAFETY: passes the event on unchanged, as every hook must when it keeps it.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

unsafe extern "system" fn mouse_procedure(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lparam points at the MSLLHOOKSTRUCT Windows passes.
        let info = unsafe { &*(lparam.0 as *const MSLLHOOKSTRUCT) };
        if !passes_input_block(LocalEvent::Mouse { flags: info.flags }) {
            return LRESULT(1);
        }
    }
    // SAFETY: passes the event on unchanged, as every hook must when it keeps it.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::{
        LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_LOWER_IL_INJECTED, LLMHF_INJECTED,
    };

    use super::*;

    #[test]
    fn local_input_block_passes_injected_events() {
        // The hooks' choice as a pure function: no hook is installed here, since one would
        // take the owner's keyboard and mouse.
        assert!(passes_input_block(LocalEvent::Key {
            flags: LLKHF_INJECTED.0
        }));
        // From a lower integrity level Windows sets both flags: injected all the same.
        assert!(passes_input_block(LocalEvent::Key {
            flags: LLKHF_INJECTED.0 | LLKHF_LOWER_IL_INJECTED.0
        }));
        assert!(
            !passes_input_block(LocalEvent::Key { flags: 0 }),
            "the real keyboard is dropped"
        );
        // On a key, 1 means an extended key (the arrows), not an injected one.
        assert!(!passes_input_block(LocalEvent::Key {
            flags: LLKHF_EXTENDED.0
        }));
        assert!(passes_input_block(LocalEvent::Mouse {
            flags: LLMHF_INJECTED
        }));
        assert!(
            !passes_input_block(LocalEvent::Mouse { flags: 0 }),
            "the real mouse is dropped"
        );
    }
}

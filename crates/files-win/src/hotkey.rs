//! Global keys for the capture helper (DESIGN Part II, Capture hotkeys): RegisterHotKey on
//! the tray's window, and a low-level keyboard hook that takes a PrtSc chord Windows or
//! another program already holds. Never called by tests: registering a key takes it from
//! everything else on the PC.

use std::cell::RefCell;
use std::ffi::c_void;
use std::io;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
    VK_CONTROL, VK_LWIN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MSG,
    PostMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage, UnhookWindowsHookEx,
    WH_KEYBOARD_LL, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
};

/// RegisterHotKey's modifier bits, as the chords carry them.
const MOD_ALT: u32 = 0x1;
const MOD_CONTROL: u32 = 0x2;
const MOD_SHIFT: u32 = 0x4;
const MOD_WIN: u32 = 0x8;

/// A chord the hook or RegisterHotKey takes: its id, modifier bits and virtual key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotkeyChord {
    pub id: i32,
    pub modifiers: u32,
    pub vk: u32,
}

/// Registers `chord` on `window`; false when another program or Windows holds it. Call it
/// on the thread that made `window`: Windows ties a hotkey to that thread's messages, which
/// arrive as WM_HOTKEY with the chord's id.
pub fn register_hotkey(window: isize, chord: HotkeyChord) -> bool {
    // SAFETY: a plain call; a window that's gone or another thread's makes it fail.
    unsafe {
        RegisterHotKey(
            Some(HWND(window as *mut c_void)),
            chord.id,
            HOT_KEY_MODIFIERS(chord.modifiers) | MOD_NOREPEAT,
            chord.vk,
        )
    }
    .is_ok()
}

/// Lets go of hotkey `id` on `window`, on the thread that registered it.
pub fn unregister_hotkey(window: isize, id: i32) {
    // SAFETY: a plain call; an id never registered makes it fail harmlessly.
    unsafe {
        let _ = UnregisterHotKey(Some(HWND(window as *mut c_void)), id);
    }
}

/// What the hook's procedure reads, on the hook's own thread.
struct HookState {
    window: isize,
    chords: Vec<HotkeyChord>,
    /// The key whose press the hook took, so its release goes too.
    taken: Option<u32>,
}

thread_local! {
    static HOOK: RefCell<Option<HookState>> = const { RefCell::new(None) };
}

/// A low-level keyboard hook on a thread of its own: each press of one of its chords is
/// posted to the window as WM_HOTKEY with the chord's id, and kept from every other
/// program. Dropping it removes the hook.
pub struct KeyHook {
    thread: u32,
    joined: Option<JoinHandle<()>>,
}

impl KeyHook {
    /// Hooks the keyboard for `chords`, posting their presses to `window`.
    pub fn install(window: isize, chords: Vec<HotkeyChord>) -> io::Result<KeyHook> {
        let (ready, hear_ready) = mpsc::channel::<io::Result<u32>>();
        let joined = thread::Builder::new()
            .name("capture-keys".into())
            .spawn(move || {
                HOOK.with(|hook| {
                    *hook.borrow_mut() = Some(HookState {
                        window,
                        chords,
                        taken: None,
                    });
                });
                // SAFETY (whole block): the hook procedure is a plain function that reads
                // this thread's HOOK; the hook is removed on this thread before it ends,
                // and the message loop is what lets Windows call the procedure.
                unsafe {
                    let module = match GetModuleHandleW(None) {
                        Ok(module) => module,
                        Err(e) => {
                            let _ = ready.send(Err(e.into()));
                            return;
                        }
                    };
                    let hook = match SetWindowsHookExW(
                        WH_KEYBOARD_LL,
                        Some(hook_procedure),
                        Some(module.into()),
                        0,
                    ) {
                        Ok(hook) => hook,
                        Err(e) => {
                            let _ = ready.send(Err(e.into()));
                            return;
                        }
                    };
                    let _ = ready.send(Ok(GetCurrentThreadId()));
                    let mut message = MSG::default();
                    while GetMessageW(&raw mut message, None, 0, 0).as_bool() {
                        let _ = TranslateMessage(&raw const message);
                        DispatchMessageW(&raw const message);
                    }
                    let _ = UnhookWindowsHookEx(hook);
                }
            })?;
        match hear_ready.recv() {
            Ok(Ok(thread)) => Ok(KeyHook {
                thread,
                joined: Some(joined),
            }),
            Ok(Err(e)) => {
                let _ = joined.join();
                Err(e)
            }
            Err(_) => Err(io::Error::other("the keyboard hook's thread ended")),
        }
    }
}

impl Drop for KeyHook {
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

/// The modifier bits held now, as RegisterHotKey spells them; `alt` from the hook's flags.
fn modifiers_now(alt: bool) -> u32 {
    // SAFETY: GetAsyncKeyState only reads the keyboard's state.
    let down = |vk: u16| unsafe { GetAsyncKeyState(i32::from(vk)) } as u16 & 0x8000 != 0;
    let mut bits = 0;
    if alt {
        bits |= MOD_ALT;
    }
    if down(VK_CONTROL.0) {
        bits |= MOD_CONTROL;
    }
    if down(VK_SHIFT.0) {
        bits |= MOD_SHIFT;
    }
    if down(VK_LWIN.0) || down(VK_RWIN.0) {
        bits |= MOD_WIN;
    }
    bits
}

unsafe extern "system" fn hook_procedure(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION, lparam points at the KBDLLHOOKSTRUCT Windows passes.
        let info = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let message = wparam.0 as u32;
        let is_press = message == WM_KEYDOWN || message == WM_SYSKEYDOWN;
        let is_release = message == WM_KEYUP || message == WM_SYSKEYUP;
        let alt = info.flags.0 & LLKHF_ALTDOWN.0 != 0;
        let taken = HOOK.with(|hook| {
            let mut hook = hook.borrow_mut();
            let state = hook.as_mut()?;
            if is_release && state.taken == Some(info.vkCode) {
                state.taken = None;
                return Some(None);
            }
            if !is_press {
                return None;
            }
            let held = modifiers_now(alt);
            let chord = state
                .chords
                .iter()
                .find(|c| c.vk == info.vkCode && c.modifiers == held)?;
            state.taken = Some(info.vkCode);
            Some(Some((state.window, chord.id)))
        });
        match taken {
            Some(Some((window, id))) => {
                // SAFETY: posting to a window that's gone fails harmlessly.
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(window as *mut c_void)),
                        WM_HOTKEY,
                        WPARAM(id as usize),
                        LPARAM(0),
                    );
                }
                return LRESULT(1);
            }
            // The release of a press the hook took goes too.
            Some(None) => return LRESULT(1),
            None => {}
        }
    }
    // SAFETY: passes the event on unchanged, as every hook must when it doesn't take it.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

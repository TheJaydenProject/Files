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
    GetAsyncKeyState, HOT_KEY_MODIFIERS, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS,
    KEYBDINPUT, KEYEVENTF_KEYUP, MOD_NOREPEAT, RegisterHotKey, SendInput, UnregisterHotKey,
    VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_ALTDOWN,
    LLKHF_INJECTED, MSG, PostMessageW, PostThreadMessageW, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_HOTKEY, WM_KEYDOWN, WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN,
    WM_SYSKEYUP,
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
    /// The key whose press the hook took, so its repeats and release go too.
    taken: Option<u32>,
}

/// A key event as the hook sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyEvent {
    Press,
    Release,
}

/// What the hook does with a key event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HookAction {
    /// Not one of its chords: passed on.
    Pass,
    /// Taken: the window hears chord `id`. With Alt down, a harmless key goes first, so
    /// Alt's release alone doesn't open the front window's menu bar.
    Take { id: i32, mask_alt: bool },
    /// A taken press's repeats, and its release: kept from everything, nothing posted.
    Swallow,
}

impl HookState {
    /// What the hook does with `vk` pressed or released while `modifiers` (RegisterHotKey's
    /// bits) are held. Windows repeats a held key's press: the chord fires once.
    fn decide(&mut self, vk: u32, event: KeyEvent, modifiers: u32) -> HookAction {
        match event {
            KeyEvent::Release if self.taken == Some(vk) => {
                self.taken = None;
                HookAction::Swallow
            }
            KeyEvent::Release => HookAction::Pass,
            KeyEvent::Press if self.taken == Some(vk) => HookAction::Swallow,
            KeyEvent::Press => {
                let Some(chord) = self
                    .chords
                    .iter()
                    .find(|c| c.vk == vk && c.modifiers == modifiers)
                else {
                    return HookAction::Pass;
                };
                self.taken = Some(vk);
                HookAction::Take {
                    id: chord.id,
                    mask_alt: modifiers & MOD_ALT != 0,
                }
            }
        }
    }
}

/// An unassigned virtual key, pressed and let go while Alt is down after the hook kept
/// Alt+PrtSc's PrtSc: Windows then doesn't read Alt's release as a tap of Alt alone.
const MASK_KEY: u16 = 0xE8;

fn mask_alt_release() {
    let key = |flags: KEYBD_EVENT_FLAGS| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(MASK_KEY),
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    // SAFETY: two keyboard inputs of our own, each the size SendInput is told; Windows
    // queues them after the event the hook is handling.
    unsafe {
        SendInput(&inputs, size_of::<INPUT>() as i32);
    }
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
        let event = match wparam.0 as u32 {
            WM_KEYDOWN | WM_SYSKEYDOWN => Some(KeyEvent::Press),
            WM_KEYUP | WM_SYSKEYUP => Some(KeyEvent::Release),
            _ => None,
        };
        // The key Files sends to mask Alt passes untouched.
        let is_mask = info.flags.0 & LLKHF_INJECTED.0 != 0 && info.vkCode == u32::from(MASK_KEY);
        if let Some(event) = event.filter(|_| !is_mask) {
            let alt = info.flags.0 & LLKHF_ALTDOWN.0 != 0;
            let decided = HOOK.with(|hook| {
                let mut hook = hook.borrow_mut();
                let state = hook.as_mut()?;
                let modifiers = match event {
                    KeyEvent::Press => modifiers_now(alt),
                    KeyEvent::Release => 0,
                };
                Some((state.window, state.decide(info.vkCode, event, modifiers)))
            });
            match decided {
                Some((window, HookAction::Take { id, mask_alt })) => {
                    if mask_alt {
                        mask_alt_release();
                    }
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
                Some((_, HookAction::Swallow)) => return LRESULT(1),
                _ => {}
            }
        }
    }
    // SAFETY: passes the event on unchanged, as every hook must when it doesn't take it.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// VK_SNAPSHOT, the PrtSc key.
    const PRTSC: u32 = 0x2C;

    /// The hook's state for PrtSc, Alt+PrtSc and Shift+PrtSc; no hook is installed, so no
    /// key is taken from the PC (privacy rule 2).
    fn state() -> HookState {
        HookState {
            window: 0,
            chords: vec![
                HotkeyChord {
                    id: 100,
                    modifiers: 0,
                    vk: PRTSC,
                },
                HotkeyChord {
                    id: 101,
                    modifiers: MOD_ALT,
                    vk: PRTSC,
                },
                HotkeyChord {
                    id: 103,
                    modifiers: MOD_SHIFT,
                    vk: PRTSC,
                },
            ],
            taken: None,
        }
    }

    #[test]
    fn a_held_chord_fires_once_and_alt_is_never_left_a_lone_tap() {
        let mut state = state();
        // Shift+PrtSc held down: Windows repeats the press, and the chord fires once, so
        // the repeat can't stop the recording it just started (A-M2).
        assert_eq!(
            state.decide(PRTSC, KeyEvent::Press, MOD_SHIFT),
            HookAction::Take {
                id: 103,
                mask_alt: false
            }
        );
        assert_eq!(
            state.decide(PRTSC, KeyEvent::Press, MOD_SHIFT),
            HookAction::Swallow
        );
        assert_eq!(
            state.decide(PRTSC, KeyEvent::Release, MOD_SHIFT),
            HookAction::Swallow
        );
        // After the release the next press fires again.
        assert_eq!(
            state.decide(PRTSC, KeyEvent::Press, 0),
            HookAction::Take {
                id: 100,
                mask_alt: false
            }
        );
        assert_eq!(
            state.decide(PRTSC, KeyEvent::Release, 0),
            HookAction::Swallow
        );
        // Alt+PrtSc is taken with Alt masked: Alt's release alone would open the front
        // window's menu bar.
        assert_eq!(
            state.decide(PRTSC, KeyEvent::Press, MOD_ALT),
            HookAction::Take {
                id: 101,
                mask_alt: true
            }
        );
        assert_eq!(
            state.decide(PRTSC, KeyEvent::Release, MOD_ALT),
            HookAction::Swallow
        );
        // Anything else passes, a release the hook didn't take passes, and so does a
        // PrtSc chord it doesn't hold.
        assert_eq!(state.decide(0x41, KeyEvent::Press, 0), HookAction::Pass);
        assert_eq!(state.decide(0x41, KeyEvent::Release, 0), HookAction::Pass);
        assert_eq!(
            state.decide(PRTSC, KeyEvent::Press, MOD_CONTROL | MOD_WIN),
            HookAction::Pass
        );
    }
}

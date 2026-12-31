//! The notification-area icon (DESIGN §6.1: the resident helper owns it). A hidden window
//! takes its clicks; a right-click shows its menu. The window is a top-level one, never
//! shown, because only those hear "TaskbarCreated", the broadcast after Explorer restarts
//! that says to put the icon back.

use std::ffi::c_void;
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, POINT, WPARAM,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MOD_NOREPEAT, MOD_WIN, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::Shell::{
    ExtractIconExW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu,
    DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW, GetWindowLongPtrW,
    HICON, HMENU, MENU_ITEM_FLAGS, MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR, MF_STRING, MSG,
    PostMessageW, PostQuitMessage, RegisterClassExW, RegisterWindowMessageW, SetForegroundWindow,
    SetWindowLongPtrW, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_ENDSESSION,
    WM_HOTKEY, WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};
use windows::core::{PCWSTR, w};

/// The message the icon's clicks arrive as.
const TRAY_MESSAGE: u32 = WM_APP + 1;
/// Asks the tray's own thread to hold Win+E (wparam 1) or let it go (0): Windows ties a
/// hotkey to the thread that owns the window it's registered on.
const HOLD_WIN_E: u32 = WM_APP + 2;
/// Asks the tray's own thread to run what was queued for it (`TrayPick::Wake`).
const WAKE: u32 = WM_APP + 3;
/// The id Win+E is registered under.
const WIN_E_ID: i32 = 1;
const VK_E: u32 = 0x45;

/// One entry of the tray's menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEntry {
    /// A choice: picking it reports `TrayPick::Item` with its key.
    Item {
        key: String,
        text: String,
        checked: bool,
        greyed: bool,
    },
    /// Entries of their own, under `text`.
    Sub {
        text: String,
        entries: Vec<TrayEntry>,
    },
    Separator,
}

impl TrayEntry {
    /// A plain choice: neither checked nor greyed.
    pub fn item(key: &str, text: &str) -> TrayEntry {
        TrayEntry::Item {
            key: key.to_owned(),
            text: text.to_owned(),
            checked: false,
            greyed: false,
        }
    }
}

/// The tray's menu, which any thread may change: the next right-click shows it as it is.
#[derive(Debug, Clone, Default)]
pub struct TrayMenu(Arc<Mutex<Vec<TrayEntry>>>);

impl TrayMenu {
    pub fn set(&self, entries: Vec<TrayEntry>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = entries;
    }

    fn entries(&self) -> Vec<TrayEntry> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// What was done with the icon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayPick {
    /// A left click: the default action.
    Default,
    /// The key of the menu entry picked.
    Item(String),
    /// Win+E was pressed, while the tray holds it.
    WinE,
    /// Whether the tray holds Win+E now, after it was asked to hold it or let it go
    /// (Explorer keeps it until it restarts with `E` in DisabledHotkeys).
    WinEHeld(bool),
    /// Another key registered on the tray's window (or posted by a `KeyHook`) was
    /// pressed: its id.
    Hotkey(i32),
    /// `TrayQuitter::wake` was called: run what was queued for this thread.
    Wake,
    /// Explorer restarted and its new taskbar is up (the icon was put back): keys the
    /// old Explorer held may be free now.
    TaskbarCreated,
    /// Windows is ending the session (signing out, restarting, shutting down).
    EndSession,
}

/// Files' icon in the notification area, owned by the thread that made it.
pub struct Tray {
    hwnd: HWND,
    icon: HICON,
    data: NOTIFYICONDATAW,
    menu: TrayMenu,
}

/// Ends a tray's `run` from any thread.
#[derive(Debug, Clone, Copy)]
pub struct TrayQuitter(isize);

/// What the window procedure reaches while `run` is on the stack.
struct Live<'a> {
    on_pick: &'a mut dyn FnMut(TrayPick),
    menu: TrayMenu,
    data: NOTIFYICONDATAW,
    taskbar_created: u32,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

impl Tray {
    /// Puts Files' icon in the notification area, owned by this thread, with `tip` and
    /// the right-click `menu`.
    pub fn new(tip: &str, menu: Vec<TrayEntry>) -> io::Result<Tray> {
        let class = w!("FilesTray");
        // SAFETY (whole block): standard window and notification-area calls on handles
        // made here; every pointer passed is to a live local.
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let window_class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(tray_procedure),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };
            if RegisterClassExW(&raw const window_class) == 0
                && GetLastError() != ERROR_CLASS_ALREADY_EXISTS
            {
                return Err(io::Error::last_os_error());
            }
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("Files"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance.into()),
                None,
            )?;
            let exe = wide(&std::env::current_exe()?.to_string_lossy());
            let mut icon = HICON::default();
            ExtractIconExW(PCWSTR(exe.as_ptr()), 0, None, Some(&raw mut icon), 1);
            let mut data = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: hwnd,
                uID: 1,
                uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
                uCallbackMessage: TRAY_MESSAGE,
                hIcon: icon,
                ..Default::default()
            };
            for (slot, unit) in data.szTip.iter_mut().zip(tip.encode_utf16().take(127)) {
                *slot = unit;
            }
            if !Shell_NotifyIconW(NIM_ADD, &raw const data).as_bool() {
                let _ = DestroyWindow(hwnd);
                let _ = DestroyIcon(icon);
                return Err(io::Error::other(
                    "the notification area didn't take Files' icon",
                ));
            }
            let shown = TrayMenu::default();
            shown.set(menu);
            Ok(Tray {
                hwnd,
                icon,
                data,
                menu: shown,
            })
        }
    }

    /// A handle another thread can end `run` with.
    pub fn quitter(&self) -> TrayQuitter {
        TrayQuitter(self.hwnd.0 as isize)
    }

    /// The right-click menu, to change from any thread.
    pub fn menu(&self) -> TrayMenu {
        self.menu.clone()
    }

    /// Runs this thread's messages until the tray is ended, telling `on_pick` of each
    /// click and menu choice. `on_pick` must not run messages itself.
    pub fn run(&self, mut on_pick: impl FnMut(TrayPick)) {
        // SAFETY: a plain call with a NUL-terminated name.
        let taskbar_created = unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) };
        let mut live = Live {
            on_pick: &mut on_pick,
            menu: self.menu.clone(),
            data: self.data,
            taskbar_created,
        };
        // SAFETY: GWLP_USERDATA points at `live` only while this loop runs, and is
        // cleared before `live` goes; the procedure runs on this thread alone.
        unsafe {
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, (&raw mut live) as isize);
            let mut message = MSG::default();
            while GetMessageW(&raw mut message, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
        }
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // SAFETY: the icon, window and icon handle were made by `new` and go once, here;
        // removing an icon or window already gone does nothing.
        unsafe {
            let _ = Shell_NotifyIconW(NIM_DELETE, &raw const self.data);
            let _ = DestroyWindow(self.hwnd);
            let _ = DestroyIcon(self.icon);
        }
    }
}

impl TrayQuitter {
    /// Asks the tray to hold Win+E, or to let it go; its answer comes as
    /// `TrayPick::WinEHeld`.
    pub fn hold_win_e(&self, hold: bool) {
        // SAFETY: posting to a window that's gone fails harmlessly.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.0 as *mut c_void)),
                HOLD_WIN_E,
                WPARAM(usize::from(hold)),
                LPARAM(0),
            );
        }
    }

    /// Has the tray's thread report `TrayPick::Wake`, so work that must run there (keys
    /// are tied to the thread that registers them) runs there.
    pub fn wake(&self) {
        // SAFETY: posting to a window that's gone fails harmlessly.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.0 as *mut c_void)),
                WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }

    /// The tray's hidden window, which keys register on and a `KeyHook` posts to.
    pub fn window(&self) -> isize {
        self.0
    }

    /// Ends the tray's `run`: its icon goes and its window closes.
    pub fn quit(&self) {
        // SAFETY: posting to a window that's gone fails harmlessly.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.0 as *mut c_void)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

unsafe extern "system" fn tray_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA is zero or points at the `Live` that `Tray::run` keeps on its
    // stack for as long as it dispatches; each use below borrows it only briefly, since
    // the menu's own loop can run this procedure again.
    unsafe {
        let live = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Live<'_>;
        if !live.is_null() {
            if message == TRAY_MESSAGE {
                let pick = match lparam.0 as u32 {
                    WM_LBUTTONUP => Some(TrayPick::Default),
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        let menu = (*live).menu.entries();
                        show_menu(hwnd, &menu).map(TrayPick::Item)
                    }
                    _ => None,
                };
                if let Some(pick) = pick {
                    ((*live).on_pick)(pick);
                }
                return LRESULT(0);
            }
            if message == (*live).taskbar_created {
                let _ = Shell_NotifyIconW(NIM_ADD, &raw const (*live).data);
                ((*live).on_pick)(TrayPick::TaskbarCreated);
                return LRESULT(0);
            }
            // The session ends once this returns: the helper keeps a recording first.
            if message == WM_ENDSESSION && wparam.0 != 0 {
                ((*live).on_pick)(TrayPick::EndSession);
                return LRESULT(0);
            }
            if message == HOLD_WIN_E {
                // Let go first: registering a key this window holds already fails, so a
                // second ask to hold (after Explorer restarts) would read as "not held".
                let _ = UnregisterHotKey(Some(hwnd), WIN_E_ID);
                let held = wparam.0 == 1
                    && RegisterHotKey(Some(hwnd), WIN_E_ID, MOD_WIN | MOD_NOREPEAT, VK_E).is_ok();
                ((*live).on_pick)(TrayPick::WinEHeld(held));
                return LRESULT(0);
            }
            if message == WM_HOTKEY && wparam.0 == WIN_E_ID as usize {
                ((*live).on_pick)(TrayPick::WinE);
                return LRESULT(0);
            }
            if message == WM_HOTKEY {
                ((*live).on_pick)(TrayPick::Hotkey(wparam.0 as i32));
                return LRESULT(0);
            }
            if message == WAKE {
                ((*live).on_pick)(TrayPick::Wake);
                return LRESULT(0);
            }
            if message == WM_CLOSE {
                let _ = UnregisterHotKey(Some(hwnd), WIN_E_ID);
                let _ = Shell_NotifyIconW(NIM_DELETE, &raw const (*live).data);
            }
        }
        match message {
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

/// `entries` as a popup menu; each choice's id is its place in `keys` plus one, where its
/// key goes. The caller destroys the menu, which takes its sub-menus with it.
///
/// # Safety
/// Only Win32 menu calls on a menu made here; safe to call on any thread.
unsafe fn build_menu(entries: &[TrayEntry], keys: &mut Vec<String>) -> Option<HMENU> {
    // SAFETY: as the function's contract says; each string outlives the call that copies it.
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for entry in entries {
            match entry {
                TrayEntry::Item {
                    key,
                    text,
                    checked,
                    greyed,
                } => {
                    keys.push(key.clone());
                    let mut flags: MENU_ITEM_FLAGS = MF_STRING;
                    if *checked {
                        flags |= MF_CHECKED;
                    }
                    if *greyed {
                        flags |= MF_GRAYED;
                    }
                    let text = wide(text);
                    let _ = AppendMenuW(menu, flags, keys.len(), PCWSTR(text.as_ptr()));
                }
                TrayEntry::Sub { text, entries } => {
                    let Some(sub) = build_menu(entries, keys) else {
                        let _ = DestroyMenu(menu);
                        return None;
                    };
                    let text = wide(text);
                    let _ = AppendMenuW(
                        menu,
                        MF_STRING | MF_POPUP,
                        sub.0 as usize,
                        PCWSTR(text.as_ptr()),
                    );
                }
                TrayEntry::Separator => {
                    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
                }
            }
        }
        Some(menu)
    }
}

/// Shows `entries` at the pointer; the key of the choice picked, if any.
///
/// # Safety
/// `hwnd` must be the tray's own window, on this thread.
unsafe fn show_menu(hwnd: HWND, entries: &[TrayEntry]) -> Option<String> {
    // SAFETY: as the function's contract says; the menu made here is destroyed here.
    unsafe {
        let mut keys = Vec::new();
        let menu = build_menu(entries, &mut keys)?;
        let mut at = POINT::default();
        let _ = GetCursorPos(&raw mut at);
        // The menu closes on a click elsewhere only while its window is in front.
        let _ = SetForegroundWindow(hwnd);
        let chosen = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            at.x,
            at.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        let picked = usize::try_from(chosen.0).ok()?.checked_sub(1)?;
        keys.get(picked).filter(|key| !key.is_empty()).cloned()
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyMenu, GetMenuItemCount, GetMenuState, GetMenuStringW, GetSubMenu, MF_BYPOSITION,
        MF_CHECKED, MF_GRAYED, MF_POPUP, MF_SEPARATOR,
    };

    use super::*;

    /// The text and state flags of the entry at `index` in `menu`.
    ///
    /// # Safety
    /// `menu` must be a live menu.
    unsafe fn entry_at(menu: HMENU, index: u32) -> (String, u32) {
        // SAFETY: as the function's contract says; the buffer outlives the call.
        unsafe {
            let mut text = [0u16; 64];
            let length = GetMenuStringW(menu, index, Some(&mut text), MF_BYPOSITION);
            let state = GetMenuState(menu, index, MF_BYPOSITION);
            (
                String::from_utf16_lossy(&text[..usize::try_from(length).unwrap_or(0)]),
                state,
            )
        }
    }

    #[test]
    fn a_tray_menu_carries_checks_greys_and_sub_menus() {
        // The menu is made and read back, never shown.
        let entries = vec![
            TrayEntry::item("show", "Show Files"),
            TrayEntry::Separator,
            TrayEntry::Item {
                key: String::new(),
                text: "Server mode: off (Files is not running)".into(),
                checked: false,
                greyed: true,
            },
            TrayEntry::Sub {
                text: "Keep awake".into(),
                entries: vec![
                    TrayEntry::Item {
                        key: "keep-awake-off".into(),
                        text: "Off".into(),
                        checked: true,
                        greyed: false,
                    },
                    TrayEntry::item("keep-awake-on", "Until turned off"),
                ],
            },
        ];
        let mut keys = Vec::new();
        // SAFETY: the menu is made here, read while it lives, and destroyed here (with its
        // sub-menu).
        let (count, rows, sub_rows) = unsafe {
            let menu = build_menu(&entries, &mut keys).unwrap();
            let count = GetMenuItemCount(Some(menu));
            let rows: Vec<(String, u32)> = (0..4).map(|i| entry_at(menu, i)).collect();
            let sub = GetSubMenu(menu, 3);
            let sub_rows: Vec<(String, u32)> = (0..2).map(|i| entry_at(sub, i)).collect();
            let _ = DestroyMenu(menu);
            (count, rows, sub_rows)
        };
        assert_eq!(count, 4);
        assert_eq!(rows[0].0, "Show Files");
        assert_eq!(rows[0].1 & (MF_CHECKED.0 | MF_GRAYED.0), 0);
        assert_ne!(rows[1].1 & MF_SEPARATOR.0, 0);
        assert_eq!(rows[2].0, "Server mode: off (Files is not running)");
        assert_ne!(rows[2].1 & MF_GRAYED.0, 0, "greyed");
        assert_eq!(rows[3].0, "Keep awake");
        assert_ne!(rows[3].1 & MF_POPUP.0, 0, "a sub-menu");
        assert_eq!(sub_rows[0].0, "Off");
        assert_ne!(sub_rows[0].1 & MF_CHECKED.0, 0, "checked");
        assert_eq!(sub_rows[1].0, "Until turned off");
        assert_eq!(sub_rows[1].1 & MF_CHECKED.0, 0);
        // A pick comes back as the key of what was picked: the ids index the keys.
        assert_eq!(keys, ["show", "", "keep-awake-off", "keep-awake-on"]);
    }
}

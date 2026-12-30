//! The recording's controls (DESIGN Part II, Capture studio): a small bar beside the
//! recorded area with Pause or Resume recording, Stop recording, and Abort recording
//! (Cancel the GIF for a GIF), kept out of the recording itself
//! (WDA_EXCLUDEFROMCAPTURE). It only shows while the screen is recorded, so no test runs
//! it.

use std::ffi::c_void;
use std::io;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{DEFAULT_GUI_FONT, GetStockObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetDlgItem, GetMessageW, GetWindowLongPtrW, HMENU, MSG, MoveWindow, PostMessageW,
    PostQuitMessage, RegisterClassExW, SW_SHOWNOACTIVATE, SendMessageW, SetWindowDisplayAffinity,
    SetWindowLongPtrW, SetWindowTextW, ShowWindow, TranslateMessage, WDA_EXCLUDEFROMCAPTURE,
    WINDOW_STYLE, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT, WNDCLASSEXW, WS_BORDER,
    WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{HSTRING, w};

use crate::window::Rect;

/// What a button on the bar asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BarAction {
    /// Pause recording, or Resume recording when paused.
    PauseResume,
    /// Stop recording: the file is kept.
    Stop,
    /// Abort recording (or Cancel the GIF): nothing is kept.
    Abort,
}

/// Asks the bar's thread to show the pause button paused (wparam 1) or not.
const SHOW_PAUSED: u32 = WM_APP + 1;
const PAUSE_ID: i32 = 1;
const STOP_ID: i32 = 2;
const ABORT_ID: i32 = 3;
/// The bar's size at 96 DPI, and its buttons'.
const BUTTON_WIDTH: i32 = 132;
const BUTTON_HEIGHT: i32 = 30;
const GAP: i32 = 6;

type OnAction = Box<dyn Fn(BarAction) + Send>;

/// The bar, on a thread of its own, until dropped.
pub struct RecordBar {
    window: isize,
    thread: Option<JoinHandle<()>>,
}

impl RecordBar {
    /// Shows the bar just above `near` (inside its top edge when there's no room above),
    /// telling `on_action` of each button pressed. `gif` names Abort "Cancel the GIF".
    pub fn show(
        near: Rect,
        gif: bool,
        on_action: impl Fn(BarAction) + Send + 'static,
    ) -> io::Result<RecordBar> {
        let (ready, hear_ready) = mpsc::channel::<io::Result<isize>>();
        let on_action: OnAction = Box::new(on_action);
        let thread = thread::Builder::new()
            .name("record-bar".into())
            .spawn(move || run_bar(near, gif, on_action, &ready))?;
        match hear_ready.recv() {
            Ok(Ok(window)) => Ok(RecordBar {
                window,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err(io::Error::other("the recording bar's thread ended")),
        }
    }

    /// Shows the pause button as Resume recording while paused.
    pub fn set_paused(&self, paused: bool) {
        // SAFETY: posting to a window that's gone fails harmlessly.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.window as *mut c_void)),
                SHOW_PAUSED,
                WPARAM(usize::from(paused)),
                LPARAM(0),
            );
        }
    }
}

impl Drop for RecordBar {
    fn drop(&mut self) {
        // SAFETY: posting to a window that's gone fails harmlessly.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.window as *mut c_void)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The bar's thread: makes the window and runs its messages until it closes.
fn run_bar(near: Rect, gif: bool, on_action: OnAction, ready: &mpsc::Sender<io::Result<isize>>) {
    let class = w!("FilesRecordBar");
    // SAFETY (whole block): a window class and windows of this thread's own;
    // GWLP_USERDATA holds the boxed callback from creation until WM_DESTROY frees it.
    unsafe {
        let instance = match GetModuleHandleW(None) {
            Ok(instance) => instance,
            Err(e) => {
                let _ = ready.send(Err(e.into()));
                return;
            }
        };
        let window_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(bar_procedure),
            hInstance: instance.into(),
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassExW(&raw const window_class);
        let hwnd = match CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("Files is recording"),
            WS_POPUP | WS_BORDER,
            near.left,
            near.top,
            10,
            10,
            None,
            None,
            Some(instance.into()),
            None,
        ) {
            Ok(hwnd) => hwnd,
            Err(e) => {
                let _ = ready.send(Err(e.into()));
                return;
            }
        };
        SetWindowLongPtrW(
            hwnd,
            GWLP_USERDATA,
            Box::into_raw(Box::new(on_action)) as isize,
        );
        // Kept out of the recording: the bar never shows in what it records.
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let scale = |n: i32| n * GetDpiForWindow(hwnd).max(96) as i32 / 96;
        let font = GetStockObject(DEFAULT_GUI_FONT);
        let labels = [
            (PAUSE_ID, "Pause recording"),
            (STOP_ID, "Stop recording"),
            (
                ABORT_ID,
                if gif {
                    "Cancel the GIF"
                } else {
                    "Abort recording"
                },
            ),
        ];
        for (index, (id, label)) in labels.iter().enumerate() {
            let x = scale(GAP) + index as i32 * scale(BUTTON_WIDTH + GAP);
            if let Ok(button) = CreateWindowExW(
                Default::default(),
                w!("BUTTON"),
                &HSTRING::from(*label),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
                x,
                scale(GAP),
                scale(BUTTON_WIDTH),
                scale(BUTTON_HEIGHT),
                Some(hwnd),
                Some(HMENU(*id as usize as *mut c_void)),
                Some(instance.into()),
                None,
            ) {
                let _ = SendMessageW(
                    button,
                    WM_SETFONT,
                    Some(WPARAM(font.0 as usize)),
                    Some(LPARAM(1)),
                );
            }
        }
        let width = scale(GAP) + 3 * scale(BUTTON_WIDTH + GAP);
        let height = scale(BUTTON_HEIGHT) + 2 * scale(GAP);
        let left = near.left + (near.width() - width).max(0) / 2;
        // Above the recorded area, or inside its top edge when the screen ends there.
        let above = near.top - height - scale(GAP);
        let monitor_top = crate::capture::monitors()
            .unwrap_or_default()
            .iter()
            .filter(|m| m.rect.left <= near.left && near.left < m.rect.right)
            .map(|m| m.rect.top)
            .min()
            .unwrap_or(near.top);
        let top = if above >= monitor_top {
            above
        } else {
            near.top + scale(GAP)
        };
        let _ = MoveWindow(hwnd, left, top, width, height, true);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        let _ = ready.send(Ok(hwnd.0 as isize));
        let mut message = MSG::default();
        while GetMessageW(&raw mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    }
}

unsafe extern "system" fn bar_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA is zero or the boxed callback run_bar put there, used and
    // freed on this thread alone.
    unsafe {
        let callback = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OnAction;
        match message {
            WM_COMMAND if !callback.is_null() => {
                let action = match (wparam.0 & 0xFFFF) as i32 {
                    PAUSE_ID => Some(BarAction::PauseResume),
                    STOP_ID => Some(BarAction::Stop),
                    ABORT_ID => Some(BarAction::Abort),
                    _ => None,
                };
                if let Some(action) = action {
                    (*callback)(action);
                }
                LRESULT(0)
            }
            SHOW_PAUSED => {
                if let Ok(button) = GetDlgItem(Some(hwnd), PAUSE_ID) {
                    let label = if wparam.0 == 1 {
                        w!("Resume recording")
                    } else {
                        w!("Pause recording")
                    };
                    let _ = SetWindowTextW(button, label);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                if !callback.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(callback));
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

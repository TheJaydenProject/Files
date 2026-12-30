//! The "being viewed" banner (DESIGN 11: "a visible 'being viewed' banner while a session
//! runs"): a small bar at the top of the primary monitor naming the PC that views this one,
//! with Disconnect. It stays on top and out of the picture the viewer gets
//! (WDA_EXCLUDEFROMCAPTURE). It only shows during a real Link session, so no test runs it.

use std::ffi::c_void;
use std::io;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{DEFAULT_GUI_FONT, GetStockObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::SS_CENTERIMAGE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetMessageW, GetWindowLongPtrW, HMENU, MSG, MoveWindow, PostMessageW, PostQuitMessage,
    RegisterClassExW, SW_SHOWNOACTIVATE, SendMessageW, SetWindowDisplayAffinity, SetWindowLongPtrW,
    ShowWindow, TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WINDOW_STYLE, WM_CLOSE, WM_COMMAND,
    WM_DESTROY, WM_SETFONT, WNDCLASSEXW, WS_BORDER, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{HSTRING, w};

const DISCONNECT_ID: i32 = 1;
/// Sizes at 96 DPI.
const LABEL_WIDTH: i32 = 300;
const BUTTON_WIDTH: i32 = 110;
const HEIGHT: i32 = 30;
const GAP: i32 = 6;

type OnDisconnect = Box<dyn Fn() + Send>;

/// The banner, on a thread of its own, until dropped.
pub struct ViewedBar {
    window: isize,
    thread: Option<JoinHandle<()>>,
}

impl ViewedBar {
    /// Shows "`text`" with a Disconnect button that calls `on_disconnect`.
    pub fn show(text: &str, on_disconnect: impl Fn() + Send + 'static) -> io::Result<ViewedBar> {
        let (ready, hear_ready) = mpsc::channel::<io::Result<isize>>();
        let text = text.to_owned();
        let on_disconnect: OnDisconnect = Box::new(on_disconnect);
        let thread = thread::Builder::new()
            .name("viewed-bar".into())
            .spawn(move || run_bar(&text, on_disconnect, &ready))?;
        match hear_ready.recv() {
            Ok(Ok(window)) => Ok(ViewedBar {
                window,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err(io::Error::other("the banner's thread ended")),
        }
    }
}

impl Drop for ViewedBar {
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

/// The banner's thread: makes the window and runs its messages until it closes.
fn run_bar(text: &str, on_disconnect: OnDisconnect, ready: &mpsc::Sender<io::Result<isize>>) {
    let class = w!("FilesViewedBar");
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
            w!("This PC is being viewed"),
            WS_POPUP | WS_BORDER,
            0,
            0,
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
            Box::into_raw(Box::new(on_disconnect)) as isize,
        );
        // The viewer's picture shows the desktop, not this bar over it.
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let scale = |n: i32| n * GetDpiForWindow(hwnd).max(96) as i32 / 96;
        let font = GetStockObject(DEFAULT_GUI_FONT);
        let label = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            &HSTRING::from(text),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_CENTERIMAGE.0),
            scale(GAP),
            scale(GAP),
            scale(LABEL_WIDTH),
            scale(HEIGHT),
            Some(hwnd),
            None,
            Some(instance.into()),
            None,
        );
        let button = CreateWindowExW(
            Default::default(),
            w!("BUTTON"),
            w!("Disconnect"),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(BS_PUSHBUTTON as u32),
            scale(GAP * 2 + LABEL_WIDTH),
            scale(GAP),
            scale(BUTTON_WIDTH),
            scale(HEIGHT),
            Some(hwnd),
            Some(HMENU(DISCONNECT_ID as usize as *mut c_void)),
            Some(instance.into()),
            None,
        );
        for child in [label, button].into_iter().flatten() {
            let _ = SendMessageW(
                child,
                WM_SETFONT,
                Some(WPARAM(font.0 as usize)),
                Some(LPARAM(1)),
            );
        }
        let width = scale(GAP * 3 + LABEL_WIDTH + BUTTON_WIDTH);
        let height = scale(HEIGHT + GAP * 2);
        // The top middle of the primary monitor.
        let primary = crate::capture::monitors()
            .unwrap_or_default()
            .into_iter()
            .find(|m| m.primary)
            .map(|m| m.rect);
        let (left, top) =
            primary.map_or((0, 0), |r| (r.left + (r.width() - width).max(0) / 2, r.top));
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
        let callback = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut OnDisconnect;
        match message {
            WM_COMMAND if !callback.is_null() => {
                if (wparam.0 & 0xFFFF) as i32 == DISCONNECT_ID {
                    (*callback)();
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

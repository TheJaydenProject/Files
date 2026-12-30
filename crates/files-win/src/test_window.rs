//! A plain window of a test's own (files-win's tests, and other crates' through the
//! `test-window` feature): one colour, on the second monitor and never activated, so
//! captures and recordings are tested on it alone, never on what the PC shows otherwise.

use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HBRUSH, HGDIOBJ};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
    RegisterClassExW, SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage, WNDCLASSEXW,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::w;

/// The test's window; it goes when dropped, on the thread that made it.
pub struct TestWindow {
    hwnd: HWND,
    brush: HBRUSH,
}

impl TestWindow {
    /// A 320 x 240 window filled with `rgb`, 100 pixels in from the second monitor's
    /// corner. None on a PC with one monitor: the primary is never used.
    pub fn on_second_monitor(rgb: [u8; 3]) -> Option<TestWindow> {
        let second = crate::monitors().ok()?.into_iter().find(|m| !m.primary)?;
        let fill = COLORREF(u32::from(rgb[0]) | u32::from(rgb[1]) << 8 | u32::from(rgb[2]) << 16);
        // SAFETY (whole block): a window class and window of this thread's own; the brush
        // is the class's background until the window goes in Drop.
        unsafe {
            let brush = CreateSolidBrush(fill);
            let instance = GetModuleHandleW(None).ok()?;
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(plain_procedure),
                hInstance: instance.into(),
                hbrBackground: brush,
                lpszClassName: w!("FilesCaptureTest"),
                ..Default::default()
            };
            RegisterClassExW(&raw const class);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("FilesCaptureTest"),
                w!("Files capture test"),
                WS_POPUP,
                second.rect.left + 100,
                second.rect.top + 100,
                320,
                240,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .ok()?;
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            let window = TestWindow { hwnd, brush };
            window.pump(Duration::from_millis(300));
            Some(window)
        }
    }

    /// The window's handle, as captures take it.
    pub fn hwnd(&self) -> isize {
        self.hwnd.0 as isize
    }

    /// Runs this thread's messages for `how_long`, so the window paints and answers.
    pub fn pump(&self, how_long: Duration) {
        let until = Instant::now() + how_long;
        while Instant::now() < until {
            let mut message = MSG::default();
            // SAFETY: this thread's own message queue.
            unsafe {
                while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&raw const message);
                    DispatchMessageW(&raw const message);
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

unsafe extern "system" fn plain_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: Windows' own handling for a window that does nothing of its own.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

impl Drop for TestWindow {
    fn drop(&mut self) {
        // SAFETY: the window and brush made in on_second_monitor, gone once here.
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            let _ = DeleteObject(HGDIOBJ(self.brush.0));
        }
    }
}

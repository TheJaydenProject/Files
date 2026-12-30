//! Blanking this PC's screens while a viewer sees them (DESIGN 7.9, `blank.while_viewing`):
//! a black window over every monitor, topmost and left out of every capture
//! (WDA_EXCLUDEFROMCAPTURE), so the person here sees black while the viewer sees the
//! desktop. The windows let clicks and keys through to the desktop under them (layered,
//! transparent to the mouse, never active), since the viewer drives that desktop. Windows
//! 10 2004 (build 19041) is the first to leave a window out of captures; before it the same
//! call blacks the window out of captures too, so the viewer would see black, and blanking
//! is refused. Tests make one small hidden window, never one over the owner's screens.

use std::io;
use std::sync::mpsc;
use std::thread::{self, JoinHandle};

use windows::Wdk::System::SystemServices::RtlGetVersion;
use windows::Win32::Foundation::{COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::OSVERSIONINFOW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW, LWA_ALPHA, MSG,
    PostThreadMessageW, RegisterClassExW, SW_SHOWNOACTIVATE, SetLayeredWindowAttributes,
    SetWindowDisplayAffinity, ShowWindow, TranslateMessage, WDA_EXCLUDEFROMCAPTURE, WM_QUIT,
    WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
    WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{PCWSTR, w};

/// The first build that leaves a window out of captures: Windows 10 2004.
pub const FIRST_BLANKING_BUILD: u32 = 19_041;

/// What blanking says on a Windows before 10 2004.
pub const NEEDS_2004: &str = "Blanking this PC's screen needs Windows 10 2004 or later.";

const CLASS: PCWSTR = w!("FilesBlank");

/// This Windows' build number, as Windows itself tells it: RtlGetVersion answers whatever
/// the program's manifest claims.
pub fn windows_build() -> u32 {
    let mut info = OSVERSIONINFOW {
        dwOSVersionInfoSize: size_of::<OSVERSIONINFOW>() as u32,
        ..Default::default()
    };
    // SAFETY: `info` is a live local whose size field says how big it is.
    let status = unsafe { RtlGetVersion(&raw mut info) };
    if status.is_ok() {
        info.dwBuildNumber
    } else {
        0
    }
}

/// Whether this Windows can blank the screens and still show the viewer the desktop.
pub fn can_blank() -> bool {
    windows_build() >= FIRST_BLANKING_BUILD
}

fn register_class() -> io::Result<HINSTANCE> {
    // SAFETY: a window class of this module's own; registering it again fails harmlessly.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let window_class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(blank_procedure),
            hInstance: instance.into(),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&raw const window_class);
        Ok(instance.into())
    }
}

/// A black window over the rectangle given, left out of captures, owned by this thread;
/// shown, without taking the focus, only once captures leave it out.
pub(crate) fn blank_window(
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    shown: bool,
) -> io::Result<HWND> {
    let instance = register_class()?;
    // SAFETY: a window made here; on any failure it is destroyed before returning.
    unsafe {
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            CLASS,
            w!("Files blanks this screen"),
            WS_POPUP,
            left,
            top,
            width,
            height,
            None,
            None,
            Some(instance),
            None,
        )?;
        let made = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA)
            .and_then(|()| SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE));
        if let Err(e) = made {
            let _ = DestroyWindow(hwnd);
            return Err(e.into());
        }
        if shown {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(hwnd)
    }
}

/// Every monitor blanked, on a thread of its own, until dropped.
pub struct BlankScreens {
    thread: u32,
    joined: Option<JoinHandle<()>>,
}

impl BlankScreens {
    /// Blanks every monitor there is now. SIMPLIFICATION: a monitor plugged in meanwhile
    /// isn't blanked until the next session.
    pub fn show() -> io::Result<BlankScreens> {
        if !can_blank() {
            return Err(io::Error::other(NEEDS_2004));
        }
        let monitors = crate::capture::monitors()?;
        let (ready, hear_ready) = mpsc::channel::<io::Result<u32>>();
        let joined = thread::Builder::new().name("blank".into()).spawn(move || {
            let mut windows = Vec::new();
            for monitor in &monitors {
                let r = monitor.rect;
                match blank_window(r.left, r.top, r.width(), r.height(), true) {
                    Ok(hwnd) => windows.push(hwnd),
                    Err(e) => {
                        // SAFETY: windows this thread made.
                        unsafe {
                            for hwnd in windows {
                                let _ = DestroyWindow(hwnd);
                            }
                        }
                        let _ = ready.send(Err(e));
                        return;
                    }
                }
            }
            // SAFETY (whole block): this thread's own messages, then its own windows.
            unsafe {
                let _ = ready.send(Ok(GetCurrentThreadId()));
                let mut message = MSG::default();
                while GetMessageW(&raw mut message, None, 0, 0).as_bool() {
                    let _ = TranslateMessage(&raw const message);
                    DispatchMessageW(&raw const message);
                }
                for hwnd in windows {
                    let _ = DestroyWindow(hwnd);
                }
            }
        })?;
        match hear_ready.recv() {
            Ok(Ok(thread)) => Ok(BlankScreens {
                thread,
                joined: Some(joined),
            }),
            Ok(Err(e)) => {
                let _ = joined.join();
                Err(e)
            }
            Err(_) => Err(io::Error::other("the blanking thread ended")),
        }
    }
}

impl Drop for BlankScreens {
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

unsafe extern "system" fn blank_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the default handling for a window of this thread's.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use windows::Win32::UI::WindowsAndMessaging::{
        DestroyWindow, GWL_EXSTYLE, GetWindowDisplayAffinity, GetWindowLongW, IsWindowVisible,
        WDA_EXCLUDEFROMCAPTURE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    };

    use super::*;

    #[test]
    fn blank_window_is_excluded_from_capture() {
        // One small window, never shown, off every monitor: the owner's screens stay as
        // they are. It is made as the blanking windows are.
        let hwnd = blank_window(-32_000, -32_000, 16, 16, false).unwrap();
        let mut affinity = 0u32;
        // SAFETY: a window this thread made, read and then destroyed here.
        let (read, style, visible) = unsafe {
            let read = GetWindowDisplayAffinity(hwnd, &raw mut affinity);
            let style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            let visible = IsWindowVisible(hwnd).as_bool();
            let _ = DestroyWindow(hwnd);
            (read, style, visible)
        };
        read.unwrap();
        assert!(!visible);
        assert_eq!(
            affinity, WDA_EXCLUDEFROMCAPTURE.0,
            "the viewer's picture leaves it out"
        );
        // Topmost, and clicks and keys pass through it to the desktop the viewer drives.
        for flag in [
            WS_EX_TOPMOST,
            WS_EX_LAYERED,
            WS_EX_TRANSPARENT,
            WS_EX_NOACTIVATE,
        ] {
            assert_ne!(style & flag.0, 0, "{flag:?}");
        }
    }

    #[test]
    fn windows_tells_its_true_build() {
        // RtlGetVersion answers whatever the program's manifest says (a test binary has
        // none, so GetVersionEx would claim Windows 8).
        assert!(windows_build() >= 10_240, "Windows 10 or later");
        assert_eq!(can_blank(), windows_build() >= FIRST_BLANKING_BUILD);
    }
}

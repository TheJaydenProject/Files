//! The "being viewed" banner (DESIGN 11: "a visible 'being viewed' banner while a session
//! runs"): a small bar at the top of the primary monitor naming the PC that views this one,
//! with Disconnect. It stays on top (raised again above the blanking windows) and out of
//! the picture the viewer gets (WDA_EXCLUDEFROMCAPTURE). Other programs can't close or hide
//! it: only Files takes it down, and a banner stopped any other way ends the session. It
//! shows only during a real Link session; its tests make it hidden, or shown off every
//! monitor.

use std::ffi::c_void;
use std::io;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{DEFAULT_GUI_FONT, GetStockObject};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemServices::{SS_CENTERIMAGE, SS_ENDELLIPSIS};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    BS_PUSHBUTTON, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetMessageW, GetWindowLongPtrW, HMENU, HWND_TOPMOST, IsWindow, MSG, MoveWindow, PostMessageW,
    PostQuitMessage, RegisterClassExW, SW_SHOWNOACTIVATE, SWP_HIDEWINDOW, SWP_NOACTIVATE,
    SWP_NOMOVE, SWP_NOSIZE, SendMessageW, SetWindowDisplayAffinity, SetWindowLongPtrW,
    SetWindowPos, SetWindowTextW, ShowWindow, TranslateMessage, WDA_EXCLUDEFROMCAPTURE,
    WINDOW_STYLE, WINDOWPOS, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_SETFONT,
    WM_WINDOWPOSCHANGING, WNDCLASSEXW, WS_BORDER, WS_CHILD, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP, WS_VISIBLE,
};
use windows::core::{HSTRING, w};

const DISCONNECT_ID: i32 = 1;
/// Files' word to take the banner down, heeded only after Files' drop says so: WM_CLOSE,
/// and this from anyone else, are ignored.
const TAKE_DOWN: u32 = WM_APP + 1;
/// Back on top of every topmost window (the blanking windows come later).
const RAISE: u32 = WM_APP + 2;
/// Sizes at 96 DPI: room for "<name> is viewing this PC" and how to get the PC back.
const LABEL_WIDTH: i32 = 520;
const BUTTON_WIDTH: i32 = 110;
const HEIGHT: i32 = 30;
const GAP: i32 = 6;

type OnDisconnect = Box<dyn Fn() + Send>;

/// What the window procedure keeps (in GWLP_USERDATA, on the banner's thread).
struct BarState {
    on_disconnect: Rc<OnDisconnect>,
    /// Set by Files' drop before it posts TAKE_DOWN.
    taking_down: Arc<AtomicBool>,
}

/// Where the banner goes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Placement {
    /// The top middle of the primary monitor: a real session's.
    Primary,
    /// Off every monitor, never shown: for tests.
    #[cfg(test)]
    Hidden,
    /// Shown, but off every monitor: for tests.
    #[cfg(test)]
    OffScreen,
}

impl Placement {
    fn is_shown(self) -> bool {
        match self {
            Placement::Primary => true,
            #[cfg(test)]
            Placement::Hidden => false,
            #[cfg(test)]
            Placement::OffScreen => true,
        }
    }
}

/// The banner, on a thread of its own, until dropped.
pub struct ViewedBar {
    window: isize,
    label: isize,
    taking_down: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl ViewedBar {
    /// Shows "`text`" with a Disconnect button that calls `on_disconnect`.
    pub fn show(text: &str, on_disconnect: impl Fn() + Send + 'static) -> io::Result<ViewedBar> {
        ViewedBar::make(text, Box::new(on_disconnect), Placement::Primary)
    }

    /// The banner made but never shown, off every monitor: for its test.
    #[cfg(test)]
    fn hidden(text: &str) -> io::Result<ViewedBar> {
        ViewedBar::make(text, Box::new(|| {}), Placement::Hidden)
    }

    /// The banner shown, but off every monitor: for its test.
    #[cfg(test)]
    fn off_screen(text: &str, on_disconnect: impl Fn() + Send + 'static) -> io::Result<ViewedBar> {
        ViewedBar::make(text, Box::new(on_disconnect), Placement::OffScreen)
    }

    fn make(
        text: &str,
        on_disconnect: OnDisconnect,
        placement: Placement,
    ) -> io::Result<ViewedBar> {
        let (ready, hear_ready) = mpsc::channel::<io::Result<(isize, isize)>>();
        let text = text.to_owned();
        let taking_down = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&taking_down);
        let thread = thread::Builder::new()
            .name("viewed-bar".into())
            .spawn(move || run_bar(&text, on_disconnect, placement, flag, &ready))?;
        match hear_ready.recv() {
            Ok(Ok((window, label))) => Ok(ViewedBar {
                window,
                label,
                taking_down,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err(io::Error::other("the banner's thread ended")),
        }
    }

    /// Says `text` instead: how to get the PC back, while its own input is ignored.
    pub fn set_text(&self, text: &str) {
        // SAFETY: the label is a window of the banner's thread, which handles the
        // WM_SETTEXT this sends; a label that's gone fails harmlessly.
        unsafe {
            let _ = SetWindowTextW(HWND(self.label as *mut c_void), &HSTRING::from(text));
        }
    }

    /// Puts the banner back on top of every topmost window: after the blanking windows
    /// show, so the person at this PC still sees who views it and Disconnect.
    pub fn raise(&self) {
        // SAFETY: posting to a window that's gone fails harmlessly.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.window as *mut c_void)),
                RAISE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

impl Drop for ViewedBar {
    fn drop(&mut self) {
        // Files takes it down: the window heeds TAKE_DOWN now, and its end isn't a stop.
        self.taking_down.store(true, Ordering::SeqCst);
        // SAFETY: posting to a window that's gone fails harmlessly.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(self.window as *mut c_void)),
                TAKE_DOWN,
                WPARAM(0),
                LPARAM(0),
            );
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The banner's thread: makes the window and runs its messages until Files takes it down.
fn run_bar(
    text: &str,
    on_disconnect: OnDisconnect,
    placement: Placement,
    taking_down: Arc<AtomicBool>,
    ready: &mpsc::Sender<io::Result<(isize, isize)>>,
) {
    let shown = placement.is_shown();
    let on_primary = placement == Placement::Primary;
    let on_disconnect = Rc::new(on_disconnect);
    let class = w!("FilesViewedBar");
    // SAFETY (whole block): a window class and windows of this thread's own;
    // GWLP_USERDATA holds the boxed BarState from creation until WM_DESTROY frees it.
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
        let state = BarState {
            on_disconnect: Rc::clone(&on_disconnect),
            taking_down: Arc::clone(&taking_down),
        };
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(Box::new(state)) as isize);
        // The viewer's picture shows the desktop, not this bar over it.
        let _ = SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        let scale = |n: i32| n * GetDpiForWindow(hwnd).max(96) as i32 / 96;
        let font = GetStockObject(DEFAULT_GUI_FONT);
        let label = CreateWindowExW(
            Default::default(),
            w!("STATIC"),
            &HSTRING::from(text),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(SS_CENTERIMAGE.0 | SS_ENDELLIPSIS.0),
            scale(GAP),
            scale(GAP),
            scale(LABEL_WIDTH),
            scale(HEIGHT),
            Some(hwnd),
            None,
            Some(instance.into()),
            None,
        )
        .ok();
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
        )
        .ok();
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
        let (left, top) = if on_primary {
            primary.map_or((0, 0), |r| (r.left + (r.width() - width).max(0) / 2, r.top))
        } else {
            // Off every monitor (tests).
            (-32_000, -32_000)
        };
        let _ = MoveWindow(hwnd, left, top, width, height, true);
        if shown {
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        let label = label.map_or(0, |label| label.0 as isize);
        let _ = ready.send(Ok((hwnd.0 as isize, label)));
        let mut message = MSG::default();
        while GetMessageW(&raw mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
        // Stopped by anything but Files' drop (another program told this thread to quit):
        // with no banner there's no session.
        if !taking_down.load(Ordering::SeqCst) {
            if IsWindow(Some(hwnd)).as_bool() {
                let _ = DestroyWindow(hwnd);
            }
            on_disconnect();
        }
    }
}

unsafe extern "system" fn bar_procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA is zero or the boxed BarState run_bar put there, used and
    // freed on this thread alone; a WINDOWPOSCHANGING's lparam is the WINDOWPOS Windows
    // passes for this window.
    unsafe {
        let state = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut BarState;
        let taking_down = !state.is_null() && (*state).taking_down.load(Ordering::SeqCst);
        match message {
            WM_COMMAND if !state.is_null() => {
                if (wparam.0 & 0xFFFF) as i32 == DISCONNECT_ID {
                    ((*state).on_disconnect)();
                }
                LRESULT(0)
            }
            // From another program, or Alt+F4: the banner stays while the session runs.
            WM_CLOSE => LRESULT(0),
            // From anyone but Files' drop: ignored too.
            TAKE_DOWN => {
                if taking_down {
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            // Hidden from outside (ShowWindow SW_HIDE, SetWindowPos): it stays shown.
            WM_WINDOWPOSCHANGING if !state.is_null() && !taking_down => {
                let position = lparam.0 as *mut WINDOWPOS;
                if !position.is_null() {
                    (*position).flags &= !SWP_HIDEWINDOW;
                }
                DefWindowProcW(hwnd, message, wparam, lparam)
            }
            RAISE => {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                LRESULT(0)
            }
            WM_DESTROY => {
                if !state.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(state));
                }
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, message, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowTextW, GetWindowThreadProcessId, IsWindow, IsWindowVisible, PostThreadMessageW,
        SW_HIDE, WM_QUIT,
    };

    use super::*;

    fn hwnd_of(bar: &ViewedBar) -> HWND {
        HWND(bar.window as *mut c_void)
    }

    #[test]
    fn the_banner_ignores_take_down_from_other_programs() {
        // Files' own word is no secret: only Files' drop takes the banner down (R3).
        let bar = ViewedBar::hidden("laptop is viewing this PC").unwrap();
        let hwnd = hwnd_of(&bar);
        // SAFETY: plain calls on a window this test made.
        let alive = unsafe {
            SendMessageW(hwnd, TAKE_DOWN, None, None);
            IsWindow(Some(hwnd)).as_bool()
        };
        assert!(alive, "the banner stays while the session runs");
        drop(bar);
        // SAFETY: a plain check of a window handle.
        assert!(
            !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "Files takes it down"
        );
    }

    #[test]
    fn the_banner_cant_be_hidden_from_outside() {
        // Shown, but off every monitor: nothing appears on the owner's screens.
        let bar = ViewedBar::off_screen("laptop is viewing this PC", || {}).unwrap();
        let hwnd = hwnd_of(&bar);
        // SAFETY: plain calls on a window this test made.
        let visible = unsafe {
            let _ = ShowWindow(hwnd, SW_HIDE);
            IsWindowVisible(hwnd).as_bool()
        };
        assert!(visible, "it stays up while the session runs");
    }

    #[test]
    fn a_banner_whose_thread_is_told_to_quit_ends_the_session() {
        // Another program can stop the banner's thread: then there's no banner, so no
        // session (R3).
        let ended = Arc::new(AtomicBool::new(false));
        let heard = Arc::clone(&ended);
        let bar = ViewedBar::make(
            "laptop is viewing this PC",
            Box::new(move || heard.store(true, Ordering::SeqCst)),
            Placement::Hidden,
        )
        .unwrap();
        // SAFETY: plain calls on a window and thread this test made.
        unsafe {
            let thread = GetWindowThreadProcessId(hwnd_of(&bar), None);
            let _ = PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0));
        }
        let until = Instant::now() + Duration::from_secs(2);
        while !ended.load(Ordering::SeqCst) && Instant::now() < until {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(ended.load(Ordering::SeqCst), "the session ended with it");
        drop(bar);
    }

    #[test]
    fn the_banner_says_what_it_is_told() {
        // While this PC's input is ignored, the banner says how to get it back (R2).
        let bar = ViewedBar::hidden("laptop is viewing this PC").unwrap();
        let text = "laptop is viewing this PC. Ctrl+Alt+Del, then Cancel, gives this PC back.";
        bar.set_text(text);
        let mut read = [0u16; 256];
        // SAFETY: reads a window of this test's into a buffer of its own.
        let length = unsafe { GetWindowTextW(HWND(bar.label as *mut c_void), &mut read) };
        assert_eq!(String::from_utf16_lossy(&read[..length as usize]), text);
    }

    #[test]
    fn the_banner_ignores_close_from_other_programs() {
        // Made hidden and off every monitor: nothing shows on the owner's screens.
        let bar = ViewedBar::hidden("laptop is viewing this PC").unwrap();
        let hwnd = HWND(bar.window as *mut c_void);
        // SAFETY: plain calls on a window this test made; SendMessageW waits for the bar's
        // thread to handle it.
        let (after_close, visible) = unsafe {
            // What another program (or Alt+F4) sends: ignored.
            SendMessageW(hwnd, WM_CLOSE, None, None);
            (
                IsWindow(Some(hwnd)).as_bool(),
                IsWindowVisible(hwnd).as_bool(),
            )
        };
        assert!(after_close, "the banner stays while the session runs");
        assert!(!visible);
        drop(bar);
        // SAFETY: a plain check of a window handle.
        assert!(
            !unsafe { IsWindow(Some(hwnd)) }.as_bool(),
            "Files takes it down"
        );
    }
}

//! The Snap Layouts flyout over the page's own maximize button (DESIGN B-25).
//!
//! The mouse over the page reaches WebView2's windows, which belong to another process
//! and answer Windows' hit test themselves, so Windows never learns where the maximize
//! button is. Instead a small invisible child window of ours sits on that button and
//! answers HTMAXBUTTON, which is what makes Windows 11 show the flyout. Covering the
//! button, it also does the button's work: it reports hover and press for the page to
//! draw, and maximizes or restores the window on a click. Windows Terminal covers its
//! caption buttons the same way.

use std::cell::RefCell;
use std::io;
use std::sync::Arc;

use windows::Win32::Foundation::{COLORREF, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND};
use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    TME_LEAVE, TME_NONCLIENT, TRACKMOUSEEVENT, TrackMouseEvent,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, GWLP_USERDATA, GetParent, GetWindowLongPtrW, HTMAXBUTTON,
    HWND_BOTTOM, HWND_TOP, IDC_ARROW, IsZoomed, LWA_ALPHA, LoadCursorW, PostMessageW,
    RegisterClassExW, SC_MAXIMIZE, SC_RESTORE, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SendMessageW, SetLayeredWindowAttributes, SetWindowLongPtrW,
    SetWindowPos, WINDOW_EX_STYLE, WM_NCCREATE, WM_NCDESTROY, WM_NCHITTEST, WM_NCLBUTTONDBLCLK,
    WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_NCRBUTTONDBLCLK,
    WM_NCRBUTTONDOWN, WM_NCRBUTTONUP, WM_SYSCOMMAND, WNDCLASSEXW, WS_CHILD, WS_EX_LAYERED,
    WS_EX_NOREDIRECTIONBITMAP,
};
use windows::core::{PCWSTR, w};

use crate::window::Rect;

/// How the page should draw its maximize button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonState {
    Normal,
    Hovered,
    Pressed,
}

/// The invisible window over the page's maximize button, as a raw handle. Create and
/// place it on the thread that owns the parent window; Windows destroys it with the
/// parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaxButtonSink(isize);

/// How the window was made: layered draws nothing at all; plain is the fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SinkKind {
    Layered,
    Plain,
}

type OnState = Arc<dyn Fn(ButtonState) + Send + Sync>;

struct SinkData {
    on_state: OnState,
    is_tracking: bool,
    is_pressed: bool,
}

const CLASS: PCWSTR = w!("FILES_MAX_BUTTON");

/// The `windows` crate keeps this one in UI::Controls, a whole feature for one number.
const WM_MOUSELEAVE: u32 = 0x02A3;

thread_local! {
    /// The data for the window being created; WM_NCCREATE takes it, so it has exactly one
    /// owner at any moment, even when creation fails part way.
    static PENDING: RefCell<Option<Box<SinkData>>> = const { RefCell::new(None) };
}

impl MaxButtonSink {
    /// Creates the window over `parent` (a top-level window handle), hidden until placed.
    /// Layered and drawn by nothing, it is hit-tested but shows what lies beneath.
    /// Windows allows a layered child only in a program whose manifest names Windows 8
    /// or later (Files' does; a test binary's doesn't), so a plain child that paints
    /// nothing is the fallback.
    pub fn create(
        parent: isize,
        on_state: impl Fn(ButtonState) + Send + Sync + 'static,
    ) -> io::Result<(MaxButtonSink, SinkKind)> {
        register_class()?;
        let on_state: OnState = Arc::new(on_state);
        let layered = WS_EX_LAYERED | WS_EX_NOREDIRECTIONBITMAP;
        match create_with(parent, layered, &on_state) {
            Ok(sink) => Ok((sink, SinkKind::Layered)),
            Err(_) => create_with(parent, WINDOW_EX_STYLE::default(), &on_state)
                .map(|sink| (sink, SinkKind::Plain)),
        }
    }

    /// Covers `rect` (client pixels of the parent) and stays above the page; an empty
    /// rect hides it.
    pub fn place(self, rect: Rect) {
        let hwnd = HWND(self.0 as _);
        // SAFETY: positions our own child window; a handle that is gone is ignored.
        unsafe {
            if rect.width() <= 0 || rect.height() <= 0 {
                let flags = SWP_HIDEWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
                let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, flags);
                return;
            }
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let (w, h) = (rect.width(), rect.height());
            let _ = SetWindowPos(hwnd, Some(HWND_TOP), rect.left, rect.top, w, h, flags);
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
        }
    }
}

fn create_with(
    parent: isize,
    style: WINDOW_EX_STYLE,
    on_state: &OnState,
) -> io::Result<MaxButtonSink> {
    PENDING.with(|p| {
        *p.borrow_mut() = Some(Box::new(SinkData {
            on_state: on_state.clone(),
            is_tracking: false,
            is_pressed: false,
        }));
    });
    // SAFETY: creates a child of a window owned by this thread (the caller's duty).
    let created = unsafe {
        CreateWindowExW(
            style,
            CLASS,
            w!(""),
            WS_CHILD,
            0,
            0,
            0,
            0,
            Some(HWND(parent as _)),
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )
    };
    // Failed before WM_NCCREATE took it: the data is still here; drop it.
    PENDING.with(|p| p.borrow_mut().take());
    Ok(MaxButtonSink(created?.0 as isize))
}

fn register_class() -> io::Result<()> {
    // SAFETY: registers a window class whose procedure is `sink_proc`; registering it
    // again fails with ERROR_CLASS_ALREADY_EXISTS, which is fine.
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(u32::MAX),
            lpfnWndProc: Some(sink_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&raw const class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

unsafe extern "system" fn sink_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: GWLP_USERDATA holds the SinkData box this window took in WM_NCCREATE, until
    // WM_NCDESTROY frees it and clears the slot; messages arrive on the owning thread
    // only, one at a time, so the &mut never aliases.
    unsafe {
        if msg == WM_NCCREATE {
            if let Some(data) = PENDING.with(|p| p.borrow_mut().take()) {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(data) as isize);
            }
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut SinkData;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        if msg == WM_NCDESTROY {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
            drop(Box::from_raw(ptr));
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let data = &mut *ptr;
        match msg {
            WM_NCHITTEST => LRESULT(HTMAXBUTTON as isize),
            WM_NCMOUSEMOVE => {
                if !data.is_tracking {
                    // Without TME_NONCLIENT the leave message comes after a hover timeout.
                    let mut track = TRACKMOUSEEVENT {
                        cbSize: u32::try_from(size_of::<TRACKMOUSEEVENT>()).unwrap_or(u32::MAX),
                        dwFlags: TME_LEAVE | TME_NONCLIENT,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    data.is_tracking = TrackMouseEvent(&raw mut track).is_ok();
                }
                let state = if data.is_pressed {
                    ButtonState::Pressed
                } else {
                    ButtonState::Hovered
                };
                (data.on_state)(state);
                LRESULT(0)
            }
            WM_NCMOUSELEAVE | WM_MOUSELEAVE => {
                data.is_tracking = false;
                data.is_pressed = false;
                (data.on_state)(ButtonState::Normal);
                LRESULT(0)
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
                data.is_pressed = true;
                (data.on_state)(ButtonState::Pressed);
                LRESULT(0)
            }
            WM_NCLBUTTONUP => {
                // Only a press that began here and stayed here clicks, as with a button.
                if std::mem::replace(&mut data.is_pressed, false) {
                    (data.on_state)(ButtonState::Hovered);
                    if let Ok(parent) = GetParent(hwnd) {
                        let command = if IsZoomed(parent).as_bool() {
                            SC_RESTORE
                        } else {
                            SC_MAXIMIZE
                        };
                        let _ = PostMessageW(
                            Some(parent),
                            WM_SYSCOMMAND,
                            WPARAM(command as usize),
                            LPARAM(0),
                        );
                    }
                }
                LRESULT(0)
            }
            WM_NCRBUTTONDOWN | WM_NCRBUTTONUP | WM_NCRBUTTONDBLCLK => match GetParent(hwnd) {
                Ok(parent) => SendMessageW(parent, msg, Some(wparam), Some(lparam)),
                Err(_) => LRESULT(0),
            },
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DispatchMessageW, HTMAXBUTTON, MSG, PM_REMOVE,
        PeekMessageW, RegisterClassExW, SC_MAXIMIZE, SendMessageW, WINDOW_EX_STYLE, WM_NCHITTEST,
        WM_NCLBUTTONDOWN, WM_NCLBUTTONUP, WM_NCMOUSELEAVE, WM_NCMOUSEMOVE, WM_NCRBUTTONUP,
        WM_SYSCOMMAND, WNDCLASSEXW, WS_OVERLAPPEDWINDOW,
    };
    use windows::core::w;

    use super::*;

    thread_local! {
        /// What the test parent window was sent: (message, wparam).
        static SEEN: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "system" fn parent_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_SYSCOMMAND || msg == WM_NCRBUTTONUP {
            SEEN.with(|s| s.borrow_mut().push((msg, wparam.0)));
            return LRESULT(0);
        }
        // SAFETY: the default procedure, with the arguments Windows passed in.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// A hidden top-level window that records what it is sent instead of acting on it,
    /// so no test ever maximizes anything on screen.
    fn parent() -> HWND {
        // SAFETY: registers a class (a repeat registration fails harmlessly) and creates a
        // window on this thread that is never shown.
        unsafe {
            let instance = GetModuleHandleW(None).unwrap();
            let class = WNDCLASSEXW {
                cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap(),
                lpfnWndProc: Some(parent_proc),
                hInstance: instance.into(),
                lpszClassName: w!("FILES_TEST_PARENT"),
                ..Default::default()
            };
            RegisterClassExW(&raw const class);
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("FILES_TEST_PARENT"),
                w!(""),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                400,
                300,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .unwrap()
        }
    }

    fn pump() {
        // SAFETY: drains this thread's own message queue.
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&raw mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&raw const msg);
            }
        }
    }

    fn sink_on(parent: HWND) -> (MaxButtonSink, Arc<Mutex<Vec<ButtonState>>>) {
        let states = Arc::new(Mutex::new(Vec::new()));
        let seen = states.clone();
        let (sink, _kind) =
            MaxButtonSink::create(parent.0 as isize, move |s| seen.lock().unwrap().push(s))
                .unwrap();
        sink.place(Rect {
            left: 300,
            top: 0,
            right: 346,
            bottom: 40,
        });
        (sink, states)
    }

    fn send(sink: MaxButtonSink, msg: u32) -> isize {
        let hit = WPARAM(HTMAXBUTTON as usize);
        // SAFETY: a plain message to the sink window, which lives on this thread.
        unsafe { SendMessageW(HWND(sink.0 as _), msg, Some(hit), Some(LPARAM(0))) }.0
    }

    #[test]
    fn the_sink_answers_htmaxbutton() {
        let (sink, _) = sink_on(parent());
        assert_eq!(send(sink, WM_NCHITTEST), HTMAXBUTTON as isize);
    }

    #[test]
    fn a_click_maximizes_the_window_and_draws_press_then_hover() {
        SEEN.with(|s| s.borrow_mut().clear());
        let (sink, states) = sink_on(parent());
        send(sink, WM_NCMOUSEMOVE);
        send(sink, WM_NCLBUTTONDOWN);
        send(sink, WM_NCLBUTTONUP);
        pump();
        // The move starts Windows' mouse tracking, which then sees the real cursor
        // elsewhere and reports a leave (a trailing Normal); the click is the first three.
        assert_eq!(
            states.lock().unwrap()[..3],
            [
                ButtonState::Hovered,
                ButtonState::Pressed,
                ButtonState::Hovered
            ]
        );
        let seen = SEEN.with(|s| s.borrow().clone());
        assert_eq!(seen, [(WM_SYSCOMMAND, SC_MAXIMIZE as usize)]);
    }

    #[test]
    fn leaving_the_button_lets_it_go() {
        let (sink, states) = sink_on(parent());
        send(sink, WM_NCLBUTTONDOWN);
        send(sink, WM_NCMOUSELEAVE);
        send(sink, WM_NCLBUTTONUP);
        pump();
        // Released elsewhere: no click, and the button is drawn normal again.
        assert_eq!(states.lock().unwrap().last(), Some(&ButtonState::Normal));
        assert!(SEEN.with(|s| s.borrow().iter().all(|(m, _)| *m != WM_SYSCOMMAND)));
    }

    #[test]
    fn a_right_click_reaches_the_window() {
        SEEN.with(|s| s.borrow_mut().clear());
        let (sink, _) = sink_on(parent());
        send(sink, WM_NCRBUTTONUP);
        assert_eq!(
            SEEN.with(|s| s.borrow().clone()),
            [(WM_NCRBUTTONUP, HTMAXBUTTON as usize)]
        );
    }
}

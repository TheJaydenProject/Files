//! Windows ending the session (a restart, a shut-down, signing out) while Files would lose
//! work (DESIGN 10): a Files window hears WM_QUERYENDSESSION and WM_ENDSESSION through a
//! subclass. While something would be lost, the end waits, with Files' reason on Windows'
//! own "these apps are preventing restart" screen; when it ends anyway, Files keeps what
//! it can first.

use std::collections::HashSet;
use std::ffi::c_void;
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
// Not GetWindowSubclass: the comctl32 a program without a manifest loads (tests) has it
// by ordinal only, and an import by name stops such a program from starting.
use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    ENDSESSION_CRITICAL, WM_ENDSESSION, WM_NCDESTROY, WM_QUERYENDSESSION,
};
use windows::core::HSTRING;

/// The subclass's id among the window's others (tao keeps its own).
const SUBCLASS: usize = 0x4649_4C45;

/// What a watched window keeps: the handler, until the window goes.
type Held = Arc<dyn SessionEnd>;

/// The windows watched now, so a second watch of one adds nothing.
static WATCHED: Mutex<Option<HashSet<usize>>> = Mutex::new(None);

/// Marks `hwnd` watched (`on`) or not; false when it already was as asked.
fn mark_watched(hwnd: HWND, on: bool) -> bool {
    let mut watched = WATCHED.lock().unwrap_or_else(PoisonError::into_inner);
    let set = watched.get_or_insert_with(HashSet::new);
    if on {
        set.insert(hwnd.0 as usize)
    } else {
        set.remove(&(hwnd.0 as usize))
    }
}

/// What Files does as the session ends; called on the window's own thread.
pub trait SessionEnd: Send + Sync {
    /// Windows asks whether the session may end. `forced`: it ends whatever the answer
    /// (ENDSESSION_CRITICAL). `Some(reason)` holds an end that isn't forced.
    fn query(&self, forced: bool) -> Option<String>;
    /// The session ends now (`ending`), or the end was called off.
    fn end(&self, ending: bool);
}

/// Has `hwnd` (a window of this thread) tell `handler` about the session ending. Watching
/// a window again does nothing; the window lets go of `handler` as it's destroyed.
pub fn watch_session_end(hwnd: isize, handler: Arc<dyn SessionEnd>) -> std::io::Result<()> {
    let hwnd = HWND(hwnd as *mut c_void);
    if !mark_watched(hwnd, true) {
        return Ok(());
    }
    let data = Box::into_raw(Box::new(handler));
    // SAFETY: the box lives until WM_NCDESTROY takes it back, or until a failed install
    // below; SetWindowSubclass fails for a window of another thread, never half-installs.
    let installed = unsafe { SetWindowSubclass(hwnd, Some(procedure), SUBCLASS, data as usize) };
    if !installed.as_bool() {
        let error = std::io::Error::last_os_error();
        mark_watched(hwnd, false);
        // SAFETY: the box made above, which no window holds.
        drop(unsafe { Box::from_raw(data) });
        return Err(error);
    }
    Ok(())
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `data` is the Box<Held> watch_session_end gave this subclass; it lives until
    // WM_NCDESTROY below, the last message the window gets.
    let handler = unsafe { &*(data as *const Held) };
    match message {
        WM_QUERYENDSESSION => {
            let forced = (lparam.0 as u32) & ENDSESSION_CRITICAL != 0;
            match handler.query(forced) {
                Some(reason) if !forced => {
                    // SAFETY: on the window's own thread, as the call requires.
                    let _ = unsafe { ShutdownBlockReasonCreate(hwnd, &HSTRING::from(reason)) };
                    // FALSE: the end waits, and Windows shows the reason.
                    return LRESULT(0);
                }
                // SAFETY: as above; no reason set is no harm.
                _ => unsafe {
                    let _ = ShutdownBlockReasonDestroy(hwnd);
                },
            }
        }
        WM_ENDSESSION => {
            let ending = wparam.0 != 0;
            handler.end(ending);
            if !ending {
                // SAFETY: as above.
                let _ = unsafe { ShutdownBlockReasonDestroy(hwnd) };
            }
        }
        WM_NCDESTROY => {
            mark_watched(hwnd, false);
            // SAFETY: this subclass, removed once; the box goes with the window.
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(procedure), id);
                drop(Box::from_raw(data as *mut Held));
            }
        }
        _ => {}
    }
    // SAFETY: the next procedure in the window's chain (tao's, then Windows' own).
    unsafe { DefSubclassProc(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Shutdown::ShutdownBlockReasonQuery;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, ENDSESSION_CRITICAL, RegisterClassExW,
        SendMessageW, WINDOW_EX_STYLE, WM_ENDSESSION, WM_QUERYENDSESSION, WNDCLASSEXW, WS_POPUP,
    };
    use windows::core::{PWSTR, w};

    use super::*;

    #[derive(Default)]
    struct Fake {
        reason: Mutex<Option<String>>,
        queries: Mutex<Vec<bool>>,
        ends: Mutex<Vec<bool>>,
    }

    impl SessionEnd for Fake {
        fn query(&self, forced: bool) -> Option<String> {
            self.queries.lock().unwrap().push(forced);
            self.reason.lock().unwrap().clone()
        }

        fn end(&self, ending: bool) {
            self.ends.lock().unwrap().push(ending);
        }
    }

    /// A hidden window of the test's own: never shown, so no monitor is needed.
    struct Hidden(HWND);

    impl Hidden {
        fn new() -> Hidden {
            // SAFETY: a class and window of this thread, destroyed in Drop.
            unsafe {
                let instance = GetModuleHandleW(None).unwrap();
                let class = WNDCLASSEXW {
                    cbSize: size_of::<WNDCLASSEXW>() as u32,
                    lpfnWndProc: Some(plain),
                    hInstance: instance.into(),
                    lpszClassName: w!("FilesSessionEndTest"),
                    ..Default::default()
                };
                RegisterClassExW(&raw const class);
                let hwnd = CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("FilesSessionEndTest"),
                    w!("Files session end test"),
                    WS_POPUP,
                    0,
                    0,
                    10,
                    10,
                    None,
                    None,
                    Some(instance.into()),
                    None,
                )
                .unwrap();
                Hidden(hwnd)
            }
        }

        fn send(&self, message: u32, wparam: usize, lparam: isize) -> isize {
            // SAFETY: a window of this thread; its procedure runs inside the call.
            unsafe { SendMessageW(self.0, message, Some(WPARAM(wparam)), Some(LPARAM(lparam))).0 }
        }

        /// The reason Windows would show for this window, if it holds the end.
        fn reason(&self) -> Option<String> {
            let mut buffer = [0u16; 256];
            let mut length = buffer.len() as u32;
            // SAFETY: the buffer and its length in characters, as the call asks.
            let found = unsafe {
                ShutdownBlockReasonQuery(self.0, Some(PWSTR(buffer.as_mut_ptr())), &raw mut length)
            };
            found.ok()?;
            let text = String::from_utf16_lossy(&buffer[..length as usize]);
            Some(text.trim_end_matches('\0').to_owned())
        }
    }

    impl Drop for Hidden {
        fn drop(&mut self) {
            // SAFETY: the window made in new, gone once here.
            unsafe {
                let _ = DestroyWindow(self.0);
            }
        }
    }

    unsafe extern "system" fn plain(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: Windows' own handling for a window that does nothing of its own.
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    #[test]
    fn the_session_end_waits_with_files_reason_while_work_would_be_lost() {
        let window = Hidden::new();
        let fake = Arc::new(Fake::default());
        *fake.reason.lock().unwrap() = Some("Files' text editor has unsaved changes.".into());
        watch_session_end(window.0.0 as isize, fake.clone()).unwrap();

        // Something would be lost: the end waits (FALSE), and Windows can say why.
        assert_eq!(window.send(WM_QUERYENDSESSION, 0, 0), 0, "held");
        assert_eq!(
            window.reason().as_deref(),
            Some("Files' text editor has unsaved changes.")
        );
        // Nothing would be lost now: the end goes ahead (TRUE) with no reason left.
        *fake.reason.lock().unwrap() = None;
        assert_eq!(window.send(WM_QUERYENDSESSION, 0, 0), 1, "let go");
        assert_eq!(window.reason(), None);
        // A forced end can't wait: Files hears it's forced, and it goes ahead.
        *fake.reason.lock().unwrap() = Some("Files is still running 1 job.".into());
        let critical = ENDSESSION_CRITICAL as isize;
        assert_eq!(window.send(WM_QUERYENDSESSION, 0, critical), 1, "forced");
        assert_eq!(*fake.queries.lock().unwrap(), [false, false, true]);
        // The end itself, and an end called off.
        window.send(WM_ENDSESSION, 1, 0);
        window.send(WM_ENDSESSION, 0, 0);
        assert_eq!(*fake.ends.lock().unwrap(), [true, false]);
    }

    #[test]
    fn watching_twice_is_once_and_a_closed_window_lets_go_of_its_handler() {
        let window = Hidden::new();
        let fake = Arc::new(Fake::default());
        watch_session_end(window.0.0 as isize, fake.clone()).unwrap();
        watch_session_end(window.0.0 as isize, fake.clone()).unwrap();
        window.send(WM_ENDSESSION, 0, 0);
        assert_eq!(*fake.ends.lock().unwrap(), [false], "heard once");
        drop(window);
        assert_eq!(Arc::strong_count(&fake), 1, "the window's hold is gone");
    }
}

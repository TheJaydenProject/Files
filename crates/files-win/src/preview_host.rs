//! A Windows preview handler (IPreviewHandler, DESIGN B-26) shown in a child window over
//! a window's preview panel, as Explorer's preview pane shows one.
//!
//! The handler is made out of process (CLSCTX_LOCAL_SERVER): Windows runs it in its
//! preview surrogate, prevhost.exe, at low integrity, as it does for Explorer. A handler
//! that crashes takes only that process down; Files sees its calls fail, or its window
//! go, and says it stopped.
//!
//! Everything runs on one thread of its own, in a single-threaded apartment, that sleeps
//! on its window messages: a handler reading the file through the stream Files gave it
//! calls back into this thread, and is answered at once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use windows::Win32::Foundation::{
    CO_E_OBJNOTCONNECTED, CO_E_SERVER_EXEC_FAILURE, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND,
    LPARAM, LRESULT, RECT, RPC_E_DISCONNECTED, RPC_E_SERVER_DIED, RPC_E_SERVER_DIED_DNE,
    WIN32_ERROR, WPARAM,
};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CLSIDFromString, CoCreateInstance, IStream, STGM_READ,
    STGM_SHARE_DENY_NONE,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::PropertiesSystem::{IInitializeWithFile, IInitializeWithStream};
use windows::Win32::UI::Shell::{
    IInitializeWithItem, IPreviewHandler, IShellItem, SHCreateItemFromParsingName,
    SHCreateStreamOnFileEx,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GW_CHILD, GetMessageW,
    GetWindow, HWND_TOP, IsWindow, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
    RegisterClassExW, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_SHOWWINDOW, SetWindowPos,
    TranslateMessage, WINDOW_STYLE, WM_NULL, WM_QUIT, WNDCLASSEXW, WS_CHILD, WS_CLIPCHILDREN,
    WS_CLIPSIBLINGS, WS_EX_NOPARENTNOTIFY,
};
use windows::core::{HRESULT, HSTRING, Interface, PCWSTR, w};

use crate::window::Rect;

/// Why a preview handler isn't showing.
#[derive(Debug)]
pub enum HostError {
    /// Its process ended: it crashed, or something ended it.
    Stopped,
    /// It wouldn't show this file, or Windows couldn't start it.
    Failed(io::Error),
    /// It didn't answer in time.
    NotAnswering,
}

/// How long a handler has to show a file, or to move, before Files stops waiting.
const ANSWER_WITHIN: Duration = Duration::from_secs(20);

/// Preview handlers over Files' windows, each on the preview thread.
pub struct PreviewHosting {
    thread: HostThread,
}

impl PreviewHosting {
    pub fn start() -> io::Result<PreviewHosting> {
        Ok(PreviewHosting {
            thread: HostThread::start()?,
        })
    }

    /// Shows `path` with the handler `clsid` (a "{…}" CLSID) over `rect`, client pixels of
    /// the window `parent`, for `owner` (the panel that asks, as it numbers itself); when
    /// that window shows that file already, only moves it, and it is `owner`'s now.
    pub fn show(
        &self,
        parent: isize,
        owner: u32,
        clsid: &str,
        path: &Path,
        rect: Rect,
    ) -> Result<(), HostError> {
        let (clsid, path) = (clsid.to_owned(), path.to_path_buf());
        self.thread
            .run(ANSWER_WITHIN, move || {
                with_host(parent, |host| host.show(owner, &clsid, &path, rect))
            })
            .unwrap_or(Err(HostError::NotAnswering))
    }

    /// Unloads the handler over `parent` when it is `owner`'s (or none shows there).
    pub fn hide(&self, parent: isize, owner: u32) {
        self.thread.spawn(move || {
            HOSTS.with(|hosts| {
                let mut hosts = hosts.borrow_mut();
                let is_theirs = hosts
                    .get(&parent)
                    .is_some_and(|host| host.shown.as_ref().is_none_or(|s| s.owner == owner));
                if is_theirs {
                    hosts.remove(&parent);
                }
            });
        });
    }

    /// Whether `owner`'s handler shows over `parent`: Ok(false) when none of theirs does,
    /// Stopped when its process has ended since it showed.
    pub fn check(&self, parent: isize, owner: u32) -> Result<bool, HostError> {
        self.thread
            .run(ANSWER_WITHIN, move || {
                HOSTS.with(|hosts| {
                    let mut hosts = hosts.borrow_mut();
                    match hosts.get_mut(&parent) {
                        Some(host) if host.shown.as_ref().is_some_and(|s| s.owner == owner) => {
                            host.check()
                        }
                        _ => Ok(false),
                    }
                })
            })
            .unwrap_or(Err(HostError::NotAnswering))
    }

    /// `show` with a handler `make` builds on the preview thread, for tests.
    #[cfg(test)]
    fn show_handler(
        &self,
        parent: isize,
        owner: u32,
        path: &Path,
        rect: Rect,
        make: impl FnOnce() -> IPreviewHandler + Send + 'static,
    ) -> Result<(), HostError> {
        let path = path.to_path_buf();
        self.thread
            .run(ANSWER_WITHIN, move || {
                with_host(parent, |host| host.show_with(owner, make(), &path, rect))
            })
            .unwrap_or(Err(HostError::NotAnswering))
    }
}

thread_local! {
    /// The preview thread's hosts, by the window each sits in.
    static HOSTS: RefCell<HashMap<isize, PreviewHost>> = RefCell::new(HashMap::new());
}

/// Runs `f` on the host for `parent`, making it first; hosts whose window has closed go.
fn with_host<T>(
    parent: isize,
    f: impl FnOnce(&mut PreviewHost) -> Result<T, HostError>,
) -> Result<T, HostError> {
    HOSTS.with(|hosts| {
        let mut hosts = hosts.borrow_mut();
        // SAFETY: IsWindow reads any handle, live or not.
        hosts.retain(|&window, _| unsafe { IsWindow(Some(HWND(window as _))) }.as_bool());
        let host = match hosts.entry(parent) {
            Entry::Occupied(found) => found.into_mut(),
            Entry::Vacant(free) => {
                free.insert(PreviewHost::new(parent).map_err(HostError::Failed)?)
            }
        };
        f(host)
    })
}

/// One window's handler and the child window it draws in.
struct PreviewHost {
    container: HWND,
    shown: Option<Shown>,
}

struct Shown {
    handler: IPreviewHandler,
    path: PathBuf,
    /// The panel it shows for: a panel's late hide leaves a newer panel's handler alone.
    owner: u32,
    /// Its window has been seen in ours: some handlers make it a moment after DoPreview.
    had_window: bool,
}

const CLASS: PCWSTR = w!("FILES_PREVIEW_HOST");

impl PreviewHost {
    fn new(parent: isize) -> io::Result<PreviewHost> {
        register_class()?;
        let container = make_window(
            WINDOW_STYLE(WS_CHILD.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0),
            Some(HWND(parent as _)),
        )?;
        Ok(PreviewHost {
            container,
            shown: None,
        })
    }

    fn show(&mut self, owner: u32, clsid: &str, path: &Path, rect: Rect) -> Result<(), HostError> {
        if let Some(shown) = self.shown.as_mut().filter(|shown| shown.path == path) {
            shown.owner = owner;
            return self.place(rect);
        }
        self.unload();
        // SAFETY: a NUL-terminated string the call only reads.
        let clsid = unsafe { CLSIDFromString(&HSTRING::from(clsid)) }
            .map_err(|e| HostError::Failed(e.into()))?;
        // SAFETY: COM is entered on this thread; Windows starts the handler in its own
        // process, so it can't take this one down.
        let handler: IPreviewHandler =
            unsafe { CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER) }.map_err(classify)?;
        self.show_with(owner, handler, path, rect)
    }

    fn show_with(
        &mut self,
        owner: u32,
        handler: IPreviewHandler,
        path: &Path,
        rect: Rect,
    ) -> Result<(), HostError> {
        self.unload();
        initialize(&handler, path)?;
        self.position(rect, false);
        let inside = inside(rect);
        // SAFETY: our window lives as long as this host, and `inside` outlives the calls.
        let previewed = unsafe {
            handler
                .SetWindow(self.container, &raw const inside)
                .and_then(|()| handler.DoPreview())
        };
        if let Err(e) = previewed {
            // SAFETY: a handler that is still there frees what it took; one gone fails.
            unsafe {
                let _ = handler.Unload();
            }
            return Err(classify(e));
        }
        self.position(rect, true);
        let had_window = self.has_child();
        self.shown = Some(Shown {
            handler,
            path: path.to_path_buf(),
            owner,
            had_window,
        });
        Ok(())
    }

    fn place(&mut self, rect: Rect) -> Result<(), HostError> {
        let Some(shown) = &self.shown else {
            return Ok(());
        };
        self.position(rect, true);
        let inside = inside(rect);
        // SAFETY: `inside` outlives the call.
        unsafe { shown.handler.SetRect(&raw const inside) }.map_err(classify)
    }

    /// When the handler's process ends, Windows destroys the window it made in ours: a
    /// window seen there and gone now means it stopped.
    fn check(&mut self) -> Result<bool, HostError> {
        let has_child = self.has_child();
        let Some(shown) = &mut self.shown else {
            return Ok(false);
        };
        if has_child {
            shown.had_window = true;
            return Ok(true);
        }
        if shown.had_window {
            return Err(HostError::Stopped);
        }
        Ok(true)
    }

    fn has_child(&self) -> bool {
        // SAFETY: reads our own window's first child.
        unsafe { GetWindow(self.container, GW_CHILD) }.is_ok_and(|child| !child.is_invalid())
    }

    /// Moves our window over `rect`, shown or hidden; an empty rect hides it.
    fn position(&self, rect: Rect, visible: bool) {
        let visible = visible && rect.width() > 0 && rect.height() > 0;
        let flags = SWP_NOACTIVATE
            | if visible {
                SWP_SHOWWINDOW
            } else {
                SWP_HIDEWINDOW
            };
        let (width, height) = (rect.width().max(0), rect.height().max(0));
        // SAFETY: positions our own child window.
        unsafe {
            let _ = SetWindowPos(
                self.container,
                Some(HWND_TOP),
                rect.left,
                rect.top,
                width,
                height,
                flags,
            );
        }
    }

    fn unload(&mut self) {
        if let Some(shown) = self.shown.take() {
            // SAFETY: a handler whose process has gone fails this call, which is fine.
            unsafe {
                let _ = shown.handler.Unload();
            }
        }
        let nowhere = Rect {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        self.position(nowhere, false);
    }
}

impl Drop for PreviewHost {
    fn drop(&mut self) {
        self.unload();
        // SAFETY: our own window, made on this thread; one Windows destroyed with its
        // parent fails this call, which is fine.
        unsafe {
            let _ = DestroyWindow(self.container);
        }
    }
}

/// The handler's area inside our window.
fn inside(rect: Rect) -> RECT {
    RECT {
        left: 0,
        top: 0,
        right: rect.width().max(0),
        bottom: rect.height().max(0),
    }
}

/// Hands the handler the file: as a stream when it takes one (Explorer's way, which
/// needs no path in the handler's sandbox), else by path, else as a shell item.
fn initialize(handler: &IPreviewHandler, path: &Path) -> Result<(), HostError> {
    let wide = HSTRING::from(path.as_os_str());
    let mode = STGM_READ.0;
    if let Some(with_stream) = takes::<IInitializeWithStream>(handler)? {
        // SAFETY: opens the file to read; others may still write, rename or delete it.
        let stream: IStream = unsafe {
            SHCreateStreamOnFileEx(&wide, (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None)
        }
        .map_err(|e| HostError::Failed(e.into()))?;
        // SAFETY: a live stream the handler keeps a reference to.
        return unsafe { with_stream.Initialize(&stream, mode) }.map_err(classify);
    }
    if let Some(with_file) = takes::<IInitializeWithFile>(handler)? {
        // SAFETY: a NUL-terminated path the call only reads.
        return unsafe { with_file.Initialize(&wide, mode) }.map_err(classify);
    }
    if let Some(with_item) = takes::<IInitializeWithItem>(handler)? {
        // SAFETY: as above.
        let item: IShellItem = unsafe { SHCreateItemFromParsingName(&wide, None) }
            .map_err(|e| HostError::Failed(e.into()))?;
        // SAFETY: a live item the handler keeps a reference to.
        return unsafe { with_item.Initialize(&item, mode) }.map_err(classify);
    }
    Err(HostError::Failed(io::Error::other(
        "The preview handler takes no file.",
    )))
}

/// The handler's interface `T`; None when it has none. Asking a handler whose process has
/// gone fails as Stopped.
fn takes<T: Interface>(handler: &IPreviewHandler) -> Result<Option<T>, HostError> {
    match handler.cast::<T>() {
        Ok(found) => Ok(Some(found)),
        Err(e) if is_gone(e.code()) => Err(HostError::Stopped),
        Err(_) => Ok(None),
    }
}

/// A failed call into the handler: Stopped when its process has gone.
fn classify(e: windows::core::Error) -> HostError {
    if is_gone(e.code()) {
        HostError::Stopped
    } else {
        HostError::Failed(e.into())
    }
}

/// What a call into another process fails with once that process has ended.
fn is_gone(code: HRESULT) -> bool {
    // RPC_S_SERVER_UNAVAILABLE, RPC_S_CALL_FAILED and RPC_S_CALL_FAILED_DNE.
    let rpc = [1722, 1726, 1727].map(|e| WIN32_ERROR(e).to_hresult());
    [
        RPC_E_DISCONNECTED,
        RPC_E_SERVER_DIED,
        RPC_E_SERVER_DIED_DNE,
        CO_E_SERVER_EXEC_FAILURE,
        CO_E_OBJNOTCONNECTED,
    ]
    .contains(&code)
        || rpc.contains(&code)
}

fn register_class() -> io::Result<()> {
    // SAFETY: registers a class whose procedure is `host_proc`; registering it again
    // fails with ERROR_CLASS_ALREADY_EXISTS, which is fine.
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(u32::MAX),
            lpfnWndProc: Some(host_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&raw const class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

/// One of our windows: hidden until placed, and telling no parent it was made (a parent
/// on another thread would have to answer before this thread could go on).
fn make_window(style: WINDOW_STYLE, parent: Option<HWND>) -> io::Result<HWND> {
    // SAFETY: the class is registered; a parent, when given, is a live window.
    let made = unsafe {
        CreateWindowExW(
            WS_EX_NOPARENTNOTIFY,
            CLASS,
            w!(""),
            style,
            0,
            0,
            0,
            0,
            parent,
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )
    };
    Ok(made?)
}

unsafe extern "system" fn host_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: the arguments are the ones Windows passed.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

type Job = Box<dyn FnOnce() + Send>;

/// A thread in a single-threaded apartment that sleeps on its messages and runs jobs in
/// turn between them.
struct HostThread {
    jobs: Sender<Job>,
    thread_id: u32,
}

impl HostThread {
    fn start() -> io::Result<HostThread> {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let (ready, started) = mpsc::channel();
        std::thread::Builder::new()
            .name("preview-host".into())
            .spawn(move || {
                let _com = crate::ComApartment::enter();
                let mut message = MSG::default();
                // SAFETY: makes this thread's message queue, so a posted wake-up reaches it.
                unsafe {
                    let _ = PeekMessageW(&raw mut message, None, 0, 0, PM_NOREMOVE);
                }
                // SAFETY: no arguments.
                let _ = ready.send(unsafe { GetCurrentThreadId() });
                serve(&inbox);
            })?;
        let thread_id = started
            .recv()
            .map_err(|_| io::Error::other("the preview thread didn't start"))?;
        Ok(HostThread { jobs, thread_id })
    }

    fn spawn(&self, job: impl FnOnce() + Send + 'static) {
        // The thread holds the receiver until it ends, after this sender drops.
        let _ = self.jobs.send(Box::new(job));
        // SAFETY: a message with no window and no data, to wake GetMessageW. One a call's
        // own message loop takes is no loss: the loop checks for jobs before it sleeps.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_NULL, WPARAM(0), LPARAM(0));
        }
    }

    /// Runs `job` on the thread and waits up to `within` for its answer.
    fn run<T: Send + 'static>(
        &self,
        within: Duration,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let (answer, answered) = mpsc::channel();
        self.spawn(move || {
            let _ = answer.send(job());
        });
        answered.recv_timeout(within).ok()
    }
}

impl Drop for HostThread {
    fn drop(&mut self) {
        // SAFETY: asks the thread's loop to end.
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
        }
    }
}

fn serve(inbox: &Receiver<Job>) {
    let mut message = MSG::default();
    loop {
        // Jobs first: one sent while a handler's call was out runs now.
        while let Ok(job) = inbox.try_recv() {
            // A job that panics loses its answer (the caller hears no answer), not the thread.
            let _ = catch_unwind(AssertUnwindSafe(job));
        }
        // SAFETY: `message` is a valid MSG to fill.
        let got = unsafe { GetMessageW(&raw mut message, None, 0, 0) };
        // 0 is WM_QUIT, -1 an error.
        if got.0 <= 0 {
            HOSTS.with(|hosts| hosts.borrow_mut().clear());
            return;
        }
        // SAFETY: just filled by GetMessageW.
        unsafe {
            let _ = TranslateMessage(&raw const message);
            DispatchMessageW(&raw const message);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicIsize, Ordering};

    use windows::Win32::UI::Shell::IPreviewHandler_Impl;
    use windows::Win32::UI::Shell::PropertiesSystem::IInitializeWithFile_Impl;
    use windows::Win32::UI::WindowsAndMessaging::{WS_POPUP, WS_VISIBLE};
    use windows::core::implement;

    use super::*;

    /// A stand-in for a handler in its own process: it draws a child window in the one
    /// Files gives it, or fails as a call into a process that has ended fails.
    #[implement(IPreviewHandler, IInitializeWithFile)]
    struct StandIn {
        dies_in_preview: bool,
        /// The window Files gave, as a raw handle.
        parent: AtomicIsize,
    }

    impl StandIn {
        fn handler(dies_in_preview: bool) -> IPreviewHandler {
            StandIn {
                dies_in_preview,
                parent: AtomicIsize::new(0),
            }
            .into()
        }
    }

    impl IInitializeWithFile_Impl for StandIn_Impl {
        fn Initialize(&self, _path: &PCWSTR, _mode: u32) -> windows::core::Result<()> {
            Ok(())
        }
    }

    impl IPreviewHandler_Impl for StandIn_Impl {
        fn SetWindow(&self, hwnd: HWND, _rect: *const RECT) -> windows::core::Result<()> {
            self.parent.store(hwnd.0 as isize, Ordering::Relaxed);
            Ok(())
        }
        fn SetRect(&self, _rect: *const RECT) -> windows::core::Result<()> {
            Ok(())
        }
        fn DoPreview(&self) -> windows::core::Result<()> {
            if self.dies_in_preview {
                return Err(WIN32_ERROR(1722).to_hresult().into());
            }
            // SAFETY: a plain child of the window Files gave, on this thread.
            unsafe {
                CreateWindowExW(
                    WS_EX_NOPARENTNOTIFY,
                    w!("STATIC"),
                    w!(""),
                    WS_CHILD | WS_VISIBLE,
                    0,
                    0,
                    10,
                    10,
                    Some(HWND(self.parent.load(Ordering::Relaxed) as _)),
                    None,
                    None,
                    None,
                )
            }?;
            Ok(())
        }
        fn Unload(&self) -> windows::core::Result<()> {
            Ok(())
        }
        fn SetFocus(&self) -> windows::core::Result<()> {
            Ok(())
        }
        fn QueryFocus(&self) -> windows::core::Result<HWND> {
            Ok(HWND::default())
        }
        fn TranslateAccelerator(&self, _msg: *const MSG) -> windows::core::Result<()> {
            Ok(())
        }
    }

    const WAIT: Duration = Duration::from_secs(10);

    /// A hidden top-level window on the preview thread, standing in for Files' window.
    fn test_parent(hosting: &PreviewHosting) -> isize {
        hosting
            .thread
            .run(WAIT, || {
                register_class().unwrap();
                make_window(WS_POPUP, None).unwrap().0 as isize
            })
            .unwrap()
    }

    /// What a handler's process ending does to the window it drew in ours.
    fn end_handler_process(hosting: &PreviewHosting, parent: isize) {
        hosting
            .thread
            .run(WAIT, move || {
                HOSTS.with(|hosts| {
                    let hosts = hosts.borrow();
                    let container = hosts[&parent].container;
                    // SAFETY: the stand-in's window, made on this thread.
                    unsafe {
                        let child = GetWindow(container, GW_CHILD).unwrap();
                        DestroyWindow(child).unwrap();
                    }
                });
            })
            .unwrap();
    }

    #[test]
    fn crashing_handler_does_not_crash_files() {
        let hosting = PreviewHosting::start().unwrap();
        let parent = test_parent(&hosting);
        let rect = Rect {
            left: 0,
            top: 0,
            right: 200,
            bottom: 100,
        };
        let file = Path::new(r"C:\files-test\a.xyz");

        // A handler whose process ends while it previews: Files hears that it stopped.
        let shown = hosting.show_handler(parent, 1, file, rect, || StandIn::handler(true));
        assert!(matches!(shown, Err(HostError::Stopped)), "{shown:?}");
        assert!(matches!(hosting.check(parent, 1), Ok(false)));

        // Files carries on: the next handler shows.
        let other = Path::new(r"C:\files-test\b.xyz");
        let shown = hosting.show_handler(parent, 1, other, rect, || StandIn::handler(false));
        assert!(shown.is_ok(), "{shown:?}");
        assert!(matches!(hosting.check(parent, 1), Ok(true)));

        // Its process ends after it showed: its window goes, and Files hears it stopped.
        end_handler_process(&hosting, parent);
        let checked = hosting.check(parent, 1);
        assert!(matches!(checked, Err(HostError::Stopped)), "{checked:?}");

        hosting.hide(parent, 1);
        assert!(matches!(hosting.check(parent, 1), Ok(false)));
    }

    #[test]
    fn a_late_hide_leaves_a_newer_panels_handler() {
        // The panel shows a file, then shows it again from a new mount (React mounts twice
        // in development; a quick change of file does the same) before the first mount's
        // hide lands: that hide leaves the newer mount's handler showing.
        let hosting = PreviewHosting::start().unwrap();
        let parent = test_parent(&hosting);
        let rect = Rect {
            left: 0,
            top: 0,
            right: 200,
            bottom: 100,
        };
        let file = Path::new(r"C:\files-test\a.xyz");
        hosting
            .show_handler(parent, 1, file, rect, || StandIn::handler(false))
            .unwrap();
        // Shown for the newer mount by the plain path, as the app shows it: the same file
        // is only moved, and is the newer mount's now.
        hosting
            .thread
            .run(WAIT, move || {
                with_host(parent, |host| host.show(2, "{unused}", file, rect))
            })
            .unwrap()
            .unwrap();
        hosting.hide(parent, 1);
        assert!(matches!(hosting.check(parent, 2), Ok(true)));
        // The older mount sees nothing of its own.
        assert!(matches!(hosting.check(parent, 1), Ok(false)));

        hosting.hide(parent, 2);
        assert!(matches!(hosting.check(parent, 2), Ok(false)));
    }

    #[test]
    #[ignore = "starts Windows' own font previewer in prevhost.exe; run by hand"]
    fn windows_font_previewer_shows_a_scratch_font() {
        // No registration: the previewer Windows ships, on a copy of a font, inside a
        // window that is never shown.
        let key = r"ttffile\ShellEx\{8895b1c6-b41f-4c1c-a562-0d564250836f}";
        let clsid = crate::hkcr_text(key, "").expect("Windows' font previewer");
        let dir = tempfile::tempdir().unwrap();
        let font = dir.path().join("scratch.ttf");
        std::fs::copy(r"C:\Windows\Fonts\arial.ttf", &font).unwrap();
        let hosting = PreviewHosting::start().unwrap();
        let parent = test_parent(&hosting);
        let rect = Rect {
            left: 0,
            top: 0,
            right: 400,
            bottom: 300,
        };
        hosting.show(parent, 1, &clsid, &font, rect).unwrap();
        let has_window = hosting
            .thread
            .run(WAIT, move || {
                HOSTS.with(|hosts| hosts.borrow()[&parent].has_child())
            })
            .unwrap();
        // Unloaded and let go now, so prevhost.exe can end.
        hosting.hide(parent, 1);
        assert!(matches!(hosting.check(parent, 1), Ok(false)));
        assert!(has_window, "the previewer drew its window in ours");
    }

    #[test]
    fn calls_into_an_ended_process_count_as_stopped() {
        assert!(is_gone(RPC_E_DISCONNECTED));
        assert!(is_gone(WIN32_ERROR(1722).to_hresult()));
        assert!(!is_gone(windows::Win32::Foundation::E_FAIL));
    }
}

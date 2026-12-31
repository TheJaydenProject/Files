//! A Windows preview handler (IPreviewHandler, DESIGN B-26) shown in a child window over
//! a preview panel, as Explorer's preview pane shows one.
//!
//! The handler is made out of process (ACTIVATION, a local server only): Windows runs it
//! in its preview surrogate, prevhost.exe, at low integrity, as it does for Explorer. A
//! handler that crashes takes only that process down; Files sees its calls fail, or its
//! window go, and says it stopped. A handler that hangs is given up on: its window is
//! hidden from the caller's thread, its surrogate ended, and a preview thread that stays
//! stuck replaced (13A fix X12).
//!
//! Everything runs on one thread of its own, in a single-threaded apartment, that sleeps
//! on its window messages: a handler reading the file through the stream Files gave it
//! calls back into this thread, and is answered at once. Each panel has its own window and
//! handler (13A fix X7).

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    CO_E_OBJNOTCONNECTED, CO_E_SERVER_EXEC_FAILURE, ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND,
    LPARAM, LRESULT, RECT, RPC_E_DISCONNECTED, RPC_E_SERVER_DIED, RPC_E_SERVER_DIED_DNE,
    WIN32_ERROR, WPARAM,
};
use windows::Win32::System::Com::{
    CLSCTX, CLSCTX_LOCAL_SERVER, CLSIDFromString, CoCreateInstance, IStream, STGM_READ,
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
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, EnumChildWindows,
    EnumWindows, GA_PARENT, GW_CHILD, GetAncestor, GetMessageW, GetWindow,
    GetWindowThreadProcessId, HWND_TOP, IsWindow, IsWindowVisible, MSG, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, RegisterClassExW, SW_HIDE, SWP_HIDEWINDOW, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetWindowPos, ShowWindowAsync, TranslateMessage, WINDOW_STYLE, WM_NULL, WM_QUIT, WNDCLASSEXW,
    WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_EX_NOPARENTNOTIFY,
};
use windows::core::{BOOL, HRESULT, HSTRING, Interface, PCWSTR, w};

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

/// Where a panel's handler shows: the window it is in and the panel's own number. Two
/// panels in one window each have their own handler (13A fix X7).
pub type Spot = (isize, u32);

/// How a handler is made: in a process of its own only, never inside Files (13A fix X8).
const ACTIVATION: CLSCTX = CLSCTX_LOCAL_SERVER;

/// How long a handler has to show a file, or to move, before Files stops waiting.
const ANSWER_WITHIN: Duration = Duration::from_secs(20);
/// How long a preview thread whose handler's process was ended has to come back.
const RECOVER_WITHIN: Duration = Duration::from_secs(2);
/// A check or a release waits this long at most (Y2): neither may hold a thread the app
/// needs while a handler is slow; a check that can't be answered reads as still shown.
const QUICK_WITHIN: Duration = Duration::from_secs(2);
/// The preview thread busy on one job this long is slow or stuck: checks and releases
/// don't queue behind it (Y2).
const BUSY_LIMIT: Duration = Duration::from_secs(2);
/// The programs a handler's surrogate may be: only these are ever ended (X12, Y1).
const SURROGATES: [&str; 2] = ["prevhost.exe", "dllhost.exe"];

/// Preview handlers over Files' windows' panels, each on the preview thread.
pub struct PreviewHosting {
    /// The preview thread now; a hung handler that leaves it stuck has it replaced (X12).
    thread: Mutex<Arc<HostThread>>,
    /// Each spot's window, readable from any thread, so a hung call can hide it from the
    /// caller's (X12).
    windows: Arc<Mutex<HashMap<Spot, isize>>>,
    /// How long a call may take before it is given up on.
    within: Duration,
}

impl PreviewHosting {
    pub fn start() -> io::Result<PreviewHosting> {
        PreviewHosting::start_with(ANSWER_WITHIN)
    }

    fn start_with(within: Duration) -> io::Result<PreviewHosting> {
        Ok(PreviewHosting {
            thread: Mutex::new(Arc::new(HostThread::start()?)),
            windows: Arc::default(),
            within,
        })
    }

    /// Shows `path` with the handler `clsid` (a "{…}" CLSID) over `rect`, client pixels of
    /// the spot's window, for `owner` (the showing that asks, as it numbers itself); when
    /// that panel shows that file already, only moves it, and it is `owner`'s now.
    pub fn show(
        &self,
        spot: Spot,
        owner: u32,
        clsid: &str,
        path: &Path,
        rect: Rect,
    ) -> Result<(), HostError> {
        let (clsid, path) = (clsid.to_owned(), path.to_path_buf());
        let windows = self.windows.clone();
        let job = move || with_host(spot, &windows, |host| host.show(owner, &clsid, &path, rect));
        self.call(Some(spot), self.within, Recovers::Yes, job)
    }

    /// Hides the spot's handler window, keeping the handler loaded, while one of Files'
    /// dialogs, menus, job cards or notes is over the panel; false shows it again
    /// (13A fix X6).
    pub fn conceal(&self, spot: Spot, hidden: bool) {
        self.spawn(Some(spot), move || {
            HOSTS.with(|hosts| {
                if let Some(host) = hosts.borrow_mut().get_mut(&spot) {
                    host.conceal(hidden);
                }
            });
        });
    }

    /// Unloads the spot's handler when it is `owner`'s (or none shows there).
    pub fn hide(&self, spot: Spot, owner: u32) {
        self.spawn(Some(spot), move || {
            HOSTS.with(|hosts| {
                let mut hosts = hosts.borrow_mut();
                let is_theirs = hosts
                    .get(&spot)
                    .is_some_and(|host| host.shown.as_ref().is_none_or(|s| s.owner == owner));
                if is_theirs {
                    hosts.remove(&spot);
                }
            });
        });
    }

    /// Whether `owner`'s handler shows at the spot: Ok(false) when none of theirs does,
    /// Stopped when its process has ended since it showed. While the preview thread is
    /// slow on another job it isn't asked: the handler reads as still shown (Y2).
    pub fn check(&self, spot: Spot, owner: u32) -> Result<bool, HostError> {
        if self.is_slow() {
            return Ok(true);
        }
        let job = move || {
            HOSTS.with(|hosts| {
                let mut hosts = hosts.borrow_mut();
                match hosts.get_mut(&spot) {
                    Some(host) if host.shown.as_ref().is_some_and(|s| s.owner == owner) => {
                        host.check()
                    }
                    _ => Ok(false),
                }
            })
        };
        match self.call(Some(spot), QUICK_WITHIN.min(self.within), Recovers::No, job) {
            Err(HostError::NotAnswering) => Ok(true),
            answer => answer,
        }
    }

    /// Unloads every handler showing one of `paths`, or something inside one: Files is
    /// about to rename, move, delete or free it, and a handler given the path opens the
    /// file its own way (13A fix X5). Waits a short while so the work starts after; not
    /// at all while the preview thread is slow on another job (Y2).
    pub fn release(&self, paths: &[PathBuf]) {
        let paths = paths.to_vec();
        let job = move || {
            HOSTS.with(|hosts| hosts.borrow_mut().retain(|_, host| !host.shows_any(&paths)));
        };
        if self.is_slow() {
            self.spawn(None, job);
            return;
        }
        let job = move || {
            job();
            Ok(())
        };
        let _ = self.call(None, QUICK_WITHIN.min(self.within), Recovers::No, job);
    }

    /// Unloads every handler, without waiting: the window hid to the tray, on the thread
    /// every window needs (13A fix X5, Y2).
    pub fn release_all(&self) {
        self.spawn(None, || HOSTS.with(|hosts| hosts.borrow_mut().clear()));
    }

    /// Whether the preview thread has been on one job longer than BUSY_LIMIT.
    fn is_slow(&self) -> bool {
        let thread = lock(&self.thread).clone();
        thread.busy_for().is_some_and(|busy| busy > BUSY_LIMIT)
    }

    fn spawn(&self, spot: Option<Spot>, job: impl FnOnce() + Send + 'static) {
        let thread = lock(&self.thread).clone();
        thread.spawn(spot, job);
    }

    /// Runs `job` (the spot's, when it is one spot's) on the preview thread, giving up
    /// after `within`. A call that recovers, giving up, hides the hung spot's window from
    /// this thread, ends the surrogate behind it when that shows nothing outside Files,
    /// and replaces a thread that stays stuck (X12, Y1). A job that panicked is a failure,
    /// not a hang.
    fn call<T: Send + 'static>(
        &self,
        spot: Option<Spot>,
        within: Duration,
        recovers: Recovers,
        job: impl FnOnce() -> Result<T, HostError> + Send + 'static,
    ) -> Result<T, HostError> {
        let thread = lock(&self.thread).clone();
        match thread.run(within, spot, job) {
            Ran::Done(answer) => answer,
            Ran::Lost => Err(HostError::Failed(io::Error::other(
                "The preview thread lost the call.",
            ))),
            Ran::TimedOut => {
                if recovers == Recovers::Yes {
                    self.recover(&thread);
                }
                Err(HostError::NotAnswering)
            }
        }
    }

    fn recover(&self, stuck: &Arc<HostThread>) {
        // A call that waited behind the hang gives up after the thread was replaced:
        // what it would recover is the new thread's (Y1).
        if !Arc::ptr_eq(&lock(&self.thread), stuck) {
            return;
        }
        // Only the spot whose job hangs: other panels' handlers are left alone (Y1). The
        // map is read once and let go before anything else locks it.
        let (hung, containers) = {
            let windows = lock(&self.windows);
            let hung = stuck
                .busy_spot()
                .and_then(|spot| windows.get(&spot).copied());
            (hung, windows.values().copied().collect::<Vec<isize>>())
        };
        if let Some(window) = hung {
            hide_async(window);
            end_surrogate_behind(HWND(window as _), &containers);
        }
        // Back once its call failed: kept. Still stuck: replaced, once however many calls
        // gave up on it; nothing can serve its hosts now, so their windows are hidden, and
        // go when it ends or with their parents.
        if matches!(stuck.run(RECOVER_WITHIN, None, || ()), Ran::Done(())) {
            return;
        }
        let mut thread = lock(&self.thread);
        if Arc::ptr_eq(&thread, stuck)
            && let Ok(fresh) = HostThread::start()
        {
            *thread = Arc::new(fresh);
            for (_, window) in lock(&self.windows).drain() {
                hide_async(window);
            }
        }
    }

    /// `show` with a handler `make` builds on the preview thread, for tests.
    #[cfg(test)]
    fn show_handler(
        &self,
        spot: Spot,
        owner: u32,
        path: &Path,
        rect: Rect,
        make: impl FnOnce() -> IPreviewHandler + Send + 'static,
    ) -> Result<(), HostError> {
        let path = path.to_path_buf();
        let windows = self.windows.clone();
        let job = move || {
            with_host(spot, &windows, |host| {
                host.show_with(owner, make(), &path, rect)
            })
        };
        self.call(Some(spot), self.within, Recovers::Yes, job)
    }

    /// The spot's window, for tests.
    #[cfg(test)]
    fn window_of(&self, spot: Spot) -> Option<isize> {
        lock(&self.windows).get(&spot).copied()
    }
}

/// Whether a call that gives up recovers: only a show's, whose own job hangs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recovers {
    Yes,
    No,
}

/// Hides a window from any thread: posted, so a stuck owner can't hold the caller.
fn hide_async(window: isize) {
    // SAFETY: ShowWindowAsync posts the change; a window that is gone fails it.
    unsafe {
        let _ = ShowWindowAsync(HWND(window as _), SW_HIDE);
    }
}

/// The process that owns `window`; 0 when it is gone.
fn owner_of(window: HWND) -> u32 {
    let mut pid = 0u32;
    // SAFETY: `pid` is written once; a window that is gone leaves it 0.
    unsafe {
        GetWindowThreadProcessId(window, Some(&raw mut pid));
    }
    pid
}

/// Ends the surrogate whose handler drew in `container` (X12), only when it is one of
/// Windows' surrogates, not Files, and every window it shows is inside one of Files'
/// `containers` (Y1): one shared with Explorer's or Outlook's previews, or showing
/// anything of its own, is left to them, its window here hidden and given up.
fn end_surrogate_behind(container: HWND, containers: &[isize]) {
    // SAFETY: reads a window's first child; a window that is gone gives none.
    let Ok(child) = (unsafe { GetWindow(container, GW_CHILD) }) else {
        return;
    };
    let pid = owner_of(child);
    if pid == 0 || pid == std::process::id() || !shows_only_in(pid, containers) {
        return;
    }
    // Its name is read through the handle that ends it: a reused id can't end another.
    let _ = crate::terminate_if_image(pid, &SURROGATES);
}

/// Whether every window of `pid` that a person can see, and every one inside another
/// program's window, sits inside one of `containers`. Its own hidden top-level windows
/// (COM's, its message windows) don't count.
fn shows_only_in(pid: u32, containers: &[isize]) -> bool {
    struct Search<'a> {
        pid: u32,
        containers: &'a [isize],
        is_elsewhere: bool,
    }
    unsafe extern "system" fn each_child(child: HWND, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the Search this enumeration was started with, alive and
        // borrowed by nothing else while it runs.
        let search = unsafe { &mut *(data.0 as *mut Search<'_>) };
        if owner_of(child) == search.pid && !is_inside(child, search.containers) {
            search.is_elsewhere = true;
            return false.into();
        }
        true.into()
    }
    unsafe extern "system" fn each_top(top: HWND, data: LPARAM) -> BOOL {
        // SAFETY: as in each_child.
        let search = unsafe { &mut *(data.0 as *mut Search<'_>) };
        if owner_of(top) == search.pid {
            // SAFETY: reads a window's style; any handle will do.
            if unsafe { IsWindowVisible(top) }.as_bool() {
                search.is_elsewhere = true;
                return false.into();
            }
            // Its own hidden windows, and what they hold, are its own business.
            return true.into();
        }
        // SAFETY: `data` stays valid for the nested enumeration, as above.
        unsafe {
            let _ = EnumChildWindows(Some(top), Some(each_child), data);
        }
        (!search.is_elsewhere).into()
    }
    let mut search = Search {
        pid,
        containers,
        is_elsewhere: false,
    };
    // SAFETY: the callbacks get a pointer to `search`, which outlives the enumeration.
    unsafe {
        let _ = EnumWindows(Some(each_top), LPARAM(&raw mut search as isize));
    }
    !search.is_elsewhere
}

/// Whether one of `window`'s ancestors is one of `containers`.
fn is_inside(window: HWND, containers: &[isize]) -> bool {
    let mut at = window;
    loop {
        // SAFETY: reads a window's parent; the desktop's is none.
        let parent = unsafe { GetAncestor(at, GA_PARENT) };
        if parent.is_invalid() || parent == at {
            return false;
        }
        if containers.contains(&(parent.0 as isize)) {
            return true;
        }
        at = parent;
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

thread_local! {
    /// The preview thread's hosts, by spot.
    static HOSTS: RefCell<HashMap<Spot, PreviewHost>> = RefCell::new(HashMap::new());
}

/// Runs `f` on the spot's host, making it first; hosts whose window has closed go.
fn with_host<T>(
    spot: Spot,
    windows: &Arc<Mutex<HashMap<Spot, isize>>>,
    f: impl FnOnce(&mut PreviewHost) -> Result<T, HostError>,
) -> Result<T, HostError> {
    HOSTS.with(|hosts| {
        let mut hosts = hosts.borrow_mut();
        // SAFETY: IsWindow reads any handle, live or not.
        hosts.retain(|&(window, _), _| unsafe { IsWindow(Some(HWND(window as _))) }.as_bool());
        let host = match hosts.entry(spot) {
            Entry::Occupied(found) => found.into_mut(),
            Entry::Vacant(free) => {
                free.insert(PreviewHost::new(spot, windows.clone()).map_err(HostError::Failed)?)
            }
        };
        f(host)
    })
}

/// One panel's handler and the child window it draws in.
struct PreviewHost {
    spot: Spot,
    windows: Arc<Mutex<HashMap<Spot, isize>>>,
    container: HWND,
    shown: Option<Shown>,
    /// Where it was last placed.
    rect: Option<Rect>,
    /// Hidden while something of Files' is over the panel (X6).
    is_concealed: bool,
}

struct Shown {
    handler: IPreviewHandler,
    path: PathBuf,
    /// The showing it is for: a late hide leaves a newer showing's handler alone.
    owner: u32,
    /// Its window has been seen in ours: some handlers make it a moment after DoPreview.
    had_window: bool,
}

const CLASS: PCWSTR = w!("FILES_PREVIEW_HOST");

impl PreviewHost {
    fn new(spot: Spot, windows: Arc<Mutex<HashMap<Spot, isize>>>) -> io::Result<PreviewHost> {
        register_class()?;
        let container = make_window(
            WINDOW_STYLE(WS_CHILD.0 | WS_CLIPCHILDREN.0 | WS_CLIPSIBLINGS.0),
            Some(HWND(spot.0 as _)),
        )?;
        lock(&windows).insert(spot, container.0 as isize);
        Ok(PreviewHost {
            spot,
            windows,
            container,
            shown: None,
            rect: None,
            is_concealed: false,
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
            unsafe { CoCreateInstance(&clsid, None, ACTIVATION) }.map_err(classify)?;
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
        if self.shown.is_none() {
            return Ok(());
        }
        self.position(rect, true);
        let inside = inside(rect);
        let Some(shown) = &self.shown else {
            return Ok(());
        };
        // SAFETY: `inside` outlives the call.
        unsafe { shown.handler.SetRect(&raw const inside) }.map_err(classify)
    }

    fn conceal(&mut self, hidden: bool) {
        self.is_concealed = hidden;
        if let Some(rect) = self.rect {
            self.position(rect, self.shown.is_some());
        }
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

    /// Whether its file is one of `paths` or inside one.
    fn shows_any(&self, paths: &[PathBuf]) -> bool {
        let Some(shown) = &self.shown else {
            return false;
        };
        let file = shown.path.to_string_lossy().to_lowercase();
        paths.iter().any(|path| {
            let path = path.to_string_lossy().to_lowercase();
            let path = path.trim_end_matches('\\');
            file == path || file.starts_with(&format!("{path}\\"))
        })
    }

    fn has_child(&self) -> bool {
        // SAFETY: reads our own window's first child.
        unsafe { GetWindow(self.container, GW_CHILD) }.is_ok_and(|child| !child.is_invalid())
    }

    /// Moves our window over `rect`, shown or hidden; an empty rect, or something of
    /// Files' over the panel, hides it.
    fn position(&mut self, rect: Rect, visible: bool) {
        self.rect = Some(rect);
        let visible = visible && !self.is_concealed && rect.width() > 0 && rect.height() > 0;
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
        // A replaced thread's host leaves the spot's newer window listed.
        let mut windows = lock(&self.windows);
        if windows.get(&self.spot) == Some(&(self.container.0 as isize)) {
            windows.remove(&self.spot);
        }
        drop(windows);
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

/// The stream a handler reads `path` through. It lets others rename and delete the file
/// while it is open (a test keeps that so; 13A fix X5 found it so).
fn stream_of(path: &Path) -> Result<IStream, HostError> {
    let wide = HSTRING::from(path.as_os_str());
    // SAFETY: opens the file to read; others may still write, rename or delete it.
    unsafe { SHCreateStreamOnFileEx(&wide, (STGM_READ | STGM_SHARE_DENY_NONE).0, 0, false, None) }
        .map_err(|e| HostError::Failed(e.into()))
}

/// Hands the handler the file: as a stream when it takes one (Explorer's way, which
/// needs no path in the handler's sandbox), else by path, else as a shell item.
fn initialize(handler: &IPreviewHandler, path: &Path) -> Result<(), HostError> {
    let wide = HSTRING::from(path.as_os_str());
    let mode = STGM_READ.0;
    if let Some(with_stream) = takes::<IInitializeWithStream>(handler)? {
        let stream = stream_of(path)?;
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

/// What a call's job came to.
enum Ran<T> {
    Done(T),
    TimedOut,
    /// It panicked: its answer was lost, but the thread runs on.
    Lost,
}

/// The job the preview thread runs now: since when, and whose (Y1, Y2).
#[derive(Default)]
struct Busy {
    since: Option<Instant>,
    spot: Option<Spot>,
}

/// Marks the thread free again however its job ends.
struct BusyGuard(Arc<Mutex<Busy>>);

impl Drop for BusyGuard {
    fn drop(&mut self) {
        *lock(&self.0) = Busy::default();
    }
}

/// A thread in a single-threaded apartment that sleeps on its messages and runs jobs in
/// turn between them.
struct HostThread {
    jobs: Sender<Job>,
    thread_id: u32,
    busy: Arc<Mutex<Busy>>,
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
        Ok(HostThread {
            jobs,
            thread_id,
            busy: Arc::default(),
        })
    }

    /// Queues `job` (the spot's, when it is one spot's); while it runs the thread counts
    /// as busy with it.
    fn spawn(&self, spot: Option<Spot>, job: impl FnOnce() + Send + 'static) {
        let busy = self.busy.clone();
        let job = move || {
            *lock(&busy) = Busy {
                since: Some(Instant::now()),
                spot,
            };
            let _free = BusyGuard(busy);
            job();
        };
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
        spot: Option<Spot>,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> Ran<T> {
        let (answer, answered) = mpsc::channel();
        self.spawn(spot, move || {
            let _ = answer.send(job());
        });
        match answered.recv_timeout(within) {
            Ok(answer) => Ran::Done(answer),
            Err(mpsc::RecvTimeoutError::Timeout) => Ran::TimedOut,
            // The job panicked and dropped its sender (serve caught it).
            Err(mpsc::RecvTimeoutError::Disconnected) => Ran::Lost,
        }
    }

    /// How long the thread has been on its current job; None when it is free.
    fn busy_for(&self) -> Option<Duration> {
        lock(&self.busy).since.map(|since| since.elapsed())
    }

    /// The spot whose job the thread runs now.
    fn busy_spot(&self) -> Option<Spot> {
        lock(&self.busy).spot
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

    use windows::Win32::System::Com::{CLSCTX_INPROC_HANDLER, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Shell::IPreviewHandler_Impl;
    use windows::Win32::UI::Shell::PropertiesSystem::IInitializeWithFile_Impl;
    use windows::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetWindowLongPtrW, WS_POPUP, WS_VISIBLE,
    };
    use windows::core::implement;

    use super::*;

    /// A stand-in for a handler in its own process: it draws a child window in the one
    /// Files gives it, fails as a call into a process that has ended fails, or hangs in
    /// SetRect (pumping messages, as COM's own loop does while a call is out) until told.
    #[implement(IPreviewHandler, IInitializeWithFile)]
    struct StandIn {
        dies_in_preview: bool,
        /// The window Files gave, as a raw handle.
        parent: AtomicIsize,
        hangs_in_set_rect: Mutex<Option<Receiver<()>>>,
    }

    impl StandIn {
        fn handler(dies_in_preview: bool) -> IPreviewHandler {
            StandIn {
                dies_in_preview,
                parent: AtomicIsize::new(0),
                hangs_in_set_rect: Mutex::new(None),
            }
            .into()
        }

        /// Hangs in its first SetRect until `release` is dropped.
        fn hanging(release: Receiver<()>) -> IPreviewHandler {
            StandIn {
                dies_in_preview: false,
                parent: AtomicIsize::new(0),
                hangs_in_set_rect: Mutex::new(Some(release)),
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
            let hang = lock(&self.hangs_in_set_rect).take();
            if let Some(release) = hang {
                while matches!(release.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    crate::pump_messages();
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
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
    const RECT: Rect = Rect {
        left: 0,
        top: 0,
        right: 200,
        bottom: 100,
    };

    /// A call's answer, or the test fails.
    fn done<T>(ran: Ran<T>) -> T {
        match ran {
            Ran::Done(answer) => answer,
            Ran::TimedOut => panic!("the preview thread didn't answer"),
            Ran::Lost => panic!("the preview thread lost the call"),
        }
    }

    /// A hidden top-level window on the preview thread, standing in for Files' window.
    fn test_parent(hosting: &PreviewHosting) -> isize {
        done(lock(&hosting.thread).clone().run(WAIT, None, || {
            register_class().unwrap();
            make_window(WS_POPUP, None).unwrap().0 as isize
        }))
    }

    /// A hidden top-level window on a thread of its own that keeps answering, as Files'
    /// window's thread does, whatever becomes of the preview thread.
    fn pumped_parent() -> isize {
        let (made, window) = mpsc::channel();
        std::thread::spawn(move || {
            register_class().unwrap();
            let parent = make_window(WS_POPUP, None).unwrap();
            made.send(parent.0 as isize).unwrap();
            let mut message = MSG::default();
            // SAFETY: a valid MSG to fill; this thread's own messages.
            while unsafe { GetMessageW(&raw mut message, None, 0, 0) }.0 > 0 {
                // SAFETY: just filled by GetMessageW.
                unsafe {
                    DispatchMessageW(&raw const message);
                }
            }
        });
        window.recv().unwrap()
    }

    /// Whether a window's own visible bit is set (its hidden parent aside).
    fn is_shown(window: isize) -> bool {
        // SAFETY: reads a window's style; a window that is gone gives 0.
        let style = unsafe { GetWindowLongPtrW(HWND(window as _), GWL_STYLE) };
        style as u32 & WS_VISIBLE.0 != 0
    }

    /// What a handler's process ending does to the window it drew in ours.
    fn end_handler_process(hosting: &PreviewHosting, spot: Spot) {
        done(lock(&hosting.thread).clone().run(WAIT, None, move || {
            HOSTS.with(|hosts| {
                let hosts = hosts.borrow();
                let container = hosts[&spot].container;
                // SAFETY: the stand-in's window, made on this thread.
                unsafe {
                    let child = GetWindow(container, GW_CHILD).unwrap();
                    DestroyWindow(child).unwrap();
                }
            });
        }));
    }

    /// A stand-in that hangs in its first SetRect until `release` drops, and a thread
    /// that drops it after `after`.
    fn hanging_for(after: Duration) -> IPreviewHandler {
        let (release, hold) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            std::thread::sleep(after);
            drop(release);
        });
        StandIn::hanging(hold)
    }

    const MOVED: Rect = Rect {
        left: 0,
        top: 0,
        right: 300,
        bottom: 100,
    };

    #[test]
    fn a_hung_handler_hides_only_its_own_window() {
        // Y1: the right panel's handler hangs; the left panel's, healthy, is left as it is,
        // shown and still answering once the thread is free again.
        let hosting = PreviewHosting::start_with(Duration::from_millis(800)).unwrap();
        let parent = pumped_parent();
        let (hung, healthy) = ((parent, 1), (parent, 2));
        let (a, b) = (
            Path::new(r"C:\files-test\a.xyz"),
            Path::new(r"C:\files-test\b.xyz"),
        );
        hosting
            .show_handler(healthy, 2, b, RECT, || StandIn::handler(false))
            .unwrap();
        hosting
            .show_handler(hung, 1, a, RECT, || {
                hanging_for(Duration::from_millis(1500))
            })
            .unwrap();
        let (hung_window, healthy_window) = (
            hosting.window_of(hung).unwrap(),
            hosting.window_of(healthy).unwrap(),
        );
        // Moving it calls SetRect, which hangs past the call's limit.
        let gave_up = hosting.show(hung, 1, "{unused}", a, MOVED);
        assert!(
            matches!(gave_up, Err(HostError::NotAnswering)),
            "{gave_up:?}"
        );
        assert!(!is_shown(hung_window), "the hung one is hidden");
        assert!(is_shown(healthy_window), "the healthy one is left shown");
        // The thread came back within its time: kept, and the healthy one answers.
        assert!(matches!(hosting.check(healthy, 2), Ok(true)));
        assert_eq!(hosting.window_of(healthy), Some(healthy_window));
    }

    #[test]
    fn a_call_that_gives_up_after_the_thread_was_replaced_recovers_nothing() {
        // Y1: a call that waited behind the hang gives up after the thread was replaced;
        // the windows now listed are the new thread's, and stay as they are.
        let hosting = PreviewHosting::start_with(Duration::from_millis(800)).unwrap();
        let parent = pumped_parent();
        let a = Path::new(r"C:\files-test\a.xyz");
        let (release, hold) = mpsc::channel::<()>();
        hosting
            .show_handler((parent, 1), 1, a, RECT, move || StandIn::hanging(hold))
            .unwrap();
        let old = lock(&hosting.thread).clone();
        let gave_up = hosting.show((parent, 1), 1, "{unused}", a, MOVED);
        assert!(
            matches!(gave_up, Err(HostError::NotAnswering)),
            "{gave_up:?}"
        );
        assert!(
            !Arc::ptr_eq(&lock(&hosting.thread), &old),
            "the stuck thread is replaced"
        );
        let c = Path::new(r"C:\files-test\c.xyz");
        hosting
            .show_handler((parent, 3), 3, c, RECT, || StandIn::handler(false))
            .unwrap();
        let fresh = hosting.window_of((parent, 3)).unwrap();
        // The late call's recovery, against the old thread: nothing happens.
        hosting.recover(&old);
        assert!(is_shown(fresh));
        assert!(matches!(hosting.check((parent, 3), 3), Ok(true)));
        drop(release);
    }

    #[test]
    fn a_job_that_panics_is_a_failure_not_a_hang() {
        // Y1: its answer is lost at once; nothing waits out the limit or recovers.
        let hosting = PreviewHosting::start_with(Duration::from_secs(5)).unwrap();
        let started = Instant::now();
        let lost: Result<(), HostError> =
            hosting.call(None, Duration::from_secs(5), Recovers::Yes, || {
                panic!("a stand-in panics")
            });
        assert!(matches!(lost, Err(HostError::Failed(_))), "{lost:?}");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn checks_and_releases_dont_wait_behind_a_slow_job() {
        // Y2: while one handler is slow past BUSY_LIMIT, a check reads as still shown, and
        // releases (release_all on the window's own thread above all) return at once.
        let hosting = Arc::new(PreviewHosting::start_with(Duration::from_secs(10)).unwrap());
        let parent = pumped_parent();
        let a = Path::new(r"C:\files-test\a.xyz");
        hosting
            .show_handler((parent, 1), 1, a, RECT, || {
                hanging_for(Duration::from_secs(4))
            })
            .unwrap();
        let slow = hosting.clone();
        let hanging = std::thread::spawn(move || slow.show((parent, 1), 1, "{unused}", a, MOVED));
        std::thread::sleep(BUSY_LIMIT + Duration::from_millis(300));
        let started = Instant::now();
        assert!(matches!(hosting.check((parent, 2), 2), Ok(true)));
        hosting.release(&[PathBuf::from(r"C:\files-test")]);
        hosting.release_all();
        assert!(
            started.elapsed() < Duration::from_millis(300),
            "{:?}",
            started.elapsed()
        );
        assert!(
            hanging.join().unwrap().is_ok(),
            "the slow one finishes in its own time"
        );
    }

    #[test]
    fn a_window_inside_a_container_is_told_from_one_elsewhere() {
        // Y1: a surrogate is Files' own only while its windows sit in Files' containers;
        // one with a window a person can see elsewhere isn't.
        let (made, windows) = mpsc::channel();
        std::thread::spawn(move || {
            register_class().unwrap();
            let parent = make_window(WS_POPUP, None).unwrap();
            let container = make_window(WS_CHILD, Some(parent)).unwrap();
            let inside = make_window(WS_CHILD, Some(container)).unwrap();
            let beside = make_window(WS_CHILD, Some(parent)).unwrap();
            made.send([parent, container, inside, beside].map(|w| w.0 as isize))
                .unwrap();
            let mut message = MSG::default();
            // SAFETY: a valid MSG to fill; this thread's own messages.
            while unsafe { GetMessageW(&raw mut message, None, 0, 0) }.0 > 0 {
                // SAFETY: just filled by GetMessageW.
                unsafe {
                    DispatchMessageW(&raw const message);
                }
            }
        });
        let [_parent, container, inside, beside] = windows.recv().unwrap();
        assert!(is_inside(HWND(inside as _), &[container]));
        assert!(!is_inside(HWND(beside as _), &[container]));
        // A process that shows nothing at all: nothing of it is elsewhere.
        assert!(shows_only_in(u32::MAX - 7, &[container]));
    }

    #[test]
    fn a_handler_whose_process_ended_is_said_to_have_stopped() {
        // X8: what this proves is the error handling for an ended surrogate; isolation is
        // the_handler_is_made_in_its_own_process_only's and the hand-run tests'.
        let hosting = PreviewHosting::start().unwrap();
        let spot = (test_parent(&hosting), 1);
        let file = Path::new(r"C:\files-test\a.xyz");

        // A handler whose process ends while it previews: Files hears that it stopped.
        let shown = hosting.show_handler(spot, 1, file, RECT, || StandIn::handler(true));
        assert!(matches!(shown, Err(HostError::Stopped)), "{shown:?}");
        assert!(matches!(hosting.check(spot, 1), Ok(false)));

        // Files carries on: the next handler shows.
        let other = Path::new(r"C:\files-test\b.xyz");
        let shown = hosting.show_handler(spot, 1, other, RECT, || StandIn::handler(false));
        assert!(shown.is_ok(), "{shown:?}");
        assert!(matches!(hosting.check(spot, 1), Ok(true)));

        // Its process ends after it showed: its window goes, and Files hears it stopped.
        end_handler_process(&hosting, spot);
        let checked = hosting.check(spot, 1);
        assert!(matches!(checked, Err(HostError::Stopped)), "{checked:?}");

        hosting.hide(spot, 1);
        assert!(matches!(hosting.check(spot, 1), Ok(false)));
    }

    #[test]
    fn the_handler_is_made_in_its_own_process_only() {
        // X8 (review A-I6): never inside Files, where a crash would take Files down.
        assert_eq!(ACTIVATION, CLSCTX_LOCAL_SERVER);
        assert_eq!(
            ACTIVATION.0 & (CLSCTX_INPROC_SERVER.0 | CLSCTX_INPROC_HANDLER.0),
            0
        );
    }

    #[test]
    fn a_late_hide_leaves_a_newer_showings_handler() {
        // The panel shows a file, then shows it again from a new mount (React mounts twice
        // in development; a quick change of file does the same) before the first mount's
        // hide lands: that hide leaves the newer mount's handler showing.
        let hosting = PreviewHosting::start().unwrap();
        let spot = (test_parent(&hosting), 1);
        let file = Path::new(r"C:\files-test\a.xyz");
        hosting
            .show_handler(spot, 1, file, RECT, || StandIn::handler(false))
            .unwrap();
        // Shown for the newer mount by the plain path, as the app shows it: the same file
        // is only moved, and is the newer mount's now.
        hosting.show(spot, 2, "{unused}", file, RECT).unwrap();
        hosting.hide(spot, 1);
        assert!(matches!(hosting.check(spot, 2), Ok(true)));
        // The older mount sees nothing of its own.
        assert!(matches!(hosting.check(spot, 1), Ok(false)));

        hosting.hide(spot, 2);
        assert!(matches!(hosting.check(spot, 2), Ok(false)));
    }

    #[test]
    fn two_panels_in_one_window_each_keep_their_own_handler() {
        // X7 (review B6): one window, two panels: neither takes the other's handler.
        let hosting = PreviewHosting::start().unwrap();
        let parent = test_parent(&hosting);
        let (left, right) = ((parent, 1), (parent, 2));
        let (a, b) = (
            Path::new(r"C:\files-test\a.xyz"),
            Path::new(r"C:\files-test\b.xyz"),
        );
        hosting
            .show_handler(left, 1, a, RECT, || StandIn::handler(false))
            .unwrap();
        hosting
            .show_handler(right, 2, b, RECT, || StandIn::handler(false))
            .unwrap();
        assert!(matches!(hosting.check(left, 1), Ok(true)));
        assert!(matches!(hosting.check(right, 2), Ok(true)));
        assert_ne!(hosting.window_of(left), hosting.window_of(right));
        hosting.hide(left, 1);
        assert!(matches!(hosting.check(left, 1), Ok(false)));
        assert!(matches!(hosting.check(right, 2), Ok(true)));
    }

    #[test]
    fn a_handler_steps_aside_and_comes_back_still_loaded() {
        // X6 (review B5): something of Files' over the panel hides the handler's window
        // without unloading it; gone again, the window shows again.
        let hosting = PreviewHosting::start().unwrap();
        let spot = (test_parent(&hosting), 1);
        let file = Path::new(r"C:\files-test\a.xyz");
        hosting
            .show_handler(spot, 1, file, RECT, || StandIn::handler(false))
            .unwrap();
        let window = hosting.window_of(spot).unwrap();
        assert!(is_shown(window));
        hosting.conceal(spot, true);
        assert!(matches!(hosting.check(spot, 1), Ok(true)), "still loaded");
        assert!(!is_shown(window));
        hosting.conceal(spot, false);
        assert!(matches!(hosting.check(spot, 1), Ok(true)));
        assert!(is_shown(window));
    }

    #[test]
    fn work_on_the_shown_file_unloads_its_handler_first() {
        // X5 (review B4): a rename, move, delete or Free up space of the file, or of a
        // folder holding it, unloads the handler first; other paths leave it.
        let hosting = PreviewHosting::start().unwrap();
        let spot = (test_parent(&hosting), 1);
        let file = Path::new(r"C:\files-test\docs\a.xyz");
        hosting
            .show_handler(spot, 1, file, RECT, || StandIn::handler(false))
            .unwrap();
        hosting.release(&[PathBuf::from(r"C:\files-test\docs-old")]);
        assert!(matches!(hosting.check(spot, 1), Ok(true)));
        hosting.release(&[PathBuf::from(r"C:\FILES-TEST\Docs\")]);
        assert!(matches!(hosting.check(spot, 1), Ok(false)));
        // Hidden to the tray: every handler goes.
        hosting
            .show_handler(spot, 2, file, RECT, || StandIn::handler(false))
            .unwrap();
        hosting.release_all();
        assert!(matches!(hosting.check(spot, 2), Ok(false)));
    }

    #[test]
    fn a_hung_handler_doesnt_hang_previews() {
        // X12 (review A-I4): a call that never returns is given up on: the handler's window
        // is hidden from the caller's thread, and the next file shows on a fresh thread.
        let hosting = PreviewHosting::start_with(Duration::from_millis(800)).unwrap();
        let spot = (pumped_parent(), 1);
        let file = Path::new(r"C:\files-test\a.xyz");
        let (release, hold) = mpsc::channel::<()>();
        hosting
            .show_handler(spot, 1, file, RECT, move || StandIn::hanging(hold))
            .unwrap();
        let window = hosting.window_of(spot).unwrap();
        assert!(is_shown(window));
        // Moving it calls SetRect, which never returns.
        let moved = Rect { right: 300, ..RECT };
        let hung = hosting.show(spot, 1, "{unused}", file, moved);
        assert!(matches!(hung, Err(HostError::NotAnswering)), "{hung:?}");
        assert!(!is_shown(window), "hidden from the caller's thread");
        let other = Path::new(r"C:\files-test\b.xyz");
        let next = hosting.show_handler(spot, 2, other, RECT, || StandIn::handler(false));
        assert!(next.is_ok(), "{next:?}");
        assert!(matches!(hosting.check(spot, 2), Ok(true)));
        drop(release);
    }

    #[test]
    #[ignore = "starts Windows' own font previewer in prevhost.exe; run by hand"]
    fn windows_font_previewer_shows_a_scratch_font_from_another_process() {
        // No registration: the previewer Windows ships, on a copy of a font, inside a
        // window that is never shown; its window belongs to another process (X8).
        let key = r"ttffile\ShellEx\{8895b1c6-b41f-4c1c-a562-0d564250836f}";
        let clsid = crate::hkcr_text(key, "").expect("Windows' font previewer");
        let dir = tempfile::tempdir().unwrap();
        let font = dir.path().join("scratch.ttf");
        std::fs::copy(r"C:\Windows\Fonts\arial.ttf", &font).unwrap();
        let hosting = PreviewHosting::start().unwrap();
        let spot = (test_parent(&hosting), 1);
        let rect = Rect {
            left: 0,
            top: 0,
            right: 400,
            bottom: 300,
        };
        hosting.show(spot, 1, &clsid, &font, rect).unwrap();
        let owner = handler_process(&hosting, spot);
        // Unloaded and let go now, so prevhost.exe can end.
        hosting.hide(spot, 1);
        assert!(matches!(hosting.check(spot, 1), Ok(false)));
        let owner = owner.expect("the previewer drew its window in ours");
        assert_ne!(owner, std::process::id(), "drawn by another process");
    }

    /// The process that owns the window the spot's handler drew, once it draws one:
    /// a handler makes its window a moment after DoPreview.
    fn handler_process(hosting: &PreviewHosting, spot: Spot) -> Option<u32> {
        let window = hosting.window_of(spot)?;
        for _ in 0..100 {
            // SAFETY: reads a window's first child and its process.
            if let Ok(child) = unsafe { GetWindow(HWND(window as _), GW_CHILD) } {
                let mut pid = 0u32;
                // SAFETY: as above.
                unsafe {
                    GetWindowThreadProcessId(child, Some(&raw mut pid));
                }
                return (pid != 0).then_some(pid);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        None
    }

    #[test]
    #[ignore = "ends the prevhost.exe it started; run by hand, and only when no other runs"]
    fn ending_the_surrogate_says_stopped_and_the_next_file_shows() {
        // X8: the real isolation, end to end: the surrogate showing a font is ended, Files
        // says the handler stopped, and the next file shows in a new surrogate. Only a
        // surrogate this test started is ended: with another running (Explorer's preview
        // pane may share one) it does nothing.
        let others = crate::process_names()
            .unwrap_or_default()
            .iter()
            .any(|name| name.eq_ignore_ascii_case("prevhost.exe"));
        if others {
            eprintln!("a prevhost.exe runs already: not ending one that may be shared");
            return;
        }
        let key = r"ttffile\ShellEx\{8895b1c6-b41f-4c1c-a562-0d564250836f}";
        let clsid = crate::hkcr_text(key, "").expect("Windows' font previewer");
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("one.ttf"), dir.path().join("two.ttf"));
        std::fs::copy(r"C:\Windows\Fonts\arial.ttf", &first).unwrap();
        std::fs::copy(r"C:\Windows\Fonts\arial.ttf", &second).unwrap();
        let hosting = PreviewHosting::start().unwrap();
        let spot = (test_parent(&hosting), 1);
        hosting.show(spot, 1, &clsid, &first, RECT).unwrap();
        let surrogate = handler_process(&hosting, spot).expect("a handler window");
        crate::terminate_process(surrogate).unwrap();
        let mut said = None;
        for _ in 0..50 {
            match hosting.check(spot, 1) {
                Ok(true) => std::thread::sleep(Duration::from_millis(100)),
                other => {
                    said = Some(other);
                    break;
                }
            }
        }
        assert!(matches!(said, Some(Err(HostError::Stopped))), "{said:?}");
        hosting.show(spot, 2, &clsid, &second, RECT).unwrap();
        assert!(
            handler_process(&hosting, spot).is_some(),
            "the next file shows"
        );
        hosting.hide(spot, 2);
        assert!(matches!(hosting.check(spot, 2), Ok(false)));
    }

    #[test]
    fn the_stream_a_handler_reads_holds_no_file() {
        // X5 (review B4): with the previewed file's stream open, as a handler holds it, the
        // file can still be renamed and deleted; the stream still reads what it held.
        let _com = crate::ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("report.docx");
        std::fs::write(&file, b"hello stream").unwrap();
        let stream = stream_of(&file).unwrap();
        let renamed = dir.path().join("renamed.docx");
        std::fs::rename(&file, &renamed).expect("renamed while the handler's stream is open");
        std::fs::remove_file(&renamed).expect("deleted while the handler's stream is open");
        let mut buf = [0u8; 32];
        let mut read = 0u32;
        // SAFETY: `buf` holds 32 bytes; `read` is written once.
        unsafe { stream.Read(buf.as_mut_ptr().cast(), 32, Some(&raw mut read)) }
            .ok()
            .unwrap();
        assert_eq!(&buf[..read as usize], b"hello stream");
    }

    #[test]
    fn calls_into_an_ended_process_count_as_stopped() {
        assert!(is_gone(RPC_E_DISCONNECTED));
        assert!(is_gone(WIN32_ERROR(1722).to_hresult()));
        assert!(!is_gone(windows::Win32::Foundation::E_FAIL));
    }
}

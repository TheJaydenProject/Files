//! Everything 1.4's IPC (voidtools; DESIGN D-26): its window takes a query as WM_COPYDATA
//! and answers a window of ours the same way, so no SDK DLL is needed. Message numbers and
//! structure layouts are those of the SDK's everything_ipc.h.

use std::cell::RefCell;
use std::io;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{
    ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    FindWindowW, HWND_MESSAGE, MSG, MSGFLT_ALLOW, MsgWaitForMultipleObjects, PM_REMOVE,
    PeekMessageW, QS_ALLINPUT, RegisterClassExW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_COPYDATA, WM_USER, WNDCLASSEXW,
};
use windows::core::{PCWSTR, w};

/// Everything's IPC window class.
const EVERYTHING_WINDOW: PCWSTR = w!("EVERYTHING_TASKBAR_NOTIFICATION");
/// `EVERYTHING_WM_IPC`: Everything's own messages.
const EVERYTHING_WM_IPC: u32 = WM_USER;
/// `EVERYTHING_IPC_IS_DB_LOADED`: nonzero once its index is loaded.
const IS_DB_LOADED: usize = 401;
/// `EVERYTHING_IPC_COPYDATA_QUERY2W`: a query in UTF-16.
const COPYDATA_QUERY2W: usize = 18;
/// The `dwData` Everything's answer comes back with: any number of ours.
const REPLY_ID: u32 = 0x4649_4c45;
/// `EVERYTHING_IPC_MATCHCASE` and `EVERYTHING_IPC_REGEX`.
const MATCH_CASE: u32 = 0x1;
const REGEX: u32 = 0x8;
/// `EVERYTHING_IPC_QUERY2_REQUEST_*`: the full path, the size and the modified time, which
/// come in each item's data in this order.
const REQUEST_FULL_PATH: u32 = 0x4;
const REQUEST_SIZE: u32 = 0x10;
const REQUEST_DATE_MODIFIED: u32 = 0x40;
/// `EVERYTHING_IPC_SORT_NAME_ASCENDING`.
const SORT_BY_NAME: u32 = 1;
/// `EVERYTHING_IPC_FOLDER`, in an item's flags.
const ITEM_IS_FOLDER: u32 = 0x1;
/// Our reply window's class.
const REPLY_CLASS: PCWSTR = w!("FILES_EVERYTHING_REPLY");

/// One result: a full path, whether it is a folder, its size and modified time (FILETIME
/// ticks; 0 when Everything doesn't know them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EverythingHit {
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: i64,
}

/// How long Everything may take to take a message: a hung Everything is given up on rather
/// than hanging the search that asked.
const SEND_TIMEOUT_MS: u32 = 2_000;

/// Sends `message` to Everything's `window`, giving up if it is hung or slower than
/// `SEND_TIMEOUT_MS`: its answer, or None. This thread still handles messages sent to it
/// while waiting, as Everything may answer a query before the send returns.
///
/// # Safety
/// `lparam` must point to whatever `message` says, alive until this returns.
unsafe fn send(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> Option<usize> {
    let mut answer = 0usize;
    // SAFETY: the caller keeps what `lparam` points to alive; `answer` outlives the call.
    let sent = unsafe {
        SendMessageTimeoutW(
            window,
            message,
            wparam,
            lparam,
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT_MS,
            Some(&raw mut answer),
        )
    };
    (sent.0 != 0).then_some(answer)
}

/// Whether Everything runs and has loaded its index: None when its window isn't there or
/// it doesn't answer.
pub fn everything_is_loaded() -> Option<bool> {
    // SAFETY: looks a window up by class; Everything answers IS_DB_LOADED with 0 or 1 and
    // reads nothing from the parameters.
    unsafe {
        let window = FindWindowW(EVERYTHING_WINDOW, PCWSTR::null()).ok()?;
        let loaded = send(window, EVERYTHING_WM_IPC, WPARAM(IS_DB_LOADED), LPARAM(0))?;
        Some(loaded != 0)
    }
}

thread_local! {
    /// Everything's answer, as our reply window took it (each query makes its window on
    /// its own thread, so answers don't cross).
    static REPLY: RefCell<Option<Vec<u8>>> = const { RefCell::new(None) };
}

/// Asks Everything for up to `max` paths matching `search`, waiting `timeout` at most for
/// the answer. Fails when Everything isn't running or doesn't answer in time.
pub fn everything_query(
    search: &str,
    match_case: bool,
    regex: bool,
    max: u32,
    timeout: Duration,
) -> io::Result<Vec<EverythingHit>> {
    register_reply_class()?;
    // SAFETY: a message-only window of our class on this thread, destroyed before
    // returning; the query buffer outlives the send that reads it; the reply is copied out
    // by `reply_proc` while this thread pumps its messages below.
    unsafe {
        let everything = FindWindowW(EVERYTHING_WINDOW, PCWSTR::null())
            .map_err(|_| io::Error::new(io::ErrorKind::NotFound, "Everything isn't running"))?;
        let reply_window = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            REPLY_CLASS,
            w!(""),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )?;
        // Run as administrator, Windows drops messages from a less trusted program such as
        // Everything unless the window lets them in; harmless otherwise.
        let _ = ChangeWindowMessageFilterEx(reply_window, WM_COPYDATA, MSGFLT_ALLOW, None);
        REPLY.with(|reply| reply.borrow_mut().take());
        let flags = if match_case { MATCH_CASE } else { 0 } | if regex { REGEX } else { 0 };
        // Everything takes a 32-bit window handle (window handles fit in 32 bits).
        #[expect(
            clippy::cast_possible_truncation,
            reason = "window handles fit in 32 bits, as everything_ipc.h's DWORD says"
        )]
        let reply_to = reply_window.0 as usize as u32;
        let query = query2(reply_to, flags, max, search);
        let data = COPYDATASTRUCT {
            dwData: COPYDATA_QUERY2W,
            cbData: u32::try_from(query.len()).unwrap_or(u32::MAX),
            lpData: query.as_ptr() as *mut _,
        };
        let accepted = send(
            everything,
            WM_COPYDATA,
            WPARAM(reply_window.0 as usize),
            LPARAM(&raw const data as isize),
        );
        let answer = match accepted {
            None => Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Everything didn't answer in time",
            )),
            Some(0) => Err(io::Error::other("Everything didn't take the query")),
            Some(_) => wait_for_reply(timeout),
        };
        let _ = DestroyWindow(reply_window);
        answer.and_then(|bytes| {
            parse_list2(&bytes).ok_or_else(|| io::Error::other("Everything's answer doesn't read"))
        })
    }
}

/// `EVERYTHING_IPC_QUERY2`: seven DWORDs, then the search text in UTF-16 and a NUL.
fn query2(reply_to: u32, flags: u32, max: u32, search: &str) -> Vec<u8> {
    let request = REQUEST_FULL_PATH | REQUEST_SIZE | REQUEST_DATE_MODIFIED;
    let mut out = Vec::new();
    for word in [reply_to, REPLY_ID, flags, 0, max, request, SORT_BY_NAME] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    for unit in search.encode_utf16().chain(std::iter::once(0)) {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// Pumps this thread's messages until the reply window has Everything's answer.
fn wait_for_reply(timeout: Duration) -> io::Result<Vec<u8>> {
    let started = Instant::now();
    loop {
        if let Some(bytes) = REPLY.with(|reply| reply.borrow_mut().take()) {
            return Ok(bytes);
        }
        let left = timeout.saturating_sub(started.elapsed());
        if left.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Everything didn't answer in time",
            ));
        }
        let wait_ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: waits on this thread's message queue only, then dispatches what came,
        // which delivers Everything's sent WM_COPYDATA to `reply_proc`.
        unsafe {
            MsgWaitForMultipleObjects(None, false, wait_ms, QS_ALLINPUT);
            let mut message = MSG::default();
            while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&raw const message);
                DispatchMessageW(&raw const message);
            }
        }
    }
}

fn register_reply_class() -> io::Result<()> {
    // SAFETY: registers a window class whose procedure is `reply_proc`; registering it
    // again fails with ERROR_CLASS_ALREADY_EXISTS, which is fine.
    unsafe {
        let class = WNDCLASSEXW {
            cbSize: u32::try_from(size_of::<WNDCLASSEXW>()).unwrap_or(u32::MAX),
            lpfnWndProc: Some(reply_proc),
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: REPLY_CLASS,
            ..Default::default()
        };
        if RegisterClassExW(&raw const class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

unsafe extern "system" fn reply_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // SAFETY: for WM_COPYDATA, `lparam` points at a COPYDATASTRUCT whose data stays valid
    // for the length of this call, which copies it out before returning.
    unsafe {
        if msg == WM_COPYDATA {
            let data = &*(lparam.0 as *const COPYDATASTRUCT);
            if data.dwData == REPLY_ID as usize && !data.lpData.is_null() {
                let bytes =
                    std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize);
                REPLY.with(|reply| *reply.borrow_mut() = Some(bytes.to_vec()));
                return LRESULT(1);
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }
}

fn dword(bytes: &[u8], at: usize) -> Option<u32> {
    let chunk = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(chunk.try_into().ok()?))
}

fn qword(bytes: &[u8], at: usize) -> Option<u64> {
    let chunk = bytes.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(chunk.try_into().ok()?))
}

/// Reads `EVERYTHING_IPC_LIST2`: five DWORDs (all found, items here, offset, request
/// flags, sort), an item (flags, data offset) for each, and each item's data: the full
/// path (a DWORD length in characters, the characters and a NUL), the size (8 bytes, all
/// ones when unknown) and the modified FILETIME. None when the bytes don't hold that.
fn parse_list2(bytes: &[u8]) -> Option<Vec<EverythingHit>> {
    let count = dword(bytes, 4)? as usize;
    let mut hits = Vec::with_capacity(count.min(100_000));
    for k in 0..count {
        let item = 20 + k * 8;
        let flags = dword(bytes, item)?;
        let mut at = dword(bytes, item + 4)? as usize;
        let length = dword(bytes, at)? as usize;
        at += 4;
        let text = bytes.get(at..at.checked_add(length * 2)?)?;
        let (pairs, _) = text.as_chunks::<2>();
        let units: Vec<u16> = pairs.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
        at += (length + 1) * 2;
        let size = qword(bytes, at)?;
        let modified = qword(bytes, at + 8)?;
        hits.push(EverythingHit {
            path: String::from_utf16_lossy(&units),
            is_dir: flags & ITEM_IS_FOLDER != 0,
            size: if size == u64::MAX { 0 } else { size },
            modified: i64::try_from(modified).unwrap_or(0),
        });
    }
    Some(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A LIST2 answer as Everything writes it, for `items` of (path, is_dir, size, time).
    fn list2(items: &[(&str, bool, u64, u64)]) -> Vec<u8> {
        let header = 20 + items.len() * 8;
        let mut data = Vec::new();
        let mut offsets = Vec::new();
        for (path, _, size, time) in items {
            offsets.push(header + data.len());
            let units: Vec<u16> = path.encode_utf16().collect();
            data.extend_from_slice(&u32::try_from(units.len()).unwrap().to_le_bytes());
            for unit in units.iter().chain(std::iter::once(&0)) {
                data.extend_from_slice(&unit.to_le_bytes());
            }
            data.extend_from_slice(&size.to_le_bytes());
            data.extend_from_slice(&time.to_le_bytes());
        }
        let count = u32::try_from(items.len()).unwrap();
        let mut out = Vec::new();
        for word in [
            count,
            count,
            0,
            REQUEST_FULL_PATH | REQUEST_SIZE | REQUEST_DATE_MODIFIED,
            1,
        ] {
            out.extend_from_slice(&word.to_le_bytes());
        }
        for ((_, is_dir, _, _), offset) in items.iter().zip(&offsets) {
            out.extend_from_slice(&u32::from(*is_dir).to_le_bytes());
            out.extend_from_slice(&u32::try_from(*offset).unwrap().to_le_bytes());
        }
        out.extend_from_slice(&data);
        out
    }

    #[test]
    fn a_list_answer_reads_into_paths_sizes_and_times() {
        let bytes = list2(&[
            (r"C:\Users\u\Reports", true, u64::MAX, 5),
            (r"C:\Users\u\report.txt", false, 1234, 6),
        ]);
        assert_eq!(
            parse_list2(&bytes).unwrap(),
            [
                EverythingHit {
                    path: r"C:\Users\u\Reports".into(),
                    is_dir: true,
                    size: 0,
                    modified: 5
                },
                EverythingHit {
                    path: r"C:\Users\u\report.txt".into(),
                    is_dir: false,
                    size: 1234,
                    modified: 6
                },
            ]
        );
        // Cut short: no answer rather than a wrong one.
        assert_eq!(parse_list2(&bytes[..bytes.len() - 3]), None);
    }

    #[test]
    fn a_query_names_its_reply_window_and_ends_with_a_nul() {
        let query = query2(0x1234, MATCH_CASE, 50, "ab");
        assert_eq!(dword(&query, 0), Some(0x1234));
        assert_eq!(dword(&query, 4), Some(REPLY_ID));
        assert_eq!(dword(&query, 8), Some(MATCH_CASE));
        assert_eq!(dword(&query, 16), Some(50));
        assert_eq!(&query[28..], &[b'a', 0, b'b', 0, 0, 0]);
    }

    /// Needs Everything running with this PC's drives indexed (not on CI).
    #[test]
    #[ignore = "needs Everything running"]
    fn everything_finds_a_new_file() {
        assert_eq!(everything_is_loaded(), Some(true));
        let d = tempfile::tempdir().unwrap();
        let name = format!("files-everything-{}.txt", std::process::id());
        let file = d.path().join(&name);
        std::fs::write(&file, "x").unwrap();
        let started = Instant::now();
        loop {
            let hits = everything_query(&name, false, false, 10, Duration::from_secs(2)).unwrap();
            if hits
                .iter()
                .any(|hit| hit.path.eq_ignore_ascii_case(&file.display().to_string()))
            {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(10), "{hits:?}");
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

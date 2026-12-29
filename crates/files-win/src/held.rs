//! "What is holding this?" (DESIGN §10 "Locked file"): which programs have a file or a
//! folder open. Files ask Restart Manager, which names the program the way Windows' own
//! "file in use" dialog does; folders take a scan of every handle open in the system,
//! since Restart Manager only knows files.

use std::collections::HashMap;
use std::ffi::{OsString, c_void};
use std::fs::OpenOptions;
use std::io;
use std::iter::once;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::{
    CloseHandle, DUPLICATE_SAME_ACCESS, DuplicateHandle, ERROR_MORE_DATA, ERROR_SUCCESS, HANDLE,
    WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_NAME_NORMALIZED, FILE_TYPE_DISK,
    GETFINALPATHNAMEBYHANDLE_FLAGS, GetFileType, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
};
use windows::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources,
    RmStartSession,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_core::{PCWSTR, PWSTR};

/// A program with the item open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    pub pid: u32,
    pub name: String,
}

fn os_error(e: WIN32_ERROR) -> io::Error {
    io::Error::from_raw_os_error(e.0 as i32)
}

/// Ends a Restart Manager session.
struct Session(u32);

impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: the session was started by RmStartSession and is ended once, here.
        unsafe {
            let _ = RmEndSession(self.0);
        }
    }
}

/// The programs holding any of `paths` (files), as Restart Manager names them.
pub fn holders(paths: &[PathBuf]) -> io::Result<Vec<Holder>> {
    let mut handle = 0u32;
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    // SAFETY: `handle` and `key` outlive the call; the key buffer holds
    // CCH_RM_SESSION_KEY characters and the NUL, as RmStartSession requires.
    let started = unsafe { RmStartSession(&mut handle, None, PWSTR(key.as_mut_ptr())) };
    if started != ERROR_SUCCESS {
        return Err(os_error(started));
    }
    let session = Session(handle);
    let names: Vec<Vec<u16>> = paths
        .iter()
        .map(|p| p.as_os_str().encode_wide().chain(once(0)).collect())
        .collect();
    let pointers: Vec<PCWSTR> = names.iter().map(|n| PCWSTR(n.as_ptr())).collect();
    // SAFETY: every pointer is a NUL-terminated name in `names`, alive for the call.
    let registered = unsafe { RmRegisterResources(session.0, Some(&pointers), None, None) };
    if registered != ERROR_SUCCESS {
        return Err(os_error(registered));
    }
    let mut found: Vec<RM_PROCESS_INFO> = Vec::new();
    loop {
        let mut needed = 0u32;
        let mut count = found.len() as u32;
        let mut reasons = 0u32;
        let buffer = (!found.is_empty()).then_some(found.as_mut_ptr());
        // SAFETY: `buffer`, when given, has room for `count` entries; the counts and
        // reasons are written through valid pointers.
        let listed = unsafe { RmGetList(session.0, &mut needed, &mut count, buffer, &mut reasons) };
        if listed == ERROR_SUCCESS {
            found.truncate(count as usize);
            break;
        }
        if listed != ERROR_MORE_DATA {
            return Err(os_error(listed));
        }
        // More programs than room: grow, with a little extra for any that open it meanwhile.
        // SAFETY: RM_PROCESS_INFO is plain data, for which all zeroes is a valid value.
        found.resize(needed as usize + 4, unsafe { std::mem::zeroed() });
    }
    let mut holders: Vec<Holder> = Vec::new();
    for info in &found {
        let pid = info.Process.dwProcessId;
        if holders.iter().any(|h| h.pid == pid) {
            continue;
        }
        let name = [&info.strAppName[..], &info.strServiceShortName[..]]
            .into_iter()
            .map(text)
            .find(|n| !n.is_empty())
            .or_else(|| program_of(pid))
            .unwrap_or_else(|| format!("Process {pid}"));
        holders.push(Holder { pid, name });
    }
    Ok(holders)
}

/// The text before the first NUL.
fn text(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// Closes a handle this process owns.
struct Owned(HANDLE);

impl Owned {
    /// Gives the handle up to whoever closes it next.
    fn into_raw(self) -> usize {
        let raw = self.0.0 as usize;
        std::mem::forget(self);
        raw
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is this process's and is closed once, here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn open_process(pid: u32) -> Option<Owned> {
    // SAFETY: OpenProcess takes plain values; a refusal (another user's or an elevated
    // program) is an error, not undefined behaviour.
    unsafe {
        OpenProcess(
            PROCESS_DUP_HANDLE | PROCESS_QUERY_LIMITED_INFORMATION,
            false,
            pid,
        )
    }
    .ok()
    .map(Owned)
}

/// The program file's name ("ping.exe") of `process`.
fn program_name(process: &Owned) -> Option<String> {
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: `buffer` holds `length` characters; the process handle has
    // PROCESS_QUERY_LIMITED_INFORMATION.
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    let path = PathBuf::from(OsString::from_wide(&buffer[..length as usize]));
    Some(path.file_name()?.to_string_lossy().into_owned())
}

fn program_of(pid: u32) -> Option<String> {
    program_name(&open_process(pid)?)
}

/// `\\?\C:\x` and `\\?\UNC\server\share` as GetFinalPathNameByHandleW gives them.
fn final_path(handle: HANDLE) -> Option<String> {
    let mut buffer = vec![0u16; 512];
    loop {
        // SAFETY: `buffer` holds its length in characters; the handle is open.
        let length = unsafe {
            GetFinalPathNameByHandleW(
                handle,
                &mut buffer,
                GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0),
            )
        } as usize;
        if length == 0 {
            return None;
        }
        if length < buffer.len() {
            return Some(String::from_utf16_lossy(&buffer[..length]));
        }
        buffer.resize(length + 1, 0);
    }
}

/// SYSTEM_HANDLE_TABLE_ENTRY_INFO_EX: one open handle anywhere in the system.
#[repr(C)]
#[derive(Clone, Copy)]
struct HandleEntry {
    object: *mut c_void,
    process: usize,
    handle: usize,
    granted_access: u32,
    creator_back_trace_index: u16,
    object_type: u16,
    attributes: u32,
    reserved: u32,
}

/// SystemExtendedHandleInformation: every handle, with its process and object type.
const SYSTEM_EXTENDED_HANDLE_INFORMATION: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(64);
/// STATUS_INFO_LENGTH_MISMATCH: the handle table outgrew the buffer.
const INFO_LENGTH_MISMATCH: i32 = 0xC000_0004_u32 as i32;
/// The header before the entries: the count and a reserved word.
const TABLE_HEADER: usize = 2;

/// Every handle open in the system.
fn handle_table() -> io::Result<Vec<HandleEntry>> {
    // Words, not bytes, so the entries are aligned.
    let mut buffer: Vec<usize> = vec![0; 1 << 17];
    loop {
        let bytes = buffer.len() * size_of::<usize>();
        let mut needed = 0u32;
        // SAFETY: `buffer` holds `bytes` bytes and outlives the call.
        let status = unsafe {
            NtQuerySystemInformation(
                SYSTEM_EXTENDED_HANDLE_INFORMATION,
                buffer.as_mut_ptr().cast(),
                bytes as u32,
                &mut needed,
            )
        };
        if status.0 == INFO_LENGTH_MISMATCH {
            // Handles open all the time: ask for room beyond what was needed a moment ago.
            let words = (needed as usize).max(bytes * 2) / size_of::<usize>();
            buffer.resize(words + words / 4, 0);
            continue;
        }
        if status.0 < 0 {
            return Err(io::Error::other(format!(
                "the handle table couldn't be read (0x{:08X})",
                status.0
            )));
        }
        let count = buffer[0];
        let room = (buffer.len() - TABLE_HEADER) * size_of::<usize>() / size_of::<HandleEntry>();
        let entries = buffer[TABLE_HEADER..].as_ptr().cast::<HandleEntry>();
        // SAFETY: the system wrote `count` entries after the header; `room` caps the read
        // at the buffer's end, and the entries' words are aligned.
        let table = unsafe { std::slice::from_raw_parts(entries, count.min(room)) };
        return Ok(table.to_vec());
    }
}

/// Names a borrowed handle on a worker thread, so one that hangs (a pipe another program
/// is blocked reading, whose file object is locked until the read ends) costs only
/// `timeout`, not the scan.
struct Namer {
    send: mpsc::Sender<usize>,
    answers: mpsc::Receiver<Option<String>>,
    timeout: Duration,
}

impl Namer {
    fn new(timeout: Duration) -> Self {
        let (send, handles) = mpsc::channel::<usize>();
        let (answer, answers) = mpsc::channel();
        thread::spawn(move || {
            for raw in handles {
                let handle = Owned(HANDLE(raw as *mut c_void));
                // SAFETY: the handle was duplicated into this process and is open.
                let is_disk = unsafe { GetFileType(handle.0) } == FILE_TYPE_DISK;
                let path = if is_disk { final_path(handle.0) } else { None };
                drop(handle);
                if answer.send(path).is_err() {
                    break;
                }
            }
        });
        Self {
            send,
            answers,
            timeout,
        }
    }

    /// The handle's path when it's a file or folder on a disk; the worker closes it.
    fn path_of(&mut self, handle: Owned) -> Option<String> {
        if self.send.send(handle.into_raw()).is_err() {
            *self = Self::new(self.timeout);
            return None;
        }
        match self.answers.recv_timeout(self.timeout) {
            Ok(path) => path,
            Err(_) => {
                // SIMPLIFICATION: the stuck worker is left behind with its handle, and
                // ends once the call returns. Ceiling: one thread and one handle per hung
                // handle. Upgrade path: CancelSynchronousIo on the worker.
                *self = Self::new(self.timeout);
                None
            }
        }
    }
}

/// `path` is `dir` or inside it, both as GetFinalPathNameByHandleW writes them.
fn is_within(path: &str, dir: &str) -> bool {
    let (path, dir) = (path.to_lowercase(), dir.to_lowercase());
    path == dir
        || path
            .strip_prefix(&dir)
            .is_some_and(|rest| rest.starts_with('\\'))
}

/// The programs holding `dir` or anything inside it, found by a scan of every handle open
/// in the system; a handle that takes longer than `timeout` to name is passed over.
/// Programs this process may not look into (elevated ones, other people's) aren't seen.
pub fn folder_holders(dir: &Path, timeout: Duration) -> io::Result<Vec<Holder>> {
    // This process's own handle to the folder says which entries are files (their object
    // type) and gives the folder's path in the form every other handle's is compared in.
    let ours = OpenOptions::new()
        .access_mode(0)
        .share_mode(7)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0)
        .open(dir)?;
    let our_handle = HANDLE(ours.as_raw_handle());
    let wanted = final_path(our_handle).ok_or_else(io::Error::last_os_error)?;
    let me = std::process::id() as usize;
    let table = handle_table()?;
    let file_type = table
        .iter()
        .find(|e| e.process == me && e.handle == our_handle.0 as usize)
        .map(|e| e.object_type)
        .ok_or_else(|| io::Error::other("this process's own handle isn't in the table"))?;
    let mut namer = Namer::new(timeout);
    let mut processes: HashMap<usize, Option<Owned>> = HashMap::new();
    let mut found: Vec<usize> = Vec::new();
    for entry in table
        .iter()
        .filter(|e| e.object_type == file_type && e.process != me)
    {
        if found.contains(&entry.process) {
            continue;
        }
        let process = processes
            .entry(entry.process)
            .or_insert_with(|| open_process(entry.process as u32));
        let Some(process) = process else { continue };
        let mut copy = HANDLE::default();
        // SAFETY: `process` has PROCESS_DUP_HANDLE; the copy lands in this process, which
        // owns and closes it (through the namer).
        let copied = unsafe {
            DuplicateHandle(
                process.0,
                HANDLE(entry.handle as *mut c_void),
                GetCurrentProcess(),
                &mut copy,
                0,
                false,
                DUPLICATE_SAME_ACCESS,
            )
        };
        if copied.is_err() {
            continue;
        }
        if namer
            .path_of(Owned(copy))
            .is_some_and(|path| is_within(&path, &wanted))
        {
            found.push(entry.process);
        }
    }
    Ok(found
        .into_iter()
        .map(|pid| Holder {
            pid: pid as u32,
            name: processes
                .get(&pid)
                .and_then(|p| p.as_ref())
                .and_then(program_name)
                .unwrap_or_else(|| format!("Process {pid}")),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};
    use std::time::Instant;

    /// A child process that runs for a minute; killed when dropped.
    struct Running(Child);

    impl Drop for Running {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn a_minute_of_ping() -> Command {
        let mut ping = Command::new("ping");
        ping.args(["-n", "60", "127.0.0.1"]);
        ping
    }

    #[test]
    fn names_the_holding_process() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("held.txt");
        // Read sharing only, as Excel opens a workbook: the child's handle stops a delete.
        let out = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .share_mode(1)
            .open(&file)
            .unwrap();
        let child = Running(a_minute_of_ping().stdout(out).spawn().unwrap());
        let found = holders(std::slice::from_ref(&file)).unwrap();
        assert!(
            found
                .iter()
                .any(|h| h.pid == child.0.id() && !h.name.is_empty()),
            "{found:?}"
        );
        // Jobs ask with `\\?\` paths (B-19); the answer is the same.
        let verbatim = PathBuf::from(format!(r"\\?\{}", file.display()));
        let found = holders(&[verbatim]).unwrap();
        assert!(found.iter().any(|h| h.pid == child.0.id()), "{found:?}");
    }

    #[test]
    fn nothing_holds_a_file_no_program_has_open() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("free.txt");
        std::fs::write(&file, "x").unwrap();
        assert_eq!(holders(&[file]).unwrap(), Vec::new());
    }

    #[test]
    fn folder_holder_found_for_a_cwd() {
        let place = tempfile::tempdir().unwrap();
        let child = Running(
            a_minute_of_ping()
                .current_dir(place.path())
                .stdout(Stdio::null())
                .spawn()
                .unwrap(),
        );
        // The child opens its current folder as it starts, a moment after the spawn.
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            let found = folder_holders(place.path(), Duration::from_millis(500)).unwrap();
            if found
                .iter()
                .any(|h| h.pid == child.0.id() && !h.name.is_empty())
            {
                break;
            }
            assert!(Instant::now() < until, "{found:?}");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    #[test]
    fn a_path_is_within_its_folder_and_no_other() {
        assert!(is_within(r"\\?\C:\A\b", r"\\?\c:\a"));
        assert!(is_within(r"\\?\C:\A", r"\\?\C:\a"));
        assert!(!is_within(r"\\?\C:\Ab", r"\\?\C:\A"));
    }
}

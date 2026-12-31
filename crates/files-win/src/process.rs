//! Processes for the elevated helper (DESIGN §7.4): a process's program file and whether
//! it runs elevated, this user's SID, SHA-256, and starting a program through UAC.

use std::ffi::{OsString, c_void};
use std::io;
use std::iter::once;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_INVALID_PARAMETER, HANDLE, HLOCAL, LocalFree, WAIT_OBJECT_0,
};
use windows::Win32::Security::Authorization::ConvertSidToStringSidW;
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::Win32::Security::{
    GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
};
use windows::Win32::Storage::FileSystem::{FILE_FLAGS_AND_ATTRIBUTES, SetFileAttributesW};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::SystemServices::{
    PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY, PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY_0,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, GetProcessId, GetProcessMitigationPolicy,
    GetProcessTimes, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, ProcessRedirectionTrustPolicy,
    QueryFullProcessImageNameW, SetProcessMitigationPolicy, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
    ShellExecuteExW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    GetShellWindow, GetWindowThreadProcessId, SW_HIDE, SW_SHOWNORMAL,
};
use windows_core::{PCWSTR, PWSTR};

/// STILL_ACTIVE: what GetExitCodeProcess says while a process runs.
const STILL_ACTIVE: u32 = 259;

/// Closes a handle this process owns.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle is this process's and is closed once, here.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain(once(0)).collect()
}

/// A program started through the UAC prompt.
pub struct Elevated {
    process: Owned,
    pid: u32,
}

// SAFETY: a process handle is a kernel handle, valid in every thread of this process;
// Elevated only waits on it and reads its exit code, both safe from any thread at once,
// and closes it once, on drop.
unsafe impl Send for Elevated {}
// SAFETY: as above; nothing in Elevated changes after it is made.
unsafe impl Sync for Elevated {}

impl Elevated {
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Its exit code once it has ended; None while it runs.
    pub fn exit_code(&self) -> Option<u32> {
        let mut code = 0u32;
        // SAFETY: the process handle is open, with the access ShellExecuteExW gave it.
        unsafe { GetExitCodeProcess(self.process.0, &mut code) }.ok()?;
        (code != STILL_ACTIVE).then_some(code)
    }

    /// Waits up to `timeout` for it to end: its exit code, or None.
    pub fn wait(&self, timeout: Duration) -> Option<u32> {
        let millis = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX - 1);
        // SAFETY: the process handle is open and waitable.
        let waited = unsafe { WaitForSingleObject(self.process.0, millis) };
        if waited == WAIT_OBJECT_0 {
            self.exit_code()
        } else {
            None
        }
    }
}

fn open_limited(pid: u32) -> io::Result<Owned> {
    // SAFETY: plain values in; a refusal is an error, not undefined behaviour. The limited
    // right is granted even for elevated processes, which the helper is.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }?;
    Ok(Owned(handle))
}

/// The program file `pid` runs, as Windows names it (`C:\…\files.exe`).
/// Ends process `pid` at once: main ends a resident helper that stopped answering.
pub fn terminate_process(pid: u32) -> io::Result<()> {
    // SAFETY: the handle opened here is used for this one call and closed by `Owned`.
    unsafe {
        let process = Owned(OpenProcess(PROCESS_TERMINATE, false, pid)?);
        TerminateProcess(process.0, 1)?;
    }
    Ok(())
}

pub fn image_path(pid: u32) -> io::Result<PathBuf> {
    let process = open_limited(pid)?;
    image_of(process.0)
}

/// The program file of an open process (its handle has the limited query right).
fn image_of(process: HANDLE) -> io::Result<PathBuf> {
    let mut buffer = vec![0u16; 32_768];
    let mut length = buffer.len() as u32;
    // SAFETY: `buffer` holds `length` characters; the handle has the limited query right.
    unsafe {
        QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }?;
    Ok(PathBuf::from(OsString::from_wide(
        &buffer[..length as usize],
    )))
}

/// Ends `pid` only when its program file is named one of `names` (lower case), checked
/// through the same handle that ends it, so a reused process id can't end another
/// program (13A second round, Y1). True when it was ended.
pub fn terminate_if_image(pid: u32, names: &[&str]) -> io::Result<bool> {
    // SAFETY: the handle opened here, with just these rights, is used for the two calls
    // below and closed by `Owned`.
    let process = Owned(unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE,
            false,
            pid,
        )
    }?);
    let image = image_of(process.0)?;
    let name = image
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if !names.contains(&name.as_str()) {
        return Ok(false);
    }
    // SAFETY: the handle is open with the terminate right.
    unsafe { TerminateProcess(process.0, 1) }?;
    Ok(true)
}

#[cfg(test)]
mod terminate_tests {
    #[test]
    fn a_process_is_ended_only_when_its_program_is_named() {
        // Y1: the name is read through the handle that ends it. A ping this test starts
        // (loopback only) stands in for a surrogate.
        let mut ping = std::process::Command::new("ping")
            .args(["-n", "30", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let pid = ping.id();
        assert!(!super::terminate_if_image(pid, &["prevhost.exe", "dllhost.exe"]).unwrap());
        assert!(ping.try_wait().unwrap().is_none(), "left running");
        assert!(super::terminate_if_image(pid, &["ping.exe"]).unwrap());
        assert!(ping.wait().is_ok(), "ended");
    }
}

/// A process's access token, for reading.
fn token_of(process: HANDLE) -> io::Result<Owned> {
    let mut token = HANDLE::default();
    // SAFETY: `process` is open; the token handle is written through a valid pointer.
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }?;
    Ok(Owned(token))
}

/// Whether `pid` runs with an elevated (administrator) token.
pub fn is_elevated(pid: u32) -> io::Result<bool> {
    let process = open_limited(pid)?;
    let token = token_of(process.0)?;
    let mut elevation = TOKEN_ELEVATION::default();
    let mut length = 0u32;
    // SAFETY: `elevation` is the TOKEN_ELEVATION the class asks for, sized exactly.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenElevation,
            Some((&raw mut elevation).cast::<c_void>()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut length,
        )
    }?;
    Ok(elevation.TokenIsElevated != 0)
}

/// The user SID (`S-1-5-21-…`) the process `pid` runs as.
pub fn process_user_sid(pid: u32) -> io::Result<String> {
    let process = open_limited(pid)?;
    sid_of(&token_of(process.0)?)
}

/// This process's user SID (`S-1-5-21-…`).
pub fn user_sid() -> io::Result<String> {
    // SAFETY: the pseudo handle of this process needs no closing.
    sid_of(&token_of(unsafe { GetCurrentProcess() })?)
}

/// The user SID `token` holds.
fn sid_of(token: &Owned) -> io::Result<String> {
    let mut needed = 0u32;
    // SAFETY: a size query: no buffer, the size written through a valid pointer. It
    // "fails" with the size wanted, which is all it is asked for.
    let _ = unsafe { GetTokenInformation(token.0, TokenUser, None, 0, &mut needed) };
    // Words, so the TOKEN_USER at the start is aligned.
    let mut buffer = vec![0usize; (needed as usize).div_ceil(size_of::<usize>())];
    // SAFETY: `buffer` holds at least `needed` bytes and outlives the call.
    unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            Some(buffer.as_mut_ptr().cast()),
            needed,
            &mut needed,
        )
    }?;
    // SAFETY: the system wrote a TOKEN_USER at the start of the aligned buffer.
    let user = unsafe { &*buffer.as_ptr().cast::<TOKEN_USER>() };
    let mut text = PWSTR::null();
    // SAFETY: the SID points into `buffer`, alive here; the string is LocalFree'd below.
    unsafe { ConvertSidToStringSidW(user.User.Sid, &mut text) }?;
    // SAFETY: ConvertSidToStringSidW wrote a NUL-terminated string.
    let sid = unsafe { text.to_string() }.map_err(io::Error::other);
    // SAFETY: the string was allocated by ConvertSidToStringSidW for LocalFree.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(text.0.cast())));
    }
    sid
}

/// SHA-256 of `data`, by Windows' own CNG.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    let mut out = [0u8; 32];
    // SAFETY: the pseudo handle needs no opening; the slices are valid for the call.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
    // SHA-256 is always there (Windows 10 and later): a failure is a broken system.
    assert!(status.0 >= 0, "SHA-256 failed: 0x{:08X}", status.0);
    out
}

/// Sets `path`'s attributes (read-only, hidden, system, archive; 0x80 for none).
pub fn set_attributes(path: &Path, attributes: u32) -> io::Result<()> {
    let name = wide(path.as_os_str());
    // SAFETY: `name` is NUL-terminated and alive for the call.
    unsafe { SetFileAttributesW(PCWSTR(name.as_ptr()), FILE_FLAGS_AND_ATTRIBUTES(attributes)) }?;
    Ok(())
}

/// Makes this process refuse junctions and other redirections a non-administrator made
/// (Windows' redirection trust policy): the elevated helper's guard against a program
/// running as you swapping a folder for a junction while the UAC prompt waits. False on
/// Windows that has no such policy.
pub fn enforce_redirection_trust() -> io::Result<bool> {
    let policy = PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY {
        Anonymous: PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY_0 {
            // EnforceRedirectionTrust, the first bit.
            Flags: 1,
        },
    };
    // SAFETY: `policy` is the structure this policy takes, passed with its size.
    let set = unsafe {
        SetProcessMitigationPolicy(
            ProcessRedirectionTrustPolicy,
            (&raw const policy).cast(),
            size_of::<PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY>(),
        )
    };
    match set {
        Ok(()) => Ok(true),
        // Windows before the policy refuses a policy it doesn't know.
        Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => Ok(false),
        Err(e) => Err(e.into()),
    }
}

/// Whether this process refuses redirections a non-administrator made.
pub fn enforces_redirection_trust() -> io::Result<bool> {
    let mut policy = PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY::default();
    // SAFETY: `policy` is the structure this policy fills, passed with its size; the
    // pseudo handle of this process needs no closing.
    unsafe {
        GetProcessMitigationPolicy(
            GetCurrentProcess(),
            ProcessRedirectionTrustPolicy,
            (&raw mut policy).cast(),
            size_of::<PROCESS_MITIGATION_REDIRECTION_TRUST_POLICY>(),
        )
    }?;
    // SAFETY: every bit pattern of the union is a valid u32.
    Ok(unsafe { policy.Anonymous.Flags } & 1 != 0)
}

/// Whether a program started through UAC shows a window: a program you chose does; the
/// elevated helper, which has none to show, doesn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartWindow {
    Shown,
    Hidden,
}

fn show_command(window: StartWindow) -> i32 {
    match window {
        StartWindow::Shown => SW_SHOWNORMAL.0,
        StartWindow::Hidden => SW_HIDE.0,
    }
}

/// Starts `exe` with `parameters` through the UAC prompt (verb `runas`); returns once the
/// prompt is answered. Refused there: `ERROR_CANCELLED` (1223).
pub fn run_elevated(exe: &Path, parameters: &str, window: StartWindow) -> io::Result<Elevated> {
    let verb = wide("runas".as_ref());
    let file = wide(exe.as_os_str());
    let parameters = wide(parameters.as_ref());
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: PCWSTR(verb.as_ptr()),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        nShow: show_command(window),
        ..Default::default()
    };
    // SAFETY: every string is NUL-terminated and outlives the call; `info` is sized.
    unsafe { ShellExecuteExW(&mut info) }?;
    if info.hProcess.is_invalid() {
        return Err(io::Error::other("Windows started no process"));
    }
    let process = Owned(info.hProcess);
    // SAFETY: the process handle ShellExecuteExW returned is open.
    let pid = unsafe { GetProcessId(process.0) };
    Ok(Elevated { process, pid })
}

/// The program file names of every process running now (`explorer.exe`), as the capture
/// keys' conflict check looks for ShareX.
pub fn process_names() -> io::Result<Vec<String>> {
    // SAFETY: the snapshot handle is closed by Owned; `entry` is a local whose dwSize
    // says its size, as Process32FirstW and Process32NextW need.
    unsafe {
        let snapshot = Owned(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut names = Vec::new();
        let mut more = Process32FirstW(snapshot.0, &raw mut entry).is_ok();
        while more {
            let name = &entry.szExeFile;
            let len = name
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(name.len());
            names.push(String::from_utf16_lossy(&name[..len]));
            more = Process32NextW(snapshot.0, &raw mut entry).is_ok();
        }
        Ok(names)
    }
}

/// The CPU time this process has used, user and kernel, across every core (the capture
/// budgets' CPU share, NFR-9).
pub fn process_cpu_time() -> io::Result<std::time::Duration> {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: the current process's pseudo-handle and four FILETIME locals.
    unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
    }?;
    let ticks = |t: windows::Win32::Foundation::FILETIME| {
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    };
    // FILETIME counts 100-nanosecond units.
    Ok(std::time::Duration::from_nanos(
        (ticks(kernel) + ticks(user)).saturating_mul(100),
    ))
}

/// When the shell's File Explorer (the one drawing the taskbar) started, as a FILETIME
/// (100 ns units since 1601); None when there is none or Windows won't say.
pub fn shell_started() -> Option<u64> {
    // SAFETY: plain queries; the window handle is only asked about, and the process handle
    // opened here is closed by `Owned`.
    unsafe {
        let shell = GetShellWindow();
        if shell.0.is_null() {
            return None;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(shell, Some(&raw mut pid));
        if pid == 0 {
            return None;
        }
        let process = open_limited(pid).ok()?;
        let (mut created, mut exited, mut kernel, mut user) = Default::default();
        GetProcessTimes(
            process.0,
            &raw mut created,
            &raw mut exited,
            &raw mut kernel,
            &raw mut user,
        )
        .ok()?;
        let created: windows::Win32::Foundation::FILETIME = created;
        Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_process_counts_its_cpu_time() {
        let before = process_cpu_time().unwrap();
        // Busy for a while: the count grows by about that much.
        let until = std::time::Instant::now() + std::time::Duration::from_millis(200);
        let mut spin = 0u64;
        while std::time::Instant::now() < until {
            spin = spin.wrapping_add(1);
        }
        assert!(spin > 0);
        let used = process_cpu_time().unwrap() - before;
        assert!(
            used >= std::time::Duration::from_millis(100),
            "about 200 ms of work: {used:?}"
        );
    }

    #[test]
    fn a_program_shows_its_window_and_the_helper_none() {
        assert_eq!(show_command(StartWindow::Shown), SW_SHOWNORMAL.0);
        assert_eq!(show_command(StartWindow::Hidden), SW_HIDE.0);
    }

    #[test]
    fn this_process_runs_its_own_program() {
        let found = image_path(std::process::id()).unwrap();
        let exe = std::env::current_exe().unwrap();
        assert_eq!(
            found.to_string_lossy().to_lowercase(),
            exe.to_string_lossy().to_lowercase()
        );
        // Elevated or not, the token answers.
        is_elevated(std::process::id()).unwrap();
    }

    #[test]
    fn the_user_has_a_sid() {
        assert!(user_sid().unwrap().starts_with("S-1-"));
    }

    #[test]
    fn the_running_programs_include_this_one() {
        let names = process_names().unwrap();
        let exe = std::env::current_exe().unwrap();
        let mine = exe.file_name().unwrap().to_string_lossy().to_lowercase();
        assert!(
            names.iter().any(|name| name.to_lowercase() == mine),
            "{mine} among {} programs",
            names.len()
        );
        assert!(
            names.iter().all(|name| !name.contains('\\')),
            "names, not paths"
        );
    }

    #[test]
    fn a_process_runs_as_its_own_user() {
        let me = user_sid().unwrap();
        assert_eq!(process_user_sid(std::process::id()).unwrap(), me);
        // The System process: not this user, whether or not it may be looked at.
        assert!(process_user_sid(4).map_or(true, |sid| sid != me));
    }

    #[test]
    fn sha256_matches_the_standard_vector() {
        let hex: String = sha256(b"abc").iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn attributes_can_be_set_and_cleared() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("a.txt");
        std::fs::write(&file, "a").unwrap();
        set_attributes(&file, 1).unwrap();
        assert!(std::fs::metadata(&file).unwrap().permissions().readonly());
        set_attributes(&file, 0x80).unwrap();
        assert!(!std::fs::metadata(&file).unwrap().permissions().readonly());
    }
}

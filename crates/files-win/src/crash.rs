//! Minidumps for the crashes a Rust panic hook never sees, such as an access violation
//! (DESIGN 13).

use std::fs::File;
use std::os::windows::io::AsRawHandle;
use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Diagnostics::Debug::{
    EXCEPTION_POINTERS, MINIDUMP_EXCEPTION_INFORMATION, MiniDumpNormal, MiniDumpWriteDump,
    SetUnhandledExceptionFilter,
};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, GetCurrentThreadId,
};

static DUMP_DIR: OnceLock<PathBuf> = OnceLock::new();

/// EXCEPTION_EXECUTE_HANDLER: the process ends here, so Windows Error Reporting never runs.
const END_PROCESS: i32 = 1;

/// From now on, an exception nothing handles writes `<dir>\<local time>.dmp`, then ends the
/// process without Windows Error Reporting's dialog or upload (B-22: nothing leaves the PC).
pub fn write_minidumps_to(dir: PathBuf) {
    let _ = DUMP_DIR.set(dir);
    // SAFETY: `on_crash` has the filter's signature and lives as long as the process.
    unsafe {
        SetUnhandledExceptionFilter(Some(on_crash));
    }
}

/// The dump's name: the local time to the millisecond, as the app names panic reports, so
/// the two kinds sort together.
fn dump_name() -> String {
    // SAFETY: GetLocalTime only fills in the returned value.
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}.{:03}.dmp",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}

// SIMPLIFICATION: in-process dumping can miss stack overflows and heap corruption; the
// upgrade path is an out-of-process dumper (the minidumper crate) hosted by the resident
// helper.
unsafe extern "system" fn on_crash(info: *const EXCEPTION_POINTERS) -> i32 {
    if let Some(dir) = DUMP_DIR.get() {
        let _ = std::fs::create_dir_all(dir);
        if let Ok(file) = File::create(dir.join(dump_name())) {
            // SAFETY: plain reads of this thread's and this process's own ids.
            let (thread, process, process_id) = unsafe {
                (
                    GetCurrentThreadId(),
                    GetCurrentProcess(),
                    GetCurrentProcessId(),
                )
            };
            let exception = MINIDUMP_EXCEPTION_INFORMATION {
                ThreadId: thread,
                ExceptionPointers: info.cast_mut(),
                ClientPointers: false.into(),
            };
            // SAFETY: the handles are this process's own, `file` stays open for the call,
            // and `exception` describes the crash Windows handed this filter.
            unsafe {
                let _ = MiniDumpWriteDump(
                    process,
                    process_id,
                    HANDLE(file.as_raw_handle()),
                    MiniDumpNormal,
                    Some(&raw const exception),
                    None,
                    None,
                );
            }
        }
    }
    END_PROCESS
}

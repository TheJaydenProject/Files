//! Opening a file with its default program, as double-clicking it in Explorer does.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows::core::{PCWSTR, w};

/// SW_SHOWNORMAL, without pulling in the window-messaging bindings for one number.
const SW_SHOWNORMAL: i32 = 1;

/// Runs the file's "open" verb. Shell extensions need COM in single-threaded mode, so
/// the call sets it up on this thread and tears it down after. Never shows an error
/// dialog: a failure comes back as the error instead.
pub fn shell_open(path: &Path) -> io::Result<()> {
    // The plain path, not the \\?\ form: some programs registered for "open" reject it.
    let file: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: no reserved pointer; S_OK and S_FALSE both need a matching CoUninitialize.
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
        lpVerb: w!("open"),
        lpFile: PCWSTR(file.as_ptr()),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    // SAFETY: `info` is fully initialised with its own size, and `file` outlives the call.
    let opened = unsafe { ShellExecuteExW(&mut info) };
    if com.is_ok() {
        // SAFETY: pairs with the successful CoInitializeEx above, on the same thread.
        unsafe { CoUninitialize() };
    }
    opened.map_err(io::Error::from)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn opening_a_missing_file_fails() {
        assert!(shell_open(Path::new(r"C:\does-not-exist-files-test.txt")).is_err());
    }
}

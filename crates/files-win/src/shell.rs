//! Opening a file with its default program, as double-clicking it in Explorer does, or
//! with one picked in Windows' Open with dialog; Windows' property sheet.

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOLDERID_Pictures, KF_FLAG_DEFAULT, OAIF_ALLOW_REGISTRATION, OAIF_EXEC, OPENASINFO,
    SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, SHGetKnownFolderPath,
    SHMultiFileProperties, SHOP_FILEPATH, SHObjectProperties, SHOpenWithDialog, ShellExecuteExW,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::dragdrop::data_object;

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

/// Windows' property sheet for `paths`: one item, or several from one folder. The sheet
/// stays open on its own: call it on a thread with a message loop (the window's).
pub fn show_properties(hwnd: isize, paths: &[PathBuf]) -> io::Result<()> {
    let owner = Some(HWND(hwnd as *mut c_void));
    match paths {
        [] => Ok(()),
        [one] => {
            let path = HSTRING::from(one.as_os_str());
            // SAFETY: shows the sheet for one file-system path; the strings outlive the call.
            let shown = unsafe { SHObjectProperties(owner, SHOP_FILEPATH, &path, PCWSTR::null()) };
            if shown.as_bool() {
                Ok(())
            } else {
                Err(io::Error::other("Windows showed no properties for it."))
            }
        }
        many => {
            let data = data_object(many)?;
            // SAFETY: the shell's own data object for the paths, alive for the call.
            unsafe { SHMultiFileProperties(&data, 0) }?;
            Ok(())
        }
    }
}

/// Windows' Open with dialog for the file at `path`; the program picked opens it. A
/// dialog closed without a pick isn't an error. Modal: call it on the window's thread.
pub fn open_with(hwnd: isize, path: &Path) -> io::Result<()> {
    let file = HSTRING::from(path.as_os_str());
    let info = OPENASINFO {
        pcszFile: PCWSTR(file.as_ptr()),
        pcszClass: PCWSTR::null(),
        oaifInFlags: OAIF_ALLOW_REGISTRATION | OAIF_EXEC,
    };
    // SAFETY: `info` points at `file`, which outlives the call.
    match unsafe { SHOpenWithDialog(Some(HWND(hwnd as *mut c_void)), &raw const info) } {
        Ok(()) => Ok(()),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// The Pictures folder, wherever it is: OneDrive or a moved folder may hold it, so it is
/// asked of Windows' Known Folder list, never built from the home folder (DESIGN A-5).
pub fn pictures_folder() -> io::Result<PathBuf> {
    // SAFETY: SHGetKnownFolderPath hands back a NUL-terminated string Windows allocated,
    // read once here and freed with CoTaskMemFree as it says.
    unsafe {
        let path = SHGetKnownFolderPath(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None)?;
        let text = path.to_string();
        CoTaskMemFree(Some(path.0.cast_const().cast()));
        Ok(PathBuf::from(text.map_err(io::Error::other)?))
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    #[test]
    fn opening_a_missing_file_fails() {
        assert!(shell_open(Path::new(r"C:\does-not-exist-files-test.txt")).is_err());
    }

    #[test]
    fn the_pictures_folder_is_a_full_path() {
        let pictures = pictures_folder().unwrap();
        assert!(pictures.is_absolute(), "{}", pictures.display());
        assert!(
            !pictures.to_string_lossy().starts_with(r"\\?\"),
            "a plain path, as people see it"
        );
    }
}

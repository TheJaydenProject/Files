//! Windows' own folder picker (the "choose" of "Type, drop or choose a folder", DESIGN
//! Part II `captures.fileAway` and `captures.folder`), owned by the window that asked.

use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_CANCELLED, HWND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize,
};
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
    IShellItem, SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::HSTRING;

/// COM in a single-threaded apartment on this thread, as the shell's dialogs need, for
/// as long as this lives.
struct Apartment;

impl Apartment {
    fn new() -> io::Result<Apartment> {
        // SAFETY: a plain call on this thread, paired with CoUninitialize in Drop.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
        Ok(Apartment)
    }
}

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: pairs with the CoInitializeEx in `new`, on the same thread.
        unsafe { CoUninitialize() };
    }
}

/// Asks for a folder with Windows' picker, titled `title` and starting at `start`,
/// modal over the window `owner`: the folder, or None when cancelled. It runs on a
/// thread of its own, which waits for the answer.
pub fn pick_folder(owner: isize, title: &str, start: Option<&Path>) -> io::Result<Option<PathBuf>> {
    let title = HSTRING::from(title);
    let start = start.map(|p| HSTRING::from(p.as_os_str()));
    std::thread::spawn(move || -> io::Result<Option<PathBuf>> {
        let _apartment = Apartment::new()?;
        // SAFETY (whole block): the dialog and items are COM objects made here, used on
        // this thread only; the name the result gives is freed with CoTaskMemFree.
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            let options = dialog.GetOptions()?;
            dialog
                .SetOptions(options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST)?;
            dialog.SetTitle(&title)?;
            if let Some(start) = &start
                && let Ok(folder) = SHCreateItemFromParsingName::<_, _, IShellItem>(start, None)
            {
                let _ = dialog.SetFolder(&folder);
            }
            if let Err(e) = dialog.Show(Some(HWND(owner as *mut _))) {
                return if e.code() == ERROR_CANCELLED.to_hresult() {
                    Ok(None)
                } else {
                    Err(e.into())
                };
            }
            let chosen = dialog.GetResult()?;
            let name = chosen.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0.cast_const().cast()));
            Ok(Some(PathBuf::from(path.map_err(io::Error::other)?)))
        }
    })
    .join()
    .map_err(|_| io::Error::other("The folder picker stopped."))?
}

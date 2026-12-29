//! Sending an item to the Recycle Bin through the shell (DESIGN D-16: `IFileOperation`
//! with `FOFX_RECYCLEONDELETE`). The caller's thread must be in a COM apartment
//! (`ComApartment::enter`).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
use windows::Win32::UI::Shell::{
    COPYENGINE_E_ACCESS_DENIED_SRC, COPYENGINE_E_PATH_NOT_FOUND_SRC,
    COPYENGINE_E_SHARING_VIOLATION_SRC, FILEOPERATION_FLAGS, FOF_ALLOWUNDO, FOF_NOCONFIRMATION,
    FOF_NOCONFIRMMKDIR, FOF_NOERRORUI, FOF_SILENT, FOFX_RECYCLEONDELETE, FileOperation,
    IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem,
    SHCreateItemFromParsingName, SIGDN_FILESYSPATH,
};
use windows::core::{HRESULT, PCWSTR, Ref, implement};

/// The shell's own warning before it deletes an item it can't recycle (shobjidl_core.h).
/// With every other question turned off, this one stays: the shell never deletes for good
/// unasked.
const FOFX_WANTNUKEWARNING: FILEOPERATION_FLAGS = FILEOPERATION_FLAGS(0x0000_4000);

/// An item in the Recycle Bin: where it was, and the `$R` file it became.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinItem {
    pub original: PathBuf,
    pub in_bin: PathBuf,
}

/// Where an item went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recycled {
    Bin(BinItem),
    /// The bin couldn't take it, and the shell's warning was answered yes.
    Deleted,
    /// The bin couldn't take it, and the shell's warning was answered no.
    Kept,
}

/// Sends `path` to the Recycle Bin.
// SIMPLIFICATION: one IFileOperation per item, so a job can pause, cancel and ask between
// items; thousands of items take longer than one batched operation would. Upgrade path:
// batch them and report each item from the sink.
pub fn recycle(path: &Path) -> io::Result<Recycled> {
    // The shell's parsing names don't take the `\\?\` form; the bin takes no path too long
    // to need it, nor a name only that form reaches (the job refuses those first).
    let path = crate::fs::plain(&std::path::absolute(path)?);
    let path_w: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    // SAFETY: `path_w` is NUL-terminated and outlives the call; no bind context.
    let item: IShellItem = unsafe { SHCreateItemFromParsingName(PCWSTR(path_w.as_ptr()), None) }
        .map_err(io::Error::from)?;
    // SAFETY: creates the shell's file operation object on this thread's apartment.
    let operation: IFileOperation =
        unsafe { CoCreateInstance(&FileOperation, None, CLSCTX_ALL) }.map_err(io::Error::from)?;
    let landed = Arc::new(Mutex::new(Landed::default()));
    let sink: IFileOperationProgressSink = Sink {
        landed: Arc::clone(&landed),
    }
    .into();
    // SAFETY: `operation`, `item` and `sink` are live COM objects of this apartment, and
    // the calls are the documented sequence: flags, the item, then perform.
    let performed = unsafe {
        operation
            .SetOperationFlags(
                FOF_ALLOWUNDO
                    | FOFX_RECYCLEONDELETE
                    | FOF_SILENT
                    | FOF_NOCONFIRMATION
                    | FOF_NOERRORUI
                    | FOF_NOCONFIRMMKDIR
                    | FOFX_WANTNUKEWARNING,
            )
            .and_then(|()| operation.DeleteItem(&item, &sink))
            .and_then(|()| operation.PerformOperations())
    };
    performed.map_err(io::Error::from)?;
    let landed = landed.lock().unwrap_or_else(PoisonError::into_inner);
    if landed.result.is_err() {
        return Err(io_error(landed.result));
    }
    // SAFETY: `operation` is live and has performed.
    let aborted = unsafe { operation.GetAnyOperationsAborted() }
        .map_err(io::Error::from)?
        .as_bool();
    if aborted {
        return Ok(Recycled::Kept);
    }
    Ok(match &landed.in_bin {
        Some(in_bin) => Recycled::Bin(BinItem {
            original: path,
            in_bin: in_bin.clone(),
        }),
        None => Recycled::Deleted,
    })
}

/// What the shell said about the item.
#[derive(Default)]
struct Landed {
    result: HRESULT,
    in_bin: Option<PathBuf>,
}

/// Hears where the item went; only the delete callbacks matter.
#[implement(IFileOperationProgressSink)]
struct Sink {
    landed: Arc<Mutex<Landed>>,
}

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn FinishOperations(&self, _hrresult: HRESULT) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreRenameItem(
        &self,
        _dwflags: u32,
        _psiitem: Ref<IShellItem>,
        _psznewname: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostRenameItem(
        &self,
        _dwflags: u32,
        _psiitem: Ref<IShellItem>,
        _psznewname: &PCWSTR,
        _hrrename: HRESULT,
        _psinewlycreated: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreMoveItem(
        &self,
        _dwflags: u32,
        _psiitem: Ref<IShellItem>,
        _psidestinationfolder: Ref<IShellItem>,
        _psznewname: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostMoveItem(
        &self,
        _dwflags: u32,
        _psiitem: Ref<IShellItem>,
        _psidestinationfolder: Ref<IShellItem>,
        _psznewname: &PCWSTR,
        _hrmove: HRESULT,
        _psinewlycreated: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreCopyItem(
        &self,
        _dwflags: u32,
        _psiitem: Ref<IShellItem>,
        _psidestinationfolder: Ref<IShellItem>,
        _psznewname: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostCopyItem(
        &self,
        _dwflags: u32,
        _psiitem: Ref<IShellItem>,
        _psidestinationfolder: Ref<IShellItem>,
        _psznewname: &PCWSTR,
        _hrcopy: HRESULT,
        _psinewlycreated: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PreDeleteItem(&self, _dwflags: u32, _psiitem: Ref<IShellItem>) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostDeleteItem(
        &self,
        _dwflags: u32,
        _psiitem: Ref<IShellItem>,
        hrdelete: HRESULT,
        psinewlycreated: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        let mut landed = self.landed.lock().unwrap_or_else(PoisonError::into_inner);
        landed.result = hrdelete;
        landed.in_bin = psinewlycreated.as_ref().and_then(file_system_path);
        Ok(())
    }

    fn PreNewItem(
        &self,
        _dwflags: u32,
        _psidestinationfolder: Ref<IShellItem>,
        _psznewname: &PCWSTR,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn PostNewItem(
        &self,
        _dwflags: u32,
        _psidestinationfolder: Ref<IShellItem>,
        _psznewname: &PCWSTR,
        _psztemplatename: &PCWSTR,
        _dwfileattributes: u32,
        _hrnew: HRESULT,
        _psinewitem: Ref<IShellItem>,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn UpdateProgress(&self, _iworktotal: u32, _iworksofar: u32) -> windows::core::Result<()> {
        Ok(())
    }

    fn ResetTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn PauseTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn ResumeTimer(&self) -> windows::core::Result<()> {
        Ok(())
    }
}

/// A shell item's path on disk, the `$R` file for an item in the bin.
fn file_system_path(item: &IShellItem) -> Option<PathBuf> {
    // SAFETY: `item` is live; the returned string is ours to free, done below.
    let name = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }.ok()?;
    // SAFETY: GetDisplayName returned a NUL-terminated string.
    let path = unsafe { name.to_string() }.ok();
    // SAFETY: frees the string GetDisplayName allocated with CoTaskMemAlloc, once.
    unsafe { CoTaskMemFree(Some(name.0.cast_const().cast())) };
    path.map(PathBuf::from)
}

/// The shell's copy-engine failures in the Win32 terms IpcError reads (in use, refused,
/// missing); any other failure as it came.
fn io_error(result: HRESULT) -> io::Error {
    match result {
        COPYENGINE_E_SHARING_VIOLATION_SRC => io::Error::from_raw_os_error(32),
        COPYENGINE_E_ACCESS_DENIED_SRC => io::Error::from(io::ErrorKind::PermissionDenied),
        COPYENGINE_E_PATH_NOT_FOUND_SRC => io::Error::from(io::ErrorKind::NotFound),
        other => io::Error::from(windows::core::Error::from(other)),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::ComApartment;

    #[test]
    fn recycled_file_lands_in_the_bin() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("recycle-me.txt");
        fs::write(&file, "bin").unwrap();

        let landed = recycle(&file).unwrap();
        assert!(!file.exists());
        let Recycled::Bin(item) = landed else {
            panic!("not in the bin: {landed:?}");
        };
        assert_eq!(item.original, file);
        assert_eq!(fs::read_to_string(&item.in_bin).unwrap(), "bin");
        take_back(&item);
    }

    #[test]
    fn a_verbatim_path_goes_to_the_bin_too() {
        // Jobs hand over `\\?\` paths (B-19); the shell's parsing names take the plain form.
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("recycle-me-too.txt");
        fs::write(&file, "bin").unwrap();

        let verbatim = PathBuf::from(format!(r"\\?\{}", file.display()));
        let landed = recycle(&verbatim).unwrap();
        assert!(!file.exists());
        let Recycled::Bin(item) = landed else {
            panic!("not in the bin: {landed:?}");
        };
        assert_eq!(item.original, file, "named as the bin names it");
        take_back(&item);
    }

    /// Takes back only what a test put in the bin: the $R file and its $I record.
    fn take_back(item: &BinItem) {
        let name = item
            .in_bin
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let record = item.in_bin.with_file_name(name.replacen("$R", "$I", 1));
        fs::remove_file(&item.in_bin).unwrap();
        fs::remove_file(&record).unwrap();
    }
}

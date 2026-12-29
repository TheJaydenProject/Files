//! Copying one file, and moving within one volume (DESIGN D-16).

use std::any::Any;
use std::ffi::c_void;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

use windows::Win32::Storage::FileSystem::{
    COPY_FILE_NO_BUFFERING, COPYFILE2_CALLBACK_CHUNK_FINISHED, COPYFILE2_EXTENDED_PARAMETERS,
    COPYFILE2_MESSAGE, COPYFILE2_MESSAGE_ACTION, COPYFILE2_PROGRESS_CANCEL,
    COPYFILE2_PROGRESS_CONTINUE, CopyFile2, MOVE_FILE_FLAGS, MOVEFILE_REPLACE_EXISTING,
    MoveFileExW,
};
use windows::core::PCWSTR;

use crate::fs::wide;

/// What a copy's progress callback tells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyControl {
    Continue,
    Cancel,
}

/// Files this big or bigger bypass the file cache (DESIGN D-16), so one huge copy doesn't
/// push everything else out of memory.
const UNBUFFERED_FROM: u64 = 256 * 1024 * 1024;

/// Win32 ERROR_REQUEST_ABORTED: CopyFile2's answer after its callback cancels.
const REQUEST_ABORTED: i32 = 1235;

/// Copies one file with `CopyFile2`, telling `on_progress` (bytes copied, bytes in all)
/// after each chunk. `Cancel` stops the copy and removes `dst`; the error is then
/// `ErrorKind::Interrupted`. An existing `dst` is overwritten.
pub fn copy_file(
    src: &Path,
    dst: &Path,
    on_progress: &mut dyn FnMut(u64, u64) -> CopyControl,
) -> io::Result<()> {
    let size = std::fs::metadata(src)?.len();
    let (src_w, dst_w) = (wide(src)?, wide(dst)?);
    let mut callback = Callback {
        on_progress,
        panic: None,
    };
    let params = COPYFILE2_EXTENDED_PARAMETERS {
        dwSize: size_of::<COPYFILE2_EXTENDED_PARAMETERS>() as u32,
        dwCopyFlags: if size >= UNBUFFERED_FROM {
            COPY_FILE_NO_BUFFERING
        } else {
            Default::default()
        },
        pfCancel: std::ptr::null_mut(),
        pProgressRoutine: Some(progress),
        pvCallbackContext: (&raw mut callback).cast(),
    };
    // SAFETY: both paths are NUL-terminated and outlive the call; so do `params` and the
    // `callback` it points at, which `progress` reads back as that type.
    let copied = unsafe {
        CopyFile2(
            PCWSTR(src_w.as_ptr()),
            PCWSTR(dst_w.as_ptr()),
            Some(&raw const params),
        )
    };
    if let Some(panic) = callback.panic.take() {
        panic::resume_unwind(panic);
    }
    copied.map_err(|e| {
        let e = io::Error::from(e);
        if e.raw_os_error() == Some(REQUEST_ABORTED) {
            io::Error::from(io::ErrorKind::Interrupted)
        } else {
            e
        }
    })
}

struct Callback<'a> {
    on_progress: &'a mut dyn FnMut(u64, u64) -> CopyControl,
    /// A panic in `on_progress`, carried past the FFI boundary and raised again after.
    panic: Option<Box<dyn Any + Send>>,
}

unsafe extern "system" fn progress(
    message: *const COPYFILE2_MESSAGE,
    context: *const c_void,
) -> COPYFILE2_MESSAGE_ACTION {
    // SAFETY: CopyFile2 hands back the context copy_file gave it, a live `Callback` that
    // nothing else touches during the call, and a message valid for this call.
    let (callback, message) =
        unsafe { (&mut *context.cast_mut().cast::<Callback<'_>>(), &*message) };
    if message.Type != COPYFILE2_CALLBACK_CHUNK_FINISHED {
        return COPYFILE2_PROGRESS_CONTINUE;
    }
    // SAFETY: a CHUNK_FINISHED message carries the union's ChunkFinished member.
    let chunk = unsafe { message.Info.ChunkFinished };
    let (done, total) = (chunk.uliTotalBytesTransferred, chunk.uliTotalFileSize);
    match panic::catch_unwind(AssertUnwindSafe(|| (callback.on_progress)(done, total))) {
        Ok(CopyControl::Continue) => COPYFILE2_PROGRESS_CONTINUE,
        Ok(CopyControl::Cancel) => COPYFILE2_PROGRESS_CANCEL,
        Err(panic) => {
            callback.panic = Some(panic);
            COPYFILE2_PROGRESS_CANCEL
        }
    }
}

/// Moves a file or folder within one volume in one step. It never overwrites: an existing
/// `dst` fails with `AlreadyExists`, and another volume with ERROR_NOT_SAME_DEVICE.
pub fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    move_with(src, dst, MOVE_FILE_FLAGS(0))
}

/// Moves a file within one volume onto `dst` in one step, replacing a file already there
/// (the clash answer Replace).
pub fn move_replacing(src: &Path, dst: &Path) -> io::Result<()> {
    move_with(src, dst, MOVEFILE_REPLACE_EXISTING)
}

fn move_with(src: &Path, dst: &Path, flags: MOVE_FILE_FLAGS) -> io::Result<()> {
    let (src_w, dst_w) = (wide(src)?, wide(dst)?);
    // SAFETY: both buffers are NUL-terminated UTF-16 that live until the call returns.
    unsafe { MoveFileExW(PCWSTR(src_w.as_ptr()), PCWSTR(dst_w.as_ptr()), flags) }
        .map_err(io::Error::from)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;

    use super::*;

    const SIZE: usize = 16 * 1024 * 1024;

    #[test]
    fn copy_file_reports_progress_to_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.bin");
        fs::write(&src, vec![7u8; SIZE]).unwrap();
        let dst = dir.path().join("b.bin");
        let mut seen = Vec::new();
        copy_file(&src, &dst, &mut |done, total| {
            seen.push((done, total));
            CopyControl::Continue
        })
        .unwrap();
        assert_eq!(fs::read(&dst).unwrap(), fs::read(&src).unwrap());
        assert_eq!(seen.last(), Some(&(SIZE as u64, SIZE as u64)));
    }

    #[test]
    fn a_cancelled_copy_leaves_no_target() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("a.bin");
        fs::write(&src, vec![7u8; SIZE]).unwrap();
        let dst = dir.path().join("b.bin");
        let e = copy_file(&src, &dst, &mut |_, _| CopyControl::Cancel).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Interrupted);
        assert!(!dst.exists());
    }

    #[test]
    fn move_replacing_puts_a_file_in_place_of_another() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (
            dir.path().join("a.txt"),
            dir.path().join("b.txt"),
            dir.path().join("c.txt"),
        );
        fs::write(&a, "new").unwrap();
        fs::write(&b, "old").unwrap();
        move_replacing(&a, &b).unwrap();
        assert!(!a.exists());
        assert_eq!(fs::read_to_string(&b).unwrap(), "new");
        move_replacing(&b, &c).unwrap();
        assert_eq!(fs::read_to_string(&c).unwrap(), "new");
    }

    #[test]
    fn a_plain_path_moves_the_name_it_names() {
        // Only a `\\?\` path makes "a."; a plain "…\a." would be read as "…\a" (B-19).
        let dir = tempfile::tempdir().unwrap();
        let dotted = std::path::PathBuf::from(format!(r"\\?\{}\a.", dir.path().display()));
        fs::write(&dotted, "dot").unwrap();
        fs::write(dir.path().join("a"), "decoy").unwrap();
        move_path(&dir.path().join("a."), &dir.path().join("moved.txt")).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("moved.txt")).unwrap(),
            "dot"
        );
        assert_eq!(fs::read_to_string(dir.path().join("a")).unwrap(), "decoy");
        assert!(fs::symlink_metadata(&dotted).is_err());
    }

    #[test]
    fn move_path_moves_within_a_volume_and_never_overwrites() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b, c) = (
            dir.path().join("a.txt"),
            dir.path().join("b.txt"),
            dir.path().join("c.txt"),
        );
        fs::write(&a, "a").unwrap();
        fs::write(&c, "c").unwrap();
        move_path(&a, &b).unwrap();
        assert!(!a.exists());
        let e = move_path(&c, &b).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&b).unwrap(), "a");
        assert_eq!(fs::read_to_string(&c).unwrap(), "c");
    }
}

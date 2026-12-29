//! Watching one folder with ReadDirectoryChangesW (DESIGN D-15): the names that were
//! created, removed, changed or renamed in it, as they happen.

use std::io;
use std::mem::offset_of;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::{CloseHandle, ERROR_NOTIFY_ENUM_DIR, HANDLE};
use windows::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED,
    FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE, FILE_NOTIFY_CHANGE_ATTRIBUTES,
    FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_NOTIFY_INFORMATION,
    FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    GetFileInformationByHandle, OPEN_EXISTING, ReadDirectoryChangesW,
};
use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent};
use windows::core::PCWSTR;

use crate::fs::wide;

/// A change in a watched folder; names are relative to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WatchEvent {
    Created(Vec<u16>),
    Removed(Vec<u16>),
    Modified(Vec<u16>),
    Renamed {
        from: Vec<u16>,
        to: Vec<u16>,
    },
    /// More changed than Windows could keep track of: read the whole folder again.
    Overflow,
    /// The watch broke (the folder or its drive went away); nothing more will come.
    Stopped,
}

/// 64 KiB: the most a watch on a network share may ask for.
const BUFFER_BYTES: usize = 64 * 1024;

const FILE_ACTION_ADDED: u32 = 1;
const FILE_ACTION_REMOVED: u32 = 2;
const FILE_ACTION_MODIFIED: u32 = 3;
const FILE_ACTION_RENAMED_OLD_NAME: u32 = 4;
const FILE_ACTION_RENAMED_NEW_NAME: u32 = 5;

fn changes_watched() -> FILE_NOTIFY_CHANGE {
    FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_ATTRIBUTES
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_CREATION
}

/// A kernel handle, closed when the last owner lets go.
struct OwnedHandle(HANDLE);

// SAFETY: a kernel handle may be used and closed from any thread.
unsafe impl Send for OwnedHandle {}
// SAFETY: as above; the calls made through a shared handle are thread-safe.
unsafe impl Sync for OwnedHandle {}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful create call and is closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The folder stays watched while this lives; dropping it ends the watch thread soon
/// after (it may still deliver the event it is handling).
pub struct WatchHandle {
    dir: Arc<OwnedHandle>,
    stop: Arc<AtomicBool>,
    /// The watched folder's identity, when its file system reports one.
    id: Option<FolderId>,
}

/// What tells one folder from another on a machine: its volume and its file index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct FolderId {
    volume: u32,
    index: u64,
}

fn folder_id(handle: HANDLE) -> io::Result<FolderId> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `handle` is open for the call and `info` is a valid place to write.
    unsafe { GetFileInformationByHandle(handle, &mut info) }?;
    Ok(FolderId {
        volume: info.dwVolumeSerialNumber,
        index: (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow),
    })
}

/// The identity of whatever folder `dir_w` (NUL-terminated) names now.
fn path_id(dir_w: &[u16]) -> io::Result<FolderId> {
    // SAFETY: `dir_w` is NUL-terminated UTF-16 that lives until the call returns; only the
    // attributes are asked for, and every kind of sharing is allowed.
    let handle = OwnedHandle(unsafe {
        CreateFileW(
            PCWSTR(dir_w.as_ptr()),
            FILE_READ_ATTRIBUTES.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )
    }?);
    folder_id(handle.0)
}

impl WatchHandle {
    /// Whether `dir` still names the watched folder. The watch follows the folder itself,
    /// so after a rename or a move (deleting to the Recycle Bin is one) it reports the
    /// changes of a folder that is no longer at `dir`. Ok(false) when nothing is at `dir`
    /// or another folder is; an error that says neither leaves the question open.
    pub fn is_still_at(&self, dir: &Path) -> io::Result<bool> {
        match path_id(&wide(dir)?) {
            Ok(now) => Ok(self.id.is_none_or(|id| id == now)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e),
        }
    }
}

impl Drop for WatchHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // SAFETY: this Arc keeps the handle open; cancelling when no read is pending is
        // harmless, and the watch thread cancels a read it starts after seeing `stop`.
        let _ = unsafe { CancelIoEx(self.dir.0, None) };
    }
}

/// Watches `dir` (a verbatim `\\?\` path, not its subfolders) on a thread of its own and
/// calls `on_event` for every change. Fails at once when the folder can't be watched,
/// such as a missing folder or a share whose server doesn't support it.
//
// SIMPLIFICATION: one thread per watched folder, idle in the kernel between changes;
// dozens of open tabs mean dozens of threads. Upgrade path: one I/O completion port
// thread per volume, as DESIGN 6 plans.
pub fn watch_dir(
    dir: &Path,
    on_event: impl Fn(WatchEvent) + Send + 'static,
) -> io::Result<WatchHandle> {
    watch(dir, false, on_event)
}

/// As `watch_dir`, for `dir` and every folder under it; names are relative to `dir`
/// (`a\b\c.txt`). For git's state, which a change anywhere in a work tree can move.
pub fn watch_tree(
    dir: &Path,
    on_event: impl Fn(WatchEvent) + Send + 'static,
) -> io::Result<WatchHandle> {
    watch(dir, true, on_event)
}

fn watch(
    dir: &Path,
    subtree: bool,
    on_event: impl Fn(WatchEvent) + Send + 'static,
) -> io::Result<WatchHandle> {
    let dir_w = wide(dir)?;
    // SAFETY: `dir_w` is NUL-terminated UTF-16 that lives until the call returns; no
    // security attributes or template handle are passed.
    let handle = Arc::new(OwnedHandle(unsafe {
        CreateFileW(
            PCWSTR(dir_w.as_ptr()),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED,
            None,
        )
    }?));
    // SAFETY: an unnamed manual-reset event with default security.
    let event = OwnedHandle(unsafe { CreateEventW(None, true, false, PCWSTR::null()) }?);
    let mut watch = Watch {
        dir: handle.clone(),
        event,
        overlapped: Box::default(),
        buffer: vec![0u32; BUFFER_BYTES / 4],
        renamed_from: None,
        subtree,
    };
    // The first read starts here, so a folder that can't be watched fails now.
    watch.start()?;
    // An identity counts only when opening the path again gives the same one: some
    // network servers give each open its own, and then only a missing folder can tell.
    let id = folder_id(handle.0)
        .ok()
        .filter(|id| path_id(&dir_w).ok() == Some(*id));
    let stop = Arc::new(AtomicBool::new(false));
    let thread_stop = stop.clone();
    std::thread::Builder::new()
        .name("folder-watch".into())
        .spawn(move || watch.run(&thread_stop, &on_event))?;
    Ok(WatchHandle {
        dir: handle,
        stop,
        id,
    })
}

/// What the watch thread owns. The buffer and the OVERLAPPED stay at one address (both
/// on the heap) while a read is pending, and Drop waits for that read to end.
struct Watch {
    dir: Arc<OwnedHandle>,
    event: OwnedHandle,
    overlapped: Box<OVERLAPPED>,
    /// u32 words keep the records DWORD-aligned, as Windows needs.
    buffer: Vec<u32>,
    /// An old name whose new name hasn't arrived yet.
    renamed_from: Option<Vec<u16>>,
    /// Folders under the watched one count too.
    subtree: bool,
}

// SAFETY: only the thread that owns a Watch touches its OVERLAPPED and buffer (besides
// the kernel, which Drop waits out); the handles may be used from any thread.
unsafe impl Send for Watch {}

impl Watch {
    fn start(&mut self) -> io::Result<()> {
        // SAFETY: the event handle is open for as long as `self` lives.
        unsafe { ResetEvent(self.event.0) }?;
        *self.overlapped = OVERLAPPED {
            hEvent: self.event.0,
            ..OVERLAPPED::default()
        };
        // SAFETY: the buffer is writable for BUFFER_BYTES bytes, the length passed; it and
        // the OVERLAPPED stay at their heap addresses until the read completes, which
        // `run` or Drop waits for before freeing them.
        unsafe {
            ReadDirectoryChangesW(
                self.dir.0,
                self.buffer.as_mut_ptr().cast(),
                BUFFER_BYTES as u32,
                self.subtree,
                changes_watched(),
                None,
                Some(&raw mut *self.overlapped),
                None,
            )
        }?;
        Ok(())
    }

    fn run(mut self, stop: &AtomicBool, on_event: &dyn Fn(WatchEvent)) {
        loop {
            // A stop that came before this read started has nothing to cancel; cancel it
            // here, so the wait below always ends.
            if stop.load(Ordering::SeqCst) {
                // SAFETY: the handle and the OVERLAPPED of the pending read are both valid.
                let _ = unsafe { CancelIoEx(self.dir.0, Some(&raw const *self.overlapped)) };
            }
            let mut filled = 0u32;
            // SAFETY: waits for the read started with this OVERLAPPED on this handle.
            let done = unsafe {
                GetOverlappedResult(
                    self.dir.0,
                    &raw const *self.overlapped,
                    &raw mut filled,
                    true,
                )
            };
            if stop.load(Ordering::SeqCst) {
                return;
            }
            match done {
                Ok(()) if filled == 0 => on_event(WatchEvent::Overflow),
                Ok(()) => self.report(filled as usize, on_event),
                Err(e) if e.code() == ERROR_NOTIFY_ENUM_DIR.to_hresult() => {
                    on_event(WatchEvent::Overflow);
                }
                Err(_) => {
                    on_event(WatchEvent::Stopped);
                    return;
                }
            }
            if self.start().is_err() {
                on_event(WatchEvent::Stopped);
                return;
            }
        }
    }

    /// Turns the FILE_NOTIFY_INFORMATION records into events, pairing each rename's old
    /// and new names (they can arrive in different reads).
    fn report(&mut self, filled: usize, on_event: &dyn Fn(WatchEvent)) {
        // SAFETY: the Vec owns BUFFER_BYTES initialised bytes, and u8 has no alignment or
        // validity requirements; Windows filled the first `filled` of them.
        let bytes = unsafe {
            std::slice::from_raw_parts(self.buffer.as_ptr().cast::<u8>(), filled.min(BUFFER_BYTES))
        };
        let mut at = 0;
        while let Some((action, name, next)) = parse_record(bytes, at) {
            if action != FILE_ACTION_RENAMED_NEW_NAME
                && let Some(old) = self.renamed_from.take()
            {
                on_event(WatchEvent::Removed(old));
            }
            match action {
                FILE_ACTION_ADDED => on_event(WatchEvent::Created(name)),
                FILE_ACTION_REMOVED => on_event(WatchEvent::Removed(name)),
                FILE_ACTION_MODIFIED => on_event(WatchEvent::Modified(name)),
                FILE_ACTION_RENAMED_OLD_NAME => self.renamed_from = Some(name),
                FILE_ACTION_RENAMED_NEW_NAME => on_event(match self.renamed_from.take() {
                    Some(from) => WatchEvent::Renamed { from, to: name },
                    None => WatchEvent::Created(name),
                }),
                _ => {}
            }
            if next == 0 {
                break;
            }
            at += next as usize;
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let mut filled = 0u32;
        // SAFETY: cancels this Watch's own read, if one is pending, then waits until the
        // kernel is done with the buffer and the OVERLAPPED; both return at once when no
        // read is pending.
        unsafe {
            let _ = CancelIoEx(self.dir.0, Some(&raw const *self.overlapped));
            let _ = GetOverlappedResult(
                self.dir.0,
                &raw const *self.overlapped,
                &raw mut filled,
                true,
            );
        }
    }
}

/// One record: its action, the name, and the offset of the next record (0 for the last).
/// Every read is bounds-checked, so a malformed record ends the batch.
fn parse_record(b: &[u8], at: usize) -> Option<(u32, Vec<u16>, u32)> {
    type Info = FILE_NOTIFY_INFORMATION;
    let read_u32 = |offset: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            b.get(at + offset..at + offset + 4)?.try_into().ok()?,
        ))
    };
    let next = read_u32(offset_of!(Info, NextEntryOffset))?;
    let action = read_u32(offset_of!(Info, Action))?;
    let name_len = read_u32(offset_of!(Info, FileNameLength))? as usize;
    let name_at = at + offset_of!(Info, FileName);
    let name = b
        .get(name_at..name_at + name_len)?
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .collect();
    Some((action, name, next))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    fn verbatim(p: &Path) -> PathBuf {
        PathBuf::from(format!(r"\\?\{}", p.display()))
    }

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn watch(dir: &Path) -> (WatchHandle, mpsc::Receiver<WatchEvent>) {
        let (tx, rx) = mpsc::channel();
        let handle = watch_dir(&verbatim(dir), move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        (handle, rx)
    }

    /// Every event until none arrives for `quiet`.
    fn events(rx: &mpsc::Receiver<WatchEvent>, quiet: Duration) -> Vec<WatchEvent> {
        let mut got = Vec::new();
        while let Ok(e) = rx.recv_timeout(quiet) {
            got.push(e);
        }
        got
    }

    #[test]
    fn a_tree_watch_reports_changes_in_subfolders() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join("a").join("b")).unwrap();
        let (tx, rx) = mpsc::channel();
        let _handle = watch_tree(&verbatim(d.path()), move |e| {
            let _ = tx.send(e);
        })
        .unwrap();
        std::fs::write(d.path().join("a").join("b").join("deep.txt"), "x").unwrap();
        let got = events(&rx, Duration::from_millis(500));
        assert!(
            got.contains(&WatchEvent::Created(w(r"a\b\deep.txt"))),
            "{got:?}"
        );
    }

    #[test]
    fn reports_created_renamed_and_removed_names() {
        let d = tempfile::tempdir().unwrap();
        let (_handle, rx) = watch(d.path());
        std::fs::write(d.path().join("a.txt"), "x").unwrap();
        std::fs::rename(d.path().join("a.txt"), d.path().join("b.txt")).unwrap();
        std::fs::remove_file(d.path().join("b.txt")).unwrap();
        let got = events(&rx, Duration::from_millis(500));
        assert!(got.contains(&WatchEvent::Created(w("a.txt"))), "{got:?}");
        let renamed = WatchEvent::Renamed {
            from: w("a.txt"),
            to: w("b.txt"),
        };
        assert!(got.contains(&renamed), "{got:?}");
        assert!(got.contains(&WatchEvent::Removed(w("b.txt"))), "{got:?}");
    }

    #[test]
    fn reports_a_change_to_a_file() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("log.txt"), "x").unwrap();
        let (_handle, rx) = watch(d.path());
        std::fs::write(d.path().join("log.txt"), "longer").unwrap();
        let got = events(&rx, Duration::from_millis(500));
        assert!(got.contains(&WatchEvent::Modified(w("log.txt"))), "{got:?}");
    }

    #[test]
    fn dropping_the_handle_ends_the_watch() {
        let d = tempfile::tempdir().unwrap();
        let (handle, rx) = watch(d.path());
        drop(handle);
        // The watch thread drops the callback, and with it the sender, as it ends.
        let ended = rx.recv_timeout(Duration::from_secs(2));
        assert_eq!(ended, Err(mpsc::RecvTimeoutError::Disconnected));
        std::fs::write(d.path().join("late.txt"), "x").unwrap();
    }

    #[test]
    fn a_missing_folder_cannot_be_watched() {
        let missing = Path::new(r"\\?\C:\does-not-exist-files-watch");
        assert!(watch_dir(missing, |_| {}).is_err());
    }
}

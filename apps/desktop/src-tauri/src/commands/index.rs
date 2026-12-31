//! Checksums (DESIGN FR-9) and Find duplicates (B-16). Reading runs as jobs on the
//! queue, so a hard disk takes them in turn with copies (D-33), each with its card and
//! its cancel.

use std::collections::HashMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};

use files_core::{Address, ErrorCode, IpcError};
use files_index::{
    Algo, AlgoSet, ChecksumEntry, DupeProgress, HashError, HashStore, Hashes, checksum_groups,
    find_duplicates, hash_file_watching,
};
use files_jobs::{DiskId, JobCtx, JobId, JobProgress, JobState, JobSummary, JobWork};
use files_vfs::{GroupBy, GroupLabel, Listing};
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri::ipc::Channel;

use crate::AppState;
use crate::commands::listing::{TabId, TabKey};
use crate::commands::ops::{Items, JobRequest, job_sink, resolve};

/// How often a running checksum job has the tab show what it has read.
const TELL_EVERY: Duration = Duration::from_millis(300);

/// The algorithm a checksum grouping is by.
pub(crate) fn algo_of(by: GroupBy) -> Option<Algo> {
    match by {
        GroupBy::Sha256 => Some(Algo::Sha256),
        GroupBy::Md5 => Some(Algo::Md5),
        GroupBy::Sha1 => Some(Algo::Sha1),
        GroupBy::Crc32 => Some(Algo::Crc32),
        GroupBy::Blake3 => Some(Algo::Blake3),
        GroupBy::Sha512 => Some(Algo::Sha512),
        _ => None,
    }
}

/// Each shown entry's checksum group, by name, from the values kept for its size and
/// modified time.
pub(crate) fn checksum_labels(
    listing: &Listing,
    folder: &Address,
    algo: Algo,
    store: &HashStore,
) -> HashMap<String, GroupLabel> {
    let known = store.known_in(&folder.display(), algo);
    let rows: Vec<_> = listing
        .window(0, usize::MAX)
        .into_iter()
        .filter(|row| row.group.is_none())
        .collect();
    let entries: Vec<ChecksumEntry<'_>> = rows
        .iter()
        .map(|row| {
            let size = row.size.unwrap_or(0);
            let hash = known
                .get(&row.name)
                .filter(|k| !row.is_dir && k.size == size && k.modified_ms == row.modified_ms)
                .map(|k| k.value.as_str());
            ChecksumEntry {
                is_dir: row.is_dir,
                size,
                modified_ms: row.modified_ms,
                hash,
            }
        })
        .collect();
    let labels = checksum_groups(&entries);
    rows.iter()
        .map(|row| row.name.clone())
        .zip(labels)
        .collect()
}

/// What "Copy <ALGO>" and "Copy the checksums" put on the clipboard: one file's value
/// alone; several files' as `value  name` lines, as sha256sum writes them (and checks
/// them with -c); every algorithm as `SHA-256: value` lines under each file's name.
fn checksum_text(files: &[(String, Hashes)], algo: Option<Algo>) -> String {
    let value = |hashes: &Hashes, algo: Algo| hashes.get(algo).unwrap_or_default().to_owned();
    match (algo, files) {
        (Some(algo), [(_, hashes)]) => value(hashes, algo),
        (Some(algo), _) => files
            .iter()
            .map(|(name, hashes)| format!("{}  {name}", value(hashes, algo)))
            .collect::<Vec<_>>()
            .join("\r\n"),
        (None, _) => files
            .iter()
            .map(|(name, hashes)| {
                std::iter::once(name.clone())
                    .chain(
                        Algo::ALL
                            .iter()
                            .map(|&algo| format!("{}: {}", algo.title(), value(hashes, algo))),
                    )
                    .collect::<Vec<_>>()
                    .join("\r\n")
            })
            .collect::<Vec<_>>()
            .join("\r\n\r\n"),
    }
}

/// Which files a checksum job reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum ReadWhich {
    /// The ones with no checksums kept for their size and modified time
    /// (`checksums.first`).
    NotRead,
    /// The ones with checksums kept, read again to see that they still match (FR-9's
    /// re-verify).
    Kept,
}

/// What a checksum job does once every file is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Then {
    /// Nothing more: the column shows them.
    Show,
    /// Puts them on the clipboard: "Copy SHA-256" (`Some`) or "Copy the checksums".
    Copy(Option<Algo>),
}

/// Reads files' checksums, the ones asked for in one pass of each, into hashes.db.
struct ChecksumJob {
    files: Vec<PathBuf>,
    which: ReadWhich,
    /// The checksums read: the columns shown, the one copied, or all six.
    algos: AlgoSet,
    store: Arc<HashStore>,
    /// Told as checksums arrive, at most every `TELL_EVERY`, and at the end.
    on_read: Box<dyn Fn() + Send>,
    then: Then,
    /// Where the text goes for `Then::Copy`.
    copy: fn(&str) -> std::io::Result<()>,
}

impl JobWork for ChecksumJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        ctx.set_state(JobState::Counting);
        let mut summary = JobSummary::default();
        let mut todo: Vec<(&PathBuf, u64)> = Vec::new();
        for path in &self.files {
            ctx.checkpoint()?;
            let Ok(meta) = std::fs::metadata(path) else {
                // Gone since it was listed.
                summary.items_skipped += 1;
                continue;
            };
            let is_kept = kept_hashes(&self.store, path, self.algos).is_some();
            if is_kept == (self.which == ReadWhich::Kept) {
                todo.push((path, meta.len()));
            }
        }
        ctx.set_totals(todo.len() as u64, todo.iter().map(|(_, size)| size).sum());
        ctx.set_state(JobState::Running);
        let stop = AtomicBool::new(false);
        let mut changed: Vec<String> = Vec::new();
        let mut told = Instant::now();
        for (path, size) in todo {
            ctx.checkpoint()?;
            let name = name_of(path);
            let key = path.display().to_string();
            let (done, base) = (summary.items_done, summary.bytes_done);
            let read = hash_file_watching(path, self.algos, &stop, &mut |bytes| {
                ctx.progress(done, base + bytes, Some(&name));
                // A pause waits here, mid-file; a cancel stops the read.
                if ctx.checkpoint().is_err() {
                    stop.store(true, Ordering::Relaxed);
                }
            });
            match read {
                Ok(hashes) => {
                    let kept = kept_hashes(&self.store, path, self.algos);
                    if kept.is_some_and(|kept| kept.values != hashes.values) {
                        // The value it failed against stays (FR-9): checking again fails
                        // again, rather than the damaged content becoming the reference.
                        changed.push(name.clone());
                    } else if let Err(e) = self.store.put(&key, &hashes, files_jobs::now_ms()) {
                        tracing::warn!(error = %e, "a checksum wasn't kept");
                    }
                    summary.items_done += 1;
                }
                // Only a cancel stops it, which the checkpoint below reports.
                Err(HashError::Stopped) => {}
                // Changed while read, or unreadable: its checksum would be wrong.
                Err(HashError::ChangedWhileReading | HashError::Io(_)) => {
                    summary.items_skipped += 1;
                }
            }
            ctx.checkpoint()?;
            summary.bytes_done = base + size;
            ctx.progress(summary.items_done, summary.bytes_done, Some(&name));
            if told.elapsed() >= TELL_EVERY {
                (self.on_read)();
                told = Instant::now();
            }
        }
        (self.on_read)();
        if !changed.is_empty() {
            return Err(IpcError::new(ErrorCode::Invalid, changed_message(&changed)));
        }
        if let Then::Copy(algo) = self.then {
            let read: Vec<(String, Hashes)> = self
                .files
                .iter()
                .filter_map(|path| {
                    Some((name_of(path), kept_hashes(&self.store, path, self.algos)?))
                })
                .collect();
            if read.is_empty() {
                return Err(IpcError::new(
                    ErrorCode::NotFound,
                    "No checksum could be read, so nothing was copied.",
                ));
            }
            (self.copy)(&checksum_text(&read, algo)).map_err(|e| {
                IpcError::new(ErrorCode::Busy, format!("The clipboard is busy: {e}"))
            })?;
        }
        Ok(summary)
    }

    fn disks(&self) -> Vec<DiskId> {
        disks_of(self.files.iter().filter_map(|f| f.parent()))
    }
}

/// What a check says of the files whose content changed behind an unchanged size and
/// modified time.
fn changed_message(names: &[String]) -> String {
    const NAMED: usize = 5;
    let mut listed = names
        .iter()
        .take(NAMED)
        .map(|n| format!("“{n}”"))
        .collect::<Vec<_>>()
        .join(", ");
    if names.len() > NAMED {
        listed.push_str(&format!(" and {} more", names.len() - NAMED));
    }
    let what = if names.len() == 1 {
        "1 file no longer matches its checksums".to_owned()
    } else {
        format!("{} files no longer match their checksums", names.len())
    };
    format!("{what}, though the size and date are the same: {listed}.")
}

/// The disks of `folders`, each once.
fn disks_of<'a>(folders: impl Iterator<Item = &'a Path>) -> Vec<DiskId> {
    let mut disks: Vec<DiskId> = folders
        .map(|f| DiskId(files_win::disk_of(f).unwrap_or_else(|| f.display().to_string())))
        .collect();
    disks.sort_by(|a, b| a.0.cmp(&b.0));
    disks.dedup();
    disks
}

/// A file's checksums in `algos` as kept for its size and modified time now; None when
/// one of them isn't, or the file can't be looked at.
fn kept_hashes(store: &HashStore, path: &Path, algos: AlgoSet) -> Option<Hashes> {
    let meta = std::fs::metadata(path).ok()?;
    let (size, modified_ms) = (meta.len(), modified_ms(&meta));
    let key = path.display().to_string();
    let values = algos
        .iter()
        .map(|algo| Some((algo, store.get(&key, algo, size, modified_ms)?)))
        .collect::<Option<Vec<_>>>()?;
    Some(Hashes {
        size,
        modified_ms,
        values,
    })
}

/// A file's modified time in milliseconds since 1970, as listings keep it.
fn modified_ms(meta: &Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| {
            i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
        })
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The app's error for checksums that can't be kept.
fn no_store() -> IpcError {
    IpcError::new(
        ErrorCode::Internal,
        "Checksums can't be kept: Files couldn't open hashes.db in its data folder.",
    )
}

fn copy_to_clipboard(text: &str) -> std::io::Result<()> {
    files_shell::copy_text(&files_shell::SystemClipboard, text)
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct ChecksumsReadRequest {
    pub tab: TabId,
    pub which: ReadWhich,
    /// The checksums to read: the checksum columns the tab shows; none reads all six.
    pub algos: Vec<Algo>,
}

/// Reads the checksums of the tab's chosen files, or of every file shown while none
/// is chosen (`checksums.first`, and re-verifying); progress on `channel`.
#[tauri::command(async)]
pub fn checksums_read(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ChecksumsReadRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let store = state.hash_store().ok_or_else(no_store)?;
    let key = TabKey::of(&window, request.tab);
    let files = state.panes.files_to_hash(&key)?;
    let Some(folder) = files.first().and_then(|f| f.parent()) else {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "There are no files here.",
        ));
    };
    let folder = Address::Local(folder.display().to_string());
    let app = window.app_handle().clone();
    let tell = app.clone();
    let word = match request.which {
        ReadWhich::NotRead => "Checksums",
        ReadWhich::Kept => "Checksum check",
    };
    let algos = if request.algos.is_empty() {
        AlgoSet::all()
    } else {
        AlgoSet::of(&request.algos)
    };
    let job = ChecksumJob {
        files,
        which: request.which,
        algos,
        store,
        on_read: Box::new(move || tell.state::<AppState>().panes.touch_folder(&folder)),
        then: Then::Show,
        copy: copy_to_clipboard,
    };
    Ok(state
        .jobs
        .start(Box::new(job), job_sink(&app, word, channel, |_| {})))
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct ChecksumsCopyRequest {
    pub items: Items,
    /// The checksum "Copy <ALGO>" copies; none copies all six ("Copy the checksums").
    pub algo: Option<Algo>,
}

/// Puts the chosen files' checksums on the clipboard: at once when every one is kept,
/// else once a job has read the rest; that job's id then, its progress on `channel`.
#[tauri::command(async)]
pub fn checksums_copy(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ChecksumsCopyRequest,
    channel: Channel<JobProgress>,
) -> Result<Option<JobId>, IpcError> {
    let store = state.hash_store().ok_or_else(no_store)?;
    let files: Vec<PathBuf> = resolve(request.items, &window, &state)?
        .into_iter()
        .filter(|p| !p.is_dir())
        .collect();
    let Some(folder) = files.first().and_then(|f| f.parent()) else {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Checksums are read for files, not folders.",
        ));
    };
    // "Copy SHA-256" needs that one read; "Copy the checksums" all six.
    let algos = request
        .algo
        .map_or_else(AlgoSet::all, |algo| AlgoSet::of(&[algo]));
    let kept: Option<Vec<(String, Hashes)>> = files
        .iter()
        .map(|f| Some((name_of(f), kept_hashes(&store, f, algos)?)))
        .collect();
    if let Some(kept) = kept {
        copy_to_clipboard(&checksum_text(&kept, request.algo))
            .map_err(|e| IpcError::new(ErrorCode::Busy, format!("The clipboard is busy: {e}")))?;
        return Ok(None);
    }
    let folder = Address::Local(folder.display().to_string());
    let app = window.app_handle().clone();
    let tell = app.clone();
    let job = ChecksumJob {
        files,
        which: ReadWhich::NotRead,
        algos,
        store,
        on_read: Box::new(move || tell.state::<AppState>().panes.touch_folder(&folder)),
        then: Then::Copy(request.algo),
        copy: copy_to_clipboard,
    };
    Ok(Some(state.jobs.start(
        Box::new(job),
        job_sink(&app, "Checksums", channel, |_| {}),
    )))
}

/// A set of files with the same content, for the Find duplicates dialog.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct DuplicateSet {
    /// Each file's size.
    #[specta(type = u32)]
    pub size: u64,
    pub paths: Vec<String>,
}

/// What Find duplicates found: the sets, and the files only in the cloud it left out.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DuplicatesFound {
    pub sets: Vec<DuplicateSet>,
    /// Never read, since reading them would download them.
    #[specta(type = u32)]
    pub cloud_only: u64,
    /// Folders only in the cloud, never looked in.
    #[specta(type = u32)]
    pub cloud_folders: u64,
}

/// Find duplicates' answers, by job, until the window that asked takes them.
#[derive(Default)]
pub struct FoundDuplicates(Arc<Mutex<HashMap<JobId, DuplicatesFound>>>);

/// Looks under one folder, its subfolders included, for files with the same content.
struct DuplicatesJob {
    root: PathBuf,
    found: Arc<Mutex<HashMap<JobId, DuplicatesFound>>>,
}

impl JobWork for DuplicatesJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        ctx.set_state(JobState::Running);
        let stop = AtomicBool::new(false);
        let mut last = DupeProgress::default();
        let sets = find_duplicates(&self.root, &stop, |progress| {
            last = progress;
            ctx.progress(progress.files_read, progress.bytes_read, None);
            if ctx.checkpoint().is_err() {
                stop.store(true, Ordering::Relaxed);
            }
        });
        // Stopped: what was found so far is dropped with the job.
        ctx.checkpoint()?;
        let sets: Vec<DuplicateSet> = sets
            .into_iter()
            .map(|set| DuplicateSet {
                size: set.size,
                paths: set.paths.iter().map(|p| p.display().to_string()).collect(),
            })
            .collect();
        let found = DuplicatesFound {
            sets,
            cloud_only: last.cloud_only,
            cloud_folders: last.cloud_folders,
        };
        self.found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(ctx.id(), found);
        Ok(JobSummary {
            items_done: last.files_seen,
            items_skipped: 0,
            bytes_done: last.bytes_read,
        })
    }

    fn disks(&self) -> Vec<DiskId> {
        disks_of(std::iter::once(self.root.as_path()))
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct DuplicatesRequest {
    pub folder: String,
}

/// Find duplicates… (B-16) under `folder`: size, then both ends, then BLAKE3 of the
/// whole; modified times don't count. Its sets come from `duplicates_found`.
#[tauri::command(async)]
pub fn duplicates_find(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: DuplicatesRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let root = crate::commands::ops::full_path(&request.folder)?;
    if !root.is_dir() {
        return Err(IpcError::new(
            ErrorCode::NotFound,
            format!("There's no folder at “{}”.", root.display()),
        ));
    }
    let job = DuplicatesJob {
        root,
        found: Arc::clone(&state.duplicates.0),
    };
    let app = window.app_handle().clone();
    Ok(state.jobs.start(
        Box::new(job),
        job_sink(&app, "Find duplicates", channel, |_| {}),
    ))
}

/// The sets a finished Find duplicates job found, biggest first, once: None when that
/// job didn't finish or they were taken.
#[tauri::command]
pub fn duplicates_found(
    state: tauri::State<'_, AppState>,
    request: JobRequest,
) -> Option<DuplicatesFound> {
    state
        .duplicates
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&request.job)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;

    use files_vfs::SortSpec;
    use files_win::RawEntry;

    use super::*;

    /// 1970 as a FILETIME: 100-nanosecond steps since 1601.
    const UNIX_EPOCH_FILETIME: i64 = 116_444_736_000_000_000;

    fn hashes(size: u64, modified_ms: i64, sha256: &str) -> Hashes {
        Hashes {
            size,
            modified_ms,
            values: Algo::ALL
                .iter()
                .map(|&algo| {
                    let value = if algo == Algo::Sha256 {
                        sha256.to_owned()
                    } else {
                        format!("{}-{sha256}", algo.id())
                    };
                    (algo, value)
                })
                .collect(),
        }
    }

    #[test]
    fn one_files_checksum_is_copied_alone_and_several_as_sha256sum_lines() {
        let one = [("a.iso".to_owned(), hashes(1, 1, "aaa"))];
        assert_eq!(checksum_text(&one, Some(Algo::Sha256)), "aaa");
        let two = [
            ("a.iso".to_owned(), hashes(1, 1, "aaa")),
            ("b c.iso".to_owned(), hashes(2, 2, "bbb")),
        ];
        assert_eq!(
            checksum_text(&two, Some(Algo::Sha256)),
            "aaa  a.iso\r\nbbb  b c.iso"
        );
        assert_eq!(
            checksum_text(&one, None),
            "a.iso\r\nSHA-256: aaa\r\nMD5: md5-aaa\r\nSHA-1: sha1-aaa\r\nCRC32: crc32-aaa\r\n\
             BLAKE3: blake3-aaa\r\nSHA-512: sha512-aaa"
        );
        assert!(
            checksum_text(&two, None).contains("sha512-aaa\r\n\r\nb c.iso\r\nSHA-256: bbb"),
            "a blank line between files"
        );
    }

    /// A listing of `C:\f` holding `entries`: (name, size, modified time); None for a folder.
    fn listing_of(entries: &[(&str, Option<u64>)]) -> Listing {
        let mut listing = Listing::new(SortSpec::default());
        let batch: Vec<RawEntry> = entries
            .iter()
            .map(|&(name, size)| RawEntry {
                name: name.encode_utf16().collect(),
                attributes: if size.is_none() { 0x10 } else { 0x20 },
                size: size.unwrap_or(0),
                created: 0,
                modified: 50 * 10_000 + UNIX_EPOCH_FILETIME,
                accessed: 0,
                file_id: 0,
                reparse_tag: 0,
            })
            .collect();
        listing.push_batch(&batch);
        listing
    }

    #[test]
    fn a_tabs_checksum_groups_come_from_the_values_kept_for_each_files_size_and_date() {
        let dir = tempfile::tempdir().unwrap();
        let store = HashStore::open(&dir.path().join("hashes.db")).unwrap();
        store.put(r"C:\f\a", &hashes(10, 50, "same"), 1).unwrap();
        store.put(r"C:\f\b", &hashes(10, 50, "same"), 1).unwrap();
        store.put(r"C:\f\c", &hashes(20, 50, "alone"), 1).unwrap();
        // Kept when it was another size: it has been changed since.
        store.put(r"C:\f\d", &hashes(99, 50, "old"), 1).unwrap();
        let listing = listing_of(&[
            ("a", Some(10)),
            ("b", Some(10)),
            ("c", Some(20)),
            ("d", Some(30)),
            ("e", Some(40)),
            ("sub", None),
        ]);
        let labels = checksum_labels(
            &listing,
            &Address::Local(r"C:\f".to_owned()),
            Algo::Sha256,
            &store,
        );
        let title = |name: &str| labels[name].title.as_str();
        assert_eq!(title("a"), "same");
        assert_eq!(title("b"), "same");
        assert_eq!(title("c"), "No other file the same");
        assert_eq!(title("d"), "Not read yet");
        assert_eq!(title("e"), "Not read yet");
        assert_eq!(title("sub"), "Folders");
    }

    /// Runs `job` on a queue of its own; its last progress.
    fn run_job(job: impl JobWork + 'static) -> JobProgress {
        let queue = files_jobs::Queue::new(|_| false);
        let (sent, received) = mpsc::channel();
        let sent = Mutex::new(sent);
        queue.start(
            Box::new(job),
            Arc::new(move |progress: JobProgress| {
                let _ = sent.lock().unwrap().send(progress);
            }),
        );
        loop {
            let progress = received
                .recv_timeout(Duration::from_secs(20))
                .expect("the job ends");
            if matches!(
                progress.state,
                JobState::Done | JobState::Failed | JobState::Cancelled
            ) {
                return progress;
            }
        }
    }

    fn checksum_job(files: Vec<PathBuf>, which: ReadWhich, store: Arc<HashStore>) -> ChecksumJob {
        ChecksumJob {
            files,
            which,
            algos: AlgoSet::all(),
            store,
            on_read: Box::new(|| {}),
            then: Then::Show,
            copy: |_| Ok(()),
        }
    }

    #[test]
    fn reading_keeps_all_six_and_skips_the_files_already_read() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
        std::fs::write(&a, b"abc").unwrap();
        std::fs::write(&b, b"other").unwrap();
        let store = Arc::new(HashStore::open(&dir.path().join("hashes.db")).unwrap());
        let ended = run_job(checksum_job(
            vec![a.clone()],
            ReadWhich::NotRead,
            Arc::clone(&store),
        ));
        assert_eq!(ended.state, JobState::Done);
        let kept = kept_hashes(&store, &a, AlgoSet::all()).expect("all six kept");
        assert_eq!(
            kept.get(Algo::Sha256),
            Some("ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad")
        );
        // a.txt is read already: only b.txt is read now.
        let ended = run_job(checksum_job(
            vec![a, b.clone()],
            ReadWhich::NotRead,
            Arc::clone(&store),
        ));
        assert_eq!(ended.summary.map(|s| s.items_done), Some(1));
        assert!(kept_hashes(&store, &b, AlgoSet::all()).is_some());
    }

    #[test]
    fn a_kept_value_that_no_longer_matches_fails_the_check_by_name() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        std::fs::write(&a, b"abc").unwrap();
        let store = Arc::new(HashStore::open(&dir.path().join("hashes.db")).unwrap());
        assert_eq!(
            run_job(checksum_job(
                vec![a.clone()],
                ReadWhich::NotRead,
                Arc::clone(&store)
            ))
            .state,
            JobState::Done
        );
        // The same size and date, other bytes: what a failing disk does.
        let meta = std::fs::metadata(&a).unwrap();
        let key = a.display().to_string();
        let mut bad = hashes(meta.len(), modified_ms(&meta), "not what it was");
        bad.values.retain(|(algo, _)| *algo == Algo::Sha256);
        store.put(&key, &bad, 2).unwrap();
        let ended = run_job(checksum_job(
            vec![a.clone()],
            ReadWhich::Kept,
            Arc::clone(&store),
        ));
        assert_eq!(ended.state, JobState::Failed);
        let message = ended.error.map(|e| e.message).unwrap_or_default();
        assert!(message.contains("a.txt"), "{message}");
        // The value it failed against stays: checking again fails again, until the file
        // is read anew on purpose.
        let sha256 = AlgoSet::of(&[Algo::Sha256]);
        let kept = kept_hashes(&store, &a, sha256).unwrap();
        assert_eq!(kept.get(Algo::Sha256), bad.get(Algo::Sha256));
        let mut again = checksum_job(vec![a], ReadWhich::Kept, Arc::clone(&store));
        again.algos = sha256;
        assert_eq!(run_job(again).state, JobState::Failed);
    }

    #[test]
    fn reading_reads_only_the_checksums_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        std::fs::write(&a, b"abc").unwrap();
        let store = Arc::new(HashStore::open(&dir.path().join("hashes.db")).unwrap());
        let sha256 = AlgoSet::of(&[Algo::Sha256]);
        let mut job = checksum_job(vec![a.clone()], ReadWhich::NotRead, Arc::clone(&store));
        job.algos = sha256;
        assert_eq!(run_job(job).state, JobState::Done);
        assert!(kept_hashes(&store, &a, sha256).is_some());
        assert!(
            kept_hashes(&store, &a, AlgoSet::all()).is_none(),
            "five not read"
        );
        // Asking for MD5 as well reads the file again.
        let both = AlgoSet::of(&[Algo::Sha256, Algo::Md5]);
        let mut job = checksum_job(vec![a.clone()], ReadWhich::NotRead, Arc::clone(&store));
        job.algos = both;
        assert_eq!(run_job(job).summary.map(|s| s.items_done), Some(1));
        assert!(kept_hashes(&store, &a, both).is_some());
    }

    #[test]
    fn copying_after_reading_puts_the_value_on_the_clipboard() {
        static COPIED: Mutex<String> = Mutex::new(String::new());
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        std::fs::write(&a, b"abc").unwrap();
        let store = Arc::new(HashStore::open(&dir.path().join("hashes.db")).unwrap());
        let mut job = checksum_job(vec![a], ReadWhich::NotRead, store);
        job.then = Then::Copy(Some(Algo::Crc32));
        job.copy = |text| {
            *COPIED.lock().unwrap() = text.to_owned();
            Ok(())
        };
        assert_eq!(run_job(job).state, JobState::Done);
        assert_eq!(*COPIED.lock().unwrap(), "352441c2");
    }

    #[test]
    fn duplicates_are_found_under_the_folder_and_kept_for_the_window() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("one.bin"), b"twin bytes").unwrap();
        std::fs::write(dir.path().join("sub").join("two.bin"), b"twin bytes").unwrap();
        std::fs::write(dir.path().join("alone.bin"), b"other bytes").unwrap();
        let found = Arc::new(Mutex::new(HashMap::new()));
        let ended = run_job(DuplicatesJob {
            root: dir.path().to_path_buf(),
            found: Arc::clone(&found),
        });
        assert_eq!(ended.state, JobState::Done);
        let kept = found.lock().unwrap().remove(&ended.job).expect("kept");
        let sets = kept.sets;
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].size, 10);
        let names: Vec<String> = sets[0]
            .paths
            .iter()
            .map(|p| name_of(Path::new(p)))
            .collect();
        assert_eq!(names, ["one.bin", "two.bin"]);
        assert_eq!(kept.cloud_only, 0);
    }

    #[test]
    fn duplicates_tell_the_window_what_was_only_in_the_cloud() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("one.bin"), b"twin bytes").unwrap();
        let away = dir.path().join("away.bin");
        std::fs::write(&away, b"twin bytes").unwrap();
        // OFFLINE: data not on this PC; reading it would download it.
        files_win::set_attributes(&away, 0x1000).unwrap();
        let found = Arc::new(Mutex::new(HashMap::new()));
        let ended = run_job(DuplicatesJob {
            root: dir.path().to_path_buf(),
            found: Arc::clone(&found),
        });
        let kept = found.lock().unwrap().remove(&ended.job).expect("kept");
        assert_eq!((kept.sets.len(), kept.cloud_only), (0, 1));
    }
}

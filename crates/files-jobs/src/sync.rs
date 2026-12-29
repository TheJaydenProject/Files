//! Comparing two folders and syncing them (DESIGN B-15): what is on each side by name,
//! size, date and, when asked, contents; the copies a direction makes, listed before
//! anything changes; and the job that makes them, undone as one.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::ops::ControlFlow;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use files_core::{Address, ErrorCode, IpcError};
use files_win::{
    ComApartment, CopyControl, DriveKind, FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, Recycled,
};
use serde::{Deserialize, Serialize};

use crate::ask::{ForAll, attempt};
use crate::copy::{CopyFn, failure_of, partial_path, state_of, verify_copy};
use crate::delete::bin_refusal;
use crate::held::check_free;
use crate::journal::{Journal, OpRecord, now_ms};
use crate::queue::cancelled_error;
use crate::undo::{Created, Replaced, UndoStep, record_of};
use crate::{DiskId, JobCtx, JobState, JobSummary, JobWork};

/// FILETIME ticks (100 ns since 1601) in a millisecond, and from 1601 to 1970.
const TICKS_PER_MS: i64 = 10_000;
const FILETIME_TO_UNIX_MS: i64 = 11_644_473_600_000;

/// Every file and folder under `root`, by its path from `root`, without following links
/// to folders; hidden and system entries only when they're shown. More than `max` is
/// refused. `root` must read; a folder inside that can't is passed over.
pub fn list_tree(
    root: &Path,
    show_hidden: bool,
    show_system: bool,
    max: usize,
) -> Result<Vec<SyncEntry>, IpcError> {
    let mut entries: Vec<SyncEntry> = Vec::new();
    let mut folders: Vec<(String, PathBuf)> = vec![(String::new(), root.to_path_buf())];
    let mut is_root = true;
    while let Some((inside, folder)) = folders.pop() {
        let Some(dir) = Address::Local(folder.display().to_string()).verbatim() else {
            continue;
        };
        let mut too_many = false;
        let read = files_win::read_dir_batches(&dir, &mut |batch| {
            for e in batch {
                let hidden = e.attributes & FILE_ATTRIBUTE_HIDDEN != 0;
                let system = e.attributes & FILE_ATTRIBUTE_SYSTEM != 0;
                // A link to a folder isn't followed: it could lead back up, or anywhere. A
                // cloud placeholder folder (OneDrive's) is no link and is compared.
                let is_folder_link = e.is_dir() && e.is_link();
                if (hidden && !show_hidden) || (system && !show_system) || is_folder_link {
                    continue;
                }
                if entries.len() >= max {
                    too_many = true;
                    return ControlFlow::Break(());
                }
                let name = String::from_utf16_lossy(&e.name);
                let path = if inside.is_empty() {
                    name.clone()
                } else {
                    format!(r"{inside}\{name}")
                };
                if e.is_dir() {
                    folders.push((path.clone(), folder.join(&name)));
                }
                entries.push(SyncEntry {
                    path,
                    is_dir: e.is_dir(),
                    size: if e.is_dir() { 0 } else { e.size },
                    modified_ms: e.modified / TICKS_PER_MS - FILETIME_TO_UNIX_MS,
                });
            }
            ControlFlow::Continue(())
        });
        if too_many {
            return Err(IpcError::new(
                ErrorCode::TooBig,
                format!(
                    "“{}” holds more than {} items, more than Files compares at once.",
                    label_of(root),
                    grouped(max)
                ),
            ));
        }
        if is_root {
            read.map_err(IpcError::from)?;
            is_root = false;
        }
    }
    Ok(entries)
}

/// Whether two files hold the same bytes, read side by side; None when either can't be
/// read. What "Compare contents" asks of two files of one size.
pub fn same_contents(a: &Path, b: &Path) -> Option<bool> {
    crate::copy::same_bytes(a, b).ok()
}

/// 50000 as "50,000".
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn label_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// A planned path that stays inside its folder: parts that are names, nothing else.
fn stays_inside(path: &str) -> bool {
    !path.is_empty()
        && Path::new(path)
            .components()
            .all(|c| matches!(c, Component::Normal(_)))
}

/// What a sync asks of the disks; tests put in answers of their own.
#[derive(Clone, Copy)]
pub struct SyncEnv {
    pub copy: CopyFn,
    pub drive_kind: fn(&Path) -> DriveKind,
    pub recycle: fn(&Path) -> io::Result<Recycled>,
}

impl Default for SyncEnv {
    fn default() -> Self {
        Self {
            copy: files_win::copy_file,
            drive_kind: files_win::drive_kind,
            recycle: files_win::recycle,
        }
    }
}

/// Makes a sync's copies between `left` and `right`.
pub struct SyncJob {
    left: PathBuf,
    right: PathBuf,
    actions: Vec<SyncAction>,
    env: SyncEnv,
    journal: Option<Arc<Journal>>,
    settles: bool,
    replace_for_good: bool,
}

impl SyncJob {
    pub fn new(left: PathBuf, right: PathBuf, actions: Vec<SyncAction>) -> Self {
        Self {
            left,
            right,
            actions,
            env: SyncEnv::default(),
            journal: None,
            settles: false,
            replace_for_good: false,
        }
    }

    pub fn with_env(mut self, env: SyncEnv) -> Self {
        self.env = env;
        self
    }

    /// Records the finished job, how to undo it, and the pair's sync time in `journal`.
    pub fn journal(mut self, journal: Arc<Journal>) -> Self {
        self.journal = Some(journal);
        self
    }

    /// Where the receiving side has no recycle bin, the older files it replaces go for
    /// good, as the person agreed before the sync began; otherwise such a file is left.
    pub fn replacing_for_good(mut self, for_good: bool) -> Self {
        self.replace_for_good = for_good;
        self
    }

    /// Whether the sync leaves the two folders agreeing (see `settles`): only then, and
    /// with nothing skipped, does its time become the pair's last sync.
    pub fn settling(mut self, settles: bool) -> Self {
        self.settles = settles;
        self
    }
}

/// Whether a sync in `direction` of a comparison's `rows` leaves the two folders agreeing,
/// so its time can stand for the pair's last sync: both ways, with no conflict and no
/// difference left as it is. Any other sync leaves changes the next comparison must still
/// tell apart, so it keeps the time from before.
pub fn settles(rows: &[CompareRow], direction: SyncDirection) -> bool {
    direction == SyncDirection::Both
        && rows
            .iter()
            .all(|r| !matches!(r.state, CompareState::Conflict | CompareState::Different))
}

impl JobWork for SyncJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        let started_ms = now_ms();
        let mut made = Made::default();
        let result = self.work(ctx, &mut made);
        if let Some(journal) = &self.journal {
            self.record(journal, &made, &result, started_ms);
            // From its start: a file changed while the sync ran counts as changed since.
            // Only a sync that left the folders agreeing moves it; a skipped item, like a
            // conflict left alone, still has changes to tell apart.
            if self.settles
                && made.skipped == 0
                && result.is_ok()
                && let Err(e) = journal.set_synced(&self.left, &self.right, started_ms)
            {
                tracing::warn!(problem = %e.message, "a sync's time couldn't be kept");
            }
        }
        result
    }

    fn disks(&self) -> Vec<DiskId> {
        [&self.left, &self.right]
            .into_iter()
            .map(|f| DiskId(files_win::disk_of(f).unwrap_or_else(|| f.display().to_string())))
            .collect()
    }
}

/// What a sync has done so far.
#[derive(Default)]
struct Made {
    created: Vec<Created>,
    replaced: Vec<Replaced>,
    done: u64,
    skipped: u64,
    bytes: u64,
}

/// How a replace went.
enum Replacing {
    /// The older file is in the Recycle Bin, here.
    Binned(PathBuf),
    /// The bin took it but kept nothing (too big for it): the copy is in, without a way
    /// back for this file.
    Gone,
    /// The shell's own warning was answered no: both stay as they were.
    Kept,
    /// No bin there, and the person agreed: the older file went for good, so there is
    /// nothing to undo for this one.
    ForGood,
}

impl SyncJob {
    fn work(&self, ctx: &mut JobCtx, made: &mut Made) -> Result<JobSummary, IpcError> {
        ctx.set_state(JobState::Counting);
        ctx.list(
            self.actions.iter().map(|a| a.path.clone()),
            self.actions.len(),
        );
        if let Some(bad) = self.actions.iter().find(|a| !stays_inside(&a.path)) {
            return Err(IpcError::new(
                ErrorCode::Invalid,
                format!(
                    "“{}” isn't a path inside the folders being synced.",
                    bad.path
                ),
            ));
        }
        let bytes = self.actions.iter().map(|a| a.bytes).sum();
        ctx.set_totals(self.actions.len() as u64, bytes);
        ctx.set_state(JobState::Running);
        // The shell's file operation, which takes replaced files to the bin, runs in this
        // thread's COM apartment.
        let _com = self
            .actions
            .iter()
            .any(|a| a.replaces)
            .then(ComApartment::enter);
        let mut for_all = ForAll::new();
        for action in &self.actions {
            ctx.checkpoint()?;
            let (from, to) = if action.to_right {
                (&self.left, &self.right)
            } else {
                (&self.right, &self.left)
            };
            let (src, dst) = (from.join(&action.path), to.join(&action.path));
            ctx.progress(made.done + made.skipped, made.bytes, Some(&action.path));
            let worked = if action.replaces {
                self.replace(&src, &dst, action, &mut for_all, ctx, made)?
            } else {
                self.add(&src, &dst, action, &mut for_all, ctx, made)?
            };
            if worked {
                made.done += 1;
            } else {
                made.skipped += 1;
            }
        }
        Ok(JobSummary {
            items_done: made.done,
            items_skipped: made.skipped,
            bytes_done: made.bytes,
        })
    }

    /// Copies something missing on the other side; a name that turned up there since the
    /// comparison is left alone.
    fn add(
        &self,
        src: &Path,
        dst: &Path,
        action: &SyncAction,
        for_all: &mut ForAll,
        ctx: &mut JobCtx,
        made: &mut Made,
    ) -> Result<bool, IpcError> {
        let env = self.env;
        let at = At {
            items: made.done + made.skipped,
            bytes: made.bytes,
        };
        let copied = attempt(for_all, ctx, &action.path, |ctx| {
            if fs::symlink_metadata(dst).is_ok() {
                return Err(IpcError::new(
                    ErrorCode::Invalid,
                    format!(
                        "“{}” turned up on the other side since the comparison, so the sync leaves it.",
                        action.path
                    ),
                ));
            }
            if !as_seen(src, action.from_seen) {
                return Err(changed_since(&action.path));
            }
            let mut bytes = 0;
            let copied = if action.is_dir {
                let mut made = Vec::new();
                let copied = copy_tree(env.copy, src, dst, ctx, at, &mut bytes, &mut made);
                // A folder copied part way isn't left half there to be taken for a whole
                // one; what someone else put in it meanwhile stays, and so its folder.
                if copied.is_err() {
                    take_back(&made);
                }
                copied
            } else {
                copy_into(env.copy, src, dst, ctx, at, &mut bytes)
            };
            copied.map(|()| bytes)
        })?;
        let Some(bytes) = copied else {
            return Ok(false);
        };
        made.bytes += bytes;
        if let Ok(created) = Created::of(dst) {
            made.created.push(created);
        }
        Ok(true)
    }

    /// Replaces the other side's older file: the newer copy is made beside it first, the
    /// older file then goes to the Recycle Bin, and the copy takes its name. Where the bin
    /// can't take it, it stays, so a sync never loses a file undo can't bring back, unless
    /// the person agreed beforehand to replace such files for good.
    fn replace(
        &self,
        src: &Path,
        dst: &Path,
        action: &SyncAction,
        for_all: &mut ForAll,
        ctx: &mut JobCtx,
        made: &mut Made,
    ) -> Result<bool, IpcError> {
        let env = self.env;
        let label = action.path.as_str();
        let at = At {
            items: made.done + made.skipped,
            bytes: made.bytes,
        };
        let for_good = self.replace_for_good;
        let mut bytes = 0;
        let replaced = attempt(for_all, ctx, label, |ctx| {
            // A file saved again since the comparison may be the newer one now.
            if !as_seen(dst, action.to_seen) || !as_seen(src, action.from_seen) {
                return Err(changed_since(label));
            }
            let refusal = bin_refusal(dst, (env.drive_kind)(dst));
            let no_bin = refusal.is_some();
            if let Some(reason) = refusal
                && !for_good
            {
                return Err(IpcError::new(
                    ErrorCode::Unsupported,
                    format!(
                        "“{label}” can't go to the recycle bin: {}, so the sync leaves it as it is.",
                        reason.explain()
                    ),
                ));
            }
            check_free(dst, label)?;
            let partial = partial_path(dst);
            bytes = 0;
            copy_into(env.copy, src, &partial, ctx, at, &mut bytes)?;
            if no_bin {
                put_in_for_good(&partial, dst)?;
                return Ok(Replacing::ForGood);
            }
            let older = match (env.recycle)(dst) {
                Ok(Recycled::Bin(item)) => Replacing::Binned(item.in_bin),
                Ok(Recycled::Deleted) => Replacing::Gone,
                Ok(Recycled::Kept) => {
                    let _ = fs::remove_file(&partial);
                    return Ok(Replacing::Kept);
                }
                Err(e) => {
                    let _ = fs::remove_file(&partial);
                    return Err(e.into());
                }
            };
            if let Err(e) = files_win::move_path(&partial, dst) {
                let _ = fs::remove_file(&partial);
                // The older file comes back, so the name isn't left empty.
                if let Replacing::Binned(in_bin) = &older
                    && files_win::move_path(in_bin, dst).is_ok()
                    && let Some(record) = record_of(in_bin)
                {
                    let _ = fs::remove_file(record);
                }
                return Err(e.into());
            }
            Ok(older)
        })?;
        match replaced {
            None | Some(Replacing::Kept) => Ok(false),
            // Nothing for undo: the older file is gone, and sending the newer to the bin
            // would lose both.
            Some(Replacing::ForGood) => {
                made.bytes += bytes;
                Ok(true)
            }
            Some(older) => {
                made.bytes += bytes;
                if let (Replacing::Binned(in_bin), Ok(copy)) = (older, Created::of(dst)) {
                    made.replaced.push(Replaced { copy, in_bin });
                }
                Ok(true)
            }
        }
    }

    /// Writes the finished job to the journal: its `ops` row and the one step that undoes
    /// all it did. A journal that can't be written costs undo, not the job.
    fn record(
        &self,
        journal: &Journal,
        made: &Made,
        result: &Result<JobSummary, IpcError>,
        started_ms: i64,
    ) {
        let steps = if made.created.is_empty() && made.replaced.is_empty() {
            Vec::new()
        } else {
            vec![UndoStep::Sync {
                created: made.created.clone(),
                replaced: made.replaced.clone(),
            }]
        };
        let op = OpRecord {
            kind: "sync".to_owned(),
            state: state_of(result).to_owned(),
            started_ms,
            finished_ms: now_ms(),
            items: self.actions.len() as u64,
            done: made.done,
            skipped: made.skipped,
            failed: failure_of(result),
            summary: format!("“{}” and “{}”", label_of(&self.left), label_of(&self.right)),
        };
        if let Err(e) = journal.record(&op, &steps) {
            tracing::warn!(
                "the undo journal missed a sync: {}",
                e.detail.unwrap_or(e.message)
            );
        }
    }
}

/// Whether the file at `path` is still as the comparison saw it, read from its folder's
/// entry as the comparison read it; `None` asks nothing.
fn as_seen(path: &Path, seen: Option<Seen>) -> bool {
    let Some(seen) = seen else {
        return true;
    };
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let Some(dir) = Address::Local(folder.display().to_string()).verbatim() else {
        return false;
    };
    let name: Vec<u16> = name.encode_wide().collect();
    files_win::stat_entry(&dir, &name).is_ok_and(|e| {
        e.size == seen.size && e.modified / TICKS_PER_MS - FILETIME_TO_UNIX_MS == seen.modified_ms
    })
}

/// Puts the checked copy at `partial` in `dst`'s place for good, where there is no recycle
/// bin: the older file waits under another name until the copy has its name, then goes.
/// Should the copy fail to take the name, the older file goes back.
fn put_in_for_good(partial: &Path, dst: &Path) -> Result<(), IpcError> {
    let aside = aside_of(dst);
    if let Err(e) = files_win::move_path(dst, &aside) {
        let _ = fs::remove_file(partial);
        return Err(e.into());
    }
    if let Err(e) = files_win::move_path(partial, dst) {
        let _ = files_win::move_path(&aside, dst);
        let _ = fs::remove_file(partial);
        return Err(e.into());
    }
    if let Err(e) = fs::remove_file(&aside) {
        tracing::warn!("a replaced file stayed at {}: {e}", aside.display());
    }
    Ok(())
}

/// A name no file has beside `path`, for its older self while the copy takes its place.
fn aside_of(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let mut n = 0u32;
    loop {
        let candidate = path.with_file_name(if n == 0 {
            format!("{name}.files-replaced")
        } else {
            format!("{name}.files-replaced-{n}")
        });
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        n += 1;
    }
}

fn changed_since(path: &str) -> IpcError {
    IpcError::new(
        ErrorCode::Invalid,
        format!("“{path}” changed since the comparison, so the sync leaves it. Compare again."),
    )
}

/// Where the job is when a copy starts: items done before it, and bytes.
#[derive(Clone, Copy)]
struct At {
    items: u64,
    bytes: u64,
}

/// Copies the file `src` to `dst` through its partial file, checked before it takes the
/// name; `bytes` counts what it copied, for the progress after `at`.
fn copy_into(
    copy: CopyFn,
    src: &Path,
    dst: &Path,
    ctx: &mut JobCtx,
    at: At,
    bytes: &mut u64,
) -> Result<(), IpcError> {
    let partial = partial_path(dst);
    let label = label_of(src);
    let before = *bytes;
    let copied = copy(src, &partial, &mut |done, _| {
        ctx.progress(at.items, at.bytes + before + done, Some(&label));
        if ctx.checkpoint().is_ok() {
            CopyControl::Continue
        } else {
            CopyControl::Cancel
        }
    });
    if let Err(e) = copied {
        let _ = fs::remove_file(&partial);
        return Err(if ctx.is_cancelled() {
            cancelled_error()
        } else {
            e.into()
        });
    }
    let checked =
        verify_copy(src, &partial, false).and_then(|()| files_win::move_path(&partial, dst));
    if let Err(e) = checked {
        let _ = fs::remove_file(&partial);
        return Err(e.into());
    }
    *bytes += fs::metadata(dst).map_or(0, |m| m.len());
    Ok(())
}

/// Copies the folder `src` and all it holds to `dst`, links left out; `made` gains each
/// folder and file it makes, in order, so a failure can take back only those.
fn copy_tree(
    copy: CopyFn,
    src: &Path,
    dst: &Path,
    ctx: &mut JobCtx,
    at: At,
    bytes: &mut u64,
    made: &mut Vec<PathBuf>,
) -> Result<(), IpcError> {
    // Made here, or someone else's: one already there isn't taken over.
    fs::create_dir(dst)?;
    made.push(dst.to_path_buf());
    for entry in fs::read_dir(src)? {
        ctx.checkpoint()?;
        let entry = entry?;
        let kind = fs::symlink_metadata(entry.path())?.file_type();
        if kind.is_symlink() {
            continue;
        }
        let to = dst.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(copy, &entry.path(), &to, ctx, at, bytes, made)?;
        } else {
            copy_into(copy, &entry.path(), &to, ctx, at, bytes)?;
            made.push(to);
        }
    }
    Ok(())
}

/// Takes back what a failed folder copy made, newest first: its files, then each folder
/// once it is empty. Whatever someone else put there meanwhile stays, with its folder.
fn take_back(made: &[PathBuf]) {
    for path in made.iter().rev() {
        let _ = if path.is_dir() {
            fs::remove_dir(path)
        } else {
            fs::remove_file(path)
        };
    }
}

/// Times this close are the same time: a FAT or exFAT drive keeps them to two seconds.
const DATE_SLACK_MS: i64 = 2_000;

/// One file or folder under a compared folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SyncEntry {
    /// Its path from the compared folder: `docs\guide.md`.
    pub path: String,
    pub is_dir: bool,
    #[specta(type = u32)]
    pub size: u64,
    /// When it last changed, in ms since 1970.
    #[specta(type = u32)]
    pub modified_ms: i64,
}

/// What a comparison looks at besides names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CompareBy {
    pub size: bool,
    pub date: bool,
    /// Reads both files when their sizes match: the same bytes are the same file.
    pub contents: bool,
}

/// How a name stands across the two folders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum CompareState {
    LeftOnly,
    RightOnly,
    Same,
    LeftNewer,
    RightNewer,
    /// They differ, and their dates don't say which is newer.
    Different,
    /// Changed on both sides since they were last synced, or a file on one side and a
    /// folder on the other: never copied by itself.
    Conflict,
}

/// One name of the comparison, with what each side has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CompareRow {
    pub path: String,
    pub state: CompareState,
    pub left: Option<SyncEntry>,
    pub right: Option<SyncEntry>,
    /// For a folder on one side only, what it holds: those entries get no rows of their
    /// own, since copying the folder takes them all.
    #[specta(type = u32)]
    pub items_inside: u64,
    #[specta(type = u32)]
    pub bytes_inside: u64,
}

/// Which way a sync copies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SyncDirection {
    LeftToRight,
    RightToLeft,
    Both,
}

/// One copy a sync makes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SyncAction {
    pub path: String,
    /// From the left folder to the right one, or the other way.
    pub to_right: bool,
    pub is_dir: bool,
    /// The other side's older file is replaced; it goes to the Recycle Bin first.
    pub replaces: bool,
    /// Files and folders it copies, a folder's contents counted.
    #[specta(type = u32)]
    pub items: u64,
    #[specta(type = u32)]
    pub bytes: u64,
    /// The file copied, as the comparison saw it; None for a folder. A file changed since
    /// is left, so a sync makes only what its preview listed.
    pub from_seen: Option<Seen>,
    /// The file it replaces, as the comparison saw it; None when nothing was there.
    pub to_seen: Option<Seen>,
}

/// A file's size and modified time as the comparison read them from its folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Seen {
    #[specta(type = u32)]
    pub size: u64,
    #[specta(type = u32)]
    pub modified_ms: i64,
}

impl Seen {
    fn of(entry: &SyncEntry) -> Option<Seen> {
        (!entry.is_dir).then_some(Seen {
            size: entry.size,
            modified_ms: entry.modified_ms,
        })
    }
}

/// Every name in `left` and `right`, how it stands, in path order. `last_sync_ms` is when
/// this pair was last synced; `same_contents` reads both files of a path when sizes match
/// and contents are compared (None when they can't be read).
pub fn compare(
    left: &[SyncEntry],
    right: &[SyncEntry],
    by: CompareBy,
    last_sync_ms: Option<i64>,
    same_contents: &mut dyn FnMut(&str) -> Option<bool>,
) -> Vec<CompareRow> {
    // Windows names ignore case: "Case.TXT" and "case.txt" are one name.
    let mut on_right: HashMap<String, &SyncEntry> =
        right.iter().map(|e| (e.path.to_lowercase(), e)).collect();
    let mut rows: Vec<CompareRow> = Vec::with_capacity(left.len().max(right.len()));
    for l in left {
        let r = on_right.remove(&l.path.to_lowercase());
        let state = match r {
            None => CompareState::LeftOnly,
            Some(r) => standing(l, r, by, last_sync_ms, same_contents),
        };
        rows.push(row(&l.path, state, Some(l), r));
    }
    for r in right {
        if on_right.contains_key(&r.path.to_lowercase()) {
            rows.push(row(&r.path, CompareState::RightOnly, None, Some(r)));
        }
    }
    rows.sort_by(|a, b| path_order(&a.path, &b.path));
    fold_one_sided_folders(rows)
}

fn row(
    path: &str,
    state: CompareState,
    left: Option<&SyncEntry>,
    right: Option<&SyncEntry>,
) -> CompareRow {
    CompareRow {
        path: path.to_owned(),
        state,
        left: left.cloned(),
        right: right.cloned(),
        items_inside: 0,
        bytes_inside: 0,
    }
}

/// How a name on both sides stands.
fn standing(
    l: &SyncEntry,
    r: &SyncEntry,
    by: CompareBy,
    last_sync_ms: Option<i64>,
    same_contents: &mut dyn FnMut(&str) -> Option<bool>,
) -> CompareState {
    match (l.is_dir, r.is_dir) {
        // What two folders hold has rows of its own.
        (true, true) => return CompareState::Same,
        (true, false) | (false, true) => return CompareState::Conflict,
        (false, false) => {}
    }
    let same_size = l.size == r.size;
    let same_date = (l.modified_ms - r.modified_ms).abs() <= DATE_SLACK_MS;
    let mut differs = (by.size && !same_size) || (by.date && !same_date);
    if by.contents {
        if !same_size {
            differs = true;
        } else {
            match same_contents(&l.path) {
                // The same bytes: nothing to copy, whatever the dates say.
                Some(true) => return CompareState::Same,
                Some(false) => differs = true,
                // Unreadable: size and date decide.
                None => {}
            }
        }
    }
    if !differs {
        return CompareState::Same;
    }
    // Before the dates: two edits saved in the same second are still both changes.
    let changed_since = |e: &SyncEntry| last_sync_ms.is_some_and(|synced| e.modified_ms > synced);
    if changed_since(l) && changed_since(r) {
        return CompareState::Conflict;
    }
    if same_date {
        return CompareState::Different;
    }
    if l.modified_ms > r.modified_ms {
        CompareState::LeftNewer
    } else {
        CompareState::RightNewer
    }
}

/// Paths compared part by part, ignoring case, so a folder's entries follow it.
fn path_order(a: &str, b: &str) -> Ordering {
    let parts = |p: &str| p.split('\\').map(str::to_lowercase).collect::<Vec<_>>();
    parts(a).cmp(&parts(b))
}

/// Whether `path` is inside the folder `folder`.
fn is_inside(path: &str, folder: &str) -> bool {
    path.len() > folder.len()
        && path.as_bytes()[folder.len()] == b'\\'
        && path[..folder.len()].eq_ignore_ascii_case(folder)
}

/// A folder on one side only becomes one row holding the count and size of what is in
/// it, since copying the folder copies all of that. `rows` is in path order.
fn fold_one_sided_folders(rows: Vec<CompareRow>) -> Vec<CompareRow> {
    let mut kept: Vec<CompareRow> = Vec::with_capacity(rows.len());
    // The one-sided folder the rows are inside, by its index in `kept`.
    let mut open: Option<usize> = None;
    for row in rows {
        if let Some(at) = open {
            let folder = &kept[at];
            if is_inside(&row.path, &folder.path) {
                let entry = row.left.as_ref().or(row.right.as_ref());
                let bytes = entry.filter(|e| !e.is_dir).map_or(0, |e| e.size);
                let folder = &mut kept[at];
                folder.items_inside += 1;
                folder.bytes_inside += bytes;
                continue;
            }
            open = None;
        }
        let is_one_sided_folder = match row.state {
            CompareState::LeftOnly => row.left.as_ref().is_some_and(|e| e.is_dir),
            CompareState::RightOnly => row.right.as_ref().is_some_and(|e| e.is_dir),
            _ => false,
        };
        if is_one_sided_folder {
            open = Some(kept.len());
        }
        kept.push(row);
    }
    kept
}

/// The copies a sync in `direction` makes: what is missing on the receiving side, and
/// what is newer than the file there. Nothing is deleted; a conflict or a difference
/// without a newer side is left as it is.
pub fn sync_plan(rows: &[CompareRow], direction: SyncDirection) -> Vec<SyncAction> {
    use CompareState as S;
    use SyncDirection as D;
    rows.iter()
        .filter_map(|row| {
            let (to_right, replaces) = match (row.state, direction) {
                (S::LeftOnly, D::LeftToRight | D::Both) => (true, false),
                (S::LeftNewer, D::LeftToRight | D::Both) => (true, true),
                (S::RightOnly, D::RightToLeft | D::Both) => (false, false),
                (S::RightNewer, D::RightToLeft | D::Both) => (false, true),
                _ => return None,
            };
            let (from, to) = if to_right {
                (&row.left, &row.right)
            } else {
                (&row.right, &row.left)
            };
            let from = from.as_ref()?;
            Some(SyncAction {
                path: row.path.clone(),
                to_right,
                is_dir: from.is_dir,
                replaces,
                items: 1 + row.items_inside,
                bytes: if from.is_dir {
                    row.bytes_inside
                } else {
                    from.size
                },
                from_seen: Seen::of(from),
                to_seen: to.as_ref().and_then(Seen::of),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 1 June 2026, as ms since 1970.
    const T: i64 = 1_780_272_000_000;
    const MINUTE: i64 = 60_000;

    fn file(path: &str, size: u64, modified_ms: i64) -> SyncEntry {
        SyncEntry {
            path: path.to_owned(),
            is_dir: false,
            size,
            modified_ms,
        }
    }

    fn folder(path: &str) -> SyncEntry {
        SyncEntry {
            path: path.to_owned(),
            is_dir: true,
            size: 0,
            modified_ms: T,
        }
    }

    const BY_SIZE_AND_DATE: CompareBy = CompareBy {
        size: true,
        date: true,
        contents: false,
    };

    /// Each row as "path: state", in the order compare gives them.
    fn states(rows: &[CompareRow]) -> Vec<String> {
        rows.iter()
            .map(|r| format!("{}: {:?}", r.path, r.state))
            .collect()
    }

    fn unread(_: &str) -> Option<bool> {
        panic!("contents weren't to be read")
    }

    #[test]
    fn classifies_each_state() {
        let left = [
            file("a.txt", 1, T),
            file("same.txt", 5, T),
            file("Case.TXT", 5, T),
            file("left-newer.txt", 9, T + MINUTE),
            file("right-newer.txt", 9, T),
            // Within two seconds: a FAT drive keeps times to two seconds.
            file("close.txt", 4, T + 1_500),
            file("odd.txt", 3, T),
            folder("docs"),
            file(r"docs\inner.txt", 2, T),
            folder("gone"),
            file(r"gone\x.txt", 10, T),
            folder(r"gone\y"),
            file(r"gone\y\z.txt", 20, T),
            file("mixed", 1, T),
        ];
        let right = [
            file("b.txt", 1, T),
            file("same.txt", 5, T),
            file("case.txt", 5, T),
            file("left-newer.txt", 8, T),
            file("right-newer.txt", 7, T + MINUTE),
            file("close.txt", 4, T),
            file("odd.txt", 6, T),
            folder("docs"),
            folder("mixed"),
        ];
        let rows = compare(&left, &right, BY_SIZE_AND_DATE, None, &mut unread);
        assert_eq!(
            states(&rows),
            [
                "a.txt: LeftOnly",
                "b.txt: RightOnly",
                "Case.TXT: Same",
                "close.txt: Same",
                "docs: Same",
                r"docs\inner.txt: LeftOnly",
                "gone: LeftOnly",
                "left-newer.txt: LeftNewer",
                "mixed: Conflict",
                "odd.txt: Different",
                "right-newer.txt: RightNewer",
                "same.txt: Same",
            ]
        );
        // A folder on one side only is one row, holding what it holds.
        let gone = rows.iter().find(|r| r.path == "gone").unwrap();
        assert_eq!((gone.items_inside, gone.bytes_inside), (3, 30));
        // Contents, when asked, settle files of one size whose dates differ.
        let touched_left = [
            file("touched.txt", 5, T + MINUTE),
            file("edited.txt", 5, T + MINUTE),
        ];
        let touched_right = [file("touched.txt", 5, T), file("edited.txt", 5, T)];
        let by_contents = CompareBy {
            contents: true,
            ..BY_SIZE_AND_DATE
        };
        let rows = compare(
            &touched_left,
            &touched_right,
            by_contents,
            None,
            &mut |path| Some(path == "touched.txt"),
        );
        assert_eq!(
            states(&rows),
            ["edited.txt: LeftNewer", "touched.txt: Same"]
        );
        // By name alone, a name on both sides is the same.
        let rows = compare(&left, &right, CompareBy::default(), None, &mut unread);
        assert!(
            rows.iter()
                .any(|r| r.path == "odd.txt" && r.state == CompareState::Same)
        );
    }

    #[test]
    fn changed_on_both_sides_in_one_second_is_still_a_conflict() {
        // Both edited since the sync and saved in the same second: the dates can't say
        // which is newer, but both changed, so neither may stand for the other.
        let synced = T;
        let left = [file("both.txt", 10, synced + MINUTE)];
        let right = [file("both.txt", 12, synced + MINUTE)];
        let rows = compare(&left, &right, BY_SIZE_AND_DATE, Some(synced), &mut unread);
        assert_eq!(states(&rows), ["both.txt: Conflict"]);
        // With no sync to measure from, one date and two sizes stay Different.
        let rows = compare(&left, &right, BY_SIZE_AND_DATE, None, &mut unread);
        assert_eq!(states(&rows), ["both.txt: Different"]);
    }

    #[test]
    fn changed_on_both_sides_is_a_conflict() {
        let synced = T;
        let left = [
            file("both.txt", 10, synced + MINUTE),
            file("left-only-change.txt", 10, synced + MINUTE),
            file("same-bytes.txt", 4, synced + MINUTE),
        ];
        let right = [
            file("both.txt", 12, synced + 2 * MINUTE),
            file("left-only-change.txt", 12, synced - MINUTE),
            file("same-bytes.txt", 4, synced + 2 * MINUTE),
        ];
        let by = CompareBy {
            contents: true,
            ..BY_SIZE_AND_DATE
        };
        let rows = compare(&left, &right, by, Some(synced), &mut |path| {
            Some(path == "same-bytes.txt")
        });
        assert_eq!(
            states(&rows),
            [
                "both.txt: Conflict",
                "left-only-change.txt: LeftNewer",
                "same-bytes.txt: Same",
            ]
        );
        // Never copied, whichever way the sync goes.
        for direction in [
            SyncDirection::LeftToRight,
            SyncDirection::RightToLeft,
            SyncDirection::Both,
        ] {
            assert!(
                sync_plan(&rows, direction)
                    .iter()
                    .all(|a| a.path != "both.txt"),
                "{direction:?}"
            );
        }
        // Without a sync to go by, the newer file wins.
        let rows = compare(&left, &right, by, None, &mut |path| {
            Some(path == "same-bytes.txt")
        });
        assert_eq!(rows[0].state, CompareState::RightNewer);
    }

    #[test]
    fn only_a_both_ways_sync_of_folders_left_agreeing_settles_the_pair() {
        let row = |state| CompareRow {
            path: "x".to_owned(),
            state,
            left: None,
            right: None,
            items_inside: 0,
            bytes_inside: 0,
        };
        let clean = [
            row(CompareState::LeftOnly),
            row(CompareState::RightNewer),
            row(CompareState::Same),
        ];
        assert!(settles(&clean, SyncDirection::Both));
        // One way leaves what is only or newer on the other side.
        assert!(!settles(&clean, SyncDirection::LeftToRight));
        assert!(!settles(&clean, SyncDirection::RightToLeft));
        // A conflict or a difference without a newer side is left as it is.
        for left_alone in [CompareState::Conflict, CompareState::Different] {
            let rows = [row(CompareState::LeftOnly), row(left_alone)];
            assert!(!settles(&rows, SyncDirection::Both), "{left_alone:?}");
        }
    }

    #[test]
    fn left_to_right_copies_missing_and_newer_only() {
        let left = [
            file("missing.txt", 3, T),
            folder("new-folder"),
            file(r"new-folder\a.txt", 4, T),
            file("newer.txt", 7, T + MINUTE),
            file("older.txt", 7, T),
            file("odd.txt", 2, T),
            file("same.txt", 1, T),
        ];
        let right = [
            file("extra.txt", 3, T),
            file("newer.txt", 6, T),
            file("older.txt", 6, T + MINUTE),
            file("odd.txt", 5, T),
            file("same.txt", 1, T),
        ];
        let rows = compare(&left, &right, BY_SIZE_AND_DATE, None, &mut unread);
        let plan = sync_plan(&rows, SyncDirection::LeftToRight);
        let copies = |plan: &[SyncAction]| {
            plan.iter()
                .map(|a| {
                    let way = if a.to_right { "->" } else { "<-" };
                    let how = if a.replaces { " replaces" } else { "" };
                    format!(
                        "{way} {}{how} ({} items, {} bytes)",
                        a.path, a.items, a.bytes
                    )
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            copies(&plan),
            [
                "-> missing.txt (1 items, 3 bytes)",
                "-> new-folder (2 items, 4 bytes)",
                "-> newer.txt replaces (1 items, 7 bytes)",
            ]
        );
        assert_eq!(
            copies(&sync_plan(&rows, SyncDirection::RightToLeft)),
            [
                "<- extra.txt (1 items, 3 bytes)",
                "<- older.txt replaces (1 items, 6 bytes)"
            ]
        );
        assert_eq!(sync_plan(&rows, SyncDirection::Both).len(), 5);
    }
}

//! Compressing as a job (DESIGN Part II "Archives": "Compress to zip or 7z…", and the
//! one-click "Compress to "<name>.zip"" and ".7z"), made only on the local disk, through a
//! partial file that takes the archive's name only once it is whole.

use std::fs;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;

use files_archive::{ArchiveError, NewArchive, Pack, pack, plan_pack};
use files_core::{ErrorCode, IpcError};
use files_win::DriveKind;

use crate::ask::ClashKind;
use crate::clash::{item_info, keep_both_name};
use crate::copy::{failure_of, move_over, partial_path, state_of};
use crate::journal::{Journal, OpRecord, now_ms};
use crate::undo::{Created, UndoStep};
use crate::{Answer, DiskId, ItemInfo, JobCtx, JobState, JobSummary, JobWork, Question};

/// The footer of the Compress dialog, and the refusal it warns of (Part II).
const LOCAL_ONLY: &str = "Files makes archives only on the local disk.";

/// Why no archive can be made in `folder`, on a drive of `kind`; None when one can. A
/// share or a network drive is refused: archives are made only on the local disk.
pub fn compress_refusal(folder: &Path, kind: DriveKind) -> Option<IpcError> {
    let is_share = matches!(
        folder.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    );
    (is_share || kind == DriveKind::Network)
        .then(|| IpcError::new(ErrorCode::Unsupported, LOCAL_ONLY))
}

/// Makes one archive of the chosen items.
pub struct CompressJob {
    sources: Vec<PathBuf>,
    folder: PathBuf,
    name: String,
    kind: NewArchive,
    journal: Option<Arc<Journal>>,
}

impl CompressJob {
    /// The archive `name` (its ending included) of `sources`, made in `folder`.
    pub fn new(sources: Vec<PathBuf>, folder: PathBuf, name: String, kind: NewArchive) -> Self {
        Self {
            // In `\\?\` form, as is every path read from them, so `nul` or `a.` is what
            // goes in, and the archive lands in `x.`, never where a plain path would
            // reach (B-19).
            sources: sources.iter().map(|s| files_win::verbatim(s)).collect(),
            folder: files_win::verbatim(&folder),
            name,
            kind,
            journal: None,
        }
    }

    /// Records the finished job, and how to undo it, in `journal`.
    pub fn journal(mut self, journal: Arc<Journal>) -> Self {
        self.journal = Some(journal);
        self
    }

    fn whole(&self, ctx: &mut JobCtx, made: &mut Option<PathBuf>) -> Result<JobSummary, IpcError> {
        // Before anything touches the folder: a share is never asked about. Only the
        // drive counts, which the plain form names as well.
        let kind = files_win::drive_kind(&files_win::plain(&self.folder));
        if let Some(refusal) = compress_refusal(&self.folder, kind) {
            return Err(refusal);
        }
        ctx.set_state(JobState::Counting);
        ctx.list(self.sources.iter().map(|s| label_of(s)), self.sources.len());
        let planned = plan_pack(&self.sources).map_err(failure)?;
        let items = planned.entries.len() as u64;
        let bytes = planned.entries.iter().map(|e| e.size).sum();
        ctx.set_totals(items, bytes);
        let wanted = self.folder.join(&self.name);
        let Some((out, replace)) = settle(&wanted, ctx)? else {
            return Ok(JobSummary {
                items_done: 0,
                items_skipped: items,
                bytes_done: 0,
            });
        };
        ctx.set_state(JobState::Running);
        let partial = partial_path(&out);
        let mut hooks = Hooks {
            ctx: &mut *ctx,
            done: 0,
            bytes: 0,
            current: String::new(),
        };
        let packed = pack(
            &planned.entries,
            &partial,
            self.kind,
            files_win::utc_offset_minutes_at,
            &mut hooks,
        );
        let (done, bytes_done) = (hooks.done, hooks.bytes);
        if let Err(halt) = packed {
            let _ = fs::remove_file(&partial);
            return Err(match halt {
                Halt::Archive(e) => failure(e),
                Halt::Job(e) => e,
            });
        }
        let named = if replace {
            move_over(&partial, &out)
        } else {
            files_win::move_path(&partial, &out)
        };
        if let Err(e) = named {
            let _ = fs::remove_file(&partial);
            return Err(e.into());
        }
        // A replaced archive can't come back, so a replace isn't undone.
        if !replace {
            *made = Some(out);
        }
        Ok(JobSummary {
            items_done: done,
            items_skipped: planned.links_left_out as u64,
            bytes_done,
        })
    }
}

impl JobWork for CompressJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        let started_ms = now_ms();
        let mut made = None;
        let result = self.whole(ctx, &mut made);
        if let Some(journal) = &self.journal {
            record(journal, self, made.as_deref(), &result, started_ms);
        }
        result
    }

    fn disks(&self) -> Vec<DiskId> {
        let mut folders: Vec<&Path> = self.sources.iter().filter_map(|s| s.parent()).collect();
        folders.push(&self.folder);
        folders.sort();
        folders.dedup();
        folders
            .into_iter()
            .map(|f| DiskId(files_win::disk_of(f).unwrap_or_else(|| f.display().to_string())))
            .collect()
    }
}

/// The archive's name taken: asked, as a copy's clash is. Where it goes and whether it
/// replaces what is there; None when skipped.
fn settle(wanted: &Path, ctx: &mut JobCtx) -> Result<Option<(PathBuf, bool)>, IpcError> {
    let Ok(target) = item_info(wanted) else {
        return Ok(Some((wanted.to_path_buf(), false)));
    };
    let source = ItemInfo {
        name: label_of(wanted),
        is_dir: false,
        size: None,
        modified_ms: now_ms(),
    };
    let kind = if target.is_dir {
        ClashKind::Mixed
    } else {
        ClashKind::Files
    };
    // One archive, so one question: its "for all" has nothing left to answer.
    let given = ctx.ask(Question::Clash { source, target })?;
    Ok(match (given.answer, kind) {
        (Answer::Replace, ClashKind::Files) => Some((wanted.to_path_buf(), true)),
        (Answer::KeepBoth, _) => {
            let folder = wanted.parent().unwrap_or(wanted);
            let name = label_of(wanted);
            let free = keep_both_name(&name, &|n| fs::symlink_metadata(folder.join(n)).is_ok());
            Some((folder.join(free), false))
        }
        _ => None,
    })
}

/// An archive's failure in words: they're said in full where it happens.
fn failure(e: ArchiveError) -> IpcError {
    match e {
        ArchiveError::Unwritable(why) => IpcError::new(ErrorCode::AccessDenied, why),
        other => IpcError::new(ErrorCode::Internal, other.to_string()),
    }
}

/// Why the packing stopped: the archive's own failure, or the job's (Stop).
enum Halt {
    Archive(ArchiveError),
    Job(IpcError),
}

impl From<ArchiveError> for Halt {
    fn from(e: ArchiveError) -> Self {
        Halt::Archive(e)
    }
}

impl From<IpcError> for Halt {
    fn from(e: IpcError) -> Self {
        Halt::Job(e)
    }
}

struct Hooks<'a> {
    ctx: &'a mut JobCtx,
    done: u64,
    bytes: u64,
    current: String,
}

impl Pack for Hooks<'_> {
    type Error = Halt;

    fn adding(&mut self, label: &str) -> Result<(), Halt> {
        self.ctx.checkpoint()?;
        label.clone_into(&mut self.current);
        self.ctx.progress(self.done, self.bytes, Some(label));
        self.done += 1;
        Ok(())
    }

    fn wrote(&mut self, bytes: u64) -> Result<(), Halt> {
        self.bytes += bytes;
        self.ctx
            .progress(self.done, self.bytes, Some(&self.current));
        self.ctx.checkpoint()?;
        Ok(())
    }
}

/// Writes the finished job to the journal: its `ops` row, and the step undoing the
/// archive it made. A journal that can't be written costs undo, not the job.
fn record(
    journal: &Journal,
    job: &CompressJob,
    made: Option<&Path>,
    result: &Result<JobSummary, IpcError>,
    started_ms: i64,
) {
    let steps: Vec<UndoStep> = made
        .and_then(|archive| Created::of(archive).ok())
        .map(|created| UndoStep::Copy {
            created: vec![created],
        })
        .into_iter()
        .collect();
    let summary = result.as_ref().ok();
    let op = OpRecord {
        kind: "compress".to_owned(),
        state: state_of(result).to_owned(),
        started_ms,
        finished_ms: now_ms(),
        items: job.sources.len() as u64,
        done: summary.map_or(0, |s| s.items_done),
        skipped: summary.map_or(0, |s| s.items_skipped),
        failed: failure_of(result),
        summary: format!("“{}”", job.name),
    };
    if let Err(e) = journal.record(&op, &steps) {
        tracing::warn!(
            "the undo journal missed a compress: {}",
            e.detail.unwrap_or(e.message)
        );
    }
}

fn label_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || files_win::plain(path).display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

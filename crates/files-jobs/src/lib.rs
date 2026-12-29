#![forbid(unsafe_code)]
//! The job queue (DESIGN 6, D-33): every file operation runs as a job; jobs that touch the
//! same hard disk run one after another, and a job asks its questions through its progress.
//!
//! 64-bit counts carry `#[specta(type = u32)]` only so TypeScript sees a number, as the
//! app's listing DTOs do; JavaScript holds them exactly up to 2^53.

mod admin;
mod admin_client;
mod ask;
mod batch_rename;
mod clash;
mod compress_job;
mod copy;
mod create;
mod delete;
mod extract_job;
mod held;
mod journal;
mod leftovers;
mod queue;
mod rename;
mod sync;
mod undo;

use files_core::IpcError;
use serde::{Deserialize, Serialize};

pub use admin::perform;
pub use admin_client::{AdminHelper, Elevator, LaunchedHelper, Launcher, accept_helper, launch};
pub use batch_rename::{
    BatchRenameJob, DEFAULT_FIND, DEFAULT_PATTERN, RenameItem, RenameOutcome, RenamePlan, Rule,
    RuleError, plan_on_disk, plan_renames, plan_renames_beside,
};
pub use compress_job::{CompressJob, compress_refusal};
pub use copy::{CopyEnv, CopyFn, CopyJob, CopyMode};
pub use create::{NewContent, NewFile, new_file, new_folder};
pub use delete::{DeleteEnv, DeleteJob, NoBinReason, bin_refusal};
pub use extract_job::{ExtractInto, ExtractJob, ExtractSource, Limits, own_folder_name};
pub use held::{Checked, Held, HeldBy, what_holds};
pub use journal::{Journal, OpRecord, now_ms};
pub use leftovers::partials_in;
pub use queue::{JobCtx, Queue};
pub use rename::rename;
pub use sync::{
    CompareBy, CompareRow, CompareState, SyncAction, SyncDirection, SyncEntry, SyncEnv, SyncJob,
    compare, list_tree, same_contents, sync_plan,
};
pub use undo::{BinItemRecord, Created, Moved, Replaced, UndoPlan, UndoStep, undo};

/// One job, unique for the life of the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
pub struct JobId(#[specta(type = u32)] pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum JobState {
    /// Queued: not started yet, or waiting for a hard disk another job holds.
    Starting,
    Counting,
    Running,
    WaitingForAnswer,
    Paused,
    Done,
    Failed,
    Cancelled,
}

/// One side of a clash, as the dialog shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ItemInfo {
    pub name: String,
    pub is_dir: bool,
    #[specta(type = Option<u32>)]
    pub size: Option<u64>,
    #[specta(type = u32)]
    pub modified_ms: i64,
}

/// What a job asks before it goes on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Question {
    /// The target's name is taken.
    Clash { source: ItemInfo, target: ItemInfo },
    /// One item failed; `error.adminWouldHelp` offers "Retry as admin".
    Failed { item: String, error: IpcError },
    /// An archive unpacks past 20 GB, or to more than 100 times its size, as a zip bomb
    /// does: asked before anything is written (Extract anyway, or Skip it).
    BigUnpack {
        archive: String,
        /// Bytes it says it unpacks to.
        #[specta(type = u32)]
        total: u64,
        /// How many times its own size that is.
        #[specta(type = u32)]
        ratio: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum Answer {
    Replace,
    Skip,
    KeepBoth,
    Merge,
    Retry,
    RetryAsAdmin,
    Wait,
    /// A big unpack goes ahead (Question::BigUnpack).
    ExtractAnyway,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct AnswerDto {
    pub answer: Answer,
    /// The same answer for every remaining question of this kind in this job.
    pub for_all: bool,
}

/// How a finished job went: "N items, done, skipped".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct JobSummary {
    #[specta(type = u32)]
    pub items_done: u64,
    #[specta(type = u32)]
    pub items_skipped: u64,
    #[specta(type = u32)]
    pub bytes_done: u64,
}

/// Where a job is: sent on every change of state, and at most every 100 ms while only
/// its counts move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct JobProgress {
    pub job: JobId,
    /// Rises with every progress of this job, so the UI can drop one that arrives late.
    #[specta(type = u32)]
    pub seq: u64,
    pub state: JobState,
    #[specta(type = u32)]
    pub items_done: u64,
    #[specta(type = u32)]
    pub items_total: u64,
    #[specta(type = u32)]
    pub bytes_done: u64,
    #[specta(type = u32)]
    pub bytes_total: u64,
    /// The item being worked on.
    pub current: Option<String>,
    /// Set while `state` is `WaitingForAnswer`.
    pub question: Option<Question>,
    /// Why the job failed, once `state` is `Failed`.
    pub error: Option<IpcError>,
    /// How it went, once `state` is `Done`.
    pub summary: Option<JobSummary>,
    /// The job's first items by name, for its card's list (at most `LISTED`).
    pub listed: Vec<String>,
    /// How many items the list leaves out: "and N more".
    #[specta(type = u32)]
    pub listed_more: u64,
}

/// How many of a job's items its card lists by name.
pub const LISTED: usize = 50;

impl JobProgress {
    fn new(job: JobId, seq: u64, state: JobState) -> Self {
        Self {
            job,
            seq,
            state,
            items_done: 0,
            items_total: 0,
            bytes_done: 0,
            bytes_total: 0,
            current: None,
            question: None,
            error: None,
            summary: None,
            listed: Vec::new(),
            listed_more: 0,
        }
    }
}

/// A physical disk a job reads or writes, so two volumes on one hard disk share its turn.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DiskId(pub String);

/// The work of one job, run on a thread of its own.
pub trait JobWork: Send {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError>;

    /// The disks it touches. It starts once no running job holds any of them that is a
    /// hard disk.
    fn disks(&self) -> Vec<DiskId>;
}

//! File operations (DESIGN 7.2; Part II "file operations"): copy, move and delete run as
//! jobs, started here, answered, paused, resumed or cancelled, their progress streaming
//! over the job's channel; a new folder or file and a rename are done at once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use files_core::{ErrorCode, IpcError};
use files_jobs::{
    AnswerDto, CopyJob, CopyMode, Created, DeleteJob, JobId, JobProgress, JobState, JobWork,
    Journal, LinksMode, NewContent, NewFile, OpRecord, UndoPlan, UndoStep,
};
use files_jobs::{NoBinReason, bin_refusal};
use files_shell::ShellNewItem;
use files_vfs::EntryId;
use files_win::ShellNewKind;
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri::ipc::Channel;
use tauri_specta::Event;

use crate::AppState;
use crate::commands::listing::{TabId, TabKey};

#[derive(Debug, Deserialize, specta::Type)]
pub struct FolderRequest {
    pub folder: String,
}

/// A new file: a name of its own (New…), a type from the New submenu or New text file,
/// or both.
#[derive(Debug, Deserialize, specta::Type)]
pub struct NewFileRequest {
    pub folder: String,
    pub name: Option<String>,
    /// ".txt": the shell's "New" type to make, named after the type unless `name` says.
    pub extension: Option<String>,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct RenameRequest {
    pub path: String,
    pub name: String,
}

/// One item of the New submenu.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ShellNewItemDto {
    pub extension: String,
    pub label: String,
    /// Shown flagged: making one would run a program, which Files doesn't do.
    pub could_run_a_program: bool,
}

/// Makes "New folder", or the lowest free "New folder (N)", in `folder`; its name.
#[tauri::command(async)]
pub fn ops_new_folder(
    state: tauri::State<'_, AppState>,
    request: FolderRequest,
) -> Result<String, IpcError> {
    let folder = full_path(&request.folder)?;
    let name = files_jobs::new_folder(&folder)?;
    let step = UndoStep::MakeFolder {
        path: folder.join(&name),
    };
    record_now(&state.journal, "new folder", step, &name);
    Ok(name)
}

/// Makes a new file in `folder`; its name.
#[tauri::command(async)]
pub fn ops_new_file(
    state: tauri::State<'_, AppState>,
    request: NewFileRequest,
) -> Result<String, IpcError> {
    let folder = full_path(&request.folder)?;
    let file = match (request.name, request.extension) {
        (Some(name), None) => NewFile::named(name, NewContent::Empty),
        (name, Some(extension)) => {
            let item = files_shell::shellnew_items(&[])
                .into_iter()
                .find(|i| i.extension.eq_ignore_ascii_case(&extension));
            // A type the shell doesn't register (.txt on some PCs) makes an empty file.
            let (label, content) = match &item {
                Some(item) => (item.label.clone(), content_of(item)?),
                None => (files_shell::type_name(&extension), NewContent::Empty),
            };
            match name {
                Some(name) => NewFile::named(name, content),
                None => NewFile::default_named(default_name(&label, &extension), content),
            }
        }
        (None, None) => {
            return Err(IpcError::new(
                ErrorCode::Invalid,
                "A new file needs a name or a type.",
            ));
        }
    };
    let name = files_jobs::new_file(&folder, &file)?;
    if let Ok(created) = Created::of(&folder.join(&name)) {
        let step = UndoStep::Copy {
            created: vec![created],
        };
        record_now(&state.journal, "new file", step, &name);
    }
    Ok(name)
}

/// Renames `path` in its folder; the new path.
#[tauri::command(async)]
pub fn ops_rename(
    state: tauri::State<'_, AppState>,
    request: RenameRequest,
) -> Result<String, IpcError> {
    let from = full_path(&request.path)?;
    // A preview handler given this path holds the file its own way (13A fix X5).
    crate::commands::preview::release(std::slice::from_ref(&from));
    let to = files_jobs::rename(&from, &request.name)?;
    let shown = to.display().to_string();
    record_now(
        &state.journal,
        "rename",
        UndoStep::Rename { from, to },
        &request.name,
    );
    Ok(shown)
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UndoRequest {
    /// "Undo rename": the newest rename only; otherwise the newest of anything (Ctrl+Z).
    pub only_rename: bool,
}

/// What undo did, in words, and the job finishing it when it needs one.
#[derive(Debug, Serialize, specta::Type)]
pub struct UndoOutcome {
    pub message: String,
    pub job: Option<JobId>,
}

/// Undoes the newest operation (DESIGN B-8). What goes to the bin, or moves back across
/// volumes, runs as a job on `channel`; the step counts as undone once that job is done.
#[tauri::command(async)]
pub fn ops_undo(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    request: UndoRequest,
    channel: Channel<JobProgress>,
) -> Result<UndoOutcome, IpcError> {
    let journal = &state.journal;
    let newest = if request.only_rename {
        journal.newest_undoable_rename()?
    } else {
        journal.newest_undoable()?
    };
    let Some((id, step)) = newest else {
        let message = if request.only_rename {
            "No rename to undo."
        } else {
            "Nothing to undo."
        };
        return Ok(UndoOutcome {
            message: message.to_owned(),
            job: None,
        });
    };
    let what = describe(&step);
    // One undo of a step at a time: Ctrl+Z again while this one's jobs run would take
    // this same newest step, not yet marked undone, and start it again.
    if !journal.claim_undo(id) {
        return Ok(UndoOutcome {
            message: format!("Still undoing {what}. Wait for it to finish."),
            job: None,
        });
    }
    let plan = match undo_now(&step) {
        Ok(plan) => plan,
        Err(e) => {
            journal.release_undo(id);
            return Err(e);
        }
    };
    let works: Vec<Box<dyn JobWork>> = match plan {
        UndoPlan::Done => Vec::new(),
        UndoPlan::ToBin(paths) if paths.is_empty() => Vec::new(),
        UndoPlan::ToBin(paths) => vec![Box::new(DeleteJob::to_bin(paths))],
        UndoPlan::MoveBack(groups) => groups
            .into_iter()
            .map(|(items, into)| {
                Box::new(CopyJob::new(items, into, CopyMode::Move)) as Box<dyn JobWork>
            })
            .collect(),
    };
    if works.is_empty() {
        let marked = journal.mark_undone(id);
        journal.release_undo(id);
        // A pane showing the Captures place has no watch to see what came back (B-12).
        crate::commands::capture::captures_changed(&app);
        marked?;
        return Ok(UndoOutcome {
            message: format!("Undid {what}."),
            job: None,
        });
    }
    // Undone once every job the step needs is done; free to try again once all have
    // ended, however they ended.
    let left = Arc::new(AtomicUsize::new(works.len()));
    let running = Arc::new(AtomicUsize::new(works.len()));
    let mut first = None;
    for work in works {
        let (journal, left, running, channel, told) = (
            Arc::clone(journal),
            Arc::clone(&left),
            Arc::clone(&running),
            channel.clone(),
            app.clone(),
        );
        let sink = job_sink(&app, "Undo", channel, move |progress: &JobProgress| {
            if progress.state == JobState::Done
                && left.fetch_sub(1, Ordering::SeqCst) == 1
                && let Err(e) = journal.mark_undone(id)
            {
                tracing::warn!(problem = %e.message, "an undo finished but couldn't be marked");
            }
            let ended = matches!(
                progress.state,
                JobState::Done | JobState::Failed | JobState::Cancelled
            );
            if ended {
                crate::commands::capture::captures_changed(&told);
            }
            if ended && running.fetch_sub(1, Ordering::SeqCst) == 1 {
                journal.release_undo(id);
            }
        });
        first.get_or_insert(state.jobs.start(work, sink));
    }
    Ok(UndoOutcome {
        message: format!("Undoing {what}."),
        job: first,
    })
}

/// Undoes `step` as far as it can at once: what is left is a job's. Every handler showing
/// what it changes is unloaded first, the bin's and the move back's jobs included, as
/// they work on the step's own paths (13A second round, Y5).
fn undo_now(step: &UndoStep) -> Result<UndoPlan, IpcError> {
    crate::commands::preview::release(&changed_by_undo(step));
    files_jobs::undo(step)
}

/// Every path undoing `step` changes: what it renames or moves back (both ends), what
/// goes to the bin, and what comes back from it.
fn changed_by_undo(step: &UndoStep) -> Vec<PathBuf> {
    let both_ends = |moved: &[files_jobs::Moved]| {
        moved
            .iter()
            .flat_map(|m| [m.to.clone(), m.from.clone()])
            .collect()
    };
    match step {
        UndoStep::Rename { from, to } => vec![to.clone(), from.clone()],
        UndoStep::Renames { renamed } => both_ends(renamed),
        UndoStep::Move { moved } => both_ends(moved),
        UndoStep::Copy { created } => created.iter().map(|c| c.path.clone()).collect(),
        UndoStep::MakeFolder { path } => vec![path.clone()],
        UndoStep::Bin { items } => items.iter().map(|i| i.original.clone()).collect(),
        UndoStep::Sync { created, replaced } => created
            .iter()
            .map(|c| c.path.clone())
            .chain(replaced.iter().map(|r| r.copy.path.clone()))
            .collect(),
    }
}

/// What a step undoes, in words: "the rename of “a.txt” to “b.txt”".
fn describe(step: &UndoStep) -> String {
    let name = |p: &Path| {
        p.file_name().map_or_else(
            || p.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        )
    };
    let things = |paths: Vec<&Path>| match paths.as_slice() {
        [one] => format!("“{}”", name(one)),
        many => format!("{} items", many.len()),
    };
    match step {
        UndoStep::Rename { from, to } => {
            format!("the rename of “{}” to “{}”", name(from), name(to))
        }
        UndoStep::Move { moved } => format!(
            "the move of {}",
            things(moved.iter().map(|m| m.to.as_path()).collect())
        ),
        UndoStep::Copy { created } => format!(
            "making {}",
            things(created.iter().map(|c| c.path.as_path()).collect())
        ),
        UndoStep::MakeFolder { path } => format!("making the folder “{}”", name(path)),
        UndoStep::Bin { items } => format!(
            "the delete of {}",
            things(items.iter().map(|i| i.original.as_path()).collect())
        ),
        UndoStep::Renames { renamed } => match renamed.as_slice() {
            [one] => format!("the rename of “{}” to “{}”", name(&one.from), name(&one.to)),
            many => format!("renaming {} items", many.len()),
        },
        UndoStep::Sync { created, replaced } => format!(
            "the sync of {}",
            things(
                created
                    .iter()
                    .map(|c| c.path.as_path())
                    .chain(replaced.iter().map(|r| r.copy.path.as_path()))
                    .collect()
            )
        ),
    }
}

/// Records an operation done at once with the step undoing it; a journal that can't be
/// written costs undo, not the operation.
pub(crate) fn record_now(journal: &Journal, kind: &str, step: UndoStep, name: &str) {
    let now = files_jobs::now_ms();
    let op = OpRecord {
        kind: kind.to_owned(),
        state: "done".to_owned(),
        started_ms: now,
        finished_ms: now,
        items: 1,
        done: 1,
        skipped: 0,
        failed: None,
        summary: format!("“{name}”"),
    };
    if let Err(e) = journal.record(&op, &[step]) {
        tracing::warn!(problem = %e.message, "the undo journal missed a {kind}");
    }
}

/// The New submenu: the shell's "New" types, less those `[new_menu] hidden` names.
#[tauri::command(async)]
pub fn shellnew_list(state: tauri::State<'_, AppState>) -> Result<Vec<ShellNewItemDto>, IpcError> {
    let hidden = state.settings.config().new_menu.hidden.clone();
    Ok(files_shell::shellnew_items(&hidden)
        .into_iter()
        .map(|i| ShellNewItemDto {
            could_run_a_program: i.could_run_a_program(),
            extension: i.extension,
            label: i.label,
        })
        .collect())
}

/// "New Text Document.txt": a new file is named after its type, as Explorer names it.
fn default_name(label: &str, extension: &str) -> String {
    format!("New {label}{extension}")
}

/// What a new file of a shell type holds. One that would run a program is refused.
fn content_of(item: &ShellNewItem) -> Result<NewContent, IpcError> {
    match &item.kind {
        ShellNewKind::NullFile => Ok(NewContent::Empty),
        ShellNewKind::Data(bytes) => Ok(NewContent::Bytes(bytes.clone())),
        ShellNewKind::FileName(name) => files_shell::template_path(name)
            .map(NewContent::CopyOf)
            .ok_or_else(|| {
                IpcError::new(
                    ErrorCode::NotFound,
                    format!(
                        "The template for a new {}, “{name}”, isn't there.",
                        item.label
                    ),
                )
            }),
        ShellNewKind::Command(_) | ShellNewKind::Handler(_) => Err(IpcError::new(
            ErrorCode::Unsupported,
            format!(
                "A new {} would run a program, so Files doesn't make one.",
                item.label
            ),
        )),
    }
}

/// What an operation acts on.
#[derive(Debug, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Items {
    /// Full paths, as the clipboard or a drop gives them.
    Paths { paths: Vec<String> },
    /// What is chosen in a tab of this window, or, while nothing is, the row under its
    /// cursor, named by its id in the listing `generation` (DESIGN D-13: only Rust knows
    /// every row).
    Chosen {
        tab: TabId,
        #[specta(type = u32)]
        generation: u64,
        cursor: Option<EntryId>,
    },
}

/// What a job is to do.
#[derive(Debug, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OpSpec {
    /// Copies or moves files and folders into the folder `target`.
    Copy {
        items: Items,
        target: String,
        mode: CopyMode,
    },
    /// Deletes files and folders: to the Recycle Bin, or permanently.
    Delete { items: Items, permanently: bool },
}

/// The chosen rows of a tab as full paths: (tab, generation, cursor) in, paths out.
pub(crate) type Chosen<'a> =
    &'a dyn Fn(TabId, u64, Option<EntryId>) -> Result<Vec<PathBuf>, IpcError>;

#[derive(Debug, Deserialize, specta::Type)]
pub struct OpsStartRequest {
    pub spec: OpSpec,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct OpsAnswerRequest {
    pub job: JobId,
    /// The seq of the progress whose question this answers.
    #[specta(type = u32)]
    pub seq: u64,
    pub answer: AnswerDto,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct JobRequest {
    pub job: JobId,
}

/// Queues a job; its progress, questions included, arrives on `channel`. Off the main
/// thread: the target's check touches the disk, and a network folder can be slow.
#[tauri::command(async)]
pub fn ops_start(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: OpsStartRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let chosen = |tab, generation, cursor| {
        let key = TabKey {
            window: window.label().to_owned(),
            tab,
        };
        state.panes.chosen(&key, generation, cursor)
    };
    let word = job_word(&request.spec);
    // A copy within this PC (a remote one goes through RemoteJob).
    let links = links_for_copy(false, &state.settings.config().copying.links);
    let work = job_of(
        request.spec,
        &chosen,
        Some(Arc::clone(&state.journal)),
        links,
    )?;
    let started = Instant::now();
    let app = window.app_handle().clone();
    let focus = app.clone();
    let sink = job_sink(&app, word, channel, move |progress: &JobProgress| {
        if started.elapsed() > LONG_JOB
            && let Some(lines) = toast_lines(word, progress)
            && !focus
                .webview_windows()
                .values()
                .any(|w| w.is_focused().unwrap_or(false))
        {
            toast_job_end(lines);
        }
    });
    Ok(state.jobs.start(work, sink))
}

/// What a job does, in a word, and its latest progress: its card, in any window.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RunningJob {
    pub word: String,
    pub progress: JobProgress,
}

/// Every job's latest progress while it runs, so any window, one that opens or reloads
/// included, shows its card and can answer its question (final review I7).
#[derive(Default)]
pub struct RunningJobs {
    latest: Mutex<HashMap<JobId, RunningJob>>,
}

impl RunningJobs {
    /// Keeps `progress` unless a newer one of that job is kept; an ended job leaves.
    pub fn update(&self, word: &str, progress: &JobProgress) {
        let mut latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        if matches!(
            progress.state,
            JobState::Done | JobState::Failed | JobState::Cancelled
        ) {
            latest.remove(&progress.job);
            return;
        }
        let is_newer = latest
            .get(&progress.job)
            .is_none_or(|kept| kept.progress.seq < progress.seq);
        if is_newer {
            latest.insert(
                progress.job,
                RunningJob {
                    word: word.to_owned(),
                    progress: progress.clone(),
                },
            );
        }
    }

    /// The jobs still running, oldest first.
    pub fn list(&self) -> Vec<RunningJob> {
        let latest = self.latest.lock().unwrap_or_else(PoisonError::into_inner);
        let mut listed: Vec<RunningJob> = latest.values().cloned().collect();
        listed.sort_by_key(|r| r.progress.job.0);
        listed
    }
}

/// Sent to every window with each progress of every job.
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct JobChanged {
    pub job: RunningJob,
}

/// A job's progress: to `channel` (the window that started it, at once), to every window
/// as JobChanged, and to the running list; `also` first sees each one.
pub(crate) fn job_sink(
    app: &tauri::AppHandle,
    word: &'static str,
    channel: Channel<JobProgress>,
    also: impl Fn(&JobProgress) + Send + Sync + 'static,
) -> Arc<dyn Fn(JobProgress) + Send + Sync> {
    let app = app.clone();
    Arc::new(move |progress: JobProgress| {
        also(&progress);
        app.state::<AppState>().running_jobs.update(word, &progress);
        let changed = JobChanged {
            job: RunningJob {
                word: word.to_owned(),
                progress: progress.clone(),
            },
        };
        if let Err(e) = changed.emit(&app) {
            tracing::warn!(error = %e, "a job's progress didn't reach the windows");
        }
        // A window that closed takes its channel with it; the job still finishes.
        let _ = channel.send(progress);
    })
}

/// A partial file a copy left when Files last stopped before it ended.
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct LeftPartial {
    pub path: String,
    #[specta(type = u32)]
    pub size: u64,
}

/// The partial files copies left when Files last stopped before they ended (DESIGN
/// 9.2), listed once a start. Off the window's thread: it walks the copies' targets.
#[tauri::command(async)]
pub fn partials_left(state: tauri::State<'_, AppState>) -> Vec<LeftPartial> {
    let targets = std::mem::take(
        &mut *state
            .leftovers
            .lock()
            .unwrap_or_else(PoisonError::into_inner),
    );
    files_jobs::partials_in(&targets)
        .into_iter()
        .map(|(path, size)| LeftPartial {
            path: path.to_string_lossy().into_owned(),
            size,
        })
        .collect()
}

/// A file named `….files-partial`: what Delete takes from the leftovers, and nothing else.
fn is_partial_file(path: &Path) -> bool {
    path.to_string_lossy().ends_with(".files-partial")
        && std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct PartialsRequest {
    pub paths: Vec<String>,
}

/// Delete: the listed partial files go for good (they're unfinished copies, not your
/// originals); anything else listed is left. How many went.
#[tauri::command(async)]
pub fn partials_delete(request: PartialsRequest) -> Result<u32, IpcError> {
    let mut gone = 0u32;
    for text in &request.paths {
        let path = full_path(text)?;
        if is_partial_file(&path) && std::fs::remove_file(&path).is_ok() {
            gone += 1;
        }
    }
    Ok(gone)
}

/// The jobs still running, for a window that opens or reloads.
#[tauri::command]
pub fn jobs_running(state: tauri::State<'_, AppState>) -> Vec<RunningJob> {
    state.running_jobs.list()
}

/// A job longer than this that ends while no Files window has the focus gets a Windows
/// toast (DESIGN B-24).
const LONG_JOB: Duration = Duration::from_secs(10);
/// Files' app id, as tauri.conf.json names it: the toast's sender.
const APP_ID: &str = "io.github.thejaydenproject.files";

/// What a job does, for its toast: Copy, Move or Delete.
fn job_word(spec: &OpSpec) -> &'static str {
    match spec {
        OpSpec::Copy {
            mode: CopyMode::Copy,
            ..
        } => "Copy",
        OpSpec::Copy {
            mode: CopyMode::Move,
            ..
        } => "Move",
        OpSpec::Delete { .. } => "Delete",
    }
}

fn items_word(count: u64) -> String {
    if count == 1 {
        "1 item".to_owned()
    } else {
        format!("{count} items")
    }
}

/// A finished job's toast, title and body; None until it ends, and for a cancelled job,
/// since you cancelled it.
fn toast_lines(word: &str, progress: &JobProgress) -> Option<(String, String)> {
    match progress.state {
        JobState::Done => {
            let summary = progress.summary.clone().unwrap_or_default();
            let mut body = format!("{} done", items_word(summary.items_done));
            if summary.items_skipped > 0 {
                body.push_str(&format!(", {} skipped", summary.items_skipped));
            }
            Some((format!("{word} finished"), body))
        }
        JobState::Failed => Some((
            format!("{word} failed"),
            progress
                .error
                .as_ref()
                .map(|e| e.message.clone())
                .unwrap_or_default(),
        )),
        _ => None,
    }
}

/// Registers Files' app id, which Windows needs to show a toast from an app with no Start
/// menu shortcut, with Files' icon for the toasts to show. IconUri names a file, so the
/// icon is kept in the cache folder. Run once, at start.
pub fn register_for_toasts(cache: &Path) {
    const ICON: &[u8] = include_bytes!("../../icons/128x128@2x.png");
    let icon = cache.join("app-icon.png");
    let is_current = std::fs::read(&icon).is_ok_and(|saved| saved == ICON);
    if !is_current
        && let Err(e) = std::fs::create_dir_all(cache).and_then(|()| std::fs::write(&icon, ICON))
    {
        tracing::warn!(error = %e, "Files' icon couldn't be saved for its toasts");
    }
    if let Err(e) = files_win::register_app_id(APP_ID, "Files", Some(&icon)) {
        tracing::warn!(error = %e, "Files' app id couldn't be registered for toasts");
    }
}

/// Sends the toast from a thread of its own (the app id is registered at start).
fn toast_job_end((title, body): (String, String)) {
    std::thread::spawn(move || {
        let _com = files_win::ComApartment::enter();
        if let Err(e) = files_win::show_toast(APP_ID, &title, &body) {
            tracing::warn!(error = %e, "the job's toast didn't show");
        }
    });
}

/// One finished job, as Finished jobs lists it (DESIGN Part II `ops.finished`).
#[derive(Debug, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FinishedJob {
    #[specta(type = u32)]
    pub id: i64,
    /// copy, move, delete, delete permanently
    pub kind: String,
    /// done, failed, cancelled
    pub state: String,
    #[specta(type = u32)]
    pub finished_ms: i64,
    #[specta(type = u32)]
    pub items: u64,
    #[specta(type = u32)]
    pub done: u64,
    #[specta(type = u32)]
    pub skipped: u64,
    pub failed: Option<String>,
    /// The first item, quoted, and how many more.
    pub summary: String,
}

/// Finished jobs…: the newest 200, newest first, from journal.db.
#[tauri::command]
pub fn jobs_finished(state: tauri::State<'_, AppState>) -> Result<Vec<FinishedJob>, IpcError> {
    Ok(state
        .journal
        .finished(files_jobs::FINISHED_KEPT)?
        .into_iter()
        .map(|(id, op)| FinishedJob {
            id,
            kind: op.kind,
            state: op.state,
            finished_ms: op.finished_ms,
            items: op.items,
            done: op.done,
            skipped: op.skipped,
            failed: op.failed,
            summary: op.summary,
        })
        .collect())
}

#[tauri::command]
pub fn ops_answer(
    state: tauri::State<'_, AppState>,
    request: OpsAnswerRequest,
) -> Result<(), IpcError> {
    state.jobs.answer(request.job, request.seq, request.answer);
    Ok(())
}

#[tauri::command]
pub fn ops_pause(state: tauri::State<'_, AppState>, request: JobRequest) -> Result<(), IpcError> {
    state.jobs.pause(request.job);
    Ok(())
}

#[tauri::command]
pub fn ops_resume(state: tauri::State<'_, AppState>, request: JobRequest) -> Result<(), IpcError> {
    state.jobs.resume(request.job);
    Ok(())
}

#[tauri::command]
pub fn ops_cancel(state: tauri::State<'_, AppState>, request: JobRequest) -> Result<(), IpcError> {
    state.jobs.cancel(request.job);
    Ok(())
}

/// The queue the app runs every job on (DESIGN D-33): a disk Windows can't place counts
/// as a hard disk, so its jobs take turns.
pub fn new_queue() -> files_jobs::Queue {
    files_jobs::Queue::new(|disk| files_win::seek_penalty(Path::new(&disk.0)).unwrap_or(true))
}

/// Why Open, Open with and a picture's viewer won't take a name only `\\?\` reaches.
pub(crate) const PROGRAMS_CANT_OPEN: &str =
    "Programs can't open it under that name: rename it first (F2).";

/// Why files with such a name aren't put on the clipboard or dragged out: other programs
/// read the plain path, which reaches the file beside it.
pub(crate) const OTHER_PROGRAMS_GET_ANOTHER: &str = "Other programs would get another file under that name: rename it first (F2), or use Copy Files (F7) or Move (F8).";

/// Refuses `paths` when one has a name only a `\\?\` path reaches, such as `nul` or `a.`,
/// anywhere along it (B-19): programs and the shell take plain paths, which would reach
/// another file, or none. The refusal names the rule, then `cannot`: what can't be done,
/// and what to do.
pub(crate) fn refuse_unreachable(paths: &[PathBuf], cannot: &str) -> Result<(), IpcError> {
    for path in paths {
        if let Some((name, problem)) = files_core::plain_path_problem_in(path) {
            return Err(IpcError::new(
                ErrorCode::Unsupported,
                format!("{} {cannot}", problem.explain(&name)),
            ));
        }
    }
    Ok(())
}

/// The paths an operation acts on; paths from the window must be full ones.
pub(crate) fn paths_of(items: Items, chosen: Chosen) -> Result<Vec<PathBuf>, IpcError> {
    let paths = match items {
        Items::Paths { paths } => paths
            .iter()
            .map(|p| full_path(p))
            .collect::<Result<Vec<_>, _>>()?,
        Items::Chosen {
            tab,
            generation,
            cursor,
        } => chosen(tab, generation, cursor)?,
    };
    if paths.is_empty() {
        return Err(IpcError::new(ErrorCode::Invalid, "Nothing was picked."));
    }
    Ok(paths)
}

/// The paths `items` names; a tab's chosen rows are resolved in `window`'s listing.
pub(crate) fn resolve(
    items: Items,
    window: &tauri::Window,
    state: &AppState,
) -> Result<Vec<PathBuf>, IpcError> {
    let chosen = |tab, generation, cursor| {
        let key = TabKey {
            window: window.label().to_owned(),
            tab,
        };
        state.panes.chosen(&key, generation, cursor)
    };
    paths_of(items, &chosen)
}

/// What a copy does with links: within this PC they're made as links, as always;
/// `copying.links` ("Links when copying between places") decides only between a server
/// and this PC.
pub(crate) fn links_for_copy(between_places: bool, setting: &str) -> LinksMode {
    if between_places {
        LinksMode::from_setting(setting)
    } else {
        LinksMode::Make
    }
}

/// The job a request asks for; a copy treats links as `links` says (`copying.links`).
fn job_of(
    spec: OpSpec,
    chosen: Chosen,
    journal: Option<Arc<Journal>>,
    links: LinksMode,
) -> Result<Box<dyn JobWork>, IpcError> {
    match spec {
        OpSpec::Copy {
            items,
            target,
            mode,
        } => {
            let sources = paths_of(items, chosen)?;
            let target = full_path(&target)?;
            // A typed target that is a file is said at once; one that isn't there is the
            // job's own question (make it, or shorten its path). Looked for through `\\?\`,
            // so a folder such as `x.` is found (B-19).
            let verbatim = files_win::verbatim(&target);
            if verbatim.exists() && !verbatim.is_dir() {
                return Err(IpcError::new(
                    ErrorCode::NotFound,
                    format!("There's no folder at “{}”.", target.display()),
                ));
            }
            // A preview handler given a path holds the file its own way (13A fix X5): a
            // copy onto a name taken replaces that file, and a move takes its sources too
            // (Y5).
            let mut changed: Vec<PathBuf> = sources
                .iter()
                .filter_map(|source| source.file_name().map(|name| target.join(name)))
                .collect();
            if mode == CopyMode::Move {
                changed.extend(sources.iter().cloned());
            }
            crate::commands::preview::release(&changed);
            let job = CopyJob::new(sources, target, mode).links(links);
            Ok(Box::new(match journal {
                Some(journal) => job.journal(journal),
                None => job,
            }))
        }
        OpSpec::Delete { items, permanently } => {
            let paths = paths_of(items, chosen)?;
            crate::commands::preview::release(&paths);
            let job = if permanently {
                DeleteJob::permanently(paths)
            } else {
                DeleteJob::to_bin(paths)
            };
            Ok(Box::new(match journal {
                Some(journal) => job.journal(journal),
                None => job,
            }))
        }
    }
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct ItemsRequest {
    pub items: Items,
}

/// How many items an operation acts on, and the one's name when it is one.
#[derive(Debug, Serialize, specta::Type)]
pub struct ItemsSummary {
    pub count: u32,
    pub name: Option<String>,
}

/// What Del asks about: the items an operation on `items` would act on now.
#[tauri::command(async)]
pub fn ops_describe(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: ItemsRequest,
) -> Result<ItemsSummary, IpcError> {
    let (count, name) = match request.items {
        Items::Paths { paths } => {
            let name = match paths.as_slice() {
                [one] => Path::new(one)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned()),
                _ => None,
            };
            (u32::try_from(paths.len()).unwrap_or(u32::MAX), name)
        }
        Items::Chosen {
            tab,
            generation,
            cursor,
        } => {
            let key = TabKey {
                window: window.label().to_owned(),
                tab,
            };
            state.panes.describe(&key, generation, cursor)?
        }
    };
    Ok(ItemsSummary { count, name })
}

/// Why nothing in `folder` can go to the Recycle Bin, in words; None when it can.
/// The pane's "No recycle bin" chip and Del's question read it (DESIGN Part II).
#[tauri::command(async)]
pub fn ops_bin_refusal(request: FolderRequest) -> Result<Option<String>, IpcError> {
    let folder = full_path(&request.folder)?;
    Ok(place_has_no_bin(&folder).map(|reason| reason.explain().to_owned()))
}

/// A network place, a drive other than a fixed one, or a path with no drive letter:
/// nothing in `folder` goes to the bin. A path too long or a name the bin would change
/// belongs to an item, which the delete asks about on its own.
fn place_has_no_bin(folder: &Path) -> Option<NoBinReason> {
    bin_refusal(folder, files_win::drive_kind(folder)).filter(|reason| {
        matches!(
            reason,
            NoBinReason::NotFixedDrive | NoBinReason::NoDriveOrShare | NoBinReason::Remote
        )
    })
}

/// A drive or network path, never a relative one or a device.
pub(crate) fn full_path(text: &str) -> Result<PathBuf, IpcError> {
    let path = PathBuf::from(text);
    if !path.is_absolute() || text.starts_with(r"\\.\") {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("“{text}” isn't a full path."),
        ));
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_and_the_shell_are_kept_from_names_plain_paths_miss() {
        let open = "Programs can't open it under that name: rename it first (F2).";
        let refused = refuse_unreachable(
            &[PathBuf::from(r"C:\x\a.txt"), PathBuf::from(r"C:\x\a.")],
            open,
        )
        .unwrap_err();
        assert_eq!(refused.code, ErrorCode::Unsupported);
        assert_eq!(
            refused.message,
            format!("“a.” ends with a dot or a space, which Windows doesn't allow. {open}")
        );
        let device = refuse_unreachable(&[PathBuf::from(r"\\?\C:\x\nul")], open).unwrap_err();
        assert_eq!(
            device.message,
            format!("Windows keeps “nul” as a device name. {open}")
        );
        for fine in [r"C:\x\a.txt", r"C:\x\console.txt", r"C:\"] {
            assert!(
                refuse_unreachable(&[PathBuf::from(fine)], open).is_ok(),
                "{fine}"
            );
        }
        // A folder higher up counts too: C:\d\x.\report.docx would open C:\d\x\report.docx.
        let inside =
            refuse_unreachable(&[PathBuf::from(r"C:\d\x.\report.docx")], open).unwrap_err();
        assert_eq!(
            inside.message,
            format!("“x.” ends with a dot or a space, which Windows doesn't allow. {open}")
        );
    }

    #[test]
    fn only_a_partial_file_is_deleted_as_one() {
        let place = tempfile::tempdir().unwrap();
        let partial = place.path().join("a.txt.files-partial");
        std::fs::write(&partial, "a").unwrap();
        let file = place.path().join("a.txt");
        std::fs::write(&file, "a").unwrap();
        let folder = place.path().join("x.files-partial");
        std::fs::create_dir(&folder).unwrap();
        assert!(is_partial_file(&partial));
        assert!(!is_partial_file(&file));
        assert!(!is_partial_file(&folder));
    }
    fn at(job: u64, seq: u64, state: JobState) -> JobProgress {
        let mut progress: JobProgress = serde_json::from_value(serde_json::json!({
            "job": job, "seq": seq, "state": "running", "itemsDone": 0, "itemsTotal": 0,
            "bytesDone": 0, "bytesTotal": 0, "current": null, "question": null, "error": null,
            "summary": null, "listed": [], "listedMore": 0
        }))
        .unwrap();
        progress.state = state;
        progress
    }

    #[test]
    fn every_window_can_list_the_jobs_still_running() {
        let running = RunningJobs::default();
        running.update("Copy", &at(1, 2, JobState::Running));
        // A progress that arrives late changes nothing.
        running.update("Copy", &at(1, 1, JobState::Starting));
        running.update("Move", &at(2, 1, JobState::WaitingForAnswer));
        let listed: Vec<(String, u64, u64)> = running
            .list()
            .into_iter()
            .map(|r| (r.word, r.progress.job.0, r.progress.seq))
            .collect();
        assert_eq!(
            listed,
            [("Copy".to_owned(), 1, 2), ("Move".to_owned(), 2, 1)]
        );
        running.update("Copy", &at(1, 3, JobState::Done));
        assert_eq!(running.list().len(), 1, "an ended job leaves the list");
    }
    fn ended(state: JobState, done: u64, skipped: u64) -> JobProgress {
        let mut progress: JobProgress = serde_json::from_value(serde_json::json!({
            "job": 1, "seq": 9, "state": "running", "itemsDone": 0, "itemsTotal": 0,
            "bytesDone": 0, "bytesTotal": 0, "current": null, "question": null, "error": null,
            "summary": null, "listed": [], "listedMore": 0
        }))
        .unwrap();
        progress.state = state;
        progress.summary = Some(files_jobs::JobSummary {
            items_done: done,
            items_skipped: skipped,
            bytes_done: 0,
        });
        progress
    }

    #[test]
    fn a_long_job_that_ends_says_how_it_went_in_its_toast() {
        assert_eq!(
            toast_lines("Copy", &ended(JobState::Done, 3, 1)),
            Some((
                "Copy finished".to_owned(),
                "3 items done, 1 skipped".to_owned()
            ))
        );
        assert_eq!(
            toast_lines("Move", &ended(JobState::Done, 1, 0)),
            Some(("Move finished".to_owned(), "1 item done".to_owned()))
        );
        let mut failed = ended(JobState::Failed, 0, 0);
        failed.error = Some(IpcError::new(
            ErrorCode::AccessDenied,
            "Windows refused access.",
        ));
        assert_eq!(
            toast_lines("Delete", &failed),
            Some((
                "Delete failed".to_owned(),
                "Windows refused access.".to_owned()
            ))
        );
        assert_eq!(toast_lines("Copy", &ended(JobState::Cancelled, 0, 0)), None);
        assert_eq!(toast_lines("Copy", &ended(JobState::Running, 0, 0)), None);
    }
    fn copy(sources: &[&str], target: &str) -> OpSpec {
        OpSpec::Copy {
            items: Items::Paths {
                paths: sources.iter().map(|s| (*s).to_owned()).collect(),
            },
            target: target.to_owned(),
            mode: CopyMode::Copy,
        }
    }

    /// No tab is open: a request naming one is refused.
    fn no_tabs(_: TabId, _: u64, _: Option<EntryId>) -> Result<Vec<PathBuf>, IpcError> {
        Err(IpcError::new(ErrorCode::NotFound, "That pane isn't open."))
    }

    fn refused(spec: OpSpec) -> Option<ErrorCode> {
        job_of(spec, &no_tabs, None, LinksMode::Make)
            .err()
            .map(|e| e.code)
    }

    fn delete_chosen() -> OpSpec {
        OpSpec::Delete {
            items: Items::Chosen {
                tab: TabId(1),
                generation: 1,
                cursor: None,
            },
            permanently: false,
        }
    }

    #[test]
    fn a_copy_onto_a_previewed_file_unloads_its_handler_first() {
        // Y5: a copy onto a name taken replaces that file; a move takes its sources too.
        let target = tempfile::tempdir().unwrap();
        let folder = target.path().to_string_lossy().into_owned();
        let source = PathBuf::from(r"C:\x\a.txt");
        let _ = crate::commands::preview::take_released();
        job_of(
            copy(&[r"C:\x\a.txt"], &folder),
            &no_tabs,
            None,
            LinksMode::Make,
        )
        .unwrap();
        assert_eq!(
            crate::commands::preview::take_released(),
            [target.path().join("a.txt")]
        );
        let moved = OpSpec::Copy {
            items: Items::Paths {
                paths: vec![r"C:\x\a.txt".to_owned()],
            },
            target: folder,
            mode: CopyMode::Move,
        };
        job_of(moved, &no_tabs, None, LinksMode::Make).unwrap();
        assert_eq!(
            crate::commands::preview::take_released(),
            [target.path().join("a.txt"), source]
        );
    }

    #[test]
    fn an_undo_unloads_the_handlers_of_what_it_changes_first() {
        // Y5: undo renames back, moves back or sends to the bin, and its bin and move-back
        // jobs work on the paths its step names.
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a.txt"), d.path().join("b.txt"));
        std::fs::write(&b, "x").unwrap();
        let _ = crate::commands::preview::take_released();
        let renamed = UndoStep::Rename {
            from: a.clone(),
            to: b.clone(),
        };
        assert_eq!(undo_now(&renamed).unwrap(), UndoPlan::Done);
        assert!(a.exists() && !b.exists(), "renamed back");
        assert_eq!(
            crate::commands::preview::take_released(),
            [b.clone(), a.clone()]
        );
        // What the other steps hand to undo, or to its jobs.
        let made = Created::of(&a).unwrap();
        assert_eq!(
            changed_by_undo(&UndoStep::Copy {
                created: vec![made]
            }),
            std::slice::from_ref(&a)
        );
        let moved = files_jobs::Moved {
            from: a.clone(),
            to: b.clone(),
        };
        assert_eq!(
            changed_by_undo(&UndoStep::Move { moved: vec![moved] }),
            [b.clone(), a.clone()]
        );
        let binned = files_jobs::BinItemRecord {
            original: a.clone(),
            in_bin: d.path().join("$R1.txt"),
        };
        assert_eq!(
            changed_by_undo(&UndoStep::Bin {
                items: vec![binned]
            }),
            [a]
        );
    }

    #[test]
    fn a_delete_of_the_chosen_rows_takes_their_paths() {
        let two = |_: TabId, _: u64, _: Option<EntryId>| {
            Ok(vec![PathBuf::from(r"C:\x\a.txt"), PathBuf::from(r"C:\x\b")])
        };
        assert!(job_of(delete_chosen(), &two, None, LinksMode::Make).is_ok());
        let none = |_: TabId, _: u64, _: Option<EntryId>| Ok(Vec::new());
        let e = job_of(delete_chosen(), &none, None, LinksMode::Make)
            .err()
            .unwrap();
        assert_eq!(
            (e.code, e.message.as_str()),
            (ErrorCode::Invalid, "Nothing was picked.")
        );
        assert_eq!(refused(delete_chosen()), Some(ErrorCode::NotFound));
    }

    #[test]
    fn a_place_without_a_bin_says_why() {
        assert_eq!(
            place_has_no_bin(Path::new(r"\\server\share\folder")),
            Some(files_jobs::NoBinReason::Remote)
        );
        let here = tempfile::tempdir().unwrap();
        assert_eq!(
            place_has_no_bin(here.path()),
            None,
            "a folder on a fixed drive"
        );
        // A long path or an odd name is the item's own business, asked about one by one.
        let odd = here.path().join("con.");
        assert_eq!(place_has_no_bin(&odd), None);
    }

    #[test]
    fn a_copy_takes_full_paths_and_something_to_copy() {
        let folder = std::env::temp_dir();
        let folder = folder.to_string_lossy();
        assert!(
            job_of(
                copy(&[r"C:\a.txt"], &folder),
                &no_tabs,
                None,
                LinksMode::Make
            )
            .is_ok()
        );
        assert_eq!(refused(copy(&["a.txt"], r"D:\")), Some(ErrorCode::Invalid));
        assert_eq!(
            refused(copy(&[r"C:\a.txt"], "out")),
            Some(ErrorCode::Invalid)
        );
        assert_eq!(refused(copy(&[], r"D:\")), Some(ErrorCode::Invalid));
        assert_eq!(
            refused(copy(&[r"\\.\PhysicalDrive0"], r"D:\")),
            Some(ErrorCode::Invalid)
        );
    }

    #[test]
    fn local_copies_make_links_without_asking_and_the_setting_is_for_between_places() {
        // Within this PC links are made as links, as before, whatever copying.links says.
        assert_eq!(links_for_copy(false, "ask"), LinksMode::Make);
        assert_eq!(links_for_copy(false, "skip"), LinksMode::Make);
        // Between a server and this PC the setting decides (ask by default).
        assert_eq!(links_for_copy(true, "ask"), LinksMode::Ask);
        assert_eq!(links_for_copy(true, "copy"), LinksMode::CopyTargets);
    }

    #[test]
    fn a_copy_into_a_file_is_refused_and_a_missing_folder_is_asked_about() {
        let place = tempfile::tempdir().unwrap();
        let file = place.path().join("a.txt");
        std::fs::write(&file, "a").unwrap();
        assert_eq!(
            refused(copy(&[r"C:\a.txt"], &file.to_string_lossy())),
            Some(ErrorCode::NotFound)
        );
        // A folder that isn't there: the job asks to make it (Question::MissingTarget).
        let gone = place.path().join("gone");
        assert!(
            job_of(
                copy(&[r"C:\a.txt"], &gone.to_string_lossy()),
                &no_tabs,
                None,
                LinksMode::Ask
            )
            .is_ok()
        );
    }

    fn shell_type(kind: ShellNewKind) -> ShellNewItem {
        ShellNewItem {
            extension: ".x".to_owned(),
            label: "X File".to_owned(),
            kind,
        }
    }

    #[test]
    fn a_new_file_takes_its_types_content_but_never_runs_a_program() {
        assert_eq!(
            content_of(&shell_type(ShellNewKind::NullFile)).unwrap(),
            NewContent::Empty
        );
        assert_eq!(
            content_of(&shell_type(ShellNewKind::Data(vec![1, 2]))).unwrap(),
            NewContent::Bytes(vec![1, 2])
        );
        for runs in [
            ShellNewKind::Command("calc.exe".to_owned()),
            ShellNewKind::Handler("{0}".to_owned()),
        ] {
            let refused = content_of(&shell_type(runs)).unwrap_err();
            assert_eq!(refused.code, ErrorCode::Unsupported);
            assert_eq!(
                refused.message,
                "A new X File would run a program, so Files doesn't make one."
            );
        }
    }

    #[test]
    fn a_new_file_is_named_after_its_type() {
        assert_eq!(
            default_name("Text Document", ".txt"),
            "New Text Document.txt"
        );
    }

    #[test]
    fn undo_says_what_it_undoes() {
        let at = |name: &str| std::path::PathBuf::from(format!(r"C:\work\{name}"));
        let made = |name: &str| files_jobs::Created {
            path: at(name),
            size: Some(1),
            modified_ms: 0,
            contents: None,
        };
        assert_eq!(
            describe(&UndoStep::Rename {
                from: at("a.txt"),
                to: at("b.txt")
            }),
            "the rename of “a.txt” to “b.txt”"
        );
        assert_eq!(
            describe(&UndoStep::Copy {
                created: vec![made("a - Copy.txt")]
            }),
            "making “a - Copy.txt”"
        );
        assert_eq!(
            describe(&UndoStep::Copy {
                created: vec![made("a"), made("b"), made("c")]
            }),
            "making 3 items"
        );
        assert_eq!(
            describe(&UndoStep::MakeFolder {
                path: at("New folder")
            }),
            "making the folder “New folder”"
        );
    }
    #[test]
    fn a_delete_takes_full_paths_and_something_to_delete() {
        let delete = |paths: &[&str], permanently| OpSpec::Delete {
            items: Items::Paths {
                paths: paths.iter().map(|s| (*s).to_owned()).collect(),
            },
            permanently,
        };
        assert!(
            job_of(
                delete(&[r"C:\a.txt"], false),
                &no_tabs,
                None,
                LinksMode::Make
            )
            .is_ok()
        );
        assert!(
            job_of(
                delete(&[r"C:\a.txt"], true),
                &no_tabs,
                None,
                LinksMode::Make
            )
            .is_ok()
        );
        assert_eq!(refused(delete(&["a.txt"], false)), Some(ErrorCode::Invalid));
        assert_eq!(refused(delete(&[], true)), Some(ErrorCode::Invalid));
    }
}

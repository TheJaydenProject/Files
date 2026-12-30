//! Copying and moving files and folders (DESIGN D-16): through `.files-partial` files,
//! with free space and Windows' name rules checked before the first byte moves. A link is
//! copied as a link and never followed, and a move deletes a link itself, never what it
//! points at. A taken name asks Replace, Skip, Keep both or Merge (Part II `ops.ask:<job>`);
//! names Windows can't take are offered names it does, all shown first (B-20).

use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::os::windows::fs::{FileTypeExt, MetadataExt};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use files_core::{
    ErrorCode, IpcError, NameProblem, SafeStyle, format_size, name_problem, safe_name,
};
use files_win::{CopyControl, copy_file, copy_link, move_path, move_replacing};
use serde::{Deserialize, Serialize};

use crate::ask::{Asked, ClashKind, ForAll, attempt, attempt_elevated};
use crate::clash::{copy_name, item_info, keep_both_name};
use crate::held::{check_free, explain_folder_refusal};
use crate::journal::{Journal, OpRecord, now_ms};
use crate::queue::cancelled_error;
use crate::undo::{Created, Moved, UndoStep};
use crate::{Answer, DiskId, JobCtx, JobState, JobSummary, JobWork, NameMap, Question};
use files_ipc::{AdminRequest, admin_path};

/// How many names the question about names lists; the rest are counted, and renamed the
/// same way.
pub(crate) const NAMES_LISTED: usize = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum CopyMode {
    Copy,
    Move,
}

/// `copying.links` (DESIGN 8.2, "Links when copying between places"): what a copy does
/// with the links it holds. A move always moves a link itself: moving what it points at
/// would empty a folder elsewhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinksMode {
    /// Asks once, before anything moves (Question::Links).
    Ask,
    /// "Copy targets": what each link points at is copied in its place.
    CopyTargets,
    /// "Make links": copied as links (and as this job does unless told).
    Make,
    Skip,
}

impl LinksMode {
    /// The setting's value: `copy`, `make` or `skip`; anything else asks.
    pub fn from_setting(value: &str) -> LinksMode {
        match value.trim() {
            "copy" => LinksMode::CopyTargets,
            "make" => LinksMode::Make,
            "skip" => LinksMode::Skip,
            _ => LinksMode::Ask,
        }
    }
}

/// The drive or share `path` starts with (`F:\`, `\\server\share\`), read from the path
/// itself, so a drive that isn't there still has one. None for a relative path.
fn path_root(path: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    let prefix = parts.next().filter(|c| matches!(c, Component::Prefix(_)))?;
    let mut root = PathBuf::from(prefix.as_os_str());
    root.push(std::path::MAIN_SEPARATOR_STR);
    Some(root)
}

/// `path` resolved as far as it exists, with the rest added back: a target not made yet
/// still names where it would be. None when no part of it resolves.
fn canonical_even_if_missing(path: &Path) -> Option<PathBuf> {
    let mut missing = Vec::new();
    let mut at = path;
    loop {
        if let Ok(real) = fs::canonicalize(at) {
            let mut out = real;
            for part in missing.iter().rev() {
                out.push(part);
            }
            return Some(out);
        }
        missing.push(at.file_name()?.to_os_string());
        at = at.parent()?;
    }
}

/// How deep "Copy targets" follows links inside links (DESIGN: walks stop 16 levels deep).
const LINK_DEPTH: usize = 16;

/// A copy of one file with its progress, as CopyFile2 does it.
pub type CopyFn = fn(&Path, &Path, &mut dyn FnMut(u64, u64) -> CopyControl) -> io::Result<()>;

/// What a copy asks of the disks; tests put in answers of their own.
#[derive(Clone, Copy)]
pub struct CopyEnv {
    /// The copy itself (CopyFile2), with its progress.
    pub copy: CopyFn,
    pub free_space: fn(&Path) -> io::Result<u64>,
    pub same_volume: fn(&Path, &Path) -> bool,
    /// Checks a finished copy against its source before it takes its real name; the bool
    /// asks for the bytes to be compared, not only the sizes.
    pub verify: fn(&Path, &Path, bool) -> io::Result<()>,
}

impl Default for CopyEnv {
    fn default() -> Self {
        Self {
            copy: copy_file,
            free_space: files_win::free_space,
            same_volume: files_win::same_volume,
            verify: verify_copy,
        }
    }
}

/// Copies or moves `sources` into `target_dir`.
pub struct CopyJob {
    sources: Vec<PathBuf>,
    target_dir: PathBuf,
    mode: CopyMode,
    verify_bytes: bool,
    env: CopyEnv,
    journal: Option<Arc<Journal>>,
    links: LinksMode,
}

impl CopyJob {
    pub fn new(sources: Vec<PathBuf>, target_dir: PathBuf, mode: CopyMode) -> Self {
        Self {
            // In `\\?\` form, as is every path read from them, so names such as `nul` or
            // `a.` are the ones copied, never another a plain path would reach (B-19).
            sources: sources.iter().map(|s| files_win::verbatim(s)).collect(),
            target_dir: files_win::verbatim(&target_dir),
            mode,
            verify_bytes: false,
            env: CopyEnv::default(),
            journal: None,
            links: LinksMode::Make,
        }
    }

    /// What a copy does with the links it holds (`copying.links`).
    pub fn links(mut self, links: LinksMode) -> Self {
        self.links = links;
        self
    }

    /// Records the finished job, and how to undo it, in `journal` (DESIGN B-8).
    pub fn journal(mut self, journal: Arc<Journal>) -> Self {
        self.journal = Some(journal);
        self
    }

    /// Compares each copy's bytes with its source's, not only the sizes (DESIGN D-16: the
    /// job's `verify`).
    pub fn verify(mut self, on: bool) -> Self {
        self.verify_bytes = on;
        self
    }

    pub fn with_env(mut self, env: CopyEnv) -> Self {
        self.env = env;
        self
    }

    /// "Not enough space on E: (needs 4.2 GB, 1.1 GB free)."
    fn no_room(&self, needed: u64, free: u64) -> IpcError {
        let place = files_win::volume_root(&self.target_dir)
            .unwrap_or_else(|| self.target_dir.clone())
            .display()
            .to_string();
        IpcError::new(
            ErrorCode::TooBig,
            format!(
                "Not enough space on {} (needs {}, {} free).",
                place.trim_end_matches('\\'),
                format_size(needed),
                format_size(free)
            ),
        )
    }

    fn verb(&self) -> &'static str {
        match self.mode {
            CopyMode::Copy => "copy",
            CopyMode::Move => "move",
        }
    }

    fn mismatch(&self, label: &str, why: &io::Error) -> IpcError {
        let stays = match self.mode {
            CopyMode::Copy => "",
            CopyMode::Move => ", so the original stays where it was",
        };
        IpcError::new(
            ErrorCode::Internal,
            format!("The copy of “{label}” didn't match the original{stays}."),
        )
        .with_detail(why.to_string())
        .retryable()
    }
}

impl JobWork for CopyJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        let started_ms = now_ms();
        // Known while it runs: should Files stop first, the next start looks here, and
        // lists what it finds in the form people read.
        let running = self
            .journal
            .as_ref()
            .and_then(|j| j.begin_copy(&files_win::plain(&self.target_dir)).ok());
        let mut run = Run::new(self);
        let result = run.whole(ctx);
        if let Some(journal) = &self.journal {
            record(journal, self, &run, &result, started_ms);
            if let Some(token) = running {
                let _ = journal.end_copy(token);
            }
        }
        result
    }
    fn disks(&self) -> Vec<DiskId> {
        let mut folders: Vec<&Path> = self.sources.iter().filter_map(|s| s.parent()).collect();
        folders.push(&self.target_dir);
        folders.sort();
        folders.dedup();
        folders
            .into_iter()
            .map(|f| DiskId(files_win::disk_of(f).unwrap_or_else(|| f.display().to_string())))
            .collect()
    }
}

/// One step of the job; folders come before what they hold.
struct Item {
    src: PathBuf,
    /// Where the walk planned it; a folder that took another name moves what it holds.
    dst: PathBuf,
    /// The item's path from its selected source's folder, for messages: `tree\a.txt`.
    label: String,
    kind: Kind,
    /// The first item of a selected source: what undo puts back or takes away.
    top: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A selected file or folder moved within its volume: one rename, contents and all.
    Rename,
    Folder,
    File(u64),
    Link,
}

#[derive(Default)]
struct Tally {
    done: u64,
    skipped: u64,
    bytes: u64,
}

/// How a taken name was settled.
enum Settled {
    /// The name was free after all.
    Free,
    Skip,
    /// Into another name: Keep both, or a copy beside the original.
    Renamed(PathBuf),
    Replace,
    /// Into the folder already there.
    Merge,
    /// A move onto itself: nothing to do.
    AlreadyThere,
}

/// What the job keeps track of as it works.
struct Run<'a> {
    job: &'a CopyJob,
    tally: Tally,
    /// Folders made, or merged into, at the target, by item: a move removes their emptied
    /// sources.
    made: Vec<usize>,
    /// Source folders skipped: everything inside them is skipped too.
    skipped: Vec<PathBuf>,
    /// Target folders that took another name, planned and real, in the order taken.
    renamed: Vec<(PathBuf, PathBuf)>,
    for_all: ForAll,
    /// Selected sources placed fresh, and where: what undo reverses.
    placed_top: Vec<(PathBuf, PathBuf)>,
    items_total: u64,
    /// The folders made for a missing target (Create), the outermost first.
    made_folders: Vec<PathBuf>,
}

impl<'a> Run<'a> {
    fn new(job: &'a CopyJob) -> Self {
        Self {
            job,
            tally: Tally::default(),
            made: Vec::new(),
            skipped: Vec::new(),
            renamed: Vec::new(),
            for_all: ForAll::new(),
            placed_top: Vec::new(),
            items_total: 0,
            made_folders: Vec::new(),
        }
    }

    /// The whole job: counting, the checks before the first byte moves, then the work.
    fn whole(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        ctx.set_state(JobState::Counting);
        ctx.list(
            self.job.sources.iter().map(|s| label_of(s)),
            self.job.sources.len(),
        );
        self.refuse_into_itself()?;
        self.settle_target(ctx)?;
        let mut items = self.plan(ctx)?;
        self.settle_links(&mut items, ctx)?;
        self.settle_names(&mut items, ctx)?;
        let bytes = items
            .iter()
            .filter(|i| !self.skipped.iter().any(|f| i.src.starts_with(f)))
            .map(|i| {
                if let Kind::File(size) = i.kind {
                    size
                } else {
                    0
                }
            })
            .sum();
        self.check_space(bytes)?;
        self.items_total = items.len() as u64;
        ctx.set_totals(self.items_total, bytes);
        ctx.set_state(JobState::Running);

        let worked = self.work(&items, ctx);
        if self.job.mode == CopyMode::Move {
            remove_emptied_folders(&items, &self.made);
        }
        worked?;
        Ok(JobSummary {
            items_done: self.tally.done,
            items_skipped: self.tally.skipped,
            bytes_done: self.tally.bytes,
        })
    }

    /// A folder can't go into itself, or into a folder inside it, even one that isn't
    /// there yet (C:\a into a missing C:\a\new).
    fn refuse_into_itself(&self) -> Result<(), IpcError> {
        // A target that doesn't resolve at all fails later, in its own words.
        let Some(target) = canonical_even_if_missing(&self.job.target_dir) else {
            return Ok(());
        };
        for src in &self.job.sources {
            let Ok(source) = fs::canonicalize(src) else {
                continue;
            };
            if is_within(&target, &source) {
                return Err(IpcError::new(
                    ErrorCode::Invalid,
                    format!(
                        "You can't {} “{}” into itself.",
                        self.job.verb(),
                        label_of(src)
                    ),
                ));
            }
        }
        Ok(())
    }

    /// Counts the job: every item in order, under the names it has where it is.
    fn plan(&mut self, ctx: &mut JobCtx) -> Result<Vec<Item>, IpcError> {
        let job = self.job;
        let mut items = Vec::new();
        for src in &job.sources {
            let Some(name) = src.file_name() else {
                return Err(IpcError::new(
                    ErrorCode::Invalid,
                    format!(
                        "“{}” has no name to {} it under.",
                        files_win::plain(src).display(),
                        job.verb()
                    ),
                ));
            };
            let label = label_of(src);
            let dst = job.target_dir.join(name);
            if job.mode == CopyMode::Move && (job.env.same_volume)(src, &job.target_dir) {
                items.push(Item {
                    src: src.clone(),
                    dst,
                    label,
                    kind: Kind::Rename,
                    top: true,
                });
            } else {
                let first = items.len();
                self.walk(src, dst, label, ctx, &mut items)?;
                if let Some(root) = items.get_mut(first) {
                    root.top = true;
                }
            }
        }
        Ok(items)
    }

    /// Adds `root` and everything under it, without following links.
    fn walk(
        &mut self,
        root: &Path,
        root_dst: PathBuf,
        root_label: String,
        ctx: &mut JobCtx,
        items: &mut Vec<Item>,
    ) -> Result<(), IpcError> {
        let mut stack = vec![(root.to_path_buf(), root_dst, root_label)];
        while let Some((src, dst, label)) = stack.pop() {
            ctx.checkpoint()?;
            let Some(kind) = kind_of(&mut self.for_all, &src, &label, ctx)? else {
                continue;
            };
            if kind != Kind::Folder {
                items.push(Item {
                    src,
                    dst,
                    label,
                    kind,
                    top: false,
                });
                continue;
            }
            ctx.progress(0, 0, Some(&label));
            // A folder that can't be read, and is skipped, goes with all it holds.
            let Some(names) = children(&mut self.for_all, &src, &label, ctx)? else {
                continue;
            };
            for name in names.into_iter().rev() {
                let child_label = format!("{label}\\{}", name.to_string_lossy());
                stack.push((src.join(&name), dst.join(&name), child_label));
            }
            // Its children are queued but none is taken yet, so the folder still comes
            // first.
            items.push(Item {
                src,
                dst,
                label,
                kind,
                top: false,
            });
        }
        Ok(())
    }

    /// A target folder that isn't there (Part II's own dialog): one question, saying when
    /// its path is longer than the 260 characters Windows takes; Create makes it, any
    /// other answer stops the job before anything moves.
    fn settle_target(&mut self, ctx: &mut JobCtx) -> Result<(), IpcError> {
        let target = self.job.target_dir.clone();
        if fs::metadata(&target).is_ok() {
            return Ok(());
        }
        let folder = files_win::plain(&target).display().to_string();
        // A drive this PC doesn't have, or a share that can't be reached, isn't a folder
        // to make: said plainly instead of "Create it?".
        if let Some(root) = path_root(&target)
            && fs::metadata(&root).is_err()
        {
            let root = files_win::plain(&root).display().to_string();
            let root = root.trim_end_matches('\\');
            let why = if root.starts_with(r"\\") {
                format!("{root} can't be reached")
            } else {
                format!("drive {root} isn't there or isn't ready")
            };
            return Err(IpcError::new(
                ErrorCode::NotFound,
                format!("Nothing was copied: {why}, so “{folder}” can't be made."),
            ));
        }
        let long = folder.encode_utf16().count() > 260;
        let given = ctx.ask(Question::MissingTarget {
            folder: folder.clone(),
            long,
        })?;
        if given.answer != Answer::Create {
            return Err(cancelled_error());
        }
        // Each folder this makes, the outermost first, is what undo takes back.
        let mut made = vec![target.clone()];
        while let Some(parent) = made.last().and_then(|p| p.parent())
            && fs::metadata(parent).is_err()
        {
            made.push(parent.to_path_buf());
        }
        made.reverse();
        fs::create_dir_all(&target).map_err(|e| {
            IpcError::new(
                ErrorCode::AccessDenied,
                format!("Files couldn't make “{folder}”."),
            )
            .with_detail(e.to_string())
        })?;
        self.made_folders = made;
        Ok(())
    }

    /// Links in what a copy holds (`copying.links`): copied as links, what they point at
    /// copied in their place, or skipped; asked once, before anything moves, when the
    /// setting says ask. A move moves links themselves.
    fn settle_links(&mut self, items: &mut Vec<Item>, ctx: &mut JobCtx) -> Result<(), IpcError> {
        if self.job.mode == CopyMode::Move {
            return Ok(());
        }
        let links: Vec<usize> = (0..items.len())
            .filter(|&at| items[at].kind == Kind::Link)
            .collect();
        if links.is_empty() {
            return Ok(());
        }
        let mode = match self.job.links {
            LinksMode::Ask => {
                let given = ctx.ask(Question::Links {
                    links: links
                        .iter()
                        .take(NAMES_LISTED)
                        .map(|&at| items[at].label.clone())
                        .collect(),
                    more: links.len().saturating_sub(NAMES_LISTED) as u64,
                })?;
                match given.answer {
                    Answer::CopyTargets => LinksMode::CopyTargets,
                    Answer::MakeLinks => LinksMode::Make,
                    _ => LinksMode::Skip,
                }
            }
            other => other,
        };
        match mode {
            LinksMode::Skip => {
                for &at in &links {
                    self.skipped.push(items[at].src.clone());
                }
            }
            LinksMode::CopyTargets => {
                // Folders this copy takes anyway: a link into one stays a link, so a loop
                // ends and nothing is copied twice.
                let taken: HashSet<PathBuf> = items
                    .iter()
                    .filter(|i| i.kind == Kind::Folder)
                    .filter_map(|i| fs::canonicalize(&i.src).ok())
                    .collect();
                let mut expanded = Vec::with_capacity(items.len());
                for item in std::mem::take(items) {
                    if item.kind == Kind::Link {
                        expanded.extend(self.follow(item, &taken, ctx)?);
                    } else {
                        expanded.push(item);
                    }
                }
                *items = expanded;
            }
            LinksMode::Make | LinksMode::Ask => {}
        }
        Ok(())
    }

    /// "Copy targets" for one link: what it points at, folders before what they hold. A
    /// link to nothing, into what the copy takes anyway, back up its own path, or 16
    /// levels deep stays a link.
    fn follow(
        &mut self,
        link: Item,
        taken: &HashSet<PathBuf>,
        ctx: &mut JobCtx,
    ) -> Result<Vec<Item>, IpcError> {
        let top = link.top;
        let mut out = Vec::new();
        let mut followed: HashSet<PathBuf> = HashSet::new();
        let mut stack = vec![(link.src, link.dst, link.label, 0usize)];
        while let Some((src, dst, label, depth)) = stack.pop() {
            ctx.checkpoint()?;
            let is_link = fs::symlink_metadata(&src).is_ok_and(|m| m.file_type().is_symlink());
            let kind = match fs::metadata(&src) {
                Ok(meta) if meta.is_dir() => {
                    let real = fs::canonicalize(&src).unwrap_or_else(|_| src.clone());
                    let is_loop = taken.contains(&real) || !followed.insert(real);
                    if is_link && (is_loop || depth >= LINK_DEPTH) {
                        Kind::Link
                    } else {
                        Kind::Folder
                    }
                }
                Ok(meta) => Kind::File(meta.len()),
                Err(_) => Kind::Link,
            };
            if kind == Kind::Folder {
                let Some(names) = children(&mut self.for_all, &src, &label, ctx)? else {
                    continue;
                };
                for name in names.into_iter().rev() {
                    let child_label = format!("{label}\\{}", name.to_string_lossy());
                    stack.push((src.join(&name), dst.join(&name), child_label, depth + 1));
                }
            }
            out.push(Item {
                src,
                dst,
                label,
                kind,
                top: false,
            });
        }
        if let Some(first) = out.first_mut() {
            first.top = top;
        }
        Ok(out)
    }

    /// Names Windows can't take, found by the count (B-20): one question, before anything
    /// moves, listing each with the name it gets in either style; the answer gives them
    /// those names, or skips them with all they hold.
    fn settle_names(&mut self, items: &mut [Item], ctx: &mut JobCtx) -> Result<(), IpcError> {
        let misnamed: Vec<usize> = (0..items.len())
            .filter(|&at| name_problem(&name_of(&items[at].dst)).is_some())
            .collect();
        if misnamed.is_empty() {
            return Ok(());
        }
        let planned: Vec<&Path> = items.iter().map(|i| i.dst.as_path()).collect();
        let look_alike = safe_names(&planned, SafeStyle::LookAlike);
        let underscores = safe_names(&planned, SafeStyle::Underscore);
        let renames = misnamed
            .iter()
            .take(NAMES_LISTED)
            .map(|&at| {
                let item = &items[at];
                NameMap {
                    item: item.label.clone(),
                    why: name_problem(&name_of(&item.dst))
                        .map_or_else(String::new, NameProblem::rule),
                    look_alike: look_alike[&item.dst].clone(),
                    underscores: underscores[&item.dst].clone(),
                }
            })
            .collect();
        let given = ctx.ask(Question::Names {
            renames,
            more: misnamed.len().saturating_sub(NAMES_LISTED) as u64,
            moving: self.job.mode == CopyMode::Move,
        })?;
        let safe = match given.answer {
            Answer::LookAlike => look_alike,
            Answer::Underscores => underscores,
            _ => {
                for &at in &misnamed {
                    self.skipped.push(items[at].src.clone());
                }
                return Ok(());
            }
        };
        for item in items.iter_mut() {
            item.dst = renamed_path(&self.job.target_dir, &item.dst, &safe);
        }
        Ok(())
    }

    /// Fails the job before it starts when the target can't hold it (DESIGN 9.2 table:
    /// "Not enough space on E: (needs 4.2 GB, 1.1 GB free)").
    fn check_space(&self, needed: u64) -> Result<(), IpcError> {
        if needed == 0 {
            return Ok(());
        }
        // Where Windows can't say how much is free, there's nothing to check up front.
        let Ok(free) = (self.job.env.free_space)(&self.job.target_dir) else {
            return Ok(());
        };
        if needed <= free {
            return Ok(());
        }
        Err(self.job.no_room(needed, free))
    }

    fn work(&mut self, items: &[Item], ctx: &mut JobCtx) -> Result<(), IpcError> {
        for (at, item) in items.iter().enumerate() {
            ctx.checkpoint()?;
            if self.skipped.iter().any(|f| item.src.starts_with(f)) {
                self.tally.skipped += 1;
                continue;
            }
            let processed = self.tally.done + self.tally.skipped;
            ctx.progress(processed, self.tally.bytes, Some(&item.label));
            let worked = match item.kind {
                Kind::Rename => self.rename(item, ctx)?,
                _ => self.place(at, item, ctx)?,
            };
            if worked {
                self.tally.done += 1;
            } else {
                self.tally.skipped += 1;
            }
        }
        Ok(())
    }

    /// Where an item really goes: under any folder of its path that took another name.
    fn target_of(&self, planned: &Path) -> PathBuf {
        for (from, to) in self.renamed.iter().rev() {
            if let Ok(rest) = planned.strip_prefix(from) {
                return if rest.as_os_str().is_empty() {
                    to.clone()
                } else {
                    to.join(rest)
                };
            }
        }
        planned.to_path_buf()
    }

    /// What to do when `dst` is taken. A copy into its own folder lands beside the
    /// original without asking; anything else asks, or takes a "for all remaining" answer.
    fn settle(&mut self, item: &Item, dst: &Path, ctx: &mut JobCtx) -> Result<Settled, IpcError> {
        if fs::symlink_metadata(dst).is_err() {
            return Ok(Settled::Free);
        }
        if is_same_file(&item.src, dst) {
            return Ok(match self.job.mode {
                CopyMode::Copy => Settled::Renamed(beside(dst, copy_name)),
                CopyMode::Move => Settled::AlreadyThere,
            });
        }
        // A side that can't be read: go on, and let the step itself fail and be asked about.
        let (Ok(source), Ok(target)) = (item_info(&item.src), item_info(dst)) else {
            return Ok(Settled::Free);
        };
        let kind = match (source.is_dir, target.is_dir) {
            (false, false) => ClashKind::Files,
            (true, true) => ClashKind::Folders,
            _ => ClashKind::Mixed,
        };
        let answer = match self.for_all.get(&Asked::Clash(kind)) {
            Some(&answer) => answer,
            None => {
                let given = ctx.ask(Question::Clash { source, target })?;
                if given.for_all {
                    self.for_all.insert(Asked::Clash(kind), given.answer);
                }
                given.answer
            }
        };
        // A link is never merged: its folder is never followed.
        Ok(match (answer, kind) {
            (Answer::Replace, ClashKind::Files) => Settled::Replace,
            (Answer::Merge, ClashKind::Folders) if item.kind != Kind::Link => Settled::Merge,
            (Answer::KeepBoth, _) => Settled::Renamed(beside(dst, keep_both_name)),
            _ => Settled::Skip,
        })
    }

    /// Puts one walked item at its target, settling a clash first.
    fn place(&mut self, at: usize, item: &Item, ctx: &mut JobCtx) -> Result<bool, IpcError> {
        let planned = self.target_of(&item.dst);
        let (dst, replace) = match self.settle(item, &planned, ctx)? {
            Settled::Free => (planned, false),
            Settled::Replace => (planned, true),
            Settled::Renamed(dst) => {
                if item.kind == Kind::Folder {
                    self.renamed.push((item.dst.clone(), dst.clone()));
                }
                (dst, false)
            }
            Settled::Merge => {
                self.made.push(at);
                return Ok(true);
            }
            Settled::AlreadyThere => return Ok(true),
            Settled::Skip => {
                if item.kind == Kind::Folder {
                    self.skipped.push(item.src.clone());
                }
                return Ok(false);
            }
        };
        let worked = match item.kind {
            Kind::Folder => {
                // SIMPLIFICATION: a copied folder gets new attributes and times, while its
                // files keep theirs (CopyFile2). Upgrade path: copy the folder's attributes
                // and times once its contents are in.
                let made = attempt_elevated(
                    &mut self.for_all,
                    ctx,
                    &item.label,
                    |_| Ok(fs::create_dir(&dst)?),
                    || AdminRequest::MakeFolder {
                        path: admin_path(&dst),
                    },
                    |_| (),
                )?
                .is_some();
                if made {
                    self.made.push(at);
                } else {
                    self.skipped.push(item.src.clone());
                }
                made
            }
            Kind::File(size) => self.file(item, &dst, replace, size, ctx)?,
            Kind::Link => self.link(item, &dst, replace, ctx)?,
            Kind::Rename => unreachable!("a rename is never walked"),
        };
        // A replaced target can't come back, so a replace isn't undone.
        if worked && item.top && !replace {
            self.placed_top.push((item.src.clone(), dst));
        }
        Ok(worked)
    }

    /// Copies one file through its partial file; a move then deletes the original.
    fn file(
        &mut self,
        item: &Item,
        dst: &Path,
        replace: bool,
        size: u64,
        ctx: &mut JobCtx,
    ) -> Result<bool, IpcError> {
        let job = self.job;
        let (items_before, bytes_before) = (self.tally.done + self.tally.skipped, self.tally.bytes);
        let partial = partial_path(dst);
        let as_admin = || AdminRequest::Copy {
            from: admin_path(&item.src),
            to: admin_path(dst),
            replace,
        };
        let copied = attempt_elevated(
            &mut self.for_all,
            ctx,
            &item.label,
            |ctx| {
                // A move asks about a held original before copying, not after.
                if job.mode == CopyMode::Move {
                    check_free(&item.src, &item.label)?;
                }
                let result = loop {
                    let copied = (job.env.copy)(&item.src, &partial, &mut |done, _| {
                        ctx.progress(items_before, bytes_before + done, Some(&item.label));
                        if ctx.checkpoint().is_ok() {
                            CopyControl::Continue
                        } else {
                            CopyControl::Cancel
                        }
                    });
                    match copied {
                        // The disk filled up: nothing half-written stays, and the job waits
                        // for room (Go on) instead of failing part-way (Review Focus 3).
                        Err(e) if is_disk_full(&e) => {
                            let _ = fs::remove_file(&partial);
                            ctx.progress(items_before, bytes_before, Some(&item.label));
                            let free = (job.env.free_space)(&job.target_dir).unwrap_or(0);
                            ctx.pause_for(job.no_room(ctx.bytes_left(), free))?;
                        }
                        other => break other,
                    }
                };
                if let Err(e) = result {
                    let _ = fs::remove_file(&partial);
                    return Err(if ctx.is_cancelled() {
                        cancelled_error()
                    } else {
                        e.into()
                    });
                }
                if let Err(e) = (job.env.verify)(&item.src, &partial, job.verify_bytes) {
                    let _ = fs::remove_file(&partial);
                    return Err(job.mismatch(&item.label, &e));
                }
                let named = if replace {
                    move_over(&partial, dst)
                } else {
                    move_path(&partial, dst)
                };
                if let Err(e) = named {
                    let _ = fs::remove_file(&partial);
                    return Err(e.into());
                }
                Ok(())
            },
            as_admin,
            |_| (),
        )?;
        if copied.is_none() {
            return Ok(false);
        }
        self.tally.bytes += size;
        if job.mode == CopyMode::Move {
            // The copy is safe under its real name, so the original may go. Skipping
            // leaves both: nothing is lost.
            attempt_elevated(
                &mut self.for_all,
                ctx,
                &item.label,
                |_| {
                    check_free(&item.src, &item.label)?;
                    Ok(fs::remove_file(&item.src)?)
                },
                || AdminRequest::DeletePermanently {
                    path: admin_path(&item.src),
                },
                |_| (),
            )?;
        }
        Ok(true)
    }

    /// Copies a link as a link; a move then deletes the link itself, never its target.
    fn link(
        &mut self,
        item: &Item,
        dst: &Path,
        replace: bool,
        ctx: &mut JobCtx,
    ) -> Result<bool, IpcError> {
        let made = attempt(&mut self.for_all, ctx, &item.label, |_| {
            if replace {
                Ok(replace_with_link(&item.src, dst, copy_link)?)
            } else {
                Ok(copy_link(&item.src, dst)?)
            }
        })?;
        if made.is_none() {
            return Ok(false);
        }
        if self.job.mode == CopyMode::Move {
            attempt(&mut self.for_all, ctx, &item.label, |_| {
                Ok(remove_link(&item.src)?)
            })?;
        }
        Ok(true)
    }

    /// A selected file or folder moved within its volume: one rename, unless its name is
    /// taken there.
    fn rename(&mut self, item: &Item, ctx: &mut JobCtx) -> Result<bool, IpcError> {
        let to = match self.settle(item, &item.dst, ctx)? {
            Settled::Free => item.dst.clone(),
            Settled::Renamed(dst) => dst,
            Settled::Replace => {
                let moved = attempt_elevated(
                    &mut self.for_all,
                    ctx,
                    &item.label,
                    |_| {
                        check_free(&item.src, &item.label)?;
                        Ok(move_over(&item.src, &item.dst)?)
                    },
                    || AdminRequest::Move {
                        from: admin_path(&item.src),
                        to: admin_path(&item.dst),
                        replace: true,
                    },
                    |_| (),
                )?;
                return Ok(moved.is_some());
            }
            Settled::Merge => {
                self.merge_move(item, ctx)?;
                return Ok(true);
            }
            Settled::AlreadyThere => return Ok(true),
            Settled::Skip => return Ok(false),
        };
        let moved = attempt_elevated(
            &mut self.for_all,
            ctx,
            &item.label,
            |_| {
                check_free(&item.src, &item.label)?;
                move_path(&item.src, &to)
                    .map_err(|e| explain_folder_refusal(&item.src, &item.label, e))?;
                Ok(())
            },
            || AdminRequest::Move {
                from: admin_path(&item.src),
                to: admin_path(&to),
                replace: false,
            },
            |_| (),
        )?
        .is_some();
        if moved && item.top {
            self.placed_top.push((item.src.clone(), to));
        }
        Ok(moved)
    }

    /// Moves what the folder `item.src` holds into the folder already at `item.dst`,
    /// settling each clash, then removes `item.src` if that left it empty.
    fn merge_move(&mut self, item: &Item, ctx: &mut JobCtx) -> Result<(), IpcError> {
        let Some(names) = children(&mut self.for_all, &item.src, &item.label, ctx)? else {
            return Ok(());
        };
        for name in names {
            ctx.checkpoint()?;
            let child = Item {
                src: item.src.join(&name),
                dst: item.dst.join(&name),
                label: format!("{}\\{}", item.label, name.to_string_lossy()),
                kind: Kind::Rename,
                top: false,
            };
            self.rename(&child, ctx)?;
        }
        let _ = fs::remove_dir(&item.src);
        Ok(())
    }
}

/// Writes the finished job to the journal: its `ops` row, and the step undoing what it
/// placed fresh. A journal that can't be written costs undo, not the job.
fn record(
    journal: &Journal,
    job: &CopyJob,
    run: &Run<'_>,
    result: &Result<JobSummary, IpcError>,
    started_ms: i64,
) {
    let mut steps = if run.placed_top.is_empty() {
        Vec::new()
    } else {
        vec![match job.mode {
            // The folders made for a copy hold all it placed: one undo removes them whole.
            CopyMode::Copy if !run.made_folders.is_empty() => UndoStep::Copy {
                created: run
                    .made_folders
                    .first()
                    .and_then(|outermost| Created::of(outermost).ok())
                    .into_iter()
                    .collect(),
            },
            CopyMode::Copy => UndoStep::Copy {
                created: run
                    .placed_top
                    .iter()
                    .filter_map(|(_, dst)| Created::of(dst).ok())
                    .collect(),
            },
            CopyMode::Move => UndoStep::Move {
                moved: run
                    .placed_top
                    .iter()
                    .map(|(src, dst)| Moved {
                        from: src.clone(),
                        to: dst.clone(),
                    })
                    .collect(),
            },
        }]
    };
    // A move into folders it made: older steps, so once the move is undone each folder
    // goes while it is empty, the innermost first (as a New folder's undo does).
    if job.mode == CopyMode::Move && !steps.is_empty() {
        let made = run
            .made_folders
            .iter()
            .map(|path| UndoStep::MakeFolder { path: path.clone() });
        steps.splice(0..0, made);
    }
    let op = OpRecord {
        kind: job.verb().to_owned(),
        state: state_of(result).to_owned(),
        started_ms,
        finished_ms: now_ms(),
        items: run.items_total,
        done: run.tally.done,
        skipped: run.tally.skipped,
        failed: failure_of(result),
        summary: summary_of(&job.sources),
    };
    if let Err(e) = journal.record(&op, &steps) {
        tracing::warn!(
            "the undo journal missed a {}: {}",
            job.verb(),
            e.detail.unwrap_or(e.message)
        );
    }
}

/// The `ops.state` a job ended in.
pub(crate) fn state_of(result: &Result<JobSummary, IpcError>) -> &'static str {
    match result {
        Ok(_) => "done",
        Err(e) if e.code == ErrorCode::Cancelled => "cancelled",
        Err(_) => "failed",
    }
}

pub(crate) fn failure_of(result: &Result<JobSummary, IpcError>) -> Option<String> {
    match result {
        Err(e) if e.code != ErrorCode::Cancelled => Some(e.message.clone()),
        _ => None,
    }
}

/// "“a.txt”", or "“a.txt” and 2 more", as the Finished jobs list shows a job.
pub(crate) fn summary_of(paths: &[PathBuf]) -> String {
    let Some(first) = paths.first() else {
        return String::new();
    };
    match paths.len() - 1 {
        0 => format!("“{}”", label_of(first)),
        more => format!("“{}” and {more} more", label_of(first)),
    }
}
/// What `src` is, asking when it can't be read; `None` when skipped.
fn kind_of(
    for_all: &mut ForAll,
    src: &Path,
    label: &str,
    ctx: &mut JobCtx,
) -> Result<Option<Kind>, IpcError> {
    attempt(for_all, ctx, label, |_| {
        let meta = fs::symlink_metadata(src)?;
        let kind = meta.file_type();
        Ok(if kind.is_symlink() {
            Kind::Link
        } else if kind.is_dir() {
            Kind::Folder
        } else {
            Kind::File(meta.len())
        })
    })
}

/// The names in `dir`, asking when it can't be read; `None` when skipped.
fn children(
    for_all: &mut ForAll,
    dir: &Path,
    label: &str,
    ctx: &mut JobCtx,
) -> Result<Option<Vec<OsString>>, IpcError> {
    attempt(for_all, ctx, label, |_| {
        let names = fs::read_dir(dir)?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        Ok(names)
    })
}

/// Makes a free name from a taken one, told which names are taken.
type Naming = fn(&str, &dyn Fn(&str) -> bool) -> String;

/// `dst`'s folder, with a free name `naming` makes from `dst`'s.
fn beside(dst: &Path, naming: Naming) -> PathBuf {
    let folder = dst.parent().unwrap_or(dst);
    let name = label_of(dst);
    folder.join(naming(&name, &|n| {
        fs::symlink_metadata(folder.join(n)).is_ok()
    }))
}

/// After a move, the source folders whose contents all went go too: deepest first, and
/// only those made or merged into at the target, so a folder never reached, or one still
/// holding a skipped item, stays.
// SIMPLIFICATION: a source folder Windows won't remove (another program's current folder,
// say) stays without a word; its contents have moved.
fn remove_emptied_folders(items: &[Item], made: &[usize]) {
    for &at in made.iter().rev() {
        let _ = fs::remove_dir(&items[at].src);
    }
}

/// Removes a link itself, or the file a Replace puts a link in place of.
/// Replaces `dst` with a copy of the link `src`, made under a temporary name first, so a
/// link that can't be made (no right to make symbolic links) leaves `dst` as it was.
fn replace_with_link(
    src: &Path,
    dst: &Path,
    make: fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let temp = partial_path(dst);
    // A leftover from a run that was killed.
    let _ = remove_link(&temp);
    make(src, &temp)?;
    move_replacing(&temp, dst).inspect_err(|_| {
        let _ = remove_link(&temp);
    })
}

/// Puts `src` over `dst` (Replace). MoveFileExW won't replace a read-only file, for an
/// administrator either, so the mark goes first when it's what stands in the way.
pub(crate) fn move_over(src: &Path, dst: &Path) -> io::Result<()> {
    match move_replacing(src, dst) {
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            let attributes = fs::symlink_metadata(dst).map(|m| m.file_attributes());
            let Ok(attributes) = attributes else {
                return Err(e);
            };
            if attributes & READ_ONLY == 0 {
                return Err(e);
            }
            let kept = attributes & !READ_ONLY;
            files_win::set_attributes(dst, if kept == 0 { NORMAL } else { kept })?;
            move_replacing(src, dst)
        }
        done => done,
    }
}

/// FILE_ATTRIBUTE_READONLY and FILE_ATTRIBUTE_NORMAL.
const READ_ONLY: u32 = 0x1;
const NORMAL: u32 = 0x80;

fn remove_link(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.file_type().is_symlink_dir() {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

/// The last check before a copy takes its real name: the same size and, with `bytes`,
/// the same bytes.
pub(crate) fn verify_copy(source: &Path, copy: &Path, bytes: bool) -> io::Result<()> {
    let (want, got) = (fs::metadata(source)?.len(), fs::metadata(copy)?.len());
    if want != got {
        return Err(io::Error::other(format!(
            "the copy has {got} bytes, the original {want}"
        )));
    }
    if bytes && !same_bytes(source, copy)? {
        return Err(io::Error::other(
            "the copy's bytes differ from the original's",
        ));
    }
    Ok(())
}

pub(crate) fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
    const CHUNK: usize = 1 << 20;
    let mut a = BufReader::with_capacity(CHUNK, File::open(a)?);
    let mut b = BufReader::with_capacity(CHUNK, File::open(b)?);
    loop {
        let (x, y) = (a.fill_buf()?, b.fill_buf()?);
        if x.is_empty() || y.is_empty() {
            return Ok(x.is_empty() && y.is_empty());
        }
        let n = x.len().min(y.len());
        if x[..n] != y[..n] {
            return Ok(false);
        }
        a.consume(n);
        b.consume(n);
    }
}

pub(crate) const PARTIAL: &str = ".files-partial";

/// Where a copy is written before it takes its real name (DESIGN D-16):
/// `name.files-partial`, the name shortened when the whole would pass the 255 characters
/// Windows allows in a name.
pub(crate) fn partial_path(dst: &Path) -> PathBuf {
    let name = dst.file_name().unwrap_or_default().to_string_lossy();
    let room = 255 - PARTIAL.len();
    let mut kept = String::new();
    let mut units = 0;
    for c in name.chars() {
        units += c.len_utf16();
        if units > room {
            break;
        }
        kept.push(c);
    }
    dst.with_file_name(format!("{kept}{PARTIAL}"))
}

fn label_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || files_win::plain(path).display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The last name in `path`; empty for a root.
fn name_of(path: &Path) -> String {
    path.file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned())
}

/// The name each planned path whose name Windows can't take gets in `style` (B-20):
/// Windows' own (`safe_name`), numbered as Keep both numbers a name when another landing
/// in the same folder in this job has it already, so two never meet there.
fn safe_names(planned: &[&Path], style: SafeStyle) -> HashMap<PathBuf, String> {
    // By folder, the names landing there as they are.
    let mut taken: HashMap<&Path, HashSet<String>> = HashMap::new();
    for path in planned {
        let name = name_of(path);
        if name_problem(&name).is_none() {
            let folder = path.parent().unwrap_or(path);
            taken.entry(folder).or_default().insert(name.to_lowercase());
        }
    }
    let mut safe = HashMap::new();
    for path in planned {
        let name = name_of(path);
        if name_problem(&name).is_none() {
            continue;
        }
        let names = taken.entry(path.parent().unwrap_or(path)).or_default();
        let mut chosen = safe_name(&name, style);
        if names.contains(&chosen.to_lowercase()) {
            chosen = keep_both_name(&chosen, &|n| names.contains(&n.to_lowercase()));
        }
        names.insert(chosen.to_lowercase());
        safe.insert(path.to_path_buf(), chosen);
    }
    safe
}

/// `planned` under `target`, with each name on its way that `safe` replaces replaced: a
/// folder's new name carries everything inside it.
fn renamed_path(target: &Path, planned: &Path, safe: &HashMap<PathBuf, String>) -> PathBuf {
    let Ok(inside) = planned.strip_prefix(target) else {
        return planned.to_path_buf();
    };
    let (mut walked, mut renamed) = (target.to_path_buf(), target.to_path_buf());
    for name in inside.components() {
        walked.push(name);
        match safe.get(&walked) {
            Some(new) => renamed.push(new),
            None => renamed.push(name),
        }
    }
    renamed
}

/// Whether two paths name one file or folder.
fn is_same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if is_within(&a, &b) && is_within(&b, &a))
}

/// Whether `inner` is `outer` or inside it, as Windows compares names: ignoring case.
fn is_within(inner: &Path, outer: &Path) -> bool {
    let inner = inner.to_string_lossy().to_lowercase();
    let outer = outer.to_string_lossy().to_lowercase();
    let outer = outer.trim_end_matches('\\');
    inner == outer || inner.starts_with(&format!("{outer}\\"))
}

/// ERROR_DISK_FULL or ERROR_HANDLE_DISK_FULL: no room left on the target.
fn is_disk_full(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(112 | 39))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_that_cannot_be_made_leaves_the_target_as_it_was() {
        let place = tempfile::tempdir().unwrap();
        let dst = place.path().join("a.txt");
        fs::write(&dst, "old").unwrap();
        // No right to make symbolic links: ERROR_PRIVILEGE_NOT_HELD.
        let refused = replace_with_link(Path::new("src"), &dst, |_, _| {
            Err(io::Error::from_raw_os_error(1314))
        });
        assert_eq!(refused.unwrap_err().raw_os_error(), Some(1314));
        assert_eq!(fs::read_to_string(&dst).unwrap(), "old");
        // One that can be made takes the name, and nothing is left beside it.
        replace_with_link(Path::new("src"), &dst, |_, made| fs::write(made, "new")).unwrap();
        assert_eq!(fs::read_to_string(&dst).unwrap(), "new");
        assert!(!partial_path(&dst).exists());
    }

    #[test]
    fn a_long_name_keeps_its_partial_name_within_windows_limit() {
        let name = "n".repeat(250);
        let partial = partial_path(&Path::new(r"C:\t").join(&name));
        let partial_name = partial.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(partial_name.encode_utf16().count(), 255);
        assert!(partial_name.ends_with(PARTIAL));
        assert_eq!(
            partial_path(Path::new(r"C:\t\a.txt")),
            Path::new(r"C:\t\a.txt.files-partial")
        );
    }

    #[test]
    fn misnamed_items_get_names_free_beside_them() {
        let planned: Vec<PathBuf> = [r"C:\t\a:b", r"C:\t\a?b", r"C:\t\A_B", r"C:\t\d\a:b"]
            .map(PathBuf::from)
            .to_vec();
        let planned: Vec<&Path> = planned.iter().map(PathBuf::as_path).collect();
        let under = safe_names(&planned, SafeStyle::Underscore);
        // "A_B" lands there as it is, so the two that would become it are numbered.
        assert_eq!(under[Path::new(r"C:\t\a:b")], "a_b (2)");
        assert_eq!(under[Path::new(r"C:\t\a?b")], "a_b (3)");
        assert_eq!(
            under[Path::new(r"C:\t\d\a:b")],
            "a_b",
            "another folder's names are its own"
        );
        assert!(!under.contains_key(Path::new(r"C:\t\A_B")));
        let look = safe_names(&planned, SafeStyle::LookAlike);
        assert_eq!(look[Path::new(r"C:\t\a:b")], "a꞉b");
        assert_eq!(look[Path::new(r"C:\t\a?b")], "a？b");
    }

    #[test]
    fn a_folder_renamed_carries_what_it_holds() {
        let target = Path::new(r"\\?\C:\t");
        let safe = HashMap::from([
            (target.join("x."), "x".to_owned()),
            (target.join(r"x.\nul"), "nul_".to_owned()),
        ]);
        let renamed = |p: &str| renamed_path(target, &target.join(p), &safe);
        assert_eq!(renamed("x."), target.join("x"));
        assert_eq!(renamed(r"x.\nul"), target.join(r"x\nul_"));
        assert_eq!(renamed(r"x.\a.txt"), target.join(r"x\a.txt"));
        assert_eq!(renamed("fine.txt"), target.join("fine.txt"));
    }

    #[test]
    fn inside_ignores_case_but_not_a_shared_prefix() {
        assert!(is_within(Path::new(r"C:\A\b"), Path::new(r"c:\a")));
        assert!(is_within(Path::new(r"C:\a"), Path::new(r"C:\A")));
        assert!(!is_within(Path::new(r"C:\ab"), Path::new(r"C:\a")));
    }
}

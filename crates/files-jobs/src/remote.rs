//! Jobs between a server and this PC (DESIGN 9.3 and 10; review F6, F8 and the second
//! round G1 to G35): copies and moves either way, and deletes on a server, through the
//! queue with progress, questions, pause and cancel. The server is reached through
//! `RemoteSide` (remote_side.rs).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::windows::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use files_core::{ErrorCode, IpcError, SafeStyle, format_size, name_problem, safe_name};

use crate::ask::{self, Asked, ClashKind, ForAll};
use crate::clash::{item_info, keep_both_name};
use crate::copy::{CopyMode, NAMES_LISTED, PARTIAL, move_over};
use crate::extract_job::check_space_with;
use crate::journal::{Journal, now_ms};
use crate::queue::{JobCtx, cancelled_error};
use crate::remote_side::{RemoteEnv, RemoteItem, RemoteSide};
use crate::{Answer, DiskId, ItemInfo, JobSummary, JobWork, NameMap, Question};

/// The seconds between tries of an upload that dropped (DESIGN 10); then it asks.
const BACKOFF: [u64; 4] = [1, 2, 4, 8];
/// The walk caps (DESIGN Part II `shell.props`): 16 levels, 100,000 entries.
const MAX_DEPTH: usize = 16;
const MAX_ITEMS: usize = 100_000;
/// How far past its listed size a download may run before it stops, so a file still being
/// written can't fill this PC's disk: a tenth more, and 64 KB.
const GROWTH_MARGIN: u64 = 64 * 1024;
/// How long Wait pauses between tries of a send.
const WAIT_BETWEEN_TRIES: Duration = Duration::from_secs(1);

enum Way {
    Down { sources: Vec<String>, into: PathBuf },
    Up { sources: Vec<PathBuf>, into: String },
}

/// Copies or moves between a server and this PC.
pub struct RemoteCopyJob {
    side: Arc<dyn RemoteSide>,
    way: Way,
    mode: CopyMode,
    env: RemoteEnv,
    journal: Option<Arc<Journal>>,
    /// This job's mark in its partial files' names, so two jobs never share one (G7).
    tag: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
}

/// One thing a job brings over.
#[derive(Debug, Clone)]
struct Item {
    /// Where it is on the server (a download).
    remote: String,
    /// Where it is on this PC, as a `\\?\` path (an upload).
    local: Option<PathBuf>,
    /// Its names below the target folder, one per level.
    parts: Vec<String>,
    kind: Kind,
    /// A link to a file on the server: deleting it deletes only the link (G2).
    is_link: bool,
    size: u64,
    modified_ms: i64,
}

impl Item {
    fn shown(&self) -> String {
        self.parts.join("\\")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Done,
    Skipped,
}

/// How the job is going.
#[derive(Default)]
struct Tally {
    items: u64,
    bytes: u64,
    skipped: u64,
    /// "For all remaining" answers (G8).
    for_all: ForAll,
    /// This PC's paths (lowercase) the job wrote: Replace never goes over one (G6).
    written: HashSet<String>,
    /// Folders skipped: what they hold is skipped with them (G8).
    skipped_folders: Vec<Vec<String>>,
    /// What was left out and why, said beside the counts at the end (G16, G18).
    passed_over: Vec<String>,
}

impl Tally {
    fn count(&mut self, outcome: Outcome) {
        match outcome {
            Outcome::Done => self.items += 1,
            Outcome::Skipped => self.skipped += 1,
        }
    }

    fn under_skipped(&self, parts: &[String]) -> bool {
        self.skipped_folders
            .iter()
            .any(|folder| parts.len() > folder.len() && parts.starts_with(folder))
    }

    /// An item left out while planning, counted as skipped and said at the end.
    fn pass_over(&mut self, what: String) {
        self.passed_over.push(what);
        self.skipped += 1;
    }

    fn summary(&self) -> JobSummary {
        JobSummary {
            items_done: self.items,
            items_skipped: self.skipped,
            bytes_done: self.bytes,
        }
    }
}

impl RemoteCopyJob {
    /// Fetches the server's `sources` into the folder `into` on this PC.
    pub fn download(
        side: Arc<dyn RemoteSide>,
        sources: Vec<String>,
        into: PathBuf,
        mode: CopyMode,
    ) -> Self {
        Self::new(side, Way::Down { sources, into }, mode)
    }

    /// Sends `sources` on this PC into the server's folder `into`.
    pub fn upload(
        side: Arc<dyn RemoteSide>,
        sources: Vec<PathBuf>,
        into: String,
        mode: CopyMode,
    ) -> Self {
        Self::new(side, Way::Up { sources, into }, mode)
    }

    fn new(side: Arc<dyn RemoteSide>, way: Way, mode: CopyMode) -> Self {
        Self {
            side,
            way,
            mode,
            env: RemoteEnv::default(),
            journal: None,
            tag: new_tag(),
        }
    }

    pub fn with_env(mut self, env: RemoteEnv) -> Self {
        self.env = env;
        self
    }

    /// Kept in the journal while a download runs (G27): should Files stop before it ends,
    /// the next start offers the partial files it left.
    pub fn journal(mut self, journal: Arc<Journal>) -> Self {
        self.journal = Some(journal);
        self
    }

    fn fetch_all(
        &self,
        ctx: &mut JobCtx,
        sources: &[String],
        into: &Path,
    ) -> Result<JobSummary, IpcError> {
        // A folder named by its full path, and there (review F6).
        if !into.is_absolute() || !files_win::verbatim(into).is_dir() {
            return Err(IpcError::new(
                ErrorCode::NotFound,
                format!("There's no folder at “{}”.", into.display()),
            ));
        }
        let token = self
            .journal
            .as_ref()
            .and_then(|journal| journal.begin_copy(into).ok());
        let result = self.fetch_planned(ctx, sources, into);
        if let (Some(journal), Some(token)) = (&self.journal, token) {
            let _ = journal.end_copy(token);
        }
        result
    }

    fn fetch_planned(
        &self,
        ctx: &mut JobCtx,
        sources: &[String],
        into: &Path,
    ) -> Result<JobSummary, IpcError> {
        let mut tally = Tally::default();
        let mut items = Vec::new();
        for source in sources {
            self.plan_remote(ctx, source, &mut items, &mut tally)?;
        }
        let (mut items, left) = settle_names(ctx, items, self.mode == CopyMode::Move)?;
        tally.skipped += left;
        avoid_collisions(&mut items);
        let needed = items
            .iter()
            .filter(|i| i.kind == Kind::File)
            .map(|i| i.size)
            .sum();
        check_space_with(into, needed, self.env.free_space)?;
        ctx.set_totals(items.len() as u64, needed);
        // A move counts a folder once it is gone from the server, at the end.
        let mut made = Vec::new();
        for at in 0..items.len() {
            ctx.checkpoint()?;
            if tally.under_skipped(&items[at].parts) {
                tally.skipped += 1;
                continue;
            }
            let outcome = match items[at].kind {
                Kind::Folder => {
                    let outcome = self.make_local_folder(ctx, into, &mut items, at, &mut tally)?;
                    if outcome == Outcome::Done && self.mode == CopyMode::Move {
                        made.push(at);
                        None
                    } else {
                        Some(outcome)
                    }
                }
                Kind::File => Some(self.fetch_one(ctx, into, &items[at], &mut tally)?),
            };
            if let Some(outcome) = outcome {
                tally.count(outcome);
            }
            ctx.progress(tally.items, tally.bytes, Some(&items[at].shown()));
        }
        // Each folder goes from the server, deepest first, only once it holds nothing (G4).
        for &at in made.iter().rev() {
            ctx.checkpoint()?;
            let outcome = match self.side.remove_empty_folder(&items[at].remote) {
                Ok(()) => Outcome::Done,
                // It holds what wasn't moved (skipped, or arrived meanwhile): it stays.
                Err(_) => Outcome::Skipped,
            };
            tally.count(outcome);
        }
        if let Some(note) = passed_over_note(&tally.passed_over) {
            ctx.note(note);
        }
        Ok(tally.summary())
    }

    /// `source` on the server and, for a folder, all it holds, folders before what they
    /// hold; walked without recursion within Part II's caps (G10), a pause or Cancel heard
    /// at each folder (G9).
    fn plan_remote(
        &self,
        ctx: &mut JobCtx,
        source: &str,
        items: &mut Vec<Item>,
        tally: &mut Tally,
    ) -> Result<(), IpcError> {
        let top = there_name(source);
        let Some(stat) = ask::attempt(&mut tally.for_all, ctx, &top, |_| self.side.stat(source))?
        else {
            tally.skipped += 1;
            return Ok(());
        };
        let mut pending = vec![(source.to_owned(), vec![top.clone()], stat, 0usize)];
        while let Some((path, parts, entry, depth)) = pending.pop() {
            let shown = parts.join("\\");
            let (kind, size, modified_ms) = if entry.is_link {
                // A link to a folder isn't followed; a link to a file brings it (G16).
                match self.side.stat_target(&path) {
                    Ok(target) if target.is_dir => {
                        tally.pass_over(format!("{shown} (a link to a folder)"));
                        continue;
                    }
                    Ok(target) => (Kind::File, target.size, target.modified_ms),
                    Err(_) => {
                        tally.pass_over(format!("{shown} (a link to nothing)"));
                        continue;
                    }
                }
            } else if entry.is_dir {
                (Kind::Folder, 0, entry.modified_ms)
            } else {
                (Kind::File, entry.size, entry.modified_ms)
            };
            if items.len() >= MAX_ITEMS {
                return Err(too_many(&top));
            }
            items.push(Item {
                remote: path.clone(),
                local: None,
                parts: parts.clone(),
                kind,
                is_link: entry.is_link,
                size,
                modified_ms,
            });
            if kind != Kind::Folder {
                continue;
            }
            if depth >= MAX_DEPTH {
                return Err(too_deep(&shown));
            }
            ctx.checkpoint()?;
            let Some(children) =
                ask::attempt(&mut tally.for_all, ctx, &shown, |_| self.side.list(&path))?
            else {
                // What it holds can't be read: it stays where it is.
                tally.skipped_folders.push(parts.clone());
                continue;
            };
            let mut found = Vec::new();
            for child in children {
                // A name that isn't one path part can't be joined to a path (G24).
                if !is_one_part(&child.name) {
                    tally.pass_over(format!(
                        "{shown}\\{} (not a name Files can use)",
                        child.name
                    ));
                    continue;
                }
                let mut child_parts = parts.clone();
                child_parts.push(child.name.clone());
                found.push((
                    join_remote(&path, &child.name),
                    child_parts,
                    child,
                    depth + 1,
                ));
            }
            // Taken in the order listed.
            pending.extend(found.into_iter().rev());
        }
        Ok(())
    }

    /// A folder here for a server folder. One already there is asked about as a local
    /// copy asks (G35); one skipped or that can't be made takes what it holds with it (G8).
    fn make_local_folder(
        &self,
        ctx: &mut JobCtx,
        into: &Path,
        items: &mut [Item],
        at: usize,
        tally: &mut Tally,
    ) -> Result<Outcome, IpcError> {
        let local = files_win::verbatim(&parts_under(into, &items[at].parts));
        if let Ok(there) = item_info(&local) {
            let source = ItemInfo {
                name: last(&items[at].parts),
                is_dir: true,
                size: None,
                modified_ms: items[at].modified_ms,
            };
            let kind = if there.is_dir {
                ClashKind::Folders
            } else {
                ClashKind::Mixed
            };
            match clash_answer(ctx, &mut tally.for_all, source, there, kind)? {
                Answer::Merge if kind == ClashKind::Folders => return Ok(Outcome::Done),
                Answer::KeepBoth => rename_subtree(items, at, &name_of(&beside_free(&local))),
                _ => {
                    tally.skipped_folders.push(items[at].parts.clone());
                    return Ok(Outcome::Skipped);
                }
            }
        }
        let local = files_win::verbatim(&parts_under(into, &items[at].parts));
        let shown = items[at].shown();
        match ask::attempt(&mut tally.for_all, ctx, &shown, |_| {
            fs::create_dir(&local).map_err(IpcError::from)
        })? {
            Some(()) => {
                tally.written.insert(key_of(&local));
                Ok(Outcome::Done)
            }
            None => {
                tally.skipped_folders.push(items[at].parts.clone());
                Ok(Outcome::Skipped)
            }
        }
    }

    /// Fetches one file through this job's own partial name beside it, which takes the
    /// real name only when whole, never over a file unless the answer was Replace (F6, G6,
    /// G17). A move then deletes the server's file, and only while it is as it was (G4).
    fn fetch_one(
        &self,
        ctx: &mut JobCtx,
        into: &Path,
        item: &Item,
        tally: &mut Tally,
    ) -> Result<Outcome, IpcError> {
        let shown = item.shown();
        let local = files_win::verbatim(&parts_under(into, &item.parts));
        let source = ItemInfo {
            name: last(&item.parts),
            is_dir: false,
            size: Some(item.size),
            modified_ms: item.modified_ms,
        };
        let Some((mut target, mut replace)) = self.settle_local(ctx, &local, &source, tally)?
        else {
            return Ok(Outcome::Skipped);
        };
        let partial = target.with_file_name(partial_name(&name_of(&target), &self.tag));
        let (done, base) = (tally.items, tally.bytes);
        let fetched = ask::attempt(&mut tally.for_all, ctx, &shown, |ctx| {
            self.fetch_into(ctx, item, &partial, &shown, done, base)
        });
        let total = match fetched {
            Ok(Some(total)) => total,
            Ok(None) => {
                let _ = fs::remove_file(&partial);
                return Ok(Outcome::Skipped);
            }
            Err(e) => {
                let _ = fs::remove_file(&partial);
                return Err(e);
            }
        };
        // Where it came from, and its time on the server (G33), before it takes its name.
        self.side.mark_downloaded(&partial);
        set_local_modified(&partial, item.modified_ms);
        // A failed final move keeps the fetched file for Retry (G17).
        let placed = loop {
            if !replace && fs::symlink_metadata(&target).is_ok() {
                // The name was taken meanwhile: the clash is asked again (G17).
                match self.settle_local(ctx, &target, &source, tally)? {
                    Some((again, over)) => {
                        target = again;
                        replace = over;
                        continue;
                    }
                    None => break false,
                }
            }
            let moved = ask::attempt(&mut tally.for_all, ctx, &shown, |_| {
                let moved = if replace {
                    move_over(&partial, &target)
                } else {
                    files_win::move_path(&partial, &target)
                };
                moved.map_err(IpcError::from)
            });
            match moved {
                Ok(Some(())) => break true,
                Ok(None) => break false,
                Err(e) => {
                    let _ = fs::remove_file(&partial);
                    return Err(e);
                }
            }
        };
        if !placed {
            let _ = fs::remove_file(&partial);
            return Ok(Outcome::Skipped);
        }
        tally.written.insert(key_of(&target));
        tally.bytes += total;
        if self.mode == CopyMode::Copy {
            return Ok(Outcome::Done);
        }
        let now = if item.is_link {
            self.side.stat_target(&item.remote)
        } else {
            self.side.stat(&item.remote)
        };
        if !matches!(now, Ok(now) if now.size == item.size && now.modified_ms == item.modified_ms) {
            tally.passed_over.push(format!(
                "{shown} (it changed on the server while it was copied, so it stays there)"
            ));
            return Ok(Outcome::Skipped);
        }
        let removed = ask::attempt(&mut tally.for_all, ctx, &shown, |_| {
            self.side.remove_file(&item.remote)
        })?;
        Ok(if removed.is_some() {
            Outcome::Done
        } else {
            Outcome::Skipped
        })
    }

    /// One try at fetching `item` into `partial`, made anew (G5, G7). It stops past the
    /// size the listing gave (G20), and while paused it waits, then goes on from what the
    /// partial holds (G31).
    fn fetch_into(
        &self,
        ctx: &mut JobCtx,
        item: &Item,
        partial: &Path,
        shown: &str,
        done: u64,
        base: u64,
    ) -> Result<u64, IpcError> {
        let _ = fs::remove_file(partial);
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(partial)
            .map_err(IpcError::from)?;
        let limit = item.size + item.size / 10 + GROWTH_MARGIN;
        let mut have = 0u64;
        loop {
            let (mut paused, mut grew) = (false, false);
            let got = self
                .side
                .download(&item.remote, partial, have, &mut |bytes| {
                    if have + bytes > limit {
                        grew = true;
                        return false;
                    }
                    ctx.progress(done, base + have + bytes, Some(shown));
                    if ctx.is_paused() {
                        paused = true;
                        return false;
                    }
                    !ctx.is_cancelled()
                });
            match got {
                Err(_) if paused => {
                    ctx.checkpoint()?;
                    have = fs::metadata(partial).map_err(IpcError::from)?.len();
                }
                Err(_) if grew => {
                    return Err(IpcError::new(
                        ErrorCode::TooBig,
                        format!(
                            "{shown} kept growing past the {} the server listed, so Files \
                             stopped fetching it.",
                            format_size(item.size)
                        ),
                    ));
                }
                Err(e) => return Err(e),
                Ok(total) => {
                    let held = fs::metadata(partial).map_err(IpcError::from)?.len();
                    // Whole: what is here is what was read, and a move takes only the
                    // size the listing gave (G4).
                    if held != total || (self.mode == CopyMode::Move && total != item.size) {
                        return Err(IpcError::new(
                            ErrorCode::RemoteDown,
                            format!("{shown} didn't arrive whole from {}.", self.side.host()),
                        )
                        .retryable());
                    }
                    return Ok(total);
                }
            }
        }
    }

    /// Where a fetched file goes once a clash is settled, and whether over the one there;
    /// None leaves it out. Never over a file this job wrote (G6).
    fn settle_local(
        &self,
        ctx: &mut JobCtx,
        local: &Path,
        source: &ItemInfo,
        tally: &mut Tally,
    ) -> Result<Option<(PathBuf, bool)>, IpcError> {
        let Ok(there) = item_info(local) else {
            return Ok(Some((local.to_path_buf(), false)));
        };
        let is_dir = there.is_dir;
        let kind = if is_dir {
            ClashKind::Mixed
        } else {
            ClashKind::Files
        };
        let answer = clash_answer(ctx, &mut tally.for_all, source.clone(), there, kind)?;
        let is_ours = tally.written.contains(&key_of(local));
        Ok(match answer {
            Answer::Replace if !is_dir && !is_ours => Some((local.to_path_buf(), true)),
            Answer::Replace if !is_dir => Some((beside_free(local), false)),
            Answer::KeepBoth => Some((beside_free(local), false)),
            _ => None,
        })
    }

    fn send_all(
        &self,
        ctx: &mut JobCtx,
        sources: &[PathBuf],
        into: &str,
    ) -> Result<JobSummary, IpcError> {
        let mut tally = Tally::default();
        let mut items = Vec::new();
        for source in sources {
            self.plan_local(ctx, source, &mut items, &mut tally)?;
        }
        let total = items
            .iter()
            .filter(|i| i.kind == Kind::File)
            .map(|i| i.size)
            .sum();
        ctx.set_totals(items.len() as u64, total);
        let mut made = Vec::new();
        for at in 0..items.len() {
            ctx.checkpoint()?;
            if tally.under_skipped(&items[at].parts) {
                tally.skipped += 1;
                continue;
            }
            let outcome = match items[at].kind {
                Kind::Folder => {
                    let outcome = self.make_remote_folder(ctx, into, &mut items, at, &mut tally)?;
                    if outcome == Outcome::Done && self.mode == CopyMode::Move {
                        made.push(at);
                        None
                    } else {
                        Some(outcome)
                    }
                }
                Kind::File => {
                    let remote = join_parts(into, &items[at].parts);
                    Some(self.send_one(ctx, &remote, &items[at], &mut tally)?)
                }
            };
            if let Some(outcome) = outcome {
                tally.count(outcome);
            }
            ctx.progress(tally.items, tally.bytes, Some(&items[at].shown()));
        }
        // A move: each folder here goes, deepest first, once it holds nothing.
        for &at in made.iter().rev() {
            let outcome = match items[at].local.as_ref().map(fs::remove_dir) {
                Some(Ok(())) => Outcome::Done,
                _ => Outcome::Skipped,
            };
            tally.count(outcome);
        }
        if let Some(note) = passed_over_note(&tally.passed_over) {
            ctx.note(note);
        }
        Ok(tally.summary())
    }

    /// `source` here and, for a folder, all it holds, read through `\\?\` paths (G15) with
    /// this PC's own times (G11); an entry that can't be read is noted and left (G18).
    fn plan_local(
        &self,
        ctx: &mut JobCtx,
        source: &Path,
        items: &mut Vec<Item>,
        tally: &mut Tally,
    ) -> Result<(), IpcError> {
        let top = name_of(source);
        let mut pending = vec![(files_win::verbatim(source), vec![top.clone()], 0usize)];
        while let Some((path, parts, depth)) = pending.pop() {
            let shown = parts.join("\\");
            let meta = match fs::symlink_metadata(&path) {
                Ok(meta) => meta,
                Err(e) => {
                    tally.pass_over(format!("{shown} ({e})"));
                    continue;
                }
            };
            let kind_of = meta.file_type();
            let is_link =
                kind_of.is_symlink() || kind_of.is_symlink_dir() || kind_of.is_symlink_file();
            let (kind, size, modified_ms) = if is_link {
                // A link to a file sends what it points at; a link to a folder is left.
                match fs::metadata(&path) {
                    Ok(target) if target.is_dir() => {
                        tally.pass_over(format!("{shown} (a link to a folder)"));
                        continue;
                    }
                    Ok(target) => (Kind::File, target.len(), modified_ms_of(&target)),
                    Err(e) => {
                        tally.pass_over(format!("{shown} (a link to nothing: {e})"));
                        continue;
                    }
                }
            } else if meta.is_dir() {
                (Kind::Folder, 0, modified_ms_of(&meta))
            } else {
                (Kind::File, meta.len(), modified_ms_of(&meta))
            };
            if items.len() >= MAX_ITEMS {
                return Err(too_many(&top));
            }
            items.push(Item {
                remote: String::new(),
                local: Some(path.clone()),
                parts: parts.clone(),
                kind,
                is_link,
                size,
                modified_ms,
            });
            if kind != Kind::Folder {
                continue;
            }
            if depth >= MAX_DEPTH {
                return Err(too_deep(&shown));
            }
            ctx.checkpoint()?;
            let entries = match fs::read_dir(&path) {
                Ok(entries) => entries,
                Err(e) => {
                    tally.passed_over.push(format!("what {shown} holds ({e})"));
                    continue;
                }
            };
            let mut found = Vec::new();
            for entry in entries {
                match entry {
                    Ok(entry) => {
                        let mut child_parts = parts.clone();
                        child_parts.push(entry.file_name().to_string_lossy().into_owned());
                        found.push((entry.path(), child_parts, depth + 1));
                    }
                    Err(e) => tally.pass_over(format!("an entry in {shown} ({e})")),
                }
            }
            found.sort_by(|a, b| a.0.cmp(&b.0));
            pending.extend(found.into_iter().rev());
        }
        Ok(())
    }

    /// A folder on the server for a folder here; one already there is asked about (G35),
    /// and only "not there" counts as not there (G3).
    fn make_remote_folder(
        &self,
        ctx: &mut JobCtx,
        into: &str,
        items: &mut [Item],
        at: usize,
        tally: &mut Tally,
    ) -> Result<Outcome, IpcError> {
        let remote = join_parts(into, &items[at].parts);
        let shown = items[at].shown();
        let Some(there) = self.there(ctx, tally, &remote, &shown)? else {
            tally.skipped_folders.push(items[at].parts.clone());
            return Ok(Outcome::Skipped);
        };
        if let Some(there) = there {
            let source = ItemInfo {
                name: last(&items[at].parts),
                is_dir: true,
                size: None,
                modified_ms: items[at].modified_ms,
            };
            let is_folder = there.is_dir && !there.is_link;
            let kind = if is_folder {
                ClashKind::Folders
            } else {
                ClashKind::Mixed
            };
            match clash_answer(ctx, &mut tally.for_all, source, info_of(&there), kind)? {
                Answer::Merge if is_folder => return Ok(Outcome::Done),
                Answer::KeepBoth => {
                    let free = self.free_remote_name(&remote);
                    rename_subtree(items, at, &there_name(&free));
                }
                _ => {
                    tally.skipped_folders.push(items[at].parts.clone());
                    return Ok(Outcome::Skipped);
                }
            }
        }
        let remote = join_parts(into, &items[at].parts);
        match ask::attempt(&mut tally.for_all, ctx, &shown, |_| {
            self.side.make_folder(&remote)
        })? {
            Some(()) => Ok(Outcome::Done),
            None => {
                tally.skipped_folders.push(items[at].parts.clone());
                Ok(Outcome::Skipped)
            }
        }
    }

    /// Sends one file. Replace sends it under a free name first, and only once it arrived
    /// whole does the old one go and the new take its name (G14); nothing is ever replaced
    /// without asking (G3).
    fn send_one(
        &self,
        ctx: &mut JobCtx,
        remote: &str,
        item: &Item,
        tally: &mut Tally,
    ) -> Result<Outcome, IpcError> {
        let shown = item.shown();
        let Some(local) = item.local.clone() else {
            return Ok(Outcome::Skipped);
        };
        let Some(there) = self.there(ctx, tally, remote, &shown)? else {
            return Ok(Outcome::Skipped);
        };
        let (target, replace) = match there {
            None => (remote.to_owned(), false),
            Some(there) => {
                let source = ItemInfo {
                    name: last(&item.parts),
                    is_dir: false,
                    size: Some(item.size),
                    modified_ms: item.modified_ms,
                };
                let kind = if there.is_dir || there.is_link {
                    ClashKind::Mixed
                } else {
                    ClashKind::Files
                };
                match clash_answer(ctx, &mut tally.for_all, source, info_of(&there), kind)? {
                    Answer::Replace if kind == ClashKind::Files => (remote.to_owned(), true),
                    Answer::KeepBoth => (self.free_remote_name(remote), false),
                    _ => return Ok(Outcome::Skipped),
                }
            }
        };
        let send_to = if replace {
            self.free_remote_name(&target)
        } else {
            target.clone()
        };
        let partial = join_remote(
            parent_of(&send_to),
            &partial_name(&there_name(&send_to), &self.tag),
        );
        if !self.send_resuming(ctx, &local, &partial, &send_to, item, tally)? {
            return Ok(Outcome::Skipped);
        }
        self.side.set_modified(&send_to, item.modified_ms);
        if replace {
            let removed = ask::attempt(&mut tally.for_all, ctx, &shown, |_| {
                match self.side.remove_file(&target) {
                    Err(e) if e.code == ErrorCode::NotFound => Ok(()),
                    other => other,
                }
            })?;
            let renamed = match removed {
                Some(()) => ask::attempt(&mut tally.for_all, ctx, &shown, |_| {
                    self.side.rename(&send_to, &target)
                })?,
                None => None,
            };
            if renamed.is_none() {
                tally
                    .passed_over
                    .push(format!("{shown} (sent as {})", there_name(&send_to)));
                return Ok(Outcome::Skipped);
            }
        }
        tally.bytes += item.size;
        // A move: the file here goes only once its copy has its own name there (G14).
        if self.mode == CopyMode::Move {
            let removed = ask::attempt(&mut tally.for_all, ctx, &shown, |_| {
                fs::remove_file(&local).map_err(IpcError::from)
            })?;
            if removed.is_none() {
                return Ok(Outcome::Skipped);
            }
        }
        Ok(Outcome::Done)
    }

    /// Sends `local` to `path` through this job's partial file (DESIGN 10): a dropped
    /// connection is tried again after 1, 2, 4 and 8 seconds, from where the partial ends
    /// while the file here is unchanged (G5, G22); then it asks, Wait and "for all" kept
    /// (G8). A file that arrives short, or changed while it was sent (G21), is sent once
    /// more, whole. No partial is left on the server however it ends (G13). False when
    /// skipped.
    fn send_resuming(
        &self,
        ctx: &mut JobCtx,
        local: &Path,
        partial: &str,
        path: &str,
        item: &Item,
        tally: &mut Tally,
    ) -> Result<bool, IpcError> {
        let shown = item.shown();
        let (done, base) = (tally.items, tally.bytes);
        // Only what this job wrote is ever resumed into: anything with its name goes first.
        self.side.remove_partial(partial);
        // The stamp of the file here the partial was written from.
        let mut written: Option<(u64, Option<SystemTime>)> = None;
        let (mut tries, mut waiting, mut resent) = (0usize, false, false);
        loop {
            if let Err(e) = ctx.checkpoint() {
                self.side.remove_partial(partial);
                return Err(e);
            }
            let error = match stamp_of(local) {
                Err(e) => e,
                Ok(stamp) => {
                    let mut from = if written == Some(stamp) && self.side.can_resume() {
                        self.side.partial_size(partial)
                    } else {
                        0
                    };
                    if from > stamp.0 {
                        from = 0;
                    }
                    if from == 0 {
                        self.side.remove_partial(partial);
                    }
                    let mut paused = false;
                    let sent = self
                        .side
                        .upload_into(local, partial, path, from, &mut |bytes| {
                            ctx.progress(done, base + from + bytes, Some(&shown));
                            if ctx.is_paused() {
                                paused = true;
                                return false;
                            }
                            !ctx.is_cancelled()
                        });
                    written = Some(stamp);
                    match sent {
                        Ok(()) => {
                            let same = stamp_of(local).ok() == Some(stamp);
                            let whole = same
                                && matches!(self.side.stat(path), Ok(there) if there.size == stamp.0);
                            if whole {
                                return Ok(true);
                            }
                            // Torn or short: it goes, and is sent once more whole.
                            let _ = self.side.remove_file(path);
                            written = None;
                            if !resent {
                                resent = true;
                                continue;
                            }
                            resent = false;
                            let host = self.side.host();
                            IpcError::new(
                                ErrorCode::RemoteDown,
                                if same {
                                    format!("{shown} didn't arrive whole on {host}.")
                                } else {
                                    format!("{shown} kept changing while it was sent to {host}.")
                                },
                            )
                        }
                        Err(_) if paused => {
                            if let Err(e) = ctx.checkpoint() {
                                self.side.remove_partial(partial);
                                return Err(e);
                            }
                            continue;
                        }
                        Err(e) if e.code == ErrorCode::Cancelled || ctx.is_cancelled() => {
                            self.side.remove_partial(partial);
                            return Err(cancelled_error());
                        }
                        Err(e) => e,
                    }
                }
            };
            let may_pass = error.retryable;
            if may_pass
                && !waiting
                && let Some(&secs) = BACKOFF.get(tries)
            {
                tries += 1;
                (self.env.sleep)(Duration::from_secs(secs));
                continue;
            }
            if may_pass && waiting {
                if let Err(e) = pause_a_moment(ctx) {
                    self.side.remove_partial(partial);
                    return Err(e);
                }
                continue;
            }
            let answer = match after_failure(ctx, &mut tally.for_all, &shown, error) {
                Ok(answer) => answer,
                Err(e) => {
                    self.side.remove_partial(partial);
                    return Err(e);
                }
            };
            match answer {
                Answer::Retry | Answer::RetryAsAdmin => tries = 0,
                Answer::Wait if may_pass => waiting = true,
                _ => {
                    self.side.remove_partial(partial);
                    return Ok(false);
                }
            }
        }
    }

    /// What has the server name `path`: None when nothing does. Only "not there" means
    /// not there; any other failure is asked about (G3). None outside when skipped.
    fn there(
        &self,
        ctx: &mut JobCtx,
        tally: &mut Tally,
        path: &str,
        shown: &str,
    ) -> Result<Option<Option<RemoteItem>>, IpcError> {
        ask::attempt(&mut tally.for_all, ctx, shown, |_| {
            match self.side.stat(path) {
                Ok(item) => Ok(Some(item)),
                Err(e) if e.code == ErrorCode::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        })
    }

    /// A name beside `path` that nothing on the server has: `a (2).txt`. A name the server
    /// can't say is free counts as taken (G3).
    fn free_remote_name(&self, path: &str) -> String {
        let folder = parent_of(path);
        let taken = |candidate: &str| {
            !matches!(
                self.side.stat(&join_remote(folder, candidate)),
                Err(e) if e.code == ErrorCode::NotFound
            )
        };
        join_remote(folder, &keep_both_name(&there_name(path), &taken))
    }
}

impl JobWork for RemoteCopyJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        match &self.way {
            Way::Down { sources, into } => self.fetch_all(ctx, sources, into),
            Way::Up { sources, into } => self.send_all(ctx, sources, into),
        }
    }

    fn disks(&self) -> Vec<DiskId> {
        let mut folders: Vec<&Path> = match &self.way {
            Way::Down { into, .. } => vec![into.as_path()],
            Way::Up { sources, .. } => sources.iter().filter_map(|s| s.parent()).collect(),
        };
        folders.sort();
        folders.dedup();
        folders
            .into_iter()
            .map(|f| DiskId(files_win::disk_of(f).unwrap_or_else(|| f.display().to_string())))
            .collect()
    }
}

/// Deletes on a server, for good: there is no recycle bin (the window always asks first).
pub struct RemoteDeleteJob {
    side: Arc<dyn RemoteSide>,
    paths: Vec<String>,
}

impl RemoteDeleteJob {
    pub fn new(side: Arc<dyn RemoteSide>, paths: Vec<String>) -> Self {
        Self { side, paths }
    }

    /// Deletes `path`, never through a link (G2), a pause or Cancel heard between entries
    /// (G9).
    fn remove_one(
        &self,
        ctx: &mut JobCtx,
        path: &str,
        shown: &str,
        done: u64,
    ) -> Result<(), IpcError> {
        loop {
            let mut paused = false;
            let gone = self.side.remove_tree(path, &mut |entries| {
                ctx.progress(done, 0, Some(&format!("{shown} ({entries} deleted)")));
                if ctx.is_paused() {
                    paused = true;
                    return false;
                }
                !ctx.is_cancelled()
            });
            match gone {
                Err(_) if paused => ctx.checkpoint()?,
                other => return other,
            }
        }
    }
}

impl JobWork for RemoteDeleteJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        ctx.set_totals(self.paths.len() as u64, 0);
        let mut for_all = ForAll::new();
        let mut summary = JobSummary::default();
        for path in &self.paths {
            ctx.checkpoint()?;
            let shown = there_name(path);
            let done = summary.items_done;
            let removed = ask::attempt(&mut for_all, ctx, &shown, |ctx| {
                self.remove_one(ctx, path, &shown, done)
            })?;
            if removed.is_some() {
                summary.items_done += 1;
            } else {
                summary.items_skipped += 1;
            }
            ctx.progress(summary.items_done, 0, Some(&shown));
        }
        Ok(summary)
    }

    fn disks(&self) -> Vec<DiskId> {
        Vec::new()
    }
}

/// Names Windows can't take, asked about once before anything moves (B-20): renamed in
/// the style chosen, or left out with all they hold, counted as skipped and left where
/// they are (G1).
fn settle_names(
    ctx: &mut JobCtx,
    items: Vec<Item>,
    moving: bool,
) -> Result<(Vec<Item>, u64), IpcError> {
    let renames: Vec<NameMap> = items
        .iter()
        .filter_map(|item| {
            let name = item.parts.last()?;
            let problem = name_problem(name)?;
            Some(NameMap {
                item: item.shown(),
                why: problem.rule(),
                look_alike: safe_name(name, SafeStyle::LookAlike),
                underscores: safe_name(name, SafeStyle::Underscore),
            })
        })
        .collect();
    if renames.is_empty() {
        return Ok((items, 0));
    }
    let more = renames.len().saturating_sub(NAMES_LISTED) as u64;
    let listed = renames.into_iter().take(NAMES_LISTED).collect();
    let answer = ctx
        .ask(Question::Names {
            renames: listed,
            more,
            moving,
        })?
        .answer;
    let style = match answer {
        Answer::LookAlike => SafeStyle::LookAlike,
        Answer::Underscores => SafeStyle::Underscore,
        Answer::Skip => {
            let (kept, left): (Vec<Item>, Vec<Item>) = items
                .into_iter()
                .partition(|item| item.parts.iter().all(|p| name_problem(p).is_none()));
            return Ok((kept, left.len() as u64));
        }
        _ => return Err(cancelled_error()),
    };
    Ok((
        items
            .into_iter()
            .map(|mut item| {
                for part in &mut item.parts {
                    if name_problem(part).is_some() {
                        *part = safe_name(part, style);
                    }
                }
                item
            })
            .collect(),
        0,
    ))
}

/// Gives each planned name that another in the same folder has here already (Windows
/// ignores case) the next free "name (N)", so two never meet in this job (G6); a folder's
/// new name carries all it holds.
fn avoid_collisions(items: &mut [Item]) {
    let mut taken: HashMap<Vec<String>, HashSet<String>> = HashMap::new();
    let mut renamed: Vec<(Vec<String>, Vec<String>)> = Vec::new();
    for item in items.iter_mut() {
        for (old, new) in &renamed {
            if item.parts.len() > old.len() && item.parts.starts_with(old) {
                let rest = item.parts[old.len()..].to_vec();
                item.parts = [new.clone(), rest].concat();
            }
        }
        let Some((name, parent)) = item.parts.split_last() else {
            continue;
        };
        let key: Vec<String> = parent.iter().map(|p| p.to_lowercase()).collect();
        let names = taken.entry(key).or_default();
        if names.contains(&name.to_lowercase()) {
            let free = keep_both_name(name, &|n| names.contains(&n.to_lowercase()));
            let old = item.parts.clone();
            if let Some(last) = item.parts.last_mut() {
                last.clone_from(&free);
            }
            if item.kind == Kind::Folder {
                renamed.push((old, item.parts.clone()));
            }
            names.insert(free.to_lowercase());
        } else {
            names.insert(name.to_lowercase());
        }
    }
}

/// Renames the folder at `at` to `name`, with everything after it that it holds.
fn rename_subtree(items: &mut [Item], at: usize, name: &str) {
    let old = items[at].parts.clone();
    let depth = old.len() - 1;
    for item in &mut items[at..] {
        if item.parts.starts_with(&old) {
            item.parts[depth] = name.to_owned();
        }
    }
}

/// The clash question's answer, or the one given for all of its kind.
fn clash_answer(
    ctx: &mut JobCtx,
    for_all: &mut ForAll,
    source: ItemInfo,
    target: ItemInfo,
    kind: ClashKind,
) -> Result<Answer, IpcError> {
    if let Some(&answer) = for_all.get(&Asked::Clash(kind)) {
        return Ok(answer);
    }
    let given = ctx.ask(Question::Clash { source, target })?;
    if given.for_all {
        for_all.insert(Asked::Clash(kind), given.answer);
    }
    Ok(given.answer)
}

/// What to do after `error`: the "for all" answer when one was given (Wait only for a
/// failure that may pass), else the question's, kept for all when asked to (G8).
fn after_failure(
    ctx: &mut JobCtx,
    for_all: &mut ForAll,
    label: &str,
    error: IpcError,
) -> Result<Answer, IpcError> {
    let may_pass = error.retryable;
    if let Some(&answer) = for_all.get(&Asked::Failed)
        && (answer != Answer::Wait || may_pass)
    {
        return Ok(answer);
    }
    let given = ctx.ask(Question::Failed {
        item: label.to_owned(),
        error,
    })?;
    if given.for_all && !matches!(given.answer, Answer::Retry | Answer::RetryAsAdmin) {
        for_all.insert(Asked::Failed, given.answer);
    }
    Ok(given.answer)
}

/// Waits before Wait tries again, still answering pause and cancel.
fn pause_a_moment(ctx: &mut JobCtx) -> Result<(), IpcError> {
    let until = Instant::now() + WAIT_BETWEEN_TRIES;
    while Instant::now() < until {
        ctx.checkpoint()?;
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// What was left out, said beside the counts once the job ends.
fn passed_over_note(passed: &[String]) -> Option<IpcError> {
    if passed.is_empty() {
        return None;
    }
    let listed = passed
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    let more = passed.len().saturating_sub(3);
    Some(IpcError::new(
        ErrorCode::Invalid,
        if more == 0 {
            format!("Left out: {listed}.")
        } else {
            format!("Left out: {listed}; and {more} more.")
        },
    ))
}

fn too_many(top: &str) -> IpcError {
    IpcError::new(
        ErrorCode::TooBig,
        format!("{top} holds more than 100,000 items, so Files stopped before copying anything."),
    )
}

fn too_deep(shown: &str) -> IpcError {
    IpcError::new(
        ErrorCode::TooBig,
        format!(
            "Stopped at 16 levels deep: {shown} goes deeper, so Files stopped before copying \
             anything."
        ),
    )
}

/// A mark for one job's partial files, unique while Files runs.
fn new_tag() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{:x}{n:x}", now_ms().rem_euclid(0x100_0000))
}

/// `name.<tag>.files-partial`, the name shortened so the whole stays within the 255
/// characters a name may have (G7).
fn partial_name(name: &str, tag: &str) -> String {
    let tail = format!(".{tag}{PARTIAL}");
    let room = 255usize.saturating_sub(tail.encode_utf16().count());
    let mut kept = String::new();
    let mut units = 0;
    for c in name.chars() {
        units += c.len_utf16();
        if units > room {
            break;
        }
        kept.push(c);
    }
    format!("{kept}{tail}")
}

/// Gives a fetched file the server's modified time (G33).
fn set_local_modified(path: &Path, modified_ms: i64) {
    let Ok(ms) = u64::try_from(modified_ms) else {
        return;
    };
    if ms == 0 {
        return;
    }
    if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(UNIX_EPOCH + Duration::from_millis(ms));
    }
}

fn modified_ms_of(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// A file's size and time: a partial written for one version is never resumed for another.
fn stamp_of(path: &Path) -> Result<(u64, Option<SystemTime>), IpcError> {
    let meta = fs::metadata(path).map_err(IpcError::from)?;
    Ok((meta.len(), meta.modified().ok()))
}

fn info_of(item: &RemoteItem) -> ItemInfo {
    ItemInfo {
        name: item.name.clone(),
        is_dir: item.is_dir,
        size: (!item.is_dir).then_some(item.size),
        modified_ms: item.modified_ms,
    }
}

/// One name a path can be joined with: not empty, `.` or `..`, and no `/` (G24).
fn is_one_part(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

fn parts_under(folder: &Path, parts: &[String]) -> PathBuf {
    let mut path = folder.to_path_buf();
    for part in parts {
        path.push(part);
    }
    path
}

fn join_remote(folder: &str, name: &str) -> String {
    format!("{}/{name}", folder.trim_end_matches('/'))
}

fn join_parts(folder: &str, parts: &[String]) -> String {
    format!("{}/{}", folder.trim_end_matches('/'), parts.join("/"))
}

fn parent_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(parent, _)| parent)
}

/// A server path's last name.
fn there_name(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_owned()
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn last(parts: &[String]) -> String {
    parts.last().cloned().unwrap_or_default()
}

/// How the written set knows a path here, as Windows does: case aside.
fn key_of(path: &Path) -> String {
    files_win::plain(path).to_string_lossy().to_lowercase()
}

/// A name beside `local` that nothing here has: `a (2).txt`.
fn beside_free(local: &Path) -> PathBuf {
    let folder = local.parent().unwrap_or(local);
    let taken = |name: &str| fs::symlink_metadata(folder.join(name)).is_ok();
    folder.join(keep_both_name(&name_of(local), &taken))
}

//! Jobs between a server and this PC (DESIGN 9.3 and 10; review F6 and F8): copies and
//! moves either way, and deletes on a server, through the queue with progress, questions
//! and cancel. The app reaches the server through `RemoteSide`.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use files_core::{ErrorCode, IpcError, SafeStyle, name_problem, safe_name};

use crate::clash::{item_info, keep_both_name};
use crate::copy::{CopyMode, NAMES_LISTED};
use crate::extract_job::check_space_with;
use crate::queue::{JobCtx, cancelled_error};
use crate::{Answer, DiskId, ItemInfo, JobSummary, JobWork, NameMap, Question};

/// One item on a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteItem {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: i64,
}

/// A live server as a remote job reaches it; paths are the server's own (`/srv/a.txt`).
pub trait RemoteSide: Send + Sync {
    /// The server as messages name it.
    fn host(&self) -> String;
    /// Whether an upload cut short can go on from the partial file it left.
    fn can_resume(&self) -> bool;
    fn stat(&self, path: &str) -> Result<RemoteItem, IpcError>;
    fn list(&self, path: &str) -> Result<Vec<RemoteItem>, IpcError>;
    /// Fetches `path` into `local` from byte `from`; `watch` hears the bytes fetched so far
    /// in this call and answers whether to go on. The file's whole size.
    fn download(
        &self,
        path: &str,
        local: &Path,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<u64, IpcError>;
    /// The bytes a cut-short upload to `path` left in its partial file.
    fn partial_size(&self, path: &str) -> u64;
    /// Sends `local` to `path` through its partial file, from byte `from`; it takes its
    /// name only when whole, and never over another file.
    fn upload(
        &self,
        local: &Path,
        path: &str,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), IpcError>;
    fn make_folder(&self, path: &str) -> Result<(), IpcError>;
    /// Renames; a name already taken is refused, never replaced.
    fn rename(&self, from: &str, to: &str) -> Result<(), IpcError>;
    /// Deletes a file, or a folder with all it holds, for good: there is no recycle bin.
    fn remove(&self, path: &str) -> Result<(), IpcError>;
    /// Drops what a cut-short upload to `path` left, if anything.
    fn remove_partial(&self, path: &str);
    /// Marks a fetched file with where it came from (Mark of the Web).
    fn mark_downloaded(&self, local: &Path);
}

/// What a remote job needs from this PC, replaced in tests.
#[derive(Clone)]
pub struct RemoteEnv {
    pub free_space: fn(&Path) -> io::Result<u64>,
    /// The wait between tries of an upload that dropped.
    pub sleep: Arc<dyn Fn(Duration) + Send + Sync>,
}

impl Default for RemoteEnv {
    fn default() -> Self {
        Self {
            free_space: files_win::free_space,
            // SIMPLIFICATION: a wait isn't cut short by Cancel; the ceiling is 8 s (the
            // last wait). Upgrade: wait on the job's orders instead.
            sleep: Arc::new(std::thread::sleep),
        }
    }
}

/// The seconds between tries of an upload that dropped (DESIGN 10); then it asks.
const BACKOFF: [u64; 4] = [1, 2, 4, 8];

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
}

/// One thing a job brings over: its names below the target folder, one per level.
struct Item {
    /// Where it is now: a server path, or a path on this PC.
    from: String,
    parts: Vec<String>,
    is_dir: bool,
    size: u64,
    modified_ms: i64,
    /// Which chosen source it is part of.
    top: usize,
}

impl Item {
    fn shown(&self) -> String {
        self.parts.join("\\")
    }
}

/// How the job is going.
#[derive(Default)]
struct Tally {
    items: u64,
    bytes: u64,
    skipped: u64,
    /// Sources with something left behind: a move leaves those where they are.
    kept: HashSet<usize>,
    /// The answer to every remaining clash, once given "for all".
    clash: Option<Answer>,
}

impl RemoteCopyJob {
    /// Fetches the server's `sources` into the folder `into` on this PC.
    pub fn download(
        side: Arc<dyn RemoteSide>,
        sources: Vec<String>,
        into: PathBuf,
        mode: CopyMode,
    ) -> Self {
        Self {
            side,
            way: Way::Down { sources, into },
            mode,
            env: RemoteEnv::default(),
        }
    }

    /// Sends `sources` on this PC into the server's folder `into`.
    pub fn upload(
        side: Arc<dyn RemoteSide>,
        sources: Vec<PathBuf>,
        into: String,
        mode: CopyMode,
    ) -> Self {
        Self {
            side,
            way: Way::Up { sources, into },
            mode,
            env: RemoteEnv::default(),
        }
    }

    pub fn with_env(mut self, env: RemoteEnv) -> Self {
        self.env = env;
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
        let mut items = Vec::new();
        for (top, source) in sources.iter().enumerate() {
            let stat = self.side.stat(source)?;
            self.plan_remote(source, vec![stat.name.clone()], &stat, top, &mut items)?;
        }
        let items = settle_names(ctx, items, self.mode == CopyMode::Move)?;
        let needed = items.iter().filter(|i| !i.is_dir).map(|i| i.size).sum();
        check_space_with(into, needed, self.env.free_space)?;
        ctx.set_totals(items.len() as u64, needed);
        let mut tally = Tally::default();
        for item in &items {
            ctx.checkpoint()?;
            let local = files_win::verbatim(&parts_under(into, &item.parts));
            let placed = if item.is_dir {
                self.make_local_folder(ctx, &local, item)?
            } else {
                self.fetch_one(ctx, &local, item, &mut tally)?
            };
            if placed {
                tally.items += 1;
            } else {
                tally.skipped += 1;
                tally.kept.insert(item.top);
            }
            ctx.progress(tally.items, tally.bytes, Some(&item.shown()));
        }
        if self.mode == CopyMode::Move {
            for (top, source) in sources.iter().enumerate() {
                if !tally.kept.contains(&top) {
                    self.with_retry(ctx, source, || self.side.remove(source))?;
                }
            }
        }
        Ok(JobSummary {
            items_done: tally.items,
            items_skipped: tally.skipped,
            bytes_done: tally.bytes,
        })
    }

    /// `path` on the server and, for a folder, all it holds, in the order they're made.
    fn plan_remote(
        &self,
        path: &str,
        parts: Vec<String>,
        stat: &RemoteItem,
        top: usize,
        items: &mut Vec<Item>,
    ) -> Result<(), IpcError> {
        items.push(Item {
            from: path.to_owned(),
            parts: parts.clone(),
            is_dir: stat.is_dir,
            size: stat.size,
            modified_ms: stat.modified_ms,
            top,
        });
        if !stat.is_dir {
            return Ok(());
        }
        for child in self.side.list(path)? {
            let child_path = format!("{}/{}", path.trim_end_matches('/'), child.name);
            let mut child_parts = parts.clone();
            child_parts.push(child.name.clone());
            self.plan_remote(&child_path, child_parts, &child, top, items)?;
        }
        Ok(())
    }

    /// A folder here for a server folder: one already there takes what comes.
    fn make_local_folder(
        &self,
        ctx: &mut JobCtx,
        local: &Path,
        item: &Item,
    ) -> Result<bool, IpcError> {
        loop {
            let made = match fs::symlink_metadata(local) {
                Ok(meta) if meta.is_dir() => Ok(()),
                Ok(_) => Err(IpcError::new(
                    ErrorCode::Invalid,
                    format!("A file named “{}” is already there.", name_of(local)),
                )),
                Err(_) => fs::create_dir(local).map_err(IpcError::from),
            };
            if let Err(e) = made {
                if !ask_failed(ctx, &item.shown(), e)? {
                    return Ok(false);
                }
                continue;
            }
            return Ok(true);
        }
    }

    /// Fetches one file through its partial name, which takes the real name only when
    /// whole and never over a file there unless the answer was Replace (review F6).
    fn fetch_one(
        &self,
        ctx: &mut JobCtx,
        local: &Path,
        item: &Item,
        tally: &mut Tally,
    ) -> Result<bool, IpcError> {
        let source = ItemInfo {
            name: item.parts.last().cloned().unwrap_or_default(),
            is_dir: false,
            size: Some(item.size),
            modified_ms: item.modified_ms,
        };
        let Some((target, replace)) = settle_local(ctx, local, source, &mut tally.clash)? else {
            return Ok(false);
        };
        let partial = with_suffix(&target, ".files-partial");
        let shown = item.shown();
        loop {
            let (done, base) = (tally.items, tally.bytes);
            let fetched = self.side.download(&item.from, &partial, 0, &mut |bytes| {
                ctx.progress(done, base + bytes, Some(&shown));
                !ctx.is_cancelled()
            });
            let placed = fetched.and_then(|size| {
                let got = fs::metadata(&partial).map_err(IpcError::from)?.len();
                if got != size {
                    return Err(IpcError::new(
                        ErrorCode::RemoteDown,
                        format!("{shown} didn't arrive whole from {}.", self.side.host()),
                    ));
                }
                let moved = if replace {
                    files_win::move_replacing(&partial, &target)
                } else {
                    files_win::move_path(&partial, &target)
                };
                moved.map_err(IpcError::from).map(|()| size)
            });
            match placed {
                Ok(size) => {
                    self.side.mark_downloaded(&target);
                    tally.bytes += size;
                    return Ok(true);
                }
                Err(e) => {
                    // Nothing half fetched stays behind.
                    let _ = fs::remove_file(&partial);
                    if ctx.is_cancelled() {
                        return Err(cancelled_error());
                    }
                    if !ask_failed(ctx, &shown, e)? {
                        return Ok(false);
                    }
                }
            }
        }
    }

    fn send_all(
        &self,
        ctx: &mut JobCtx,
        sources: &[PathBuf],
        into: &str,
    ) -> Result<JobSummary, IpcError> {
        let mut items = Vec::new();
        for (top, source) in sources.iter().enumerate() {
            plan_local(source, vec![name_of(source)], top, &mut items)?;
        }
        let total = items.iter().filter(|i| !i.is_dir).map(|i| i.size).sum();
        ctx.set_totals(items.len() as u64, total);
        let mut tally = Tally::default();
        for item in &items {
            ctx.checkpoint()?;
            let remote = format!("{}/{}", into.trim_end_matches('/'), item.parts.join("/"));
            let placed = if item.is_dir {
                self.make_remote_folder(ctx, &remote, item)?
            } else {
                self.send_one(ctx, &remote, item, &mut tally)?
            };
            if placed {
                tally.items += 1;
                if self.mode == CopyMode::Move && !item.is_dir {
                    // Sent and checked: the file here goes (folders go at the end).
                    let path = PathBuf::from(&item.from);
                    self.with_retry(ctx, &item.shown(), || {
                        fs::remove_file(&path).map_err(IpcError::from)
                    })?;
                }
            } else {
                tally.skipped += 1;
                tally.kept.insert(item.top);
            }
            ctx.progress(tally.items, tally.bytes, Some(&item.shown()));
        }
        if self.mode == CopyMode::Move {
            // Emptied folders go, deepest first; one still holding something stays.
            for item in items.iter().rev().filter(|i| i.is_dir) {
                if !tally.kept.contains(&item.top) {
                    let _ = fs::remove_dir(&item.from);
                }
            }
        }
        Ok(JobSummary {
            items_done: tally.items,
            items_skipped: tally.skipped,
            bytes_done: tally.bytes,
        })
    }

    /// A folder on the server for a folder here: one already there takes what comes.
    fn make_remote_folder(
        &self,
        ctx: &mut JobCtx,
        remote: &str,
        item: &Item,
    ) -> Result<bool, IpcError> {
        loop {
            let made = match self.side.stat(remote) {
                Ok(there) if there.is_dir => Ok(()),
                Ok(_) => Err(IpcError::new(
                    ErrorCode::Invalid,
                    format!("A file named “{}” is already there.", there_name(remote)),
                )),
                Err(_) => self.side.make_folder(remote),
            };
            if let Err(e) = made {
                if !ask_failed(ctx, &item.shown(), e)? {
                    return Ok(false);
                }
                continue;
            }
            return Ok(true);
        }
    }

    /// Sends one file; Replace sends it under a free name first, and only once it arrived
    /// whole does the old one go and the new take its name.
    fn send_one(
        &self,
        ctx: &mut JobCtx,
        remote: &str,
        item: &Item,
        tally: &mut Tally,
    ) -> Result<bool, IpcError> {
        let target = match self.side.stat(remote) {
            Err(_) => Some((remote.to_owned(), false)),
            Ok(there) => {
                let source = ItemInfo {
                    name: item.parts.last().cloned().unwrap_or_default(),
                    is_dir: false,
                    size: Some(item.size),
                    modified_ms: item.modified_ms,
                };
                let target = ItemInfo {
                    name: there.name.clone(),
                    is_dir: there.is_dir,
                    size: (!there.is_dir).then_some(there.size),
                    modified_ms: there.modified_ms,
                };
                match clash_answer(ctx, source, target, &mut tally.clash)? {
                    Answer::Replace if !there.is_dir => Some((remote.to_owned(), true)),
                    Answer::KeepBoth => Some((self.free_remote_name(remote), false)),
                    _ => None,
                }
            }
        };
        let Some((target, replace)) = target else {
            return Ok(false);
        };
        let send_to = if replace {
            self.free_remote_name(&target)
        } else {
            target.clone()
        };
        if !self.send_resuming(ctx, Path::new(&item.from), &send_to, item, tally)? {
            return Ok(false);
        }
        if replace {
            self.with_retry(ctx, &item.shown(), || {
                self.side.remove(&target)?;
                self.side.rename(&send_to, &target)
            })?;
        }
        Ok(true)
    }

    /// A name beside `remote` that nothing on the server has: `a (2).txt`.
    fn free_remote_name(&self, remote: &str) -> String {
        let (folder, name) = remote.rsplit_once('/').unwrap_or(("", remote));
        let taken = |candidate: &str| self.side.stat(&format!("{folder}/{candidate}")).is_ok();
        format!("{folder}/{}", keep_both_name(name, &taken))
    }

    /// Sends `local` to `remote` (DESIGN 10): a dropped connection is tried again after 1,
    /// 2, 4 and 8 seconds, from where the partial stopped while the file here is
    /// unchanged; then it asks. A file that arrives short is sent once more, whole.
    fn send_resuming(
        &self,
        ctx: &mut JobCtx,
        local: &Path,
        remote: &str,
        item: &Item,
        tally: &mut Tally,
    ) -> Result<bool, IpcError> {
        let shown = item.shown();
        let mut stamp = stamp_of(local)?;
        let mut tries = 0;
        // A partial on the server belongs to this file only once this job wrote it.
        let mut is_ours = false;
        let mut resent_short = false;
        loop {
            ctx.checkpoint()?;
            let now = stamp_of(local)?;
            let from = if is_ours && now == stamp && self.side.can_resume() {
                self.side.partial_size(remote)
            } else {
                0
            };
            stamp = now;
            let (done, base) = (tally.items, tally.bytes);
            let sent = self.side.upload(local, remote, from, &mut |bytes| {
                ctx.progress(done, base + from + bytes, Some(&shown));
                !ctx.is_cancelled()
            });
            match sent {
                Ok(()) => {
                    let arrived = self.side.stat(remote).map(|there| there.size);
                    if arrived.as_ref().is_ok_and(|size| *size == stamp.0) {
                        tally.bytes += stamp.0;
                        return Ok(true);
                    }
                    let _ = self.side.remove(remote);
                    is_ours = false;
                    if !resent_short {
                        resent_short = true;
                        continue;
                    }
                    let short = IpcError::new(
                        ErrorCode::RemoteDown,
                        format!("{shown} didn't arrive whole on {}.", self.side.host()),
                    );
                    if !ask_failed(ctx, &shown, short)? {
                        return Ok(false);
                    }
                    resent_short = false;
                }
                Err(e) => {
                    if ctx.is_cancelled() {
                        self.side.remove_partial(remote);
                        return Err(cancelled_error());
                    }
                    is_ours = true;
                    if e.retryable
                        && let Some(&secs) = BACKOFF.get(tries)
                    {
                        tries += 1;
                        (self.env.sleep)(Duration::from_secs(secs));
                        continue;
                    }
                    if !ask_failed(ctx, &shown, e)? {
                        self.side.remove_partial(remote);
                        return Ok(false);
                    }
                    tries = 0;
                }
            }
        }
    }

    /// Runs `work` until it succeeds, asking after each failure; Skip goes on without it.
    fn with_retry(
        &self,
        ctx: &mut JobCtx,
        shown: &str,
        work: impl Fn() -> Result<(), IpcError>,
    ) -> Result<(), IpcError> {
        loop {
            match work() {
                Ok(()) => return Ok(()),
                Err(e) => {
                    if !ask_failed(ctx, shown, e)? {
                        return Ok(());
                    }
                }
            }
        }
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
}

impl JobWork for RemoteDeleteJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        ctx.set_totals(self.paths.len() as u64, 0);
        let mut summary = JobSummary::default();
        for path in &self.paths {
            ctx.checkpoint()?;
            let shown = there_name(path);
            loop {
                match self.side.remove(path) {
                    Ok(()) => summary.items_done += 1,
                    Err(e) => {
                        if ask_failed(ctx, &shown, e)? {
                            continue;
                        }
                        summary.items_skipped += 1;
                    }
                }
                break;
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
/// the style chosen, or left out with all they hold.
fn settle_names(ctx: &mut JobCtx, items: Vec<Item>, moving: bool) -> Result<Vec<Item>, IpcError> {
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
        return Ok(items);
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
            return Ok(items
                .into_iter()
                .filter(|item| item.parts.iter().all(|p| name_problem(p).is_none()))
                .collect());
        }
        _ => return Err(cancelled_error()),
    };
    Ok(items
        .into_iter()
        .map(|mut item| {
            for part in &mut item.parts {
                if name_problem(part).is_some() {
                    *part = safe_name(part, style);
                }
            }
            item
        })
        .collect())
}

/// `path` here and, for a folder, all it holds; a link to a folder isn't followed.
fn plan_local(
    path: &Path,
    parts: Vec<String>,
    top: usize,
    items: &mut Vec<Item>,
) -> Result<(), IpcError> {
    let meta = fs::symlink_metadata(path).map_err(IpcError::from)?;
    let is_dir = meta.is_dir() && !meta.file_type().is_symlink();
    // A link to a file sends what it points at.
    let size = if is_dir {
        0
    } else {
        fs::metadata(path).map_err(IpcError::from)?.len()
    };
    items.push(Item {
        from: path.display().to_string(),
        parts: parts.clone(),
        is_dir,
        size,
        modified_ms: 0,
        top,
    });
    if !is_dir {
        return Ok(());
    }
    let mut children: Vec<PathBuf> = fs::read_dir(path)
        .map_err(IpcError::from)?
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|child| {
            fs::symlink_metadata(child)
                .is_ok_and(|m| !(m.file_type().is_symlink() && child.is_dir()))
        })
        .collect();
    children.sort();
    for child in children {
        let mut child_parts = parts.clone();
        child_parts.push(name_of(&child));
        plan_local(&child, child_parts, top, items)?;
    }
    Ok(())
}

/// Where a fetched file goes once a clash is settled, and whether over the one there;
/// None leaves it out.
fn settle_local(
    ctx: &mut JobCtx,
    local: &Path,
    source: ItemInfo,
    for_all: &mut Option<Answer>,
) -> Result<Option<(PathBuf, bool)>, IpcError> {
    let Ok(there) = item_info(local) else {
        return Ok(Some((local.to_path_buf(), false)));
    };
    let is_dir = there.is_dir;
    Ok(match clash_answer(ctx, source, there, for_all)? {
        Answer::Replace if !is_dir => Some((local.to_path_buf(), true)),
        Answer::KeepBoth => {
            let folder = local.parent().unwrap_or(local);
            let taken = |name: &str| fs::symlink_metadata(folder.join(name)).is_ok();
            Some((folder.join(keep_both_name(&name_of(local), &taken)), false))
        }
        _ => None,
    })
}

/// The clash question's answer, or the one given for all.
fn clash_answer(
    ctx: &mut JobCtx,
    source: ItemInfo,
    target: ItemInfo,
    for_all: &mut Option<Answer>,
) -> Result<Answer, IpcError> {
    if let Some(answer) = *for_all {
        return Ok(answer);
    }
    let given = ctx.ask(Question::Clash { source, target })?;
    if given.for_all {
        *for_all = Some(given.answer);
    }
    Ok(given.answer)
}

/// Asks about a failure: true to try again, false to skip it; anything else stops.
fn ask_failed(ctx: &mut JobCtx, item: &str, error: IpcError) -> Result<bool, IpcError> {
    match ctx
        .ask(Question::Failed {
            item: item.to_owned(),
            error,
        })?
        .answer
    {
        Answer::Retry | Answer::RetryAsAdmin => Ok(true),
        Answer::Skip => Ok(false),
        _ => Err(cancelled_error()),
    }
}

/// A file's size and time: a partial written for one version is never resumed for another.
fn stamp_of(path: &Path) -> Result<(u64, Option<SystemTime>), IpcError> {
    let meta = fs::metadata(path).map_err(IpcError::from)?;
    Ok((meta.len(), meta.modified().ok()))
}

fn parts_under(folder: &Path, parts: &[String]) -> PathBuf {
    let mut path = folder.to_path_buf();
    for part in parts {
        path.push(part);
    }
    path
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// A server path's last name.
fn there_name(path: &str) -> String {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_owned()
}

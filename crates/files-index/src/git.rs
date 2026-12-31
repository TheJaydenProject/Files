//! Git state (DESIGN Part II "Git overlays", D-27): which entries are untracked, changed,
//! staged or in conflict, and how the branch stands against its upstream, read with gix
//! away from the listing and kept for each repository a tab shows.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::{Duration, Instant};

use gix::bstr::{BStr, ByteSlice};
use gix::status::index_worktree::Item as WorktreeItem;
use gix::status::plumbing::index_as_worktree::EntryStatus;

pub use files_vfs::GitBadge;

/// How long a change waits for the ones that follow it (a build, a checkout) before the
/// work tree is read again.
const QUIET: Duration = Duration::from_millis(300);

/// How long changes may keep coming before the work tree is read anyway: a long build
/// gets a read this often, not one per change.
const MOST_WAIT: Duration = Duration::from_secs(5);

/// How a repository's branch stands, for the status line.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RepoSummary {
    /// The branch's short name, or the commit's short id when HEAD is detached.
    pub branch: String,
    pub ahead: u32,
    pub behind: u32,
    /// The upstream's short name ("origin/main"); None without one.
    pub upstream: Option<String>,
    pub conflicts: u32,
    /// Nothing is changed, staged, untracked or in conflict.
    pub clean: bool,
}

/// Part II's words: "2 ahead, 1 behind origin/main", or "Up to date with origin/main";
/// None without an upstream.
pub fn ahead_behind_text(summary: &RepoSummary) -> Option<String> {
    let upstream = summary.upstream.as_deref()?;
    Some(if summary.ahead == 0 && summary.behind == 0 {
        format!("Up to date with {upstream}")
    } else {
        format!(
            "{} ahead, {} behind {upstream}",
            summary.ahead, summary.behind
        )
    })
}

/// "1 in conflict"; None without conflicts.
pub fn conflicts_text(summary: &RepoSummary) -> Option<String> {
    (summary.conflicts > 0).then(|| format!("{} in conflict", summary.conflicts))
}

/// Why a repository's state couldn't be read.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct GitError(pub String);

fn failed(e: impl std::fmt::Display) -> GitError {
    GitError(e.to_string())
}

/// One read of a repository: each changed entry's state and its folders', by path
/// relative to the work tree.
#[derive(Debug, Clone, Default)]
pub struct RepoStatus {
    pub summary: RepoSummary,
    /// Changed entries and the folders holding them, lower-cased, '/' between names.
    states: HashMap<String, GitBadge>,
    /// Folders git reports whole as untracked, lower-cased.
    untracked: HashSet<String>,
    /// Every tracked file and the folders holding them, lower-cased.
    tracked: HashSet<String>,
}

impl RepoStatus {
    /// Reads the state of the repository whose work tree is `work_tree`.
    //
    // SIMPLIFICATION: every read walks the whole work tree, and the index is left as it
    // was (git itself would write back what it learned); a big repository pays a full
    // status after each burst of changes. Upgrade: the fsmonitor and untracked caches.
    pub fn read(work_tree: &Path) -> Result<RepoStatus, GitError> {
        let repo = gix::open(work_tree).map_err(failed)?;
        let mut changes: Vec<(String, GitBadge)> = Vec::new();
        let mut untracked = HashSet::new();
        let mut conflicted = HashSet::new();
        let mut items = repo
            .status(gix::progress::Discard)
            .map_err(failed)?
            // A submodule shows as a tracked folder; its own state isn't read.
            .index_worktree_submodules(None)
            .index_worktree_rewrites(None)
            .tree_index_track_renames(gix::status::tree_index::TrackRenames::Disabled)
            .into_iter(std::iter::empty::<gix::bstr::BString>())
            .map_err(failed)?;
        for item in &mut items {
            match item.map_err(failed)? {
                gix::status::Item::IndexWorktree(WorktreeItem::Modification {
                    rela_path,
                    status,
                    ..
                }) => {
                    let path = lower(rela_path.as_ref());
                    let state = match status {
                        EntryStatus::Conflict { .. } => {
                            conflicted.insert(path.clone());
                            GitBadge::Conflict
                        }
                        EntryStatus::Change(_) | EntryStatus::IntentToAdd => GitBadge::Modified,
                        // Only the index's record of the file is out of date.
                        EntryStatus::NeedsUpdate(_) => continue,
                    };
                    changes.push((path, state));
                }
                gix::status::Item::IndexWorktree(WorktreeItem::DirectoryContents {
                    entry, ..
                }) => {
                    if entry.status != gix::dir::entry::Status::Untracked {
                        continue;
                    }
                    let path = lower(entry.rela_path.as_ref());
                    if entry.disk_kind.is_some_and(|kind| kind.is_dir()) {
                        untracked.insert(path.clone());
                    }
                    changes.push((path, GitBadge::Untracked));
                }
                gix::status::Item::IndexWorktree(WorktreeItem::Rewrite {
                    dirwalk_entry, ..
                }) => changes.push((lower(dirwalk_entry.rela_path.as_ref()), GitBadge::Modified)),
                gix::status::Item::TreeIndex(change) => {
                    changes.push((lower(change.location()), GitBadge::Staged));
                }
            }
        }
        let index = match items.into_outcome() {
            Some(outcome) => outcome.worktree_index,
            None => repo.index_or_empty().map_err(failed)?.into(),
        };
        let tracked: Vec<String> = index
            .entries()
            .iter()
            .map(|entry| lower(entry.path(&index)))
            .collect();
        let conflicts = u32::try_from(conflicted.len()).unwrap_or(u32::MAX);
        let summary = summary_of(&repo, conflicts, changes.is_empty())?;
        Ok(RepoStatus::from_report(
            summary, changes, untracked, tracked,
        ))
    }

    /// The lookup built from what git reports: changed entries with their states, folders
    /// reported whole as untracked, and every tracked file. Paths are relative to the
    /// work tree, '/' between names, in any case; each folder takes the most pressing
    /// state of what it holds.
    pub fn from_report(
        summary: RepoSummary,
        changes: impl IntoIterator<Item = (String, GitBadge)>,
        untracked_folders: impl IntoIterator<Item = String>,
        tracked_files: impl IntoIterator<Item = String>,
    ) -> RepoStatus {
        let mut tracked = HashSet::new();
        for path in tracked_files {
            let path = path.to_lowercase();
            // A folder already known has its own folders known too.
            for folder in folders_of(&path) {
                if !tracked.insert(folder.to_owned()) {
                    break;
                }
            }
            tracked.insert(path);
        }
        let mut states = HashMap::new();
        for (path, state) in changes {
            let path = path.to_lowercase();
            for folder in folders_of(&path) {
                raise(&mut states, folder, state);
            }
            raise(&mut states, &path, state);
        }
        RepoStatus {
            summary,
            states,
            untracked: untracked_folders
                .into_iter()
                .map(|folder| folder.to_lowercase())
                .collect(),
            tracked,
        }
    }

    /// The state of the entry at `relative` ('/' between names): None for what git
    /// ignores, for `.git` and for anything outside the work tree.
    pub fn badge(&self, relative: &str) -> Option<GitBadge> {
        let key = relative.to_lowercase();
        if let Some(&state) = self.states.get(&key) {
            return Some(state);
        }
        if folders_of(&key).any(|folder| self.untracked.contains(folder)) {
            return Some(GitBadge::Untracked);
        }
        self.tracked.contains(&key).then_some(GitBadge::Clean)
    }
}

/// Windows names don't care about case; git's paths are compared lower-cased.
fn lower(path: &BStr) -> String {
    path.to_str_lossy().to_lowercase()
}

/// The folders holding `path`, innermost first: "a/b/c" gives "a/b", then "a".
fn folders_of(path: &str) -> impl Iterator<Item = &str> {
    std::iter::successors(path.rsplit_once('/').map(|(folder, _)| folder), |folder| {
        folder.rsplit_once('/').map(|(parent, _)| parent)
    })
}

/// Keeps the more pressing of `state` and what `path` has.
fn raise(states: &mut HashMap<String, GitBadge>, path: &str, state: GitBadge) {
    states
        .entry(path.to_owned())
        .and_modify(|now| *now = (*now).max(state))
        .or_insert(state);
}

/// The branch, and how it stands against its upstream when it has one.
fn summary_of(
    repo: &gix::Repository,
    conflicts: u32,
    clean: bool,
) -> Result<RepoSummary, GitError> {
    let head = repo.head().map_err(failed)?;
    let name = head.referent_name().map(ToOwned::to_owned);
    let id = head.id().map(gix::Id::detach);
    let mut summary = RepoSummary {
        branch: match (&name, id) {
            (Some(name), _) => name.as_ref().shorten().to_string(),
            (None, Some(id)) => id.to_hex_with_len(7).to_string(),
            (None, None) => String::new(),
        },
        conflicts,
        clean,
        ..RepoSummary::default()
    };
    // A detached HEAD, a branch with no commit yet, or no upstream: no ahead and behind.
    let (Some(name), Some(id)) = (name, id) else {
        return Ok(summary);
    };
    let Some(Ok(tracking)) =
        repo.branch_remote_tracking_ref_name(name.as_ref(), gix::remote::Direction::Fetch)
    else {
        return Ok(summary);
    };
    // An upstream that was never fetched is no upstream yet.
    let Some(mut upstream) = repo.try_find_reference(tracking.as_ref()).map_err(failed)? else {
        return Ok(summary);
    };
    let theirs = upstream.peel_to_id().map_err(failed)?.detach();
    summary.upstream = Some(tracking.as_ref().shorten().to_string());
    summary.ahead = commits_between(repo, id, theirs)?;
    summary.behind = commits_between(repo, theirs, id)?;
    Ok(summary)
}

/// How many commits `from` has that `hidden` doesn't.
//
// SIMPLIFICATION: counted one by one with no cap; branches that parted long ago walk all
// the history between. Upgrade: stop at a cap and say "10,000+".
fn commits_between(
    repo: &gix::Repository,
    from: gix::ObjectId,
    hidden: gix::ObjectId,
) -> Result<u32, GitError> {
    let walk = repo
        .rev_walk([from])
        .with_hidden([hidden])
        .all()
        .map_err(failed)?;
    let mut count = 0u32;
    for commit in walk {
        commit.map_err(failed)?;
        count = count.saturating_add(1);
    }
    Ok(count)
}

/// The work tree holding `folder`: the nearest folder at or above it with a `.git`. None
/// outside a repository, and inside `.git` itself.
pub fn work_tree_of(folder: &Path) -> Option<PathBuf> {
    if folder
        .components()
        .any(|part| part.as_os_str().eq_ignore_ascii_case(".git"))
    {
        return None;
    }
    folder
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
}

/// `path` relative to `work_tree`, '/' between names, as `RepoStatus::badge` takes it;
/// None when it isn't inside.
pub fn relative_to(work_tree: &Path, path: &Path) -> Option<String> {
    let rest = path.strip_prefix(work_tree).ok()?;
    let names: Vec<_> = rest
        .components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect();
    Some(names.join("/"))
}

/// Whether a change in the work tree can move git's state: git's own object store, logs
/// and lock files change alongside what does (the index, the refs), so they don't count.
fn moves_state(event: &files_win::WatchEvent) -> bool {
    use files_win::WatchEvent as Event;
    match event {
        Event::Created(name) | Event::Removed(name) | Event::Modified(name) => {
            !is_git_bookkeeping(name)
        }
        Event::Renamed { from, to } => !is_git_bookkeeping(from) || !is_git_bookkeeping(to),
        Event::Overflow | Event::Stopped => true,
    }
}

/// `.git\objects\...`, `.git\logs\...` or a lock file inside `.git` (a work tree's own
/// lock files, such as Cargo.lock, are tracked files like any other).
fn is_git_bookkeeping(name: &[u16]) -> bool {
    let name = String::from_utf16_lossy(name)
        .to_ascii_lowercase()
        .replace('/', "\\");
    let Some(inside) = name.strip_prefix(".git\\") else {
        return false;
    };
    ["objects", "logs"]
        .iter()
        .any(|kept| inside == *kept || inside.starts_with(&format!("{kept}\\")))
        || inside.ends_with(".lock")
}

/// What a read that panicked says, for its note.
fn panic_text(panic: &(dyn std::any::Any + Send)) -> String {
    panic
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "the git library stopped unexpectedly".to_owned())
}

type Reader = dyn Fn(&Path) -> Result<RepoStatus, GitError> + Send + Sync;
type Told = dyn Fn(&Path) + Send + Sync;

/// The repositories the tabs show: each read when first shown and again after a change
/// anywhere in its work tree, on a thread of its own; `told` hears of every read.
pub struct RepoMap {
    inner: Mutex<Inner>,
    read: Box<Reader>,
    told: Box<Told>,
    /// Itself, for the watches and the reading threads, which mustn't keep it alive.
    me: Weak<RepoMap>,
}

#[derive(Default)]
struct Inner {
    /// The work tree each viewer (a tab) shows.
    viewers: HashMap<String, PathBuf>,
    repos: HashMap<PathBuf, Repo>,
}

struct Repo {
    /// The last read, or why it failed.
    last: Option<Result<Arc<RepoStatus>, String>>,
    /// A read is under way, or waiting out the quiet time before it.
    is_busy: bool,
    /// Something changed during the read: read once more after it.
    again: bool,
    /// When the last change came: a read waits for `QUIET` without one.
    changed_at: Instant,
    /// Held for its drop, which ends the watch.
    _watch: Option<files_win::WatchHandle>,
}

fn lock(inner: &Mutex<Inner>) -> MutexGuard<'_, Inner> {
    inner.lock().unwrap_or_else(PoisonError::into_inner)
}

impl RepoMap {
    pub fn new(told: impl Fn(&Path) + Send + Sync + 'static) -> Arc<RepoMap> {
        Self::with_reader(RepoStatus::read, told)
    }

    /// As `new`, reading with `read` (tests hold a read back with it).
    pub fn with_reader(
        read: impl Fn(&Path) -> Result<RepoStatus, GitError> + Send + Sync + 'static,
        told: impl Fn(&Path) + Send + Sync + 'static,
    ) -> Arc<RepoMap> {
        Arc::new_cyclic(|me| RepoMap {
            inner: Mutex::default(),
            read: Box::new(read),
            told: Box::new(told),
            me: me.clone(),
        })
    }

    /// `viewer` (a tab) shows `work_tree` now, or no repository; a work tree no viewer
    /// shows is let go, and one shown for the first time is watched and read.
    pub fn show(&self, viewer: &str, work_tree: Option<&Path>) {
        let mut inner = lock(&self.inner);
        match work_tree {
            Some(work_tree) => {
                inner
                    .viewers
                    .insert(viewer.to_owned(), work_tree.to_owned());
            }
            None => {
                inner.viewers.remove(viewer);
            }
        }
        let shown: HashSet<PathBuf> = inner.viewers.values().cloned().collect();
        inner.repos.retain(|work_tree, _| shown.contains(work_tree));
        let Some(work_tree) = work_tree else {
            return;
        };
        if inner.repos.contains_key(work_tree) {
            return;
        }
        let me = self.me.clone();
        let watched = work_tree.to_owned();
        // A work tree that can't be watched (a share without change notices) keeps the
        // state it was first read with.
        let watch = files_core::Address::Local(work_tree.display().to_string())
            .verbatim()
            .and_then(|dir| {
                files_win::watch_tree(&dir, move |event| {
                    if moves_state(&event)
                        && let Some(map) = me.upgrade()
                    {
                        map.refresh(&watched);
                    }
                })
                .ok()
            });
        inner.repos.insert(
            work_tree.to_owned(),
            Repo {
                last: None,
                is_busy: true,
                again: false,
                changed_at: Instant::now(),
                _watch: watch,
            },
        );
        drop(inner);
        self.spawn_read(work_tree, false);
    }

    /// Reads `work_tree` again once its changes pause; changes meanwhile fold into it.
    fn refresh(&self, work_tree: &Path) {
        let mut inner = lock(&self.inner);
        let Some(repo) = inner.repos.get_mut(work_tree) else {
            return;
        };
        repo.changed_at = Instant::now();
        if repo.is_busy {
            repo.again = true;
            return;
        }
        repo.is_busy = true;
        drop(inner);
        self.spawn_read(work_tree, true);
    }

    fn spawn_read(&self, work_tree: &Path, settle: bool) {
        let Some(map) = self.me.upgrade() else {
            return;
        };
        let work_tree = work_tree.to_owned();
        let spawned = std::thread::Builder::new()
            .name("git-status".into())
            .spawn({
                let work_tree = work_tree.clone();
                move || map.read_until_settled(&work_tree, settle)
            });
        if spawned.is_err()
            && let Some(repo) = lock(&self.inner).repos.get_mut(&work_tree)
        {
            repo.is_busy = false;
        }
    }

    /// Reads (once changes pause, when `settle`), and reads again while changes keep
    /// coming; `told` hears of each read. A read that panics leaves a note, as one that
    /// fails does, and the next change reads again.
    fn read_until_settled(&self, work_tree: &Path, mut settle: bool) {
        loop {
            if settle && !self.wait_for_quiet(work_tree) {
                return;
            }
            // This read sees every change so far; only later ones read again.
            match lock(&self.inner).repos.get_mut(work_tree) {
                Some(repo) => repo.again = false,
                None => return,
            }
            let read =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.read)(work_tree)))
                    .unwrap_or_else(|panic| Err(GitError(panic_text(panic.as_ref()))));
            let is_settled = {
                let mut inner = lock(&self.inner);
                // Let go while it read.
                let Some(repo) = inner.repos.get_mut(work_tree) else {
                    return;
                };
                repo.last = Some(
                    read.map(Arc::new)
                        .map_err(|e| format!("Couldn't read the git state: {e}")),
                );
                let is_settled = !repo.again;
                if is_settled {
                    repo.is_busy = false;
                }
                is_settled
            };
            (self.told)(work_tree);
            if is_settled {
                return;
            }
            settle = true;
        }
    }

    /// Waits until `QUIET` passes without a change, or `MOST_WAIT` in all (a long build
    /// gets a read that often); false when the work tree was let go meanwhile.
    fn wait_for_quiet(&self, work_tree: &Path) -> bool {
        let started = Instant::now();
        loop {
            let since = match lock(&self.inner).repos.get(work_tree) {
                Some(repo) => repo.changed_at.elapsed(),
                None => return false,
            };
            let waited = started.elapsed();
            if since >= QUIET || waited >= MOST_WAIT {
                return true;
            }
            std::thread::sleep((QUIET - since).min(MOST_WAIT - waited));
        }
    }

    /// The last read of `work_tree`; None until one lands, and when it failed.
    pub fn status(&self, work_tree: &Path) -> Option<Arc<RepoStatus>> {
        match &lock(&self.inner).repos.get(work_tree)?.last {
            Some(Ok(status)) => Some(Arc::clone(status)),
            _ => None,
        }
    }

    /// Why the last read of `work_tree` failed.
    pub fn note(&self, work_tree: &Path) -> Option<String> {
        match &lock(&self.inner).repos.get(work_tree)?.last {
            Some(Err(note)) => Some(note.clone()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    fn sig() -> gix::actor::SignatureRef<'static> {
        gix::actor::SignatureRef {
            name: "Files test".into(),
            email: "files@example.invalid".into(),
            time: "1700000000 +0000",
        }
    }

    /// Writes `files` into `dir` and commits them over `parents` on HEAD's branch; the
    /// index then holds them, as after a checkout.
    fn commit(
        repo: &gix::Repository,
        files: &[(&str, &str)],
        parents: &[gix::ObjectId],
    ) -> gix::ObjectId {
        let dir = repo.workdir().unwrap();
        let base = match parents.first() {
            Some(&parent) => repo
                .find_commit(parent)
                .unwrap()
                .tree_id()
                .unwrap()
                .detach(),
            None => gix::ObjectId::empty_tree(repo.object_hash()),
        };
        let mut tree = repo.edit_tree(base).unwrap();
        for (name, text) in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, text).unwrap();
            let blob = repo.write_blob(text).unwrap();
            tree.upsert(*name, gix::object::tree::EntryKind::Blob, blob)
                .unwrap();
        }
        let tree = tree.write().unwrap().detach();
        let id = repo
            .commit_as(sig(), sig(), "HEAD", "files", tree, parents.iter().copied())
            .unwrap()
            .detach();
        let mut index = repo.index_from_tree(&tree).unwrap();
        index.write(Default::default(), Default::default()).unwrap();
        id
    }

    fn repo_with(dir: &Path, files: &[(&str, &str)]) -> (gix::Repository, gix::ObjectId) {
        let repo = gix::init(dir).unwrap();
        let id = commit(&repo, files, &[]);
        (repo, id)
    }

    #[test]
    fn untracked_and_clean_badges() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        repo_with(root, &[("kept.txt", "kept"), ("src/lib.rs", "fn f() {}")]);
        std::fs::write(root.join("new.txt"), "new").unwrap();
        std::fs::create_dir(root.join("fresh")).unwrap();
        std::fs::write(root.join("fresh").join("a.txt"), "a").unwrap();
        let status = RepoStatus::read(root).unwrap();
        assert_eq!(status.badge("kept.txt"), Some(GitBadge::Clean));
        assert_eq!(status.badge("src"), Some(GitBadge::Clean));
        assert_eq!(status.badge("SRC/Lib.rs"), Some(GitBadge::Clean));
        assert_eq!(status.badge("new.txt"), Some(GitBadge::Untracked));
        assert_eq!(status.badge("fresh"), Some(GitBadge::Untracked));
        assert_eq!(status.badge("fresh/a.txt"), Some(GitBadge::Untracked));
        assert_eq!(status.badge(".git"), None);
        assert!(!status.summary.clean);
        std::fs::remove_file(root.join("new.txt")).unwrap();
        std::fs::remove_dir_all(root.join("fresh")).unwrap();
        assert!(RepoStatus::read(root).unwrap().summary.clean);
    }

    #[test]
    fn changes_and_staging_show_and_folders_take_the_most_pressing() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let (repo, _) = repo_with(root, &[("a/one.txt", "1"), ("a/two.txt", "2")]);
        std::fs::write(root.join("a").join("one.txt"), "changed").unwrap();
        // Staged: in the index (as `git add` leaves it) but not in HEAD's tree.
        std::fs::write(root.join("a").join("three.txt"), "3").unwrap();
        let mut index = repo.open_index().unwrap();
        let blob = repo.write_blob("3").unwrap().detach();
        index.dangerously_push_entry(
            Default::default(),
            blob,
            gix::index::entry::Flags::empty(),
            gix::index::entry::Mode::FILE,
            "a/three.txt".into(),
        );
        index.sort_entries();
        index.write(Default::default(), Default::default()).unwrap();
        let status = RepoStatus::read(root).unwrap();
        assert_eq!(status.badge("a/one.txt"), Some(GitBadge::Modified));
        assert_eq!(status.badge("a/two.txt"), Some(GitBadge::Clean));
        assert_eq!(status.badge("a/three.txt"), Some(GitBadge::Staged));
        assert_eq!(status.badge("a"), Some(GitBadge::Staged));
        assert!(!status.summary.clean);
    }

    #[test]
    fn a_conflict_shows_and_is_counted() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let (repo, _) = repo_with(root, &[("both.txt", "base")]);
        std::fs::write(
            root.join("both.txt"),
            "<<<<<<<\nours\n=======\ntheirs\n>>>>>>>\n",
        )
        .unwrap();
        // A merge that stopped: the base, ours and theirs in stages 1 to 3.
        let mut index = repo.open_index().unwrap();
        index.remove_entries(|_, _, _| true);
        for (stage, text) in [
            (gix::index::entry::Stage::Base, "base"),
            (gix::index::entry::Stage::Ours, "ours"),
            (gix::index::entry::Stage::Theirs, "theirs"),
        ] {
            let blob = repo.write_blob(text).unwrap().detach();
            index.dangerously_push_entry(
                Default::default(),
                blob,
                gix::index::entry::Flags::from_stage(stage),
                gix::index::entry::Mode::FILE,
                "both.txt".into(),
            );
        }
        index.sort_entries();
        index.write(Default::default(), Default::default()).unwrap();
        let status = RepoStatus::read(root).unwrap();
        assert_eq!(status.badge("both.txt"), Some(GitBadge::Conflict));
        assert_eq!(status.summary.conflicts, 1);
        assert_eq!(
            conflicts_text(&status.summary).as_deref(),
            Some("1 in conflict")
        );
    }

    #[test]
    fn ahead_behind_text() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        let (repo, first) = repo_with(root, &[("a.txt", "1")]);
        let branch = repo.head_name().unwrap().unwrap();
        let short = branch.as_ref().shorten().to_string();
        // origin's copy of the branch: one commit of its own over the first.
        let theirs = {
            let tree = repo.find_commit(first).unwrap().tree_id().unwrap().detach();
            repo.commit_as(
                sig(),
                sig(),
                "refs/remotes/origin/x",
                "theirs",
                tree,
                [first],
            )
            .unwrap()
            .detach()
        };
        let _ = theirs;
        commit(&repo, &[("b.txt", "2")], &[first]);
        let config = root.join(".git").join("config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str(&format!(
            "[remote \"origin\"]\n\turl = https://example.invalid/r.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n[branch \"{short}\"]\n\tremote = origin\n\tmerge = refs/heads/x\n"
        ));
        std::fs::write(&config, text).unwrap();
        let summary = RepoStatus::read(root).unwrap().summary;
        assert_eq!(summary.branch, short);
        assert_eq!(summary.upstream.as_deref(), Some("origin/x"));
        assert_eq!((summary.ahead, summary.behind), (1, 1));
        assert_eq!(
            super::ahead_behind_text(&summary).as_deref(),
            Some("1 ahead, 1 behind origin/x")
        );
        let even = RepoSummary {
            upstream: Some("origin/main".to_owned()),
            ..RepoSummary::default()
        };
        assert_eq!(
            super::ahead_behind_text(&even).as_deref(),
            Some("Up to date with origin/main")
        );
        assert_eq!(super::ahead_behind_text(&RepoSummary::default()), None);
    }

    #[test]
    fn broken_repo_shows_no_badges_and_a_note() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        repo_with(root, &[("kept.txt", "kept")]);
        std::fs::write(root.join(".git").join("index"), b"not an index at all").unwrap();
        assert!(RepoStatus::read(root).is_err());
        let (tx, rx) = mpsc::channel();
        let map = RepoMap::new(move |work_tree: &Path| {
            let _ = tx.send(work_tree.to_owned());
        });
        map.show("tab 1", Some(root));
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).unwrap(), root);
        assert!(map.status(root).is_none());
        let note = map.note(root).unwrap();
        assert!(note.starts_with("Couldn't read the git state"), "{note}");
    }

    #[test]
    fn a_repo_is_read_again_when_its_files_change_and_let_go_when_unseen() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        repo_with(root, &[("kept.txt", "kept")]);
        let (tx, rx) = mpsc::channel();
        let map = RepoMap::new(move |work_tree: &Path| {
            let _ = tx.send(work_tree.to_owned());
        });
        map.show("tab 1", Some(root));
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(map.status(root).unwrap().badge("new.txt"), None);
        std::fs::create_dir(root.join("deep")).unwrap();
        std::fs::write(root.join("deep").join("new.txt"), "new").unwrap();
        let mut read = map.status(root).unwrap();
        for _ in 0..5 {
            if read.badge("deep/new.txt").is_some() {
                break;
            }
            rx.recv_timeout(Duration::from_secs(10)).unwrap();
            read = map.status(root).unwrap();
        }
        assert_eq!(read.badge("deep/new.txt"), Some(GitBadge::Untracked));
        map.show("tab 1", None);
        assert!(map.status(root).is_none());
    }

    #[test]
    fn a_read_that_panics_leaves_a_note_and_reads_again_later() {
        let d = tempfile::tempdir().unwrap();
        let reads = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&reads);
        let (tx, rx) = mpsc::channel();
        let map = RepoMap::with_reader(
            move |_| {
                if counted.fetch_add(1, Ordering::SeqCst) == 0 {
                    panic!("the repository is broken");
                }
                Ok(RepoStatus::default())
            },
            move |work_tree: &Path| {
                let _ = tx.send(work_tree.to_owned());
            },
        );
        map.show("tab 1", Some(d.path()));
        // Generous: the panic hook prints a backtrace first, and where RUST_BACKTRACE is
        // set (GitHub's runners) the first one in a process loads the test's symbols, which
        // can take seconds. A passing run never waits this long.
        let wait = Duration::from_secs(30);
        rx.recv_timeout(wait).unwrap();
        let note = map.note(d.path()).unwrap();
        assert!(note.contains("the repository is broken"), "{note}");
        // Not stuck: the next change reads again.
        map.refresh(d.path());
        rx.recv_timeout(wait).unwrap();
        assert!(map.status(d.path()).is_some());
    }

    #[test]
    fn gits_own_bookkeeping_doesnt_count_as_a_change() {
        let name = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        let changed = |s: &str| moves_state(&files_win::WatchEvent::Modified(name(s)));
        assert!(!changed(r".git\objects\ab\cdef0123"));
        assert!(!changed(r".git\logs\HEAD"));
        assert!(!changed(r".GIT\index.lock"));
        assert!(changed(r".git\index"));
        assert!(changed(r".git\refs\heads\main"));
        assert!(changed(r"src\main.rs"));
        assert!(
            changed("Cargo.lock"),
            "a project's own lock file is tracked"
        );
        // A ref written through its lock file lands under its own name.
        assert!(moves_state(&files_win::WatchEvent::Renamed {
            from: name(r".git\refs\heads\main.lock"),
            to: name(r".git\refs\heads\main"),
        }));
        assert!(moves_state(&files_win::WatchEvent::Overflow));
    }

    #[test]
    fn a_burst_of_changes_reads_once_it_settles() {
        let d = tempfile::tempdir().unwrap();
        let reads = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&reads);
        let (tx, rx) = mpsc::channel();
        let map = RepoMap::with_reader(
            move |_| {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(RepoStatus::default())
            },
            move |work_tree: &Path| {
                let _ = tx.send(work_tree.to_owned());
            },
        );
        map.show("tab 1", Some(d.path()));
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        // Ten changes 50 ms apart (a build writing): one read once they stop.
        for _ in 0..10 {
            map.refresh(d.path());
            std::thread::sleep(Duration::from_millis(50));
        }
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        std::thread::sleep(QUIET * 2);
        assert_eq!(reads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn the_work_tree_is_the_nearest_folder_with_git() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        repo_with(root, &[("src/deep/x.txt", "x")]);
        let deep = root.join("src").join("deep");
        assert_eq!(work_tree_of(&deep).as_deref(), Some(root));
        assert_eq!(work_tree_of(root).as_deref(), Some(root));
        assert_eq!(work_tree_of(&root.join(".git").join("refs")), None);
        assert_eq!(work_tree_of(d.path().parent().unwrap()), None);
        assert_eq!(
            relative_to(root, &deep.join("x.txt")).as_deref(),
            Some("src/deep/x.txt")
        );
        assert_eq!(relative_to(&deep, root), None);
    }
}

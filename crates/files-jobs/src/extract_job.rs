//! Extracting archives as a job (DESIGN Part II "Archives"): Extract here, to a folder of
//! its name, to…, to the other pane, and chosen entries from inside an archive. A zip
//! bomb's numbers ask first; a taken name asks as a copy's clash does; what the job made
//! fresh is one undo step.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use files_archive::{ArchiveError, Item, Unpack, Unpacking, UnsafePath, When};
use files_core::{ErrorCode, IpcError, format_size};

use crate::ask::{Asked, ClashKind, ForAll};
use crate::clash::{item_info, keep_both_name};
use crate::copy::{failure_of, move_over, state_of, summary_of};
use crate::journal::{Journal, OpRecord, now_ms};
use crate::undo::{Created, UndoStep};
use crate::{Answer, DiskId, ItemInfo, JobCtx, JobState, JobSummary, JobWork, Question};

const GIB: u64 = 1024 * 1024 * 1024;
const TICKS_PER_MS: i64 = 10_000;
const FILETIME_TO_UNIX_MS: i64 = 11_644_473_600_000;

/// The endings a folder of its name drops, the two-part ones first.
const ENDINGS: &[&str] = &[
    ".tar.gz", ".tar.xz", ".tar.zst", ".tar.bz2", ".tzst", ".tbz2", ".zip", ".tgz", ".txz", ".tbz",
    ".tar", ".zst", ".bz2", ".7z", ".gz", ".xz",
];

/// When an extraction asks first (decided in the Slice 6 plan).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Bytes unpacked past which it asks: 20 GB.
    pub total: u64,
    /// How many times its own size an archive may unpack to before it asks: 100.
    pub ratio: u64,
}

impl Limits {
    pub const ASK: Limits = Limits {
        total: 20 * GIB,
        ratio: 100,
    };
}

/// Where an archive's entries go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExtractInto {
    /// This folder, as it is: Extract here, Extract to…, Extract to the other pane.
    Folder(PathBuf),
    /// A folder named for the archive, made in this one (Alt+F9).
    OwnFolder(PathBuf),
}

impl ExtractInto {
    fn folder(&self) -> &Path {
        match self {
            ExtractInto::Folder(folder) | ExtractInto::OwnFolder(folder) => folder,
        }
    }
}

/// One archive to extract, whole or in part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractSource {
    pub archive: PathBuf,
    pub password: Option<String>,
    /// The chosen entries' paths inside, as listed; empty for the whole archive.
    pub only: Vec<String>,
    /// The folder inside the archive they're in, left off their names.
    pub base: String,
    pub into: ExtractInto,
}

/// The folder "Extract to a folder of its name" makes for the archive called `name`: the
/// name without its archive ending ("site.tar.gz" makes "site"), or with " files" after
/// it when no ending is there to drop.
pub fn own_folder_name(name: &str) -> String {
    let stem = ENDINGS.iter().find_map(|ending| {
        let at = name.len().checked_sub(ending.len()).filter(|&at| at > 0)?;
        (name.is_char_boundary(at) && name[at..].eq_ignore_ascii_case(ending)).then(|| &name[..at])
    });
    let folder = stem.map_or_else(|| format!("{name} files"), str::to_owned);
    files_core::safe_name(&folder, files_core::SafeStyle::LookAlike)
}

/// Extracts archives, asking before a big unpack and on every clash.
pub struct ExtractJob {
    sources: Vec<ExtractSource>,
    limits: Limits,
    journal: Option<Arc<Journal>>,
}

impl ExtractJob {
    pub fn new(sources: Vec<ExtractSource>) -> Self {
        Self {
            // In `\\?\` form, as is every path made from them, so an archive in `x.` or a
            // target named `x.` is the one read and written, never another a plain path
            // would reach (B-19).
            sources: sources
                .into_iter()
                .map(|source| ExtractSource {
                    archive: files_win::verbatim(&source.archive),
                    into: match source.into {
                        ExtractInto::Folder(f) => ExtractInto::Folder(files_win::verbatim(&f)),
                        ExtractInto::OwnFolder(f) => {
                            ExtractInto::OwnFolder(files_win::verbatim(&f))
                        }
                    },
                    ..source
                })
                .collect(),
            limits: Limits::ASK,
            journal: None,
        }
    }

    /// Asks at other limits than Files' own (tests).
    pub fn limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Records the finished job, and how to undo it, in `journal`.
    pub fn journal(mut self, journal: Arc<Journal>) -> Self {
        self.journal = Some(journal);
        self
    }
}

impl JobWork for ExtractJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        let started_ms = now_ms();
        // Known while it runs: should Files stop first, the next start lists its partials.
        let running: Vec<i64> = self.journal.as_ref().map_or_else(Vec::new, |journal| {
            self.sources
                .iter()
                .filter_map(|s| journal.begin_copy(&files_win::plain(s.into.folder())).ok())
                .collect()
        });
        let mut run = Run::default();
        let result = self.whole(ctx, &mut run);
        if let Some(journal) = &self.journal {
            record(journal, &self.sources, &run, &result, started_ms);
            for token in running {
                let _ = journal.end_copy(token);
            }
        }
        result
    }

    fn disks(&self) -> Vec<DiskId> {
        let mut folders: Vec<&Path> = self
            .sources
            .iter()
            .flat_map(|s| [s.archive.parent(), Some(s.into.folder())])
            .flatten()
            .collect();
        folders.sort();
        folders.dedup();
        folders
            .into_iter()
            .map(|f| DiskId(files_win::disk_of(f).unwrap_or_else(|| f.display().to_string())))
            .collect()
    }
}

/// What the job keeps track of as it works.
#[derive(Default)]
struct Run {
    done: u64,
    skipped: u64,
    bytes: u64,
    items_total: u64,
    for_all: ForAll,
    /// What it made fresh at each target's top: what undo takes away.
    tops: Vec<PathBuf>,
}

impl ExtractJob {
    fn whole(&self, ctx: &mut JobCtx, run: &mut Run) -> Result<JobSummary, IpcError> {
        ctx.set_state(JobState::Counting);
        ctx.list(
            self.sources.iter().map(|s| label_of(&s.archive)),
            self.sources.len(),
        );
        let mut chosen = Vec::new();
        let mut bytes_total = 0;
        for source in &self.sources {
            ctx.checkpoint()?;
            // A big .tar.gz is unpacked once to be counted: Stop ends that read too.
            let read = files_vfs::archive_index_until(
                &source.archive,
                source.password.as_deref(),
                &|| ctx.is_cancelled(),
            );
            let index = match read {
                Ok(index) => index,
                Err(ArchiveError::Stopped) => {
                    ctx.checkpoint()?;
                    return Err(files_vfs::archive_error(
                        &source.archive,
                        ArchiveError::Stopped,
                    ));
                }
                Err(e) => return Err(files_vfs::archive_error(&source.archive, e)),
            };
            let (files, bytes) = index
                .entries
                .iter()
                .filter(|e| !e.is_dir && is_chosen(&source.only, &e.path))
                .fold((0u64, 0u64), |(n, b), e| (n + 1, b.saturating_add(e.size)));
            run.items_total += files;
            if self.too_big(source, bytes, run, ctx)? {
                run.skipped += files;
                continue;
            }
            bytes_total += bytes;
            chosen.push(source);
        }
        if let Some(first) = chosen.first() {
            check_space(first.into.folder(), bytes_total)?;
        }
        ctx.set_totals(run.items_total, bytes_total);
        ctx.set_state(JobState::Running);
        let offset = files_win::utc_offset_minutes();
        for source in chosen {
            let (target, is_fresh) = target_of(source, run)?;
            let mut hooks = Hooks {
                ctx: &mut *ctx,
                run: &mut *run,
                root: &target,
                is_fresh,
                seen: HashSet::new(),
                replacing: HashSet::new(),
                zone: files_archive::zone_of(&source.archive),
                current: String::new(),
                offset,
            };
            files_archive::unpack(
                &Unpacking {
                    archive: &source.archive,
                    password: source.password.as_deref(),
                    target: &target,
                    only: &source.only,
                    base: &source.base,
                    utc_offset_minutes: offset,
                },
                &mut hooks,
            )
            .map_err(|halt| match halt {
                Halt::Archive(e) => files_vfs::archive_error(&source.archive, e),
                Halt::Job(e) => e,
            })?;
        }
        Ok(JobSummary {
            items_done: run.done,
            items_skipped: run.skipped,
            bytes_done: run.bytes,
        })
    }

    /// An archive past the limits asks first (Review Focus 1): true when it is skipped.
    fn too_big(
        &self,
        source: &ExtractSource,
        bytes: u64,
        run: &mut Run,
        ctx: &mut JobCtx,
    ) -> Result<bool, IpcError> {
        let size = fs::metadata(&source.archive).map_or(0, |m| m.len()).max(1);
        let ratio = bytes / size;
        if bytes <= self.limits.total && ratio <= self.limits.ratio {
            return Ok(false);
        }
        let answer = match run.for_all.get(&Asked::BigUnpack) {
            Some(&answer) => answer,
            None => {
                let given = ctx.ask(Question::BigUnpack {
                    archive: label_of(&source.archive),
                    total: bytes,
                    ratio,
                })?;
                if given.for_all {
                    run.for_all.insert(Asked::BigUnpack, given.answer);
                }
                given.answer
            }
        };
        Ok(answer != Answer::ExtractAnyway)
    }
}

/// Whether the entry at `path` inside is among `only` (empty: all), a folder with all it
/// holds.
fn is_chosen(only: &[String], path: &str) -> bool {
    only.is_empty()
        || only.iter().any(|chosen| {
            path == chosen
                || path
                    .strip_prefix(chosen.as_str())
                    .is_some_and(|rest| rest.starts_with('\\'))
        })
}

/// The folder `source`'s entries go in, made when it isn't there, and whether this job
/// made it: then undo takes it whole. A folder of its name with a file in the way takes
/// a name of its own ("pack (2)").
fn target_of(source: &ExtractSource, run: &mut Run) -> Result<(PathBuf, bool), IpcError> {
    let target = match &source.into {
        ExtractInto::Folder(folder) => folder.clone(),
        ExtractInto::OwnFolder(parent) => {
            let name = own_folder_name(&label_of(&source.archive));
            let wanted = parent.join(&name);
            if fs::symlink_metadata(&wanted).is_ok_and(|m| !m.is_dir()) {
                parent.join(keep_both_name(&name, &|n| {
                    fs::symlink_metadata(parent.join(n)).is_ok()
                }))
            } else {
                wanted
            }
        }
    };
    if target.is_dir() {
        return Ok((target, false));
    }
    // Undo takes away the topmost folder made, so parents made with it go too.
    let mut top = target.as_path();
    while let Some(parent) = top.parent()
        && !parent.exists()
    {
        top = parent;
    }
    let top = top.to_path_buf();
    fs::create_dir_all(&target).map_err(|e| {
        IpcError::from(e).with_detail(format!("making {}", files_win::plain(&target).display()))
    })?;
    run.tops.push(top);
    Ok((target, true))
}

/// Fails the job before it starts when the target can't hold it (DESIGN 9.2 table: "Not
/// enough space on E: (needs 4.2 GB, 1.1 GB free)").
fn check_space(target: &Path, needed: u64) -> Result<(), IpcError> {
    check_space_with(target, needed, files_win::free_space)
}

/// `check_space`, asking `free_space` how much room there is.
pub(crate) fn check_space_with(
    target: &Path,
    needed: u64,
    free_space: fn(&Path) -> std::io::Result<u64>,
) -> Result<(), IpcError> {
    // Only the drive counts here, which the plain form names as well.
    let target = &files_win::plain(target);
    // Where Windows can't say how much is free, there's nothing to check up front.
    let Ok(free) = free_space(target) else {
        return Ok(());
    };
    if needed <= free {
        return Ok(());
    }
    let place = files_win::volume_root(target)
        .unwrap_or_else(|| target.to_path_buf())
        .display()
        .to_string();
    Err(IpcError::new(
        ErrorCode::TooBig,
        format!(
            "Not enough space on {} (needs {}, {} free).",
            place.trim_end_matches('\\'),
            format_size(needed),
            format_size(free)
        ),
    ))
}

/// Where an entry goes once a clash is settled, and whether over what is there; None
/// leaves it out.
type Settled = Option<(PathBuf, bool)>;

/// Why the unpacking stopped: the archive's own failure, or the job's (Stop, a refusal).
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

/// The job's side of one archive's unpacking.
struct Hooks<'a> {
    ctx: &'a mut JobCtx,
    run: &'a mut Run,
    root: &'a Path,
    /// The job made `root`: undo takes it whole, not what is in it.
    is_fresh: bool,
    /// The root's first-level paths already looked at.
    seen: HashSet<PathBuf>,
    /// Where the person chose Replace: those alone may land over a file.
    replacing: HashSet<PathBuf>,
    /// The archive's Mark of the Web, which every file taken out of it keeps.
    zone: Option<Vec<u8>>,
    current: String,
    offset: i32,
}

impl Hooks<'_> {
    fn progress(&mut self) {
        let processed = (self.run.done + self.run.skipped).min(self.run.items_total);
        self.ctx
            .progress(processed, self.run.bytes, Some(&self.current));
    }

    /// A taken name for a file asks, as a copy's clash does, or takes a "for all
    /// remaining" answer: where it goes and whether over what is there; None when it is
    /// skipped.
    fn settle(&mut self, item: &Item, at: &Path) -> Result<Settled, Halt> {
        // Free, or a side that can't be read: the write itself fails and says so.
        let Ok(target) = item_info(at) else {
            return Ok(Some((at.to_path_buf(), false)));
        };
        let modified_ms = match item.modified {
            When::Unknown => 0,
            When::Utc(ticks) => ticks / TICKS_PER_MS - FILETIME_TO_UNIX_MS,
            When::Local(ticks) => {
                ticks / TICKS_PER_MS - FILETIME_TO_UNIX_MS - i64::from(self.offset) * 60_000
            }
        };
        let source = ItemInfo {
            name: item
                .path
                .rsplit('\\')
                .next()
                .unwrap_or(&item.path)
                .to_owned(),
            is_dir: false,
            size: Some(item.size),
            modified_ms,
        };
        let kind = if target.is_dir {
            ClashKind::Mixed
        } else {
            ClashKind::Files
        };
        let answer = match self.run.for_all.get(&Asked::Clash(kind)) {
            Some(&answer) => answer,
            None => {
                let given = self.ctx.ask(Question::Clash { source, target })?;
                if given.for_all {
                    self.run.for_all.insert(Asked::Clash(kind), given.answer);
                }
                given.answer
            }
        };
        Ok(match (answer, kind) {
            (Answer::Replace, ClashKind::Files) => Some((at.to_path_buf(), true)),
            (Answer::KeepBoth, _) => {
                let folder = at.parent().unwrap_or(at);
                let name = at
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                let free = keep_both_name(&name, &|n| fs::symlink_metadata(folder.join(n)).is_ok());
                Some((folder.join(free), false))
            }
            _ => {
                self.run.skipped += 1;
                None
            }
        })
    }

    /// A path about to be made at the root's first level, if it isn't there yet, is one
    /// undo takes away.
    fn note_top(&mut self, dst: &Path) {
        if self.is_fresh {
            return;
        }
        let Ok(rest) = dst.strip_prefix(self.root) else {
            return;
        };
        let Some(Component::Normal(first)) = rest.components().next() else {
            return;
        };
        let top = self.root.join(first);
        if self.seen.insert(top.clone()) && fs::symlink_metadata(&top).is_err() {
            self.run.tops.push(top);
        }
    }
}

impl Unpack for Hooks<'_> {
    type Error = Halt;

    fn place(&mut self, item: &Item, at: &Path) -> Result<Option<PathBuf>, Halt> {
        self.ctx.checkpoint()?;
        self.current.clone_from(&item.path);
        self.progress();
        let placed = if item.is_dir {
            // A folder already there is merged into, as Explorer's Extract all does.
            Some(at.to_path_buf())
        } else {
            match self.settle(item, at)? {
                Some((dst, replace)) => {
                    if replace {
                        self.replacing.insert(dst.clone());
                    }
                    Some(dst)
                }
                None => None,
            }
        };
        if let Some(dst) = &placed {
            self.note_top(dst);
        }
        Ok(placed)
    }

    fn put(&mut self, item: &Item, partial: &Path, at: &Path) -> Result<Option<PathBuf>, Halt> {
        let replace = self.replacing.remove(at);
        let landed = land(partial, at, replace, &mut |taken| {
            let answer = self.settle(item, taken)?;
            if let Some((next, _)) = &answer {
                self.note_top(next);
            }
            Ok(answer)
        })?;
        // A downloaded archive's files stay "from the internet", as Explorer keeps them.
        if let (Some(landed), Some(zone)) = (&landed, &self.zone)
            && let Err(e) = files_archive::mark(landed, zone)
        {
            tracing::warn!(entry = %item.path, "the Mark of the Web couldn't be kept: {e}");
        }
        Ok(landed)
    }

    // SIMPLIFICATION: why an entry was left out goes to the log; its card counts it as
    // skipped. Upgrade: the reasons beside the job in Finished jobs.
    fn refused(&mut self, item: &Item, why: UnsafePath) {
        tracing::warn!(entry = %item.stored, reason = %why, "an archive's entry was left out");
        if !item.is_dir {
            self.run.skipped += 1;
        }
    }

    fn wrote(&mut self, bytes: u64) -> Result<(), Halt> {
        self.run.bytes += bytes;
        self.progress();
        self.ctx.checkpoint()?;
        Ok(())
    }

    fn done(&mut self, item: &Item, _at: &Path) {
        if !item.is_dir {
            self.run.done += 1;
        }
        self.progress();
    }
}

/// How often a name taken while it was written is asked about again before the entry
/// fails: each Keep both name is free when chosen, so a second try is rare already.
const LAND_TRIES: u32 = 10;

/// Gives the whole `partial` `at`'s name (DESIGN D-16), over what is there only when the
/// person chose Replace. A name taken while it was written (another program, another
/// extraction into the same folder) is asked about as a clash, through `ask`, whose answer
/// says where it goes instead; None leaves it out.
fn land(
    partial: &Path,
    at: &Path,
    replace: bool,
    ask: &mut dyn FnMut(&Path) -> Result<Settled, Halt>,
) -> Result<Option<PathBuf>, Halt> {
    let (mut to, mut replace) = (at.to_path_buf(), replace);
    for _ in 0..LAND_TRIES {
        let moved = if replace {
            move_over(partial, &to)
        } else {
            files_win::move_path(partial, &to)
        };
        match moved {
            Ok(()) => return Ok(Some(to)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && !replace => match ask(&to)? {
                Some((next, next_replace)) => (to, replace) = (next, next_replace),
                None => return Ok(None),
            },
            Err(e) => return Err(Halt::Archive(unwritable_at(&to, &e))),
        }
    }
    Err(Halt::Archive(unwritable_at(
        &to,
        &io::Error::from(io::ErrorKind::AlreadyExists),
    )))
}

fn unwritable_at(at: &Path, e: &io::Error) -> ArchiveError {
    ArchiveError::Unwritable(format!("“{}” couldn't be written: {e}", label_of(at)))
}

/// Writes the finished job to the journal: its `ops` row, and the step undoing what it
/// made fresh. A journal that can't be written costs undo, not the job.
fn record(
    journal: &Journal,
    sources: &[ExtractSource],
    run: &Run,
    result: &Result<JobSummary, IpcError>,
    started_ms: i64,
) {
    let created: Vec<Created> = run
        .tops
        .iter()
        .filter_map(|top| Created::of(top).ok())
        .collect();
    let steps = if created.is_empty() {
        Vec::new()
    } else {
        vec![UndoStep::Copy { created }]
    };
    let archives: Vec<PathBuf> = sources.iter().map(|s| s.archive.clone()).collect();
    let op = OpRecord {
        kind: "extract".to_owned(),
        state: state_of(result).to_owned(),
        started_ms,
        finished_ms: now_ms(),
        items: run.items_total,
        done: run.done,
        skipped: run.skipped,
        failed: failure_of(result),
        summary: summary_of(&archives),
    };
    if let Err(e) = journal.record(&op, &steps) {
        tracing::warn!(
            "the undo journal missed an extract: {}",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_taken_while_writing_is_asked_about_never_replaced() {
        // Another program or job put "a.txt" there while the entry was being written.
        let d = tempfile::tempdir().unwrap();
        let at = d.path().join("a.txt");
        let partial = d.path().join("a.txt.files-partial");
        fs::write(&at, "came meanwhile").unwrap();
        let mut asked = Vec::new();

        // Skip: the entry is left out, and what came stays.
        fs::write(&partial, "unpacked").unwrap();
        let landed = land(&partial, &at, false, &mut |taken| {
            asked.push(taken.to_path_buf());
            Ok(None)
        })
        .ok()
        .unwrap();
        assert_eq!((landed, asked.len()), (None, 1));
        assert_eq!(fs::read_to_string(&at).unwrap(), "came meanwhile");

        // Keep both: under a name of its own.
        let other = d.path().join("a (2).txt");
        let landed = land(&partial, &at, false, &mut |_| {
            Ok(Some((other.clone(), false)))
        })
        .ok()
        .unwrap();
        assert_eq!(landed, Some(other.clone()));
        assert_eq!(fs::read_to_string(&other).unwrap(), "unpacked");
        assert_eq!(fs::read_to_string(&at).unwrap(), "came meanwhile");

        // Replace, chosen when it was asked at the start: over what is there.
        fs::write(&partial, "replacing").unwrap();
        let landed = land(&partial, &at, true, &mut |_| panic!("not asked again"))
            .ok()
            .unwrap();
        assert_eq!(landed, Some(at.clone()));
        assert_eq!(fs::read_to_string(&at).unwrap(), "replacing");
    }

    #[test]
    fn a_folder_of_its_name_drops_every_archive_ending() {
        for (archive, folder) in [
            ("pack.zip", "pack"),
            ("Pack.7Z", "Pack"),
            ("site.tar.gz", "site"),
            ("site.tar.xz", "site"),
            ("site.tar.zst", "site"),
            ("site.TAR.BZ2", "site"),
            ("site.tgz", "site"),
            ("site.tar", "site"),
            ("notes.txt.gz", "notes.txt"),
            ("v1.2.zip", "v1.2"),
            // Nothing left, or no ending to drop: the name with " files" after it.
            (".zip", ".zip files"),
            ("data.bin", "data.bin files"),
        ] {
            assert_eq!(own_folder_name(archive), folder, "{archive}");
        }
    }
}

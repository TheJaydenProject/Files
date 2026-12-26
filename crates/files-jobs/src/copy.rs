//! Copying and moving files and folders (DESIGN D-16): through `.files-partial` files,
//! with free space and Windows' name rules checked before the first byte moves. A link is
//! copied as a link and never followed, and a move deletes a link itself, never what it
//! points at.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::os::windows::fs::FileTypeExt;
use std::path::{Path, PathBuf};

use files_core::{ErrorCode, IpcError, format_size, name_problem};
use files_win::{CopyControl, copy_file, copy_link, move_path};

use crate::queue::cancelled_error;
use crate::{Answer, DiskId, JobCtx, JobState, JobSummary, JobWork, Question};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyMode {
    Copy,
    Move,
}

/// What a copy asks of the disks; tests put in answers of their own.
#[derive(Clone, Copy)]
pub struct CopyEnv {
    pub free_space: fn(&Path) -> io::Result<u64>,
    pub same_volume: fn(&Path, &Path) -> bool,
    /// Checks a finished copy against its source before it takes its real name; the bool
    /// asks for the bytes to be compared, not only the sizes.
    pub verify: fn(&Path, &Path, bool) -> io::Result<()>,
}

impl Default for CopyEnv {
    fn default() -> Self {
        Self {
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
}

impl CopyJob {
    pub fn new(sources: Vec<PathBuf>, target_dir: PathBuf, mode: CopyMode) -> Self {
        Self {
            sources,
            target_dir,
            mode,
            verify_bytes: false,
            env: CopyEnv::default(),
        }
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

    fn verb(&self) -> &'static str {
        match self.mode {
            CopyMode::Copy => "copy",
            CopyMode::Move => "move",
        }
    }
}

/// One step of the job; folders come before what they hold.
struct Item {
    src: PathBuf,
    dst: PathBuf,
    /// The item's path from its selected source's folder, for messages: `tree\a.txt`.
    label: String,
    kind: Kind,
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

impl JobWork for CopyJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        ctx.set_state(JobState::Counting);
        self.refuse_into_itself()?;
        let items = self.plan(ctx)?;
        let bytes = items
            .iter()
            .map(|i| {
                if let Kind::File(size) = i.kind {
                    size
                } else {
                    0
                }
            })
            .sum();
        self.check_space(bytes)?;
        ctx.set_totals(items.len() as u64, bytes);
        ctx.set_state(JobState::Running);

        let mut tally = Tally::default();
        let mut made = Vec::new();
        let worked = self.work(&items, ctx, &mut tally, &mut made);
        if self.mode == CopyMode::Move {
            remove_emptied_folders(&items, &made);
        }
        worked?;
        Ok(JobSummary {
            items_done: tally.done,
            items_skipped: tally.skipped,
            bytes_done: tally.bytes,
        })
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

impl CopyJob {
    /// A folder can't go into itself, or into a folder inside it.
    fn refuse_into_itself(&self) -> Result<(), IpcError> {
        // A target that doesn't resolve fails later, in its own words.
        let Ok(target) = fs::canonicalize(&self.target_dir) else {
            return Ok(());
        };
        for src in &self.sources {
            let Ok(source) = fs::canonicalize(src) else {
                continue;
            };
            if is_within(&target, &source) {
                return Err(IpcError::new(
                    ErrorCode::Invalid,
                    format!("You can't {} “{}” into itself.", self.verb(), label_of(src)),
                ));
            }
        }
        Ok(())
    }

    /// Counts the job: every item in order, every name checked before anything moves.
    fn plan(&self, ctx: &mut JobCtx) -> Result<Vec<Item>, IpcError> {
        let mut items = Vec::new();
        for src in &self.sources {
            let Some(name) = src.file_name() else {
                return Err(IpcError::new(
                    ErrorCode::Invalid,
                    format!(
                        "“{}” has no name to {} it under.",
                        src.display(),
                        self.verb()
                    ),
                ));
            };
            let label = label_of(src);
            self.check_name(&label, &label)?;
            let dst = self.target_dir.join(name);
            if self.mode == CopyMode::Move && (self.env.same_volume)(src, &self.target_dir) {
                items.push(Item {
                    src: src.clone(),
                    dst,
                    label,
                    kind: Kind::Rename,
                });
            } else {
                self.walk(src, dst, label, ctx, &mut items)?;
            }
        }
        Ok(items)
    }

    /// Adds `root` and everything under it, without following links.
    fn walk(
        &self,
        root: &Path,
        root_dst: PathBuf,
        root_label: String,
        ctx: &mut JobCtx,
        items: &mut Vec<Item>,
    ) -> Result<(), IpcError> {
        let mut stack = vec![(root.to_path_buf(), root_dst, root_label)];
        while let Some((src, dst, label)) = stack.pop() {
            ctx.checkpoint()?;
            let Some(kind) = kind_of(&src, &label, ctx)? else {
                continue;
            };
            if kind != Kind::Folder {
                items.push(Item {
                    src,
                    dst,
                    label,
                    kind,
                });
                continue;
            }
            ctx.progress(0, 0, Some(&label));
            // A folder that can't be read, and is skipped, goes with all it holds.
            let Some(names) = children(&src, &label, ctx)? else {
                continue;
            };
            for name in names.into_iter().rev() {
                let child_label = format!("{label}\\{}", name.to_string_lossy());
                self.check_name(&name.to_string_lossy(), &child_label)?;
                stack.push((src.join(&name), dst.join(&name), child_label));
            }
            items.push(Item {
                src,
                dst,
                label,
                kind,
            });
            // Pushed after its children were queued but before any is taken off the
            // stack, so the folder still comes first.
        }
        Ok(())
    }

    fn check_name(&self, name: &str, label: &str) -> Result<(), IpcError> {
        match name_problem(name) {
            None => Ok(()),
            Some(problem) => Err(IpcError::new(
                ErrorCode::Invalid,
                format!(
                    "{} Rename it at the source, then {} it.",
                    problem.explain(label),
                    self.verb()
                ),
            )),
        }
    }

    /// Fails the job before it starts when the target can't hold it (DESIGN 9.2 table:
    /// "Not enough space on E: (needs 4.2 GB, 1.1 GB free)").
    fn check_space(&self, needed: u64) -> Result<(), IpcError> {
        if needed == 0 {
            return Ok(());
        }
        // Where Windows can't say how much is free, there's nothing to check up front.
        let Ok(free) = (self.env.free_space)(&self.target_dir) else {
            return Ok(());
        };
        if needed <= free {
            return Ok(());
        }
        let place = files_win::volume_root(&self.target_dir)
            .unwrap_or_else(|| self.target_dir.clone())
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

    fn work(
        &self,
        items: &[Item],
        ctx: &mut JobCtx,
        tally: &mut Tally,
        made: &mut Vec<usize>,
    ) -> Result<(), IpcError> {
        let mut skipped_folders: Vec<&Path> = Vec::new();
        for (at, item) in items.iter().enumerate() {
            ctx.checkpoint()?;
            if skipped_folders.iter().any(|f| item.src.starts_with(f)) {
                tally.skipped += 1;
                continue;
            }
            ctx.progress(tally.done + tally.skipped, tally.bytes, Some(&item.label));
            let worked = match item.kind {
                Kind::Rename => {
                    attempt(ctx, &item.label, |_| Ok(move_path(&item.src, &item.dst)?))?.is_some()
                }
                Kind::Folder => {
                    // SIMPLIFICATION: a copied folder gets new attributes and times, while
                    // its files keep theirs (CopyFile2). Upgrade path: copy the folder's
                    // attributes and times once its contents are in.
                    let made_it =
                        attempt(ctx, &item.label, |_| Ok(fs::create_dir(&item.dst)?))?.is_some();
                    if made_it {
                        made.push(at);
                    } else {
                        skipped_folders.push(&item.src);
                    }
                    made_it
                }
                Kind::Link => self.link(item, ctx)?,
                Kind::File(size) => self.file(item, size, ctx, tally)?,
            };
            if worked {
                tally.done += 1;
            } else {
                tally.skipped += 1;
            }
        }
        Ok(())
    }

    /// Copies one file through its partial file; a move then deletes the original.
    fn file(
        &self,
        item: &Item,
        size: u64,
        ctx: &mut JobCtx,
        tally: &mut Tally,
    ) -> Result<bool, IpcError> {
        let (items_before, bytes_before) = (tally.done + tally.skipped, tally.bytes);
        let partial = partial_path(&item.dst);
        let copied = attempt(ctx, &item.label, |ctx| {
            let result = copy_file(&item.src, &partial, &mut |done, _| {
                ctx.progress(items_before, bytes_before + done, Some(&item.label));
                if ctx.checkpoint().is_ok() {
                    CopyControl::Continue
                } else {
                    CopyControl::Cancel
                }
            });
            if let Err(e) = result {
                let _ = fs::remove_file(&partial);
                return Err(if ctx.is_cancelled() {
                    cancelled_error()
                } else {
                    e.into()
                });
            }
            if let Err(e) = (self.env.verify)(&item.src, &partial, self.verify_bytes) {
                let _ = fs::remove_file(&partial);
                return Err(self.mismatch(&item.label, &e));
            }
            if let Err(e) = move_path(&partial, &item.dst) {
                let _ = fs::remove_file(&partial);
                return Err(e.into());
            }
            Ok(())
        })?;
        if copied.is_none() {
            return Ok(false);
        }
        tally.bytes += size;
        if self.mode == CopyMode::Move {
            // The copy is safe under its real name, so the original may go. Skipping
            // leaves both: nothing is lost.
            attempt(ctx, &item.label, |_| Ok(fs::remove_file(&item.src)?))?;
        }
        Ok(true)
    }

    /// Copies a link as a link; a move then deletes the link itself, never its target.
    fn link(&self, item: &Item, ctx: &mut JobCtx) -> Result<bool, IpcError> {
        if attempt(ctx, &item.label, |_| Ok(copy_link(&item.src, &item.dst)?))?.is_none() {
            return Ok(false);
        }
        if self.mode == CopyMode::Move {
            attempt(ctx, &item.label, |_| Ok(remove_link(&item.src)?))?;
        }
        Ok(true)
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

/// Runs `op` until it works, asking what to do each time it fails. Retry runs it again,
/// and so, until admin mode arrives (Task 3.12), does Retry as admin; any other answer
/// skips the item. `None` when skipped.
fn attempt<T>(
    ctx: &mut JobCtx,
    label: &str,
    mut op: impl FnMut(&mut JobCtx) -> Result<T, IpcError>,
) -> Result<Option<T>, IpcError> {
    loop {
        let error = match op(ctx) {
            Ok(value) => return Ok(Some(value)),
            Err(e) if e.code == ErrorCode::Cancelled || ctx.is_cancelled() => return Err(e),
            Err(e) => e,
        };
        let answer = ctx.ask(Question::Failed {
            item: label.to_owned(),
            error,
        })?;
        if !matches!(answer.answer, Answer::Retry | Answer::RetryAsAdmin) {
            return Ok(None);
        }
    }
}

/// What `src` is, asking when it can't be read; `None` when skipped.
fn kind_of(src: &Path, label: &str, ctx: &mut JobCtx) -> Result<Option<Kind>, IpcError> {
    attempt(ctx, label, |_| {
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
fn children(dir: &Path, label: &str, ctx: &mut JobCtx) -> Result<Option<Vec<OsString>>, IpcError> {
    attempt(ctx, label, |_| {
        let names = fs::read_dir(dir)?
            .map(|entry| entry.map(|e| e.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        Ok(names)
    })
}

/// After a move, the source folders whose contents all went go too: deepest first, and
/// only those made at the target, so a folder never reached, or one still holding a
/// skipped item, stays.
// SIMPLIFICATION: a source folder Windows won't remove (another program's current folder,
// say) stays without a word; its contents have moved.
fn remove_emptied_folders(items: &[Item], made: &[usize]) {
    for &at in made.iter().rev() {
        let _ = fs::remove_dir(&items[at].src);
    }
}

fn remove_link(path: &Path) -> io::Result<()> {
    if fs::symlink_metadata(path)?.file_type().is_symlink_dir() {
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

/// The last check before a copy takes its real name: the same size and, with `bytes`,
/// the same bytes.
fn verify_copy(source: &Path, copy: &Path, bytes: bool) -> io::Result<()> {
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

fn same_bytes(a: &Path, b: &Path) -> io::Result<bool> {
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

const PARTIAL: &str = ".files-partial";

/// Where a copy is written before it takes its real name (DESIGN D-16):
/// `name.files-partial`, the name shortened when the whole would pass the 255 characters
/// Windows allows in a name.
fn partial_path(dst: &Path) -> PathBuf {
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
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Whether `inner` is `outer` or inside it, as Windows compares names: ignoring case.
fn is_within(inner: &Path, outer: &Path) -> bool {
    let inner = inner.to_string_lossy().to_lowercase();
    let outer = outer.to_string_lossy().to_lowercase();
    let outer = outer.trim_end_matches('\\');
    inner == outer || inner.starts_with(&format!("{outer}\\"))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn inside_ignores_case_but_not_a_shared_prefix() {
        assert!(is_within(Path::new(r"C:\A\b"), Path::new(r"c:\a")));
        assert!(is_within(Path::new(r"C:\a"), Path::new(r"C:\A")));
        assert!(!is_within(Path::new(r"C:\ab"), Path::new(r"C:\a")));
    }
}

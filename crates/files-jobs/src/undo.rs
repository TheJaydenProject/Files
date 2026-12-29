//! Undoing an operation (DESIGN B-8): each kind reverses from what its journal row says
//! (DESIGN 8.5: how to reverse, never the contents), and refuses an item changed since
//! rather than destroy the change.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use files_core::{ErrorCode, IpcError};
use serde::{Deserialize, Serialize};

/// How to reverse one operation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum UndoStep {
    Rename {
        from: PathBuf,
        to: PathBuf,
    },
    /// A batch rename (`Ctrl+M`): every item it renamed, undone together.
    Renames {
        renamed: Vec<Moved>,
    },
    Move {
        moved: Vec<Moved>,
    },
    /// A copy, or a new file: what it made.
    Copy {
        created: Vec<Created>,
    },
    MakeFolder {
        path: PathBuf,
    },
    /// A delete to the Recycle Bin: where each item went.
    Bin {
        items: Vec<BinItemRecord>,
    },
    /// A sync of two folders (B-15): what it made, and the older files it replaced.
    Sync {
        created: Vec<Created>,
        replaced: Vec<Replaced>,
    },
}

impl UndoStep {
    /// The journal's `kind` column (DESIGN 8.5).
    pub(crate) fn kind_name(&self) -> &'static str {
        match self {
            // "Undo rename" takes a batch too.
            Self::Rename { .. } | Self::Renames { .. } => "rename",
            Self::Move { .. } => "move",
            Self::Copy { .. } => "copy",
            Self::MakeFolder { .. } => "mkdir",
            Self::Bin { .. } => "bin",
            Self::Sync { .. } => "sync",
        }
    }
}

/// A file a sync replaced with a newer copy: the copy as it was made, so undo can tell a
/// change since, and where the older file went in the Recycle Bin.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Replaced {
    pub copy: Created,
    pub in_bin: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Moved {
    pub from: PathBuf,
    pub to: PathBuf,
}

/// Something a copy or a new file made, as it was then, so undo can tell a change since.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Created {
    pub path: PathBuf,
    /// None for a folder.
    pub size: Option<u64>,
    pub modified_ms: i64,
    /// A folder's contents, summed: None for a file, and in records from before.
    #[serde(default)]
    pub contents: Option<Contents>,
}

/// What a folder holds, in sum: enough to tell an edit, an addition or a removal
/// anywhere inside since (a folder's own time says nothing of a change deep in it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contents {
    pub files: u64,
    pub bytes: u64,
    pub newest_ms: i64,
}

/// The walk caps (DESIGN Part II `shell.props`): 16 levels, 100,000 entries.
const MAX_DEPTH: usize = 16;
const MAX_ENTRIES: usize = 100_000;

/// Sums what `dir` holds; links count as themselves and are never followed.
fn contents_of(dir: &Path) -> Contents {
    let mut sum = Contents {
        files: 0,
        bytes: 0,
        newest_ms: 0,
    };
    let mut seen = 0usize;
    let mut folders = vec![(dir.to_path_buf(), 0usize)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > MAX_ENTRIES {
                return sum;
            }
            let Ok(meta) = fs::symlink_metadata(entry.path()) else {
                continue;
            };
            sum.newest_ms = sum.newest_ms.max(modified_ms(&meta));
            if meta.is_dir() && !meta.file_type().is_symlink() {
                if depth < MAX_DEPTH {
                    folders.push((entry.path(), depth + 1));
                }
            } else {
                sum.files += 1;
                sum.bytes += meta.len();
            }
        }
    }
    sum
}

impl Created {
    pub fn of(path: &Path) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        let is_folder = meta.is_dir() && !meta.file_type().is_symlink();
        Ok(Self {
            path: path.to_path_buf(),
            size: (!meta.is_dir()).then_some(meta.len()),
            modified_ms: modified_ms(&meta),
            contents: is_folder.then(|| contents_of(path)),
        })
    }
}

/// An item in the Recycle Bin: where it was, and the `$R` file it became.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinItemRecord {
    pub original: PathBuf,
    pub in_bin: PathBuf,
}

/// What undoing a step leaves to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoPlan {
    /// Done already: renamed or moved back within a volume, or put back from the bin.
    Done,
    /// These go to the Recycle Bin, never deleted for good: a copy's or new item's undo.
    ToBin(Vec<PathBuf>),
    /// These move back across volumes, each group into its folder: a move job's work.
    MoveBack(Vec<(Vec<PathBuf>, PathBuf)>),
}

pub fn undo(step: &UndoStep) -> Result<UndoPlan, IpcError> {
    let plain = |paths: Vec<PathBuf>| paths.iter().map(|p| files_win::plain(p)).collect();
    // Worked in `\\?\` form; what is left comes back in the form people read, which the
    // jobs doing it take to `\\?\` form again.
    Ok(match undo_verbatim(&in_verbatim_form(step))? {
        UndoPlan::Done => UndoPlan::Done,
        UndoPlan::ToBin(paths) => UndoPlan::ToBin(plain(paths)),
        UndoPlan::MoveBack(groups) => UndoPlan::MoveBack(
            groups
                .into_iter()
                .map(|(items, into)| (plain(items), files_win::plain(&into)))
                .collect(),
        ),
    })
}

fn undo_verbatim(step: &UndoStep) -> Result<UndoPlan, IpcError> {
    match step {
        UndoStep::Rename { from, to } => {
            check_back(to, from)?;
            files_win::move_path(to, from)?;
            Ok(UndoPlan::Done)
        }
        UndoStep::Renames { renamed } => {
            crate::batch_rename::undo_renames(renamed)?;
            Ok(UndoPlan::Done)
        }
        UndoStep::Move { moved } => undo_move(moved),
        UndoStep::Copy { created } => {
            let mut back = Vec::new();
            for item in created {
                // Gone already: nothing to take back.
                let Ok(now) = Created::of(&item.path) else {
                    continue;
                };
                // A file by its size and time; a folder by what it holds, since its own
                // time moves with whatever happens inside it.
                let changed = match item.size {
                    Some(_) => now.size != item.size || now.modified_ms != item.modified_ms,
                    None => item.contents.is_some() && now.contents != item.contents,
                };
                if changed {
                    return Err(refuse(format!(
                        "“{}” changed since it was made, so undo leaves it.",
                        name_of(&item.path)
                    )));
                }
                back.push(item.path.clone());
            }
            Ok(UndoPlan::ToBin(back))
        }
        UndoStep::MakeFolder { path } => {
            let Ok(mut inside) = fs::read_dir(path) else {
                return Err(not_there(path));
            };
            if inside.next().is_some() {
                return Err(refuse(format!(
                    "“{}” isn't empty any more, so undo leaves it.",
                    name_of(path)
                )));
            }
            Ok(UndoPlan::ToBin(vec![path.clone()]))
        }
        UndoStep::Bin { items } => {
            for item in items {
                if fs::symlink_metadata(&item.in_bin).is_err() {
                    return Err(refuse(format!(
                        "“{}” isn't in the recycle bin any more.",
                        name_of(&item.original)
                    )));
                }
                if fs::symlink_metadata(&item.original).is_ok() {
                    return Err(taken(&item.original));
                }
            }
            for item in items {
                if let Some(folder) = item.original.parent() {
                    fs::create_dir_all(folder)?;
                }
                files_win::move_path(&item.in_bin, &item.original)?;
                // The bin's record of the item, `$I…` beside its `$R…`, goes with it.
                if let Some(record) = record_of(&item.in_bin) {
                    let _ = fs::remove_file(record);
                }
            }
            Ok(UndoPlan::Done)
        }
        UndoStep::Sync { created, replaced } => undo_sync(created, replaced),
    }
}

/// `step` with every path in `\\?\` form, so undo checks and moves names such as `nul`
/// or `a.` as they are, never another a plain path would reach (B-19).
fn in_verbatim_form(step: &UndoStep) -> UndoStep {
    step.with_paths(files_win::verbatim)
}

impl UndoStep {
    /// The same step with `form` applied to every path in it.
    pub(crate) fn with_paths(&self, form: impl Fn(&Path) -> PathBuf) -> UndoStep {
        let moved = |m: &Moved| Moved {
            from: form(&m.from),
            to: form(&m.to),
        };
        let created = |c: &Created| Created {
            path: form(&c.path),
            ..c.clone()
        };
        match self {
            UndoStep::Rename { from, to } => UndoStep::Rename {
                from: form(from),
                to: form(to),
            },
            UndoStep::Renames { renamed } => UndoStep::Renames {
                renamed: renamed.iter().map(moved).collect(),
            },
            UndoStep::Move { moved: all } => UndoStep::Move {
                moved: all.iter().map(moved).collect(),
            },
            UndoStep::Copy { created: all } => UndoStep::Copy {
                created: all.iter().map(created).collect(),
            },
            UndoStep::MakeFolder { path } => UndoStep::MakeFolder { path: form(path) },
            UndoStep::Bin { items } => UndoStep::Bin {
                items: items
                    .iter()
                    .map(|i| BinItemRecord {
                        original: form(&i.original),
                        in_bin: form(&i.in_bin),
                    })
                    .collect(),
            },
            UndoStep::Sync {
                created: all,
                replaced,
            } => UndoStep::Sync {
                created: all.iter().map(created).collect(),
                replaced: replaced
                    .iter()
                    .map(|r| Replaced {
                        copy: created(&r.copy),
                        in_bin: form(&r.in_bin),
                    })
                    .collect(),
            },
        }
    }
}

/// A sync's undo: its copies of missing items go to the bin, and each file it replaced
/// comes back from the bin, its newer copy set aside for the bin too. Everything is
/// checked first, so a change since the sync stops the undo before it touches anything.
fn undo_sync(created: &[Created], replaced: &[Replaced]) -> Result<UndoPlan, IpcError> {
    let mut back = Vec::new();
    for item in created {
        // Gone already: nothing to take back.
        let Ok(now) = Created::of(&item.path) else {
            continue;
        };
        if is_changed(item, &now) {
            return Err(refuse(format!(
                "“{}” changed since the sync, so undo leaves it.",
                name_of(&item.path)
            )));
        }
        back.push(item.path.clone());
    }
    for item in replaced {
        if fs::symlink_metadata(&item.in_bin).is_err() {
            return Err(refuse(format!(
                "The older “{}” isn't in the recycle bin any more, so undo can't bring it back.",
                name_of(&item.copy.path)
            )));
        }
        if let Ok(now) = Created::of(&item.copy.path)
            && is_changed(&item.copy, &now)
        {
            return Err(refuse(format!(
                "“{}” changed since the sync, so undo leaves it.",
                name_of(&item.copy.path)
            )));
        }
    }
    for item in replaced {
        let path = &item.copy.path;
        if fs::symlink_metadata(path).is_ok() {
            let aside = set_aside_name(path);
            files_win::move_path(path, &aside)?;
            back.push(aside);
        }
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        files_win::move_path(&item.in_bin, path)?;
        // The bin's record of the item, `$I…` beside its `$R…`, goes with it.
        if let Some(record) = record_of(&item.in_bin) {
            let _ = fs::remove_file(record);
        }
    }
    Ok(UndoPlan::ToBin(back))
}

/// A file by its size and time; a folder by what it holds, since its own time moves
/// with whatever happens inside it.
fn is_changed(then: &Created, now: &Created) -> bool {
    match then.size {
        Some(_) => now.size != then.size || now.modified_ms != then.modified_ms,
        None => then.contents.is_some() && now.contents != then.contents,
    }
}

/// A free name beside `path` for a sync's copy on its way to the bin:
/// `name.files-undone`, then `name.files-undone (2)`.
fn set_aside_name(path: &Path) -> PathBuf {
    let name = name_of(path);
    let mut n = 1;
    loop {
        let candidate = path.with_file_name(if n == 1 {
            format!("{name}.files-undone")
        } else {
            format!("{name}.files-undone ({n})")
        });
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        n += 1;
    }
}

/// Moves back within a volume at once, and leaves the rest to a move job. Every item is
/// checked first, so an undo never stops halfway on a check. An item back in its place
/// already, put there by an undo that then stopped, is passed over so the undo can finish.
fn undo_move(moved: &[Moved]) -> Result<UndoPlan, IpcError> {
    let mut left = Vec::new();
    for m in moved {
        if is_back(m) {
            continue;
        }
        check_back(&m.to, &m.from)?;
        left.push(m);
    }
    let mut away: Vec<(Vec<PathBuf>, PathBuf)> = Vec::new();
    for m in left {
        let folder = m.from.parent().unwrap_or(&m.from).to_path_buf();
        if files_win::same_volume(&m.to, &folder) {
            files_win::move_path(&m.to, &m.from)?;
        } else if let Some(group) = away.iter_mut().find(|(_, into)| *into == folder) {
            group.0.push(m.to.clone());
        } else {
            away.push((vec![m.to.clone()], folder));
        }
    }
    Ok(if away.is_empty() {
        UndoPlan::Done
    } else {
        UndoPlan::MoveBack(away)
    })
}

/// Gone from where it was moved to, with its old place filled: back already. Passing it
/// over touches nothing, whoever filled the place.
fn is_back(m: &Moved) -> bool {
    fs::symlink_metadata(&m.to).is_err() && fs::symlink_metadata(&m.from).is_ok()
}

/// `now_at` must still be there and `back_to` free.
fn check_back(now_at: &Path, back_to: &Path) -> Result<(), IpcError> {
    if fs::symlink_metadata(now_at).is_err() {
        return Err(not_there(now_at));
    }
    if fs::symlink_metadata(back_to).is_ok() {
        return Err(taken(back_to));
    }
    Ok(())
}

fn refuse(message: String) -> IpcError {
    IpcError::new(ErrorCode::Invalid, message)
}

pub(crate) fn not_there(path: &Path) -> IpcError {
    refuse(format!(
        "“{}” isn't there any more, so there's nothing to undo.",
        name_of(path)
    ))
}

pub(crate) fn taken(path: &Path) -> IpcError {
    refuse(format!(
        "“{}” is taken now, so undo leaves things as they are.",
        name_of(path)
    ))
}

fn name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// The `$I…` record beside a `$R…` file in the Recycle Bin.
pub(crate) fn record_of(in_bin: &Path) -> Option<PathBuf> {
    let name = in_bin.file_name()?.to_str()?;
    let rest = name.strip_prefix("$R")?;
    Some(in_bin.with_file_name(format!("$I{rest}")))
}

fn modified_ms(meta: &fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

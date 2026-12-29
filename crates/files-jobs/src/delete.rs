//! Deleting (DESIGN D-16; Part II "Delete-to-bin is checked per location and says why
//! when it cannot"): to the Recycle Bin, never deleting for good what the bin can't take,
//! or permanently, never following a link.

use std::io;
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::Arc;

use files_core::{ErrorCode, IpcError, plain_path_problem_in};
use files_ipc::{AdminRequest, admin_path};
use files_win::{BinItem, ComApartment, DriveKind, Recycled};

use crate::ask::{ForAll, attempt_elevated};
use crate::copy::{failure_of, state_of, summary_of};
use crate::held::check_free;
use crate::journal::{Journal, OpRecord, now_ms};
use crate::undo::{BinItemRecord, UndoStep};
use crate::{DiskId, JobCtx, JobState, JobSummary, JobWork};

/// The longest path the Recycle Bin takes: MAX_PATH without its NUL.
const BIN_PATH_MAX: usize = 259;

/// Why the Recycle Bin can't take an item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoBinReason {
    /// Removable, optical and RAM drives have no bin.
    NotFixedDrive,
    PathTooLong,
    /// A path with neither a drive letter nor a share name.
    NoDriveOrShare,
    /// A device name or a trailing dot or space, which the bin would change.
    NameBinWouldMangle,
    /// Network places have no bin.
    Remote,
}

impl NoBinReason {
    /// The reason in words, for the question about an item.
    pub fn explain(self) -> &'static str {
        match self {
            Self::NotFixedDrive => "only fixed drives have a recycle bin",
            Self::PathTooLong => "its path is longer than the recycle bin takes",
            Self::NoDriveOrShare => "it isn't on a drive letter or a share",
            Self::NameBinWouldMangle => "the recycle bin would change its name",
            Self::Remote => "network places have no recycle bin",
        }
    }
}

/// Why the bin can't take `path`, on a drive of `kind`; `None` when it can.
pub fn bin_refusal(path: &Path, kind: DriveKind) -> Option<NoBinReason> {
    match path.components().next() {
        Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..)) =>
        {
            return Some(NoBinReason::Remote);
        }
        Some(Component::Prefix(p))
            if matches!(p.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) => {}
        _ => return Some(NoBinReason::NoDriveOrShare),
    }
    if kind == DriveKind::Network {
        return Some(NoBinReason::Remote);
    }
    if kind != DriveKind::Fixed {
        return Some(NoBinReason::NotFixedDrive);
    }
    let text = path.as_os_str().to_string_lossy();
    let plain = text.strip_prefix(r"\\?\").unwrap_or(&text);
    if plain.encode_utf16().count() > BIN_PATH_MAX {
        return Some(NoBinReason::PathTooLong);
    }
    // Anywhere along the path: the shell takes plain paths, so inside a folder `x.` it
    // would recycle the file in the folder `x` beside it.
    plain_path_problem_in(path).map(|_| NoBinReason::NameBinWouldMangle)
}

/// What a delete asks of Windows; tests put in answers of their own.
#[derive(Clone, Copy)]
pub struct DeleteEnv {
    pub drive_kind: fn(&Path) -> DriveKind,
    pub recycle: fn(&Path) -> io::Result<Recycled>,
}

impl Default for DeleteEnv {
    fn default() -> Self {
        Self {
            drive_kind: files_win::drive_kind,
            recycle: files_win::recycle,
        }
    }
}

/// Deletes `paths`: to the Recycle Bin, or permanently.
pub struct DeleteJob {
    paths: Vec<PathBuf>,
    permanently: bool,
    env: DeleteEnv,
    journal: Option<Arc<Journal>>,
}

/// `paths` in `\\?\` form, so names such as `nul` or `a.` are the ones deleted, never
/// another a plain path would reach (B-19).
fn verbatim_all(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.iter().map(|p| files_win::verbatim(p)).collect()
}

impl DeleteJob {
    pub fn to_bin(paths: Vec<PathBuf>) -> Self {
        Self {
            paths: verbatim_all(paths),
            permanently: false,
            env: DeleteEnv::default(),
            journal: None,
        }
    }

    pub fn permanently(paths: Vec<PathBuf>) -> Self {
        Self {
            paths: verbatim_all(paths),
            permanently: true,
            env: DeleteEnv::default(),
            journal: None,
        }
    }

    pub fn with_env(mut self, env: DeleteEnv) -> Self {
        self.env = env;
        self
    }

    /// Records the finished job, and how to undo a delete to the bin, in `journal`.
    pub fn journal(mut self, journal: Arc<Journal>) -> Self {
        self.journal = Some(journal);
        self
    }

    /// Sends one item to the bin: where it went, or `None` when it stays (skipped, or the
    /// shell's warning answered no).
    fn to_the_bin(
        &self,
        path: &Path,
        label: &str,
        for_all: &mut ForAll,
        ctx: &mut JobCtx,
    ) -> Result<Option<Recycled>, IpcError> {
        let env = self.env;
        let landed = attempt_elevated(
            for_all,
            ctx,
            label,
            |_| {
                if let Some(reason) = bin_refusal(path, (env.drive_kind)(path)) {
                    return Err(IpcError::new(
                        ErrorCode::Unsupported,
                        format!(
                            "“{label}” can't go to the recycle bin: {}.",
                            reason.explain()
                        ),
                    ));
                }
                check_free(path, label)?;
                Ok((env.recycle)(path)?)
            },
            || AdminRequest::Recycle {
                path: admin_path(path),
            },
            |done| match done.in_bin {
                Some(in_bin) => Recycled::Bin(BinItem {
                    original: path.to_path_buf(),
                    in_bin: in_bin.into(),
                }),
                None => Recycled::Deleted,
            },
        )?;
        Ok(landed.filter(|r| *r != Recycled::Kept))
    }
}

impl JobWork for DeleteJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        let started_ms = now_ms();
        let mut binned = Vec::new();
        let mut summary = JobSummary::default();
        let result = self.delete_all(ctx, &mut binned, &mut summary);
        if let Some(journal) = &self.journal {
            self.record(journal, &binned, &summary, &result, started_ms);
        }
        result
    }

    fn disks(&self) -> Vec<DiskId> {
        self.disks_of_parents()
    }
}

impl DeleteJob {
    fn delete_all(
        &self,
        ctx: &mut JobCtx,
        binned: &mut Vec<BinItemRecord>,
        summary: &mut JobSummary,
    ) -> Result<JobSummary, IpcError> {
        ctx.set_totals(self.paths.len() as u64, 0);
        ctx.list(
            self.paths.iter().map(|p| {
                p.file_name().map_or_else(
                    || p.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                )
            }),
            self.paths.len(),
        );
        ctx.set_state(JobState::Running);
        // The shell's file operation runs in this thread's COM apartment.
        let _com = (!self.permanently).then(ComApartment::enter);
        let mut for_all = ForAll::new();
        for path in &self.paths {
            ctx.checkpoint()?;
            let label = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let processed = summary.items_done + summary.items_skipped;
            ctx.progress(processed, 0, Some(&label));
            let gone = if self.permanently {
                attempt_elevated(
                    &mut for_all,
                    ctx,
                    &label,
                    |ctx| {
                        check_free(path, &label)?;
                        // A big folder takes a while: the card names each entry as it
                        // goes, and pause and cancel reach the job between entries.
                        let parent = path.parent().unwrap_or(path);
                        files_win::delete_permanently_with(path, |entry| {
                            ctx.checkpoint()?;
                            let inside = entry.strip_prefix(parent).unwrap_or(entry);
                            ctx.progress(processed, 0, Some(&inside.to_string_lossy()));
                            Ok::<(), IpcError>(())
                        })
                    },
                    || AdminRequest::DeletePermanently {
                        path: admin_path(path),
                    },
                    |_| (),
                )?
                .is_some()
            } else {
                match self.to_the_bin(path, &label, &mut for_all, ctx)? {
                    Some(Recycled::Bin(item)) => {
                        binned.push(BinItemRecord {
                            original: item.original,
                            in_bin: item.in_bin,
                        });
                        true
                    }
                    Some(_) => true,
                    None => false,
                }
            };
            if gone {
                summary.items_done += 1;
            } else {
                summary.items_skipped += 1;
            }
        }
        Ok(summary.clone())
    }

    /// Writes the finished job to the journal, with how to put back what went to the bin.
    fn record(
        &self,
        journal: &Journal,
        binned: &[BinItemRecord],
        summary: &JobSummary,
        result: &Result<JobSummary, IpcError>,
        started_ms: i64,
    ) {
        let steps = if binned.is_empty() {
            Vec::new()
        } else {
            vec![UndoStep::Bin {
                items: binned.to_vec(),
            }]
        };
        let op = OpRecord {
            kind: if self.permanently {
                "delete permanently"
            } else {
                "delete"
            }
            .to_owned(),
            state: state_of(result).to_owned(),
            started_ms,
            finished_ms: now_ms(),
            items: self.paths.len() as u64,
            done: summary.items_done,
            skipped: summary.items_skipped,
            failed: failure_of(result),
            summary: summary_of(&self.paths),
        };
        if let Err(e) = journal.record(&op, &steps) {
            tracing::warn!(
                "the undo journal missed a delete: {}",
                e.detail.unwrap_or(e.message)
            );
        }
    }

    fn disks_of_parents(&self) -> Vec<DiskId> {
        let mut folders: Vec<&Path> = self.paths.iter().filter_map(|p| p.parent()).collect();
        folders.sort();
        folders.dedup();
        folders
            .into_iter()
            .map(|f| DiskId(files_win::disk_of(f).unwrap_or_else(|| f.display().to_string())))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use files_win::DriveKind;

    use super::*;

    #[test]
    fn bin_refuses_usb_and_long_paths() {
        assert_eq!(bin_refusal(Path::new(r"C:\a.txt"), DriveKind::Fixed), None);
        assert_eq!(
            bin_refusal(Path::new(r"E:\a.txt"), DriveKind::Removable),
            Some(NoBinReason::NotFixedDrive)
        );
        let long = PathBuf::from(format!(r"C:\{}\a.txt", "x".repeat(300)));
        assert_eq!(
            bin_refusal(&long, DriveKind::Fixed),
            Some(NoBinReason::PathTooLong)
        );
        assert_eq!(
            bin_refusal(Path::new(r"\\server\share\a.txt"), DriveKind::Network),
            Some(NoBinReason::Remote)
        );
        assert_eq!(
            bin_refusal(
                Path::new(r"\\?\Volume{0e6c0b29-1b6c-4a1e-9c3a-9b9d1f0e2a11}\a.txt"),
                DriveKind::Fixed
            ),
            Some(NoBinReason::NoDriveOrShare)
        );
    }

    #[test]
    fn device_names_cannot_go_to_the_bin() {
        for name in ["con.txt", "nul", "x.", "x "] {
            let path = Path::new(r"C:\folder").join(name);
            assert_eq!(
                bin_refusal(&path, DriveKind::Fixed),
                Some(NoBinReason::NameBinWouldMangle),
                "{name}"
            );
        }
        // Inside a folder plain paths miss, the shell would recycle the file beside it.
        for path in [r"C:\d\x.\report.docx", r"\\?\C:\d\nul\f.txt"] {
            assert_eq!(
                bin_refusal(Path::new(path), DriveKind::Fixed),
                Some(NoBinReason::NameBinWouldMangle),
                "{path}"
            );
        }
    }
}

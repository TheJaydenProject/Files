//! File operations (DESIGN 7.2; Part II "file operations"): copy, move and delete run as
//! jobs, started here, answered, paused, resumed or cancelled, their progress streaming
//! over the job's channel; a new folder or file and a rename are done at once.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use files_core::{ErrorCode, IpcError};
use files_jobs::{
    AnswerDto, CopyJob, CopyMode, DeleteJob, JobId, JobProgress, JobWork, NewContent, NewFile,
};
use files_shell::ShellNewItem;
use files_win::ShellNewKind;
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

use crate::AppState;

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
pub fn ops_new_folder(request: FolderRequest) -> Result<String, IpcError> {
    files_jobs::new_folder(&full_path(&request.folder)?)
}

/// Makes a new file in `folder`; its name.
#[tauri::command(async)]
pub fn ops_new_file(request: NewFileRequest) -> Result<String, IpcError> {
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
    files_jobs::new_file(&folder, &file)
}

/// Renames `path` in its folder; the new path.
#[tauri::command(async)]
pub fn ops_rename(request: RenameRequest) -> Result<String, IpcError> {
    let to = files_jobs::rename(&full_path(&request.path)?, &request.name)?;
    Ok(to.display().to_string())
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

/// What a job is to do.
#[derive(Debug, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum OpSpec {
    /// Copies or moves files and folders into the folder `target`.
    Copy {
        sources: Vec<String>,
        target: String,
        mode: CopyMode,
    },
    /// Deletes files and folders: to the Recycle Bin, or permanently.
    Delete {
        paths: Vec<String>,
        permanently: bool,
    },
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct OpsStartRequest {
    pub spec: OpSpec,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct OpsAnswerRequest {
    pub job: JobId,
    pub answer: AnswerDto,
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct JobRequest {
    pub job: JobId,
}

/// Queues a job; its progress, questions included, arrives on `channel`.
#[tauri::command]
pub fn ops_start(
    state: tauri::State<'_, AppState>,
    request: OpsStartRequest,
    channel: Channel<JobProgress>,
) -> Result<JobId, IpcError> {
    let work = job_of(request.spec)?;
    // A window that closed takes its channel with it; the job still finishes.
    let sink = Arc::new(move |progress: JobProgress| {
        let _ = channel.send(progress);
    });
    Ok(state.jobs.start(work, sink))
}

#[tauri::command]
pub fn ops_answer(
    state: tauri::State<'_, AppState>,
    request: OpsAnswerRequest,
) -> Result<(), IpcError> {
    state.jobs.answer(request.job, request.answer);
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

/// The job a request asks for; paths from the window must be full ones.
fn job_of(spec: OpSpec) -> Result<Box<dyn JobWork>, IpcError> {
    match spec {
        OpSpec::Copy {
            sources,
            target,
            mode,
        } => {
            if sources.is_empty() {
                return Err(IpcError::new(ErrorCode::Invalid, "Nothing was picked."));
            }
            let sources = sources
                .iter()
                .map(|s| full_path(s))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Box::new(CopyJob::new(sources, full_path(&target)?, mode)))
        }
        OpSpec::Delete { paths, permanently } => {
            if paths.is_empty() {
                return Err(IpcError::new(ErrorCode::Invalid, "Nothing was picked."));
            }
            let paths = paths
                .iter()
                .map(|p| full_path(p))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Box::new(if permanently {
                DeleteJob::permanently(paths)
            } else {
                DeleteJob::to_bin(paths)
            }))
        }
    }
}

/// A drive or network path, never a relative one or a device.
fn full_path(text: &str) -> Result<PathBuf, IpcError> {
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

    fn copy(sources: &[&str], target: &str) -> OpSpec {
        OpSpec::Copy {
            sources: sources.iter().map(|s| (*s).to_owned()).collect(),
            target: target.to_owned(),
            mode: CopyMode::Copy,
        }
    }

    fn refused(spec: OpSpec) -> Option<ErrorCode> {
        job_of(spec).err().map(|e| e.code)
    }

    #[test]
    fn a_copy_takes_full_paths_and_something_to_copy() {
        assert!(job_of(copy(&[r"C:\a.txt"], r"D:\")).is_ok());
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
    fn a_delete_takes_full_paths_and_something_to_delete() {
        let delete = |paths: &[&str], permanently| OpSpec::Delete {
            paths: paths.iter().map(|s| (*s).to_owned()).collect(),
            permanently,
        };
        assert!(job_of(delete(&[r"C:\a.txt"], false)).is_ok());
        assert!(job_of(delete(&[r"C:\a.txt"], true)).is_ok());
        assert_eq!(refused(delete(&["a.txt"], false)), Some(ErrorCode::Invalid));
        assert_eq!(refused(delete(&[], true)), Some(ErrorCode::Invalid));
    }
}

//! File operations as jobs (DESIGN 7.2; Part II "file operations"): start one, answer
//! its questions, pause, resume or cancel it. Progress streams over the job's channel.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use files_core::{ErrorCode, IpcError};
use files_jobs::{AnswerDto, CopyJob, CopyMode, DeleteJob, JobId, JobProgress, JobWork};
use serde::Deserialize;
use tauri::ipc::Channel;

use crate::AppState;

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

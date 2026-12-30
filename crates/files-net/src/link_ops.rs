//! File operations on a live server, SFTP or WebDAV alike, for the app's remote jobs
//! (copy and move between a server and this PC, delete, rename, new folder): each counts
//! the bytes it moves into a shared counter the job reads for its progress.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use files_core::IpcError;
use files_win::RawEntry;

use crate::{RemoteLink, RemoteStat};

impl RemoteLink {
    /// The server as messages name it.
    pub fn host(&self) -> &str {
        match self {
            RemoteLink::Sftp(live) => live.sftp.host(),
            RemoteLink::Dav(live) => live.client.host(),
        }
    }

    /// Whether an upload cut short can go on from where it stopped (SFTP's partial file);
    /// a WebDAV PUT always starts again.
    pub fn can_resume(&self) -> bool {
        matches!(self, RemoteLink::Sftp(_))
    }

    /// Everything in `path`, `.` and `..` left out.
    pub async fn entries(&self, path: &str) -> Result<Vec<RawEntry>, IpcError> {
        let mut all = Vec::new();
        let mut keep = |batch: Vec<RawEntry>| all.extend(batch);
        match self {
            RemoteLink::Sftp(live) => live.sftp.list(path, &mut keep).await?,
            RemoteLink::Dav(live) => live.client.list(path, &mut keep).await?,
        }
        Ok(all)
    }

    pub async fn stat_path(&self, path: &str) -> Result<RemoteStat, IpcError> {
        match self {
            RemoteLink::Sftp(live) => live.sftp.stat(path).await,
            RemoteLink::Dav(live) => live.client.stat(path).await,
        }
    }

    /// Downloads `path` into `local` from byte `from`, adding the bytes in place to
    /// `moved` as they come; the count in all.
    pub async fn download_counted(
        &self,
        path: &str,
        local: &Path,
        from: u64,
        moved: &AtomicU64,
    ) -> Result<u64, IpcError> {
        let mut last = from;
        let mut count = |now: u64| {
            moved.fetch_add(now.saturating_sub(last), Ordering::Relaxed);
            last = now;
        };
        match self {
            RemoteLink::Sftp(live) => live.sftp.download(path, local, from, &mut count).await,
            RemoteLink::Dav(live) => live.client.download(path, local, from, &mut count).await,
        }
    }

    /// The size of the partial file an upload to `path` left; 0 where uploads can't
    /// resume or there is none.
    pub async fn partial_size(&self, path: &str) -> u64 {
        match self {
            RemoteLink::Sftp(live) => live.sftp.partial_size(path).await,
            RemoteLink::Dav(_) => 0,
        }
    }

    /// Uploads `local` to `path` through its partial name (from `resume_from` where the
    /// server can resume), adding the bytes in place to `moved`.
    pub async fn upload_counted(
        &self,
        local: &Path,
        path: &str,
        resume_from: u64,
        moved: &AtomicU64,
    ) -> Result<(), IpcError> {
        // SFTP counts from where it resumes; a WebDAV PUT from the start.
        let mut last = if self.can_resume() { resume_from } else { 0 };
        let mut count = |now: u64| {
            moved.fetch_add(now.saturating_sub(last), Ordering::Relaxed);
            last = now;
        };
        match self {
            RemoteLink::Sftp(live) => live.sftp.upload(local, path, resume_from, &mut count).await,
            RemoteLink::Dav(live) => live.client.upload(local, path, &mut count).await,
        }
    }

    pub async fn make_folder(&self, path: &str) -> Result<(), IpcError> {
        match self {
            RemoteLink::Sftp(live) => live.sftp.mkdir(path).await,
            RemoteLink::Dav(live) => live.client.mkdir(path).await,
        }
    }

    /// Renames `from` to `to`; a name already taken is refused, never replaced.
    pub async fn rename_path(&self, from: &str, to: &str) -> Result<(), IpcError> {
        match self {
            RemoteLink::Sftp(live) => live.sftp.rename(from, to).await,
            RemoteLink::Dav(live) => live.client.rename(from, to).await,
        }
    }

    /// Deletes a file, or a folder with all it holds, for good: there is no recycle bin.
    pub async fn remove_path(&self, path: &str) -> Result<(), IpcError> {
        match self {
            // A WebDAV DELETE on a folder takes what it holds with it.
            RemoteLink::Dav(live) => live.client.remove(path).await,
            RemoteLink::Sftp(live) => {
                // SFTP removes only empty folders: what a folder holds goes first.
                let mut folders = vec![(path.to_owned(), false)];
                while let Some((folder, emptied)) = folders.pop() {
                    let stat = live.sftp.stat(&folder).await?;
                    if !stat.is_dir || emptied {
                        live.sftp.remove(&folder).await?;
                        continue;
                    }
                    folders.push((folder.clone(), true));
                    let mut inside = Vec::new();
                    live.sftp.list(&folder, &mut |b| inside.extend(b)).await?;
                    for entry in inside {
                        let name = String::from_utf16_lossy(&entry.name);
                        let child = format!("{}/{name}", folder.trim_end_matches('/'));
                        if entry.is_dir() && !entry.is_link() {
                            folders.push((child, false));
                        } else {
                            live.sftp.remove(&child).await?;
                        }
                    }
                }
                Ok(())
            }
        }
    }
}

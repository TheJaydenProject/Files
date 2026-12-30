//! File operations on a live server, SFTP or WebDAV alike, for the app's remote jobs
//! (copy and move between a server and this PC, delete, rename, new folder): each counts
//! what it moves into a shared counter the job reads for its progress, and a walk or a
//! delete never goes through a link (review G2).

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use files_core::IpcError;
use files_win::RawEntry;

use crate::{RemoteLink, RemoteStat};

impl RemoteLink {
    /// The server as messages name it.
    pub fn host(&self) -> &str {
        match self {
            RemoteLink::Sftp(live) => live.session.host(),
            RemoteLink::Dav(live) => live.client.host(),
        }
    }

    /// Whether an upload cut short can go on from where it stopped (SFTP's partial file);
    /// a WebDAV PUT always starts again.
    pub fn can_resume(&self) -> bool {
        matches!(self, RemoteLink::Sftp(_))
    }

    /// Everything in `path`, `.` and `..` left out; a link is listed as a link.
    pub async fn entries(&self, path: &str) -> Result<Vec<RawEntry>, IpcError> {
        let mut all = Vec::new();
        let mut keep = |batch: Vec<RawEntry>| all.extend(batch);
        match self {
            RemoteLink::Sftp(live) => live.sftp().list(path, &mut keep).await?,
            RemoteLink::Dav(live) => live.client.list(path, &mut keep).await?,
        }
        Ok(all)
    }

    /// What `path` is, through a link at its end.
    pub async fn stat_path(&self, path: &str) -> Result<RemoteStat, IpcError> {
        match self {
            RemoteLink::Sftp(live) => live.sftp().stat(path).await,
            RemoteLink::Dav(live) => live.client.stat(path).await,
        }
    }

    /// `path` itself: a link is the link (WebDAV has none).
    pub async fn lstat_path(&self, path: &str) -> Result<RemoteStat, IpcError> {
        match self {
            RemoteLink::Sftp(live) => live.sftp().lstat(path).await,
            RemoteLink::Dav(live) => live.client.stat(path).await,
        }
    }

    /// Downloads `path` into `local` from byte `from`, adding the bytes in place to
    /// `moved` as they come; the bytes `local` holds once done.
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
            RemoteLink::Sftp(live) => live.sftp().download(path, local, from, &mut count).await,
            RemoteLink::Dav(live) => live.client.download(path, local, from, &mut count).await,
        }
    }

    /// The bytes a job's partial file `partial` holds; 0 where uploads can't resume, or
    /// when there is none.
    pub async fn partial_size(&self, partial: &str) -> u64 {
        match self {
            RemoteLink::Sftp(live) => live.sftp().file_size(partial).await,
            RemoteLink::Dav(_) => 0,
        }
    }

    /// Sends `local` into a job's partial file `partial` from `resume_from` (made anew when
    /// 0), then renames it to `path`, never over a name there (review G3, G7); adds the
    /// bytes in place to `moved`.
    pub async fn upload_into_counted(
        &self,
        local: &Path,
        partial: &str,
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
            RemoteLink::Sftp(live) => {
                live.sftp()
                    .upload_into(local, partial, path, resume_from, &mut count)
                    .await
            }
            RemoteLink::Dav(live) => {
                live.client
                    .upload_into(local, partial, path, &mut count)
                    .await
            }
        }
    }

    pub async fn make_folder(&self, path: &str) -> Result<(), IpcError> {
        match self {
            RemoteLink::Sftp(live) => live.sftp().mkdir(path).await,
            RemoteLink::Dav(live) => live.client.mkdir(path).await,
        }
    }

    /// Renames `from` to `to`; a name already taken is refused, never replaced.
    pub async fn rename_path(&self, from: &str, to: &str) -> Result<(), IpcError> {
        match self {
            RemoteLink::Sftp(live) => live.sftp().rename(from, to).await,
            RemoteLink::Dav(live) => live.client.rename(from, to).await,
        }
    }

    /// Deletes a file, or a link (only the link).
    pub async fn remove_file(&self, path: &str) -> Result<(), IpcError> {
        match self {
            RemoteLink::Sftp(live) => live.sftp().unlink(path).await,
            RemoteLink::Dav(live) => live.client.remove_file(path).await,
        }
    }

    /// Deletes a folder that holds nothing; one holding anything stays and it fails.
    pub async fn remove_empty_folder(&self, path: &str) -> Result<(), IpcError> {
        match self {
            RemoteLink::Sftp(live) => live.sftp().rmdir(path).await,
            RemoteLink::Dav(live) => live.client.remove_empty_folder(path).await,
        }
    }

    /// Drops a job's partial file `partial` when it is there (review G13).
    pub async fn remove_partial_file(&self, partial: &str) {
        let _ = match self {
            RemoteLink::Sftp(live) => live.sftp().unlink(partial).await,
            RemoteLink::Dav(live) => live.client.remove_file(partial).await,
        };
    }

    /// Gives `path` the modified time `modified_ms` where the server takes one: SFTP's
    /// SETSTAT does; WebDAV can't, and nothing is said (review G33).
    pub async fn set_modified(&self, path: &str, modified_ms: i64) {
        if let RemoteLink::Sftp(live) = self
            && let Ok(secs) = u32::try_from(modified_ms / 1000)
        {
            let _ = live.sftp().set_modified(path, secs).await;
        }
    }

    /// Deletes a file, a link (only the link) or a folder with all it holds, for good:
    /// there is no recycle bin, and nothing is ever deleted through a link (review G2).
    pub async fn remove_path(&self, path: &str) -> Result<(), IpcError> {
        self.remove_tree_counted(path, &AtomicU64::new(0)).await
    }

    /// `remove_path`, adding each entry deleted to `removed`; a job stops it between
    /// entries by dropping it (review G9).
    pub async fn remove_tree_counted(
        &self,
        path: &str,
        removed: &AtomicU64,
    ) -> Result<(), IpcError> {
        let top = self.lstat_path(path).await?;
        if !top.is_dir || top.is_link {
            self.remove_file(path).await?;
            removed.fetch_add(1, Ordering::Relaxed);
            return Ok(());
        }
        let mut folders = vec![(path.to_owned(), false)];
        while let Some((folder, emptied)) = folders.pop() {
            if emptied {
                self.remove_empty_folder(&folder).await?;
                removed.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            folders.push((folder.clone(), true));
            for entry in self.entries(&folder).await? {
                let name = String::from_utf16_lossy(&entry.name);
                // A name that isn't one path part is never joined (review G24); the
                // folder then can't be emptied, and says so.
                if !crate::is_one_name(&name) {
                    continue;
                }
                let child = format!("{}/{name}", folder.trim_end_matches('/'));
                // A link goes as a link, whatever it points at.
                if entry.is_dir() && !entry.is_link() {
                    folders.push((child, false));
                } else {
                    self.remove_file(&child).await?;
                    removed.fetch_add(1, Ordering::Relaxed);
                }
            }
        }
        Ok(())
    }
}

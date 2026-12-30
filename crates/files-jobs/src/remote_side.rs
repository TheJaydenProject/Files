//! How a remote job reaches a server (DESIGN 9.3 and 10): the app gives a live
//! connection as a `RemoteSide`, and the tests a server held in memory that keeps the
//! same rules.

use std::io;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use files_core::IpcError;

/// One item on a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteItem {
    pub name: String,
    /// A folder; for a link, whether what it points at is one.
    pub is_dir: bool,
    /// A symbolic link: a walk never goes through it, and deleting it deletes only it.
    pub is_link: bool,
    /// For a link, its own size; `stat_target` gives what it points at.
    pub size: u64,
    pub modified_ms: i64,
}

/// A live server as a remote job reaches it; paths are the server's own (`/srv/a.txt`).
pub trait RemoteSide: Send + Sync {
    /// The server as messages name it.
    fn host(&self) -> String;
    /// Whether an upload cut short can go on from the partial file it left.
    fn can_resume(&self) -> bool;
    /// The item itself: a link is the link, not what it points at.
    fn stat(&self, path: &str) -> Result<RemoteItem, IpcError>;
    /// What `path` points at when it is a link (itself otherwise).
    fn stat_target(&self, path: &str) -> Result<RemoteItem, IpcError>;
    /// What a folder holds, each entry as the listing gives it (a link as a link).
    fn list(&self, path: &str) -> Result<Vec<RemoteItem>, IpcError>;
    /// Fetches `path` into `local` from byte `from`; `watch` hears the bytes fetched so far
    /// in this call and answers whether to go on. The bytes `local` holds once it ends
    /// (what was read, not what the server says the file's size is).
    fn download(
        &self,
        path: &str,
        local: &Path,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<u64, IpcError>;
    /// The bytes the server's partial file `partial` holds; 0 when there is none.
    fn partial_size(&self, partial: &str) -> u64;
    /// Sends `local` into the partial file `partial` from byte `from` (made anew, never
    /// over another file, when `from` is 0), then renames it to `path`, never over a name
    /// there: when one appeared meanwhile, it fails and leaves both.
    fn upload_into(
        &self,
        local: &Path,
        partial: &str,
        path: &str,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), IpcError>;
    fn make_folder(&self, path: &str) -> Result<(), IpcError>;
    /// Renames; a name already taken is refused, never replaced.
    fn rename(&self, from: &str, to: &str) -> Result<(), IpcError>;
    /// Deletes a file, or a link (only the link), for good.
    fn remove_file(&self, path: &str) -> Result<(), IpcError>;
    /// Deletes a folder that holds nothing; one that holds anything stays and it fails.
    fn remove_empty_folder(&self, path: &str) -> Result<(), IpcError>;
    /// Deletes a file, a link (only the link) or a folder with all it holds, for good,
    /// never going through a link; `watch` hears the entries deleted so far in this call
    /// and answers whether to go on.
    fn remove_tree(&self, path: &str, watch: &mut dyn FnMut(u64) -> bool) -> Result<(), IpcError>;
    /// Drops the partial file `partial` when it is there.
    fn remove_partial(&self, partial: &str);
    /// Marks a fetched file with where it came from (Mark of the Web).
    fn mark_downloaded(&self, local: &Path);
    /// Gives a sent file the modified time it has on this PC, where the server takes one
    /// (SFTP does; WebDAV can't, and nothing is said).
    fn set_modified(&self, path: &str, modified_ms: i64);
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

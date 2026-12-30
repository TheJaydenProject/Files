//! The SFTP place (DESIGN D-23, 10): folders listed a READDIR reply at a time, ranged
//! reads, uploads that write `<name>.files-partial` and rename it over the real name
//! (posix-rename@openssh.com when the server has it), so the real name never holds half a
//! file, and that resume from the partial file's end after a drop.

use std::path::Path;

use files_core::{ErrorCode, IpcError};
use files_win::RawEntry;
use russh_sftp::client::RawSftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

use crate::SshSession;

/// What a remote place allows, as the app's places describe themselves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteCaps {
    pub writable: bool,
    /// Deletes there go to a recycle bin; a server has none, so deletes always ask.
    pub recycle_bin: bool,
    /// The listing follows changes as they happen.
    pub watch: bool,
}

/// An SFTP folder: writable, no recycle bin, not watched (a listing is read again on
/// Check now or F5).
pub const SFTP_CAPS: RemoteCaps = RemoteCaps {
    writable: true,
    recycle_bin: false,
    watch: false,
};

/// A remote file's size and time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RemoteStat {
    pub size: u64,
    pub is_dir: bool,
    /// Seconds since 1970, as SFTP gives them; 0 when the server gives none.
    pub mtime: i64,
    /// A symbolic link (only `lstat` says so; `stat` describes what it points at).
    pub is_link: bool,
}

/// Bytes asked for in one READ or sent in one WRITE: what OpenSSH's sftp-server takes.
const CHUNK: usize = 32 * 1024;
/// Seconds from 1601 (Windows' epoch) to 1970 (Unix's).
const EPOCH_GAP_SECS: i64 = 11_644_473_600;
const TICKS_PER_SEC: i64 = 10_000_000;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
/// IO_REPARSE_TAG_SYMLINK: a symbolic link, which a walk doesn't follow.
const SYMLINK_TAG: u32 = 0xA000_000C;

/// One SFTP session on a signed-in connection.
pub struct SftpClient {
    raw: RawSftpSession,
    host: String,
    posix_rename: bool,
}

impl SftpClient {
    /// Starts the sftp subsystem on `session`.
    pub async fn open(session: &SshSession) -> Result<SftpClient, IpcError> {
        let host = session.host().to_owned();
        let lost = |e: russh::Error| connection_lost(&host).with_detail(e.to_string());
        let channel = session.handle.channel_open_session().await.map_err(lost)?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(lost)?;
        let raw = RawSftpSession::new(channel.into_stream());
        raw.set_timeout(crate::IDLE_TIMEOUT.as_secs());
        let version = raw.init().await.map_err(|e| error_of(&host, "", e))?;
        Ok(SftpClient {
            posix_rename: version.extensions.contains_key("posix-rename@openssh.com"),
            raw,
            host,
        })
    }

    /// The server, as messages name it.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// `path` made absolute: `~` and `~/…` resolve against the home folder.
    pub async fn real_path(&self, path: &str) -> Result<String, IpcError> {
        let under = match path.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => rest,
            _ => return Ok(path.to_owned()),
        };
        let name = self
            .raw
            .realpath(".")
            .await
            .map_err(|e| error_of(&self.host, path, e))?;
        let home = name
            .files
            .into_iter()
            .next()
            .map(|f| f.filename)
            .unwrap_or_else(|| "/".to_owned());
        Ok(match (home.trim_end_matches('/'), under) {
            ("", "") => "/".to_owned(),
            (home, "") => home.to_owned(),
            (home, under) => format!("{home}{under}"),
        })
    }

    /// Lists `path`, handing over each READDIR reply's entries as they come; `.` and `..`
    /// are left out, and a link to a folder lists as a folder.
    pub async fn list(
        &self,
        path: &str,
        on_batch: &mut (dyn FnMut(Vec<RawEntry>) + Send),
    ) -> Result<(), IpcError> {
        let path = self.real_path(path).await?;
        let handle = self
            .raw
            .opendir(path.as_str())
            .await
            .map_err(|e| error_of(&self.host, &path, e))?
            .handle;
        let result = async {
            loop {
                let name = match self.raw.readdir(handle.clone()).await {
                    Ok(name) => name,
                    Err(SftpError::Status(status)) if status.status_code == StatusCode::Eof => {
                        return Ok(());
                    }
                    Err(e) => return Err(error_of(&self.host, &path, e)),
                };
                let mut batch = Vec::with_capacity(name.files.len());
                for file in name.files {
                    // `.`, `..`, and a name no folder can hold are never listed (G24).
                    if !is_one_name(&file.filename) {
                        continue;
                    }
                    let mut entry = entry_of(&file.filename, &file.attrs);
                    if file.attrs.is_symlink() {
                        // Followed once, so a link to a folder opens like one.
                        let target = join(&path, &file.filename);
                        if let Ok(attrs) = self.raw.stat(target.as_str()).await
                            && attrs.attrs.is_dir()
                        {
                            entry.attributes |= files_win::FILE_ATTRIBUTE_DIRECTORY;
                        }
                        entry.attributes |= FILE_ATTRIBUTE_REPARSE_POINT;
                        entry.reparse_tag = SYMLINK_TAG;
                    }
                    batch.push(entry);
                }
                on_batch(batch);
            }
        }
        .await;
        // A handle left open costs the server little; closing is best effort.
        let _ = self.raw.close(handle).await;
        result
    }

    pub async fn stat(&self, path: &str) -> Result<RemoteStat, IpcError> {
        let path = self.real_path(path).await?;
        let attrs = self
            .raw
            .stat(path.as_str())
            .await
            .map_err(|e| error_of(&self.host, &path, e))?
            .attrs;
        Ok(RemoteStat {
            size: attrs.size.unwrap_or(0),
            is_dir: attrs.is_dir(),
            mtime: attrs.mtime.map_or(0, i64::from),
            is_link: false,
        })
    }

    /// `path` itself: a link is the link, not what it points at (review G2).
    pub async fn lstat(&self, path: &str) -> Result<RemoteStat, IpcError> {
        let path = self.real_path(path).await?;
        let attrs = self
            .raw
            .lstat(path.as_str())
            .await
            .map_err(|e| error_of(&self.host, &path, e))?
            .attrs;
        Ok(RemoteStat {
            size: attrs.size.unwrap_or(0),
            is_dir: attrs.is_dir(),
            mtime: attrs.mtime.map_or(0, i64::from),
            is_link: attrs.is_symlink(),
        })
    }

    /// The size of the file at `path`; 0 when there is none.
    pub async fn file_size(&self, path: &str) -> u64 {
        match self.stat(path).await {
            Ok(stat) if !stat.is_dir => stat.size,
            _ => 0,
        }
    }

    /// At most `len` bytes of `path` from `offset`, reading only those.
    pub async fn read_range(&self, path: &str, offset: u64, len: u32) -> Result<Vec<u8>, IpcError> {
        let path = self.real_path(path).await?;
        let handle = self
            .raw
            .open(path.as_str(), OpenFlags::READ, FileAttributes::empty())
            .await
            .map_err(|e| error_of(&self.host, &path, e))?
            .handle;
        let mut out = Vec::with_capacity(len as usize);
        let result = async {
            while out.len() < len as usize {
                let want = (len as usize - out.len()).min(CHUNK);
                let at = offset + out.len() as u64;
                match self.raw.read(handle.clone(), at, want as u32).await {
                    Ok(data) if data.data.is_empty() => break,
                    Ok(data) => out.extend_from_slice(&data.data),
                    Err(SftpError::Status(status)) if status.status_code == StatusCode::Eof => {
                        break;
                    }
                    Err(e) => return Err(error_of(&self.host, &path, e)),
                }
            }
            Ok(())
        }
        .await;
        let _ = self.raw.close(handle).await;
        result.map(|()| out)
    }

    /// The size of `remote`'s partial file from an upload that stopped; 0 when none.
    pub async fn partial_size(&self, remote: &str) -> u64 {
        match self.stat(&partial_of(remote)).await {
            Ok(stat) if !stat.is_dir => stat.size,
            _ => 0,
        }
    }

    /// Uploads `local` to `remote` through `<remote>.files-partial`, from `resume_from`
    /// (the partial file's size after a drop), telling `progress` the bytes in place. The
    /// real name changes only once the partial file is whole: renamed over it with
    /// posix-rename@openssh.com, or, on a server without it, the old file removed and the
    /// partial one renamed in its place.
    pub async fn upload(
        &self,
        local: &Path,
        remote: &str,
        resume_from: u64,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<(), IpcError> {
        let remote = self.real_path(remote).await?;
        let partial = partial_of(&remote);
        let size = tokio::fs::metadata(local)
            .await
            .map_err(IpcError::from)?
            .len();
        let mut flags = OpenFlags::WRITE | OpenFlags::CREATE;
        if resume_from == 0 {
            flags |= OpenFlags::TRUNCATE;
        }
        let handle = self
            .raw
            .open(partial.as_str(), flags, FileAttributes::empty())
            .await
            .map_err(|e| error_of(&self.host, &partial, e))?
            .handle;
        let written: Result<u64, IpcError> = async {
            let mut file = tokio::fs::File::open(local).await.map_err(IpcError::from)?;
            file.seek(std::io::SeekFrom::Start(resume_from))
                .await
                .map_err(IpcError::from)?;
            let mut offset = resume_from;
            let mut buffer = vec![0u8; CHUNK];
            loop {
                let n = file.read(&mut buffer).await.map_err(IpcError::from)?;
                if n == 0 {
                    return Ok(offset);
                }
                self.raw
                    .write(handle.clone(), offset, buffer[..n].to_vec())
                    .await
                    .map_err(|e| error_of(&self.host, &partial, e))?;
                offset += n as u64;
                progress(offset);
            }
        }
        .await;
        let _ = self.raw.close(handle).await;
        written?;
        let landed = self.stat(&partial).await?.size;
        if landed != size {
            return Err(IpcError::new(
                ErrorCode::Internal,
                format!(
                    "The upload of {} reached {} as {landed} bytes, not {size}.",
                    name_of(&remote),
                    self.host
                ),
            )
            .retryable());
        }
        if self.posix_rename {
            self.raw
                .posix_rename(partial.as_str(), remote.as_str())
                .await
                .map_err(|e| error_of(&self.host, &remote, e))?;
        } else {
            // SFTP's own rename never replaces: the old file goes first, the new one is
            // already whole.
            if self.stat(&remote).await.is_ok() {
                self.raw
                    .remove(remote.as_str())
                    .await
                    .map_err(|e| error_of(&self.host, &remote, e))?;
            }
            self.raw
                .rename(partial.as_str(), remote.as_str())
                .await
                .map_err(|e| error_of(&self.host, &remote, e))?;
        }
        Ok(())
    }

    /// A remote job's upload (review G3, G7): `local` into the partial file `partial`, made
    /// anew with EXCLUDE when `resume_from` is 0 (never over another file), then renamed to
    /// `remote` with SSH_FXP_RENAME, which never replaces: when something took the name
    /// meanwhile it fails and both stay. (`upload`, the edit round trip's, replaces.)
    pub async fn upload_into(
        &self,
        local: &Path,
        partial: &str,
        remote: &str,
        resume_from: u64,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<(), IpcError> {
        let remote = self.real_path(remote).await?;
        let partial = self.real_path(partial).await?;
        let size = tokio::fs::metadata(local)
            .await
            .map_err(IpcError::from)?
            .len();
        let flags = if resume_from == 0 {
            OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE
        } else {
            OpenFlags::WRITE
        };
        let handle = self
            .raw
            .open(partial.as_str(), flags, FileAttributes::empty())
            .await
            .map_err(|e| error_of(&self.host, &partial, e))?
            .handle;
        let written: Result<u64, IpcError> = async {
            let mut file = tokio::fs::File::open(local).await.map_err(IpcError::from)?;
            file.seek(std::io::SeekFrom::Start(resume_from))
                .await
                .map_err(IpcError::from)?;
            let mut offset = resume_from;
            let mut buffer = vec![0u8; CHUNK];
            loop {
                let n = file.read(&mut buffer).await.map_err(IpcError::from)?;
                if n == 0 {
                    return Ok(offset);
                }
                self.raw
                    .write(handle.clone(), offset, buffer[..n].to_vec())
                    .await
                    .map_err(|e| error_of(&self.host, &partial, e))?;
                offset += n as u64;
                progress(offset);
            }
        }
        .await;
        let _ = self.raw.close(handle).await;
        written?;
        let landed = self.stat(&partial).await?.size;
        if landed != size {
            return Err(IpcError::new(
                ErrorCode::Internal,
                format!(
                    "The upload of {} reached {} as {landed} bytes, not {size}.",
                    name_of(&remote),
                    self.host
                ),
            )
            .retryable());
        }
        self.raw
            .rename(partial.as_str(), remote.as_str())
            .await
            .map(|_| ())
            .map_err(|e| error_of(&self.host, &remote, e))
    }

    /// Gives `path` the modified time `mtime` (seconds since 1970), as SFTP's SETSTAT
    /// takes it, with the access time the same (review G33).
    pub async fn set_modified(&self, path: &str, mtime: u32) -> Result<(), IpcError> {
        let path = self.real_path(path).await?;
        let mut attrs = FileAttributes::empty();
        attrs.mtime = Some(mtime);
        attrs.atime = Some(mtime);
        self.raw
            .setstat(path.as_str(), attrs)
            .await
            .map(|_| ())
            .map_err(|e| error_of(&self.host, &path, e))
    }

    /// Downloads `remote` into `local` from byte `from` (appending to what `local` holds),
    /// telling `progress` the bytes so far; the count downloaded in all.
    pub async fn download(
        &self,
        remote: &str,
        local: &Path,
        from: u64,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<u64, IpcError> {
        let remote = self.real_path(remote).await?;
        let handle = self
            .raw
            .open(remote.as_str(), OpenFlags::READ, FileAttributes::empty())
            .await
            .map_err(|e| error_of(&self.host, &remote, e))?
            .handle;
        let copied = async {
            let mut file = tokio::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(from == 0)
                .open(local)
                .await
                .map_err(IpcError::from)?;
            file.seek(std::io::SeekFrom::Start(from))
                .await
                .map_err(IpcError::from)?;
            let mut offset = from;
            loop {
                match self.raw.read(handle.clone(), offset, CHUNK as u32).await {
                    Ok(data) if data.data.is_empty() => break,
                    Ok(data) => {
                        file.write_all(&data.data).await.map_err(IpcError::from)?;
                        offset += data.data.len() as u64;
                        progress(offset);
                    }
                    Err(SftpError::Status(status)) if status.status_code == StatusCode::Eof => {
                        break;
                    }
                    Err(e) => return Err(error_of(&self.host, &remote, e)),
                }
            }
            file.flush().await.map_err(IpcError::from)?;
            Ok(offset)
        }
        .await;
        let _ = self.raw.close(handle).await;
        copied
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), IpcError> {
        let path = self.real_path(path).await?;
        self.raw
            .mkdir(path.as_str(), FileAttributes::empty())
            .await
            .map(|_| ())
            .map_err(|e| error_of(&self.host, &path, e))
    }

    /// Renames `from` to `to`; a name already taken is refused, never replaced.
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), IpcError> {
        let from = self.real_path(from).await?;
        let to = self.real_path(to).await?;
        self.raw
            .rename(from.as_str(), to.as_str())
            .await
            .map(|_| ())
            .map_err(|e| error_of(&self.host, &to, e))
    }

    /// Deletes a file, a link (only the link) or an empty folder, for good: there is no
    /// recycle bin. The path is looked at with LSTAT, never through a link (review G2).
    pub async fn remove(&self, path: &str) -> Result<(), IpcError> {
        let stat = self.lstat(path).await?;
        if stat.is_dir && !stat.is_link {
            self.rmdir(path).await
        } else {
            self.unlink(path).await
        }
    }

    /// Deletes a file or a link (the link alone).
    pub async fn unlink(&self, path: &str) -> Result<(), IpcError> {
        let path = self.real_path(path).await?;
        self.raw
            .remove(path.as_str())
            .await
            .map(|_| ())
            .map_err(|e| error_of(&self.host, &path, e))
    }

    /// Deletes a folder that holds nothing; one holding anything stays and it fails.
    pub async fn rmdir(&self, path: &str) -> Result<(), IpcError> {
        let path = self.real_path(path).await?;
        self.raw
            .rmdir(path.as_str())
            .await
            .map(|_| ())
            .map_err(|e| error_of(&self.host, &path, e))
    }
}

/// `<remote>.files-partial`, where an upload writes until it is whole (DESIGN D-16).
fn partial_of(remote: &str) -> String {
    format!("{remote}.files-partial")
}

/// Whether a server's name is one name, safe to join to its folder: never empty, `.`,
/// `..`, or holding `/` or NUL (review G24).
pub fn is_one_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

fn join(folder: &str, name: &str) -> String {
    if folder.ends_with('/') {
        format!("{folder}{name}")
    } else {
        format!("{folder}/{name}")
    }
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// An SFTP entry as a listing's record: Unix seconds become Windows' 100 ns ticks.
fn entry_of(name: &str, attrs: &FileAttributes) -> RawEntry {
    let ticks =
        |secs: Option<u32>| secs.map_or(0, |s| (i64::from(s) + EPOCH_GAP_SECS) * TICKS_PER_SEC);
    RawEntry {
        name: name.encode_utf16().collect(),
        attributes: if attrs.is_dir() {
            files_win::FILE_ATTRIBUTE_DIRECTORY
        } else {
            0
        },
        size: attrs.size.unwrap_or(0),
        created: 0,
        modified: ticks(attrs.mtime),
        accessed: ticks(attrs.atime),
        file_id: 0,
        reparse_tag: 0,
    }
}

fn connection_lost(host: &str) -> IpcError {
    IpcError::new(
        ErrorCode::RemoteDown,
        format!("The connection to {host} was lost."),
    )
    .retryable()
}

/// An SFTP failure in Files' words, naming the server and the file or folder.
fn error_of(host: &str, path: &str, e: SftpError) -> IpcError {
    let name = name_of(path);
    match e {
        SftpError::Status(status) => match status.status_code {
            StatusCode::NoSuchFile => {
                IpcError::new(ErrorCode::NotFound, format!("{name} isn't on {host}."))
            }
            StatusCode::PermissionDenied => IpcError::new(
                ErrorCode::AccessDenied,
                format!("{host} refused access to {name}."),
            ),
            StatusCode::OpUnsupported => {
                IpcError::new(ErrorCode::Unsupported, format!("{host} doesn't do that."))
            }
            StatusCode::NoConnection | StatusCode::ConnectionLost => connection_lost(host),
            _ => IpcError::new(
                ErrorCode::Internal,
                format!("{host} couldn't do that to {name}."),
            )
            .with_detail(status.error_message),
        },
        SftpError::Timeout => {
            IpcError::new(ErrorCode::RemoteDown, format!("{host} stopped answering.")).retryable()
        }
        SftpError::IO(why) | SftpError::UnexpectedBehavior(why) => {
            connection_lost(host).with_detail(why)
        }
        other => IpcError::new(
            ErrorCode::Internal,
            format!("{host} sent an unexpected answer."),
        )
        .with_detail(other.to_string()),
    }
}

//! The offline cache (DESIGN 8.1, 8.5): remote listings in `cache\listings.db`, so a pane
//! opens with the last listing even when its server isn't connected, and cached copies of
//! remote files under `cache\remote\<server>\`, cleaned up by age, size and free space.
//! Remote edits are never here: their copies hold the only version of a change.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use files_core::IpcError;
use files_win::RawEntry;
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};

/// A listing as it was when it was read.
#[derive(Debug, Clone, PartialEq)]
pub struct CachedListing {
    /// When it was read, in milliseconds since 1970.
    pub fetched_ms: i64,
    pub entries: Vec<RawEntry>,
}

/// A cached copy of a remote file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedFile {
    pub server: String,
    pub path: String,
    pub local_path: PathBuf,
    pub size: u64,
    /// The server's mtime when it was copied, in seconds since 1970.
    pub mtime: i64,
    pub last_used_ms: i64,
}

/// What cleanup keeps (DESIGN 8.2 `[cache]`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CachePolicy {
    /// Files unused this long go; 0 keeps them however old.
    pub max_age_days: u32,
    /// The most one server's files may take, in bytes.
    pub max_size_bytes: u64,
    /// The free space to leave on the cache's disk, in bytes.
    pub min_free_bytes: u64,
}

/// What a cleanup removed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CleanupReport {
    pub removed: u32,
    pub bytes: u64,
}

/// listings.db and the cached files beside it.
pub struct NetCache {
    root: PathBuf,
    db: Mutex<Connection>,
}

const DAY_MS: i64 = 86_400_000;

/// A listing's entry as listings.db keeps it (MessagePack, DESIGN 8.5).
#[derive(Serialize, Deserialize)]
struct Stored {
    name: Vec<u16>,
    attributes: u32,
    size: u64,
    created: i64,
    modified: i64,
    accessed: i64,
    reparse_tag: u32,
}

fn broken(e: impl std::fmt::Display) -> IpcError {
    IpcError::new(
        files_core::ErrorCode::Internal,
        "The offline cache couldn't be read or written.",
    )
    .with_detail(e.to_string())
}

impl NetCache {
    /// Opens (or makes) the cache in `cache_dir` (DESIGN 8.1's `cache\`).
    pub fn open(cache_dir: &Path) -> Result<NetCache, IpcError> {
        std::fs::create_dir_all(cache_dir).map_err(broken)?;
        let db = Connection::open(cache_dir.join("listings.db")).map_err(broken)?;
        db.busy_timeout(std::time::Duration::from_secs(2))
            .map_err(broken)?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS listing (
                 server TEXT NOT NULL, path TEXT NOT NULL, fetched_at INTEGER NOT NULL,
                 etag TEXT, entries BLOB NOT NULL, PRIMARY KEY (server, path));
             CREATE TABLE IF NOT EXISTS files (
                 server TEXT NOT NULL, path TEXT NOT NULL, local_path TEXT NOT NULL,
                 size INTEGER NOT NULL, mtime INTEGER NOT NULL, last_used INTEGER NOT NULL,
                 PRIMARY KEY (server, path));
             CREATE INDEX IF NOT EXISTS files_by_use ON files (server, last_used);",
        )
        .map_err(broken)?;
        Ok(NetCache {
            root: cache_dir.to_path_buf(),
            db: Mutex::new(db),
        })
    }

    fn db(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.db
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The listing kept for `path` on `server`, if any.
    pub fn listing(&self, server: &str, path: &str) -> Option<CachedListing> {
        let (fetched_ms, blob): (i64, Vec<u8>) = self
            .db()
            .query_row(
                "SELECT fetched_at, entries FROM listing WHERE server = ?1 AND path = ?2",
                params![server, path],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok()?;
        let stored: Vec<Stored> = rmp_serde::from_slice(&blob).ok()?;
        Some(CachedListing {
            fetched_ms,
            entries: stored
                .into_iter()
                .map(|s| RawEntry {
                    name: s.name,
                    attributes: s.attributes,
                    size: s.size,
                    created: s.created,
                    modified: s.modified,
                    accessed: s.accessed,
                    file_id: 0,
                    reparse_tag: s.reparse_tag,
                })
                .collect(),
        })
    }

    /// Keeps `entries` as `path`'s listing on `server`, read at `now_ms`.
    pub fn store_listing(
        &self,
        server: &str,
        path: &str,
        entries: &[RawEntry],
        now_ms: i64,
    ) -> Result<(), IpcError> {
        let stored: Vec<Stored> = entries
            .iter()
            .map(|e| Stored {
                name: e.name.clone(),
                attributes: e.attributes,
                size: e.size,
                created: e.created,
                modified: e.modified,
                accessed: e.accessed,
                reparse_tag: e.reparse_tag,
            })
            .collect();
        let blob = rmp_serde::to_vec(&stored).map_err(broken)?;
        self.db()
            .execute(
                "INSERT OR REPLACE INTO listing (server, path, fetched_at, etag, entries)
                 VALUES (?1, ?2, ?3, NULL, ?4)",
                params![server, path, now_ms, blob],
            )
            .map(|_| ())
            .map_err(broken)
    }

    /// Where a cached copy of `path` on `server` lives: under `remote\<server>\`, each
    /// part with the characters Windows refuses in a name made safe.
    pub fn file_path(&self, server: &str, path: &str) -> PathBuf {
        let mut out = self.root.join("remote").join(safe_part(server));
        for part in path
            .split('/')
            .filter(|p| !p.is_empty() && *p != "." && *p != "..")
        {
            out.push(safe_part(part));
        }
        out
    }

    /// Records a cached copy.
    pub fn store_file(&self, file: &CachedFile) -> Result<(), IpcError> {
        self.db()
            .execute(
                "INSERT OR REPLACE INTO files (server, path, local_path, size, mtime, last_used)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    file.server,
                    file.path,
                    file.local_path.display().to_string(),
                    i64::try_from(file.size).unwrap_or(i64::MAX),
                    file.mtime,
                    file.last_used_ms
                ],
            )
            .map(|_| ())
            .map_err(broken)
    }

    /// The cached copy of `path` on `server`, if any.
    pub fn file_state(&self, server: &str, path: &str) -> Option<CachedFile> {
        self.db()
            .query_row(
                "SELECT server, path, local_path, size, mtime, last_used FROM files
                 WHERE server = ?1 AND path = ?2",
                params![server, path],
                file_of,
            )
            .ok()
    }

    /// Every cached copy, most recently used first.
    pub fn files(&self) -> Vec<CachedFile> {
        let db = self.db();
        let Ok(mut query) = db.prepare(
            "SELECT server, path, local_path, size, mtime, last_used FROM files
             ORDER BY last_used DESC",
        ) else {
            return Vec::new();
        };
        query
            .query_map([], file_of)
            .map(|rows| rows.flatten().collect())
            .unwrap_or_default()
    }

    /// Forgets `path` on `server`: its listing and the copies directly in it (or it, for a
    /// file), and with `below` everything under it too; an empty `server` forgets
    /// everything.
    pub fn clear(&self, server: &str, path: &str, below: bool) -> Result<CleanupReport, IpcError> {
        let doomed: Vec<CachedFile> = self
            .files()
            .into_iter()
            .filter(|f| {
                server.is_empty()
                    || (f.server == server
                        && (f.path == path
                            || parent_of(&f.path) == path
                            || (below && is_under(&f.path, path))))
            })
            .collect();
        {
            let db = self.db();
            if server.is_empty() {
                db.execute("DELETE FROM listing", []).map_err(broken)?;
            } else {
                db.execute(
                    "DELETE FROM listing WHERE server = ?1 AND path = ?2",
                    params![server, path],
                )
                .map_err(broken)?;
                if below {
                    let deeper: Vec<String> = {
                        let mut query = db
                            .prepare("SELECT path FROM listing WHERE server = ?1")
                            .map_err(broken)?;
                        query
                            .query_map(params![server], |row| row.get::<_, String>(0))
                            .map_err(broken)?
                            .flatten()
                            .filter(|p| is_under(p, path))
                            .collect()
                    };
                    for p in deeper {
                        db.execute(
                            "DELETE FROM listing WHERE server = ?1 AND path = ?2",
                            params![server, p],
                        )
                        .map_err(broken)?;
                    }
                }
            }
        }
        Ok(self.remove(&doomed))
    }

    /// Removes what `policy` doesn't keep at `now_ms`, with `free_bytes` free on the disk:
    /// copies unused for longer than its age, then each server's least recently used past
    /// its size, then the least recently used of all until enough space is free.
    pub fn cleanup(&self, policy: &CachePolicy, now_ms: i64, free_bytes: u64) -> CleanupReport {
        let mut files = self.files();
        // Oldest use first.
        files.reverse();
        let mut doomed: Vec<CachedFile> = Vec::new();
        if policy.max_age_days > 0 {
            let cutoff = now_ms - i64::from(policy.max_age_days) * DAY_MS;
            doomed.extend(files.iter().filter(|f| f.last_used_ms < cutoff).cloned());
        }
        let is_doomed = |doomed: &[CachedFile], f: &CachedFile| {
            doomed
                .iter()
                .any(|d| d.server == f.server && d.path == f.path)
        };
        let mut servers: Vec<&str> = files.iter().map(|f| f.server.as_str()).collect();
        servers.sort_unstable();
        servers.dedup();
        for server in servers {
            let mut kept: u64 = files
                .iter()
                .filter(|f| f.server == server && !is_doomed(&doomed, f))
                .map(|f| f.size)
                .sum();
            for f in files.iter().filter(|f| f.server == server) {
                if kept <= policy.max_size_bytes {
                    break;
                }
                if !is_doomed(&doomed, f) {
                    kept -= f.size;
                    doomed.push(f.clone());
                }
            }
        }
        let mut free = free_bytes;
        for f in &files {
            if free >= policy.min_free_bytes {
                break;
            }
            if !is_doomed(&doomed, f) {
                free = free.saturating_add(f.size);
                doomed.push(f.clone());
            }
        }
        self.remove(&doomed)
    }

    /// Deletes each copy and its row; a copy already gone still loses its row.
    fn remove(&self, doomed: &[CachedFile]) -> CleanupReport {
        let mut report = CleanupReport::default();
        let db = self.db();
        for f in doomed {
            match std::fs::remove_file(&f.local_path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                // Held open by a program: kept for the next cleanup.
                Err(_) => continue,
            }
            if db
                .execute(
                    "DELETE FROM files WHERE server = ?1 AND path = ?2",
                    params![f.server, f.path],
                )
                .is_ok()
            {
                report.removed += 1;
                report.bytes += f.size;
            }
        }
        report
    }
}

fn file_of(row: &rusqlite::Row<'_>) -> rusqlite::Result<CachedFile> {
    Ok(CachedFile {
        server: row.get(0)?,
        path: row.get(1)?,
        local_path: PathBuf::from(row.get::<_, String>(2)?),
        size: u64::try_from(row.get::<_, i64>(3)?).unwrap_or(0),
        mtime: row.get(4)?,
        last_used_ms: row.get(5)?,
    })
}

/// `/a/b/c.txt` -> `/a/b`; `/c.txt` -> `/`.
fn parent_of(path: &str) -> &str {
    match path.rsplit_once('/') {
        Some(("", _)) => "/",
        Some((head, _)) => head,
        None => "",
    }
}

/// Whether `path` lies somewhere under the folder `folder`.
fn is_under(path: &str, folder: &str) -> bool {
    let folder = folder.trim_end_matches('/');
    path.len() > folder.len() + 1
        && path.starts_with(folder)
        && path.as_bytes()[folder.len()] == b'/'
}

/// A name part with the characters Windows refuses in a name made `_`.
pub(crate) fn safe_part(part: &str) -> String {
    let safe: String = part
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                '_'
            } else {
                c
            }
        })
        .collect();
    // Windows drops a trailing dot or space from a name.
    let safe = match safe.trim_end_matches(['.', ' ']) {
        trimmed if trimmed.len() == safe.len() => safe,
        _ => format!("{safe}_"),
    };
    // A device name, with or without an extension (aux, nul.txt), would open the device.
    let (stem, rest) = safe.split_at(safe.find('.').unwrap_or(safe.len()));
    if is_device_name(stem) {
        format!("{stem}_{rest}")
    } else {
        safe
    }
}

/// CON, PRN, AUX, NUL, COM1 to COM9 and LPT1 to LPT9 (and Windows' superscript ¹²³ forms).
fn is_device_name(stem: &str) -> bool {
    let lower = stem.to_lowercase();
    if matches!(lower.as_str(), "con" | "prn" | "aux" | "nul") {
        return true;
    }
    let mut chars = lower.chars();
    let head: String = chars.by_ref().take(3).collect();
    let tail: Vec<char> = chars.collect();
    (head == "com" || head == "lpt")
        && tail.len() == 1
        && matches!(tail[0], '1'..='9' | '¹' | '²' | '³')
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY_MS: i64 = 86_400_000;

    fn entry(name: &str, dir: bool, size: u64) -> RawEntry {
        RawEntry {
            name: name.encode_utf16().collect(),
            attributes: if dir {
                files_win::FILE_ATTRIBUTE_DIRECTORY
            } else {
                0
            },
            size,
            created: 0,
            modified: 133_000_000_000_000_000,
            accessed: 0,
            file_id: 0,
            reparse_tag: 0,
        }
    }

    #[test]
    fn a_listing_is_kept_across_restarts_and_replaced_when_read_again() {
        let d = tempfile::tempdir().unwrap();
        let entries = vec![entry("docs", true, 0), entry("a b é.txt", false, 11)];
        {
            let cache = NetCache::open(d.path()).unwrap();
            assert_eq!(cache.listing("me@h:22", "/srv"), None);
            cache
                .store_listing("me@h:22", "/srv", &entries, 1_000)
                .unwrap();
        }
        // A later run reads what the last one kept.
        let cache = NetCache::open(d.path()).unwrap();
        assert_eq!(
            cache.listing("me@h:22", "/srv"),
            Some(CachedListing {
                fetched_ms: 1_000,
                entries: entries.clone()
            })
        );
        // Per server and folder.
        assert_eq!(cache.listing("me@other:22", "/srv"), None);
        cache
            .store_listing("me@h:22", "/srv", &entries[..1], 2_000)
            .unwrap();
        let again = cache.listing("me@h:22", "/srv").unwrap();
        assert_eq!((again.fetched_ms, again.entries.len()), (2_000, 1));
        assert!(d.path().join("listings.db").exists());
    }

    fn cached(cache: &NetCache, server: &str, name: &str, size: usize, used: i64) -> CachedFile {
        let local = cache.file_path(server, name);
        std::fs::create_dir_all(local.parent().unwrap()).unwrap();
        std::fs::write(&local, vec![0u8; size]).unwrap();
        let file = CachedFile {
            server: server.to_owned(),
            path: format!("/{name}"),
            local_path: local,
            size: size as u64,
            mtime: 0,
            last_used_ms: used,
        };
        cache.store_file(&file).unwrap();
        file
    }

    #[test]
    fn cleanup_respects_age_size_and_free_space() {
        let d = tempfile::tempdir().unwrap();
        let cache = NetCache::open(d.path()).unwrap();
        let now = 100 * DAY_MS;
        let old = cached(&cache, "a", "old.bin", 100, now - 40 * DAY_MS);
        let a1 = cached(&cache, "a", "a1.bin", 400, now - 3 * DAY_MS);
        let a2 = cached(&cache, "a", "a2.bin", 400, now - 2 * DAY_MS);
        let a3 = cached(&cache, "a", "a3.bin", 400, now - DAY_MS);
        let b1 = cached(&cache, "b", "b1.bin", 300, now - 5 * DAY_MS);
        assert_eq!(cache.files().len(), 5);
        assert_eq!(cache.file_state("a", "/a1.bin"), Some(a1.clone()));
        // Older than 30 days goes; server a keeps 1,000 bytes at most, oldest used first;
        // plenty of free space.
        let policy = CachePolicy {
            max_age_days: 30,
            max_size_bytes: 1_000,
            min_free_bytes: 0,
        };
        let report = cache.cleanup(&policy, now, u64::MAX);
        assert_eq!(
            report,
            CleanupReport {
                removed: 2,
                bytes: 500
            }
        );
        assert!(!old.local_path.exists() && !a1.local_path.exists());
        assert!(a2.local_path.exists() && a3.local_path.exists() && b1.local_path.exists());
        assert_eq!(cache.file_state("a", "/a1.bin"), None);
        // Short of free space: the least recently used go until enough is free.
        let tight = CachePolicy {
            max_age_days: 0,
            max_size_bytes: u64::MAX,
            min_free_bytes: 1_000,
        };
        let report = cache.cleanup(&tight, now, 400);
        // 400 free + b1 (300) + a2 (400) = 1,100: two files.
        assert_eq!(
            report,
            CleanupReport {
                removed: 2,
                bytes: 700
            }
        );
        assert!(!b1.local_path.exists() && !a2.local_path.exists());
        assert!(a3.local_path.exists());
        // max_age_days 0 keeps any age.
        let report = cache.cleanup(&tight, now + 1_000 * DAY_MS, u64::MAX);
        assert_eq!(report.removed, 0);
    }

    #[test]
    fn clearing_forgets_a_file_a_folder_or_everything() {
        let d = tempfile::tempdir().unwrap();
        let cache = NetCache::open(d.path()).unwrap();
        let one = cached(&cache, "a", "docs/one.txt", 10, 1);
        let two = cached(&cache, "a", "docs/deep/two.txt", 10, 1);
        let other = cached(&cache, "b", "x.txt", 10, 1);
        cache
            .store_listing("a", "/docs", &[entry("one.txt", false, 10)], 1)
            .unwrap();
        cache
            .store_listing("a", "/docs/deep", &[entry("two.txt", false, 10)], 1)
            .unwrap();
        // The folder alone: its listing and the files directly in it.
        let report = cache.clear("a", "/docs", false).unwrap();
        assert_eq!(report.removed, 1);
        assert!(!one.local_path.exists() && two.local_path.exists());
        assert_eq!(cache.listing("a", "/docs"), None);
        assert!(cache.listing("a", "/docs/deep").is_some());
        // With what is under it.
        cache.clear("a", "/docs", true).unwrap();
        assert!(!two.local_path.exists());
        assert_eq!(cache.listing("a", "/docs/deep"), None);
        // Everything.
        cache.clear("", "", true).unwrap();
        assert!(!other.local_path.exists());
        assert!(cache.files().is_empty());
    }

    #[test]
    fn a_cached_copy_keeps_off_names_windows_refuses() {
        let d = tempfile::tempdir().unwrap();
        let cache = NetCache::open(d.path()).unwrap();
        let path = cache.file_path("me@h:22", "/srv/a:b?.txt");
        let shown = path.strip_prefix(d.path()).unwrap().display().to_string();
        assert!(!shown.contains(':') && !shown.contains('?'), "{shown}");
        assert!(shown.starts_with(r"remote\me@h_22\srv\"), "{shown}");
    }

    #[test]
    fn reserved_windows_names_become_plain_files() {
        // A remote "aux" folder (LaTeX projects have them) and a file named "nul" must
        // land in real files, never in the AUX or NUL device.
        for (name, safe) in [
            ("aux", "aux_"),
            ("NUL", "NUL_"),
            ("con.txt", "con_.txt"),
            ("Com1.log", "Com1_.log"),
            ("lpt9", "lpt9_"),
            ("prn.tar.gz", "prn_.tar.gz"),
            ("auxiliary", "auxiliary"),
            ("com10", "com10"),
            ("nul.", "nul_._"),
        ] {
            assert_eq!(safe_part(name), safe, "{name}");
        }
    }
}

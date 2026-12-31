//! `hashes.db` (DESIGN 8.5): known checksums, kept to check files again later (FR-9).
//! Not a cache: it lives in the data folder, and a value differing for a file whose size
//! and date didn't change means the file changed on its own.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use rusqlite::{OptionalExtension, params};

use crate::checksums::{Algo, Hashes};

/// A checksum known for a path, with the size and date the file had then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub size: u64,
    pub modified_ms: i64,
    pub value: String,
}

pub struct HashStore {
    conn: Mutex<rusqlite::Connection>,
}

impl HashStore {
    pub fn open(file: &Path) -> rusqlite::Result<HashStore> {
        if let Some(dir) = file.parent() {
            // Open reports a folder that can't be made.
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = rusqlite::Connection::open(file)?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        // In the data folder, which stays under 5 MB (NFR-16): the WAL is checkpointed at
        // about a megabyte and cut back to one.
        conn.query_row("PRAGMA journal_size_limit = 1048576", [], |_| Ok(()))?;
        conn.query_row("PRAGMA wal_autocheckpoint = 256", [], |_| Ok(()))?;
        conn.execute_batch(
            "PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS hashes (
                 path TEXT NOT NULL,
                 size INTEGER NOT NULL,
                 mtime INTEGER NOT NULL,
                 algo TEXT NOT NULL,
                 value TEXT NOT NULL,
                 checked_at INTEGER NOT NULL,
                 PRIMARY KEY (path, algo)
             );",
        )?;
        Ok(HashStore {
            conn: Mutex::new(conn),
        })
    }

    /// The value known for `path`, when the file still has that size and date.
    pub fn get(&self, path: &str, algo: Algo, size: u64, modified_ms: i64) -> Option<String> {
        self.known(path, algo)
            .filter(|known| known.size == size && known.modified_ms == modified_ms)
            .map(|known| known.value)
    }

    /// The value known for `path`, whatever size and date it had.
    pub fn known(&self, path: &str, algo: Algo) -> Option<Known> {
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        conn.query_row(
            "SELECT size, mtime, value FROM hashes WHERE path = ?1 AND algo = ?2",
            params![path, algo.id()],
            |row| {
                Ok(Known {
                    size: u64::try_from(row.get::<_, i64>(0)?).unwrap_or(0),
                    modified_ms: row.get(1)?,
                    value: row.get(2)?,
                })
            },
        )
        .optional()
        .ok()
        .flatten()
    }

    /// Every value known for a file directly in `folder`, by file name.
    pub fn known_in(&self, folder: &str, algo: Algo) -> HashMap<String, Known> {
        let prefix = if folder.ends_with('\\') {
            folder.to_owned()
        } else {
            format!("{folder}\\")
        };
        // Every path starting with `prefix`: '\' sorts just before ']'.
        let end = format!("{}]", &prefix[..prefix.len() - 1]);
        let conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let Ok(mut query) = conn.prepare(
            "SELECT path, size, mtime, value FROM hashes
             WHERE algo = ?1 AND path >= ?2 AND path < ?3",
        ) else {
            return HashMap::new();
        };
        let rows = query.query_map(params![algo.id(), prefix, end], |row| {
            Ok((
                row.get::<_, String>(0)?,
                Known {
                    size: u64::try_from(row.get::<_, i64>(1)?).unwrap_or(0),
                    modified_ms: row.get(2)?,
                    value: row.get(3)?,
                },
            ))
        });
        let Ok(rows) = rows else {
            return HashMap::new();
        };
        rows.flatten()
            .filter_map(|(path, known)| {
                let name = path.strip_prefix(&prefix)?;
                // Files of folders inside it aren't its own.
                (!name.contains('\\')).then(|| (name.to_owned(), known))
            })
            .collect()
    }

    /// Keeps a file's checksums, at `now_ms`, in place of any it had.
    pub fn put(&self, path: &str, hashes: &Hashes, now_ms: i64) -> rusqlite::Result<()> {
        let mut conn = self.conn.lock().unwrap_or_else(PoisonError::into_inner);
        let tx = conn.transaction()?;
        let size = i64::try_from(hashes.size).unwrap_or(i64::MAX);
        for (algo, value) in &hashes.values {
            tx.execute(
                "INSERT OR REPLACE INTO hashes (path, size, mtime, algo, value, checked_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![path, size, hashes.modified_ms, algo.id(), value, now_ms],
            )?;
        }
        tx.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hashes(size: u64, modified_ms: i64, value: &str) -> Hashes {
        Hashes {
            size,
            modified_ms,
            values: vec![(Algo::Sha256, value.into()), (Algo::Md5, "m".into())],
        }
    }

    #[test]
    fn a_value_is_given_back_only_for_the_size_and_date_it_was_read_at() {
        let dir = tempfile::tempdir().unwrap();
        let store = HashStore::open(&dir.path().join("hashes.db")).unwrap();
        store.put(r"C:\a.iso", &hashes(10, 20, "abc"), 1).unwrap();
        assert_eq!(
            store.get(r"C:\a.iso", Algo::Sha256, 10, 20).as_deref(),
            Some("abc")
        );
        assert_eq!(
            store.get(r"C:\a.iso", Algo::Md5, 10, 20).as_deref(),
            Some("m")
        );
        assert_eq!(store.get(r"C:\a.iso", Algo::Sha256, 11, 20), None, "grew");
        assert_eq!(
            store.get(r"C:\a.iso", Algo::Sha256, 10, 21),
            None,
            "touched"
        );
        assert_eq!(
            store.get(r"C:\a.iso", Algo::Crc32, 10, 20),
            None,
            "never read"
        );
        // What was known stays known for checking again.
        assert_eq!(
            store.known(r"C:\a.iso", Algo::Sha256),
            Some(Known {
                size: 10,
                modified_ms: 20,
                value: "abc".into()
            })
        );
        // And outlives the store.
        drop(store);
        let again = HashStore::open(&dir.path().join("hashes.db")).unwrap();
        assert_eq!(
            again.get(r"C:\a.iso", Algo::Sha256, 10, 20).as_deref(),
            Some("abc")
        );
        // A newer read replaces it.
        again.put(r"C:\a.iso", &hashes(12, 30, "def"), 2).unwrap();
        assert_eq!(
            again.get(r"C:\a.iso", Algo::Sha256, 12, 30).as_deref(),
            Some("def")
        );
        assert_eq!(again.get(r"C:\a.iso", Algo::Sha256, 10, 20), None);
    }

    #[test]
    fn a_folders_values_come_in_one_read() {
        let dir = tempfile::tempdir().unwrap();
        let store = HashStore::open(&dir.path().join("hashes.db")).unwrap();
        store.put(r"C:\pics\a.jpg", &hashes(1, 1, "a"), 1).unwrap();
        store.put(r"C:\pics\b.jpg", &hashes(2, 2, "b"), 1).unwrap();
        store
            .put(r"C:\pics\deeper\c.jpg", &hashes(3, 3, "c"), 1)
            .unwrap();
        store
            .put(r"C:\picsother\d.jpg", &hashes(4, 4, "d"), 1)
            .unwrap();
        let known = store.known_in(r"C:\pics", Algo::Sha256);
        let mut names: Vec<&str> = known.keys().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["a.jpg", "b.jpg"], "only the folder's own files");
        assert_eq!(known["b.jpg"].value, "b");
    }
}

//! The undo journal and the finished jobs (DESIGN 8.5: `journal.db`, SQLite in WAL mode):
//! an `ops` row per finished operation and an `undo` row saying how to reverse it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use files_core::{ErrorCode, IpcError};
use rusqlite::{Connection, OptionalExtension, params};

use crate::undo::UndoStep;

const DAY_MS: i64 = 86_400_000;

/// Milliseconds since 1970, as the journal keeps times.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS ops (
    id INTEGER PRIMARY KEY,
    started_at INTEGER NOT NULL,
    finished_at INTEGER NOT NULL,
    kind TEXT NOT NULL,
    state TEXT NOT NULL,
    items INTEGER NOT NULL,
    done INTEGER NOT NULL,
    skipped INTEGER NOT NULL,
    failed TEXT,
    summary TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS ops_newest ON ops (finished_at DESC);
CREATE TABLE IF NOT EXISTS undo (
    id INTEGER PRIMARY KEY,
    op_id INTEGER NOT NULL REFERENCES ops (id),
    at INTEGER NOT NULL,
    kind TEXT NOT NULL,
    payload TEXT NOT NULL,
    undone INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS undo_newest ON undo (at DESC) WHERE undone = 0;
CREATE TABLE IF NOT EXISTS copying (
    id INTEGER PRIMARY KEY,
    target TEXT NOT NULL,
    started_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sync_pairs (
    a TEXT NOT NULL,
    b TEXT NOT NULL,
    synced_at INTEGER NOT NULL,
    PRIMARY KEY (a, b)
);
";

/// One finished operation, as the Finished jobs dialog (`ops.finished`) lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpRecord {
    pub kind: String,
    pub state: String,
    pub started_ms: i64,
    pub finished_ms: i64,
    pub items: u64,
    pub done: u64,
    pub skipped: u64,
    /// The failure's words, for a job that failed.
    pub failed: Option<String>,
    pub summary: String,
}

/// The newest finished jobs the Finished jobs dialog lists; older ones are kept only
/// while they hold a step that can still be undone.
pub const FINISHED_KEPT: u32 = 200;

pub struct Journal {
    db: Mutex<Connection>,
    /// The steps whose undo runs now. Kept in memory only: no undo outlives the run.
    undoing: Mutex<HashSet<i64>>,
}

impl Journal {
    pub fn open(path: &Path) -> Result<Self, IpcError> {
        let db = Connection::open(path).map_err(db_error)?;
        // WAL lets the Finished jobs dialog read while a job writes (DESIGN 8.5).
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
            .map_err(db_error)?;
        // The data folder stays under 5 MB (NFR-16): the WAL is checkpointed at about a
        // megabyte and cut back to one, instead of keeping its high-water mark.
        db.query_row("PRAGMA journal_size_limit = 1048576", [], |_| Ok(()))
            .map_err(db_error)?;
        db.query_row("PRAGMA wal_autocheckpoint = 256", [], |_| Ok(()))
            .map_err(db_error)?;
        Self::with(db)
    }

    /// A journal for this run only, for when journal.db can't be opened: undo still works
    /// until Files closes.
    pub fn in_memory() -> Result<Self, IpcError> {
        Self::with(Connection::open_in_memory().map_err(db_error)?)
    }

    fn with(db: Connection) -> Result<Self, IpcError> {
        db.execute_batch(SCHEMA).map_err(db_error)?;
        Ok(Self {
            db: Mutex::new(db),
            undoing: Mutex::new(HashSet::new()),
        })
    }

    fn lock(&self) -> MutexGuard<'_, Connection> {
        self.db.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Records a finished operation and the steps that reverse it, together or not at all.
    pub fn record(&self, op: &OpRecord, steps: &[UndoStep]) -> Result<(), IpcError> {
        let mut db = self.lock();
        let tx = db.transaction().map_err(db_error)?;
        tx.execute(
            "INSERT INTO ops (started_at, finished_at, kind, state, items, done, skipped, failed, summary)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![
                op.started_ms,
                op.finished_ms,
                op.kind,
                op.state,
                count(op.items),
                count(op.done),
                count(op.skipped),
                op.failed,
                op.summary
            ],
        )
        .map_err(db_error)?;
        let op_id = tx.last_insert_rowid();
        for step in steps {
            // In the form people read: jobs work in `\\?\` form, and undo goes back to it.
            let step = step.with_paths(files_win::plain);
            let payload = serde_json::to_string(&step).map_err(|e| {
                IpcError::new(ErrorCode::Internal, "Something unexpected went wrong.")
                    .with_detail(e.to_string())
            })?;
            tx.execute(
                "INSERT INTO undo (op_id, at, kind, payload) VALUES (?1, ?2, ?3, ?4)",
                params![op_id, op.finished_ms, step.kind_name(), payload],
            )
            .map_err(db_error)?;
        }
        tx.commit().map_err(db_error)
    }

    /// The newest step not undone yet, which Ctrl+Z takes.
    pub fn newest_undoable(&self) -> Result<Option<(i64, UndoStep)>, IpcError> {
        self.newest(None)
    }

    /// A copy into `target` starts: kept until it ends, so a copy Files never finished
    /// (it was killed) leaves its target known to the next start. Its token.
    pub fn begin_copy(&self, target: &Path) -> Result<i64, IpcError> {
        let db = self.lock();
        db.execute(
            "INSERT INTO copying (target, started_at) VALUES (?1, ?2)",
            rusqlite::params![target.to_string_lossy(), now_ms()],
        )
        .map_err(db_error)?;
        Ok(db.last_insert_rowid())
    }

    /// The copy `token` names ended, however it ended.
    pub fn end_copy(&self, token: i64) -> Result<(), IpcError> {
        self.lock()
            .execute("DELETE FROM copying WHERE id = ?1", [token])
            .map_err(db_error)?;
        Ok(())
    }

    /// Where copies that never ended were going, oldest first.
    pub fn copies_left(&self) -> Result<Vec<PathBuf>, IpcError> {
        let db = self.lock();
        let mut query = db
            .prepare("SELECT target FROM copying GROUP BY target ORDER BY MIN(id)")
            .map_err(db_error)?;
        let targets = query
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(db_error)?;
        targets
            .map(|t| t.map(PathBuf::from).map_err(db_error))
            .collect()
    }

    /// Forgets the copies that never ended, once the next start has looked at them.
    pub fn forget_copies_left(&self) -> Result<(), IpcError> {
        self.lock()
            .execute("DELETE FROM copying", [])
            .map_err(db_error)?;
        Ok(())
    }

    /// The newest `limit` finished jobs, newest first, each with its id (Finished jobs).
    pub fn finished(&self, limit: u32) -> Result<Vec<(i64, OpRecord)>, IpcError> {
        let db = self.lock();
        let mut query = db
            .prepare(
                "SELECT id, kind, state, started_at, finished_at, items, done, skipped, failed, summary
                 FROM ops ORDER BY finished_at DESC, id DESC LIMIT ?1",
            )
            .map_err(db_error)?;
        let rows = query
            .query_map([limit], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    OpRecord {
                        kind: row.get(1)?,
                        state: row.get(2)?,
                        started_ms: row.get(3)?,
                        finished_ms: row.get(4)?,
                        items: row.get::<_, i64>(5)?.max(0) as u64,
                        done: row.get::<_, i64>(6)?.max(0) as u64,
                        skipped: row.get::<_, i64>(7)?.max(0) as u64,
                        failed: row.get(8)?,
                        summary: row.get(9)?,
                    },
                ))
            })
            .map_err(db_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(db_error)
    }

    /// When the folders `one` and `other` were last synced, either way round; None if
    /// never.
    pub fn synced(&self, one: &Path, other: &Path) -> Result<Option<i64>, IpcError> {
        let (a, b) = pair_key(one, other);
        self.lock()
            .query_row(
                "SELECT synced_at FROM sync_pairs WHERE a = ?1 AND b = ?2",
                params![a, b],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(db_error)
    }

    /// Keeps `at_ms` as when `one` and `other` were last synced.
    pub fn set_synced(&self, one: &Path, other: &Path, at_ms: i64) -> Result<(), IpcError> {
        let (a, b) = pair_key(one, other);
        self.lock()
            .execute(
                "INSERT INTO sync_pairs (a, b, synced_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT (a, b) DO UPDATE SET synced_at = excluded.synced_at",
                params![a, b, at_ms],
            )
            .map(drop)
            .map_err(db_error)
    }

    /// The newest rename not undone yet, which "Undo rename" takes.
    pub fn newest_undoable_rename(&self) -> Result<Option<(i64, UndoStep)>, IpcError> {
        self.newest(Some("rename"))
    }

    fn newest(&self, kind: Option<&str>) -> Result<Option<(i64, UndoStep)>, IpcError> {
        let db = self.lock();
        let row = db
            .query_row(
                "SELECT id, payload FROM undo WHERE undone = 0 AND (?1 IS NULL OR kind = ?1)
                 ORDER BY at DESC, id DESC LIMIT 1",
                params![kind],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()
            .map_err(db_error)?;
        let Some((id, payload)) = row else {
            return Ok(None);
        };
        let step = serde_json::from_str(&payload).map_err(|e| {
            IpcError::new(ErrorCode::Internal, "An undo step couldn't be read.")
                .with_detail(e.to_string())
        })?;
        Ok(Some((id, step)))
    }

    /// Starts undoing step `id`; false while an undo of it already runs.
    pub fn claim_undo(&self, id: i64) -> bool {
        self.undoing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id)
    }

    /// The undo of step `id` ended, finished or not.
    pub fn release_undo(&self, id: i64) {
        self.undoing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }

    pub fn mark_undone(&self, id: i64) -> Result<(), IpcError> {
        self.lock()
            .execute("UPDATE undo SET undone = 1 WHERE id = ?1", params![id])
            .map(drop)
            .map_err(db_error)
    }

    /// Forgets undo steps older than `keep_days`, then all but the newest `max_ops`
    /// (DESIGN 8.2: `undo.keep_days`, `undo.max_ops`), and the finished jobs beyond
    /// `FINISHED_KEPT` that hold no step left.
    pub fn prune(&self, keep_days: u32, max_ops: u32, now_ms: i64) -> Result<(), IpcError> {
        let db = self.lock();
        let cutoff = now_ms - i64::from(keep_days) * DAY_MS;
        db.execute("DELETE FROM undo WHERE at < ?1", params![cutoff])
            .map_err(db_error)?;
        db.execute(
            "DELETE FROM undo WHERE id NOT IN (SELECT id FROM undo ORDER BY at DESC, id DESC LIMIT ?1)",
            params![max_ops],
        )
        .map_err(db_error)?;
        // Jobs Finished jobs no longer lists, with nothing left to undo: the data folder
        // stays under 5 MB (NFR-16).
        db.execute(
            "DELETE FROM ops WHERE id NOT IN (SELECT op_id FROM undo)
             AND id NOT IN (SELECT id FROM ops ORDER BY finished_at DESC, id DESC LIMIT ?1)",
            params![FINISHED_KEPT],
        )
        .map_err(db_error)?;
        // SQLite keeps a file at its largest size; once a quarter of it is free, it gives
        // the space back.
        let free: i64 = db
            .query_row("PRAGMA freelist_count", [], |r| r.get(0))
            .map_err(db_error)?;
        let pages: i64 = db
            .query_row("PRAGMA page_count", [], |r| r.get(0))
            .map_err(db_error)?;
        if free * 4 > pages {
            db.execute_batch("VACUUM").map_err(db_error)?;
        }
        Ok(())
    }
}

/// Two folders as one pair, whichever is named first: as Windows compares names (ignoring
/// case) and without a trailing backslash.
fn pair_key(one: &Path, other: &Path) -> (String, String) {
    let key = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let (x, y) = (key(one), key(other));
    if x <= y { (x, y) } else { (y, x) }
}

/// SQLite keeps integers signed; no count of items comes near the limit.
fn count(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn db_error(e: rusqlite::Error) -> IpcError {
    IpcError::new(ErrorCode::Internal, "The undo journal couldn't be used.")
        .with_detail(e.to_string())
}

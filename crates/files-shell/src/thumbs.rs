//! Thumbnails (DESIGN D-18, 8.5): the shell's, made on worker threads that a hung
//! provider can't freeze, and kept in `cache\thumbs.db` up to `thumbs.max_cache_gib`.

use std::cmp::Ordering as Order;
use std::collections::{BinaryHeap, HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::{Connection, OptionalExtension, params};

pub use files_win::PictureFormat as ThumbFormat;

/// How long one thumbnail may take; past it the row keeps its plain icon.
pub const THUMB_TIMEOUT: Duration = Duration::from_secs(2);

/// How long an idle COM thread waits for a job before it handles its messages again.
const PUMP_EVERY: Duration = Duration::from_millis(100);

/// How many of the latest thumbnails the Diagnostics page's timings cover.
const TIMINGS_KEPT: usize = 100;

/// How many files without a thumbnail are remembered before the list starts again.
const MISSES_KEPT: usize = 50_000;

/// A file that timed out is tried again after this many timeouts' time (a minute at 2 s):
/// a disk spinning up or a first video extraction is slow once, not forever.
const TIMEOUT_RETRY_FACTOR: u32 = 30;

/// An encoded thumbnail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thumb {
    pub bytes: Vec<u8>,
    pub format: ThumbFormat,
    pub width: u32,
    pub height: u32,
}

impl Thumb {
    /// The Content-Type it's served with.
    pub fn mime(&self) -> &'static str {
        match self.format {
            ThumbFormat::Png => "image/png",
            ThumbFormat::Jpeg => "image/jpeg",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ThumbError {
    /// The shell has only an icon for it.
    #[error("There's no thumbnail for it.")]
    None,
    #[error("The thumbnail took too long.")]
    Timeout,
    #[error("{0}")]
    Failed(String),
}

/// What makes thumbnails: the shell in Files, a stand-in in tests.
pub trait ThumbSource: Send + Sync + 'static {
    fn make(&self, path: &Path, px: u32) -> Result<Thumb, ThumbError>;
}

/// The Windows shell's thumbnails.
pub struct ShellThumbs;

impl ThumbSource for ShellThumbs {
    fn make(&self, path: &Path, px: u32) -> Result<Thumb, ThumbError> {
        let shell = match files_win::shell_thumbnail(path, px) {
            Ok(made) => Ok(Thumb {
                bytes: made.bytes,
                format: made.format,
                width: made.width,
                height: made.height,
            }),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err(ThumbError::None),
            Err(e) => Err(ThumbError::Failed(e.to_string())),
        };
        or_pdf_page(path, px, shell)
    }
}

/// The shell's answer; or, for a PDF it has only an icon for (no PDF thumbnailer is
/// installed, as on a PC with no PDF program), its first page drawn by Windows.Data.Pdf
/// (DESIGN D-19). A PDF that needs its password keeps the icon.
fn or_pdf_page(
    path: &Path,
    px: u32,
    shell: Result<Thumb, ThumbError>,
) -> Result<Thumb, ThumbError> {
    let is_pdf = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"));
    if !is_pdf || shell != Err(ThumbError::None) {
        return shell;
    }
    match files_win::pdf_page_png(path, 0, px) {
        Ok(page) => Ok(Thumb {
            bytes: page.bytes,
            format: ThumbFormat::Png,
            width: page.width,
            height: page.height,
        }),
        Err(files_win::PdfError::Locked) => Err(ThumbError::None),
        Err(files_win::PdfError::Unreadable(why)) => Err(ThumbError::Failed(why)),
    }
}

/// A thumbnail's name in the cache: BLAKE3 of the path, size, modified time, file id and
/// pixel size, so a changed file never gets the old picture (DESIGN 8.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThumbKey([u8; 32]);

impl ThumbKey {
    pub fn new(path: &Path, size: u64, modified_ms: i64, file_id: u128, px: u32) -> ThumbKey {
        let mut hasher = blake3::Hasher::new();
        hasher.update(path.as_os_str().as_encoded_bytes());
        // Ends the path, which never holds a NUL, so no other field reads as part of it.
        hasher.update(&[0]);
        hasher.update(&size.to_le_bytes());
        hasher.update(&modified_ms.to_le_bytes());
        hasher.update(&file_id.to_le_bytes());
        hasher.update(&px.to_le_bytes());
        ThumbKey(*hasher.finalize().as_bytes())
    }
}

/// `cache\thumbs.db`: thumbnails by key, the least recently used dropped past the cap.
/// A cache that fails is only slower: errors are kept for the Diagnostics page.
pub struct ThumbCache {
    db: Mutex<CacheDb>,
}

struct CacheDb {
    conn: Connection,
    cap: u64,
    /// Bytes of picture data held, kept as rows come and go.
    bytes: u64,
    /// Rises with every use; `last_used` holds it, so the oldest use is the lowest.
    clock: i64,
    problem: Option<String>,
}

impl ThumbCache {
    pub fn open(file: &Path, cap_bytes: u64) -> rusqlite::Result<ThumbCache> {
        if let Some(dir) = file.parent() {
            // Open reports a folder that can't be made.
            let _ = std::fs::create_dir_all(dir);
        }
        let conn = Connection::open(file)?;
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        conn.execute_batch(
            "PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS thumbs (
                 key BLOB PRIMARY KEY,
                 format TEXT NOT NULL,
                 w INTEGER NOT NULL,
                 h INTEGER NOT NULL,
                 data BLOB NOT NULL,
                 last_used INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS thumbs_last_used ON thumbs (last_used);",
        )?;
        let (bytes, clock): (i64, i64) = conn.query_row(
            "SELECT COALESCE(SUM(length(data)), 0), COALESCE(MAX(last_used), 0) FROM thumbs",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        let mut db = CacheDb {
            conn,
            cap: cap_bytes,
            bytes: u64::try_from(bytes).unwrap_or(0),
            clock,
            problem: None,
        };
        // A lower cap than last time takes effect at once.
        db.evict();
        Ok(ThumbCache { db: Mutex::new(db) })
    }

    pub fn get(&self, key: &ThumbKey) -> Option<Thumb> {
        let mut db = lock(&self.db);
        let found = db
            .conn
            .query_row(
                "SELECT format, w, h, data FROM thumbs WHERE key = ?1",
                [&key.0[..]],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, u32>(1)?,
                        row.get::<_, u32>(2)?,
                        row.get::<_, Vec<u8>>(3)?,
                    ))
                },
            )
            .optional();
        let (format, width, height, bytes) = match found {
            Ok(Some(row)) => row,
            Ok(None) => return None,
            Err(e) => {
                db.problem = Some(e.to_string());
                return None;
            }
        };
        db.clock += 1;
        let clock = db.clock;
        if let Err(e) = db.conn.execute(
            "UPDATE thumbs SET last_used = ?1 WHERE key = ?2",
            params![clock, &key.0[..]],
        ) {
            db.problem = Some(e.to_string());
        }
        let format = match format.as_str() {
            "png" => ThumbFormat::Png,
            "jpeg" => ThumbFormat::Jpeg,
            _ => return None,
        };
        Some(Thumb {
            bytes,
            format,
            width,
            height,
        })
    }

    pub fn put(&self, key: &ThumbKey, thumb: &Thumb) {
        let mut db = lock(&self.db);
        let len = thumb.bytes.len() as u64;
        if len > db.cap {
            return;
        }
        db.clock += 1;
        let clock = db.clock;
        let format = match thumb.format {
            ThumbFormat::Png => "png",
            ThumbFormat::Jpeg => "jpeg",
        };
        // A row this replaces gives its bytes back.
        let replaced: Option<i64> = db
            .conn
            .query_row(
                "SELECT length(data) FROM thumbs WHERE key = ?1",
                [&key.0[..]],
                |row| row.get(0),
            )
            .optional()
            .unwrap_or(None);
        let stored = db.conn.execute(
            "INSERT OR REPLACE INTO thumbs (key, format, w, h, data, last_used)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                &key.0[..],
                format,
                thumb.width,
                thumb.height,
                &thumb.bytes,
                clock
            ],
        );
        match stored {
            Ok(_) => {
                let freed = replaced.map_or(0, |n| u64::try_from(n).unwrap_or(0));
                db.bytes = db.bytes.saturating_sub(freed) + len;
                db.evict();
            }
            Err(e) => db.problem = Some(e.to_string()),
        }
    }

    /// The bytes of picture data held.
    pub fn bytes(&self) -> u64 {
        lock(&self.db).bytes
    }

    /// The latest error from the database, if any.
    pub fn problem(&self) -> Option<String> {
        lock(&self.db).problem.clone()
    }
}

impl CacheDb {
    /// Drops the least recently used thumbnails until the rest fit the cap.
    fn evict(&mut self) {
        while self.bytes > self.cap {
            let oldest: rusqlite::Result<Option<(Vec<u8>, i64)>> = self
                .conn
                .query_row(
                    "SELECT key, length(data) FROM thumbs ORDER BY last_used LIMIT 1",
                    [],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .optional();
            let (key, len) = match oldest {
                Ok(Some(row)) => row,
                // Nothing left: the count was off.
                Ok(None) => {
                    self.bytes = 0;
                    return;
                }
                Err(e) => {
                    self.problem = Some(e.to_string());
                    return;
                }
            };
            if let Err(e) = self
                .conn
                .execute("DELETE FROM thumbs WHERE key = ?1", [&key])
            {
                self.problem = Some(e.to_string());
                return;
            }
            self.bytes = self.bytes.saturating_sub(u64::try_from(len).unwrap_or(0));
        }
    }
}

/// One thumbnail wanted for a row.
pub struct ThumbRequest {
    pub path: PathBuf,
    pub key: ThumbKey,
    pub px: u32,
    /// The row is on screen: it goes ahead of rows scrolled past.
    pub visible: bool,
}

/// For the Diagnostics page (DESIGN 13): queue depth and how long thumbnails took.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThumbStats {
    pub queued: u32,
    pub made: u32,
    pub timed_out: u32,
    /// Asking to answered, over the latest thumbnails made.
    pub median_ms: u32,
    pub p95_ms: u32,
    /// The cache's latest error, if any.
    pub problem: Option<String>,
}

type Done = Box<dyn FnOnce(Result<Thumb, ThumbError>) + Send>;

struct Job {
    visible: bool,
    /// Rises with every request: among equals, the newest goes first, as the rows asked
    /// for last are the ones just scrolled to.
    seq: u64,
    path: PathBuf,
    key: ThumbKey,
    px: u32,
    asked: Instant,
    done: Done,
}

impl PartialEq for Job {
    fn eq(&self, other: &Job) -> bool {
        self.seq == other.seq
    }
}

impl Eq for Job {}

impl PartialOrd for Job {
    fn partial_cmp(&self, other: &Job) -> Option<Order> {
        Some(self.cmp(other))
    }
}

impl Ord for Job {
    fn cmp(&self, other: &Job) -> Order {
        (self.visible, self.seq).cmp(&(other.visible, other.seq))
    }
}

// SIMPLIFICATION: the queue has no cap. Scrolling past 100,000 pictures queues 100,000
// small jobs that are all made in the end (filling the cache); visible-first and
// newest-first keep the screen's rows ahead. Upgrade: drop jobs for listings closed.
#[derive(Default)]
struct Queue {
    jobs: BinaryHeap<Job>,
    seq: u64,
    closed: bool,
}

#[derive(Default)]
struct Tally {
    made: u32,
    timed_out: u32,
    recent_ms: VecDeque<u32>,
}

struct Shared {
    queue: Mutex<Queue>,
    ready: Condvar,
    cache: Option<ThumbCache>,
    source: Arc<dyn ThumbSource>,
    timeout: Duration,
    tally: Mutex<Tally>,
    /// Files the shell had no thumbnail for, or hung on (and when): answered at once next
    /// time, so scrolling back never ties up a thread again. The key changes with the
    /// file; a hang is tried again after `TIMEOUT_RETRY_FACTOR` timeouts.
    misses: Mutex<HashMap<ThumbKey, (ThumbError, Instant)>>,
}

/// Thumbnails for every pane: cached ones at once, others made on worker threads.
pub struct Thumbnails {
    shared: Arc<Shared>,
}

impl Thumbnails {
    pub fn new(
        source: Arc<dyn ThumbSource>,
        cache: Option<ThumbCache>,
        workers: usize,
        timeout: Duration,
    ) -> Thumbnails {
        let shared = Arc::new(Shared {
            queue: Mutex::new(Queue::default()),
            ready: Condvar::new(),
            cache,
            source,
            timeout,
            tally: Mutex::new(Tally::default()),
            misses: Mutex::new(HashMap::new()),
        });
        for _ in 0..workers.max(1) {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("thumbs".into())
                .spawn(move || work(&shared))
                .expect("Windows couldn't start a thread for thumbnails");
        }
        Thumbnails { shared }
    }

    /// Answers `done` once, from the cache or a worker. It may read the cache before it
    /// returns, so call it off the window's thread.
    pub fn request(
        &self,
        request: ThumbRequest,
        done: impl FnOnce(Result<Thumb, ThumbError>) + Send + 'static,
    ) {
        let retry_after = self.shared.timeout * TIMEOUT_RETRY_FACTOR;
        let missed = {
            let mut misses = lock(&self.shared.misses);
            match misses.get(&request.key) {
                Some((ThumbError::Timeout, at)) if at.elapsed() >= retry_after => {
                    misses.remove(&request.key);
                    None
                }
                Some((miss, _)) => Some(miss.clone()),
                None => None,
            }
        };
        if let Some(miss) = missed {
            done(Err(miss));
            return;
        }
        if let Some(hit) = self.shared.cache.as_ref().and_then(|c| c.get(&request.key)) {
            done(Ok(hit));
            return;
        }
        let mut queue = lock(&self.shared.queue);
        if queue.closed {
            drop(queue);
            done(Err(ThumbError::Failed("Files is closing.".into())));
            return;
        }
        queue.seq += 1;
        let seq = queue.seq;
        queue.jobs.push(Job {
            visible: request.visible,
            seq,
            path: request.path,
            key: request.key,
            px: request.px,
            asked: Instant::now(),
            done: Box::new(done),
        });
        drop(queue);
        self.shared.ready.notify_one();
    }

    pub fn stats(&self) -> ThumbStats {
        let queued = u32::try_from(lock(&self.shared.queue).jobs.len()).unwrap_or(u32::MAX);
        let tally = lock(&self.shared.tally);
        let mut sorted: Vec<u32> = tally.recent_ms.iter().copied().collect();
        sorted.sort_unstable();
        let at = |percent: usize| {
            let rank = (sorted.len() * percent).div_ceil(100);
            sorted.get(rank.saturating_sub(1)).copied().unwrap_or(0)
        };
        ThumbStats {
            queued,
            made: tally.made,
            timed_out: tally.timed_out,
            median_ms: at(50),
            p95_ms: at(95),
            problem: self.shared.cache.as_ref().and_then(ThumbCache::problem),
        }
    }
}

impl Drop for Thumbnails {
    fn drop(&mut self) {
        let waiting = {
            let mut queue = lock(&self.shared.queue);
            queue.closed = true;
            std::mem::take(&mut queue.jobs)
        };
        self.shared.ready.notify_all();
        for job in waiting {
            (job.done)(Err(ThumbError::Failed("Files is closing.".into())));
        }
    }
}

/// A worker: takes the next job, has its COM thread make it, and answers.
fn work(shared: &Shared) {
    let mut runner = Runner::start(shared.source.clone());
    while let Some(job) = next_job(shared) {
        let answer = match runner.make(&job.path, job.px, shared.timeout) {
            Some(answer) => answer,
            None => {
                // Hung: the row keeps its icon, and a fresh thread takes the next job
                // while the stuck one ends whenever its call returns.
                runner = Runner::start(shared.source.clone());
                Err(ThumbError::Timeout)
            }
        };
        match &answer {
            Ok(thumb) => {
                if let Some(cache) = &shared.cache {
                    cache.put(&job.key, thumb);
                }
            }
            Err(miss @ (ThumbError::None | ThumbError::Timeout)) => {
                let mut misses = lock(&shared.misses);
                if misses.len() >= MISSES_KEPT {
                    misses.clear();
                }
                misses.insert(job.key, (miss.clone(), Instant::now()));
            }
            Err(ThumbError::Failed(_)) => {}
        }
        record(shared, &answer, job.asked.elapsed());
        (job.done)(answer);
    }
}

fn next_job(shared: &Shared) -> Option<Job> {
    let mut queue = lock(&shared.queue);
    loop {
        if queue.closed {
            return None;
        }
        if let Some(job) = queue.jobs.pop() {
            return Some(job);
        }
        queue = shared
            .ready
            .wait(queue)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

fn record(shared: &Shared, answer: &Result<Thumb, ThumbError>, took: Duration) {
    let mut tally = lock(&shared.tally);
    match answer {
        Ok(_) => {
            tally.made += 1;
            if tally.recent_ms.len() == TIMINGS_KEPT {
                tally.recent_ms.pop_front();
            }
            let ms = u32::try_from(took.as_millis()).unwrap_or(u32::MAX);
            tally.recent_ms.push_back(ms);
        }
        Err(ThumbError::Timeout) => tally.timed_out += 1,
        Err(_) => {}
    }
}

/// One worker's COM thread. A thumbnail that hangs keeps its thread; the worker starts
/// another and leaves the stuck one to end once its call returns.
struct Runner {
    jobs: mpsc::Sender<(PathBuf, u32)>,
    answers: mpsc::Receiver<Result<Thumb, ThumbError>>,
}

impl Runner {
    fn start(source: Arc<dyn ThumbSource>) -> Runner {
        let (jobs, inbox) = mpsc::channel::<(PathBuf, u32)>();
        let (outbox, answers) = mpsc::channel();
        std::thread::Builder::new()
            .name("thumbs-com".into())
            .spawn(move || {
                let _com = files_win::ComApartment::enter();
                loop {
                    files_win::pump_messages();
                    match inbox.recv_timeout(PUMP_EVERY) {
                        Ok((path, px)) => {
                            let answer = catch_unwind(AssertUnwindSafe(|| source.make(&path, px)))
                                .unwrap_or_else(|_| {
                                    Err(ThumbError::Failed("The thumbnail maker failed.".into()))
                                });
                            // Gone: the worker gave up on this thread.
                            if outbox.send(answer).is_err() {
                                return;
                            }
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => return,
                    }
                }
            })
            .expect("Windows couldn't start a thread for thumbnails");
        Runner { jobs, answers }
    }

    /// The answer, or None when it took longer than `timeout`.
    fn make(&self, path: &Path, px: u32, timeout: Duration) -> Option<Result<Thumb, ThumbError>> {
        self.jobs.send((path.to_owned(), px)).ok()?;
        self.answers.recv_timeout(timeout).ok()
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc;
    use std::sync::{Mutex, PoisonError};
    use std::time::Instant;

    use super::*;

    fn thumb(len: usize) -> Thumb {
        Thumb {
            bytes: vec![7; len],
            format: ThumbFormat::Png,
            width: 4,
            height: 4,
        }
    }

    fn key(n: u64) -> ThumbKey {
        ThumbKey::new(Path::new(r"C:\pictures\one.png"), n, 0, 0, 256)
    }

    /// files-win's one-page US Letter PDF fixture, upright.
    const LETTER: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../files-win/tests/fixtures/letter.pdf"
    ));

    #[test]
    fn a_pdf_the_shell_has_no_thumbnail_for_gets_its_first_page() {
        let _com = files_win::ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let pdf = dir.path().join("manual.PDF");
        std::fs::write(&pdf, LETTER).unwrap();
        let made = or_pdf_page(&pdf, 96, Err(ThumbError::None)).unwrap();
        assert_eq!(made.format, ThumbFormat::Png);
        assert_eq!(made.height, 96);
        assert_eq!(&made.bytes[..4], b"\x89PNG");
        // The shell's own thumbnail stays, and other kinds keep their icon.
        assert_eq!(or_pdf_page(&pdf, 96, Ok(thumb(3))), Ok(thumb(3)));
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, "hello").unwrap();
        assert_eq!(
            or_pdf_page(&text, 96, Err(ThumbError::None)),
            Err(ThumbError::None)
        );
    }

    #[test]
    fn encrypted_pdf_thumbnail_falls_back_to_icon() {
        let _com = files_win::ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked.pdf");
        std::fs::write(
            &locked,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../files-win/tests/fixtures/locked.pdf"
            )),
        )
        .unwrap();
        assert_eq!(
            or_pdf_page(&locked, 96, Err(ThumbError::None)),
            Err(ThumbError::None)
        );
    }

    fn request(path: &str, visible: bool) -> ThumbRequest {
        let path = PathBuf::from(path);
        ThumbRequest {
            key: ThumbKey::new(&path, 1, 2, 3, 256),
            path,
            px: 256,
            visible,
        }
    }

    fn ask(thumbs: &Thumbnails, request: ThumbRequest) -> Result<Thumb, ThumbError> {
        let (tx, rx) = mpsc::channel();
        thumbs.request(request, move |answer| {
            let _ = tx.send(answer);
        });
        rx.recv_timeout(Duration::from_secs(10))
            .expect("no answer in 10 s")
    }

    /// A 24-bit bitmap as CF_DIB holds it, `width` x `height`, with a gradient.
    fn dib(width: u32, height: u32) -> Vec<u8> {
        let mut dib = Vec::new();
        for field in [40, width, height] {
            dib.extend_from_slice(&field.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        for field in [0u32; 6] {
            dib.extend_from_slice(&field.to_le_bytes());
        }
        let padding = (4 - (width * 3) % 4) % 4;
        for y in 0..height {
            for x in 0..width {
                dib.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 128]);
            }
            dib.extend(std::iter::repeat_n(0, padding as usize));
        }
        dib
    }

    #[test]
    fn png_gets_a_thumbnail_of_the_right_size() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("wide.png");
        let png = {
            let _com = files_win::ComApartment::enter();
            files_win::encode_picture(
                files_win::PictureBytes::Dib(&dib(600, 400)),
                files_win::PictureFormat::Png,
            )
            .unwrap()
        };
        std::fs::write(&file, png).unwrap();
        let thumbs = Thumbnails::new(Arc::new(ShellThumbs), None, 1, THUMB_TIMEOUT);
        let got = ask(&thumbs, request(file.to_str().unwrap(), true)).unwrap();
        assert_eq!(got.width, 256, "fits the longer side");
        assert!((170..=171).contains(&got.height), "{}", got.height);
        let magic: &[u8] = match got.format {
            ThumbFormat::Jpeg => &[0xFF, 0xD8, 0xFF],
            ThumbFormat::Png => b"\x89PNG",
        };
        assert!(got.bytes.starts_with(magic), "{:?}", got.format);
    }

    #[test]
    fn a_file_with_only_an_icon_has_no_thumbnail() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("notes.txt");
        std::fs::write(&file, "words").unwrap();
        let thumbs = Thumbnails::new(Arc::new(ShellThumbs), None, 1, THUMB_TIMEOUT);
        assert_eq!(
            ask(&thumbs, request(file.to_str().unwrap(), true)),
            Err(ThumbError::None)
        );
    }

    #[derive(Default)]
    struct Counting {
        made: AtomicUsize,
    }

    impl ThumbSource for Counting {
        fn make(&self, _: &Path, _: u32) -> Result<Thumb, ThumbError> {
            self.made.fetch_add(1, Ordering::SeqCst);
            Ok(thumb(100))
        }
    }

    #[test]
    fn cache_hit_skips_the_shell() {
        let dir = tempfile::tempdir().unwrap();
        let cache = ThumbCache::open(&dir.path().join("thumbs.db"), 1 << 20).unwrap();
        let source = Arc::new(Counting::default());
        let thumbs = Thumbnails::new(source.clone(), Some(cache), 2, THUMB_TIMEOUT);
        let first = ask(&thumbs, request(r"C:\pictures\one.png", true)).unwrap();
        let again = ask(&thumbs, request(r"C:\pictures\one.png", true)).unwrap();
        assert_eq!(first, again);
        assert_eq!(
            source.made.load(Ordering::SeqCst),
            1,
            "the second came from SQLite"
        );
        // And from a fresh start over the same file.
        drop(thumbs);
        let cache = ThumbCache::open(&dir.path().join("thumbs.db"), 1 << 20).unwrap();
        let thumbs = Thumbnails::new(source.clone(), Some(cache), 1, THUMB_TIMEOUT);
        assert!(ask(&thumbs, request(r"C:\pictures\one.png", true)).is_ok());
        assert_eq!(source.made.load(Ordering::SeqCst), 1);
    }

    /// Sleeps 5 s for any name ending in "hang", as a broken codec might.
    struct Hangs;

    impl ThumbSource for Hangs {
        fn make(&self, path: &Path, _: u32) -> Result<Thumb, ThumbError> {
            if path.to_string_lossy().ends_with("hang") {
                std::thread::sleep(Duration::from_secs(5));
            }
            Ok(thumb(10))
        }
    }

    #[test]
    fn hung_provider_times_out_and_falls_back() {
        let thumbs = Thumbnails::new(Arc::new(Hangs), None, 1, THUMB_TIMEOUT);
        let started = Instant::now();
        assert_eq!(
            ask(&thumbs, request(r"C:\videos\broken.hang", true)),
            Err(ThumbError::Timeout)
        );
        let took = started.elapsed();
        assert!(
            took >= Duration::from_millis(1950) && took < Duration::from_secs(3),
            "{took:?}"
        );
        // The worker goes on with a fresh thread: the next thumbnail still comes, long
        // before the hung one would have finished.
        let started = Instant::now();
        assert!(ask(&thumbs, request(r"C:\pictures\fine.png", true)).is_ok());
        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(thumbs.stats().timed_out, 1);
        // Scrolling back to it doesn't tie up a thread again.
        let started = Instant::now();
        assert_eq!(
            ask(&thumbs, request(r"C:\videos\broken.hang", true)),
            Err(ThumbError::Timeout)
        );
        assert!(started.elapsed() < Duration::from_millis(200));
    }

    /// Slow the first time it is asked, as a disk spinning up is.
    #[derive(Default)]
    struct SlowOnce {
        asked: AtomicUsize,
    }

    impl ThumbSource for SlowOnce {
        fn make(&self, _: &Path, _: u32) -> Result<Thumb, ThumbError> {
            if self.asked.fetch_add(1, Ordering::SeqCst) == 0 {
                std::thread::sleep(Duration::from_millis(400));
            }
            Ok(thumb(10))
        }
    }

    #[test]
    fn a_file_that_timed_out_is_tried_again_after_a_while() {
        let timeout = Duration::from_millis(50);
        let source = Arc::new(SlowOnce::default());
        let thumbs = Thumbnails::new(source.clone(), None, 1, timeout);
        let file = r"D:\sleeping\photo.jpg";
        assert_eq!(ask(&thumbs, request(file, true)), Err(ThumbError::Timeout));
        // At once again: the miss answers, without asking the shell.
        assert_eq!(ask(&thumbs, request(file, true)), Err(ThumbError::Timeout));
        assert_eq!(source.asked.load(Ordering::SeqCst), 1);
        // A while later (the disk has spun up): it is made after all.
        std::thread::sleep(timeout * TIMEOUT_RETRY_FACTOR + Duration::from_millis(100));
        assert!(ask(&thumbs, request(file, true)).is_ok());
    }

    #[derive(Default)]
    struct IconsOnly {
        asked: AtomicUsize,
    }

    impl ThumbSource for IconsOnly {
        fn make(&self, _: &Path, _: u32) -> Result<Thumb, ThumbError> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            Err(ThumbError::None)
        }
    }

    #[test]
    fn a_file_without_a_thumbnail_isnt_asked_again() {
        let source = Arc::new(IconsOnly::default());
        let thumbs = Thumbnails::new(source.clone(), None, 1, THUMB_TIMEOUT);
        for _ in 0..3 {
            assert_eq!(
                ask(&thumbs, request(r"C:\notes\a.txt", true)),
                Err(ThumbError::None)
            );
        }
        assert_eq!(source.asked.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn cache_evicts_oldest_past_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        // Room for three 100-byte thumbnails.
        let cache = ThumbCache::open(&dir.path().join("thumbs.db"), 300).unwrap();
        for n in 0..3 {
            cache.put(&key(n), &thumb(100));
        }
        // Using the first makes the second the oldest.
        assert!(cache.get(&key(0)).is_some());
        cache.put(&key(3), &thumb(100));
        assert!(cache.get(&key(1)).is_none(), "the least recently used went");
        for n in [0, 2, 3] {
            assert!(cache.get(&key(n)).is_some(), "{n} kept");
        }
        assert!(cache.bytes() <= 300, "{}", cache.bytes());
    }

    /// Holds its first thumbnail until let go, and notes the order of every one made.
    struct Gate {
        release: Mutex<Option<mpsc::Receiver<()>>>,
        order: Mutex<Vec<String>>,
    }

    impl ThumbSource for Gate {
        fn make(&self, path: &Path, _: u32) -> Result<Thumb, ThumbError> {
            let wait = self
                .release
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            if let Some(release) = wait {
                let _ = release.recv_timeout(Duration::from_secs(5));
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            self.order
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(name);
            Ok(thumb(10))
        }
    }

    #[test]
    fn visible_requests_jump_ahead() {
        let (let_go, release) = mpsc::channel();
        let gate = Arc::new(Gate {
            release: Mutex::new(Some(release)),
            order: Mutex::new(Vec::new()),
        });
        let thumbs = Thumbnails::new(gate.clone(), None, 1, THUMB_TIMEOUT);
        let (tx, rx) = mpsc::channel();
        let send = |path: &str, visible: bool| {
            let tx = tx.clone();
            thumbs.request(request(path, visible), move |_| {
                let _ = tx.send(());
            });
        };
        send(r"C:\p\first.png", true);
        // Give the worker time to take the first one, then queue three behind it.
        std::thread::sleep(Duration::from_millis(200));
        send(r"C:\p\old.png", false);
        send(r"C:\p\newer.png", false);
        send(r"C:\p\shown.png", true);
        let_go.send(()).unwrap();
        for _ in 0..4 {
            rx.recv_timeout(Duration::from_secs(5)).unwrap();
        }
        let order = gate.order.lock().unwrap().clone();
        assert_eq!(order, ["first.png", "shown.png", "newer.png", "old.png"]);
    }

    #[test]
    fn keys_change_when_the_file_does() {
        let path = Path::new(r"C:\pictures\one.png");
        let base = ThumbKey::new(path, 10, 20, 30, 256);
        assert_eq!(base, ThumbKey::new(path, 10, 20, 30, 256));
        for other in [
            ThumbKey::new(Path::new(r"C:\pictures\two.png"), 10, 20, 30, 256),
            ThumbKey::new(path, 11, 20, 30, 256),
            ThumbKey::new(path, 10, 21, 30, 256),
            ThumbKey::new(path, 10, 20, 31, 256),
            ThumbKey::new(path, 10, 20, 30, 96),
        ] {
            assert_ne!(base, other);
        }
    }
}

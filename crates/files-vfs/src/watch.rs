//! Keeping an open folder live (DESIGN D-15): it is read with a watch already running,
//! then each change is looked up and reported in batches; when the watch loses track,
//! the whole folder is read again and diffed.

use std::collections::{HashSet, VecDeque};
use std::io::ErrorKind;
use std::ops::ControlFlow;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use files_core::IpcError;
use files_win::{WatchEvent, WatchHandle};

use crate::listing::Change;
use crate::local::{ListingEvent, read_local};

/// Changes are gathered this long after the first one, then reported together.
const GATHER: Duration = Duration::from_millis(50);
/// How often a quiet watch looks at its cancel flag.
const WAKE_EVERY: Duration = Duration::from_millis(250);
/// How often a quiet watch checks that its folder is still at the path the tab shows: a
/// rename or a move of the folder itself raises no event inside it.
const PLACE_CHECK_EVERY: Duration = Duration::from_secs(1);
/// More overflows than this within OVERFLOW_WINDOW switch the folder to polling.
const OVERFLOW_LIMIT: usize = 3;
const OVERFLOW_WINDOW: Duration = Duration::from_secs(60);
/// Polling reads the folder at most this often...
const POLL_AT_LEAST: Duration = Duration::from_secs(2);
/// ...and spends at most a tenth of its time reading: a 100k folder takes 0.2 to 0.4 s.
const POLL_READ_SHARE: u32 = 10;

/// Reads `dir` (a verbatim path) as `read_local` does, then keeps reporting what changes
/// until `cancel` is set. Nothing more comes after a `Failed`.
pub fn read_and_watch(dir: &Path, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
    // A watch holds its folder open, and Windows won't eject a drive something holds
    // open: on such a drive the folder is looked at now and then instead (I-5).
    read_and_watch_on(dir, cancel, on_event, !files_win::can_be_ejected(dir));
}

/// As `read_and_watch`; `may_hold_open` false keeps nothing open between looks.
fn read_and_watch_on(
    dir: &Path,
    cancel: &AtomicBool,
    on_event: &mut dyn FnMut(ListingEvent),
    may_hold_open: bool,
) {
    // The watch starts first, so a change made while the folder is read is never missed.
    let watch = if may_hold_open {
        start_watch(dir)
    } else {
        None
    };
    let started = Instant::now();
    let mut is_failed = false;
    read_local(dir, cancel, &mut |event| {
        is_failed |= matches!(event, ListingEvent::Failed(_));
        on_event(event);
    });
    if is_failed || cancel.load(Ordering::Relaxed) {
        return;
    }
    // A folder Windows can't watch, such as on some network drives, is polled.
    let (events, handle) = watch.unzip();
    keep_live(dir, cancel, started.elapsed(), events, handle, on_event);
}

fn start_watch(dir: &Path) -> Option<(Receiver<WatchEvent>, WatchHandle)> {
    let (tx, rx) = mpsc::channel();
    let handle = files_win::watch_dir(dir, move |event| {
        let _ = tx.send(event);
    })
    .ok()?;
    Some((rx, handle))
}

/// Reports changes after the read until `cancel` is set. `events` are the watch's (None
/// means polling); `watch` is dropped when polling takes over. `read_time` is how long
/// the folder took to read, which sets how often it is polled.
pub(crate) fn keep_live(
    dir: &Path,
    cancel: &AtomicBool,
    mut read_time: Duration,
    mut events: Option<Receiver<WatchEvent>>,
    mut watch: Option<WatchHandle>,
    on_event: &mut dyn FnMut(ListingEvent),
) {
    let mut overflows: VecDeque<Instant> = VecDeque::new();
    let mut place_checked = Instant::now();
    while !cancel.load(Ordering::Relaxed) {
        let Some(rx) = events.as_ref() else {
            if !sleep(cancel, poll_every(read_time))
                || !reread(dir, cancel, &mut read_time, on_event)
            {
                return;
            }
            continue;
        };
        let first = match rx.recv_timeout(WAKE_EVERY) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => {
                if place_checked.elapsed() < PLACE_CHECK_EVERY {
                    continue;
                }
                place_checked = Instant::now();
                if !has_left(dir, watch.as_ref()) {
                    continue;
                }
                // The folder left the path: as for a watch that stopped, the path is
                // watched and read again, which reports a folder that isn't there.
                WatchEvent::Stopped
            }
            Err(RecvTimeoutError::Disconnected) => {
                events = None;
                continue;
            }
        };
        let mut gathered = Gathered::default();
        gathered.add(first);
        let until = Instant::now() + GATHER;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok(event) => gathered.add(event),
                Err(RecvTimeoutError::Timeout) => break,
                // The watch ended. The rest of the window still gives a folder that was
                // deleted and made again at once (a build's output folder) time to appear.
                Err(RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(left);
                    break;
                }
            }
        }
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        // Names are looked up under `dir`, so first make sure the folder is still there.
        if !gathered.is_lost && has_left(dir, watch.as_ref()) {
            gathered.add(WatchEvent::Stopped);
        }
        place_checked = Instant::now();
        if !gathered.is_lost {
            let changes = gathered.resolve(dir);
            if !changes.is_empty() {
                on_event(ListingEvent::Changes(changes));
            }
            continue;
        }
        if gathered.is_stopped {
            // The folder was made again, or its drive came back: it is watched afresh,
            // before the read as at the start; where that fails, polling goes on quietly.
            (events, watch) = start_watch(dir).unzip();
        } else {
            let now = Instant::now();
            overflows.push_back(now);
            while overflows
                .front()
                .is_some_and(|&at| now.duration_since(at) > OVERFLOW_WINDOW)
            {
                overflows.pop_front();
            }
        }
        if !reread(dir, cancel, &mut read_time, on_event) {
            return;
        }
        if overflows.len() > OVERFLOW_LIMIT {
            overflows.clear();
            events = None;
            drop(watch.take());
            on_event(ListingEvent::Note(format!(
                "This folder changes faster than Files can follow, so Files now checks it \
                 every {} seconds.",
                poll_every(read_time).as_secs()
            )));
        }
    }
}

/// Whether the watched folder has left `dir`: renamed, moved, or another folder put in
/// its place. A question the file system can't answer counts as no.
fn has_left(dir: &Path, watch: Option<&WatchHandle>) -> bool {
    watch.is_some_and(|w| matches!(w.is_still_at(dir), Ok(false)))
}

fn poll_every(read_time: Duration) -> Duration {
    POLL_AT_LEAST.max(read_time * POLL_READ_SHARE)
}

/// Sleeps for `total`, waking to look at `cancel`; false when cancelled.
fn sleep(cancel: &AtomicBool, total: Duration) -> bool {
    let until = Instant::now() + total;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(left.min(WAKE_EVERY));
    }
    !cancel.load(Ordering::Relaxed)
}

/// Reads the whole folder and reports it as a `Replace`, or the failure; false when
/// watching should stop (a failure, or `cancel`).
fn reread(
    dir: &Path,
    cancel: &AtomicBool,
    read_time: &mut Duration,
    on_event: &mut dyn FnMut(ListingEvent),
) -> bool {
    let started = Instant::now();
    let mut entries = Vec::new();
    let result = files_win::read_dir_batches(dir, &mut |batch| {
        if cancel.load(Ordering::Relaxed) {
            return ControlFlow::Break(());
        }
        entries.extend_from_slice(batch);
        ControlFlow::Continue(())
    });
    *read_time = started.elapsed();
    if cancel.load(Ordering::Relaxed) {
        return false;
    }
    match result {
        Ok(()) => {
            on_event(ListingEvent::Replace(entries));
            true
        }
        Err(e) => {
            on_event(ListingEvent::Failed(IpcError::from(e)));
            false
        }
    }
}

/// The events of one gathering, reduced to the names to look up.
#[derive(Default)]
struct Gathered {
    /// Each name once, in the order first seen.
    touched: Vec<Vec<u16>>,
    seen: HashSet<String>,
    /// Renames, chains joined (a to b, then b to c, is a to c), so a row keeps its id.
    renames: Vec<(Vec<u16>, Vec<u16>)>,
    /// The watch overflowed or stopped: only a full read can tell what changed.
    is_lost: bool,
    is_stopped: bool,
}

impl Gathered {
    fn add(&mut self, event: WatchEvent) {
        match event {
            WatchEvent::Created(name) | WatchEvent::Modified(name) | WatchEvent::Removed(name) => {
                self.touch(name);
            }
            WatchEvent::Renamed { from, to } => {
                let earlier = self
                    .renames
                    .iter_mut()
                    .find(|(_, target)| lower(target) == lower(&from));
                match earlier {
                    Some(rename) => rename.1.clone_from(&to),
                    None => self.renames.push((from.clone(), to.clone())),
                }
                self.touch(from);
                self.touch(to);
            }
            WatchEvent::Overflow => self.is_lost = true,
            WatchEvent::Stopped => {
                self.is_lost = true;
                self.is_stopped = true;
            }
        }
    }

    fn touch(&mut self, name: Vec<u16>) {
        if self.seen.insert(lower(&name)) {
            self.touched.push(name);
        }
    }

    /// Looks every name up now, after its events: the changes then say how things are,
    /// whatever order the events came in. Renames go first, so their rows keep their ids.
    fn resolve(self, dir: &Path) -> Vec<Change> {
        let mut changes = Vec::new();
        for (from, to) in self.renames {
            match files_win::stat_entry(dir, &to) {
                Ok(entry) => changes.push(Change::Renamed { from, to: entry }),
                Err(e) if e.kind() == ErrorKind::NotFound => changes.push(Change::Removed(from)),
                Err(_) => {}
            }
        }
        for name in self.touched {
            match files_win::stat_entry(dir, &name) {
                Ok(entry) => changes.push(Change::Upsert(entry)),
                Err(e) if e.kind() == ErrorKind::NotFound => changes.push(Change::Removed(name)),
                // A name that can't be looked up now stays as it was listed.
                Err(_) => {}
            }
        }
        changes
    }
}

fn lower(name: &[u16]) -> String {
    String::from_utf16_lossy(name).to_lowercase()
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use files_core::IpcError;
    use files_win::WatchEvent;

    use super::*;
    use crate::{EntryId, Listing, ListingEvent, SortSpec};

    fn verbatim(p: &Path) -> PathBuf {
        PathBuf::from(format!(r"\\?\{}", p.display()))
    }

    /// What the listing service keeps for a tab, reduced to what these tests look at.
    #[derive(Default)]
    struct Tab {
        listing: Option<Listing>,
        is_done: bool,
        error: Option<IpcError>,
        notes: Vec<String>,
    }

    type Shared = Arc<Mutex<Tab>>;

    fn apply(tab: &Shared, event: ListingEvent) {
        let mut tab = tab.lock().unwrap();
        let listing = tab
            .listing
            .get_or_insert_with(|| Listing::new(SortSpec::default()));
        match event {
            ListingEvent::Batch(batch) => listing.push_batch(&batch),
            // A folder's watch never finds entries elsewhere.
            ListingEvent::Found(_) => unreachable!("a folder's watch sends batches"),
            ListingEvent::Changes(changes) => {
                for change in changes {
                    listing.apply(change);
                }
            }
            ListingEvent::Replace(entries) => {
                listing.replace_all(entries);
            }
            ListingEvent::Done => tab.is_done = true,
            ListingEvent::Failed(e) => tab.error = Some(e),
            ListingEvent::Note(note) => tab.notes.push(note),
        }
    }

    /// Reads and watches `dir` on a thread, as the listing service does.
    fn open_live(dir: &Path) -> (Shared, Arc<AtomicBool>, JoinHandle<()>) {
        let tab = Shared::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let (t, c, d) = (tab.clone(), cancel.clone(), verbatim(dir));
        let thread = std::thread::spawn(move || read_and_watch(&d, &c, &mut |e| apply(&t, e)));
        (tab, cancel, thread)
    }

    fn stop(cancel: &AtomicBool, thread: JoinHandle<()>) {
        cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        thread.join().unwrap();
    }

    fn names(tab: &Shared) -> Vec<String> {
        let tab = tab.lock().unwrap();
        let mut names: Vec<String> = tab.listing.as_ref().map_or(Vec::new(), |l| {
            l.window(0, usize::MAX)
                .into_iter()
                .map(|r| r.name)
                .collect()
        });
        names.sort();
        names
    }

    fn id_of(tab: &Shared, name: &str) -> Option<EntryId> {
        let tab = tab.lock().unwrap();
        let rows = tab.listing.as_ref()?.window(0, usize::MAX);
        rows.into_iter().find(|r| r.name == name).map(|r| r.id)
    }

    fn on_disk(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    /// Waits up to `within` for `test` to hold.
    fn eventually(within: Duration, test: impl Fn() -> bool) -> bool {
        let start = Instant::now();
        while start.elapsed() < within {
            if test() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        test()
    }

    fn done(tab: &Shared) -> bool {
        tab.lock().unwrap().is_done
    }

    #[test]
    fn created_and_removed_files_show_up_within_a_second() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.txt"), "x").unwrap();
        let (tab, cancel, thread) = open_live(d.path());
        assert!(eventually(Duration::from_secs(2), || done(&tab)));
        std::fs::write(d.path().join("b.txt"), "x").unwrap();
        std::fs::remove_file(d.path().join("a.txt")).unwrap();
        let shown = eventually(Duration::from_secs(1), || names(&tab) == ["b.txt"]);
        stop(&cancel, thread);
        assert!(shown, "{:?}", names(&tab));
    }

    #[test]
    fn a_renamed_file_keeps_its_row() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.txt"), "x").unwrap();
        let (tab, cancel, thread) = open_live(d.path());
        assert!(eventually(Duration::from_secs(2), || done(&tab)));
        let before = id_of(&tab, "a.txt");
        std::fs::rename(d.path().join("a.txt"), d.path().join("z.txt")).unwrap();
        let shown = eventually(Duration::from_secs(1), || names(&tab) == ["z.txt"]);
        stop(&cancel, thread);
        assert!(shown, "{:?}", names(&tab));
        assert_eq!(id_of(&tab, "z.txt"), before);
    }

    #[test]
    fn listing_converges_when_folder_changes_during_read() {
        let d = tempfile::tempdir().unwrap();
        for i in 0..20_000 {
            std::fs::write(d.path().join(format!("f{i:05}.txt")), "").unwrap();
        }
        let dir = d.path().to_path_buf();
        let (tab, cancel, thread) = open_live(&dir);
        let busy = std::thread::spawn(move || {
            for i in 0..500 {
                std::fs::write(dir.join(format!("new{i:03}.txt")), "").unwrap();
                std::fs::remove_file(dir.join(format!("f{:05}.txt", i * 40))).unwrap();
            }
        });
        busy.join().unwrap();
        let wanted = on_disk(d.path());
        let converged = eventually(Duration::from_secs(2), || names(&tab) == wanted);
        stop(&cancel, thread);
        assert!(
            converged,
            "{} listed, {} on disk",
            names(&tab).len(),
            wanted.len()
        );
    }

    #[test]
    fn overflow_rereads_and_diffs() {
        let d = tempfile::tempdir().unwrap();
        for n in ["a.txt", "b.txt", "c.txt"] {
            std::fs::write(d.path().join(n), "x").unwrap();
        }
        let tab = Shared::default();
        let cancel = Arc::new(AtomicBool::new(false));
        crate::read_local(&verbatim(d.path()), &cancel, &mut |e| apply(&tab, e));
        let (a, c) = (id_of(&tab, "a.txt"), id_of(&tab, "c.txt"));
        // The disk changes with no watch to see it; then Windows reports an overflow.
        std::fs::remove_file(d.path().join("b.txt")).unwrap();
        std::fs::write(d.path().join("d.txt"), "x").unwrap();
        let (tx, rx) = mpsc::channel();
        tx.send(WatchEvent::Overflow).unwrap();
        let (t, c2, dir) = (tab.clone(), cancel.clone(), verbatim(d.path()));
        let thread = std::thread::spawn(move || {
            keep_live(&dir, &c2, Duration::ZERO, Some(rx), None, &mut |e| {
                apply(&t, e)
            });
        });
        let wanted = ["a.txt", "c.txt", "d.txt"];
        let diffed = eventually(Duration::from_secs(2), || names(&tab) == wanted);
        stop(&cancel, thread);
        assert!(diffed, "{:?}", names(&tab));
        assert_eq!((id_of(&tab, "a.txt"), id_of(&tab, "c.txt")), (a, c));
        drop(tx);
    }

    #[test]
    fn repeated_overflows_switch_to_polling_with_a_note() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.txt"), "x").unwrap();
        let tab = Shared::default();
        let cancel = Arc::new(AtomicBool::new(false));
        crate::read_local(&verbatim(d.path()), &cancel, &mut |e| apply(&tab, e));
        let (tx, rx) = mpsc::channel();
        let (t, c2, dir) = (tab.clone(), cancel.clone(), verbatim(d.path()));
        let thread = std::thread::spawn(move || {
            keep_live(&dir, &c2, Duration::ZERO, Some(rx), None, &mut |e| {
                apply(&t, e)
            });
        });
        for _ in 0..4 {
            tx.send(WatchEvent::Overflow).unwrap();
            std::thread::sleep(Duration::from_millis(120));
        }
        let noted = eventually(Duration::from_secs(1), || {
            !tab.lock().unwrap().notes.is_empty()
        });
        // Nothing reports this change; only polling can find it.
        std::fs::write(d.path().join("b.txt"), "x").unwrap();
        let polled = eventually(Duration::from_secs(3), || names(&tab) == ["a.txt", "b.txt"]);
        stop(&cancel, thread);
        assert!(noted, "a switch to polling leaves a note");
        assert!(polled, "{:?}", names(&tab));
        drop(tx);
    }

    #[test]
    fn a_folder_made_again_is_watched_afresh() {
        let d = tempfile::tempdir().unwrap();
        let again = d.path().join("again");
        std::fs::create_dir(&again).unwrap();
        let (tab, cancel, thread) = open_live(&again);
        assert!(eventually(Duration::from_secs(2), || done(&tab)));
        std::fs::remove_dir(&again).unwrap();
        std::fs::create_dir(&again).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        std::fs::write(again.join("new.txt"), "x").unwrap();
        // A watch shows it at once; polling would take two seconds.
        let shown = eventually(Duration::from_secs(1), || names(&tab) == ["new.txt"]);
        let notes = tab.lock().unwrap().notes.clone();
        stop(&cancel, thread);
        assert!(shown, "{:?}", names(&tab));
        assert!(notes.is_empty(), "{notes:?}");
    }

    /// Whether `dir` opens with nothing shared: it can't while any other handle to it is
    /// open, which is what stops Windows ejecting a drive.
    fn opens_alone(dir: &Path) -> bool {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_BACKUP_SEMANTICS, which opening a folder needs.
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .custom_flags(BACKUP_SEMANTICS)
            .open(dir)
            .is_ok()
    }

    /// Final review I-5: a watch keeps its folder open, and Windows won't eject a drive
    /// that something holds open. A folder on a drive that can be ejected is looked at
    /// now and then instead, with nothing open in between, and its changes still come.
    #[test]
    fn a_folder_on_a_drive_that_can_be_ejected_holds_nothing_open() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.txt"), "x").unwrap();
        let (tab, cancel, thread) = open_live(d.path());
        assert!(eventually(Duration::from_secs(2), || done(&tab)));
        assert!(!opens_alone(d.path()), "a watch holds its folder open");
        stop(&cancel, thread);

        let tab = Shared::default();
        let cancel = Arc::new(AtomicBool::new(false));
        let (t, c, dir) = (tab.clone(), cancel.clone(), verbatim(d.path()));
        let thread =
            std::thread::spawn(move || read_and_watch_on(&dir, &c, &mut |e| apply(&t, e), false));
        assert!(eventually(Duration::from_secs(2), || done(&tab)));
        std::thread::sleep(Duration::from_millis(200));
        let alone = opens_alone(d.path());
        std::fs::write(d.path().join("b.txt"), "x").unwrap();
        let looked_again = eventually(Duration::from_secs(4), || names(&tab) == ["a.txt", "b.txt"]);
        stop(&cancel, thread);
        assert!(
            alone,
            "something holds the folder open, so the drive can't be ejected"
        );
        assert!(looked_again, "{:?}", names(&tab));
    }

    /// Final review I-1: the watch follows the folder, not its path. A folder renamed or
    /// moved away (deleting to the Recycle Bin is a move) is gone from the path the tab
    /// shows, so the tab says so; it must not look the moved folder's changes up under
    /// the old path and drop rows of files that still exist.
    fn moved_away_reports_the_error(move_it: impl FnOnce(&Path, &Path)) {
        let d = tempfile::tempdir().unwrap();
        let x = d.path().join("x");
        std::fs::create_dir(&x).unwrap();
        for n in ["a.txt", "b.txt"] {
            std::fs::write(x.join(n), "x").unwrap();
        }
        let (tab, cancel, thread) = open_live(&x);
        assert!(eventually(Duration::from_secs(2), || done(&tab)));
        move_it(&x, d.path());
        let reported = eventually(Duration::from_secs(3), || {
            tab.lock().unwrap().error.is_some()
        });
        stop(&cancel, thread);
        assert!(reported, "still listed as if there: {:?}", names(&tab));
    }

    #[test]
    fn a_folder_renamed_while_open_reports_the_error() {
        moved_away_reports_the_error(|x, parent| {
            let y = parent.join("y");
            std::fs::rename(x, &y).unwrap();
            // Changes in the renamed folder reach the watch, which follows it.
            std::fs::write(y.join("a.txt"), "changed").unwrap();
            std::fs::write(y.join("d.txt"), "x").unwrap();
        });
    }

    #[test]
    fn a_folder_moved_away_while_open_reports_the_error() {
        moved_away_reports_the_error(|x, parent| {
            let bin = parent.join("bin");
            std::fs::create_dir(&bin).unwrap();
            std::fs::rename(x, bin.join("$R123456")).unwrap();
        });
    }

    #[test]
    fn a_folder_that_goes_away_reports_the_error() {
        let d = tempfile::tempdir().unwrap();
        let gone = d.path().join("gone");
        std::fs::create_dir(&gone).unwrap();
        let (tab, cancel, thread) = open_live(&gone);
        assert!(eventually(Duration::from_secs(2), || done(&tab)));
        std::fs::remove_dir(&gone).unwrap();
        let reported = eventually(Duration::from_secs(2), || {
            tab.lock().unwrap().error.is_some()
        });
        stop(&cancel, thread);
        assert!(reported);
    }
}

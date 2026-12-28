//! The admin helper as the app runs it (final review I3, I6), with a stand-in launcher in
//! place of the UAC prompt: Retry as admin reuses one helper without turning admin mode
//! on, and admin mode's state reads at once, even while a helper is being started.

use std::fs::File;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use files_core::IpcError;
use files_ipc::{AdminDone, AdminRequest, read_frame, reply_to, write_frame};
use files_jobs::{AdminHelper, Elevator, LaunchedHelper};

/// A helper in a thread: a pipe whose far end answers every request "done".
fn fake_helper(tag: &str) -> File {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let name = format!(
        r"\\.\pipe\io.github.thejaydenproject.files.test-helper-{}-{tag}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    );
    let listener = files_win::pipe_server(&name).unwrap();
    thread::spawn(move || {
        let mut pipe = files_win::pipe_client(&name).unwrap();
        while let Ok(message) = read_frame(&mut pipe) {
            let reply = reply_to(&message, |_| Ok(AdminDone::default()));
            if write_frame(&mut pipe, &reply).is_err() {
                break;
            }
        }
    });
    listener.accept().unwrap()
}

/// Where Files would be: the stand-in launchers never start it.
const INSTALLED: &str = r"C:\Program Files\Files\files.exe";

static QUICK_LAUNCHES: AtomicUsize = AtomicUsize::new(0);

fn quick_launch(_: &Path) -> Result<LaunchedHelper, IpcError> {
    QUICK_LAUNCHES.fetch_add(1, Ordering::SeqCst);
    Ok(LaunchedHelper {
        pipe: fake_helper("quick"),
        keep: Box::new(()),
    })
}

/// Waits a second first, as a UAC prompt waits for an answer.
fn slow_launch(_: &Path) -> Result<LaunchedHelper, IpcError> {
    thread::sleep(Duration::from_secs(1));
    Ok(LaunchedHelper {
        pipe: fake_helper("slow"),
        keep: Box::new(()),
    })
}

static COUNTED_LAUNCHES: AtomicUsize = AtomicUsize::new(0);

fn counted_launch(_: &Path) -> Result<LaunchedHelper, IpcError> {
    COUNTED_LAUNCHES.fetch_add(1, Ordering::SeqCst);
    Ok(LaunchedHelper {
        pipe: fake_helper("counted"),
        keep: Box::new(()),
    })
}

#[test]
fn the_helper_starts_only_from_a_full_path() {
    // A bare name is looked for along the search path, where a planted files.exe could
    // be the program Windows runs elevated.
    let helper = AdminHelper::with_launcher("files.exe".into(), 5, |_| {}, counted_launch);
    assert!(helper.turn_on().is_err(), "a bare name was started");
    assert_eq!(COUNTED_LAUNCHES.load(Ordering::SeqCst), 0, "nothing ran");
    assert!(!helper.is_on());
}

fn a_folder(place: &Path) -> AdminRequest {
    AdminRequest::MakeFolder {
        path: files_ipc::admin_path(&place.join("made")),
    }
}

#[test]
fn retry_as_admin_reuses_the_helper_but_leaves_admin_mode_off() {
    let place = tempfile::tempdir().unwrap();
    let helper = AdminHelper::with_launcher(INSTALLED.into(), 5, |_| {}, quick_launch);
    let before = QUICK_LAUNCHES.load(Ordering::SeqCst);
    helper.run(a_folder(place.path())).unwrap();
    helper.run(a_folder(place.path())).unwrap();
    assert_eq!(
        QUICK_LAUNCHES.load(Ordering::SeqCst) - before,
        1,
        "one prompt, reused"
    );
    assert!(!helper.is_on(), "Retry as admin doesn't turn admin mode on");
    assert_eq!(helper.until_ms(), None);

    helper.turn_on().unwrap();
    assert!(helper.is_on());
    assert_eq!(
        QUICK_LAUNCHES.load(Ordering::SeqCst) - before,
        1,
        "the running helper serves"
    );
    helper.turn_off();
    assert!(!helper.is_on());
}

#[test]
fn admin_mode_reads_at_once_while_a_helper_starts() {
    let helper = AdminHelper::with_launcher(INSTALLED.into(), 5, |_| {}, slow_launch);
    let starting = {
        let helper = helper.clone();
        thread::spawn(move || helper.turn_on())
    };
    thread::sleep(Duration::from_millis(200));
    let asked = Instant::now();
    assert_eq!(helper.until_ms(), None);
    assert!(!helper.is_on());
    assert!(
        asked.elapsed() < Duration::from_millis(100),
        "reading admin mode waited for the prompt"
    );
    starting.join().unwrap().unwrap();
    assert!(helper.is_on());
    helper.turn_off();
}

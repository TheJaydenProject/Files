//! Remote jobs (DESIGN 9.3 and 10; review F6, F8 and the second round G1 to G35):
//! copies and moves between a server and this PC, and deletes on a server, through the
//! job queue, against a server held in memory that keeps the real servers' rules
//! (common/fake_server.rs).

mod common;

use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use common::fake_server::{FakeServer, SERVER_TIME, now_ms};
use common::{Recorder, ended};
use files_core::{SafeStyle, safe_name};
use files_jobs::{
    Answer, AnswerDto, CopyMode, JobId, JobProgress, JobState, JobWork, Question, Queue,
    RemoteCopyJob, RemoteDeleteJob, RemoteEnv, RemoteSide,
};

/// No waiting between tries; each wait asked for is kept, and `also` runs during it.
fn quick_env(
    waits: &Arc<Mutex<Vec<Duration>>>,
    also: impl Fn() + Send + Sync + 'static,
) -> RemoteEnv {
    let kept = Arc::clone(waits);
    RemoteEnv {
        free_space: |_| Ok(u64::MAX),
        sleep: Arc::new(move |d| {
            kept.lock().unwrap().push(d);
            also();
        }),
    }
}

fn answer(answer: Answer) -> AnswerDto {
    AnswerDto {
        answer,
        for_all: false,
    }
}

/// Runs `job`, answering each question with what `reply` says: its last progress and
/// every question it asked. `started` runs once the job is queued.
fn run_job(
    job: impl JobWork + 'static,
    mut reply: impl FnMut(&Question) -> AnswerDto,
    started: impl FnOnce(&Arc<Queue>, JobId),
) -> (JobProgress, Vec<Question>) {
    let queue = Arc::new(Queue::new(|_| false));
    let rec = Recorder::new();
    let id = queue.start(Box::new(job), rec.sink());
    started(&queue, id);
    let (mut asked, mut seq) = (Vec::new(), 0);
    loop {
        let p = rec.wait_after(id, seq, |p| {
            p.state == JobState::WaitingForAnswer || ended(p.state)
        });
        if ended(p.state) {
            return (p, asked);
        }
        seq = p.seq;
        let question = p.question.expect("a waiting job has a question");
        let given = reply(&question);
        asked.push(question);
        queue.answer(id, seq, given);
    }
}

/// Runs `job`, answering its questions in order from `answers`.
fn finish(job: impl JobWork + 'static, answers: &[Answer]) -> (JobProgress, Vec<Question>) {
    finish_with(job, answers, |_, _| {})
}

fn finish_with(
    job: impl JobWork + 'static,
    answers: &[Answer],
    started: impl FnOnce(&Arc<Queue>, JobId),
) -> (JobProgress, Vec<Question>) {
    let mut at = 0;
    run_job(
        job,
        |question| {
            let Some(&given) = answers.get(at) else {
                panic!("the job asked {question:?}");
            };
            at += 1;
            answer(given)
        },
        started,
    )
}

/// The job queued, once the test hands it over: a hook running inside the job waits here.
type Slot = Arc<Mutex<Option<(Arc<Queue>, JobId)>>>;

fn wait_for(slot: &Slot) -> (Arc<Queue>, JobId) {
    for _ in 0..500 {
        if let Some((queue, id)) = slot.lock().unwrap().as_ref() {
            return (Arc::clone(queue), *id);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("the job was never handed over");
}

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Everything under `dir`, relative and sorted, folders ending in a backslash.
fn tree(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                out.push(format!("{rel}\\"));
                walk(root, &path, out);
            } else {
                out.push(format!("{rel}={}", fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn junction(link: &Path, target: &Path) {
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

fn ms_of(time: std::time::SystemTime) -> i64 {
    i64::try_from(time.duration_since(UNIX_EPOCH).unwrap().as_millis()).unwrap()
}

fn download(
    server: &Arc<FakeServer>,
    sources: &[&str],
    into: &Path,
    mode: CopyMode,
) -> RemoteCopyJob {
    let side: Arc<dyn RemoteSide> = server.clone();
    RemoteCopyJob::download(
        side,
        sources.iter().map(|s| (*s).to_owned()).collect(),
        into.to_path_buf(),
        mode,
    )
    .with_env(quick_env(&Arc::default(), || {}))
}

fn upload(
    server: &Arc<FakeServer>,
    sources: &[PathBuf],
    into: &str,
    env: RemoteEnv,
) -> RemoteCopyJob {
    let side: Arc<dyn RemoteSide> = server.clone();
    RemoteCopyJob::upload(side, sources.to_vec(), into.to_owned(), CopyMode::Copy).with_env(env)
}

fn quick() -> RemoteEnv {
    quick_env(&Arc::default(), || {})
}

#[test]
fn a_remote_folder_downloads_through_partial_names_and_each_file_is_marked() {
    let server = FakeServer::with(&[
        ("/srv/docs/a.txt", "alpha"),
        ("/srv/docs/sub/b.txt", "beta"),
    ]);
    let dst = tempfile::tempdir().unwrap();
    let (last, asked) = finish(
        download(&server, &["/srv/docs"], dst.path(), CopyMode::Copy),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(
        tree(dst.path()),
        [
            "docs\\",
            "docs\\a.txt=alpha",
            "docs\\sub\\",
            "docs\\sub\\b.txt=beta"
        ]
    );
    assert_eq!(last.bytes_done, 9);
    // Each fetched file says where it came from (Mark of the Web).
    assert_eq!(server.marked.lock().unwrap().len(), 2);
    // The server keeps its own.
    assert_eq!(server.text("/srv/docs/a.txt").as_deref(), Some("alpha"));
}

#[test]
fn names_windows_cant_take_are_asked_about_before_anything_is_fetched() {
    let server = FakeServer::with(&[
        ("/srv/a:b.txt", "colon"),
        ("/srv/nul", "device"),
        ("/srv/x.", "dot"),
        ("/srv/ok.txt", "fine"),
    ]);
    let sources = ["/srv/a:b.txt", "/srv/nul", "/srv/x.", "/srv/ok.txt"];
    let dst = tempfile::tempdir().unwrap();
    let (last, asked) = finish(
        download(&server, &sources, dst.path(), CopyMode::Copy),
        &[Answer::LookAlike],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    let Some(Question::Names { renames, .. }) = asked.first() else {
        panic!("{asked:?}");
    };
    assert_eq!(renames.len(), 3, "{renames:?}");
    let mut want: Vec<String> = [
        ("a:b.txt", "colon"),
        ("nul", "device"),
        ("x.", "dot"),
        ("ok.txt", "fine"),
    ]
    .iter()
    .map(|(name, text)| format!("{}={text}", safe_name(name, SafeStyle::LookAlike)))
    .collect();
    want.sort();
    assert_eq!(tree(dst.path()), want);
    // Skip leaves those out and fetches the rest.
    let dst = tempfile::tempdir().unwrap();
    let (last, _) = finish(
        download(&server, &sources, dst.path(), CopyMode::Copy),
        &[Answer::Skip],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(tree(dst.path()), ["ok.txt=fine"]);
}

#[test]
fn a_move_leaves_what_was_skipped_at_the_names_question_on_the_server() {
    // G1: the skipped name stays, and so does its folder; it counts as skipped (G19).
    let server = FakeServer::with(&[("/srv/proj/a|b.txt", "pipe"), ("/srv/proj/ok.txt", "fine")]);
    let dst = tempfile::tempdir().unwrap();
    let (last, asked) = finish(
        download(&server, &["/srv/proj"], dst.path(), CopyMode::Move),
        &[Answer::Skip],
    );
    assert!(
        matches!(asked.first(), Some(Question::Names { .. })),
        "{asked:?}"
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.text("/srv/proj/a|b.txt").as_deref(), Some("pipe"));
    assert_eq!(server.text("/srv/proj/ok.txt"), None);
    assert_eq!(tree(dst.path()), ["proj\\", "proj\\ok.txt=fine"]);
    assert!(
        last.summary.as_ref().unwrap().items_skipped >= 1,
        "{:?}",
        last.summary
    );
    // The skipped name chosen alone stays too.
    let dst = tempfile::tempdir().unwrap();
    finish(
        download(&server, &["/srv/proj/a|b.txt"], dst.path(), CopyMode::Move),
        &[Answer::Skip],
    );
    assert_eq!(server.text("/srv/proj/a|b.txt").as_deref(), Some("pipe"));
}

#[test]
fn a_move_deletes_only_what_it_fetched_and_leaves_what_arrived_meanwhile() {
    // G4: a file added to the folder while the move runs stays on the server.
    let server = FakeServer::with(&[("/srv/in/a.txt", "alpha"), ("/srv/in/b.txt", "beta")]);
    let added = AtomicU32::new(0);
    *server.at_half.lock().unwrap() = Some(Box::new(move |s: &FakeServer| {
        if added.fetch_add(1, Ordering::SeqCst) == 0 {
            s.put("/srv/in/new.txt", "new");
        }
    }));
    let dst = tempfile::tempdir().unwrap();
    let (last, _) = finish(
        download(&server, &["/srv/in"], dst.path(), CopyMode::Move),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.text("/srv/in/new.txt").as_deref(), Some("new"));
    assert_eq!(server.text("/srv/in/a.txt"), None);
    assert_eq!(server.text("/srv/in/b.txt"), None);
    assert_eq!(
        tree(dst.path()),
        ["in\\", "in\\a.txt=alpha", "in\\b.txt=beta"]
    );
}

#[test]
fn a_file_that_changed_on_the_server_while_it_was_moved_stays_there() {
    // G4: what was fetched arrives, and the server keeps its newer file.
    let server = FakeServer::with(&[("/srv/log.txt", "line one\n")]);
    *server.at_half.lock().unwrap() = Some(Box::new(|s: &FakeServer| {
        s.put("/srv/log.txt", "line one\nline two\n")
    }));
    let dst = tempfile::tempdir().unwrap();
    let (last, _) = finish(
        download(&server, &["/srv/log.txt"], dst.path(), CopyMode::Move),
        &[],
    );
    assert_eq!(
        server.text("/srv/log.txt").as_deref(),
        Some("line one\nline two\n")
    );
    assert_eq!(tree(dst.path()), ["log.txt=line one\n"]);
    assert_eq!(
        last.summary.as_ref().map(|s| s.items_done),
        Some(0),
        "{:?}",
        last.summary
    );
}

#[test]
fn a_download_never_replaces_a_file_here_unless_told_to() {
    let server = FakeServer::with(&[("/srv/a.txt", "theirs")]);
    let dst = tempfile::tempdir().unwrap();
    write(&dst.path().join("a.txt"), "mine");
    let (_, asked) = finish(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        &[Answer::Skip],
    );
    assert!(
        matches!(asked.first(), Some(Question::Clash { .. })),
        "{asked:?}"
    );
    assert_eq!(tree(dst.path()), ["a.txt=mine"]);
    finish(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        &[Answer::KeepBoth],
    );
    assert_eq!(tree(dst.path()), ["a (2).txt=theirs", "a.txt=mine"]);
    finish(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        &[Answer::Replace],
    );
    assert_eq!(tree(dst.path()), ["a (2).txt=theirs", "a.txt=theirs"]);
}

#[test]
fn replace_goes_over_a_read_only_file_here() {
    // G17: the read-only mark is cleared first, as a local copy does.
    let server = FakeServer::with(&[("/srv/a.txt", "theirs")]);
    let dst = tempfile::tempdir().unwrap();
    let mine = dst.path().join("a.txt");
    write(&mine, "mine");
    let mut marks = fs::metadata(&mine).unwrap().permissions();
    marks.set_readonly(true);
    fs::set_permissions(&mine, marks).unwrap();
    let (last, _) = finish(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        &[Answer::Replace],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(tree(dst.path()), ["a.txt=theirs"]);
}

#[test]
fn a_final_move_that_failed_is_tried_again_without_fetching_again() {
    // G17: the fetched file waits for Retry; it isn't fetched a second time.
    let server = FakeServer::with(&[("/srv/a.txt", "theirs")]);
    let dst = tempfile::tempdir().unwrap();
    let mine = dst.path().join("a.txt");
    write(&mine, "mine");
    // Held open with no sharing, as a program might: Replace fails until it's let go.
    let held = Mutex::new(Some(
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(&mine)
            .unwrap(),
    ));
    let (last, _) = run_job(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        |question| match question {
            Question::Clash { .. } => answer(Answer::Replace),
            _ => {
                held.lock().unwrap().take();
                answer(Answer::Retry)
            }
        },
        |_, _| {},
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(tree(dst.path()), ["a.txt=theirs"]);
    assert_eq!(
        server.download_froms.lock().unwrap().len(),
        1,
        "fetched once"
    );
}

#[test]
fn two_server_names_that_are_one_name_here_both_arrive() {
    // G6: Makefile and makefile land side by side; even Replace for all never goes over
    // a file this job wrote.
    let server = FakeServer::with(&[("/srv/Makefile", "upper"), ("/srv/makefile", "lower")]);
    let dst = tempfile::tempdir().unwrap();
    let (last, _) = run_job(
        download(
            &server,
            &["/srv/Makefile", "/srv/makefile"],
            dst.path(),
            CopyMode::Copy,
        ),
        |_| AnswerDto {
            answer: Answer::Replace,
            for_all: true,
        },
        |_, _| {},
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(tree(dst.path()), ["Makefile=upper", "makefile (2)=lower"]);
}

#[test]
fn a_partial_file_another_job_left_is_never_used_or_taken() {
    // G7: each job writes partial files of its own, made anew.
    let server = FakeServer::with(&[("/srv/a.txt", "alpha")]);
    let dst = tempfile::tempdir().unwrap();
    write(&dst.path().join("a.txt.files-partial"), "another job's");
    let (last, _) = finish(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        tree(dst.path()),
        ["a.txt.files-partial=another job's", "a.txt=alpha"]
    );
    // On the server too.
    let server = FakeServer::with(&[("/srv/", "")]);
    server.partials.lock().unwrap().insert(
        "/srv/b.txt.files-partial".to_owned(),
        b"another job's".to_vec(),
    );
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("b.txt"), "beta");
    let (last, _) = finish(
        upload(&server, &[src.path().join("b.txt")], "/srv", quick()),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.text("/srv/b.txt").as_deref(), Some("beta"));
    assert_eq!(
        server
            .partials
            .lock()
            .unwrap()
            .get("/srv/b.txt.files-partial")
            .cloned(),
        Some(b"another job's".to_vec())
    );
}

#[test]
fn not_enough_space_here_fails_before_anything_is_fetched() {
    let server = FakeServer::with(&[("/srv/big.bin", "0123456789")]);
    let dst = tempfile::tempdir().unwrap();
    let job =
        download(&server, &["/srv/big.bin"], dst.path(), CopyMode::Copy).with_env(RemoteEnv {
            free_space: |_| Ok(3),
            sleep: Arc::new(|_| {}),
        });
    let (last, _) = finish(job, &[]);
    assert_eq!(last.state, JobState::Failed);
    let error = last.error.unwrap();
    assert!(
        error.message.starts_with("Not enough space on "),
        "{}",
        error.message
    );
    assert!(tree(dst.path()).is_empty());
}

#[test]
fn links_to_folders_are_left_and_links_to_files_bring_what_they_point_at() {
    // G16: no question for each link to a folder; the space needed is what the link to a
    // file points at (10 bytes), not the links' own sizes.
    let server = FakeServer::with(&[
        ("/srv/target-folder/inner.txt", "inner"),
        ("/srv/files/t.txt", "0123456789"),
        ("/srv/d/to-folder", "->/srv/target-folder"),
        ("/srv/d/to-file", "->/srv/files/t.txt"),
    ]);
    let dst = tempfile::tempdir().unwrap();
    let job = download(&server, &["/srv/d"], dst.path(), CopyMode::Copy).with_env(RemoteEnv {
        free_space: |_| Ok(10),
        sleep: Arc::new(|_| {}),
    });
    let (last, asked) = finish(job, &[]);
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(tree(dst.path()), ["d\\", "d\\to-file=0123456789"]);
    assert!(
        last.summary.as_ref().unwrap().items_skipped >= 1,
        "{:?}",
        last.summary
    );
}

#[test]
fn a_failed_download_leaves_no_partial_and_a_cancelled_one_neither() {
    let server = FakeServer::with(&[("/srv/a.txt", "0123456789")]);
    server.download_drops.store(1, Ordering::SeqCst);
    let dst = tempfile::tempdir().unwrap();
    let (last, asked) = finish(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        &[Answer::Skip],
    );
    assert!(
        matches!(asked.first(), Some(Question::Failed { .. })),
        "{asked:?}"
    );
    assert_eq!(last.state, JobState::Done);
    assert!(tree(dst.path()).is_empty(), "{:?}", tree(dst.path()));
    // Cancelled half way through a file: nothing of it stays.
    let (last, _) = finish_with(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        &[],
        |queue, id| {
            let queue = Arc::clone(queue);
            *server.at_half.lock().unwrap() =
                Some(Box::new(move |_: &FakeServer| queue.cancel(id)));
        },
    );
    assert_eq!(last.state, JobState::Cancelled);
    assert!(tree(dst.path()).is_empty(), "{:?}", tree(dst.path()));
}

#[test]
fn wait_keeps_trying_a_remote_failure_until_it_passes() {
    // G8: Wait tries again every second by itself, as in the jobs on this PC.
    let server = FakeServer::with(&[("/srv/a.txt", "alpha")]);
    server.download_drops.store(2, Ordering::SeqCst);
    let dst = tempfile::tempdir().unwrap();
    let (last, asked) = finish(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        &[Answer::Wait],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(tree(dst.path()), ["a.txt=alpha"]);
}

#[test]
fn skip_for_all_holds_for_every_remote_failure_after_it() {
    // G8: one answer for all, not one question per file.
    let server = FakeServer::with(&[
        ("/srv/a.txt", "a"),
        ("/srv/b.txt", "b"),
        ("/srv/c.txt", "c"),
    ]);
    server.download_drops.store(3, Ordering::SeqCst);
    let dst = tempfile::tempdir().unwrap();
    let (last, asked) = run_job(
        download(
            &server,
            &["/srv/a.txt", "/srv/b.txt", "/srv/c.txt"],
            dst.path(),
            CopyMode::Copy,
        ),
        |_| AnswerDto {
            answer: Answer::Skip,
            for_all: true,
        },
        |_, _| {},
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(last.summary.as_ref().map(|s| s.items_skipped), Some(3));
}

#[test]
fn a_move_from_the_server_removes_each_source_once_it_is_here() {
    let server = FakeServer::with(&[("/srv/docs/a.txt", "alpha"), ("/srv/keep.txt", "stay")]);
    let dst = tempfile::tempdir().unwrap();
    let (last, _) = finish(
        download(&server, &["/srv/docs"], dst.path(), CopyMode::Move),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(tree(dst.path()), ["docs\\", "docs\\a.txt=alpha"]);
    assert_eq!(server.paths(), ["/srv", "/srv/keep.txt"]);
}

#[test]
fn a_move_whose_server_file_could_not_be_deleted_counts_it_as_skipped() {
    // G19: copied but not moved is not "moved".
    let server = FakeServer::with(&[("/srv/a.txt", "alpha")]);
    server
        .remove_fails
        .lock()
        .unwrap()
        .insert("/srv/a.txt".to_owned(), u32::MAX);
    let dst = tempfile::tempdir().unwrap();
    let (last, _) = finish(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Move),
        &[Answer::Skip],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    let summary = last.summary.unwrap();
    assert_eq!((summary.items_done, summary.items_skipped), (0, 1));
    assert_eq!(server.text("/srv/a.txt").as_deref(), Some("alpha"));
    assert_eq!(tree(dst.path()), ["a.txt=alpha"]);
}

#[test]
fn a_download_stops_when_the_file_grows_past_its_listed_size() {
    // G20: a file that keeps coming can't fill this PC's disk.
    let server = FakeServer::with(&[("/srv/stream.log", "0123456789")]);
    server.grow.store(8 * 1024 * 1024, Ordering::SeqCst);
    let dst = tempfile::tempdir().unwrap();
    let (last, asked) = finish(
        download(&server, &["/srv/stream.log"], dst.path(), CopyMode::Copy),
        &[Answer::Skip],
    );
    let Some(Question::Failed { error, .. }) = asked.first() else {
        panic!("{asked:?}");
    };
    assert!(error.message.contains("kept growing"), "{}", error.message);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(tree(dst.path()).is_empty(), "{:?}", tree(dst.path()));
}

#[test]
fn a_download_meeting_a_folder_here_asks_before_merging() {
    // G35: as a local copy does.
    let server = FakeServer::with(&[("/srv/docs/a.txt", "alpha")]);
    let dst = tempfile::tempdir().unwrap();
    write(&dst.path().join("docs").join("x.txt"), "mine");
    let (last, asked) = finish(
        download(&server, &["/srv/docs"], dst.path(), CopyMode::Copy),
        &[Answer::Merge],
    );
    assert!(
        matches!(asked.first(), Some(Question::Clash { source, target }) if source.is_dir && target.is_dir),
        "{asked:?}"
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        tree(dst.path()),
        ["docs\\", "docs\\a.txt=alpha", "docs\\x.txt=mine"]
    );
}

#[test]
fn an_upload_meeting_a_folder_on_the_server_asks_before_merging() {
    // G35, the other way.
    let server = FakeServer::with(&[("/srv/docs/x.txt", "theirs")]);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("docs").join("a.txt"), "alpha");
    let (last, asked) = finish(
        upload(&server, &[src.path().join("docs")], "/srv", quick()),
        &[Answer::Merge],
    );
    assert!(
        matches!(asked.first(), Some(Question::Clash { source, target }) if source.is_dir && target.is_dir),
        "{asked:?}"
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.text("/srv/docs/a.txt").as_deref(), Some("alpha"));
    assert_eq!(server.text("/srv/docs/x.txt").as_deref(), Some("theirs"));
}

#[test]
fn a_tree_deeper_than_16_levels_is_refused_before_anything_is_copied() {
    // G10: a walk that never ends can't crash Files.
    let deep = format!(
        "/srv/{}/leaf.txt",
        (0..20)
            .map(|i| format!("d{i}"))
            .collect::<Vec<_>>()
            .join("/")
    );
    let server = FakeServer::with(&[(deep.as_str(), "leaf")]);
    let dst = tempfile::tempdir().unwrap();
    let (last, _) = finish(
        download(&server, &["/srv/d0"], dst.path(), CopyMode::Copy),
        &[],
    );
    assert_eq!(last.state, JobState::Failed, "{:?}", last.summary);
    let error = last.error.unwrap();
    assert!(error.message.contains("16 levels"), "{}", error.message);
    assert!(tree(dst.path()).is_empty(), "{:?}", tree(dst.path()));
}

#[test]
fn pause_stops_a_running_transfer_and_resume_goes_on_from_its_partial() {
    // G31.
    let body = "x".repeat(10_000);
    let server = FakeServer::with(&[("/srv/big.bin", body.as_str())]);
    let dst = tempfile::tempdir().unwrap();
    let slot: Slot = Arc::default();
    let (hook_slot, once) = (Arc::clone(&slot), AtomicU32::new(0));
    *server.at_half.lock().unwrap() = Some(Box::new(move |_: &FakeServer| {
        if once.fetch_add(1, Ordering::SeqCst) == 0 {
            let (queue, id) = wait_for(&hook_slot);
            queue.pause(id);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                queue.resume(id);
            });
        }
    }));
    let (last, _) = finish_with(
        download(&server, &["/srv/big.bin"], dst.path(), CopyMode::Copy),
        &[],
        |queue, id| {
            *slot.lock().unwrap() = Some((Arc::clone(queue), id));
        },
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        fs::read_to_string(dst.path().join("big.bin")).unwrap(),
        body
    );
    let froms = server.download_froms.lock().unwrap().clone();
    assert_eq!(froms.len(), 2, "{froms:?}");
    assert!(froms[1] > 0, "{froms:?}");
}

#[test]
fn modified_times_come_over_both_ways() {
    // G33.
    let server = FakeServer::with(&[("/srv/a.txt", "alpha")]);
    let dst = tempfile::tempdir().unwrap();
    let (last, _) = finish(
        download(&server, &["/srv/a.txt"], dst.path(), CopyMode::Copy),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    let fetched = fs::metadata(dst.path().join("a.txt"))
        .unwrap()
        .modified()
        .unwrap();
    assert_eq!(ms_of(fetched), SERVER_TIME);
    let server = FakeServer::with(&[("/srv/", "")]);
    let src = tempfile::tempdir().unwrap();
    let file = src.path().join("b.txt");
    write(&file, "beta");
    let when = UNIX_EPOCH + Duration::from_millis(1_700_000_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(when)
        .unwrap();
    let (last, _) = finish(upload(&server, &[file], "/srv", quick()), &[]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        server.times_set.lock().unwrap().as_slice(),
        [("/srv/b.txt".to_owned(), 1_700_000_000_000)]
    );
}

#[test]
fn an_upload_resumes_where_the_connection_dropped_after_backing_off() {
    let server = FakeServer::with(&[("/srv/", "")]);
    server.drops.store(2, Ordering::SeqCst);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.bin"), "0123456789");
    let waits = Arc::default();
    let (last, asked) = finish(
        upload(
            &server,
            &[src.path().join("a.bin")],
            "/srv",
            quick_env(&waits, || {}),
        ),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(server.text("/srv/a.bin").as_deref(), Some("0123456789"));
    // From where each try stopped, after 1 s, then 2 s.
    assert_eq!(*server.starts.lock().unwrap(), [0, 5, 7]);
    assert_eq!(
        *waits.lock().unwrap(),
        [Duration::from_secs(1), Duration::from_secs(2)]
    );
}

#[test]
fn an_upload_whose_file_changed_meanwhile_starts_again_from_the_beginning() {
    let server = FakeServer::with(&[("/srv/", "")]);
    server.drops.store(1, Ordering::SeqCst);
    let src = tempfile::tempdir().unwrap();
    let file = src.path().join("a.txt");
    write(&file, "first version");
    let changed = file.clone();
    let waits = Arc::default();
    let env = quick_env(&waits, move || write(&changed, "second, longer version"));
    let (last, _) = finish(upload(&server, &[file], "/srv", env), &[]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    // The partial belongs to the old file: never resumed into.
    assert_eq!(*server.starts.lock().unwrap(), [0, 0]);
    assert_eq!(
        server.text("/srv/a.txt").as_deref(),
        Some("second, longer version")
    );
}

#[test]
fn a_file_changed_while_it_was_sent_is_sent_again() {
    // G21: never reported done torn.
    let server = FakeServer::with(&[("/srv/", "")]);
    let src = tempfile::tempdir().unwrap();
    let file = src.path().join("a.txt");
    write(&file, "first version");
    let (changed, once) = (file.clone(), AtomicU32::new(0));
    *server.at_half.lock().unwrap() = Some(Box::new(move |_: &FakeServer| {
        if once.fetch_add(1, Ordering::SeqCst) == 0 {
            write(&changed, "second, longer version");
        }
    }));
    let (last, _) = finish(upload(&server, &[file], "/srv", quick()), &[]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        server.text("/srv/a.txt").as_deref(),
        Some("second, longer version")
    );
}

#[test]
fn a_partial_longer_than_the_file_here_is_dropped_not_resumed() {
    // G22.
    let server = FakeServer::with(&[("/srv/", "")]);
    server.drops.store(1, Ordering::SeqCst);
    server.partial_extra.store(1_000, Ordering::SeqCst);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.bin"), "0123456789");
    let (last, asked) = finish(
        upload(&server, &[src.path().join("a.bin")], "/srv", quick()),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(*server.starts.lock().unwrap(), [0, 0]);
    assert_eq!(server.text("/srv/a.bin").as_deref(), Some("0123456789"));
}

#[test]
fn after_four_tries_an_upload_asks_and_a_short_one_is_sent_once_more() {
    let server = FakeServer::with(&[("/srv/", "")]);
    server.drops.store(5, Ordering::SeqCst);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.bin"), "0123456789");
    let waits = Arc::default();
    let (last, asked) = finish(
        upload(
            &server,
            &[src.path().join("a.bin")],
            "/srv",
            quick_env(&waits, || {}),
        ),
        &[Answer::Skip],
    );
    assert!(
        matches!(asked.first(), Some(Question::Failed { .. })),
        "{asked:?}"
    );
    assert_eq!(last.state, JobState::Done);
    let secs: Vec<u64> = waits
        .lock()
        .unwrap()
        .iter()
        .map(Duration::as_secs)
        .collect();
    assert_eq!(secs, [1, 2, 4, 8]);
    // Skipped: no partial left on the server, no file.
    assert!(server.partials.lock().unwrap().is_empty());
    assert_eq!(server.text("/srv/a.bin"), None);
    // One short arrival is sent again whole, from the start.
    let server = FakeServer::with(&[("/srv/", "")]);
    server.shorts.store(1, Ordering::SeqCst);
    let (last, _) = finish(
        upload(&server, &[src.path().join("a.bin")], "/srv", quick()),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.text("/srv/a.bin").as_deref(), Some("0123456789"));
    assert_eq!(*server.starts.lock().unwrap(), [0, 0]);
}

#[test]
fn cancel_during_a_wait_between_tries_leaves_no_partial_on_the_server() {
    // G13.
    let server = FakeServer::with(&[("/srv/", "")]);
    server.drops.store(1, Ordering::SeqCst);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.bin"), "0123456789");
    let slot: Slot = Arc::default();
    let waiting = Arc::clone(&slot);
    let env = RemoteEnv {
        free_space: |_| Ok(u64::MAX),
        sleep: Arc::new(move |_| {
            let (queue, id) = wait_for(&waiting);
            queue.cancel(id);
        }),
    };
    let (last, _) = finish_with(
        upload(&server, &[src.path().join("a.bin")], "/srv", env),
        &[],
        |queue, id| {
            *slot.lock().unwrap() = Some((Arc::clone(queue), id));
        },
    );
    assert_eq!(last.state, JobState::Cancelled);
    assert!(
        server.partials.lock().unwrap().is_empty(),
        "{:?}",
        server.partials.lock().unwrap().keys().collect::<Vec<_>>()
    );
}

#[test]
fn an_upload_asks_when_the_server_cant_say_whether_the_name_is_taken() {
    // G3: only "not there" means not there; a failed look is asked about.
    let server = FakeServer::with(&[("/srv/a.txt", "theirs")]);
    server
        .stat_fails
        .lock()
        .unwrap()
        .insert("/srv/a.txt".to_owned(), 1);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.txt"), "mine");
    let (_, asked) = finish(
        upload(&server, &[src.path().join("a.txt")], "/srv", quick()),
        &[Answer::Skip],
    );
    assert!(
        matches!(asked.first(), Some(Question::Failed { .. })),
        "{asked:?}"
    );
    assert_eq!(server.text("/srv/a.txt").as_deref(), Some("theirs"));
}

#[test]
fn an_upload_never_replaces_a_file_saved_on_the_server_meanwhile() {
    // G3: the sent file takes its name only where none is; both stay, and it asks.
    let server = FakeServer::with(&[("/srv/", "")]);
    *server.at_half.lock().unwrap() = Some(Box::new(|s: &FakeServer| {
        if s.text("/srv/a.txt").is_none() {
            s.put("/srv/a.txt", "theirs");
        }
    }));
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.txt"), "mine, longer");
    let (_, asked) = finish(
        upload(&server, &[src.path().join("a.txt")], "/srv", quick()),
        &[Answer::Skip],
    );
    assert_eq!(server.text("/srv/a.txt").as_deref(), Some("theirs"));
    assert!(
        matches!(asked.first(), Some(Question::Failed { .. })),
        "{asked:?}"
    );
    assert!(server.partials.lock().unwrap().is_empty());
}

#[test]
fn the_upload_clash_shows_when_the_file_here_was_changed() {
    // G11: this PC's real modified time, not 1 Jan 1970.
    let server = FakeServer::with(&[("/srv/a.txt", "theirs")]);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.txt"), "mine");
    let (_, asked) = finish(
        upload(&server, &[src.path().join("a.txt")], "/srv", quick()),
        &[Answer::Skip],
    );
    let Some(Question::Clash { source, .. }) = asked.first() else {
        panic!("{asked:?}");
    };
    assert!(
        (now_ms() - source.modified_ms).abs() < 86_400_000,
        "{}",
        source.modified_ms
    );
}

#[test]
fn an_upload_clash_keeps_both_or_replaces_through_a_free_name() {
    let server = FakeServer::with(&[("/srv/a.txt", "theirs")]);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.txt"), "mine");
    let sources = [src.path().join("a.txt")];
    let (_, asked) = finish(
        upload(&server, &sources, "/srv", quick()),
        &[Answer::KeepBoth],
    );
    assert!(
        matches!(asked.first(), Some(Question::Clash { .. })),
        "{asked:?}"
    );
    assert_eq!(server.text("/srv/a (2).txt").as_deref(), Some("mine"));
    assert_eq!(server.text("/srv/a.txt").as_deref(), Some("theirs"));
    finish(
        upload(&server, &sources, "/srv", quick()),
        &[Answer::Replace],
    );
    assert_eq!(server.text("/srv/a.txt").as_deref(), Some("mine"));
    assert_eq!(server.paths(), ["/srv", "/srv/a (2).txt", "/srv/a.txt"]);
}

#[test]
fn a_replace_whose_rename_failed_tries_only_the_rename_again() {
    // G14: the old file is gone, the new one waits under its free name: Retry renames it.
    let server = FakeServer::with(&[("/srv/a.txt", "theirs")]);
    server.rename_fails.store(1, Ordering::SeqCst);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.txt"), "mine");
    let (last, asked) = finish(
        upload(&server, &[src.path().join("a.txt")], "/srv", quick()),
        &[Answer::Replace, Answer::Retry],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert_eq!(server.text("/srv/a.txt").as_deref(), Some("mine"));
    assert_eq!(server.paths(), ["/srv", "/srv/a.txt"]);
    assert_eq!(last.summary.as_ref().map(|s| s.items_done), Some(1));
}

#[test]
fn a_name_plain_paths_miss_is_sent_by_its_own_path() {
    // G15: notes. is read through its \\?\ path, never as notes beside it.
    let server = FakeServer::with(&[("/srv/", "")]);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("notes"), "the other one");
    let dotted = src.path().join("notes.");
    fs::write(files_win::verbatim(&dotted), "dotted").unwrap();
    let (last, _) = finish(upload(&server, &[dotted], "/srv", quick()), &[]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.text("/srv/notes.").as_deref(), Some("dotted"));
}

#[test]
fn an_unreadable_entry_here_is_noted_and_the_rest_is_sent() {
    // G18: a link to nothing is said beside the counts; it doesn't stop the job.
    let server = FakeServer::with(&[("/srv/", "")]);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("docs").join("a.txt"), "alpha");
    junction(
        &src.path().join("docs").join("gone"),
        &src.path().join("nowhere"),
    );
    let (last, asked) = finish(
        upload(&server, &[src.path().join("docs")], "/srv", quick()),
        &[],
    );
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.text("/srv/docs/a.txt").as_deref(), Some("alpha"));
    assert!(last.error.is_some(), "a note says what was left out");
}

#[test]
fn a_move_to_the_server_deletes_each_file_here_once_it_arrived() {
    let server = FakeServer::with(&[("/srv/", "")]);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("docs").join("a.txt"), "alpha");
    let side: Arc<dyn RemoteSide> = server.clone();
    let job = RemoteCopyJob::upload(
        side,
        vec![src.path().join("docs")],
        "/srv".to_owned(),
        CopyMode::Move,
    )
    .with_env(quick());
    let (last, _) = finish(job, &[]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.text("/srv/docs/a.txt").as_deref(), Some("alpha"));
    assert!(tree(src.path()).is_empty(), "{:?}", tree(src.path()));
}

#[test]
fn a_remote_delete_removes_for_good_and_counts_each_item() {
    let server = FakeServer::with(&[
        ("/srv/docs/a.txt", "alpha"),
        ("/srv/b.txt", "beta"),
        ("/srv/keep.txt", "stay"),
    ]);
    let side: Arc<dyn RemoteSide> = server.clone();
    let (last, _) = finish(
        RemoteDeleteJob::new(side, vec!["/srv/docs".to_owned(), "/srv/b.txt".to_owned()]),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(last.items_done, 2);
    assert_eq!(server.paths(), ["/srv", "/srv/keep.txt"]);
}

#[test]
fn deleting_a_link_deletes_the_link_not_what_it_points_at() {
    // G2.
    let server = FakeServer::with(&[
        ("/srv/releases/42/app.bin", "app"),
        ("/srv/current", "->/srv/releases/42"),
    ]);
    let side: Arc<dyn RemoteSide> = server.clone();
    let (last, _) = finish(
        RemoteDeleteJob::new(side, vec!["/srv/current".to_owned()]),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        server.text("/srv/releases/42/app.bin").as_deref(),
        Some("app")
    );
    assert!(
        !server.paths().contains(&"/srv/current".to_owned()),
        "{:?}",
        server.paths()
    );
}

#[test]
fn a_folder_holding_links_deletes_fully_and_leaves_what_they_point_at() {
    // G2: a link inside, and a link to nothing, go as links.
    let server = FakeServer::with(&[
        ("/srv/keep/data.txt", "data"),
        ("/srv/dir/link", "->/srv/keep"),
        ("/srv/dir/dangling", "->/srv/gone"),
        ("/srv/dir/f.txt", "f"),
    ]);
    let side: Arc<dyn RemoteSide> = server.clone();
    let (last, _) = finish(RemoteDeleteJob::new(side, vec!["/srv/dir".to_owned()]), &[]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.paths(), ["/srv", "/srv/keep", "/srv/keep/data.txt"]);
}

#[test]
fn cancel_stops_a_remote_delete_between_entries() {
    // G9: a mistaken delete of a big folder stops when told.
    let files: Vec<String> = (0..50).map(|i| format!("/srv/big/f{i:02}.txt")).collect();
    let listed: Vec<(&str, &str)> = files.iter().map(|p| (p.as_str(), "x")).collect();
    let server = FakeServer::with(&listed);
    let slot: Slot = Arc::default();
    let waiting = Arc::clone(&slot);
    *server.at_removed.lock().unwrap() = Some(Box::new(move |count| {
        if count == 10 {
            let (queue, id) = wait_for(&waiting);
            queue.cancel(id);
        }
    }));
    let side: Arc<dyn RemoteSide> = server.clone();
    let (last, _) = finish_with(
        RemoteDeleteJob::new(side, vec!["/srv/big".to_owned()]),
        &[],
        |queue, id| {
            *slot.lock().unwrap() = Some((Arc::clone(queue), id));
        },
    );
    assert_eq!(last.state, JobState::Cancelled);
    assert!(server.paths().len() > 30, "{}", server.paths().len());
}

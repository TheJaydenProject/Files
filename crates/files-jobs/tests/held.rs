//! What holds an item (Task 3.11, DESIGN §10 "Locked file"): a move or a delete names the
//! program holding a file before touching it, and "What is holding this?" answers for
//! files, folders and network places.

mod common;

use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use common::{Recorder, ended};
use files_core::ErrorCode;
use files_jobs::{
    Answer, AnswerDto, Checked, CopyJob, CopyMode, DeleteJob, JobProgress, JobState, JobWork,
    Question, Queue, what_holds,
};

/// A child process that runs for a minute; killed when dropped.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn a_minute_of_ping() -> Command {
    let mut ping = Command::new("ping");
    ping.args(["-n", "60", "127.0.0.1"]);
    ping
}

/// `file`, held by a child process with read sharing only, as Excel holds a workbook.
fn hold(file: &Path) -> Running {
    let out = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .share_mode(1)
        .open(file)
        .unwrap();
    Running(a_minute_of_ping().stdout(out).spawn().unwrap())
}

/// Runs `job`, answering its questions in turn: its last progress and what it asked.
fn finish(job: Box<dyn JobWork>, answers: &[Answer]) -> (JobProgress, Vec<Question>) {
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let id = queue.start(job, rec.sink());
    let mut asked = Vec::new();
    let mut seq = 0;
    loop {
        let p = rec.wait_after(id, seq, |p| {
            p.state == JobState::WaitingForAnswer || ended(p.state)
        });
        if ended(p.state) {
            return (p, asked);
        }
        seq = p.seq;
        let question = p.question.expect("a waiting job has a question");
        let Some(&answer) = answers.get(asked.len()) else {
            panic!("the job asked one more question than expected: {question:?}");
        };
        asked.push(question);
        queue.answer(
            id,
            seq,
            AnswerDto {
                answer,
                for_all: false,
            },
        );
    }
}

/// The one question asked: a file in use, naming the program holding it.
fn assert_names(asked: &[Question], holder: &Running) {
    let [Question::Failed { item, error }] = asked else {
        panic!("asked {asked:?}");
    };
    assert_eq!(item, "a.txt");
    assert_eq!(error.code, ErrorCode::InUse);
    assert!(error.retryable);
    let pid = format!("(PID {})", holder.0.id());
    assert!(
        error.message.starts_with("“a.txt” is open in ") && error.message.contains(&pid),
        "{}",
        error.message
    );
}

#[test]
fn a_move_names_the_program_holding_the_file_before_touching_it() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = src.path().join("a.txt");
    let holder = hold(&file);

    let job = CopyJob::new(vec![file.clone()], dst.path().to_path_buf(), CopyMode::Move);
    let (last, asked) = finish(Box::new(job), &[Answer::Skip]);

    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_names(&asked, &holder);
    assert!(file.exists());
    assert_eq!(fs::read_dir(dst.path()).unwrap().count(), 0);
}

#[test]
fn a_delete_names_the_program_holding_the_file() {
    let place = tempfile::tempdir().unwrap();
    let file = place.path().join("a.txt");
    let holder = hold(&file);

    let job = DeleteJob::permanently(vec![file.clone()]);
    let (last, asked) = finish(Box::new(job), &[Answer::Skip]);

    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_names(&asked, &holder);
    assert!(file.exists());
}

#[test]
fn what_holds_names_the_program_holding_a_file() {
    let place = tempfile::tempdir().unwrap();
    let file = place.path().join("a.txt");
    let holder = hold(&file);

    let held = what_holds(&[file]).unwrap();
    assert_eq!(held.checked, Checked::Files);
    assert!(
        held.holders.iter().any(|h| h.pid == holder.0.id()),
        "{held:?}"
    );
}

#[test]
fn nothing_holds_a_file_no_program_has_open() {
    let place = tempfile::tempdir().unwrap();
    let file = place.path().join("a.txt");
    fs::write(&file, "a").unwrap();

    let held = what_holds(&[file]).unwrap();
    assert_eq!(held.checked, Checked::Files);
    assert!(held.holders.is_empty(), "{held:?}");
}

#[test]
fn what_holds_a_folder_finds_a_program_working_in_it() {
    let place = tempfile::tempdir().unwrap();
    let holder = Running(
        a_minute_of_ping()
            .current_dir(place.path())
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    // The child opens its current folder as it starts, a moment after the spawn.
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        let held = what_holds(&[place.path().to_path_buf()]).unwrap();
        assert_eq!(held.checked, Checked::Folders);
        if held.holders.iter().any(|h| h.pid == holder.0.id()) {
            break;
        }
        assert!(Instant::now() < until, "{held:?}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn a_network_place_is_not_asked() {
    let held = what_holds(&[r"\\nosuchserver\share\a.txt".into()]).unwrap();
    assert_eq!(held.checked, Checked::Remote);
    assert!(held.holders.is_empty());
}

#[test]
fn a_folder_move_refused_for_a_file_open_inside_names_the_program() {
    // Final review I9: Windows refuses to rename a folder while a file inside is open,
    // with "access denied", which no administrator rights would fix.
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let folder = src.path().join("proj");
    fs::create_dir(&folder).unwrap();
    let holder = hold(&folder.join("a.txt"));

    let job = CopyJob::new(
        vec![folder.clone()],
        dst.path().to_path_buf(),
        CopyMode::Move,
    );
    let (last, asked) = finish(Box::new(job), &[Answer::Skip]);

    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    let [Question::Failed { error, .. }] = &asked[..] else {
        panic!("asked {asked:?}");
    };
    assert_eq!(error.code, ErrorCode::InUse, "{}", error.message);
    assert!(!error.admin_would_help);
    assert!(
        error.message.starts_with("“proj” is open in ")
            && error.message.contains(&format!("(PID {})", holder.0.id())),
        "{}",
        error.message
    );
    assert!(folder.join("a.txt").exists());
}

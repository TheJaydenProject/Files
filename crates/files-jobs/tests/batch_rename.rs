//! Batch rename as a job (Slice 6 final review B): an item a program holds is asked about
//! before anything moves, a pause never leaves items under temporary names, and what kept
//! its name is named when the job ends.

mod common;

use std::fs;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::Recorder;
use files_jobs::{Answer, AnswerDto, BatchRenameJob, JobState, Question, Queue};

fn names_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn a_held_item_is_asked_about_before_anything_moves() {
    let d = tempfile::tempdir().unwrap();
    let (a, b) = (d.path().join("a.txt"), d.path().join("b.txt"));
    fs::write(&a, "A").unwrap();
    fs::write(&b, "B").unwrap();
    // Open with no sharing at all, as a program holding it would.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&a)
        .unwrap();
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let job = BatchRenameJob::new(vec![
        (a.clone(), "a2.txt".to_owned()),
        (b.clone(), "b2.txt".to_owned()),
    ]);
    let id = queue.start(Box::new(job), rec.sink());
    let asked = rec.wait_state(id, JobState::WaitingForAnswer);
    let Some(Question::Failed { item, .. }) = &asked.question else {
        panic!("expected a question about a.txt, got {:?}", asked.question);
    };
    assert_eq!(item, "a.txt");
    // While the question waits, nothing sits under a temporary name.
    assert_eq!(names_in(d.path()), ["a.txt", "b.txt"]);
    drop(held);
    queue.answer(
        id,
        asked.seq,
        AnswerDto {
            answer: Answer::Skip,
            for_all: false,
        },
    );
    let end = rec.wait_end(id);
    assert_eq!(end.state, JobState::Done);
    assert_eq!(names_in(d.path()), ["a.txt", "b2.txt"]);
    let summary = end.summary.unwrap();
    assert_eq!((summary.items_done, summary.items_skipped), (1, 1));
}

#[test]
fn pausing_a_batch_never_parks_its_items() {
    let d = tempfile::tempdir().unwrap();
    let renames: Vec<(PathBuf, String)> = (0..50)
        .map(|i| {
            let path = d.path().join(format!("f{i}.txt"));
            fs::write(&path, "x").unwrap();
            (path, format!("g{i}.txt"))
        })
        .collect();
    let queue = Arc::new(Queue::new(|_| false));
    let rec = Recorder::new();
    // A pause would hold the items under temporary names until Go on, or forever if
    // Files quit meanwhile: the batch doesn't stop for one. Pressed from the job's own
    // thread as it starts running, the pause is there before any item moves, however
    // fast or slow the machine.
    let pauser = Arc::clone(&queue);
    let sink = rec.sink_with(move |p| {
        if p.state == JobState::Running {
            pauser.pause(p.job);
        }
    });
    let id = queue.start(Box::new(BatchRenameJob::new(renames)), sink);
    let end = rec.wait_end(id);
    assert_eq!(end.state, JobState::Done);
    assert!(!rec.states(id).contains(&JobState::Paused));
    let names = names_in(d.path());
    assert_eq!(names.len(), 50);
    assert!(
        names.iter().all(|n| n.starts_with('g')),
        "{:?}",
        &names[..3]
    );
}

#[test]
fn what_kept_its_name_is_named_at_the_end() {
    let d = tempfile::tempdir().unwrap();
    // Gone before the batch reached it.
    let gone = d.path().join("gone.txt");
    let b = d.path().join("b.txt");
    fs::write(&b, "B").unwrap();
    let job = BatchRenameJob::new(vec![
        (gone, "x.txt".to_owned()),
        (b.clone(), "c.txt".to_owned()),
    ]);
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let id = queue.start(Box::new(job), rec.sink());
    let end = rec.wait_end(id);
    assert_eq!(end.state, JobState::Done);
    assert_eq!(names_in(d.path()), ["c.txt"]);
    let note = end.error.expect("the end note names what kept its name");
    assert!(
        note.message.starts_with("“gone.txt” kept its name."),
        "{}",
        note.message
    );
}

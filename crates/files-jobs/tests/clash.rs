//! Clashes (Task 3.3, DESIGN Part II `ops.ask:<job>`): a taken name asks Replace, Skip,
//! Keep both or Merge; "for all remaining clashes" holds for the rest of the job; a copy
//! into its own folder lands beside the original; Wait tries again by itself.

mod common;

use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::thread;
use std::time::Duration;

use common::{Recorder, ended};
use files_core::ErrorCode;
use files_jobs::{
    Answer, AnswerDto, CopyEnv, CopyJob, CopyMode, JobProgress, JobState, Question, Queue,
};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Everything under `dir`, relative and sorted: files with their text, folders ending in
/// a backslash.
fn tree(dir: &Path) -> Vec<(String, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            if path.is_dir() {
                out.push((format!("{rel}\\"), String::new()));
                walk(root, &path, out);
            } else {
                out.push((rel, fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

fn entry(name: &str, text: &str) -> (String, String) {
    (name.to_owned(), text.to_owned())
}

/// Runs `job`, answering its questions in turn from `answers`: its last progress and
/// every question it asked.
fn finish(job: CopyJob, answers: &[AnswerDto]) -> (JobProgress, Vec<Question>) {
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let id = queue.start(Box::new(job), rec.sink());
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
        let Some(answer) = answers.get(asked.len()) else {
            panic!("the job asked one more question than expected: {question:?}");
        };
        asked.push(question);
        queue.answer(id, seq, *answer);
    }
}

fn once(answer: Answer) -> AnswerDto {
    AnswerDto {
        answer,
        for_all: false,
    }
}

fn clash_names(asked: &[Question]) -> Vec<(String, bool)> {
    asked
        .iter()
        .map(|q| match q {
            Question::Clash { source, target } => {
                assert_eq!(source.name, target.name);
                (source.name.clone(), source.is_dir)
            }
            other => panic!("asked {other:?}"),
        })
        .collect()
}

#[test]
fn merge_combines_folders_and_asks_per_file() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("tree/a.txt"), "alpha");
    write(&src.path().join("tree/b.txt"), "new beta");
    write(&dst.path().join("tree/b.txt"), "old beta");
    write(&dst.path().join("tree/c.txt"), "gamma");

    let job = CopyJob::new(
        vec![src.path().join("tree")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let (last, asked) = finish(job, &[once(Answer::Merge), once(Answer::Skip)]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        clash_names(&asked),
        [("tree".to_owned(), true), ("b.txt".to_owned(), false)]
    );
    assert_eq!(
        tree(dst.path()),
        [
            entry("tree\\", ""),
            entry("tree\\a.txt", "alpha"),
            entry("tree\\b.txt", "old beta"),
            entry("tree\\c.txt", "gamma"),
        ]
    );
}

#[test]
fn answer_for_all_is_reused_in_the_same_job() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for name in ["a.txt", "b.txt", "c.txt"] {
        write(&src.path().join(name), "new");
        write(&dst.path().join(name), "old");
    }
    let job = CopyJob::new(
        ["a.txt", "b.txt", "c.txt"]
            .map(|n| src.path().join(n))
            .to_vec(),
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let keep_both_for_all = AnswerDto {
        answer: Answer::KeepBoth,
        for_all: true,
    };
    let (last, asked) = finish(job, &[keep_both_for_all]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked.len(), 1);
    assert_eq!(
        tree(dst.path()),
        [
            entry("a (2).txt", "new"),
            entry("a.txt", "old"),
            entry("b (2).txt", "new"),
            entry("b.txt", "old"),
            entry("c (2).txt", "new"),
            entry("c.txt", "old"),
        ]
    );
}

#[test]
fn replace_puts_the_new_file_in_place() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("a.txt"), "new");
    write(&dst.path().join("a.txt"), "old");
    let job = CopyJob::new(
        vec![src.path().join("a.txt")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let (last, asked) = finish(job, &[once(Answer::Replace)]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked.len(), 1);
    assert_eq!(tree(dst.path()), [entry("a.txt", "new")]);
}

#[test]
fn a_folder_kept_both_takes_its_contents_to_the_new_name() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("tree/a.txt"), "alpha");
    write(&src.path().join("tree/sub/b.txt"), "beta");
    write(&dst.path().join("tree/a.txt"), "old");
    let job = CopyJob::new(
        vec![src.path().join("tree")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let (last, asked) = finish(job, &[once(Answer::KeepBoth)]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked.len(), 1);
    assert_eq!(
        tree(dst.path()),
        [
            entry("tree (2)\\", ""),
            entry("tree (2)\\a.txt", "alpha"),
            entry("tree (2)\\sub\\", ""),
            entry("tree (2)\\sub\\b.txt", "beta"),
            entry("tree\\", ""),
            entry("tree\\a.txt", "old"),
        ]
    );
}

#[test]
fn copying_into_its_own_folder_lands_beside_it() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("a.txt"), "alpha");
    for _ in 0..2 {
        let job = CopyJob::new(
            vec![dir.path().join("a.txt")],
            dir.path().to_path_buf(),
            CopyMode::Copy,
        );
        let (last, asked) = finish(job, &[]);
        assert_eq!(last.state, JobState::Done, "{:?}", last.error);
        assert!(asked.is_empty(), "asked {asked:?}");
    }
    assert_eq!(
        tree(dir.path()),
        [
            entry("a - Copy (2).txt", "alpha"),
            entry("a - Copy.txt", "alpha"),
            entry("a.txt", "alpha"),
        ]
    );
}

#[test]
fn moving_onto_a_file_within_a_volume_asks_and_replaces() {
    let root = tempfile::tempdir().unwrap();
    write(&root.path().join("from/a.txt"), "new");
    write(&root.path().join("to/a.txt"), "old");
    let job = CopyJob::new(
        vec![root.path().join("from/a.txt")],
        root.path().join("to"),
        CopyMode::Move,
    );
    let (last, asked) = finish(job, &[once(Answer::Replace)]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(clash_names(&asked), [("a.txt".to_owned(), false)]);
    assert_eq!(
        tree(root.path()),
        [
            entry("from\\", ""),
            entry("to\\", ""),
            entry("to\\a.txt", "new")
        ]
    );
}

#[test]
fn moving_a_folder_onto_one_within_a_volume_merges() {
    let root = tempfile::tempdir().unwrap();
    write(&root.path().join("from/tree/a.txt"), "alpha");
    write(&root.path().join("from/tree/sub/b.txt"), "beta");
    write(&root.path().join("to/tree/c.txt"), "gamma");
    let job = CopyJob::new(
        vec![root.path().join("from/tree")],
        root.path().join("to"),
        CopyMode::Move,
    );
    let (last, asked) = finish(job, &[once(Answer::Merge)]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(clash_names(&asked), [("tree".to_owned(), true)]);
    assert_eq!(
        tree(root.path()),
        [
            entry("from\\", ""),
            entry("to\\", ""),
            entry("to\\tree\\", ""),
            entry("to\\tree\\a.txt", "alpha"),
            entry("to\\tree\\c.txt", "gamma"),
            entry("to\\tree\\sub\\", ""),
            entry("to\\tree\\sub\\b.txt", "beta"),
        ]
    );
}

#[test]
fn skip_for_all_failures_skips_the_rest_without_asking() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let names = ["a.txt", "b.txt", "c.txt"];
    for name in names {
        write(&src.path().join(name), name);
    }
    // Every copy is checked and fails, as if each came out different.
    let env = CopyEnv {
        verify: |_, _, _| Err(std::io::Error::other("different")),
        ..CopyEnv::default()
    };
    let job = CopyJob::new(
        names.map(|n| src.path().join(n)).to_vec(),
        dst.path().to_path_buf(),
        CopyMode::Copy,
    )
    .with_env(env);
    let skip_all = AnswerDto {
        answer: Answer::Skip,
        for_all: true,
    };
    let (last, asked) = finish(job, &[skip_all]);
    assert_eq!(last.state, JobState::Done);
    assert_eq!(asked.len(), 1);
    assert_eq!(last.summary.unwrap().items_skipped, 3);
}

#[test]
fn wait_tries_again_by_itself_until_the_file_is_free() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = src.path().join("a.txt");
    write(&file, "alpha");
    // Another program holds it with no sharing at all.
    let held = OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&file)
        .unwrap();

    let job = CopyJob::new(vec![file.clone()], dst.path().to_path_buf(), CopyMode::Copy);
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let id = queue.start(Box::new(job), rec.sink());
    let asked = rec.wait_state(id, JobState::WaitingForAnswer);
    match asked.question {
        Some(Question::Failed { error, .. }) => {
            assert_eq!(error.code, ErrorCode::InUse);
            assert!(error.retryable);
        }
        other => panic!("asked {other:?}"),
    }
    queue.answer(id, asked.seq, once(Answer::Wait));
    thread::sleep(Duration::from_millis(300));
    drop(held);

    let last = rec.wait_end(id);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        rec.states(id)
            .iter()
            .filter(|s| **s == JobState::WaitingForAnswer)
            .count(),
        1
    );
    assert_eq!(
        fs::read_to_string(dst.path().join("a.txt")).unwrap(),
        "alpha"
    );
}

#[test]
fn an_answer_meant_for_an_earlier_question_is_dropped() {
    // Two files onto two older ones ask twice. A second Replace sent for the first
    // question (a held key, a double click) must not answer the second, unseen.
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for name in ["a.txt", "b.txt"] {
        write(&src.path().join(name), "new");
        write(&dst.path().join(name), "old");
    }
    let job = CopyJob::new(
        vec![src.path().join("a.txt"), src.path().join("b.txt")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let id = queue.start(Box::new(job), rec.sink());
    let first = rec.wait_state(id, JobState::WaitingForAnswer);
    queue.answer(id, first.seq, once(Answer::Replace));
    let second = rec.wait_after(id, first.seq, |p| p.state == JobState::WaitingForAnswer);
    queue.answer(id, first.seq, once(Answer::Replace));
    thread::sleep(Duration::from_millis(200));
    assert_eq!(rec.last_state(id), Some(JobState::WaitingForAnswer));

    queue.answer(id, second.seq, once(Answer::Skip));
    let last = rec.wait_end(id);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(fs::read_to_string(dst.path().join("a.txt")).unwrap(), "new");
    assert_eq!(fs::read_to_string(dst.path().join("b.txt")).unwrap(), "old");
}

#[test]
fn replace_takes_a_read_only_target() {
    // Final review I9: MoveFileExW refuses to replace a read-only file, administrators
    // too, so Replace clears the attribute once the copy is checked.
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("a.txt"), "new");
    let target = dst.path().join("a.txt");
    write(&target, "old");
    let mut read_only = fs::metadata(&target).unwrap().permissions();
    read_only.set_readonly(true);
    fs::set_permissions(&target, read_only).unwrap();

    let job = CopyJob::new(
        vec![src.path().join("a.txt")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let (last, _) = finish(job, &[once(Answer::Replace)]);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(fs::read_to_string(&target).unwrap(), "new");
}

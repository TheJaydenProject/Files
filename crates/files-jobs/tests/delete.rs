//! Delete (Task 3.4, DESIGN D-16): to the Recycle Bin, checked per location so nothing
//! the bin can't take is deleted for good unasked, or permanently, never following a link.

mod common;

use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

use common::{Recorder, ended};
use files_core::ErrorCode;
use files_jobs::{Answer, AnswerDto, DeleteEnv, DeleteJob, JobProgress, JobState, Question, Queue};
use files_win::{BinItem, DriveKind, Recycled};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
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

/// Runs `job`, answering each question with Skip: its last progress and what it asked.
fn finish(job: DeleteJob) -> (JobProgress, Vec<Question>) {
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
        asked.push(p.question.expect("a waiting job has a question"));
        queue.answer(
            id,
            seq,
            AnswerDto {
                answer: Answer::Skip,
                for_all: false,
            },
        );
    }
}

/// A bin that only pretends: it removes the file and says where it would be.
fn pretend_bin(path: &Path) -> io::Result<Recycled> {
    fs::remove_file(path)?;
    Ok(Recycled::Bin(BinItem {
        original: path.to_path_buf(),
        in_bin: path.with_extension("in-bin"),
    }))
}

#[test]
fn a_bin_delete_sends_each_item_to_the_bin() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    write(&a, "a");
    write(&b, "b");
    let env = DeleteEnv {
        drive_kind: |_| DriveKind::Fixed,
        recycle: pretend_bin,
    };
    let (last, asked) = finish(DeleteJob::to_bin(vec![a.clone(), b.clone()]).with_env(env));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(asked.is_empty(), "asked {asked:?}");
    assert!(!a.exists() && !b.exists());
    assert_eq!(last.summary.unwrap().items_done, 2);
}

#[test]
fn an_item_the_bin_cant_take_is_asked_about_and_kept() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    write(&file, "a");
    let env = DeleteEnv {
        drive_kind: |_| DriveKind::Removable,
        recycle: |_| panic!("the bin was asked for an item it can't take"),
    };
    let (last, asked) = finish(DeleteJob::to_bin(vec![file.clone()]).with_env(env));
    assert_eq!(last.state, JobState::Done);
    match asked.as_slice() {
        [Question::Failed { item, error }] => {
            assert_eq!(item, "a.txt");
            assert_eq!(error.code, ErrorCode::Unsupported);
            assert!(error.message.contains("recycle bin"), "{}", error.message);
        }
        other => panic!("asked {other:?}"),
    }
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "a",
        "nothing deleted for good"
    );
}

#[test]
fn a_warning_answered_no_keeps_the_item() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.txt");
    write(&file, "a");
    let env = DeleteEnv {
        drive_kind: |_| DriveKind::Fixed,
        recycle: |_| Ok(Recycled::Kept),
    };
    let (last, _) = finish(DeleteJob::to_bin(vec![file.clone()]).with_env(env));
    assert_eq!(last.state, JobState::Done);
    assert_eq!(last.summary.unwrap().items_skipped, 1);
    assert!(file.exists());
}

#[test]
fn a_permanent_delete_removes_trees_and_never_follows_a_link() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir.path().join("tree/a.txt"), "a");
    write(&dir.path().join("tree/sub/b.txt"), "b");
    let kept = dir.path().join("kept");
    write(&kept.join("k.txt"), "keep me");
    junction(&dir.path().join("tree").join("link"), &kept);

    let (last, asked) = finish(DeleteJob::permanently(vec![dir.path().join("tree")]));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(asked.is_empty(), "asked {asked:?}");
    assert!(!dir.path().join("tree").exists());
    assert_eq!(fs::read_to_string(kept.join("k.txt")).unwrap(), "keep me");
}

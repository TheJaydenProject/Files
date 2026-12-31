//! Universal undo (Task 3.6, DESIGN B-8 and 8.5): every operation kind undoes after the
//! journal is opened again, as after a restart, and undo refuses to destroy a change made
//! since.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use std::sync::Arc;

use files_core::ErrorCode;
use files_jobs::{
    Answer, AnswerDto, BinItemRecord, CopyJob, CopyMode, Created, DeleteEnv, DeleteJob, JobState,
    JobWork, Journal, Moved, OpRecord, Queue, UndoPlan, UndoStep, undo,
};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn op(kind: &str, at: i64) -> OpRecord {
    OpRecord {
        kind: kind.to_owned(),
        state: "done".to_owned(),
        started_ms: at,
        finished_ms: at,
        items: 1,
        done: 1,
        skipped: 0,
        failed: None,
        summary: String::new(),
    }
}

/// Records `step`, opens the journal again, and undoes its newest step.
fn record_reopen_undo(dir: &Path, step: UndoStep) -> Result<UndoPlan, files_core::IpcError> {
    let db = dir.join("journal.db");
    Journal::open(&db)
        .unwrap()
        .record(&op("test", 1), &[step])
        .unwrap();
    let journal = Journal::open(&db).unwrap();
    let (id, newest) = journal.newest_undoable().unwrap().expect("a step to undo");
    let plan = undo(&newest)?;
    journal.mark_undone(id).unwrap();
    assert_eq!(journal.newest_undoable().unwrap(), None);
    Ok(plan)
}

#[test]
fn the_journals_write_ahead_log_stays_near_a_megabyte() {
    // NFR-16: the data folder stays under 5 MB. A checkpoint resets the WAL but leaves its
    // file at its high-water mark, while Files runs and after it's killed, unless limited.
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("journal.db");
    let journal = Journal::open(&db).unwrap();
    let mut biggest = 0;
    for at in 0..1_500 {
        let op = OpRecord {
            summary: "x".repeat(4_000),
            ..op("copy", at)
        };
        journal.record(&op, &[]).unwrap();
        let wal = fs::metadata(dir.path().join("journal.db-wal")).map_or(0, |m| m.len());
        biggest = biggest.max(wal);
    }
    assert!(
        biggest <= 1_600_000,
        "the WAL grew to {biggest} bytes while the journal was open"
    );
}

#[test]
fn pruning_keeps_only_what_finished_jobs_shows_and_can_still_undo() {
    // NFR-16: the history behind Finished jobs grew without end, and the file with it.
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("journal.db");
    let journal = Journal::open(&db).unwrap();
    for at in 0..1_000 {
        let op = OpRecord {
            summary: "x".repeat(4_000),
            ..op("rename", at)
        };
        let step = UndoStep::Rename {
            from: dir.path().join(format!("{at}.a")),
            to: dir.path().join(format!("{at}.b")),
        };
        journal.record(&op, &[step]).unwrap();
    }
    // The 10 newest steps stay undoable; Finished jobs lists the 200 newest jobs.
    journal.prune(30, 10, 1_000).unwrap();
    let kept = journal.finished(10_000).unwrap();
    assert_eq!(kept.len(), files_jobs::FINISHED_KEPT as usize);
    assert_eq!(kept[0].1.started_ms, 999);
    drop(journal);
    let size = fs::metadata(&db).unwrap().len();
    assert!(size <= 1_500_000, "journal.db stayed at {size} bytes");
}

#[test]
fn a_rename_undoes_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("a.txt"), dir.path().join("b.txt"));
    write(&to, "a");
    let plan = record_reopen_undo(
        dir.path(),
        UndoStep::Rename {
            from: from.clone(),
            to: to.clone(),
        },
    );
    assert_eq!(plan.unwrap(), UndoPlan::Done);
    assert!(from.exists() && !to.exists());
}

#[test]
fn a_move_undoes_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to) = (dir.path().join("x/a.txt"), dir.path().join("y/a.txt"));
    write(&to, "a");
    fs::create_dir_all(from.parent().unwrap()).unwrap();
    let step = UndoStep::Move {
        moved: vec![Moved {
            from: from.clone(),
            to: to.clone(),
        }],
    };
    assert_eq!(
        record_reopen_undo(dir.path(), step).unwrap(),
        UndoPlan::Done
    );
    assert!(from.exists() && !to.exists());
}

#[test]
fn a_step_being_undone_isnt_undone_again_until_that_undo_ends() {
    // Ctrl+Z again while an undo's jobs still run would take the same newest step, not
    // yet marked undone, and start it a second time.
    let journal = Journal::in_memory().unwrap();
    let step = UndoStep::MakeFolder {
        path: PathBuf::from(r"C:\x\New folder"),
    };
    journal.record(&op("mkdir", 1), &[step]).unwrap();
    let (id, _) = journal.newest_undoable().unwrap().expect("a step to undo");
    assert!(journal.claim_undo(id), "the first Ctrl+Z starts its undo");
    assert!(!journal.claim_undo(id), "the second waits for it");
    journal.release_undo(id);
    assert!(
        journal.claim_undo(id),
        "an undo that ended without finishing can be tried again"
    );
}

#[test]
fn a_move_whose_undo_stopped_part_way_undoes_the_rest() {
    // An undo that put some items back and then stopped (a file held open, its move job
    // cancelled) is tried again: what's back stays, and the rest goes back.
    let dir = tempfile::tempdir().unwrap();
    let (from_a, to_a) = (dir.path().join("x/a.txt"), dir.path().join("y/a.txt"));
    let (from_b, to_b) = (dir.path().join("x/b.txt"), dir.path().join("y/b.txt"));
    write(&from_a, "a");
    write(&to_b, "b");
    let step = UndoStep::Move {
        moved: vec![
            Moved {
                from: from_a.clone(),
                to: to_a.clone(),
            },
            Moved {
                from: from_b.clone(),
                to: to_b.clone(),
            },
        ],
    };
    assert_eq!(undo(&step).unwrap(), UndoPlan::Done);
    assert!(from_a.exists() && !to_a.exists(), "a stays back");
    assert!(from_b.exists() && !to_b.exists(), "b goes back too");
}

#[test]
fn a_copy_undoes_by_sending_what_it_made_to_the_bin() {
    let dir = tempfile::tempdir().unwrap();
    let made = dir.path().join("a.txt");
    write(&made, "copy");
    let step = UndoStep::Copy {
        created: vec![Created::of(&made).unwrap()],
    };
    assert_eq!(
        record_reopen_undo(dir.path(), step).unwrap(),
        UndoPlan::ToBin(vec![made.clone()])
    );
    assert!(made.exists(), "undo plans; the bin job does the sending");
}

#[test]
fn a_new_folder_undoes_to_the_bin_while_it_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("New folder");
    fs::create_dir(&folder).unwrap();
    let step = UndoStep::MakeFolder {
        path: folder.clone(),
    };
    assert_eq!(
        record_reopen_undo(dir.path(), step.clone()).unwrap(),
        UndoPlan::ToBin(vec![folder.clone()])
    );
    write(&folder.join("kept.txt"), "mine");
    let refused = undo(&step).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Invalid);
    assert!(
        refused.message.contains("isn't empty"),
        "{}",
        refused.message
    );
}

#[test]
fn a_delete_to_the_bin_undoes_by_putting_the_item_back() {
    let dir = tempfile::tempdir().unwrap();
    let original = dir.path().join("docs/a.txt");
    let bin = dir.path().join("bin");
    let in_bin = bin.join("$RAB12CD.txt");
    let record = bin.join("$IAB12CD.txt");
    write(&in_bin, "binned");
    write(&record, "the bin's record");
    let step = UndoStep::Bin {
        items: vec![BinItemRecord {
            original: original.clone(),
            in_bin: in_bin.clone(),
        }],
    };
    assert_eq!(
        record_reopen_undo(dir.path(), step).unwrap(),
        UndoPlan::Done
    );
    assert_eq!(fs::read_to_string(&original).unwrap(), "binned");
    assert!(!in_bin.exists() && !record.exists());
}

#[test]
fn undo_refuses_when_target_changed_since() {
    let dir = tempfile::tempdir().unwrap();
    let made = dir.path().join("a.txt");
    write(&made, "copy");
    let step = UndoStep::Copy {
        created: vec![Created::of(&made).unwrap()],
    };
    // Someone edits the copy afterwards.
    std::thread::sleep(std::time::Duration::from_millis(20));
    fs::write(&made, "copy, edited since").unwrap();
    let refused = undo(&step).unwrap_err();
    assert_eq!(refused.code, ErrorCode::Invalid);
    assert!(
        refused.message.contains("changed since"),
        "{}",
        refused.message
    );
    assert_eq!(fs::read_to_string(&made).unwrap(), "copy, edited since");
}

#[test]
fn undo_refuses_a_rename_renamed_again_since() {
    let dir = tempfile::tempdir().unwrap();
    let (from, to, again) = (
        dir.path().join("a.txt"),
        dir.path().join("b.txt"),
        dir.path().join("c.txt"),
    );
    write(&again, "a");
    let refused = undo(&UndoStep::Rename {
        from: from.clone(),
        to,
    })
    .unwrap_err();
    assert_eq!(refused.code, ErrorCode::Invalid);
    assert!(
        refused.message.contains("isn't there"),
        "{}",
        refused.message
    );
    assert!(again.exists() && !from.exists());
}

#[test]
fn prune_keeps_the_limits() {
    let dir = tempfile::tempdir().unwrap();
    let journal = Journal::open(&dir.path().join("journal.db")).unwrap();
    const DAY_MS: i64 = 86_400_000;
    let now = 100 * DAY_MS;
    for (i, age_days) in [40, 31, 10, 3, 2, 1].into_iter().enumerate() {
        let at = now - age_days * DAY_MS;
        let step = UndoStep::MakeFolder {
            path: PathBuf::from(format!(r"C:\made\{i}")),
        };
        journal.record(&op("new folder", at), &[step]).unwrap();
    }
    journal.prune(30, 3, now).unwrap();
    // Older than 30 days goes, and of the rest only the newest 3 stay.
    let left: Vec<PathBuf> = std::iter::from_fn(|| {
        let (id, step) = journal.newest_undoable().unwrap()?;
        journal.mark_undone(id).unwrap();
        match step {
            UndoStep::MakeFolder { path } => Some(path),
            other => panic!("{other:?}"),
        }
    })
    .collect();
    assert_eq!(
        left,
        ["5", "4", "3"].map(|i| PathBuf::from(format!(r"C:\made\{i}")))
    );
}

/// Runs a job that asks nothing to its end.
fn run_to_end(job: Box<dyn JobWork>) -> JobState {
    let queue = Queue::new(|_| false);
    let (tx, rx) = std::sync::mpsc::channel();
    queue.start(
        job,
        Arc::new(move |p: files_jobs::JobProgress| {
            if p.state == JobState::WaitingForAnswer {
                panic!("the job asked {:?}", p.question);
            }
            if matches!(
                p.state,
                JobState::Done | JobState::Failed | JobState::Cancelled
            ) {
                let _ = tx.send(p.state);
            }
        }),
    );
    let _ = (
        Answer::Skip,
        AnswerDto {
            answer: Answer::Skip,
            for_all: false,
        },
    );
    rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap()
}

#[test]
fn a_copy_job_records_what_it_made() {
    let (src, dst, home) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    write(&src.path().join("a.txt"), "a");
    write(&src.path().join("tree/b.txt"), "b");
    let journal = Arc::new(Journal::open(&home.path().join("journal.db")).unwrap());
    let job = CopyJob::new(
        vec![src.path().join("a.txt"), src.path().join("tree")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    )
    .journal(Arc::clone(&journal));
    assert_eq!(run_to_end(Box::new(job)), JobState::Done);
    let (_, step) = journal
        .newest_undoable()
        .unwrap()
        .expect("the copy was recorded");
    let UndoStep::Copy { created } = step else {
        panic!("{step:?}")
    };
    let paths: Vec<PathBuf> = created.into_iter().map(|c| c.path).collect();
    assert_eq!(paths, [dst.path().join("a.txt"), dst.path().join("tree")]);
}

#[test]
fn a_move_job_records_where_each_item_went() {
    let (root, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&root.path().join("from/a.txt"), "a");
    fs::create_dir(root.path().join("to")).unwrap();
    let journal = Arc::new(Journal::open(&home.path().join("journal.db")).unwrap());
    let job = CopyJob::new(
        vec![root.path().join("from/a.txt")],
        root.path().join("to"),
        CopyMode::Move,
    )
    .journal(Arc::clone(&journal));
    assert_eq!(run_to_end(Box::new(job)), JobState::Done);
    let (_, step) = journal
        .newest_undoable()
        .unwrap()
        .expect("the move was recorded");
    assert_eq!(
        step,
        UndoStep::Move {
            moved: vec![Moved {
                from: root.path().join("from/a.txt"),
                to: root.path().join("to/a.txt")
            }]
        }
    );
}

#[test]
fn a_bin_delete_records_where_each_item_went() {
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = dir.path().join("a.txt");
    write(&file, "a");
    let journal = Arc::new(Journal::open(&home.path().join("journal.db")).unwrap());
    let env = DeleteEnv {
        drive_kind: |_| files_win::DriveKind::Fixed,
        recycle: |path| {
            fs::remove_file(path)?;
            Ok(files_win::Recycled::Bin(files_win::BinItem {
                original: path.to_path_buf(),
                in_bin: path.with_extension("in-bin"),
            }))
        },
    };
    let job = DeleteJob::to_bin(vec![file.clone()])
        .with_env(env)
        .journal(Arc::clone(&journal));
    assert_eq!(run_to_end(Box::new(job)), JobState::Done);
    let (_, step) = journal
        .newest_undoable()
        .unwrap()
        .expect("the delete was recorded");
    assert_eq!(
        step,
        UndoStep::Bin {
            items: vec![BinItemRecord {
                original: file.clone(),
                in_bin: file.with_extension("in-bin")
            }]
        }
    );
}

#[test]
fn finished_jobs_come_newest_first_with_how_they_went() {
    let journal = Journal::in_memory().unwrap();
    journal.record(&op("copy", 10), &[]).unwrap();
    let failed = OpRecord {
        state: "failed".to_owned(),
        failed: Some("Windows refused access.".to_owned()),
        summary: "“a.txt” and 2 more".to_owned(),
        ..op("move", 20)
    };
    journal.record(&failed, &[]).unwrap();

    let listed = journal.finished(10).unwrap();
    let kinds: Vec<&str> = listed.iter().map(|(_, r)| r.kind.as_str()).collect();
    assert_eq!(kinds, ["move", "copy"]);
    assert_eq!(listed[0].1, failed);
    assert!(listed[0].0 > listed[1].0, "ids rise with each job");
    assert_eq!(journal.finished(1).unwrap().len(), 1);
}

#[test]
fn undo_of_a_copied_folder_refuses_when_a_file_inside_changed() {
    // Final review I10: the folder's own time says nothing of an edit deep inside.
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("proj");
    write(&copied.join("deep").join("notes.txt"), "as copied");
    let made = Created::of(&copied).unwrap();
    write(
        &copied.join("deep").join("notes.txt"),
        "edited since, by you",
    );

    let refused = record_reopen_undo(
        dir.path(),
        UndoStep::Copy {
            created: vec![made],
        },
    );
    let refusal = refused.expect_err("an edited copy isn't taken back");
    assert!(refusal.message.contains("“proj”"), "{}", refusal.message);
    assert!(copied.join("deep").join("notes.txt").exists());
}

#[test]
fn undo_of_a_copied_folder_left_alone_takes_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let copied = dir.path().join("proj");
    write(&copied.join("deep").join("notes.txt"), "as copied");
    let made = Created::of(&copied).unwrap();

    let plan = record_reopen_undo(
        dir.path(),
        UndoStep::Copy {
            created: vec![made],
        },
    )
    .unwrap();
    assert_eq!(plan, UndoPlan::ToBin(vec![copied]));
}

#[test]
fn unfinished_copies_are_remembered_until_they_end() {
    // Final review I8: a copy that never ended (Files was killed) leaves its target
    // known, so the next start can look there for partial files.
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("journal.db");
    let journal = Journal::open(&db).unwrap();
    let first = journal.begin_copy(Path::new(r"D:\target")).unwrap();
    let second = journal.begin_copy(Path::new(r"E:\other")).unwrap();
    journal.end_copy(first).unwrap();
    drop(journal);

    let journal = Journal::open(&db).unwrap();
    assert_eq!(
        journal.copies_left().unwrap(),
        vec![PathBuf::from(r"E:\other")]
    );
    let _ = second;
    journal.forget_copies_left().unwrap();
    assert!(journal.copies_left().unwrap().is_empty());
}

#[test]
fn a_finished_copy_leaves_no_record_of_running() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("a.txt"), "a");
    let journal = Arc::new(Journal::in_memory().unwrap());
    let job = CopyJob::new(
        vec![src.path().join("a.txt")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    )
    .journal(Arc::clone(&journal));
    let queue = Queue::new(|_| false);
    let rec = common::Recorder::new();
    let id = queue.start(Box::new(job), rec.sink());
    assert_eq!(rec.wait_end(id).state, JobState::Done);
    assert!(journal.copies_left().unwrap().is_empty());
}

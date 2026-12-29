//! Syncing two folders (Task 6.8, DESIGN B-15): the trees compared, the copies made as one
//! job, the older files replaced kept in the Recycle Bin, and one undo for the lot.

mod common;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use common::{Recorder, ended};
use files_core::ErrorCode;
use files_jobs::{
    Answer, AnswerDto, CompareBy, JobProgress, JobState, Journal, Question, Queue, SyncDirection,
    SyncEnv, SyncJob, UndoPlan, UndoStep, compare, list_tree, sync_plan, undo,
};
use files_win::{BinItem, DriveKind, Recycled};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Sets `path`'s modified time `ago` before now.
fn age(path: &Path, ago: Duration) {
    let file = fs::File::options().write(true).open(path).unwrap();
    file.set_modified(SystemTime::now() - ago).unwrap();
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

/// A bin that only pretends: it moves the file into a `bin` folder beside the two synced
/// folders and says it is there.
fn pretend_bin(path: &Path) -> io::Result<Recycled> {
    let bin = path.ancestors().nth(2).unwrap().join("bin");
    fs::create_dir_all(&bin)?;
    let in_bin = bin.join(format!("$R{}", path.file_name().unwrap().to_string_lossy()));
    fs::rename(path, &in_bin)?;
    Ok(Recycled::Bin(BinItem {
        original: path.to_path_buf(),
        in_bin,
    }))
}

fn on_fixed_drive(env: SyncEnv) -> SyncEnv {
    SyncEnv {
        drive_kind: |_| DriveKind::Fixed,
        recycle: pretend_bin,
        ..env
    }
}

/// Runs `job`, answering each question with Skip: its last progress and what it asked.
fn finish(job: SyncJob) -> (JobProgress, Vec<Question>) {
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

const BY_SIZE_AND_DATE: CompareBy = CompareBy {
    size: true,
    date: true,
    contents: false,
};

/// The left-to-right plan for two folders, as compare and sync_plan make it.
fn plan_of(left: &Path, right: &Path) -> Vec<files_jobs::SyncAction> {
    let rows = compare(
        &list_tree(left, true, true, 1000).unwrap(),
        &list_tree(right, true, true, 1000).unwrap(),
        BY_SIZE_AND_DATE,
        None,
        &mut |_| None,
    );
    sync_plan(&rows, SyncDirection::LeftToRight)
}

#[test]
fn a_tree_lists_its_entries_by_path_without_following_links() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("root");
    write(&root.join("a.txt"), "aa");
    write(&root.join(r"docs\deep\b.txt"), "bbb");
    write(&root.join(".hidden-ish.txt"), "c");
    let hidden = root.join("secret.txt");
    write(&hidden, "s");
    files_win::set_attributes(&hidden, 0x2).unwrap();
    let elsewhere = dir.path().join("elsewhere");
    write(&elsewhere.join("far.txt"), "far");
    junction(&root.join("link"), &elsewhere);
    let mut listed: Vec<String> = list_tree(&root, true, true, 100)
        .unwrap()
        .into_iter()
        .map(|e| {
            format!(
                "{} {}",
                e.path,
                if e.is_dir {
                    "folder".to_owned()
                } else {
                    e.size.to_string()
                }
            )
        })
        .collect();
    listed.sort();
    assert_eq!(
        listed,
        [
            ".hidden-ish.txt 1",
            "a.txt 2",
            "docs folder",
            r"docs\deep folder",
            r"docs\deep\b.txt 3",
            "secret.txt 1",
        ]
    );
    // What isn't shown isn't compared.
    let shown: Vec<String> = list_tree(&root, false, true, 100)
        .unwrap()
        .into_iter()
        .map(|e| e.path)
        .collect();
    assert!(!shown.contains(&"secret.txt".to_owned()), "{shown:?}");
    // Too many to compare at once is said, not hung on.
    let refused = list_tree(&root, true, true, 3).unwrap_err();
    assert_eq!(refused.code, ErrorCode::TooBig);
    assert_eq!(
        refused.message,
        "“root” holds more than 3 items, more than Files compares at once."
    );
}

#[test]
fn the_journal_keeps_when_each_pair_was_last_synced() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("journal.db");
    let journal = Journal::open(&db).unwrap();
    let (a, b) = (Path::new(r"C:\Work\Left"), Path::new(r"D:\Backup\Right\"));
    assert_eq!(journal.synced(a, b).unwrap(), None);
    journal.set_synced(a, b, 1_000).unwrap();
    journal.set_synced(a, b, 2_000).unwrap();
    // Either way round, in any case, after a restart.
    let journal = Journal::open(&db).unwrap();
    assert_eq!(
        journal
            .synced(Path::new(r"d:\backup\right"), Path::new(r"c:\work\left"))
            .unwrap(),
        Some(2_000)
    );
    assert_eq!(journal.synced(a, Path::new(r"D:\Other")).unwrap(), None);
}

#[test]
fn a_sync_copies_and_replaces_as_one_job_and_one_undo_reverses_it() {
    let dir = tempfile::tempdir().unwrap();
    let (left, right) = (dir.path().join("left"), dir.path().join("right"));
    write(&right.join("newer.txt"), "right, older");
    age(&right.join("newer.txt"), Duration::from_secs(3600));
    write(&left.join("newer.txt"), "left, newer one");
    write(&left.join("new.txt"), "new");
    write(&left.join(r"pack\a.txt"), "a");
    write(&left.join(r"pack\inner\b.txt"), "bb");
    let plan = plan_of(&left, &right);
    assert_eq!(plan.len(), 3, "{plan:?}");
    let journal = Arc::new(Journal::open(&dir.path().join("journal.db")).unwrap());
    let before = files_jobs::now_ms();
    let job = SyncJob::new(left.clone(), right.clone(), plan)
        .with_env(on_fixed_drive(SyncEnv::default()))
        .journal(Arc::clone(&journal));
    let (last, asked) = finish(job);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(asked.is_empty(), "asked {asked:?}");
    assert_eq!(last.summary.unwrap().items_done, 3);
    assert_eq!(fs::read_to_string(right.join("new.txt")).unwrap(), "new");
    assert_eq!(
        fs::read_to_string(right.join("newer.txt")).unwrap(),
        "left, newer one"
    );
    assert_eq!(
        fs::read_to_string(right.join(r"pack\inner\b.txt")).unwrap(),
        "bb"
    );
    // The file it replaced waits in the bin, and nothing half-copied is left.
    let in_bin = dir.path().join(r"bin\$Rnewer.txt");
    assert_eq!(fs::read_to_string(&in_bin).unwrap(), "right, older");
    assert!(
        fs::read_dir(&right)
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().ends_with(".files-partial"))
    );
    // The pair's sync time is kept for its next comparison.
    assert!(
        journal
            .synced(&left, &right)
            .unwrap()
            .is_some_and(|at| at >= before)
    );
    // One step undoes all of it.
    let (id, step) = journal.newest_undoable().unwrap().expect("a step to undo");
    assert!(matches!(step, UndoStep::Sync { .. }), "{step:?}");
    let UndoPlan::ToBin(to_bin) = undo(&step).unwrap() else {
        panic!("a sync's copies go to the bin");
    };
    journal.mark_undone(id).unwrap();
    assert_eq!(
        fs::read_to_string(right.join("newer.txt")).unwrap(),
        "right, older"
    );
    assert!(!in_bin.exists());
    let mut names: Vec<String> = to_bin
        .iter()
        .map(|p| p.strip_prefix(&right).unwrap().display().to_string())
        .collect();
    names.sort();
    assert_eq!(names.len(), 3, "{names:?}");
    assert_eq!(&names[0], "new.txt");
    assert_eq!(&names[2], "pack");
    // The sync's copy of newer.txt was set aside under another name, for the bin.
    assert!(names[1].starts_with("newer.txt."), "{names:?}");
    assert_eq!(
        fs::read_to_string(right.join(&names[1])).unwrap(),
        "left, newer one"
    );
}

#[test]
fn undo_leaves_a_sync_whose_copy_changed_since() {
    let dir = tempfile::tempdir().unwrap();
    let (left, right) = (dir.path().join("left"), dir.path().join("right"));
    write(&right.join("doc.txt"), "old");
    age(&right.join("doc.txt"), Duration::from_secs(3600));
    write(&left.join("doc.txt"), "newer");
    let journal = Arc::new(Journal::in_memory().unwrap());
    let job = SyncJob::new(left.clone(), right.clone(), plan_of(&left, &right))
        .with_env(on_fixed_drive(SyncEnv::default()))
        .journal(Arc::clone(&journal));
    assert_eq!(finish(job).0.state, JobState::Done);
    write(&right.join("doc.txt"), "edited after the sync, and longer");
    let (_, step) = journal.newest_undoable().unwrap().unwrap();
    let refused = undo(&step).unwrap_err();
    assert!(
        refused.message.contains("changed since"),
        "{}",
        refused.message
    );
    assert_eq!(
        fs::read_to_string(right.join("doc.txt")).unwrap(),
        "edited after the sync, and longer"
    );
}

#[test]
fn a_file_the_bin_cant_take_isnt_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let (left, right) = (dir.path().join("left"), dir.path().join("right"));
    write(&right.join("doc.txt"), "old");
    age(&right.join("doc.txt"), Duration::from_secs(3600));
    write(&left.join("doc.txt"), "newer");
    let env = SyncEnv {
        drive_kind: |_| DriveKind::Removable,
        recycle: |_| panic!("the bin was asked for a file it can't take"),
        ..SyncEnv::default()
    };
    let job = SyncJob::new(left.clone(), right.clone(), plan_of(&left, &right)).with_env(env);
    let (last, asked) = finish(job);
    assert_eq!(last.state, JobState::Done);
    assert_eq!(last.summary.unwrap().items_skipped, 1);
    match asked.as_slice() {
        [Question::Failed { item, error }] => {
            assert_eq!(item, "doc.txt");
            assert!(error.message.contains("recycle bin"), "{}", error.message);
        }
        other => panic!("asked {other:?}"),
    }
    assert_eq!(fs::read_to_string(right.join("doc.txt")).unwrap(), "old");
}

#[test]
fn a_planned_path_that_leaves_its_folder_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (left, right) = (dir.path().join("left"), dir.path().join("right"));
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&right).unwrap();
    write(&dir.path().join("outside.txt"), "x");
    let escaping = files_jobs::SyncAction {
        path: r"..\outside.txt".to_owned(),
        to_right: true,
        is_dir: false,
        replaces: false,
        items: 1,
        bytes: 1,
    };
    let job = SyncJob::new(left, right.clone(), vec![escaping])
        .with_env(on_fixed_drive(SyncEnv::default()));
    let (last, _) = finish(job);
    assert_eq!(last.state, JobState::Failed);
    assert_eq!(fs::read_dir(&right).unwrap().count(), 0);
    let _ = PathBuf::new();
}

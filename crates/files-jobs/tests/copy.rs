//! Copy and move (Task 3.2, DESIGN D-16): through partial files, with free space and
//! Windows' name rules checked before the first byte moves; links are copied as links and
//! never followed.

mod common;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use common::{Recorder, ended};
use files_core::ErrorCode;
use files_jobs::{
    Answer, AnswerDto, CopyEnv, CopyJob, CopyMode, JobProgress, JobState, LinksMode, Question,
    Queue,
};

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// Everything under `dir`, relative and sorted: files with their text, folders ending in
/// a backslash, links with their target.
fn tree(dir: &Path) -> Vec<(String, String)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .into_owned();
            let kind = fs::symlink_metadata(&path).unwrap().file_type();
            if kind.is_symlink() {
                let target = fs::read_link(&path).unwrap();
                out.push((rel, format!("-> {}", target.display())));
            } else if kind.is_dir() {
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

fn is_empty(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().next().is_none()
}

fn junction(link: &Path, target: &Path) {
    // cmd reads a forward slash as the start of a switch.
    let backslashed = |p: &Path| p.to_string_lossy().replace('/', "\\");
    let made = Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(backslashed(link))
        .arg(backslashed(target))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

/// Runs `job` to its end, answering each question with `answer`: its last progress and
/// every question it asked.
fn finish(job: CopyJob, answer: Option<Answer>) -> (JobProgress, Vec<Question>) {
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
        let Some(answer) = answer else {
            panic!("the job asked {question:?}");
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

/// A move that copies and deletes, as across volumes.
fn across_volumes() -> CopyEnv {
    CopyEnv {
        same_volume: |_, _| false,
        ..CopyEnv::default()
    }
}

#[test]
fn copies_a_tree_through_partial_files() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("tree/a.txt"), "alpha");
    write(&src.path().join("tree/sub/b.txt"), "beta");
    fs::create_dir_all(src.path().join("tree/empty")).unwrap();
    write(&src.path().join("c.txt"), "gamma");

    let job = CopyJob::new(
        vec![src.path().join("tree"), src.path().join("c.txt")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let (last, _) = finish(job, None);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(tree(dst.path()), tree(src.path()));
    assert!(
        !tree(dst.path())
            .iter()
            .any(|(name, _)| name.contains(".files-partial"))
    );
    let summary = last.summary.unwrap();
    assert_eq!((summary.items_done, summary.items_skipped), (6, 0));
}

#[test]
fn same_volume_move_is_a_rename() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("from/a.txt");
    let folder = root.path().join("from/sub");
    write(&file, "alpha");
    write(&folder.join("b.txt"), "beta");
    let to = root.path().join("to");
    fs::create_dir(&to).unwrap();
    let ids = (
        files_win::file_id(&file).unwrap(),
        files_win::file_id(&folder).unwrap(),
    );

    let job = CopyJob::new(
        vec![file.clone(), folder.clone()],
        to.clone(),
        CopyMode::Move,
    );
    let (last, _) = finish(job, None);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(!file.exists() && !folder.exists());
    let moved = (
        files_win::file_id(&to.join("a.txt")).unwrap(),
        files_win::file_id(&to.join("sub")).unwrap(),
    );
    assert_eq!(moved, ids, "a move within one volume is a rename");
}

#[test]
fn cross_volume_move_deletes_source_only_after_verify() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = src.path().join("a.txt");
    write(&file, "alpha");
    let env = CopyEnv {
        verify: |_, _, _| Err(io::Error::other("the copy reads differently")),
        ..across_volumes()
    };

    let job =
        CopyJob::new(vec![file.clone()], dst.path().to_path_buf(), CopyMode::Move).with_env(env);
    let (last, asked) = finish(job, Some(Answer::Skip));
    assert_eq!(last.state, JobState::Done);
    match asked.as_slice() {
        [Question::Failed { item, error }] => {
            assert_eq!(item, "a.txt");
            assert!(error.message.contains("didn't match"), "{}", error.message);
        }
        other => panic!("asked {other:?}"),
    }
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "alpha",
        "the source stays"
    );
    assert!(is_empty(dst.path()), "the failed copy doesn't stay");
}

#[test]
fn cross_volume_move_deletes_the_source_after_a_good_copy() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("tree/a.txt"), "alpha");
    write(&src.path().join("tree/sub/b.txt"), "beta");

    let job = CopyJob::new(
        vec![src.path().join("tree")],
        dst.path().to_path_buf(),
        CopyMode::Move,
    )
    .verify(true)
    .with_env(across_volumes());
    let (last, _) = finish(job, None);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(is_empty(src.path()), "{:?}", tree(src.path()));
    assert_eq!(
        tree(dst.path()),
        [
            ("tree\\".to_owned(), String::new()),
            ("tree\\a.txt".to_owned(), "alpha".to_owned()),
            ("tree\\sub\\".to_owned(), String::new()),
            ("tree\\sub\\b.txt".to_owned(), "beta".to_owned()),
        ]
    );
}

#[test]
fn moving_a_read_only_file_across_volumes_deletes_the_original() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let file = src.path().join("a.txt");
    write(&file, "alpha");
    let mut permissions = fs::metadata(&file).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&file, permissions).unwrap();

    let job = CopyJob::new(vec![file.clone()], dst.path().to_path_buf(), CopyMode::Move)
        .with_env(across_volumes());
    let (last, asked) = finish(job, None);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(asked.is_empty(), "asked {asked:?}");
    assert!(!file.exists());
    assert_eq!(
        fs::read_to_string(dst.path().join("a.txt")).unwrap(),
        "alpha"
    );
}

#[test]
fn a_name_windows_forbids_is_asked_about_and_skipped_when_told() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("fine.txt"), "fine");
    // Only a verbatim path can make a name ending in a dot; given in that form too.
    let bad = PathBuf::from(format!(r"\\?\{}\x.", src.path().display()));
    fs::write(&bad, "bad").unwrap();

    let job = CopyJob::new(
        vec![src.path().join("fine.txt"), bad.clone()],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let (last, asked) = finish(job, Some(Answer::Skip));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(
        matches!(asked.as_slice(), [Question::Names { .. }]),
        "{asked:?}"
    );
    assert_eq!(
        tree(dst.path()),
        [("fine.txt".to_owned(), "fine".to_owned())]
    );
    fs::remove_file(&bad).unwrap();
}

#[test]
fn not_enough_space_fails_before_copying() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("a.txt"), "alpha");
    let env = CopyEnv {
        free_space: |_| Ok(1),
        ..CopyEnv::default()
    };

    let job = CopyJob::new(
        vec![src.path().join("a.txt")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    )
    .with_env(env);
    let (last, _) = finish(job, None);
    assert_eq!(last.state, JobState::Failed);
    let message = last.error.unwrap().message;
    let drive = &dst.path().to_string_lossy()[..2];
    assert_eq!(
        message,
        format!("Not enough space on {drive} (needs 5 bytes, 1 byte free).")
    );
    assert!(is_empty(dst.path()));
}

#[test]
fn vanished_source_is_reported_and_job_continues() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    for (name, text) in [("a.txt", "alpha"), ("b.txt", "beta"), ("c.txt", "gamma")] {
        write(&src.path().join(name), text);
    }
    let doomed = src.path().join("b.txt");
    let counted = AtomicBool::new(false);
    let job = CopyJob::new(
        ["a.txt", "b.txt", "c.txt"]
            .map(|n| src.path().join(n))
            .to_vec(),
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );

    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    // Once counting is over, and before the first byte moves, b.txt goes.
    let id = queue.start(
        Box::new(job),
        rec.sink_with(move |p| {
            if p.state == JobState::Counting {
                counted.store(true, Ordering::SeqCst);
            } else if p.state == JobState::Running && counted.load(Ordering::SeqCst) {
                let _ = fs::remove_file(&doomed);
            }
        }),
    );
    let asked = rec.wait_state(id, JobState::WaitingForAnswer);
    match asked.question {
        Some(Question::Failed { item, error }) => {
            assert_eq!(item, "b.txt");
            assert_eq!(error.code, ErrorCode::NotFound);
        }
        other => panic!("asked {other:?}"),
    }
    queue.answer(
        id,
        asked.seq,
        AnswerDto {
            answer: Answer::Skip,
            for_all: false,
        },
    );
    let last = rec.wait_end(id);
    assert_eq!(last.state, JobState::Done);
    assert_eq!(
        tree(dst.path()),
        [
            ("a.txt".to_owned(), "alpha".to_owned()),
            ("c.txt".to_owned(), "gamma".to_owned())
        ]
    );
    assert_eq!(last.summary.unwrap().items_skipped, 1);
}

#[test]
fn long_paths_copy() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let deep = |root: &Path| {
        (0..5).fold(root.to_path_buf(), |p, i| {
            p.join(format!("{i}-{}", "long".repeat(15)))
        })
    };
    let from = deep(src.path()).join("a.txt");
    write(&from, "alpha");
    let into = deep(dst.path());
    fs::create_dir_all(&into).unwrap();
    assert!(from.as_os_str().len() > 300 && into.as_os_str().len() > 300);

    let job = CopyJob::new(vec![from], into.clone(), CopyMode::Copy);
    let (last, _) = finish(job, None);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(fs::read_to_string(into.join("a.txt")).unwrap(), "alpha");
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// A tree holding a junction to a folder outside it.
fn tree_with_a_link() -> (tempfile::TempDir, tempfile::TempDir) {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("tree/a.txt"), "alpha");
    write(&src.path().join("elsewhere/b.txt"), "beta");
    junction(
        &src.path().join("tree/linked"),
        &src.path().join("elsewhere"),
    );
    (src, dst)
}

fn copy_tree(src: &Path, dst: &Path, links: LinksMode) -> CopyJob {
    CopyJob::new(vec![src.join("tree")], dst.to_path_buf(), CopyMode::Copy).links(links)
}

#[test]
fn links_setting_controls_symlink_copies() {
    // make ("Make links"): a link, as it was.
    let (src, dst) = tree_with_a_link();
    let (last, asked) = finish(copy_tree(src.path(), dst.path(), LinksMode::Make), None);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(asked.is_empty());
    assert!(is_link(&dst.path().join("tree/linked")));

    // copy ("Copy targets"): what it points at, copied in its place.
    let (src, dst) = tree_with_a_link();
    let (last, _) = finish(
        copy_tree(src.path(), dst.path(), LinksMode::CopyTargets),
        None,
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(!is_link(&dst.path().join("tree/linked")));
    assert_eq!(
        fs::read_to_string(dst.path().join("tree/linked/b.txt")).unwrap(),
        "beta"
    );

    // skip: left out, and counted.
    let (src, dst) = tree_with_a_link();
    let (last, _) = finish(copy_tree(src.path(), dst.path(), LinksMode::Skip), None);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(fs::symlink_metadata(dst.path().join("tree/linked")).is_err());
    assert_eq!(
        fs::read_to_string(dst.path().join("tree/a.txt")).unwrap(),
        "alpha"
    );
    assert_eq!(last.summary.unwrap().items_skipped, 1);

    // ask (the default): one question naming the links, before anything moves.
    let (src, dst) = tree_with_a_link();
    let (last, asked) = finish(
        copy_tree(src.path(), dst.path(), LinksMode::Ask),
        Some(Answer::CopyTargets),
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(
        asked,
        [Question::Links {
            links: vec![r"tree\linked".to_owned()],
            more: 0
        }]
    );
    assert!(!is_link(&dst.path().join("tree/linked")));
}

#[test]
fn a_link_into_what_is_copied_stays_a_link_when_targets_are_copied() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("tree/a.txt"), "alpha");
    // A loop: following it would never end.
    junction(&src.path().join("tree/loop"), &src.path().join("tree"));
    let (last, _) = finish(
        copy_tree(src.path(), dst.path(), LinksMode::CopyTargets),
        None,
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(is_link(&dst.path().join("tree/loop")));
}

#[test]
fn missing_target_folder_can_be_created() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let from = src.path().join("a.txt");
    write(&from, "alpha");

    // Create: made first, then copied into.
    let into = dst.path().join("new/deeper");
    let (last, asked) = finish(
        CopyJob::new(vec![from.clone()], into.clone(), CopyMode::Copy),
        Some(Answer::Create),
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(matches!(
        asked.as_slice(),
        [Question::MissingTarget { long: false, .. }]
    ));
    assert_eq!(fs::read_to_string(into.join("a.txt")).unwrap(), "alpha");

    // Not made: the job stops with nothing copied.
    let other = dst.path().join("other");
    let (last, _) = finish(
        CopyJob::new(vec![from.clone()], other.clone(), CopyMode::Copy),
        Some(Answer::Skip),
    );
    assert_ne!(last.state, JobState::Done);
    assert!(!other.exists());

    // A path longer than Windows takes says so.
    let long = dst.path().join("x".repeat(250));
    let (_, asked) = finish(
        CopyJob::new(vec![from], long, CopyMode::Copy),
        Some(Answer::Skip),
    );
    assert!(matches!(
        asked.as_slice(),
        [Question::MissingTarget { long: true, .. }]
    ));
}

#[test]
fn a_missing_target_inside_the_source_is_refused_before_asking() {
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a/b.txt"), "beta");
    // Copying C:\x\a into a not-yet-made C:\x\a\new would copy it into itself.
    let into = src.path().join("a").join("new");
    let (last, asked) = finish(
        CopyJob::new(vec![src.path().join("a")], into.clone(), CopyMode::Copy),
        Some(Answer::Create),
    );
    assert_eq!(last.state, JobState::Failed, "{:?}", last.error);
    assert!(
        last.error
            .as_ref()
            .is_some_and(|e| e.message.contains("into itself")),
        "{:?}",
        last.error
    );
    assert!(asked.is_empty(), "{asked:?}");
    assert!(!into.exists());
}

#[test]
fn a_missing_drive_is_said_plainly_instead_of_offering_to_create_it() {
    // A drive letter this PC doesn't have.
    let used = files_win::logical_drives();
    let free = (b'D'..=b'Z')
        .find(|l| used & (1 << (l - b'A')) == 0)
        .expect("a free drive letter");
    let into = PathBuf::from(format!(r"{}:\new", char::from(free)));
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.txt"), "alpha");
    let (last, asked) = finish(
        CopyJob::new(vec![src.path().join("a.txt")], into, CopyMode::Copy),
        Some(Answer::Create),
    );
    assert!(asked.is_empty(), "{asked:?}");
    let error = last.error.expect("a plain refusal");
    assert_eq!(error.code, ErrorCode::NotFound);
    assert!(
        error.message.contains(&format!("{}:", char::from(free))),
        "{}",
        error.message
    );
}

#[test]
fn a_folder_made_for_a_copy_goes_with_its_undo() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("a.txt"), "alpha");
    let journal = std::sync::Arc::new(files_jobs::Journal::open(&dst.path().join("j.db")).unwrap());
    let into = dst.path().join("new");
    let (last, _) = finish(
        CopyJob::new(vec![src.path().join("a.txt")], into.clone(), CopyMode::Copy)
            .journal(journal.clone()),
        Some(Answer::Create),
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    let (_, step) = journal
        .newest_undoable()
        .unwrap()
        .expect("an undoable step");
    match step {
        files_jobs::UndoStep::Copy { created } => assert_eq!(
            created
                .iter()
                .map(|c| files_win::plain(&c.path))
                .collect::<Vec<_>>(),
            [into]
        ),
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_folders_made_for_a_move_go_once_the_move_is_undone() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("a.txt"), "alpha");
    let journal = std::sync::Arc::new(files_jobs::Journal::open(&dst.path().join("j.db")).unwrap());
    let outer = dst.path().join("new");
    let into = outer.join("sub");
    let (last, _) = finish(
        CopyJob::new(vec![src.path().join("a.txt")], into.clone(), CopyMode::Move)
            .journal(journal.clone()),
        Some(Answer::Create),
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    // Ctrl+Z puts the file back first...
    let (id, step) = journal.newest_undoable().unwrap().expect("the move");
    assert!(
        matches!(step, files_jobs::UndoStep::Move { .. }),
        "{step:?}"
    );
    assert_eq!(files_jobs::undo(&step).unwrap(), files_jobs::UndoPlan::Done);
    journal.mark_undone(id).unwrap();
    assert!(src.path().join("a.txt").exists());
    // ...then each folder made for it goes while empty, the innermost first.
    for made in [&into, &outer] {
        let (id, step) = journal.newest_undoable().unwrap().expect("a made folder");
        assert_eq!(
            files_jobs::undo(&step).unwrap(),
            files_jobs::UndoPlan::ToBin(vec![made.clone()])
        );
        // The bin job's part, done by hand here.
        std::fs::remove_dir(made).unwrap();
        journal.mark_undone(id).unwrap();
    }
    assert_eq!(journal.newest_undoable().unwrap(), None);
}

#[test]
fn a_junction_is_copied_as_a_link_not_followed() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("tree/a.txt"), "alpha");
    // A loop: following it would never end.
    let link = src.path().join("tree/loop");
    junction(&link, &src.path().join("tree"));

    let job = CopyJob::new(
        vec![src.path().join("tree")],
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let (last, _) = finish(job, None);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    let copied = dst.path().join("tree/loop");
    assert!(
        fs::symlink_metadata(&copied)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(
        fs::read_link(&copied).unwrap(),
        fs::read_link(&link).unwrap()
    );
}

#[test]
fn moving_across_volumes_deletes_a_link_not_its_folder() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    write(&src.path().join("tree/a.txt"), "alpha");
    let kept = src.path().join("kept");
    write(&kept.join("k.txt"), "keep me");
    junction(&src.path().join("tree/link"), &kept);

    let job = CopyJob::new(
        vec![src.path().join("tree")],
        dst.path().to_path_buf(),
        CopyMode::Move,
    )
    .with_env(across_volumes());
    let (last, _) = finish(job, None);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(!src.path().join("tree").exists());
    assert_eq!(fs::read_to_string(kept.join("k.txt")).unwrap(), "keep me");
    let moved = dst.path().join("tree/link");
    assert!(
        fs::symlink_metadata(&moved)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[test]
fn copying_a_folder_into_itself_is_refused() {
    let root = tempfile::tempdir().unwrap();
    let folder = root.path().join("tree");
    write(&folder.join("sub/a.txt"), "alpha");

    for mode in [CopyMode::Copy, CopyMode::Move] {
        let job = CopyJob::new(vec![folder.clone()], folder.join("sub"), mode);
        let (last, _) = finish(job, None);
        assert_eq!(last.state, JobState::Failed, "{mode:?}");
        let error = last.error.unwrap();
        assert_eq!(error.code, ErrorCode::Invalid);
        assert!(error.message.contains("into itself"), "{}", error.message);
        assert_eq!(
            tree(&folder),
            [
                ("sub\\".to_owned(), String::new()),
                ("sub\\a.txt".to_owned(), "alpha".to_owned())
            ]
        );
    }
}

//! Names Explorer can't touch (Task 6.7, B-19, B-20): `nul`, `con.txt` and names ending
//! in a dot or a space are renamed, deleted, copied and moved through `\\?\` paths, and a
//! copy offers names Windows takes, every one shown before anything moves.

mod common;

use std::fs;
use std::path::{Path, PathBuf};

use common::{Recorder, ended};
use files_jobs::{
    Answer, AnswerDto, CopyEnv, CopyJob, CopyMode, DeleteJob, JobProgress, JobState, JobWork,
    Question, Queue, UndoPlan, UndoStep, new_folder, rename, undo,
};

/// `dir\name` as only a `\\?\` path writes it: a trailing dot or space, or a device name.
fn made(dir: &Path, name: &str) -> PathBuf {
    PathBuf::from(format!(r"\\?\{}\{name}", dir.display()))
}

/// The names in `dir` as they are on disk, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(made(dir, ""))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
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
            if fs::symlink_metadata(&path).unwrap().is_dir() {
                out.push((format!("{rel}\\"), String::new()));
                walk(root, &path, out);
            } else {
                out.push((rel, fs::read_to_string(&path).unwrap()));
            }
        }
    }
    let root = made(dir, "");
    let mut out = Vec::new();
    walk(&root, &root, &mut out);
    out.sort();
    out
}

fn pair(name: &str, text: &str) -> (String, String) {
    (name.to_owned(), text.to_owned())
}

/// Runs `job` to its end, answering each question with `answer`: its last progress and
/// every question it asked, with whether the target was still empty when it asked.
fn finish(
    job: Box<dyn JobWork>,
    answer: Answer,
    target: Option<&Path>,
) -> (JobProgress, Vec<(Question, bool)>) {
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
        let untouched = target.is_none_or(|t| names(t).is_empty());
        asked.push((p.question.expect("a waiting job asks"), untouched));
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

/// The rows of the one question a copy asks about names: path, rule, the two styles.
fn asked_names(asked: &[(Question, bool)]) -> (Vec<(String, String, String, String)>, bool) {
    let [
        (
            Question::Names {
                renames,
                more,
                moving,
            },
            untouched,
        ),
    ] = asked
    else {
        panic!("asked {asked:?}");
    };
    assert!(*untouched, "something moved before the question");
    assert_eq!(*more, 0);
    let rows = renames
        .iter()
        .map(|r| {
            (
                r.item.clone(),
                r.why.clone(),
                r.look_alike.clone(),
                r.underscores.clone(),
            )
        })
        .collect();
    (rows, *moving)
}

fn row(item: &str, why: &str, safe: &str) -> (String, String, String, String) {
    (item.into(), why.into(), safe.into(), safe.into())
}

const AWKWARD: [&str; 4] = ["nul", "con.txt", "a.", "b "];

#[test]
fn deletes_and_renames_reserved_and_trailing_names() {
    let dir = tempfile::tempdir().unwrap();
    // Beside them, the names a plain path would reach instead: never touched.
    fs::write(dir.path().join("a"), "decoy a").unwrap();
    fs::write(dir.path().join("b"), "decoy b").unwrap();
    for (n, name) in AWKWARD.iter().enumerate() {
        fs::write(made(dir.path(), name), name).unwrap();
        // The app hands over plain paths, as the listing writes them.
        let plain = dir.path().join(name);
        let renamed = rename(&plain, &format!("fixed {n}.txt")).unwrap();
        assert_eq!(renamed, dir.path().join(format!("fixed {n}.txt")));
        assert_eq!(fs::read_to_string(&renamed).unwrap(), *name);
        // Undo puts the name back as it was, beside the name a plain path reaches.
        let back = undo(&UndoStep::Rename {
            from: plain,
            to: renamed,
        })
        .unwrap();
        assert_eq!(back, UndoPlan::Done);
        assert_eq!(fs::read_to_string(made(dir.path(), name)).unwrap(), *name);
    }
    // A new folder inside a folder only `\\?\` reaches lands there.
    fs::create_dir(made(dir.path(), "x.")).unwrap();
    fs::create_dir(dir.path().join("x")).unwrap();
    assert_eq!(new_folder(&dir.path().join("x.")).unwrap(), "New folder");
    assert_eq!(names(&dir.path().join("x.")), ["New folder"]);
    assert!(names(&dir.path().join("x")).is_empty());

    // The bin would change these names: it refuses them, saying why, and they stay.
    let chosen: Vec<PathBuf> = AWKWARD.iter().map(|n| dir.path().join(n)).collect();
    let (last, asked) = finish(
        Box::new(DeleteJob::to_bin(chosen.clone())),
        Answer::Skip,
        None,
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked.len(), AWKWARD.len());
    for (question, _) in &asked {
        let Question::Failed { error, .. } = question else {
            panic!("asked {question:?}");
        };
        assert!(
            error
                .message
                .ends_with("can't go to the recycle bin: the recycle bin would change its name."),
            "{}",
            error.message
        );
    }
    // Deleted for good, through the same plain paths, folder and all.
    let mut doomed = chosen;
    doomed.push(dir.path().join("x."));
    let (last, asked) = finish(Box::new(DeleteJob::permanently(doomed)), Answer::Skip, None);
    assert_eq!(last.state, JobState::Done, "{:?} {asked:?}", last.error);
    assert!(asked.is_empty(), "{asked:?}");
    assert_eq!(names(dir.path()), ["a", "b", "x"]);
    assert_eq!(fs::read_to_string(dir.path().join("a")).unwrap(), "decoy a");
    assert_eq!(fs::read_to_string(dir.path().join("b")).unwrap(), "decoy b");
}

/// A copy's sources: a folder whose name ends in a dot holding a device name, a device
/// name whose safe name another source takes, and one fine file.
fn awkward_sources(src: &Path) -> Vec<PathBuf> {
    fs::write(src.join("fine.txt"), "fine").unwrap();
    fs::create_dir(made(src, "x.")).unwrap();
    fs::write(made(src, r"x.\nul"), "device").unwrap();
    fs::write(made(src, "con.txt"), "con").unwrap();
    fs::write(src.join("con_.txt"), "taken").unwrap();
    ["fine.txt", "x.", "con.txt", "con_.txt"]
        .iter()
        .map(|n| src.join(n))
        .collect()
}

#[test]
fn copying_names_windows_cant_take_offers_safe_names_first() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let job = CopyJob::new(
        awkward_sources(src.path()),
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let (last, asked) = finish(Box::new(job), Answer::LookAlike, Some(dst.path()));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    // Every rename, asked once before anything moved; a safe name another item takes
    // gets a number, as Keep both would give it.
    let (rows, is_move) = asked_names(&asked);
    assert!(!is_move);
    assert_eq!(
        rows,
        [
            row("x.", "ends with a dot or a space", "x"),
            row(r"x.\nul", "a device name", "nul_"),
            row("con.txt", "a device name", "con_ (2).txt"),
        ]
    );
    assert_eq!(
        tree(dst.path()),
        [
            pair("con_ (2).txt", "con"),
            pair("con_.txt", "taken"),
            pair("fine.txt", "fine"),
            pair("x\\", ""),
            pair("x\\nul_", "device"),
        ]
    );
    assert_eq!(names(src.path()), ["con.txt", "con_.txt", "fine.txt", "x."]);
}

#[test]
fn skipping_names_windows_cant_take_copies_the_rest() {
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let job = CopyJob::new(
        awkward_sources(src.path()),
        dst.path().to_path_buf(),
        CopyMode::Copy,
    );
    let (last, asked) = finish(Box::new(job), Answer::Skip, Some(dst.path()));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked_names(&asked).0.len(), 3);
    assert_eq!(
        tree(dst.path()),
        [pair("con_.txt", "taken"), pair("fine.txt", "fine")]
    );
    let summary = last.summary.unwrap();
    assert_eq!((summary.items_done, summary.items_skipped), (2, 3));
}

#[test]
fn moving_a_name_windows_cant_take_gives_it_the_safe_name() {
    // Within a volume: one rename, to the name Windows takes.
    let root = tempfile::tempdir().unwrap();
    let (from, to) = (root.path().join("from"), root.path().join("to"));
    fs::create_dir(&from).unwrap();
    fs::create_dir(&to).unwrap();
    fs::write(made(&from, "a."), "dot").unwrap();
    fs::write(from.join("a"), "decoy").unwrap();
    let job = CopyJob::new(vec![from.join("a.")], to.clone(), CopyMode::Move);
    let (last, asked) = finish(Box::new(job), Answer::Underscores, Some(&to));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    let (rows, is_move) = asked_names(&asked);
    assert!(is_move);
    assert_eq!(rows, [row("a.", "ends with a dot or a space", "a")]);
    assert_eq!(tree(&to), [pair("a", "dot")]);
    assert_eq!(tree(&from), [pair("a", "decoy")]);

    // Across volumes: copied under the safe names, then the originals go.
    let (src, dst) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    fs::create_dir(made(src.path(), "x.")).unwrap();
    fs::write(made(src.path(), r"x.\nul"), "device").unwrap();
    let job = CopyJob::new(
        vec![src.path().join("x.")],
        dst.path().to_path_buf(),
        CopyMode::Move,
    )
    .with_env(CopyEnv {
        same_volume: |_, _| false,
        ..CopyEnv::default()
    });
    let (last, asked) = finish(Box::new(job), Answer::LookAlike, Some(dst.path()));
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(asked_names(&asked).0.len(), 2);
    assert_eq!(
        tree(dst.path()),
        [pair("x\\", ""), pair("x\\nul_", "device")]
    );
    assert!(names(src.path()).is_empty(), "{:?}", names(src.path()));
}

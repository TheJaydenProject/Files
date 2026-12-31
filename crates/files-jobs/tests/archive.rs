//! Extracting and compressing as jobs (Task 6.5): a zip bomb asks before anything is
//! written, a clash asks as a copy's does, archives are made only on the local disk, and
//! what a job made is one undo step.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Recorder, ended};
use files_archive::{ArchiveError, NewArchive, Pack, pack, plan_pack};
use files_core::ErrorCode;
use files_jobs::{
    Answer, AnswerDto, CompressJob, ExtractInto, ExtractJob, ExtractSource, JobProgress, JobState,
    JobWork, Journal, Limits, Question, Queue, UndoStep, compress_refusal,
};
use files_win::DriveKind;

struct Quiet;

impl Pack for Quiet {
    type Error = ArchiveError;
    fn adding(&mut self, _label: &str) -> Result<(), ArchiveError> {
        Ok(())
    }
    fn wrote(&mut self, _bytes: u64) -> Result<(), ArchiveError> {
        Ok(())
    }
}

/// A zip of `files` (name, bytes), each at its top, made in `dir`.
fn zip_in(dir: &Path, name: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
    let src = dir.join(format!("{name}-src"));
    fs::create_dir_all(&src).unwrap();
    let sources: Vec<PathBuf> = files
        .iter()
        .map(|(file, bytes)| {
            let path = src.join(file);
            fs::write(&path, bytes).unwrap();
            path
        })
        .collect();
    let archive = dir.join(name);
    let planned = plan_pack(&sources).unwrap();
    pack(
        &planned.entries,
        &archive,
        NewArchive::Zip,
        |_| 0,
        &mut Quiet,
    )
    .unwrap();
    archive
}

fn whole(archive: &Path, into: ExtractInto) -> ExtractSource {
    ExtractSource {
        archive: archive.to_path_buf(),
        password: None,
        only: Vec::new(),
        base: String::new(),
        into,
    }
}

/// Runs `job`, answering its questions in turn: its last progress and what it asked,
/// with `look` run at each question.
fn finish(
    job: Box<dyn JobWork>,
    answers: &[Answer],
    look: impl Fn(&Question),
) -> (JobProgress, Vec<Question>) {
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
        look(&question);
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

fn names_in(dir: &Path) -> Vec<String> {
    match fs::read_dir(dir) {
        Ok(read) => {
            let mut names: Vec<String> = read
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
        Err(_) => Vec::new(),
    }
}

#[test]
fn bomb_asks_before_extracting() {
    let d = tempfile::tempdir().unwrap();
    // 2 MiB of zeros packs into a few KB: over a hundred times its size.
    let bomb = zip_in(d.path(), "bomb.zip", &[("zeros.bin", vec![0; 2 << 20])]);
    let target = d.path().join("out");
    fs::create_dir(&target).unwrap();

    let job = ExtractJob::new(vec![whole(&bomb, ExtractInto::Folder(target.clone()))]);
    let (last, asked) = finish(Box::new(job), &[Answer::Skip], |_| {
        // While it asks, nothing has been written.
        assert_eq!(names_in(&target), Vec::<String>::new());
    });
    let Question::BigUnpack {
        archive,
        total,
        ratio,
    } = &asked[0]
    else {
        panic!("asked {asked:?}");
    };
    assert_eq!((archive.as_str(), *total), ("bomb.zip", 2 << 20));
    assert!(*ratio > 100, "{ratio}");
    // Skipped: nothing written, and the archive counted as skipped.
    assert_eq!(last.state, JobState::Done);
    assert_eq!(last.summary.as_ref().map(|s| s.items_done), Some(0));
    assert_eq!(names_in(&target), Vec::<String>::new());

    // Extract anyway: it goes in, whole.
    let job = ExtractJob::new(vec![whole(&bomb, ExtractInto::Folder(target.clone()))]);
    let (last, asked) = finish(Box::new(job), &[Answer::ExtractAnyway], |_| {});
    assert_eq!(asked.len(), 1);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(fs::read(target.join("zeros.bin")).unwrap().len(), 2 << 20);

    // Past the total alone (20 GB in Files; here 10 bytes) asks too; an ordinary archive
    // under both limits doesn't.
    let text = zip_in(
        d.path(),
        "text.zip",
        &[("words.txt", b"some words here".to_vec())],
    );
    let small = ExtractJob::new(vec![whole(&text, ExtractInto::Folder(d.path().join("a")))]);
    let (last, asked) = finish(Box::new(small), &[], |_| {});
    assert_eq!((last.state, asked.len()), (JobState::Done, 0));
    let capped = ExtractJob::new(vec![whole(&text, ExtractInto::Folder(d.path().join("b")))])
        .limits(Limits {
            total: 10,
            ratio: u64::MAX,
        });
    let (_, asked) = finish(Box::new(capped), &[Answer::Skip], |_| {});
    assert!(
        matches!(asked[..], [Question::BigUnpack { total: 15, .. }]),
        "{asked:?}"
    );
    assert_eq!(Limits::ASK.total, 20 * 1024 * 1024 * 1024);
    assert_eq!(Limits::ASK.ratio, 100);
}

#[test]
fn extracting_asks_on_a_clash_makes_a_folder_of_its_name_and_is_one_undo_step() {
    let d = tempfile::tempdir().unwrap();
    let archive = zip_in(
        d.path(),
        "pack.zip",
        &[
            ("a.txt", b"from the archive".to_vec()),
            ("b.txt", b"bee".to_vec()),
        ],
    );
    let here = d.path().join("here");
    fs::create_dir(&here).unwrap();
    fs::write(here.join("a.txt"), b"already here").unwrap();

    // Here: the clash asks; Keep both puts the new one beside the old.
    let journal = Arc::new(Journal::in_memory().unwrap());
    let job = ExtractJob::new(vec![whole(&archive, ExtractInto::Folder(here.clone()))])
        .journal(Arc::clone(&journal));
    let (last, asked) = finish(Box::new(job), &[Answer::KeepBoth], |_| {});
    assert!(matches!(asked[..], [Question::Clash { .. }]), "{asked:?}");
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(names_in(&here), ["a (2).txt", "a.txt", "b.txt"]);
    assert_eq!(fs::read(here.join("a.txt")).unwrap(), b"already here");
    assert_eq!(
        fs::read(here.join("a (2).txt")).unwrap(),
        b"from the archive"
    );
    // Undo takes away only what the job made fresh.
    let (_, step) = journal.newest_undoable().unwrap().unwrap();
    let UndoStep::Copy { created } = step else {
        panic!("{step:?}");
    };
    let mut made: Vec<PathBuf> = created.into_iter().map(|c| c.path).collect();
    made.sort();
    assert_eq!(made, [here.join("a (2).txt"), here.join("b.txt")]);

    // A folder of its name, beside the archive; a file in the way gets a name of its own.
    let beside = d.path().join("beside");
    fs::create_dir(&beside).unwrap();
    fs::write(beside.join("pack"), b"a file named pack").unwrap();
    let journal = Arc::new(Journal::in_memory().unwrap());
    let job = ExtractJob::new(vec![whole(
        &archive,
        ExtractInto::OwnFolder(beside.clone()),
    )])
    .journal(Arc::clone(&journal));
    let (last, asked) = finish(Box::new(job), &[], |_| {});
    assert_eq!(
        (last.state, asked.len()),
        (JobState::Done, 0),
        "{:?}",
        last.error
    );
    assert_eq!(names_in(&beside.join("pack (2)")), ["a.txt", "b.txt"]);
    let (_, step) = journal.newest_undoable().unwrap().unwrap();
    let UndoStep::Copy { created } = step else {
        panic!("{step:?}");
    };
    assert_eq!(
        created.iter().map(|c| c.path.clone()).collect::<Vec<_>>(),
        [beside.join("pack (2)")]
    );
}

#[test]
fn names_windows_refuses_come_out_under_names_it_takes() {
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("src");
    fs::create_dir(&src).unwrap();
    // Made through \\?\ paths, the only way such names can be on disk.
    let verbatim = |name: &str| PathBuf::from(format!(r"\\?\{}\{name}", src.display()));
    for name in ["con.txt", "trail. "] {
        fs::write(verbatim(name), b"odd").unwrap();
    }
    let archive = d.path().join("odd.zip");
    let planned = plan_pack(&[verbatim("con.txt"), verbatim("trail. ")]).unwrap();
    pack(
        &planned.entries,
        &archive,
        NewArchive::Zip,
        |_| 0,
        &mut Quiet,
    )
    .unwrap();
    let out = d.path().join("out");
    fs::create_dir(&out).unwrap();

    let job = ExtractJob::new(vec![whole(&archive, ExtractInto::Folder(out.clone()))]);
    let (last, asked) = finish(Box::new(job), &[], |_| {});
    assert_eq!(
        (last.state, asked.len()),
        (JobState::Done, 0),
        "{:?}",
        last.error
    );
    // Mapped before anything is written: no device name, no trailing dot or space.
    assert_eq!(names_in(&out), ["con_.txt", "trail"]);
    assert_eq!(fs::read(out.join("con_.txt")).unwrap(), b"odd");
}

#[test]
fn refuses_to_compress_onto_a_remote_place() {
    let refused = |folder: &str, kind| compress_refusal(Path::new(folder), kind);
    for (folder, kind) in [
        (r"\\server\share\folder", DriveKind::Network),
        (r"\\?\UNC\server\share", DriveKind::Network),
        (r"Z:\mapped", DriveKind::Network),
    ] {
        let e = refused(folder, kind).unwrap_or_else(|| panic!("{folder} was allowed"));
        assert_eq!(
            (e.code, e.message.as_str()),
            (
                ErrorCode::Unsupported,
                "Files makes archives only on the local disk."
            ),
            "{folder}"
        );
    }
    for (folder, kind) in [
        (r"C:\Users\x", DriveKind::Fixed),
        (r"E:\stick", DriveKind::Removable),
    ] {
        assert_eq!(refused(folder, kind), None, "{folder}");
    }

    // The job itself refuses before it touches the share.
    let d = tempfile::tempdir().unwrap();
    let source = d.path().join("notes.txt");
    fs::write(&source, b"notes").unwrap();
    let job = CompressJob::new(
        vec![source.clone()],
        PathBuf::from(r"\\files-test-host\share"),
        "notes.zip".to_owned(),
        NewArchive::Zip,
    );
    let (last, asked) = finish(Box::new(job), &[], |_| {});
    assert_eq!((last.state, asked.len()), (JobState::Failed, 0));
    assert_eq!(
        last.error.map(|e| e.message),
        Some("Files makes archives only on the local disk.".to_owned())
    );
    assert_eq!(fs::read(&source).unwrap(), b"notes");
}

#[test]
fn compressing_makes_the_archive_through_a_partial_file_and_asks_on_a_clash() {
    let d = tempfile::tempdir().unwrap();
    let photos = d.path().join("photos");
    fs::create_dir_all(photos.join("2024")).unwrap();
    fs::write(photos.join("2024").join("b.jpg"), b"bee").unwrap();
    fs::write(d.path().join("notes.txt"), b"notes").unwrap();
    let sources = vec![photos.clone(), d.path().join("notes.txt")];
    let out = d.path().join("out");
    fs::create_dir(&out).unwrap();

    for kind in [NewArchive::Zip, NewArchive::SevenZ] {
        let name = format!("photos{}", kind.extension());
        let journal = Arc::new(Journal::in_memory().unwrap());
        let job = CompressJob::new(sources.clone(), out.clone(), name.clone(), kind)
            .journal(Arc::clone(&journal));
        let (last, asked) = finish(Box::new(job), &[], |_| {});
        assert_eq!(
            (last.state, asked.len()),
            (JobState::Done, 0),
            "{:?}",
            last.error
        );
        let summary = last.summary.unwrap();
        // photos, photos\2024, photos\2024\b.jpg and notes.txt.
        assert_eq!((summary.items_done, summary.bytes_done), (4, 8), "{kind:?}");
        let index = files_archive::ArchiveIndex::open(&out.join(&name), None).unwrap();
        let mut listed: Vec<&str> = index.entries.iter().map(|e| e.path.as_str()).collect();
        listed.sort_unstable();
        assert_eq!(
            listed,
            ["notes.txt", "photos", r"photos\2024", r"photos\2024\b.jpg"]
        );
        let (_, step) = journal.newest_undoable().unwrap().unwrap();
        assert!(
            matches!(&step, UndoStep::Copy { created } if created.len() == 1 && created[0].path == out.join(&name)),
            "{step:?}"
        );
    }
    // The name taken: asked, and Keep both makes "photos (2).zip".
    let job = CompressJob::new(
        sources,
        out.clone(),
        "photos.zip".to_owned(),
        NewArchive::Zip,
    );
    let (last, asked) = finish(Box::new(job), &[Answer::KeepBoth], |_| {});
    assert!(matches!(asked[..], [Question::Clash { .. }]), "{asked:?}");
    assert_eq!(last.state, JobState::Done);
    assert_eq!(
        names_in(&out),
        ["photos (2).zip", "photos.7z", "photos.zip"]
    );
}

#[test]
fn extracting_to_a_typed_folder_undoes_every_folder_it_made() {
    // "Extract to…" a path whose parents aren't there makes them all; undo takes away the
    // topmost it made, not only the last.
    let d = tempfile::tempdir().unwrap();
    let archive = zip_in(d.path(), "pack.zip", &[("readme.txt", b"r".to_vec())]);
    let out = d.path().join("out");
    fs::create_dir(&out).unwrap();
    let target = out.join("new1").join("new2");
    let journal = Arc::new(Journal::in_memory().unwrap());
    let job = ExtractJob::new(vec![whole(&archive, ExtractInto::Folder(target.clone()))])
        .journal(Arc::clone(&journal));
    let (last, _) = finish(Box::new(job), &[], |_| {});
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert!(target.join("readme.txt").is_file());
    let (_, step) = journal.newest_undoable().unwrap().unwrap();
    assert!(
        matches!(&step, UndoStep::Copy { created } if created.len() == 1 && created[0].path == out.join("new1")),
        "{step:?}"
    );
}

/// What Windows writes beside a downloaded file: the Mark of the Web.
const ZONE: &str = "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl=about:internet\r\n";

#[test]
fn extracted_files_keep_the_archives_mark_of_the_web() {
    // A downloaded archive's files must stay "from the internet", as Explorer keeps them,
    // so Office's Protected View and SmartScreen still look at them.
    let d = tempfile::tempdir().unwrap();
    let archive = zip_in(
        d.path(),
        "download.zip",
        &[("report.docm", b"macros".to_vec())],
    );
    fs::write(format!("{}:Zone.Identifier", archive.display()), ZONE).unwrap();
    let target = d.path().join("out");
    fs::create_dir(&target).unwrap();
    let job = ExtractJob::new(vec![whole(&archive, ExtractInto::Folder(target.clone()))]);
    let (last, _) = finish(Box::new(job), &[], |_| {});
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    let marked = format!("{}:Zone.Identifier", target.join("report.docm").display());
    assert_eq!(fs::read_to_string(marked).unwrap(), ZONE);
    // An archive without the mark gives none.
    let plain = zip_in(d.path(), "made-here.zip", &[("notes.txt", b"n".to_vec())]);
    let job = ExtractJob::new(vec![whole(&plain, ExtractInto::Folder(target.clone()))]);
    let (last, _) = finish(Box::new(job), &[], |_| {});
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    let unmarked = format!("{}:Zone.Identifier", target.join("notes.txt").display());
    assert!(fs::read(unmarked).is_err());
}

/// `root\rel` as only a `\\?\` path reaches it: a name ending in a dot, or a device name.
fn made(root: &Path, rel: &str) -> PathBuf {
    PathBuf::from(format!(r"\\?\{}\{rel}", root.display()))
}

#[test]
fn extract_and_compress_reach_awkward_names_from_plain_paths() {
    // The app hands jobs plain paths ("…\x.\pack.zip"), which Windows reads as "…\x\pack.zip"
    // unless the job turns them into `\\?\` form (B-19). Each awkward name has a decoy
    // beside it that the plain path would reach instead.
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::create_dir(made(root, "x.")).unwrap();
    fs::create_dir(root.join("x")).unwrap();
    zip_in(
        &made(root, "x."),
        "pack.zip",
        &[("readme.txt", b"from x-dot".to_vec())],
    );
    zip_in(
        &root.join("x"),
        "pack.zip",
        &[("readme.txt", b"from the decoy".to_vec())],
    );
    fs::create_dir(made(root, "into.")).unwrap();
    fs::create_dir(root.join("into")).unwrap();

    let job = ExtractJob::new(vec![whole(
        &root.join("x.").join("pack.zip"),
        ExtractInto::Folder(root.join("into.")),
    )]);
    let (last, asked) = finish(Box::new(job), &[], |_| {});
    assert_eq!(
        (last.state, asked.len()),
        (JobState::Done, 0),
        "{:?}",
        last.error
    );
    assert_eq!(
        fs::read_to_string(made(root, r"into.\readme.txt")).unwrap(),
        "from x-dot"
    );
    assert!(names_in(&root.join("into")).is_empty(), "the decoy folder");

    // Compressing a. (beside a decoy a) and nul into a folder ending in a dot.
    fs::create_dir(root.join("src")).unwrap();
    fs::write(made(root, r"src\a."), "dot a").unwrap();
    fs::write(root.join("src").join("a"), "decoy a").unwrap();
    fs::write(made(root, r"src\nul"), "the nul file").unwrap();
    fs::create_dir(made(root, "made.")).unwrap();
    fs::create_dir(root.join("made")).unwrap();
    let job = CompressJob::new(
        vec![root.join(r"src\a."), root.join(r"src\nul")],
        root.join("made."),
        "pack.zip".to_owned(),
        NewArchive::Zip,
    );
    let (last, asked) = finish(Box::new(job), &[], |_| {});
    assert_eq!(
        (last.state, asked.len()),
        (JobState::Done, 0),
        "{:?}",
        last.error
    );
    assert!(names_in(&root.join("made")).is_empty(), "the decoy folder");
    let index = files_archive::ArchiveIndex::open(&made(root, r"made.\pack.zip"), None).unwrap();
    let read = |name: &str| {
        let mut out = Vec::new();
        index.extract_entry(name, None, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    };
    assert_eq!(read("a."), "dot a");
    assert_eq!(read("nul"), "the nul file");
}

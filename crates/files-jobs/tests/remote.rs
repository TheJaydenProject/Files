//! Remote jobs (DESIGN 9.3 and 10, review F6 and F8): copies and moves between a server
//! and this PC, and deletes on a server, through the job queue, against a server held in
//! memory.

mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Recorder, ended};
use files_core::{ErrorCode, IpcError, SafeStyle, safe_name};
use files_jobs::{
    Answer, AnswerDto, CopyMode, JobId, JobProgress, JobState, JobWork, Question, Queue,
    RemoteCopyJob, RemoteDeleteJob, RemoteEnv, RemoteItem, RemoteSide,
};

#[derive(Clone, Debug)]
enum Node {
    File(Vec<u8>),
    Dir,
}

/// A server in memory, with paths like `/srv/a.txt`.
#[derive(Default)]
struct FakeServer {
    nodes: Mutex<BTreeMap<String, Node>>,
    /// What cut-short uploads left, by the path they were going to.
    partials: Mutex<BTreeMap<String, Vec<u8>>>,
    /// The next N uploads drop half way, leaving their partial.
    drops: AtomicU32,
    /// The next N uploads end but leave a file one byte short.
    shorts: AtomicU32,
    /// The next N downloads drop half way.
    download_drops: AtomicU32,
    /// Where each upload started.
    starts: Mutex<Vec<u64>>,
    marked: Mutex<Vec<PathBuf>>,
    /// Runs half way through each transfer (a test cancels the job there).
    at_half: Mutex<Option<Box<dyn Fn() + Send>>>,
}

fn name_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_owned()
}

fn dropped() -> IpcError {
    IpcError::new(ErrorCode::RemoteDown, "The connection dropped.").retryable()
}

fn stopped() -> IpcError {
    IpcError::new(ErrorCode::Cancelled, "Stopped.")
}

impl FakeServer {
    /// Files by path and text; a path ending in `/` is an empty folder.
    fn with(files: &[(&str, &str)]) -> Arc<Self> {
        let server = Self::default();
        {
            let mut nodes = server.nodes.lock().unwrap();
            for (path, text) in files {
                let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
                let mut at = String::new();
                for part in &parts[..parts.len() - 1] {
                    at = format!("{at}/{part}");
                    nodes.insert(at.clone(), Node::Dir);
                }
                let node = if path.ends_with('/') {
                    Node::Dir
                } else {
                    Node::File(text.as_bytes().to_vec())
                };
                nodes.insert(format!("/{}", path.trim_matches('/')), node);
            }
        }
        Arc::new(server)
    }

    fn text(&self, path: &str) -> Option<String> {
        match self.nodes.lock().unwrap().get(path) {
            Some(Node::File(bytes)) => Some(String::from_utf8_lossy(bytes).into_owned()),
            _ => None,
        }
    }

    fn paths(&self) -> Vec<String> {
        self.nodes.lock().unwrap().keys().cloned().collect()
    }

    fn halfway(&self) {
        if let Some(hook) = self.at_half.lock().unwrap().as_ref() {
            hook();
        }
    }

    fn item(path: &str, node: &Node) -> RemoteItem {
        RemoteItem {
            name: name_of(path),
            is_dir: matches!(node, Node::Dir),
            size: match node {
                Node::File(bytes) => bytes.len() as u64,
                Node::Dir => 0,
            },
            modified_ms: 0,
        }
    }
}

impl RemoteSide for FakeServer {
    fn host(&self) -> String {
        "box.lan".to_owned()
    }

    fn can_resume(&self) -> bool {
        true
    }

    fn stat(&self, path: &str) -> Result<RemoteItem, IpcError> {
        match self.nodes.lock().unwrap().get(path) {
            Some(node) => Ok(Self::item(path, node)),
            None => Err(IpcError::new(
                ErrorCode::NotFound,
                format!("{path} isn't there."),
            )),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<RemoteItem>, IpcError> {
        let prefix = format!("{}/", path.trim_end_matches('/'));
        Ok(self
            .nodes
            .lock()
            .unwrap()
            .iter()
            .filter(|(p, _)| p.starts_with(&prefix) && !p[prefix.len()..].contains('/'))
            .map(|(p, node)| Self::item(p, node))
            .collect())
    }

    fn download(
        &self,
        path: &str,
        local: &Path,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<u64, IpcError> {
        let Some(Node::File(bytes)) = self.nodes.lock().unwrap().get(path).cloned() else {
            return Err(IpcError::new(ErrorCode::NotFound, "gone"));
        };
        let rest = &bytes[usize::try_from(from).unwrap()..];
        let mut file = fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(from > 0)
            .truncate(from == 0)
            .open(local)
            .map_err(IpcError::from)?;
        let half = rest.len() / 2;
        file.write_all(&rest[..half]).map_err(IpcError::from)?;
        self.halfway();
        if !watch(half as u64) {
            return Err(stopped());
        }
        if self.download_drops.load(Ordering::SeqCst) > 0 {
            self.download_drops.fetch_sub(1, Ordering::SeqCst);
            return Err(dropped());
        }
        file.write_all(&rest[half..]).map_err(IpcError::from)?;
        watch(rest.len() as u64);
        Ok(bytes.len() as u64)
    }

    fn partial_size(&self, path: &str) -> u64 {
        self.partials
            .lock()
            .unwrap()
            .get(path)
            .map_or(0, |p| p.len() as u64)
    }

    fn upload(
        &self,
        local: &Path,
        path: &str,
        from: u64,
        watch: &mut dyn FnMut(u64) -> bool,
    ) -> Result<(), IpcError> {
        self.starts.lock().unwrap().push(from);
        let bytes = fs::read(local).map_err(IpcError::from)?;
        let mut partial = self
            .partials
            .lock()
            .unwrap()
            .remove(path)
            .unwrap_or_default();
        assert!(
            partial.len() as u64 >= from,
            "resumed past what the partial holds"
        );
        partial.truncate(usize::try_from(from).unwrap());
        let rest = &bytes[usize::try_from(from).unwrap()..];
        let half = rest.len() / 2;
        partial.extend_from_slice(&rest[..half]);
        self.halfway();
        if !watch(half as u64) {
            self.partials
                .lock()
                .unwrap()
                .insert(path.to_owned(), partial);
            return Err(stopped());
        }
        if self.drops.load(Ordering::SeqCst) > 0 {
            self.drops.fetch_sub(1, Ordering::SeqCst);
            self.partials
                .lock()
                .unwrap()
                .insert(path.to_owned(), partial);
            return Err(dropped());
        }
        partial.extend_from_slice(&rest[half..]);
        if self.shorts.load(Ordering::SeqCst) > 0 {
            self.shorts.fetch_sub(1, Ordering::SeqCst);
            partial.pop();
        }
        watch(rest.len() as u64);
        // The partial takes its name; a name already there is refused.
        let mut nodes = self.nodes.lock().unwrap();
        if nodes.contains_key(path) {
            return Err(IpcError::new(
                ErrorCode::Invalid,
                format!("{path} is there."),
            ));
        }
        nodes.insert(path.to_owned(), Node::File(partial));
        Ok(())
    }

    fn make_folder(&self, path: &str) -> Result<(), IpcError> {
        let mut nodes = self.nodes.lock().unwrap();
        if nodes.contains_key(path) {
            return Err(IpcError::new(
                ErrorCode::Invalid,
                format!("{path} is there."),
            ));
        }
        nodes.insert(path.to_owned(), Node::Dir);
        Ok(())
    }

    fn rename(&self, from: &str, to: &str) -> Result<(), IpcError> {
        let mut nodes = self.nodes.lock().unwrap();
        if nodes.contains_key(to) {
            return Err(IpcError::new(ErrorCode::Invalid, format!("{to} is there.")));
        }
        let moving: Vec<String> = nodes
            .keys()
            .filter(|p| *p == from || p.starts_with(&format!("{from}/")))
            .cloned()
            .collect();
        for path in moving {
            let node = nodes.remove(&path).unwrap();
            nodes.insert(format!("{to}{}", &path[from.len()..]), node);
        }
        Ok(())
    }

    fn remove(&self, path: &str) -> Result<(), IpcError> {
        let mut nodes = self.nodes.lock().unwrap();
        if !nodes.contains_key(path) {
            return Err(IpcError::new(
                ErrorCode::NotFound,
                format!("{path} isn't there."),
            ));
        }
        nodes.retain(|p, _| p != path && !p.starts_with(&format!("{path}/")));
        Ok(())
    }

    fn remove_partial(&self, path: &str) {
        self.partials.lock().unwrap().remove(path);
    }

    fn mark_downloaded(&self, local: &Path) {
        self.marked.lock().unwrap().push(local.to_path_buf());
    }
}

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

/// Runs `job`, answering its questions in order from `answers`: its last progress and
/// every question it asked.
fn finish(job: impl JobWork + 'static, answers: &[Answer]) -> (JobProgress, Vec<Question>) {
    finish_with(job, answers, |_, _| {})
}

fn finish_with(
    job: impl JobWork + 'static,
    answers: &[Answer],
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
        let Some(&answer) = answers.get(asked.len()) else {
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
            *server.at_half.lock().unwrap() = Some(Box::new(move || queue.cancel(id)));
        },
    );
    assert_eq!(last.state, JobState::Cancelled);
    assert!(tree(dst.path()).is_empty(), "{:?}", tree(dst.path()));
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
    assert_eq!(server.partial_size("/srv/a.bin"), 0);
    assert_eq!(server.text("/srv/a.bin"), None);
    // One short arrival is sent again whole, from the start.
    let server = FakeServer::with(&[("/srv/", "")]);
    server.shorts.store(1, Ordering::SeqCst);
    let (last, _) = finish(
        upload(
            &server,
            &[src.path().join("a.bin")],
            "/srv",
            quick_env(&Arc::default(), || {}),
        ),
        &[],
    );
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(server.text("/srv/a.bin").as_deref(), Some("0123456789"));
    assert_eq!(*server.starts.lock().unwrap(), [0, 0]);
}

#[test]
fn an_upload_clash_keeps_both_or_replaces_through_a_free_name() {
    let server = FakeServer::with(&[("/srv/a.txt", "theirs")]);
    let src = tempfile::tempdir().unwrap();
    write(&src.path().join("a.txt"), "mine");
    let sources = [src.path().join("a.txt")];
    let (_, asked) = finish(
        upload(&server, &sources, "/srv", quick_env(&Arc::default(), || {})),
        &[Answer::KeepBoth],
    );
    assert!(
        matches!(asked.first(), Some(Question::Clash { .. })),
        "{asked:?}"
    );
    assert_eq!(server.text("/srv/a (2).txt").as_deref(), Some("mine"));
    assert_eq!(server.text("/srv/a.txt").as_deref(), Some("theirs"));
    let (_, _) = finish(
        upload(&server, &sources, "/srv", quick_env(&Arc::default(), || {})),
        &[Answer::Replace],
    );
    assert_eq!(server.text("/srv/a.txt").as_deref(), Some("mine"));
    assert_eq!(server.paths(), ["/srv", "/srv/a (2).txt", "/srv/a.txt"]);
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
    .with_env(quick_env(&Arc::default(), || {}));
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

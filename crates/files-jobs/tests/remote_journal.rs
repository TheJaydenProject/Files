//! A download that is running is known to the journal (review G27, DESIGN 10): should
//! Files stop before it ends, the next start offers the partial files it left.

mod common;

use std::sync::{Arc, Mutex};

use common::Recorder;
use common::fake_server::FakeServer;
use files_jobs::{CopyMode, JobState, Journal, Queue, RemoteCopyJob, RemoteEnv, RemoteSide};

#[test]
fn a_download_running_is_in_the_journal_until_it_ends() {
    let server = FakeServer::with(&[("/srv/a.txt", "alpha")]);
    let dst = tempfile::tempdir().unwrap();
    let journal = Arc::new(Journal::open(&dst.path().join("j.db")).unwrap());
    let into = dst.path().join("into");
    std::fs::create_dir(&into).unwrap();
    // What the journal holds half way through the file.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (look, kept) = (Arc::clone(&journal), Arc::clone(&seen));
    *server.at_half.lock().unwrap() = Some(Box::new(move |_: &FakeServer| {
        kept.lock().unwrap().extend(look.copies_left().unwrap());
    }));
    let side: Arc<dyn RemoteSide> = server.clone();
    let job = RemoteCopyJob::download(
        side,
        vec!["/srv/a.txt".to_owned()],
        into.clone(),
        CopyMode::Copy,
    )
    .with_env(RemoteEnv {
        free_space: |_| Ok(u64::MAX),
        sleep: Arc::new(|_| {}),
    })
    .journal(Arc::clone(&journal));
    let queue = Queue::new(|_| false);
    let rec = Recorder::new();
    let id = queue.start(Box::new(job), rec.sink());
    let last = rec.wait_end(id);
    assert_eq!(last.state, JobState::Done, "{:?}", last.error);
    assert_eq!(seen.lock().unwrap().as_slice(), [into]);
    assert!(journal.copies_left().unwrap().is_empty());
}

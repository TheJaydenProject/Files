//! The live connections the app keeps (Task 7.3): connected from a plain thread, as the
//! app's commands and listing threads are, and listed a batch at a time until stopped.

mod support;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use files_net::{Remotes, SshContext, server_key};
use support::{Script, ServerOptions, TestSecrets, TestServer};

/// A runtime for the test server; the code under test runs on files-net's own.
fn server(options: ServerOptions) -> (tokio::runtime::Runtime, TestServer) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(TestServer::start(options));
    (rt, server)
}

fn trusting(server: &TestServer) -> Arc<SshContext> {
    let ctx = SshContext::new(TestSecrets::new());
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    Arc::new(ctx)
}

/// Runs one operation on files-net's runtime as a remote job does, never told to stop.
fn run<T: Send + 'static>(
    remotes: &Remotes,
    moved: &std::sync::atomic::AtomicU64,
    work: impl std::future::Future<Output = Result<T, files_core::IpcError>> + Send + 'static,
) -> Result<T, files_core::IpcError> {
    remotes.run_watched(work, moved, &mut |_| true)
}

#[test]
fn a_live_server_takes_every_remote_job_operation() {
    use std::sync::atomic::{AtomicU64, Ordering};
    let (_rt, server) = server(ServerOptions::default());
    let remotes = Remotes::new().unwrap();
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    remotes
        .connect_ssh(server.connection("tester"), trusting(&server), ask)
        .unwrap();
    let link = remotes
        .link(&server_key("tester", "127.0.0.1", server.port()))
        .unwrap();
    let local = tempfile::tempdir().unwrap();
    std::fs::write(local.path().join("a.txt"), "alpha beta").unwrap();
    let none = AtomicU64::new(0);
    // New folder, then a file sent into it, counting its bytes.
    let l = link.clone();
    run(&remotes, &none, async move { l.make_folder("/docs").await }).unwrap();
    assert!(server.path("docs").is_dir());
    let moved = Arc::new(AtomicU64::new(0));
    let (l, counted, from) = (link.clone(), moved.clone(), local.path().join("a.txt"));
    run(&remotes, &moved, async move {
        l.upload_counted(&from, "/docs/a.txt", 0, &counted).await
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(server.path("docs/a.txt")).unwrap(),
        "alpha beta"
    );
    assert_eq!(moved.load(Ordering::SeqCst), 10);
    // Listed, looked at, and fetched back, counting.
    let l = link.clone();
    let names: Vec<String> = run(&remotes, &none, async move { l.entries("/docs").await })
        .unwrap()
        .iter()
        .map(|e| String::from_utf16_lossy(&e.name))
        .collect();
    assert_eq!(names, ["a.txt"]);
    let l = link.clone();
    let stat = run(
        &remotes,
        &none,
        async move { l.stat_path("/docs/a.txt").await },
    )
    .unwrap();
    assert_eq!((stat.size, stat.is_dir), (10, false));
    let fetched = Arc::new(AtomicU64::new(0));
    let (l, counted, into) = (link.clone(), fetched.clone(), local.path().join("b.txt"));
    let size = run(&remotes, &fetched, async move {
        l.download_counted("/docs/a.txt", &into, 0, &counted).await
    })
    .unwrap();
    assert_eq!(size, 10);
    assert_eq!(
        std::fs::read_to_string(local.path().join("b.txt")).unwrap(),
        "alpha beta"
    );
    // Renamed, never over a name taken; then the folder goes with what it holds.
    std::fs::write(server.path("docs/taken.txt"), "t").unwrap();
    let l = link.clone();
    assert!(
        run(&remotes, &none, async move {
            l.rename_path("/docs/a.txt", "/docs/taken.txt").await
        })
        .is_err()
    );
    let l = link.clone();
    run(&remotes, &none, async move {
        l.rename_path("/docs/a.txt", "/docs/c.txt").await
    })
    .unwrap();
    assert!(server.path("docs/c.txt").exists());
    let l = link.clone();
    run(&remotes, &none, async move { l.remove_path("/docs").await }).unwrap();
    assert!(!server.path("docs").exists());
}

#[test]
fn a_connection_is_kept_by_its_server_and_lists_from_a_plain_thread() {
    let (_rt, server) = server(ServerOptions {
        readdir_batch: 3,
        ..ServerOptions::default()
    });
    for i in 0..10 {
        std::fs::write(server.path(&format!("f{i}.txt")), "x").unwrap();
    }
    let remotes = Remotes::new().unwrap();
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    let live = remotes
        .connect_ssh(server.connection("tester"), trusting(&server), ask.clone())
        .unwrap();
    let key = server_key("tester", "127.0.0.1", server.port());
    assert_eq!(live.key, key);
    assert_eq!(live.home, "/");
    assert!(remotes.get(&key).is_some());
    assert_eq!(remotes.live().len(), 1);
    // Batches arrive as the server sends them.
    let mut batches = Vec::new();
    remotes
        .list(&live, "/", &AtomicBool::new(false), &mut |batch| {
            batches.push(batch.len())
        })
        .unwrap();
    assert_eq!(batches.iter().sum::<usize>(), 10);
    assert!(batches.len() >= 4, "{batches:?}");
    // A stopped listing hands over nothing more.
    let mut after_stop = 0;
    remotes
        .list(&live, "/", &AtomicBool::new(true), &mut |_| after_stop += 1)
        .unwrap();
    assert_eq!(after_stop, 0);
    // Connecting again to a server already connected reuses it, asking nothing.
    let silent = Script::new(Vec::new());
    let again = remotes
        .connect_ssh(
            server.connection("tester"),
            trusting(&server),
            silent.clone(),
        )
        .unwrap();
    assert!(Arc::ptr_eq(&live, &again));
    assert!(silent.asked().is_empty());
    assert!(remotes.disconnect(&key));
    assert!(remotes.get(&key).is_none());
    assert!(!remotes.disconnect(&key));
}

#[test]
fn server_keys_ignore_the_hosts_case() {
    assert_eq!(server_key("me", "Box.LAN", 22), "me@box.lan:22");
    assert_ne!(
        server_key("Me", "box.lan", 22),
        server_key("me", "box.lan", 22)
    );
}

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

/// A link on the test server: a junction, which it reports as a link (as a real server
/// reports a symbolic link).
fn link(at: &std::path::Path, to: &std::path::Path) {
    // cmd reads a "/" inside a path ("releases/42") as a switch.
    let windows_path = |p: &std::path::Path| p.to_string_lossy().replace('/', "\\");
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(windows_path(at))
        .arg(windows_path(to))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

#[test]
fn cancel_is_said_only_once_the_work_has_stopped() {
    // Review G28: work told to stop goes on until it next waits, so a request already on
    // its way (a rename sent) landed after "Cancelled" when that was said at once.
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    let remotes = Remotes::new().unwrap();
    let ended = Arc::new(AtomicBool::new(false));
    let marks = ended.clone();
    let given_up = remotes.run_watched(
        async move {
            // Busy where no abort reaches it, as a request being written is.
            std::thread::sleep(std::time::Duration::from_millis(600));
            marks.store(true, Ordering::SeqCst);
            Ok(())
        },
        &AtomicU64::new(0),
        &mut |_| false,
    );
    assert_eq!(given_up.unwrap_err().code, files_core::ErrorCode::Cancelled);
    assert!(
        ended.load(Ordering::SeqCst),
        "Cancelled was said while the work still ran"
    );
}

#[test]
fn a_question_for_a_window_that_closed_is_cancelled_without_being_told() {
    // Review G29: Tauri's emit_to says Ok when no window has the label, so a question a
    // Connect asks after its window closed waited for ever, holding a thread and a socket.
    use files_net::{Answer, Question, QuestionQueue};
    let queue = QuestionQueue::new();
    queue.cancel_window("files-2");
    let told = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let heard = told.clone();
    let asker = queue.asker_for(
        Some("files-2".to_owned()),
        Arc::new(move |_, _: &Question| {
            heard.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            true
        }),
    );
    let rt = tokio::runtime::Runtime::new().unwrap();
    let answer = rt.block_on(async {
        let asked = asker.ask(Question::UploadClash {
            name: "a.txt".to_owned(),
        });
        tokio::time::timeout(std::time::Duration::from_secs(2), asked).await
    });
    assert_eq!(answer, Ok(Answer::Cancel));
    assert_eq!(told.load(std::sync::atomic::Ordering::Relaxed), 0);
    assert!(queue.pending_for("files-2").is_empty());
}

#[test]
fn deleting_a_link_on_the_server_deletes_the_link_not_what_it_points_at() {
    // Review G2: ~/current -> ~/releases/42 keeps every file of release 42.
    let (_rt, server) = server(ServerOptions::default());
    std::fs::create_dir_all(server.path("releases/42")).unwrap();
    std::fs::write(server.path("releases/42/app.bin"), "app").unwrap();
    std::fs::create_dir(server.path("dir")).unwrap();
    std::fs::write(server.path("dir/f.txt"), "f").unwrap();
    link(&server.path("current"), &server.path("releases/42"));
    link(&server.path("dir/link"), &server.path("releases/42"));
    link(&server.path("dir/dangling"), &server.path("nowhere"));
    let remotes = Remotes::new().unwrap();
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    remotes
        .connect_ssh(server.connection("tester"), trusting(&server), ask)
        .unwrap();
    let link_to = remotes
        .link(&server_key("tester", "127.0.0.1", server.port()))
        .unwrap();
    let none = std::sync::atomic::AtomicU64::new(0);
    let l = link_to.clone();
    let removed = run(
        &remotes,
        &none,
        async move { l.remove_path("/current").await },
    );
    // What the link points at stays, whatever the delete said.
    assert!(server.path("releases/42/app.bin").exists(), "{removed:?}");
    removed.unwrap();
    assert!(std::fs::symlink_metadata(server.path("current")).is_err());
    // A folder holding a link and a link to nothing deletes fully, through neither.
    let l = link_to.clone();
    let removed = run(&remotes, &none, async move { l.remove_path("/dir").await });
    assert!(server.path("releases/42/app.bin").exists(), "{removed:?}");
    removed.unwrap();
    assert!(std::fs::symlink_metadata(server.path("dir")).is_err());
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
        l.upload_into_counted(
            &from,
            "/docs/a.txt.job.files-partial",
            "/docs/a.txt",
            0,
            &counted,
        )
        .await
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
fn big_folders_list_with_find_when_it_is_on_and_fall_back_when_it_cant() {
    // B-31: [net] find on, a folder is one exec; off, or a server that won't run it, SFTP.
    let names = |remotes: &Remotes, live: &Arc<files_net::LiveServer>| {
        let mut names = Vec::new();
        remotes
            .list(live, "/", &AtomicBool::new(false), &mut |batch| {
                names.extend(batch.iter().map(|e| String::from_utf16_lossy(&e.name)));
            })
            .unwrap();
        names.sort();
        names
    };
    let (_rt, gnu) = server(ServerOptions {
        find: support::FindMode::Gnu,
        ..ServerOptions::default()
    });
    for name in ["a.txt", "b.txt"] {
        std::fs::write(gnu.path(name), "x").unwrap();
    }
    let remotes = Remotes::new().unwrap();
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    let live = remotes
        .connect_ssh(gnu.connection("tester"), trusting(&gnu), ask)
        .unwrap();
    assert_eq!(names(&remotes, &live), ["a.txt", "b.txt"]);
    assert_eq!(gnu.exec_count(), 0, "off by default: SFTP");
    remotes.set_find(true);
    assert_eq!(names(&remotes, &live), ["a.txt", "b.txt"]);
    assert_eq!(
        gnu.exec_count(),
        2,
        "on: the connection's probe (13A fix X1), then one command for the folder"
    );
    assert_eq!(names(&remotes, &live), ["a.txt", "b.txt"]);
    assert_eq!(
        gnu.exec_count(),
        3,
        "probed once: one command a folder after that"
    );
    // A server that runs no commands: SFTP, and it isn't asked again.
    let (_rt2, refused) = server(ServerOptions::default());
    std::fs::write(refused.path("c.txt"), "x").unwrap();
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    let live = remotes
        .connect_ssh(refused.connection("tester"), trusting(&refused), ask)
        .unwrap();
    assert_eq!(names(&remotes, &live), ["c.txt"]);
    assert_eq!(names(&remotes, &live), ["c.txt"]);
    assert_eq!(refused.exec_count(), 1, "asked once, then SFTP");
}

#[test]
fn server_keys_ignore_the_hosts_case() {
    assert_eq!(server_key("me", "Box.LAN", 22), "me@box.lan:22");
    assert_ne!(
        server_key("Me", "box.lan", 22),
        server_key("me", "box.lan", 22)
    );
}

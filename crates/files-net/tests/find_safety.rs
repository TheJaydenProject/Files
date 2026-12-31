//! 13A's fix pass for find over SSH (B-31): no folder name in the command text (X1), a
//! folder reached through a link lists its contents (X9), and a server that takes the
//! command but never answers is left quickly and once (X10).

mod support;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use files_core::IpcError;
use files_net::{ListingRules, RemoteEvent, Remotes, SshContext, server_key};
use support::{FindMode, Script, ServerOptions, TestSecrets, TestServer};

/// The probe Files sends before any folder; the fake answers it as each kind of server.
const PROBE: &str = r"printf '%s\0' 'a'\''b\' && find / -maxdepth 0 -printf '%y\0'";

fn server(find: FindMode) -> (tokio::runtime::Runtime, TestServer) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(TestServer::start(ServerOptions {
        find,
        ..ServerOptions::default()
    }));
    (rt, server)
}

/// Connected, with `[net] find` on.
fn remotes_on(server: &TestServer) -> (Remotes, String) {
    let remotes = Remotes::new().unwrap();
    remotes.set_find(true);
    let ctx = SshContext::new(TestSecrets::new());
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    remotes
        .connect_ssh(server.connection("tester"), Arc::new(ctx), ask)
        .unwrap();
    (remotes, server_key("tester", "127.0.0.1", server.port()))
}

/// `path`'s names as the pane gets them, sorted, and the failure if it failed.
fn listed(remotes: &Remotes, key: &str, path: &str) -> (Vec<String>, Option<IpcError>) {
    let rules = ListingRules {
        use_cache: false,
        trust_seconds: 0,
        force_check: false,
    };
    let (mut names, mut failed) = (Vec::new(), None);
    remotes.list_cached(
        None,
        key,
        path,
        rules,
        0,
        &AtomicBool::new(false),
        &mut |event| match event {
            RemoteEvent::Batch(batch) => {
                names.extend(batch.iter().map(|e| String::from_utf16_lossy(&e.name)));
            }
            RemoteEvent::Failed(e) => failed = Some(e),
            _ => {}
        },
    );
    names.sort();
    (names, failed)
}

#[test]
fn a_folder_name_never_reaches_the_command_text() {
    // X1 (review A-C1): sshd runs the command text with the login shell, and fish, cmd.exe
    // and PowerShell quote differently from sh, so a folder name in it could run as a
    // command. The name travels as data, on stdin.
    let (_rt, server) = server(FindMode::Gnu);
    let (remotes, key) = remotes_on(&server);
    let hostile = "/a\\';touch pwned #$(id)`id`&calc;x'\n-y";
    let _ = listed(&remotes, &key, hostile);
    let texts = server.exec_texts();
    assert!(!texts.is_empty(), "find was asked");
    for text in &texts {
        for part in ["pwned", "$(id)", "`id`", "calc", "\n-y", "a\\'"] {
            assert!(
                !text.contains(part),
                "the command text holds {part:?}: {text:?}"
            );
        }
    }
    let mut whole = hostile.as_bytes().to_vec();
    whole.push(0);
    assert!(
        server.stdins().contains(&whole),
        "the folder went whole on stdin: {:?}",
        server.stdins()
    );
}

#[test]
fn the_probe_proves_a_posix_shell_before_any_folder() {
    // X1: under a login shell that isn't sh, the constant probe fails and nothing else is
    // sent; the folder lists over SFTP, and the probe isn't sent again.
    let (_rt, server) = server(FindMode::Fish);
    std::fs::write(server.path("a.txt"), "x").unwrap();
    let (remotes, key) = remotes_on(&server);
    let (names, failed) = listed(&remotes, &key, "/");
    assert!(failed.is_none(), "{failed:?}");
    assert_eq!(names, ["a.txt"]);
    let _ = listed(&remotes, &key, "/");
    assert_eq!(server.exec_texts(), [PROBE]);
}

#[test]
fn a_linked_folder_lists_through_find() {
    // X9 (review A-I1): find with -H, from the folder's own record, so a folder reached
    // through a link lists what it holds instead of nothing.
    let (_rt, server) = server(FindMode::Gnu);
    std::fs::create_dir(server.path("real")).unwrap();
    std::fs::write(server.path("real/a.txt"), "a").unwrap();
    std::fs::write(server.path("real/b.txt"), "b").unwrap();
    support::junction(&server.path("linked"), &server.path("real"));
    let (remotes, key) = remotes_on(&server);
    let (names, failed) = listed(&remotes, &key, "/linked");
    assert!(failed.is_none(), "{failed:?}");
    assert_eq!(names, ["a.txt", "b.txt"]);
    assert!(
        server.exec_texts().len() >= 2,
        "listed by find, not SFTP: {:?}",
        server.exec_texts()
    );
}

#[test]
fn a_find_answer_without_the_folders_own_record_is_not_an_empty_folder() {
    // X9: an answer with no records, even with exit 0, lists over SFTP instead.
    let (_rt, server) = server(FindMode::NoFolderRecord);
    std::fs::write(server.path("a.txt"), "x").unwrap();
    let (remotes, key) = remotes_on(&server);
    let (names, failed) = listed(&remotes, &key, "/");
    assert!(failed.is_none(), "{failed:?}");
    assert_eq!(names, ["a.txt"]);
}

#[test]
fn a_server_that_takes_the_command_and_never_answers_is_left_quickly_and_once() {
    // X10 (review A-I2): a key forced to sftp-server takes the command and waits; the
    // folder goes to SFTP after a short wait, and the connection isn't asked again.
    let (_rt, server) = server(FindMode::Silent);
    std::fs::write(server.path("a.txt"), "x").unwrap();
    let (remotes, key) = remotes_on(&server);
    let started = Instant::now();
    let (names, failed) = listed(&remotes, &key, "/");
    assert!(failed.is_none(), "{failed:?}");
    assert_eq!(names, ["a.txt"]);
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "took {:?}",
        started.elapsed()
    );
    let again = Instant::now();
    let _ = listed(&remotes, &key, "/");
    assert!(
        again.elapsed() < Duration::from_secs(5),
        "took {:?}",
        again.elapsed()
    );
    assert_eq!(server.exec_count(), 1, "asked once");
}

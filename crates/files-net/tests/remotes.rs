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

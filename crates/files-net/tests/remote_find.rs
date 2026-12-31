//! Task 13.6 (B-31): big remote folders listed with find over an exec channel, and the
//! fall back to SFTP when the server won't run it or its find isn't GNU find.

mod support;

use std::time::{Duration, Instant};

use files_net::{Fallback, SshContext, SshSession, connect, probe_find, remote_find};
use support::{FindMode, Script, ServerOptions, TestSecrets, TestServer};

async fn signed_in(server: &TestServer) -> SshSession {
    let ctx = SshContext::new(TestSecrets::new());
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    connect(&server.connection("tester"), &ctx, ask.as_ref())
        .await
        .unwrap()
}

#[tokio::test]
async fn gnu_find_lists_a_folder_in_one_command() {
    let server = TestServer::start(ServerOptions {
        find: FindMode::Gnu,
        ..ServerOptions::default()
    })
    .await;
    std::fs::write(server.path("notes.txt"), "hello there").unwrap();
    std::fs::create_dir(server.path("docs")).unwrap();
    std::fs::write(server.path("docs/inner.md"), "#").unwrap();
    let session = signed_in(&server).await;
    probe_find(&session).await.unwrap();
    let mut found = remote_find(&session, "/").await.unwrap();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    let names: Vec<(&str, char)> = found.iter().map(|r| (r.path.as_str(), r.kind)).collect();
    // One level: docs' own file isn't listed.
    assert_eq!(names, [("docs", 'd'), ("notes.txt", 'f')]);
    assert_eq!(found[1].size, 11);
    assert!(found[1].modified_secs > 1_577_836_800.0, "after 2020");
    assert_eq!(
        server.exec_count(),
        2,
        "the probe, then one command for the whole folder"
    );
}

#[tokio::test]
async fn non_gnu_find_falls_back() {
    // BusyBox and BSD find have no -printf: the folder goes back to the SFTP walk.
    let busybox = TestServer::start(ServerOptions {
        find: FindMode::BusyBox,
        ..ServerOptions::default()
    })
    .await;
    std::fs::write(busybox.path("a.txt"), "x").unwrap();
    let session = signed_in(&busybox).await;
    assert_eq!(probe_find(&session).await, Err(Fallback::NotGnuFind));
    // A server that runs no commands for this sign-in.
    let refused = TestServer::start(ServerOptions::default()).await;
    let session = signed_in(&refused).await;
    assert_eq!(probe_find(&session).await, Err(Fallback::ExecRefused));
}

#[tokio::test]
#[cfg_attr(
    debug_assertions,
    ignore = "timing: runs in release builds only (cargo test -p files-net --release --test remote_find)"
)]
async fn listing_100k_entries_takes_seconds_not_minutes() {
    // DESIGN 12: 100,000 names over SFTP at 50 ms a round trip take about 50 s; find
    // streams them after one round trip.
    let server = TestServer::start(ServerOptions {
        find: FindMode::Gnu,
        delay: Some(Duration::from_millis(25)),
        ..ServerOptions::default()
    })
    .await;
    for i in 0..100_000 {
        std::fs::write(server.path(&format!("f{i:06}")), b"").unwrap();
    }
    let session = signed_in(&server).await;
    probe_find(&session).await.unwrap();
    let started = Instant::now();
    let found = remote_find(&session, "/").await.unwrap();
    let took = started.elapsed();
    assert_eq!(found.len(), 100_000);
    assert!(took < Duration::from_secs(10), "took {took:?}");
}

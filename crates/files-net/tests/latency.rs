//! NFR-11 against the in-process SFTP server (DESIGN: "cached listing shown ≤ 100 ms;
//! connect and list 1,000 entries ≤ 1.5 s at 50 ms round trip"): the relay adds 25 ms each
//! way. No real server is used; timing against one is an owner item. The timing tests run
//! in release builds only, so a slower debug build on CI can't flake them:
//! `cargo test -p files-net --release --test latency` (numbers in DESIGN section 12).

mod support;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use files_net::{ListingRules, NetCache, RemoteEvent, Remotes, SshContext};
use support::{Script, ServerOptions, TestSecrets, TestServer};

/// A server behind `each_way` of latency, its root holding 1,000 files.
fn server_with_1000(each_way: Duration) -> (tokio::runtime::Runtime, TestServer) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(TestServer::start(ServerOptions {
        delay: Some(each_way),
        ..ServerOptions::default()
    }));
    for i in 0..1000 {
        std::fs::write(server.path(&format!("f{i:04}.txt")), "").unwrap();
    }
    (rt, server)
}

/// Connects with a typed password and lists the root: how long it took, and how many.
fn connect_and_list(server: &TestServer) -> (Duration, usize) {
    let ctx = SshContext::new(TestSecrets::new());
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    let remotes = Remotes::new().unwrap();
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    let started = Instant::now();
    let live = remotes
        .connect_ssh(server.connection("tester"), Arc::new(ctx), ask)
        .unwrap();
    let mut count = 0;
    remotes
        .list(&live, "/", &AtomicBool::new(false), &mut |batch| {
            count += batch.len()
        })
        .unwrap();
    (started.elapsed(), count)
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "timing: runs in release builds only (cargo test -p files-net --release --test latency)"
)]
fn connect_and_list_1000_entries_within_1_5_s_at_50_ms_round_trip() {
    let (_rt, server) = server_with_1000(Duration::from_millis(25));
    let (took, count) = connect_and_list(&server);
    assert_eq!(count, 1000);
    eprintln!("NFR-11: connect and list 1,000 entries at a 50 ms round trip: {took:?}");
    assert!(took <= Duration::from_millis(1500), "{took:?}");
}

/// The plan's reading, 50 ms each way (a 100 ms round trip): measured for the record,
/// with no limit of its own.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "timing: runs in release builds only (cargo test -p files-net --release --test latency)"
)]
fn connect_and_list_1000_entries_at_100_ms_round_trip_for_the_record() {
    let (_rt, server) = server_with_1000(Duration::from_millis(50));
    let (took, count) = connect_and_list(&server);
    assert_eq!(count, 1000);
    eprintln!("NFR-11 (record): connect and list 1,000 entries at a 100 ms round trip: {took:?}");
}

#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "timing: runs in release builds only (cargo test -p files-net --release --test latency)"
)]
fn a_cold_panes_cached_listing_shows_within_100_ms() {
    let dir = tempfile::tempdir().unwrap();
    let cache = NetCache::open(dir.path()).unwrap();
    let rows: Vec<files_win::RawEntry> = (0..1000)
        .map(|i| files_win::RawEntry {
            name: format!("f{i:04}.txt").encode_utf16().collect(),
            attributes: 0,
            size: 1,
            created: 0,
            modified: 0,
            accessed: 0,
            file_id: 0,
            reparse_tag: 0,
        })
        .collect();
    cache
        .store_listing("tester@127.0.0.1:22", "/", &rows, 1)
        .unwrap();
    let remotes = Remotes::new().unwrap();
    let rules = ListingRules {
        use_cache: true,
        trust_seconds: 60,
        force_check: false,
    };
    let started = Instant::now();
    let mut shown_after = None;
    remotes.list_cached(
        Some(&cache),
        "tester@127.0.0.1:22",
        "/",
        rules,
        2,
        &AtomicBool::new(false),
        &mut |event| {
            if let RemoteEvent::Batch(batch) = event
                && shown_after.is_none()
            {
                assert_eq!(batch.len(), 1000);
                shown_after = Some(started.elapsed());
            }
        },
    );
    let shown = shown_after.expect("the cached rows showed");
    eprintln!("NFR-11: a cold pane's 1,000 cached rows showed after {shown:?}");
    assert!(shown <= Duration::from_millis(100), "{shown:?}");
}

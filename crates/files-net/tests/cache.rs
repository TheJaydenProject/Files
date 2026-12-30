//! Task 7.4: cold panes open with the cached listing, a young listing is trusted without
//! asking the server, and Check now asks it anyway.

mod support;

use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use files_net::{ListingRules, NetCache, RemoteEvent, Remotes, SshContext, server_key};
use support::{Script, ServerOptions, TestSecrets, TestServer};

fn server() -> (tokio::runtime::Runtime, TestServer) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(TestServer::start(ServerOptions::default()));
    (rt, server)
}

fn connect(remotes: &Remotes, server: &TestServer) -> String {
    let ctx = SshContext::new(TestSecrets::new());
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    remotes
        .connect_ssh(server.connection("tester"), Arc::new(ctx), ask)
        .unwrap()
        .key
        .clone()
}

/// What a listing handed over: "batch N", "replace N", "done", "not connected".
fn events_of(
    remotes: &Remotes,
    cache: &NetCache,
    key: &str,
    rules: ListingRules,
    now_ms: i64,
) -> Vec<String> {
    let mut out = Vec::new();
    remotes.list_cached(
        Some(cache),
        key,
        "/",
        rules,
        now_ms,
        &AtomicBool::new(false),
        &mut |e| {
            out.push(match e {
                RemoteEvent::Batch(b) => format!("batch {}", b.len()),
                RemoteEvent::Replace(b) => format!("replace {}", b.len()),
                RemoteEvent::Done => "done".to_owned(),
                RemoteEvent::NotConnected => "not connected".to_owned(),
                RemoteEvent::Failed(e) => format!("failed {}", e.message),
            });
        },
    );
    out
}

const TRUST: ListingRules = ListingRules {
    use_cache: true,
    trust_seconds: 60,
    force_check: false,
};

#[test]
fn trust_listing_seconds_skips_the_server_check() {
    let (_rt, server) = server();
    for i in 0..5 {
        std::fs::write(server.path(&format!("f{i}.txt")), "x").unwrap();
    }
    let d = tempfile::tempdir().unwrap();
    let cache = NetCache::open(d.path()).unwrap();
    let remotes = Remotes::new().unwrap();
    let key = connect(&remotes, &server);
    // Nothing cached: read from the server, and kept.
    let first = events_of(&remotes, &cache, &key, TRUST, 1_000_000);
    assert_eq!(first.last().map(String::as_str), Some("done"), "{first:?}");
    assert_eq!(server.requests("opendir"), 1);
    assert_eq!(cache.listing(&key, "/").unwrap().entries.len(), 5);
    // Within 60 s: the cached listing, and no request goes out.
    let trusted = events_of(&remotes, &cache, &key, TRUST, 1_000_000 + 59_000);
    assert_eq!(trusted, ["batch 5", "done"]);
    assert_eq!(server.requests("opendir"), 1);
    // Older: shown at once, then read again and replaced.
    std::fs::write(server.path("new.txt"), "x").unwrap();
    let stale = events_of(&remotes, &cache, &key, TRUST, 1_000_000 + 61_000);
    assert_eq!(stale, ["batch 5", "done", "replace 6"]);
    assert_eq!(server.requests("opendir"), 2);
    // Check now asks the server however young the listing is; 0 always asks.
    let checked = events_of(
        &remotes,
        &cache,
        &key,
        ListingRules {
            force_check: true,
            ..TRUST
        },
        1_000_000 + 62_000,
    );
    assert_eq!(
        checked.last().map(String::as_str),
        Some("replace 6"),
        "{checked:?}"
    );
    let always = events_of(
        &remotes,
        &cache,
        &key,
        ListingRules {
            trust_seconds: 0,
            ..TRUST
        },
        1_000_000 + 62_001,
    );
    assert_eq!(
        always.last().map(String::as_str),
        Some("replace 6"),
        "{always:?}"
    );
    assert_eq!(server.requests("opendir"), 4);
    // net.cache off: nothing read from the cache, nothing kept.
    let off = events_of(
        &remotes,
        &cache,
        &key,
        ListingRules {
            use_cache: false,
            ..TRUST
        },
        1_000_000 + 62_002,
    );
    assert_eq!(off.first().map(String::as_str), Some("batch 6"), "{off:?}");
}

#[test]
fn cold_pane_serves_cached_listing_within_100_ms() {
    let d = tempfile::tempdir().unwrap();
    let key = server_key("me", "box.lan", 22);
    {
        let cache = NetCache::open(d.path()).unwrap();
        let entries: Vec<_> = (0..1_000)
            .map(|i| files_win::RawEntry {
                name: format!("file {i:04}.txt").encode_utf16().collect(),
                attributes: 0,
                size: i,
                created: 0,
                modified: 133_000_000_000_000_000,
                accessed: 0,
                file_id: 0,
                reparse_tag: 0,
            })
            .collect();
        cache.store_listing(&key, "/", &entries, 1).unwrap();
    }
    // Files started again: nothing is connected.
    let cache = NetCache::open(d.path()).unwrap();
    let remotes = Remotes::new().unwrap();
    let started = Instant::now();
    let mut first = None;
    let mut events = Vec::new();
    remotes.list_cached(
        Some(&cache),
        &key,
        "/",
        TRUST,
        10,
        &AtomicBool::new(false),
        &mut |e| {
            if first.is_none() {
                first = Some(started.elapsed());
            }
            events.push(match e {
                RemoteEvent::Batch(b) => format!("batch {}", b.len()),
                RemoteEvent::NotConnected => "not connected".to_owned(),
                _ => "other".to_owned(),
            });
        },
    );
    assert_eq!(events, ["batch 1000", "not connected"]);
    let first = first.unwrap();
    assert!(
        first.as_millis() <= 100,
        "the cached listing took {first:?}"
    );
    // Nothing cached and nothing connected: only the words.
    let mut bare = Vec::new();
    remotes.list_cached(
        Some(&cache),
        &server_key("me", "other", 22),
        "/",
        TRUST,
        10,
        &AtomicBool::new(false),
        &mut |e| bare.push(matches!(e, RemoteEvent::NotConnected)),
    );
    assert_eq!(bare, [true]);
}

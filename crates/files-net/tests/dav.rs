//! The WebDAV place against an in-process server on 127.0.0.1 (no real server is used).

mod dav_server;
mod support;

use std::sync::atomic::AtomicBool;

use dav_server::{DavOptions, DavServer};
use files_core::{Address, ErrorCode};
use files_net::{DavClient, ListingRules, Question, RemoteEvent, Remotes, Secret};
use support::{Script, TestSecrets};

fn client(server: &DavServer) -> DavClient {
    DavClient::new(false, "127.0.0.1", Some(server.port), "", None).unwrap()
}

fn rows(entries: &[files_win::RawEntry]) -> Vec<(String, bool, u64)> {
    let mut rows: Vec<_> = entries
        .iter()
        .map(|e| (String::from_utf16_lossy(&e.name), e.is_dir(), e.size))
        .collect();
    rows.sort();
    rows
}

#[tokio::test]
async fn lists_and_reads_ranges() {
    let server = DavServer::start(DavOptions::default()).await;
    server.mkcol("/docs/").await;
    server.mkcol("/docs/sub/").await;
    server.put("/docs/a.txt", b"0123456789abcdef").await;
    server.put("/docs/My%20Notes.txt", b"hi").await;
    let dav = client(&server);

    let mut entries = Vec::new();
    dav.list("/docs", &mut |batch| entries.extend(batch))
        .await
        .unwrap();
    assert_eq!(
        rows(&entries),
        vec![
            ("My Notes.txt".to_owned(), false, 2),
            ("a.txt".to_owned(), false, 16),
            ("sub".to_owned(), true, 0),
        ]
    );
    // Times come across as Windows ticks (after 2020).
    assert!(entries.iter().all(|e| e.modified > 132_223_104_000_000_000));

    // A range reads only those bytes: the server is asked for them alone.
    assert_eq!(
        dav.read_range("/docs/a.txt", 4, 6).await.unwrap(),
        b"456789"
    );
    assert!(
        server
            .seen()
            .iter()
            .any(|s| s.method == "GET" && s.range.as_deref() == Some("bytes=4-9")),
        "{:?}",
        server.seen()
    );
    // Names with spaces go out encoded and come back whole.
    assert_eq!(
        dav.read_range("/docs/My Notes.txt", 0, 100).await.unwrap(),
        b"hi"
    );
    let stat = dav.stat("/docs/a.txt").await.unwrap();
    assert_eq!((stat.size, stat.is_dir), (16, false));
    let missing = dav.stat("/docs/none.txt").await.unwrap_err();
    assert_eq!(missing.code, ErrorCode::NotFound);
}

#[tokio::test]
async fn put_then_move_is_atomic_upload() {
    let server = DavServer::start(DavOptions::default()).await;
    server.mkcol("/docs/").await;
    server.put("/docs/a.txt", b"old").await;
    let dir = tempfile::tempdir().unwrap();
    let local = dir.path().join("a.txt");
    std::fs::write(&local, b"the new content").unwrap();
    let dav = client(&server);

    let mut sent = 0;
    dav.upload(&local, "/docs/a.txt", &mut |n| sent = n)
        .await
        .unwrap();
    assert_eq!(sent, 15);
    // The bytes went to the partial name, which was then moved over the real one.
    let writes: Vec<_> = server
        .seen()
        .into_iter()
        .filter(|s| s.method == "PUT" || s.method == "MOVE")
        .collect();
    assert_eq!(writes.len(), 2, "{writes:?}");
    assert_eq!(
        (writes[0].method.as_str(), writes[0].path.as_str()),
        ("PUT", "/docs/a.txt.files-partial")
    );
    assert_eq!(
        (writes[1].method.as_str(), writes[1].path.as_str()),
        ("MOVE", "/docs/a.txt.files-partial")
    );
    assert!(
        writes[1]
            .destination
            .as_deref()
            .is_some_and(|d| d.ends_with("/docs/a.txt")),
        "{writes:?}"
    );
    assert_eq!(server.get("/docs/a.txt").await.unwrap(), b"the new content");
    assert_eq!(server.get("/docs/a.txt.files-partial").await, None);
}

#[tokio::test]
async fn malformed_propfind_fails_only_that_folder() {
    let server = DavServer::start(DavOptions {
        broken_folder: Some("/broken/".to_owned()),
        ..DavOptions::default()
    })
    .await;
    server.mkcol("/broken/").await;
    server.mkcol("/fine/").await;
    server.put("/fine/x.txt", b"x").await;
    let dav = client(&server);

    let failed = dav.list("/broken", &mut |_| {}).await.unwrap_err();
    assert_eq!(failed.code, ErrorCode::Internal);
    assert!(failed.message.contains("broken"), "{}", failed.message);
    // The parser's words go with it, for the log.
    assert!(
        failed.detail.as_deref().is_some_and(|d| !d.is_empty()),
        "{failed:?}"
    );
    // The same server's other folders list as before.
    let mut entries = Vec::new();
    dav.list("/fine", &mut |batch| entries.extend(batch))
        .await
        .unwrap();
    assert_eq!(rows(&entries), vec![("x.txt".to_owned(), false, 1)]);
}

#[tokio::test]
async fn folders_rename_copy_and_delete_never_replace() {
    let server = DavServer::start(DavOptions::default()).await;
    server.mkcol("/docs/").await;
    server.put("/docs/a.txt", b"a").await;
    server.put("/docs/b.txt", b"b").await;
    let dav = client(&server);

    dav.mkdir("/docs/new folder").await.unwrap();
    dav.copy("/docs/a.txt", "/docs/new folder/a.txt")
        .await
        .unwrap();
    assert_eq!(server.get("/docs/new%20folder/a.txt").await.unwrap(), b"a");
    // A name already taken is refused, never replaced.
    let taken = dav.rename("/docs/a.txt", "/docs/b.txt").await.unwrap_err();
    assert_eq!(taken.code, ErrorCode::Invalid);
    assert_eq!(server.get("/docs/b.txt").await.unwrap(), b"b");
    dav.rename("/docs/a.txt", "/docs/c.txt").await.unwrap();
    assert_eq!(server.get("/docs/a.txt").await, None);
    dav.remove("/docs/c.txt").await.unwrap();
    assert_eq!(server.get("/docs/c.txt").await, None);
    dav.remove("/docs/new folder").await.unwrap();
    assert_eq!(server.get("/docs/new%20folder/a.txt").await, None);
}

#[test]
fn a_webdav_server_connects_when_asked_and_keeps_a_typed_password() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(DavServer::start(DavOptions {
        sign_in: Some(("me".to_owned(), "dav-pw".to_owned())),
        ..DavOptions::default()
    }));
    rt.block_on(server.mkcol("/docs/"));
    rt.block_on(server.put("/docs/a.txt", b"a"));
    let at = Address::parse(&format!("http://me@127.0.0.1:{}/docs", server.port)).unwrap();
    let remotes = Remotes::new().unwrap();
    let secrets = TestSecrets::new();

    // Not connected until asked: nothing is listed, and nothing was sent.
    let key = format!("http://me@127.0.0.1:{}", server.port);
    let rules = ListingRules {
        use_cache: false,
        trust_seconds: 0,
        force_check: false,
    };
    let mut cold = Vec::new();
    remotes.list_cached(
        None,
        &key,
        "/docs",
        rules,
        0,
        &AtomicBool::new(false),
        &mut |e| cold.push(matches!(e, RemoteEvent::NotConnected)),
    );
    assert_eq!(cold, [true]);
    assert!(server.seen().is_empty());

    // A wrong password, then the right one, kept when asked.
    let ask = Script::new(vec![
        support::password("nope", false),
        support::password("dav-pw", true),
    ]);
    let live = remotes
        .connect_dav(&at, secrets.clone(), ask.clone())
        .unwrap();
    assert_eq!(live.key, key);
    let asked = ask.asked();
    assert!(
        matches!(
            asked.as_slice(),
            [
                Question::Password { wrong: false, .. },
                Question::Password { wrong: true, .. }
            ]
        ),
        "{asked:?}"
    );
    assert!(remotes.live().iter().any(|(k, _)| *k == key));

    // Listed through the live server, from a plain thread.
    let mut names = Vec::new();
    remotes.list_cached(
        None,
        &key,
        "/docs",
        rules,
        0,
        &AtomicBool::new(false),
        &mut |e| {
            if let RemoteEvent::Batch(batch) = e {
                names.extend(batch.iter().map(|e| String::from_utf16_lossy(&e.name)));
            }
        },
    );
    assert_eq!(names, ["a.txt"]);

    // Over plain http:// nothing is kept or sent on its own: the next sign-in asks again
    // (a password kept for https:// is never the one sent to http://).
    assert!(remotes.disconnect(&key));
    let again = Script::new(vec![support::password("dav-pw", true)]);
    remotes
        .connect_dav(&at, secrets.clone(), again.clone())
        .unwrap();
    assert!(
        matches!(
            again.asked().as_slice(),
            [Question::Password { wrong: false, .. }]
        ),
        "{:?}",
        again.asked()
    );
}

#[test]
fn a_webdav_sign_in_with_no_user_asks_for_one() {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(DavServer::start(DavOptions {
        sign_in: Some(("me".to_owned(), "dav-pw".to_owned())),
        ..DavOptions::default()
    }));
    let at = Address::parse(&format!("http://127.0.0.1:{}/", server.port)).unwrap();
    let remotes = Remotes::new().unwrap();
    let ask = Script::new(vec![files_net::Answer::Texts(vec![
        Secret::new("me"),
        Secret::new("dav-pw"),
    ])]);
    let live = remotes
        .connect_dav(&at, TestSecrets::new(), ask.clone())
        .unwrap();
    // The user who signed in names the connection.
    assert_eq!(live.key, format!("http://me@127.0.0.1:{}", server.port));
    assert!(matches!(ask.asked().as_slice(), [Question::Prompts { .. }]));
}

#[tokio::test]
async fn a_server_that_wants_a_sign_in_gets_basic_auth() {
    let server = DavServer::start(DavOptions {
        sign_in: Some(("me".to_owned(), "dav-pw".to_owned())),
        ..DavOptions::default()
    })
    .await;
    let anonymous = client(&server);
    let refused = anonymous.list("/", &mut |_| {}).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::NeedsAnswer);
    assert!(
        refused.message.contains("wants a sign-in"),
        "{}",
        refused.message
    );

    let wrong = DavClient::new(
        false,
        "127.0.0.1",
        Some(server.port),
        "me",
        Some(Secret::new("nope".to_owned())),
    )
    .unwrap();
    assert_eq!(
        wrong.list("/", &mut |_| {}).await.unwrap_err().code,
        ErrorCode::NeedsAnswer
    );
    let signed_in = DavClient::new(
        false,
        "127.0.0.1",
        Some(server.port),
        "me",
        Some(Secret::new("dav-pw".to_owned())),
    )
    .unwrap();
    signed_in.list("/", &mut |_| {}).await.unwrap();
}

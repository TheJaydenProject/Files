//! What the remote jobs ask of a live server (review G3, G7, G13, G28, G32, G33), against
//! the test servers on 127.0.0.1: an upload never replaces, a partial file is made anew,
//! times come over, an aborted request leaves a working session, and a WebDAV GET cut
//! short is an error.

mod support;

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use files_net::{DavClient, RemoteLink, Remotes, SshContext, server_key};
use support::{Script, ServerOptions, TestSecrets, TestServer};

fn server(options: ServerOptions) -> (tokio::runtime::Runtime, TestServer) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let server = rt.block_on(TestServer::start(options));
    (rt, server)
}

/// A connection to `server`, and its link.
fn connected(server: &TestServer) -> (Remotes, RemoteLink) {
    let remotes = Remotes::new().unwrap();
    let ctx = SshContext::new(TestSecrets::new());
    ctx.host_keys
        .lock()
        .unwrap()
        .pin("127.0.0.1", server.port(), &server.host_key());
    let ask = Script::new(vec![support::password("secret-pw", false)]);
    remotes
        .connect_ssh(server.connection("tester"), Arc::new(ctx), ask)
        .unwrap();
    let link = remotes
        .link(&server_key("tester", "127.0.0.1", server.port()))
        .unwrap();
    (remotes, link)
}

fn run<T: Send + 'static>(
    remotes: &Remotes,
    work: impl std::future::Future<Output = Result<T, files_core::IpcError>> + Send + 'static,
) -> Result<T, files_core::IpcError> {
    remotes.run_watched(work, &AtomicU64::new(0), &mut |_| true)
}

#[test]
fn a_job_upload_never_replaces_and_makes_its_partial_anew() {
    let (_rt, server) = server(ServerOptions::default());
    std::fs::write(server.path("a.txt"), "theirs").unwrap();
    std::fs::write(server.path("b.txt.job1.files-partial"), "another job's").unwrap();
    let local = tempfile::tempdir().unwrap();
    std::fs::write(local.path().join("a.txt"), "mine").unwrap();
    let (remotes, link) = connected(&server);
    // A name taken: the upload fails, and the server's file stays (G3).
    let (l, from) = (link.clone(), local.path().join("a.txt"));
    let landed = run(&remotes, async move {
        l.upload_into_counted(
            &from,
            "/a.txt.job1.files-partial",
            "/a.txt",
            0,
            &AtomicU64::new(0),
        )
        .await
    });
    assert!(landed.is_err());
    assert_eq!(
        std::fs::read_to_string(server.path("a.txt")).unwrap(),
        "theirs"
    );
    // A partial file another job has is never written over (G7).
    let (l, from) = (link.clone(), local.path().join("a.txt"));
    let made = run(&remotes, async move {
        l.upload_into_counted(
            &from,
            "/b.txt.job1.files-partial",
            "/b.txt",
            0,
            &AtomicU64::new(0),
        )
        .await
    });
    assert!(made.is_err());
    assert_eq!(
        std::fs::read_to_string(server.path("b.txt.job1.files-partial")).unwrap(),
        "another job's"
    );
    // Free names: it lands, and the partial is gone.
    let (l, from) = (link.clone(), local.path().join("a.txt"));
    run(&remotes, async move {
        l.upload_into_counted(
            &from,
            "/c.txt.job1.files-partial",
            "/c.txt",
            0,
            &AtomicU64::new(0),
        )
        .await
    })
    .unwrap();
    assert_eq!(
        std::fs::read_to_string(server.path("c.txt")).unwrap(),
        "mine"
    );
    assert!(!server.path("c.txt.job1.files-partial").exists());
}

#[test]
fn a_sent_file_takes_the_time_it_has_here() {
    // G33: SETSTAT gives the server's copy this PC's modified time.
    let (_rt, server) = server(ServerOptions::default());
    std::fs::write(server.path("t.txt"), "t").unwrap();
    let (remotes, link) = connected(&server);
    let l = link.clone();
    run(&remotes, async move {
        l.set_modified("/t.txt", 1_700_000_000_000).await;
        Ok(())
    })
    .unwrap();
    let got = std::fs::metadata(server.path("t.txt"))
        .unwrap()
        .modified()
        .unwrap();
    let secs = got.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    assert_eq!(secs, 1_700_000_000);
}

#[test]
fn a_request_given_up_leaves_a_fresh_session_for_the_next() {
    // G28 and G32: Cancelled comes once the work stopped, and the SFTP session is opened
    // again, so no late reply is taken for another request's.
    let (_rt, server) = server(ServerOptions::default());
    let local = tempfile::tempdir().unwrap();
    let big = local.path().join("big.bin");
    std::fs::write(&big, vec![7u8; 4 * 1024 * 1024]).unwrap();
    let (remotes, link) = connected(&server);
    let (l, from) = (link.clone(), big.clone());
    let given_up = remotes.run_watched(
        async move {
            l.upload_into_counted(
                &from,
                "/big.bin.job2.files-partial",
                "/big.bin",
                0,
                &AtomicU64::new(0),
            )
            .await
        },
        &AtomicU64::new(0),
        &mut |_| false,
    );
    assert_eq!(given_up.unwrap_err().code, files_core::ErrorCode::Cancelled);
    remotes
        .reopen_sftp(&server_key("tester", "127.0.0.1", server.port()))
        .unwrap();
    let link = remotes
        .link(&server_key("tester", "127.0.0.1", server.port()))
        .unwrap();
    let listed = run(&remotes, async move { link.entries("/").await }).unwrap();
    assert!(
        listed
            .iter()
            .all(|e| String::from_utf16_lossy(&e.name) != "big.bin")
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_webdav_download_cut_short_is_an_error() {
    // A server that promises 100 bytes, sends 10 and hangs up.
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut request = [0u8; 4096];
        let _ = stream.read(&mut request).await;
        let _ = stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n0123456789")
            .await;
        let _ = stream.shutdown().await;
    });
    let client = DavClient::new(false, "127.0.0.1", Some(port), "", None).unwrap();
    let local = tempfile::tempdir().unwrap();
    let got = client
        .download("/a.bin", &local.path().join("a.bin"), 0, &mut |_| {})
        .await;
    assert!(got.is_err(), "{got:?}");
}

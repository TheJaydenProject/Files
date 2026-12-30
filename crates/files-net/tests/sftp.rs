//! Task 7.3: the SFTP place: listing, ranged reads, resumable uploads that never leave
//! half a file under its real name, and deletes with no recycle bin.

mod support;

use files_net::{SFTP_CAPS, SftpClient, SshContext, SshSession, connect};
use files_win::FILE_ATTRIBUTE_DIRECTORY;
use support::{Script, ServerOptions, TestSecrets, TestServer};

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
async fn lists_a_remote_folder() {
    let server = TestServer::start(ServerOptions {
        readdir_batch: 2,
        ..ServerOptions::default()
    })
    .await;
    std::fs::write(server.path("notes.txt"), "hello there").unwrap();
    std::fs::write(server.path("b.bin"), vec![7u8; 4096]).unwrap();
    std::fs::create_dir(server.path("docs")).unwrap();
    std::fs::write(server.path("docs/inner.md"), "#").unwrap();
    let session = signed_in(&server).await;
    let sftp = SftpClient::open(&session).await.unwrap();
    let mut batches = Vec::new();
    sftp.list("/", &mut |batch| batches.push(batch))
        .await
        .unwrap();
    // One batch per READDIR reply, as the server sent them.
    assert!(batches.len() >= 2, "{} batches", batches.len());
    let mut entries: Vec<_> = batches.into_iter().flatten().collect();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<String> = entries
        .iter()
        .map(|e| String::from_utf16_lossy(&e.name))
        .collect();
    // No "." or "..".
    assert_eq!(names, ["b.bin", "docs", "notes.txt"]);
    assert_eq!(entries[0].size, 4096);
    assert!(entries[1].attributes & FILE_ATTRIBUTE_DIRECTORY != 0);
    assert!(entries[2].attributes & FILE_ATTRIBUTE_DIRECTORY == 0);
    assert_eq!(entries[2].size, 11);
    // Times arrive as Windows' 100 ns ticks since 1601: after 2020 (ticks of 1 Jan 2020).
    assert!(
        entries[2].modified > 132_223_104_000_000_000,
        "{}",
        entries[2].modified
    );
    // The home folder, which `~` stands for, resolves on the server.
    assert_eq!(sftp.real_path("~").await.unwrap(), "/");
    assert_eq!(sftp.real_path("~/docs").await.unwrap(), "/docs");
    let mut inner = Vec::new();
    sftp.list("~/docs", &mut |batch| inner.extend(batch))
        .await
        .unwrap();
    assert_eq!(inner.len(), 1);
    // A folder that isn't there fails, naming it.
    let missing = sftp.list("/nope", &mut |_| {}).await.unwrap_err();
    assert_eq!(missing.code, files_core::ErrorCode::NotFound);
}

#[tokio::test]
async fn reads_a_range_without_fetching_the_whole_file() {
    let server = TestServer::start(ServerOptions::default()).await;
    let content: Vec<u8> = (0..1_000_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(server.path("big.bin"), &content).unwrap();
    let session = signed_in(&server).await;
    let sftp = SftpClient::open(&session).await.unwrap();
    let before = server.file_bytes_sent();
    let part = sftp.read_range("/big.bin", 500_000, 1000).await.unwrap();
    assert_eq!(part, content[500_000..501_000]);
    let sent = server.file_bytes_sent() - before;
    assert!(
        sent < 70_000,
        "the server sent {sent} bytes for a 1,000-byte range"
    );
    // Past the end, a range is what there is.
    let tail = sftp.read_range("/big.bin", 999_990, 100).await.unwrap();
    assert_eq!(tail, content[999_990..]);
    let stat = sftp.stat("/big.bin").await.unwrap();
    assert_eq!((stat.size, stat.is_dir), (1_000_000, false));
}

/// Review Focus 2, the SFTP side: a cut-short upload leaves its partial file, and the next
/// try goes on from where it ends without the real name ever holding part of the file.
/// The product's side is the remote copy job (F7 and F8 into a server folder): it asks
/// partial_size and resumes after 1, 2, 4 and 8 seconds while the file here is unchanged
/// (files-jobs tests/remote.rs). Remote edits send their copy from the start each time.
#[tokio::test]
async fn upload_resumes_after_drop_and_never_tears() {
    let server = TestServer::start(ServerOptions::default()).await;
    // What the real name holds until the new file is whole.
    std::fs::write(server.path("big.bin"), b"the old version").unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("big.bin");
    let content: Vec<u8> = (0..1_048_576u32).map(|i| (i % 253) as u8).collect();
    std::fs::write(&local, &content).unwrap();
    let session = signed_in(&server).await;
    let sftp = SftpClient::open(&session).await.unwrap();
    // The network drops half way through.
    server.cut_after_upload(512 * 1024);
    let dropped = sftp
        .upload(&local, "/big.bin", 0, &mut |_| {})
        .await
        .unwrap_err();
    assert_eq!(dropped.code, files_core::ErrorCode::RemoteDown);
    assert!(dropped.retryable);
    // The real name never held part of the new file.
    assert_eq!(
        std::fs::read(server.path("big.bin")).unwrap(),
        b"the old version"
    );
    let partial = server.path("big.bin.files-partial");
    let kept = std::fs::metadata(&partial).unwrap().len();
    assert!(kept > 0 && kept < 1_048_576, "{kept} bytes kept");
    // After reconnecting the upload goes on from where the partial file ends.
    let session = signed_in(&server).await;
    let sftp = SftpClient::open(&session).await.unwrap();
    let from = sftp.partial_size("/big.bin").await;
    assert_eq!(from, kept);
    let mut last = 0;
    sftp.upload(&local, "/big.bin", from, &mut |done| last = done)
        .await
        .unwrap();
    assert_eq!(last, 1_048_576);
    assert_eq!(std::fs::read(server.path("big.bin")).unwrap(), content);
    assert!(
        !partial.exists(),
        "the partial file was renamed over the real one"
    );
}

#[tokio::test]
async fn without_posix_rename_the_old_file_goes_only_once_the_new_one_is_whole() {
    let server = TestServer::start(ServerOptions {
        posix_rename: false,
        ..ServerOptions::default()
    })
    .await;
    std::fs::write(server.path("a.txt"), b"old").unwrap();
    let local_dir = tempfile::tempdir().unwrap();
    let local = local_dir.path().join("a.txt");
    std::fs::write(&local, b"brand new").unwrap();
    let session = signed_in(&server).await;
    let sftp = SftpClient::open(&session).await.unwrap();
    sftp.upload(&local, "/a.txt", 0, &mut |_| {}).await.unwrap();
    assert_eq!(std::fs::read(server.path("a.txt")).unwrap(), b"brand new");
    assert!(!server.path("a.txt.files-partial").exists());
}

#[tokio::test]
async fn delete_always_asks() {
    // No recycle bin on a server: Files' delete asks every time, as for a share.
    assert_eq!(
        SFTP_CAPS,
        files_net::RemoteCaps {
            writable: true,
            recycle_bin: false,
            watch: false
        }
    );
    let server = TestServer::start(ServerOptions::default()).await;
    std::fs::write(server.path("gone.txt"), b"x").unwrap();
    std::fs::create_dir(server.path("empty")).unwrap();
    let session = signed_in(&server).await;
    let sftp = SftpClient::open(&session).await.unwrap();
    sftp.remove("/gone.txt").await.unwrap();
    sftp.remove("/empty").await.unwrap();
    assert!(!server.path("gone.txt").exists() && !server.path("empty").exists());
    // Made, renamed, and a name already taken is refused rather than replaced.
    sftp.mkdir("/made").await.unwrap();
    assert!(server.path("made").is_dir());
    std::fs::write(server.path("one.txt"), b"1").unwrap();
    std::fs::write(server.path("two.txt"), b"2").unwrap();
    assert!(sftp.rename("/one.txt", "/two.txt").await.is_err());
    sftp.rename("/one.txt", "/three.txt").await.unwrap();
    assert!(server.path("three.txt").exists());
}

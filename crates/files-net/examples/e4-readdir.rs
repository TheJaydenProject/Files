//! Experiment E-4 (DESIGN 12): entries per READDIR reply from OpenSSH 9.x's sftp-server,
//! for a 100,000-entry folder. Runs Windows' own sftp-server.exe as a local child process
//! over its stdin and stdout (no network, no sshd, no keys), on a temp folder it fills:
//! `cargo run -p files-net --example e4-readdir -- [sftp-server.exe] [entries]`.

use std::collections::BTreeMap;
use std::time::Instant;

use russh_sftp::client::RawSftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::protocol::StatusCode;

/// CREATE_NO_WINDOW: the child runs without a console window.
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let server = args
        .next()
        .unwrap_or_else(|| r"C:\Windows\System32\OpenSSH\sftp-server.exe".to_owned());
    let entries: usize = args
        .next()
        .map_or(100_000, |n| n.parse().expect("a number of entries"));

    let dir = tempfile::tempdir().expect("a temp folder");
    let filling = Instant::now();
    for i in 0..entries {
        std::fs::File::create(dir.path().join(format!("entry-{i:06}.txt"))).expect("a file");
    }
    println!("made {entries} files in {:?}", filling.elapsed());

    let mut child = tokio::process::Command::new(&server)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .kill_on_drop(true)
        .spawn()
        .expect("sftp-server starts");
    let stream = tokio::io::join(
        child.stdout.take().expect("its stdout"),
        child.stdin.take().expect("its stdin"),
    );
    let sftp = RawSftpSession::new(stream);
    let version = sftp.init().await.expect("SFTP starts");
    println!(
        "SFTP version {}, extensions {:?}",
        version.version,
        version.extensions.keys().collect::<Vec<_>>()
    );

    // Windows' sftp-server names a drive's folders /C:/like/this.
    let path = format!("/{}", dir.path().display().to_string().replace('\\', "/"));
    let handle = sftp
        .opendir(path.as_str())
        .await
        .expect("the folder opens")
        .handle;
    let mut sizes: BTreeMap<usize, usize> = BTreeMap::new();
    let (mut replies, mut total) = (0usize, 0usize);
    let listing = Instant::now();
    loop {
        match sftp.readdir(handle.clone()).await {
            Ok(name) => {
                replies += 1;
                total += name.files.len();
                *sizes.entry(name.files.len()).or_default() += 1;
            }
            Err(SftpError::Status(status)) if status.status_code == StatusCode::Eof => break,
            Err(e) => panic!("READDIR failed: {e}"),
        }
    }
    let took = listing.elapsed();
    let _ = sftp.close(handle).await;
    println!(
        "E-4: {total} entries in {replies} READDIR replies, {:.1} per reply; \
         listed in {took:?} with no added latency",
        total as f64 / replies.max(1) as f64
    );
    println!("entries per reply -> replies: {sizes:?}");
}

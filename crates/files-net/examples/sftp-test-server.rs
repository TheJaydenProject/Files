//! A local SFTP server for trying remote places by hand: it serves one folder on
//! 127.0.0.1 with password sign-in (`secret-pw`), as files-net's tests do. Nothing on
//! another machine can reach it.
//!
//! Run: `cargo run -p files-net --example sftp-test-server -- <folder> [port]`

#[path = "../tests/support/mod.rs"]
mod support;

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() {
    let mut args = std::env::args().skip(1);
    let Some(folder) = args.next() else {
        eprintln!("usage: sftp-test-server <folder> [port]");
        std::process::exit(2);
    };
    let port = args.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let server = support::TestServer::start_serving(
        support::ServerOptions::default(),
        std::path::PathBuf::from(folder),
        port,
    )
    .await;
    println!(
        "listening on 127.0.0.1:{} (user any, password secret-pw)",
        server.port()
    );
    println!("host key {}", files_net::fingerprint(&server.host_key()));
    // Runs until the process is stopped.
    std::future::pending::<()>().await;
}

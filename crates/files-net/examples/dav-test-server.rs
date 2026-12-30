//! Serves a copy of a folder over WebDAV on 127.0.0.1, for checking the WebDAV place by
//! hand: `cargo run -p files-net --example dav-test-server -- <folder> [port] [user:pw]`.
//! The files are copied into memory at start; nothing is written back to the folder.

#[path = "../tests/dav_server/mod.rs"]
mod dav_server;

use std::path::Path;

use dav_server::{DavOptions, DavServer};

fn encoded(path: &str) -> String {
    path.split('/')
        .map(|name| {
            percent_encoding::utf8_percent_encode(name, percent_encoding::NON_ALPHANUMERIC)
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("/")
}

async fn copy_in(server: &DavServer, folder: &Path, at: &str) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = format!("{at}{name}");
        if entry.path().is_dir() {
            server.mkcol(&format!("{}/", encoded(&path))).await;
            Box::pin(copy_in(server, &entry.path(), &format!("{path}/"))).await;
        } else if let Ok(bytes) = std::fs::read(entry.path()) {
            server.put(&encoded(&path), &bytes).await;
        }
    }
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let folder = args.next().expect("a folder to serve");
    let port = args
        .next()
        .map_or(0, |p| p.parse::<u16>().expect("a port number"));
    let sign_in = args
        .next()
        .and_then(|s| s.split_once(':').map(|(u, p)| (u.to_owned(), p.to_owned())));
    let server = DavServer::start_on(
        port,
        DavOptions {
            sign_in,
            ..DavOptions::default()
        },
    )
    .await;
    copy_in(&server, Path::new(&folder), "/").await;
    println!("dav-test-server on 127.0.0.1:{}", server.port);
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
    }
}

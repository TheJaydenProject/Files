//! A WebDAV server for the tests, on 127.0.0.1 and an in-memory folder tree (DESIGN 13
//! "Network tests"): the `dav-server` crate behind a hyper loop that records each request,
//! can ask for a sign-in, and can answer one folder's PROPFIND with broken XML.
#![allow(dead_code)]

use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use dav_server::DavHandler;
use dav_server::body::Body;
use dav_server::fakels::FakeLs;
use dav_server::memfs::MemFs;
use http_body_util::Full;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;

/// One request as the server saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub method: String,
    /// As sent, `%xx` and all.
    pub path: String,
    pub range: Option<String>,
    pub destination: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct DavOptions {
    /// A folder (`/broken/`) whose PROPFIND gets a reply cut short.
    pub broken_folder: Option<String>,
    /// `(user, password)` that every request must carry as Basic auth.
    pub sign_in: Option<(String, String)>,
}

pub struct DavServer {
    pub port: u16,
    handler: DavHandler,
    seen: Arc<Mutex<Vec<Seen>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for DavServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn header(req: &Request<hyper::body::Incoming>, name: &str) -> Option<String> {
    req.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned)
}

impl DavServer {
    pub async fn start(options: DavOptions) -> DavServer {
        DavServer::start_on(0, options).await
    }

    /// On `port` of 127.0.0.1 (0: any free one).
    pub async fn start_on(port: u16, options: DavOptions) -> DavServer {
        let handler = DavHandler::builder()
            .filesystem(MemFs::new())
            .locksystem(FakeLs::new())
            .build_handler();
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
            .await
            .unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let task = {
            let (handler, seen) = (handler.clone(), seen.clone());
            tokio::spawn(async move {
                loop {
                    let Ok((stream, _)) = listener.accept().await else {
                        return;
                    };
                    let (handler, seen, options) = (handler.clone(), seen.clone(), options.clone());
                    tokio::spawn(async move {
                        let service = service_fn(move |req: Request<hyper::body::Incoming>| {
                            let (handler, seen, options) =
                                (handler.clone(), seen.clone(), options.clone());
                            async move {
                                Ok::<_, Infallible>(answer(&handler, &seen, &options, req).await)
                            }
                        });
                        let _ = http1::Builder::new()
                            .serve_connection(TokioIo::new(stream), service)
                            .await;
                    });
                }
            })
        };
        DavServer {
            port,
            handler,
            seen,
            task,
        }
    }

    /// Every request so far.
    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }

    async fn direct(&self, method: &str, path: &str, body: &[u8]) -> Response<Body> {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("Overwrite", "T")
            .body(Full::new(Bytes::copy_from_slice(body)))
            .unwrap();
        self.handler.handle(req).await
    }

    /// Makes a folder (`/docs/`), straight through the handler.
    pub async fn mkcol(&self, path: &str) {
        let status = self.direct("MKCOL", path, b"").await.status();
        assert!(status.is_success(), "MKCOL {path}: {status}");
    }

    /// Writes a file (`/docs/a%20b.txt`), straight through the handler.
    pub async fn put(&self, path: &str, bytes: &[u8]) {
        let status = self.direct("PUT", path, bytes).await.status();
        assert!(status.is_success(), "PUT {path}: {status}");
    }

    /// A file's bytes, or None when it isn't there.
    pub async fn get(&self, path: &str) -> Option<Vec<u8>> {
        use http_body_util::BodyExt;
        let response = self.direct("GET", path, b"").await;
        if response.status() != StatusCode::OK {
            return None;
        }
        Some(
            response
                .into_body()
                .collect()
                .await
                .ok()?
                .to_bytes()
                .to_vec(),
        )
    }
}

async fn answer(
    handler: &DavHandler,
    seen: &Mutex<Vec<Seen>>,
    options: &DavOptions,
    req: Request<hyper::body::Incoming>,
) -> Response<Body> {
    seen.lock().unwrap().push(Seen {
        method: req.method().to_string(),
        path: req.uri().path().to_owned(),
        range: header(&req, "range"),
        destination: header(&req, "destination"),
    });
    if let Some((user, password)) = &options.sign_in {
        use base64::Engine;
        let expected = format!(
            "Basic {}",
            base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"))
        );
        if header(&req, "authorization").as_deref() != Some(expected.as_str()) {
            return Response::builder()
                .status(StatusCode::UNAUTHORIZED)
                .header("WWW-Authenticate", "Basic realm=\"files-test\"")
                .body(Body::empty())
                .unwrap();
        }
    }
    if let Some(broken) = &options.broken_folder
        && req.method().as_str() == "PROPFIND"
        && req.uri().path().trim_end_matches('/') == broken.trim_end_matches('/')
    {
        return Response::builder()
            .status(StatusCode::MULTI_STATUS)
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(Body::from(format!(
                r#"<?xml version="1.0"?><D:multistatus xmlns:D="DAV:"><D:response><D:href>{broken}</D:href><D:propstat>"#
            )))
            .unwrap();
    }
    handler.handle(req).await
}

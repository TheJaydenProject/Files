//! The WebDAV place (DESIGN D-23, 10): a small client of Files' own on reqwest. PROPFIND
//! (Depth 1) lists a folder, a ranged GET reads part of a file, and an upload PUTs
//! `<name>.files-partial` and MOVEs it over the real name, so the real name never holds
//! half a file. TLS checks certificates against Windows' own store, so company roots work.

use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use files_core::{ErrorCode, IpcError};
use files_win::RawEntry;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use reqwest::{Method, StatusCode};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::dav_xml::{DavProps, parse_propfind};
use crate::{RemoteCaps, RemoteStat, Secret};

/// A WebDAV folder: writable, no recycle bin (deletes always ask, and the pane shows the
/// "No recycle bin" chip), not watched.
pub const DAV_CAPS: RemoteCaps = RemoteCaps {
    writable: true,
    recycle_bin: false,
    watch: false,
};

/// What a path segment keeps as it is: letters, digits and `-._~` (RFC 3986's unreserved
/// characters); everything else goes out as `%xx`.
const SEGMENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// The three properties a listing needs.
const PROPFIND_BODY: &str = r#"<?xml version="1.0" encoding="utf-8"?><D:propfind xmlns:D="DAV:"><D:prop><D:resourcetype/><D:getcontentlength/><D:getlastmodified/></D:prop></D:propfind>"#;

/// The largest PROPFIND reply Files reads: a server's reply is untrusted input.
const LISTING_LIMIT: usize = 64 * 1024 * 1024;
/// Bytes handed to an upload's body at a time.
const CHUNK: usize = 64 * 1024;
const TICKS_PER_SEC: i64 = 10_000_000;
const EPOCH_GAP_SECS: i64 = 11_644_473_600;

/// One WebDAV server, signed in with Basic auth when a password is given.
pub struct DavClient {
    http: reqwest::Client,
    /// `https://host[:port]`, no slash at the end.
    origin: String,
    /// `host[:port]`, as messages name the server.
    host: String,
    user: String,
    password: Option<Secret>,
}

/// rustls with ring, as SSH uses, checking certificates with Windows' own verifier.
fn tls_config() -> Result<rustls::ClientConfig, rustls::Error> {
    use rustls_platform_verifier::BuilderVerifierExt;
    // SIMPLIFICATION: rustls marks ring deprecated because it has no post-quantum key
    // exchange; the provider that has one, aws-lc-rs, carries a licence deny.toml doesn't
    // allow. Classical key exchange is what most WebDAV servers offer today. Upgrade path:
    // switch providers here once one with post-quantum groups passes cargo deny.
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    Ok(rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()?
        .with_platform_verifier()?
        .with_no_client_auth())
}

fn setup_failed(detail: String) -> IpcError {
    IpcError::new(
        ErrorCode::Internal,
        "Files couldn't set up a WebDAV connection.",
    )
    .with_detail(detail)
}

impl DavClient {
    pub fn new(
        tls: bool,
        host: &str,
        port: Option<u16>,
        user: &str,
        password: Option<Secret>,
    ) -> Result<DavClient, IpcError> {
        let bracketed = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_owned()
        };
        let authority = match port {
            Some(port) => format!("{bracketed}:{port}"),
            None => bracketed,
        };
        let origin = format!("{}://{authority}", if tls { "https" } else { "http" });
        let tls = tls_config().map_err(|e| setup_failed(e.to_string()))?;
        // Redirects are followed only on the same server: the sign-in goes nowhere else.
        let policy = reqwest::redirect::Policy::custom(|attempt| {
            let first = attempt.previous().first().map(|u| u.origin());
            if attempt.previous().len() < 5 && first == Some(attempt.url().origin()) {
                attempt.follow()
            } else {
                attempt.stop()
            }
        });
        let http = reqwest::Client::builder()
            .tls_backend_preconfigured(tls)
            .connect_timeout(crate::CONNECT_TIMEOUT)
            .read_timeout(crate::IDLE_TIMEOUT)
            .redirect(policy)
            .build()
            .map_err(|e| setup_failed(chain(&e)))?;
        Ok(DavClient {
            http,
            origin,
            host: authority,
            user: user.to_owned(),
            password,
        })
    }

    /// `host[:port]`, as messages name the server.
    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    /// `path`'s URL, each name `%xx`-encoded; a trailing `/` is kept.
    fn url(&self, path: &str) -> String {
        let mut url = self.origin.clone();
        for name in path.split('/').filter(|n| !n.is_empty()) {
            url.push('/');
            url.extend(utf8_percent_encode(name, SEGMENT));
        }
        if url.len() == self.origin.len() || path.ends_with('/') {
            url.push('/');
        }
        url
    }

    fn request(&self, method: Method, path: &str) -> reqwest::RequestBuilder {
        let request = self.http.request(method, self.url(path));
        match &self.password {
            Some(password) => request.basic_auth(&self.user, Some(password.expose())),
            None => request,
        }
    }

    /// Sends `request`; a status outside 2xx becomes Files' words for `path`.
    async fn send(
        &self,
        request: reqwest::RequestBuilder,
        path: &str,
    ) -> Result<reqwest::Response, IpcError> {
        let response = request.send().await.map_err(|e| self.network_error(&e))?;
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(self.status_error(response.status(), path))
        }
    }

    async fn propfind(&self, path: &str, depth: &str) -> Result<Vec<DavProps>, IpcError> {
        let method = Method::from_bytes(b"PROPFIND").map_err(|e| setup_failed(e.to_string()))?;
        let request = self
            .request(method, path)
            .header("Depth", depth)
            .header("Content-Type", "application/xml; charset=utf-8")
            .body(PROPFIND_BODY);
        let mut response = self.send(request, path).await?;
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| self.network_error(&e))? {
            if body.len() + chunk.len() > LISTING_LIMIT {
                return Err(IpcError::new(
                    ErrorCode::TooBig,
                    format!(
                        "{}'s listing of {} is larger than the {} MB Files reads.",
                        self.host,
                        shown_name(path),
                        LISTING_LIMIT >> 20
                    ),
                ));
            }
            body.extend_from_slice(&chunk);
        }
        parse_propfind(&String::from_utf8_lossy(&body)).map_err(|e| {
            tracing::warn!(host = %self.host, path, error = %e, "unreadable PROPFIND reply");
            IpcError::new(
                ErrorCode::Internal,
                format!(
                    "{} sent a listing of {} that Files couldn't read.",
                    self.host,
                    shown_name(path)
                ),
            )
            .with_detail(e.0)
        })
    }

    /// Lists `path` (PROPFIND, Depth 1), handing its entries over in one batch; the folder
    /// itself is left out.
    pub async fn list(
        &self,
        path: &str,
        on_batch: &mut (dyn FnMut(Vec<RawEntry>) + Send),
    ) -> Result<(), IpcError> {
        let folder = format!("{}/", path.trim_end_matches('/'));
        let props = self.propfind(&folder, "1").await?;
        on_batch(listed(folder.trim_end_matches('/'), &props));
        Ok(())
    }

    pub async fn stat(&self, path: &str) -> Result<RemoteStat, IpcError> {
        let props = self.propfind(path, "0").await?;
        let found = props
            .first()
            .ok_or_else(|| self.status_error(StatusCode::NOT_FOUND, path))?;
        Ok(RemoteStat {
            size: found.size,
            is_dir: found.is_dir,
            mtime: if found.modified == 0 {
                0
            } else {
                found.modified / TICKS_PER_SEC - EPOCH_GAP_SECS
            },
            is_link: false,
        })
    }

    /// The size of the file at `path`; 0 when there is none.
    pub async fn size_of(&self, path: &str) -> u64 {
        match self.stat(path).await {
            Ok(stat) if !stat.is_dir => stat.size,
            _ => 0,
        }
    }

    /// At most `len` bytes of `path` from `offset`, asking the server for those alone.
    pub async fn read_range(&self, path: &str, offset: u64, len: u32) -> Result<Vec<u8>, IpcError> {
        if len == 0 {
            return Ok(Vec::new());
        }
        let last = offset + u64::from(len) - 1;
        let request = self
            .request(Method::GET, path)
            .header("Range", format!("bytes={offset}-{last}"));
        let mut response = match self.send(request, path).await {
            Err(e) if e.code == ErrorCode::Invalid && e.detail.as_deref() == Some("HTTP 416") => {
                // Past the end: nothing there.
                return Ok(Vec::new());
            }
            other => other?,
        };
        // A server that ignores Range sends the whole file: skip to the part asked for.
        let mut skip = if response.status() == StatusCode::PARTIAL_CONTENT {
            0
        } else {
            offset
        };
        let mut out = Vec::with_capacity(len as usize);
        while out.len() < len as usize {
            let Some(chunk) = response.chunk().await.map_err(|e| self.network_error(&e))? else {
                break;
            };
            let start = usize::try_from(skip.min(chunk.len() as u64)).unwrap_or(chunk.len());
            skip -= start as u64;
            let rest = &chunk[start..];
            let room = len as usize - out.len();
            out.extend_from_slice(&rest[..rest.len().min(room)]);
        }
        Ok(out)
    }

    /// Uploads `local` to `remote` through `<remote>.files-partial`, telling `progress`
    /// the bytes sent; the real name changes only when the partial file is whole, by a
    /// MOVE over it. A WebDAV PUT can't resume, so a dropped upload starts again.
    pub async fn upload(
        &self,
        local: &Path,
        remote: &str,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<(), IpcError> {
        let partial = format!("{remote}.files-partial");
        let size = tokio::fs::metadata(local)
            .await
            .map_err(IpcError::from)?
            .len();
        let mut file = tokio::fs::File::open(local).await.map_err(IpcError::from)?;
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(4);
        let request = self
            .request(Method::PUT, &partial)
            .header("Content-Length", size)
            .body(reqwest::Body::wrap_stream(Chunks(rx)));
        // The file is read here, beside the request, so progress is told on this task.
        let feed = async move {
            let mut sent = 0u64;
            let mut buffer = vec![0u8; CHUNK];
            loop {
                match file.read(&mut buffer).await {
                    Ok(0) => return,
                    Ok(n) => {
                        if tx.send(Ok(buffer[..n].to_vec())).await.is_err() {
                            return;
                        }
                        sent += n as u64;
                        progress(sent);
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e)).await;
                        return;
                    }
                }
            }
        };
        let (sent, ()) = tokio::join!(self.send(request, &partial), feed);
        sent?;
        let move_over = self
            .request(
                Method::from_bytes(b"MOVE").map_err(|e| setup_failed(e.to_string()))?,
                &partial,
            )
            .header("Destination", self.url(remote))
            .header("Overwrite", "T");
        self.send(move_over, remote).await?;
        Ok(())
    }

    /// A remote job's upload (review G3, G7): `local` PUT to the partial file `partial` with
    /// If-None-Match: * (never over another file), then MOVEd to `remote` with Overwrite: F,
    /// which never replaces: when something took the name meanwhile it fails and both
    /// stay. (`upload`, the edit round trip's, replaces.) A PUT can't resume.
    pub async fn upload_into(
        &self,
        local: &Path,
        partial: &str,
        remote: &str,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<(), IpcError> {
        let size = tokio::fs::metadata(local)
            .await
            .map_err(IpcError::from)?
            .len();
        let mut file = tokio::fs::File::open(local).await.map_err(IpcError::from)?;
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<Vec<u8>, std::io::Error>>(4);
        let request = self
            .request(Method::PUT, partial)
            .header("Content-Length", size)
            .header("If-None-Match", "*")
            .body(reqwest::Body::wrap_stream(Chunks(rx)));
        let feed = async move {
            let mut sent = 0u64;
            let mut buffer = vec![0u8; CHUNK];
            loop {
                match file.read(&mut buffer).await {
                    Ok(0) => return,
                    Ok(n) => {
                        if tx.send(Ok(buffer[..n].to_vec())).await.is_err() {
                            return;
                        }
                        sent += n as u64;
                        progress(sent);
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e)).await;
                        return;
                    }
                }
            }
        };
        let (sent, ()) = tokio::join!(self.send(request, partial), feed);
        match sent {
            // If-None-Match: * with the partial's name taken (RFC 9110 13.1.2).
            Err(e) if e.detail.as_deref() == Some("HTTP 412") => {
                return Err(already_there(partial));
            }
            other => other?,
        };
        self.move_or_copy(b"MOVE", partial, remote).await
    }

    /// Deletes a file (or a collection with all it holds: WebDAV has no other DELETE).
    pub async fn remove_file(&self, path: &str) -> Result<(), IpcError> {
        self.send(self.request(Method::DELETE, path), path)
            .await
            .map(|_| ())
    }

    /// Deletes a folder that holds nothing; one holding anything stays and it fails.
    pub async fn remove_empty_folder(&self, path: &str) -> Result<(), IpcError> {
        let mut held = 0usize;
        self.list(path, &mut |batch| held += batch.len()).await?;
        if held > 0 {
            return Err(IpcError::new(
                ErrorCode::Invalid,
                format!("{} isn't empty.", shown_name(path)),
            ));
        }
        let folder = format!("{}/", path.trim_end_matches('/'));
        self.send(self.request(Method::DELETE, &folder), path)
            .await
            .map(|_| ())
    }

    /// Downloads `remote` into `local` from byte `from` (appending to what `local` holds),
    /// telling `progress` the bytes so far; the count downloaded in all.
    pub async fn download(
        &self,
        remote: &str,
        local: &Path,
        from: u64,
        progress: &mut (dyn FnMut(u64) + Send),
    ) -> Result<u64, IpcError> {
        let mut request = self.request(Method::GET, remote);
        if from > 0 {
            request = request.header("Range", format!("bytes={from}-"));
        }
        let mut response = self.send(request, remote).await?;
        // A server that ignores Range sends it all: start the copy again.
        let from = if response.status() == StatusCode::PARTIAL_CONTENT {
            from
        } else {
            0
        };
        let mut file = tokio::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(from == 0)
            .append(from > 0)
            .open(local)
            .await
            .map_err(IpcError::from)?;
        let mut offset = from;
        while let Some(chunk) = response.chunk().await.map_err(|e| self.network_error(&e))? {
            file.write_all(&chunk).await.map_err(IpcError::from)?;
            offset += chunk.len() as u64;
            progress(offset);
        }
        file.flush().await.map_err(IpcError::from)?;
        Ok(offset)
    }

    pub async fn mkdir(&self, path: &str) -> Result<(), IpcError> {
        let method = Method::from_bytes(b"MKCOL").map_err(|e| setup_failed(e.to_string()))?;
        let folder = format!("{}/", path.trim_end_matches('/'));
        match self.send(self.request(method, &folder), path).await {
            // MKCOL on a name in use is refused with 405 (RFC 4918 9.3.1).
            Err(e) if e.detail.as_deref() == Some("HTTP 405") => Err(already_there(path)),
            other => other.map(|_| ()),
        }
    }

    /// Renames `from` to `to`; a name already taken is refused, never replaced.
    pub async fn rename(&self, from: &str, to: &str) -> Result<(), IpcError> {
        self.move_or_copy(b"MOVE", from, to).await
    }

    /// Copies `from` to `to` on the server, folders with all they hold; never replaces.
    pub async fn copy(&self, from: &str, to: &str) -> Result<(), IpcError> {
        self.move_or_copy(b"COPY", from, to).await
    }

    async fn move_or_copy(&self, method: &[u8], from: &str, to: &str) -> Result<(), IpcError> {
        let method = Method::from_bytes(method).map_err(|e| setup_failed(e.to_string()))?;
        let request = self
            .request(method, from)
            .header("Destination", self.url(to))
            .header("Overwrite", "F")
            .header("Depth", "infinity");
        match self.send(request, from).await {
            // Overwrite: F with the name taken (RFC 4918 9.8.5, 9.9.4).
            Err(e) if e.detail.as_deref() == Some("HTTP 412") => Err(already_there(to)),
            other => other.map(|_| ()),
        }
    }

    /// Deletes a file, or a folder with all it holds, for good: there is no recycle bin.
    pub async fn remove(&self, path: &str) -> Result<(), IpcError> {
        let target = if self.stat(path).await?.is_dir {
            format!("{}/", path.trim_end_matches('/'))
        } else {
            path.to_owned()
        };
        self.send(self.request(Method::DELETE, &target), path)
            .await
            .map(|_| ())
    }

    /// An HTTP status in Files' words, naming the server and the file or folder.
    fn status_error(&self, status: StatusCode, path: &str) -> IpcError {
        let name = shown_name(path);
        let host = &self.host;
        let error = match status {
            StatusCode::UNAUTHORIZED => {
                IpcError::new(ErrorCode::NeedsAnswer, format!("{host} wants a sign-in."))
            }
            StatusCode::FORBIDDEN => IpcError::new(
                ErrorCode::AccessDenied,
                format!("{host} refused access to {name}."),
            ),
            StatusCode::NOT_FOUND | StatusCode::GONE => {
                IpcError::new(ErrorCode::NotFound, format!("{name} isn't on {host}."))
            }
            StatusCode::LOCKED => {
                IpcError::new(ErrorCode::InUse, format!("{name} is locked on {host}."))
            }
            StatusCode::RANGE_NOT_SATISFIABLE => {
                IpcError::new(ErrorCode::Invalid, format!("{name} is shorter than that."))
            }
            StatusCode::INSUFFICIENT_STORAGE => {
                IpcError::new(ErrorCode::TooBig, format!("{host} is out of space."))
            }
            status if status.is_server_error() => IpcError::new(
                ErrorCode::RemoteDown,
                format!("{host} couldn't do that to {name}."),
            )
            .retryable(),
            _ => IpcError::new(
                ErrorCode::Internal,
                format!("{host} couldn't do that to {name}."),
            ),
        };
        error.with_detail(format!("HTTP {}", status.as_u16()))
    }

    fn network_error(&self, e: &reqwest::Error) -> IpcError {
        let host = &self.host;
        let message = if e.is_timeout() {
            format!("{host} stopped answering.")
        } else if e.is_connect() {
            format!("Files couldn't reach {host}.")
        } else {
            format!("The connection to {host} was lost.")
        };
        IpcError::new(ErrorCode::RemoteDown, message)
            .retryable()
            .with_detail(chain(e))
    }
}

/// Signs in to the WebDAV server at `tls`/`host`/`port` by reading `path`: with no
/// password, or the one Credential Manager keeps for `user`, first; when the server wants
/// a sign-in, asking (up to three times, saying when the last one was refused). With no
/// user, the question asks for one too. A typed password is kept only when the person
/// asked and the server took it.
pub async fn sign_in_dav(
    tls: bool,
    host: &str,
    port: Option<u16>,
    user: &str,
    path: &str,
    secrets: &dyn crate::SecretStore,
    ask: &dyn crate::Questions,
) -> Result<DavClient, IpcError> {
    use crate::{Answer, Prompt, Question};
    let server = DavClient::new(tls, host, port, "", None)?;
    let label = server.host().to_owned();
    // What Credential Manager keeps the password under: webdav:<user>@<host[:port]>.
    let for_secret = |user: &str| crate::Connection {
        id: String::new(),
        kind: crate::ConnKind::Webdav,
        name: label.clone(),
        host: server.origin.clone(),
        user: user.to_owned(),
        port: None,
        path: None,
        options: std::collections::BTreeMap::new(),
    };
    // A kept password is sent on its own only over https://; plain http:// would show it
    // to anyone on the way, so there it's asked for each time and never kept.
    let saved = if user.is_empty() || !tls {
        None
    } else {
        secrets.load(&for_secret(user))?
    };
    let mut wrong = saved.is_some();
    let first = DavClient::new(tls, host, port, user, saved)?;
    match first.stat(path).await {
        Ok(_) => return Ok(first),
        Err(e) if e.code == ErrorCode::NeedsAnswer => {}
        Err(e) => return Err(e),
    }
    let cancelled = || {
        IpcError::new(
            ErrorCode::Cancelled,
            format!("Files didn't connect to {label}."),
        )
    };
    for _ in 0..3 {
        let (who, password, save) = if user.is_empty() {
            let question = Question::Prompts {
                host: label.clone(),
                name: format!("{label} wants a sign-in"),
                instructions: String::new(),
                prompts: vec![
                    Prompt {
                        text: "User".to_owned(),
                        echo: true,
                    },
                    Prompt {
                        text: "Password".to_owned(),
                        echo: false,
                    },
                ],
            };
            match ask.ask(question).await {
                Answer::Texts(texts) if texts.len() == 2 => {
                    (texts[0].expose().trim().to_owned(), texts[1].clone(), false)
                }
                _ => return Err(cancelled()),
            }
        } else {
            let question = Question::Password {
                user: user.to_owned(),
                host: label.clone(),
                wrong,
            };
            match ask.ask(question).await {
                Answer::Text { text, save } => (user.to_owned(), text, save),
                _ => return Err(cancelled()),
            }
        };
        let client = DavClient::new(tls, host, port, &who, Some(password.clone()))?;
        match client.stat(path).await {
            Ok(_) => {
                if save && tls {
                    // A password that can't be kept still signed in; it's asked again later.
                    if let Err(e) = secrets.save(&for_secret(&who), &password) {
                        tracing::warn!(error = %e.message, "a WebDAV password wasn't kept");
                    }
                }
                return Ok(client);
            }
            Err(e) if e.code == ErrorCode::NeedsAnswer => wrong = true,
            Err(e) => return Err(e),
        }
    }
    Err(IpcError::new(
        ErrorCode::AccessDenied,
        format!("{label} didn't take the sign-in."),
    ))
}

/// An upload's body: chunks as the file is read.
struct Chunks(tokio::sync::mpsc::Receiver<Result<Vec<u8>, std::io::Error>>);

impl futures_core::Stream for Chunks {
    type Item = Result<Vec<u8>, std::io::Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

fn already_there(path: &str) -> IpcError {
    IpcError::new(
        ErrorCode::Invalid,
        format!("“{}” is already there.", shown_name(path)),
    )
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The entries of the folder `own` in a PROPFIND reply: only what is one name below it.
/// The folder itself, `.`, `..`, and a row that isn't a single name below it (a broken
/// server's `..`, a name holding an encoded `/`) are left out (review G24).
fn listed(own: &str, props: &[DavProps]) -> Vec<RawEntry> {
    let prefix = format!("{}/", own.trim_end_matches('/'));
    props
        .iter()
        .filter_map(|p| {
            let name = p.path.trim_end_matches('/').strip_prefix(prefix.as_str())?;
            crate::is_one_name(name).then(|| entry_of(name, p))
        })
        .collect()
}

/// A file's or folder's name as messages give it; `/` for the root.
fn shown_name(path: &str) -> &str {
    match name_of(path.trim_end_matches('/')) {
        "" => "/",
        name => name,
    }
}

/// An error with its causes, for the log and "Copy diagnostics".
fn chain(e: &(dyn std::error::Error + 'static)) -> String {
    let mut text = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

fn entry_of(name: &str, props: &DavProps) -> RawEntry {
    RawEntry {
        name: name.encode_utf16().collect(),
        attributes: if props.is_dir {
            files_win::FILE_ATTRIBUTE_DIRECTORY
        } else {
            0
        },
        size: props.size,
        created: 0,
        modified: props.modified,
        accessed: 0,
        file_id: 0,
        reparse_tag: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_keeps_only_what_is_one_name_below_the_folder() {
        // Review G24: a broken server's ".." row, or a name holding an encoded "/", would
        // point outside the folder once joined.
        let row = |path: &str| DavProps {
            path: path.to_owned(),
            is_dir: false,
            size: 1,
            modified: 0,
        };
        let props = [
            row("/docs/"),
            row("/docs/a.txt"),
            row("/docs/./"),
            row("/docs/../"),
            row("/docs/x/y.txt"),
            row("/other/b.txt"),
            row("/docs/c.txt"),
        ];
        let names: Vec<String> = listed("/docs", &props)
            .iter()
            .map(|e| String::from_utf16_lossy(&e.name))
            .collect();
        assert_eq!(names, ["a.txt", "c.txt"]);
        // The root's own row is left out too.
        assert_eq!(listed("", &[row("/"), row("/a.txt")]).len(), 1);
    }

    #[test]
    fn urls_encode_each_name_and_keep_a_folders_slash() {
        let dav = DavClient::new(true, "dav.example.com", None, "me", None).unwrap();
        assert_eq!(dav.url("/"), "https://dav.example.com/");
        assert_eq!(
            dav.url("/My Docs/a#1.txt"),
            "https://dav.example.com/My%20Docs/a%231.txt"
        );
        assert_eq!(dav.url("/docs/"), "https://dav.example.com/docs/");
        let local = DavClient::new(false, "::1", Some(8080), "", None).unwrap();
        assert_eq!(local.url("/x"), "http://[::1]:8080/x");
        assert_eq!(local.host(), "[::1]:8080");
    }
}

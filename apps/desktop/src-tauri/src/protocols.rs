//! The window's protocols: `files-icon` (file icons as PNG, the URLs files_shell's),
//! `files-thumb` (a row's thumbnail), `files-file` (a document opened for a page, by
//! token) and `files-content` (the files inside a book, by token), served at
//! `http://<scheme>.localhost/` on Windows.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use files_shell::{Thumb, ThumbError, ThumbKey, ThumbRequest};
use files_vfs::EntryId;
use tauri::http::{Request, Response, header};
use tauri::{Manager, UriSchemeContext, UriSchemeResponder};

use crate::AppState;
use crate::commands::listing::{TabId, TabKey};

/// Icons don't change while Files runs, so the window may keep them for a day; nor do
/// thumbnails, whose URLs change with the file.
const KEEP_FOR: &str = "max-age=86400";

/// The thumbnail sizes a page may ask for.
const THUMB_PX: std::ops::RangeInclusive<u32> = 16..=1024;

/// Answers on one of the shell's threads; the window's thread never waits for the shell.
pub fn serve_icon(
    ctx: UriSchemeContext<'_, tauri::Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let uri = request.uri();
    let (path, query) = (uri.path().to_owned(), uri.query().map(str::to_owned));
    ctx.app_handle()
        .state::<AppState>()
        .shell
        .spawn(move || responder.respond(icon_response(&path, query.as_deref())));
}

/// The response for an icon URL's path and query. Call it on a shell thread.
fn icon_response(path: &str, query: Option<&str>) -> Response<Vec<u8>> {
    let Some((spec, size)) = files_shell::parse_icon_url(path, query) else {
        return status(400);
    };
    match files_shell::icon_png(spec, size) {
        // The builder fails only on a bad header value, and these are fixed strings.
        Ok(png) => guarded(Response::builder())
            .header(header::CONTENT_TYPE, "image/png")
            .header(header::CACHE_CONTROL, KEEP_FOR)
            .body(png)
            .unwrap_or_default(),
        Err(e) => {
            tracing::debug!(error = %e, path, "no icon");
            status(404)
        }
    }
}

/// What every answer of Files' protocols carries, errors included (final review M1): no
/// script runs in it, even an SVG opened on its own, and nothing guesses its type.
fn guarded(builder: tauri::http::response::Builder) -> tauri::http::response::Builder {
    builder
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CONTENT_SECURITY_POLICY, "script-src 'none'")
}

/// The `files-thumb` protocol (DESIGN 7.2): `/<window>/<tab>/<generation>/<entry>?size=<px>`
/// is a row's thumbnail as JPEG or PNG, 404 when it has none. Rows are named by listing
/// and entry, never by path, so a page can't ask for any file it likes.
pub fn serve_thumb(
    ctx: UriSchemeContext<'_, tauri::Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let uri = request.uri();
    let asked = parse_thumb_url(uri.path(), uri.query());
    let app = ctx.app_handle().clone();
    // Off the window's thread: the answer may come from the cache on disk.
    tauri::async_runtime::spawn_blocking(move || {
        let Some(asked) = asked else {
            return responder.respond(status(400));
        };
        let state = app.state::<AppState>();
        let Some(target) = state
            .panes
            .thumb_target(&asked.tab, asked.generation, asked.entry)
        else {
            return responder.respond(status(404));
        };
        let facts = &target.facts;
        let key = ThumbKey::new(
            &target.path,
            facts.size,
            facts.modified_ms,
            facts.file_id,
            asked.px,
        );
        let request = ThumbRequest {
            path: target.path,
            key,
            px: asked.px,
            visible: target.visible,
        };
        state.thumbnails().request(request, move |answer| {
            responder.respond(thumb_response(answer))
        });
    });
}

/// A thumbnail URL's parts.
#[derive(Debug, PartialEq, Eq)]
struct ThumbAsk {
    tab: TabKey,
    generation: u64,
    entry: EntryId,
    px: u32,
}

/// Reads `/<window>/<tab>/<generation>/<entry>` and `size=<px>`; None for anything else.
fn parse_thumb_url(path: &str, query: Option<&str>) -> Option<ThumbAsk> {
    let mut parts = path.strip_prefix('/')?.split('/');
    // Window labels are Files' own: letters, digits and dashes.
    let window = parts.next().filter(|label| {
        !label.is_empty()
            && label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    })?;
    let tab = parts.next()?.parse().ok()?;
    let generation = parts.next()?.parse().ok()?;
    let entry = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let px = query?
        .split('&')
        .find_map(|pair| pair.strip_prefix("size="))?
        .parse()
        .ok()
        .filter(|px| THUMB_PX.contains(px))?;
    Some(ThumbAsk {
        tab: TabKey {
            window: window.to_owned(),
            tab: TabId(tab),
        },
        generation,
        entry: EntryId(entry),
        px,
    })
}

fn thumb_response(answer: Result<Thumb, ThumbError>) -> Response<Vec<u8>> {
    match answer {
        Ok(thumb) => guarded(Response::builder())
            .header(header::CONTENT_TYPE, thumb.mime())
            .header(header::CACHE_CONTROL, KEEP_FOR)
            .body(thumb.bytes)
            .unwrap_or_default(),
        // Not kept: a download that finishes later can still show its thumbnail.
        Err(_) => status(404),
    }
}

/// How many documents a window keeps open at once; the token used least lately goes
/// first. A viewer's strip holds a few dozen thumbnails besides its picture.
const TOKENS_PER_WINDOW: usize = 64;

/// Documents opened for a window's pages (`files-file`, DESIGN 7.2): each token is
/// random, 128 bits, and good for one file in the window it was made for, so a page
/// can't ask for a path of its own choosing.
#[derive(Default)]
pub struct FileTokens(Mutex<Vec<FileToken>>);

struct FileToken {
    token: String,
    window: String,
    path: PathBuf,
    serve: Serve,
}

/// How a token's file is served.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Serve {
    /// Its own bytes, whole or in ranges.
    Bytes,
    /// WIC's PNG of the picture, at most this many pixels on a side.
    Png(u32),
    /// The PDF's first page drawn as PNG, this many pixels on its longer side.
    PdfPage(u32),
}

impl FileTokens {
    /// A new token for `path` in `window`.
    pub fn mint(&self, window: &str, path: PathBuf) -> String {
        self.mint_as(window, path, Serve::Bytes)
    }

    /// A new token serving the picture at `path` as PNG, at most `max_px` on a side: a
    /// kind the window can't draw, or a strip's thumbnail.
    pub fn mint_png(&self, window: &str, path: PathBuf, max_px: u32) -> String {
        self.mint_as(window, path, Serve::Png(max_px))
    }

    /// A new token serving the PDF at `path` as a picture of its first page, `px` on its
    /// longer side: the preview panel's.
    pub fn mint_pdf_page(&self, window: &str, path: PathBuf, px: u32) -> String {
        self.mint_as(window, path, Serve::PdfPage(px))
    }

    /// The file `token` names, and how it's served, when it was made for `window`. Asked
    /// for, it becomes the newest, so the one used least lately goes first: a long
    /// playback keeps asking for parts and outlives later previews (13A fix X24).
    pub fn source(&self, window: &str, token: &str) -> Option<(PathBuf, Serve)> {
        let mut tokens = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let at = tokens
            .iter()
            .position(|t| t.token == token && t.window == window)?;
        let used = tokens.remove(at);
        let found = (used.path.clone(), used.serve);
        tokens.push(used);
        Some(found)
    }

    fn mint_as(&self, window: &str, path: PathBuf, serve: Serve) -> String {
        let mut tokens = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        // One token per file and way of serving it in a window: a file read again (a
        // growing one, at each change) gets the token it had, newest again, so it pushes
        // no other out, a paused player's among them (13A second round, Y9).
        if let Some(at) = tokens
            .iter()
            .position(|t| t.window == window && t.path == path && t.serve == serve)
        {
            let again = tokens.remove(at);
            let token = again.token.clone();
            tokens.push(again);
            return token;
        }
        let token = random_token();
        let kept = tokens.iter().filter(|t| t.window == window).count();
        if kept >= TOKENS_PER_WINDOW
            && let Some(oldest) = tokens.iter().position(|t| t.window == window)
        {
            tokens.remove(oldest);
        }
        tokens.push(FileToken {
            token: token.clone(),
            window: window.to_owned(),
            path,
            serve,
        });
        token
    }

    /// The file `token` names, when it was made for `window`.
    pub fn path(&self, window: &str, token: &str) -> Option<PathBuf> {
        let tokens = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        tokens
            .iter()
            .find(|t| t.token == token && t.window == window)
            .map(|t| t.path.clone())
    }

    /// A closed window's tokens.
    pub fn forget_window(&self, window: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|t| t.window != window);
    }
}

/// 128 random bits as hex.
pub(crate) fn random_token() -> String {
    let mut bytes = [0u8; 16];
    // The system's random source; if it ever failed, a token of zeros would be
    // guessable, so the time and a counter stand in, as unguessable as can be had.
    if getrandom::fill(&mut bytes).is_err() {
        let fallback = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        bytes = fallback.to_le_bytes();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// EPUBs and comic books opened for a book window (`files-content`, DESIGN 7.2): each
/// token is random, 128 bits, and good for one book in the window it was made for; a
/// request names a file inside it, and nothing outside it can be named.
#[derive(Default)]
pub struct ContentTokens(Mutex<Vec<ContentToken>>);

struct ContentToken {
    token: String,
    window: String,
    path: PathBuf,
    index: Arc<files_archive::ArchiveIndex>,
    /// The book's zip, open for as long as the token lives: one file read at a time, and
    /// never opened again per request (final review M3).
    zip: Arc<Mutex<files_archive::OpenZip>>,
}

impl ContentTokens {
    /// A new token for the book at `path`, whose files `index` lists and `zip` reads, in
    /// `window`.
    pub fn mint(
        &self,
        window: &str,
        path: PathBuf,
        index: files_archive::ArchiveIndex,
        zip: files_archive::OpenZip,
    ) -> String {
        let token = random_token();
        let mut tokens = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let kept = tokens.iter().filter(|t| t.window == window).count();
        if kept >= TOKENS_PER_WINDOW
            && let Some(oldest) = tokens.iter().position(|t| t.window == window)
        {
            tokens.remove(oldest);
        }
        tokens.push(ContentToken {
            token: token.clone(),
            window: window.to_owned(),
            path,
            index: Arc::new(index),
            zip: Arc::new(Mutex::new(zip)),
        });
        token
    }

    /// The book `token` names, when it was made for `window`.
    pub fn path(&self, window: &str, token: &str) -> Option<PathBuf> {
        self.find(window, token, |t| t.path.clone())
    }

    /// The book's index and its open zip.
    #[allow(clippy::type_complexity)]
    fn book(
        &self,
        window: &str,
        token: &str,
    ) -> Option<(
        Arc<files_archive::ArchiveIndex>,
        Arc<Mutex<files_archive::OpenZip>>,
    )> {
        self.find(window, token, |t| {
            (Arc::clone(&t.index), Arc::clone(&t.zip))
        })
    }

    fn find<T>(&self, window: &str, token: &str, take: impl Fn(&ContentToken) -> T) -> Option<T> {
        let tokens = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        tokens
            .iter()
            .find(|t| t.token == token && t.window == window)
            .map(take)
    }

    /// A closed window's tokens.
    pub fn forget_window(&self, window: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|t| t.window != window);
    }
}

/// The most one file inside a book unpacks to: a chapter, a picture or a font is far
/// smaller, and an entry past it (a zip bomb) stops here.
const CONTENT_MAX: u64 = 64 << 20;

/// Collects what's written until `left` runs out, then fails: an entry that says it's
/// small but unpacks to more stops there.
struct Capped<'a> {
    out: &'a mut Vec<u8>,
    left: u64,
}

impl std::io::Write for Capped<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let len = buf.len() as u64;
        if len > self.left {
            return Err(std::io::Error::other("past the most a book's file holds"));
        }
        self.left -= len;
        self.out.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The answer to `/<token>/<path inside>` from `window`: that file of the book, with the
/// headers every document carries, so no script runs in it and nothing guesses its
/// type; 404 for a token or a name that isn't the window's.
fn content_answer(
    tokens: &ContentTokens,
    window: &str,
    url_path: &str,
    range: Option<&str>,
) -> Response<Vec<u8>> {
    let Some((token, inner)) = url_path.trim_start_matches('/').split_once('/') else {
        return status(404);
    };
    let (Some((index, zip)), Some(inner)) = (
        tokens.book(window, token),
        crate::cli::percent_decoded(inner),
    ) else {
        return status(404);
    };
    // A book names its files with `/`, the index with `\`. Only a name the index holds
    // is read, so `..` or a full path can't reach past the book.
    let inner = inner
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".")
        .collect::<Vec<_>>()
        .join("\\");
    let found = index
        .entries
        .iter()
        .filter(|e| !e.is_dir)
        .find(|e| e.path == inner)
        // Books made on Windows sometimes name a file in another case than they hold it.
        .or_else(|| {
            index
                .entries
                .iter()
                .filter(|e| !e.is_dir)
                .find(|e| e.path.eq_ignore_ascii_case(&inner))
        });
    let Some(entry) = found else {
        return status(404);
    };
    if entry.size > CONTENT_MAX {
        return status(413);
    }
    let mut body = Vec::with_capacity(usize::try_from(entry.size).unwrap_or(0));
    let mut capped = Capped {
        out: &mut body,
        left: CONTENT_MAX,
    };
    // One file of the book at a time: requests side by side each held 64 MiB before.
    let read = zip
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .extract(&entry.path, &mut capped);
    match read {
        Ok(_) => bytes_response(body, content_mime(&entry.path), range),
        Err(e) => {
            tracing::debug!(error = %e, name = %entry.path, "a book's file wasn't read");
            status(500)
        }
    }
}

/// The type a book's file is served as, by its extension.
fn content_mime(name: &str) -> &'static str {
    let extension = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "xhtml" | "xht" => "application/xhtml+xml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "opf" => "application/oebps-package+xml",
        "ncx" => "application/x-dtbncx+xml",
        "xml" | "smil" => "application/xml",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "mp3" => "audio/mpeg",
        "mp4" | "m4a" => "audio/mp4",
        _ => mime_of(Path::new(name)),
    }
}

/// The `files-content` protocol (DESIGN 7.2): `/<token>/<path inside>` is a file inside
/// the book a token was made for, in the window that asks.
pub fn serve_content(
    ctx: UriSchemeContext<'_, tauri::Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let window = ctx.webview_label().to_owned();
    let url_path = request.uri().path().to_owned();
    let header_text = |name| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let (range, origin) = (header_text(header::RANGE), header_text(header::ORIGIN));
    let app = ctx.app_handle().clone();
    // Off the window's thread: a file inside is unpacked to answer.
    tauri::async_runtime::spawn_blocking(move || {
        let tokens = &app.state::<AppState>().content_tokens;
        let answer = content_answer(tokens, &window, &url_path, range.as_deref());
        responder.respond(with_origin(answer, origin.as_deref()));
    });
}

/// What part of a file a request's `Range` asks for.
#[derive(Debug, PartialEq, Eq)]
enum Span {
    Whole,
    /// First and last byte, inclusive.
    Part(u64, u64),
    /// From this byte on, open-ended (`a-`): a player's first ask.
    From(u64),
    Unsatisfiable,
}

/// One `bytes=` range (RFC 9110 14.1.2): `a-b`, `a-` or the last `-n` bytes. Anything
/// else, several ranges included, asks for the whole file.
fn parse_range(header: Option<&str>, len: u64) -> Span {
    let Some(spec) = header.and_then(|h| h.trim().strip_prefix("bytes=")) else {
        return Span::Whole;
    };
    let Some((first, last)) = spec.trim().split_once('-') else {
        return Span::Whole;
    };
    if spec.contains(',') {
        return Span::Whole;
    }
    let (first, last) = (first.trim(), last.trim());
    let mut is_open = false;
    let (start, end) = match (first.parse::<u64>(), last.parse::<u64>()) {
        // The last n bytes.
        _ if first.is_empty() => match last.parse::<u64>() {
            Ok(0) | Err(_) => return Span::Unsatisfiable,
            Ok(n) => (len.saturating_sub(n), len.saturating_sub(1)),
        },
        (Ok(start), Ok(end)) if end >= start => (start, end.min(len.saturating_sub(1))),
        (Ok(start), Err(_)) if last.is_empty() => {
            is_open = true;
            (start, len.saturating_sub(1))
        }
        _ => return Span::Whole,
    };
    if len == 0 || start >= len {
        return Span::Unsatisfiable;
    }
    if is_open {
        Span::From(start)
    } else {
        Span::Part(start, end)
    }
}

/// The most a whole-file answer holds; a page reads a bigger file in parts.
const WHOLE_MAX: u64 = 256 << 20;
/// The most one part with an end holds (the PDF reader's parts).
const PART_MAX: u64 = 16 << 20;
/// The most an open-ended part holds: a player's first `bytes=0-` gets 1 MB and asks for
/// the rest as it plays, so resting on a big online-only file reads little (13A fix X4).
const OPEN_PART_MAX: u64 = 1 << 20;

/// A document's bytes for a `files-file` request: whole, a part (206) or 416.
fn file_response(path: &Path, range: Option<&str>) -> Response<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return status(404);
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return status(404);
    };
    let (code, start, end) = match parse_range(range, len) {
        Span::Unsatisfiable => return unsatisfiable(len),
        Span::Whole if len > WHOLE_MAX => return status(413),
        Span::Whole => (200, 0, len.saturating_sub(1)),
        Span::Part(start, end) => (206, start, end.min(start + PART_MAX - 1)),
        Span::From(start) => (206, start, (len - 1).min(start + OPEN_PART_MAX - 1)),
    };
    let wanted = if len == 0 { 0 } else { end - start + 1 };
    let mut body = Vec::with_capacity(usize::try_from(wanted).unwrap_or(0));
    let read = file
        .seek(SeekFrom::Start(start))
        .and_then(|_| file.take(wanted).read_to_end(&mut body));
    if read.is_err() {
        return status(500);
    }
    // A file that shrank to nothing under the part asked for: no part (X24, an underflow).
    if code == 206 && body.is_empty() {
        return unsatisfiable(len);
    }
    let content_range = (code == 206).then(|| {
        let last = start + body.len() as u64 - 1;
        format!("bytes {start}-{last}/{len}")
    });
    document(code, mime_of(path), content_range, body)
}

/// The app's own pages: the built-in origin, and the dev server's while developing.
const APP_ORIGINS: [&str; 2] = ["http://tauri.localhost", "http://localhost:1420"];

/// Lets the app's own page read the answer with `fetch` (text previews), which crosses
/// origins; `<img>` needs no such leave. Other origins get none.
fn with_origin(mut response: Response<Vec<u8>>, origin: Option<&str>) -> Response<Vec<u8>> {
    let headers = response.headers_mut();
    headers.insert(header::VARY, header::HeaderValue::from_static("Origin"));
    if let Some(origin) = origin.filter(|o| APP_ORIGINS.contains(o))
        && let Ok(value) = header::HeaderValue::from_str(origin)
    {
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, value);
        // The PDF reader checks where each part starts (an answer holds 16 MB at most).
        headers.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            header::HeaderValue::from_static("Content-Range"),
        );
    }
    response
}

/// Bytes made in memory (WIC's PNG of a picture): whole, a part (206) or 416.
fn bytes_response(bytes: Vec<u8>, mime: &str, range: Option<&str>) -> Response<Vec<u8>> {
    let len = bytes.len() as u64;
    match parse_range(range, len) {
        Span::Unsatisfiable => unsatisfiable(len),
        Span::Whole => document(200, mime, None, bytes),
        Span::Part(start, end) => part_of(&bytes, mime, start, end),
        // Already in memory: an open-ended part is the rest of them.
        Span::From(start) => part_of(&bytes, mime, start, len - 1),
    }
}

/// Bytes `start` to `end` of `bytes`, as a 206; parse_range keeps both ends below the length.
fn part_of(bytes: &[u8], mime: &str, start: u64, end: u64) -> Response<Vec<u8>> {
    let len = bytes.len() as u64;
    let part = bytes[start as usize..=end as usize].to_vec();
    document(206, mime, Some(format!("bytes {start}-{end}/{len}")), part)
}

/// 416, saying how long the document is.
fn unsatisfiable(len: u64) -> Response<Vec<u8>> {
    guarded(Response::builder())
        .status(416)
        .header(header::CONTENT_RANGE, format!("bytes */{len}"))
        .header(header::CACHE_CONTROL, "no-store")
        .body(Vec::new())
        .unwrap_or_default()
}

/// A document's answer with the headers every one carries.
fn document(
    code: u16,
    mime: &str,
    content_range: Option<String>,
    body: Vec<u8>,
) -> Response<Vec<u8>> {
    let mut response = guarded(Response::builder())
        .status(code)
        .header(header::CONTENT_TYPE, mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store");
    if let Some(content_range) = content_range {
        response = response.header(header::CONTENT_RANGE, content_range);
    }
    response.body(body).unwrap_or_default()
}

/// The type a document is served as: pictures by kind, the rest as bytes the page reads.
fn mime_of(path: &Path) -> &'static str {
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        // Video and sound the preview plays (B-27): the media pipeline goes by the type.
        // A .mov usually holds the H.264 WebView2 plays as MP4, and it refuses QuickTime's
        // own type (13A fix X24); one it can't decode fails as it loads.
        "mp4" | "m4v" | "mov" => "video/mp4",
        "webm" => "video/webm",
        "ogv" => "video/ogg",
        "mkv" => "video/x-matroska",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "weba" => "audio/webm",
        _ => "application/octet-stream",
    }
}

/// The `files-file` protocol (DESIGN 7.2): `/<token>` is the document a token was made
/// for, in the window that asks; `Range` reads a part of it.
pub fn serve_file(
    ctx: UriSchemeContext<'_, tauri::Wry>,
    request: Request<Vec<u8>>,
    responder: UriSchemeResponder,
) {
    let window = ctx.webview_label().to_owned();
    let token = request.uri().path().trim_start_matches('/').to_owned();
    let header_text = |name| {
        request
            .headers()
            .get(name)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned)
    };
    let (range, origin) = (header_text(header::RANGE), header_text(header::ORIGIN));
    let app = ctx.app_handle().clone();
    // Off the window's thread: the file may be big, or on a slow disk.
    tauri::async_runtime::spawn_blocking(move || {
        let source = app.state::<AppState>().file_tokens.source(&window, &token);
        let answer = match source {
            Some((path, serve)) => served(&path, serve, range.as_deref()),
            None => status(404),
        };
        responder.respond(with_origin(answer, origin.as_deref()));
    });
}

/// A token's file as it's served: its bytes, WIC's PNG of a picture the window can't draw
/// (or a thumbnail), or a PDF's first page; 415 with the reason when there's no picture.
fn served(path: &Path, serve: Serve, range: Option<&str>) -> Response<Vec<u8>> {
    let picture = match serve {
        Serve::Bytes => return file_response(path, range),
        Serve::Png(px) => files_media::transcode_to_png(path, px),
        Serve::PdfPage(px) => files_media::pdf_first_page_png(path, px),
    };
    match picture {
        Ok(png) => bytes_response(png, "image/png", range),
        Err(e) => guarded(Response::builder())
            .status(415)
            .header(header::CONTENT_TYPE, "text/plain; charset=utf-8")
            .header(header::CACHE_CONTROL, "no-store")
            .body(e.to_string().into_bytes())
            .unwrap_or_default(),
    }
}

/// An empty answer with this status, not kept. The builder fails only on a bad header
/// value, and there are none here.
fn status(code: u16) -> Response<Vec<u8>> {
    guarded(Response::builder())
        .status(code)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Vec::new())
        .unwrap_or_default()
}

#[cfg(test)]
pub(crate) mod tests {
    use files_shell::StaPool;

    use super::*;

    #[test]
    fn seeking_uses_range_requests() {
        // B-27: a <video> seeks by asking for a part; it gets that part, typed as video.
        let dir = tempfile::tempdir().unwrap();
        let clip = dir.path().join("clip.mp4");
        let bytes: Vec<u8> = (0..=255u8).cycle().take(64 * 1024).collect();
        std::fs::write(&clip, &bytes).unwrap();
        let part = file_response(&clip, Some("bytes=1000-1999"));
        assert_eq!(part.status(), 206);
        assert_eq!(part.headers()["content-type"], "video/mp4");
        assert_eq!(part.headers()["accept-ranges"], "bytes");
        assert_eq!(part.headers()["content-range"], "bytes 1000-1999/65536");
        assert_eq!(part.body().as_slice(), &bytes[1000..2000]);
        // The first ask is open-ended; the answer says how long the file is.
        let first = file_response(&clip, Some("bytes=0-"));
        assert_eq!(first.status(), 206);
        assert_eq!(first.headers()["content-range"], "bytes 0-65535/65536");
        // Sound and other kinds the WebView plays are typed too.
        for (name, mime) in [
            ("a.mp3", "audio/mpeg"),
            ("a.m4a", "audio/mp4"),
            ("a.wav", "audio/wav"),
            ("a.ogg", "audio/ogg"),
            ("a.flac", "audio/flac"),
            ("a.webm", "video/webm"),
            ("a.MP4", "video/mp4"),
            // 13A fix X24: the H.264 a .mov usually holds plays as MP4.
            ("a.mov", "video/mp4"),
        ] {
            assert_eq!(mime_of(Path::new(name)), mime, "{name}");
        }
    }

    #[test]
    fn an_open_ended_first_ask_gets_a_small_first_part() {
        // 13A fix X4: a player's first `bytes=0-` gets about 1 MB, not 16 MB, so resting on
        // a big online-only file reads little; a range with an end keeps the bigger part.
        let dir = tempfile::tempdir().unwrap();
        let film = dir.path().join("film.mp4");
        std::fs::write(&film, vec![7u8; 3 << 20]).unwrap();
        let first = file_response(&film, Some("bytes=0-"));
        assert_eq!(first.status(), 206);
        assert_eq!(first.body().len(), 1 << 20);
        assert_eq!(
            first.headers()["content-range"],
            format!("bytes 0-{}/{}", (1 << 20) - 1, 3 << 20)
        );
        let asked = file_response(&film, Some("bytes=0-2097151"));
        assert_eq!(asked.body().len(), 2 << 20);
    }

    #[test]
    fn an_icon_url_answers_with_a_png_that_may_be_kept() {
        let response = StaPool::new(1).run(|| icon_response("/ext/.txt", Some("size=16")));
        assert_eq!(response.status(), 200);
        assert_eq!(response.headers()["content-type"], "image/png");
        assert!(response.headers().contains_key("cache-control"));
        assert_eq!(&response.body()[..4], b"\x89PNG");
    }

    #[test]
    fn a_url_that_names_no_icon_is_refused() {
        let pool = StaPool::new(1);
        for (path, query) in [
            ("/nothing", None),
            ("/path/C%3A%5Csecret.txt", Some("size=16")),
        ] {
            let response = pool.run(move || icon_response(path, query));
            assert_eq!(response.status(), 400, "{path}");
        }
    }

    #[test]
    fn a_thumb_url_names_a_window_tab_listing_and_entry() {
        assert_eq!(
            parse_thumb_url("/files-2/3/17/42", Some("size=256&m=1700000000000")),
            Some(ThumbAsk {
                tab: TabKey {
                    window: "files-2".into(),
                    tab: TabId(3),
                },
                generation: 17,
                entry: EntryId(42),
                px: 256,
            })
        );
    }

    #[test]
    fn a_thumb_url_of_another_shape_is_refused() {
        for (path, query) in [
            ("/main/3/17", Some("size=256")),
            ("/main/3/17/42", None),
            ("/main/3/17/42", Some("m=5")),
            ("/main/3/17/42", Some("size=5000")),
            ("/main/x/17/42", Some("size=256")),
            ("/C:%5Csecret.txt/3/17/42", Some("size=256")),
            ("/main/3/17/42/more", Some("size=256")),
        ] {
            assert_eq!(parse_thumb_url(path, query), None, "{path} {query:?}");
        }
    }

    #[test]
    fn a_file_token_is_good_only_in_the_window_it_was_made_for() {
        let tokens = FileTokens::default();
        let token = tokens.mint("main", PathBuf::from(r"C:\a.png"));
        assert_eq!(token.len(), 32, "128 bits as hex");
        assert_eq!(
            tokens.path("main", &token),
            Some(PathBuf::from(r"C:\a.png"))
        );
        assert_eq!(tokens.path("files-2", &token), None);
        // The same file again in the same window: the same token (Y9).
        assert_eq!(tokens.mint("main", PathBuf::from(r"C:\a.png")), token);
        tokens.forget_window("main");
        assert_eq!(tokens.path("main", &token), None);
    }

    #[test]
    fn a_window_keeps_only_its_newest_file_tokens() {
        let tokens = FileTokens::default();
        let first = tokens.mint("main", PathBuf::from(r"C:\0"));
        let other = tokens.mint("files-2", PathBuf::from(r"C:\x"));
        for n in 1..=TOKENS_PER_WINDOW {
            tokens.mint("main", PathBuf::from(format!(r"C:\{n}")));
        }
        assert_eq!(tokens.path("main", &first), None, "the oldest went");
        assert!(
            tokens.path("files-2", &other).is_some(),
            "another window's stays"
        );
    }

    #[test]
    fn a_file_read_again_keeps_its_token() {
        // 13A second round, Y9: a growing file read again at each change minted a token
        // each time, pushing a paused player's out after 64 changes; it gets the one it
        // had, and pushes nothing out.
        let tokens = FileTokens::default();
        let paused = tokens.mint("main", PathBuf::from(r"C:\film.mp4"));
        let growing = PathBuf::from(r"C:\log.txt");
        let first = tokens.mint("main", growing.clone());
        for _ in 0..TOKENS_PER_WINDOW * 2 {
            assert_eq!(tokens.mint("main", growing.clone()), first);
        }
        assert!(
            tokens.source("main", &paused).is_some(),
            "the paused player's token stays"
        );
        // Another window, or another way of serving the file, has a token of its own.
        assert_ne!(tokens.mint("files-2", growing.clone()), first);
        assert_ne!(tokens.mint_png("main", growing, 256), first);
    }

    #[test]
    fn a_token_in_use_outlives_newer_ones_left_unused() {
        // 13A fix X24 (review B-M2): a long playback keeps asking for parts with its
        // token, so 64 later previews don't end it; the one used least lately goes.
        let tokens = FileTokens::default();
        let playing = tokens.mint("main", PathBuf::from(r"C:\film.mp4"));
        let idle = tokens.mint("main", PathBuf::from(r"C:\idle.png"));
        for n in 2..TOKENS_PER_WINDOW {
            tokens.mint("main", PathBuf::from(format!(r"C:\{n}")));
        }
        assert!(
            tokens.source("main", &playing).is_some(),
            "a part asked for"
        );
        tokens.mint("main", PathBuf::from(r"C:\one-more.png"));
        assert!(tokens.source("main", &playing).is_some(), "still playing");
        assert_eq!(
            tokens.path("main", &idle),
            None,
            "the least used lately went"
        );
    }

    #[test]
    fn ranges_are_read_as_http_says() {
        assert_eq!(parse_range(None, 100), Span::Whole);
        assert_eq!(parse_range(Some("bytes=0-9"), 100), Span::Part(0, 9));
        assert_eq!(parse_range(Some("bytes=90-"), 100), Span::From(90));
        assert_eq!(parse_range(Some("bytes=-10"), 100), Span::Part(90, 99));
        assert_eq!(parse_range(Some("bytes=50-500"), 100), Span::Part(50, 99));
        assert_eq!(parse_range(Some("bytes=100-"), 100), Span::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=-0"), 100), Span::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=0-0"), 0), Span::Unsatisfiable);
        // Not understood: the whole file, as a server that ignores the header sends.
        assert_eq!(parse_range(Some("bytes=9-3"), 100), Span::Whole);
        assert_eq!(parse_range(Some("items=0-9"), 100), Span::Whole);
        assert_eq!(parse_range(Some("bytes=0-1,5-9"), 100), Span::Whole);
    }

    #[test]
    fn a_file_is_served_whole_or_in_part_and_an_impossible_part_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        std::fs::write(&path, b"0123456789").unwrap();
        let whole = file_response(&path, None);
        assert_eq!(whole.status(), 200);
        assert_eq!(whole.body(), b"0123456789");
        assert_eq!(whole.headers()["content-type"], "image/png");
        assert_eq!(whole.headers()["accept-ranges"], "bytes");
        let part = file_response(&path, Some("bytes=2-4"));
        assert_eq!(part.status(), 206);
        assert_eq!(part.body(), b"234");
        assert_eq!(part.headers()["content-range"], "bytes 2-4/10");
        let refused = file_response(&path, Some("bytes=20-"));
        assert_eq!(refused.status(), 416);
        assert_eq!(refused.headers()["content-range"], "bytes */10");
        assert_eq!(
            file_response(&dir.path().join("gone.txt"), None).status(),
            404
        );
    }

    /// A small EPUB: its files, `/` between folders, as a zip.
    pub(crate) fn epub_in(dir: &Path, files: &[(&str, &[u8])]) -> PathBuf {
        use std::io::Write as _;
        let path = dir.join("novel.epub");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        for (name, data) in files {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
        path
    }

    #[test]
    fn epub_resources_come_from_content_tokens() {
        let d = tempfile::tempdir().unwrap();
        let page = b"<html xmlns=\"http://www.w3.org/1999/xhtml\"><body>One</body></html>";
        let epub = epub_in(
            d.path(),
            &[
                ("mimetype", b"application/epub+zip"),
                ("OEBPS/chapter 1.xhtml", page),
                ("OEBPS/style.css", b"p { margin: 0 }"),
            ],
        );
        let tokens = ContentTokens::default();
        let index = files_archive::ArchiveIndex::open(&epub, None).unwrap();
        let zip = files_archive::OpenZip::open(&epub).unwrap();
        let token = tokens.mint("book-1", epub.clone(), index, zip);
        assert_eq!(token.len(), 32, "128 bits as hex");
        assert_eq!(tokens.path("book-1", &token), Some(epub.clone()));
        let answer = |window: &str, path: String| content_answer(&tokens, window, &path, None);
        // A file inside, by its name in the book, escapes undone.
        let chapter = answer("book-1", format!("/{token}/OEBPS/chapter%201.xhtml"));
        assert_eq!(chapter.status(), 200);
        assert_eq!(chapter.headers()["content-type"], "application/xhtml+xml");
        // Whatever the book holds, no script runs in it and nothing guesses its type.
        assert_eq!(
            chapter.headers()["content-security-policy"],
            "script-src 'none'"
        );
        assert_eq!(chapter.headers()["x-content-type-options"], "nosniff");
        assert_eq!(chapter.body(), page);
        let style = answer("book-1", format!("/{token}/OEBPS/style.css"));
        assert_eq!(style.headers()["content-type"], "text/css");
        // Another window's token, a name the book doesn't hold, a way out of it, no token.
        for (window, path) in [
            ("main", format!("/{token}/OEBPS/style.css")),
            ("book-1", format!("/{token}/OEBPS/missing.css")),
            ("book-1", format!("/{token}/../novel.epub")),
            ("book-1", format!("/{token}/%2E%2E%5Cnovel.epub")),
            ("book-1", format!("/{token}")),
            (
                "book-1",
                "/0123456789abcdef0123456789abcdef/OEBPS/style.css".to_owned(),
            ),
        ] {
            assert_eq!(
                answer(window, path.clone()).status(),
                404,
                "{window} {path}"
            );
        }
        tokens.forget_window("book-1");
        assert_eq!(
            answer("book-1", format!("/{token}/OEBPS/style.css")).status(),
            404
        );
    }

    #[test]
    fn a_pdf_page_token_serves_the_first_page_as_png_or_says_why_not() {
        let tokens = FileTokens::default();
        let token = tokens.mint_pdf_page("main", PathBuf::from(r"C:\manual.pdf"), 512);
        assert_eq!(
            tokens.source("main", &token),
            Some((PathBuf::from(r"C:\manual.pdf"), Serve::PdfPage(512)))
        );
        let fixtures = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../../crates/files-win/tests/fixtures"
        );
        let page = served(
            &PathBuf::from(format!("{fixtures}/letter.pdf")),
            Serve::PdfPage(64),
            None,
        );
        assert_eq!(page.status(), 200);
        assert_eq!(page.headers()["content-type"], "image/png");
        assert_eq!(&page.body()[..4], b"\x89PNG");
        let locked = served(
            &PathBuf::from(format!("{fixtures}/locked.pdf")),
            Serve::PdfPage(64),
            None,
        );
        assert_eq!(locked.status(), 415);
        assert_eq!(locked.body(), b"This PDF opens only with its password.");
    }

    #[test]
    fn every_answer_says_no_script_runs_in_it_errors_included() {
        let d = tempfile::tempdir().unwrap();
        let text = d.path().join("notes.txt");
        std::fs::write(&text, "not a picture").unwrap();
        let answers = [
            ("404", status(404)),
            ("413", status(413)),
            ("500", status(500)),
            ("416", unsatisfiable(10)),
            // A file that's no picture, asked for as one: 415 with the reason.
            ("415", served(&text, Serve::Png(64), None)),
            (
                "206",
                document(206, "image/png", Some("bytes 0-1/2".to_owned()), vec![1, 2]),
            ),
        ];
        for (name, answer) in answers {
            let headers = answer.headers();
            assert_eq!(
                headers.get("content-security-policy").map(|v| v.as_bytes()),
                Some(b"script-src 'none'".as_slice()),
                "{name}"
            );
            assert_eq!(
                headers.get("x-content-type-options").map(|v| v.as_bytes()),
                Some(b"nosniff".as_slice()),
                "{name}"
            );
        }
    }

    #[test]
    fn the_app_may_read_where_a_part_starts() {
        let part = document(
            206,
            "application/pdf",
            Some("bytes 0-1/9".to_owned()),
            vec![1, 2],
        );
        let allowed = with_origin(part, Some("http://tauri.localhost"));
        assert_eq!(
            allowed.headers()["access-control-expose-headers"],
            "Content-Range"
        );
        let other = with_origin(status(404), Some("https://example.com"));
        assert!(
            !other
                .headers()
                .contains_key("access-control-expose-headers")
        );
    }

    #[test]
    fn a_png_token_serves_wics_png_of_the_picture() {
        let tokens = FileTokens::default();
        let token = tokens.mint_png("viewer-1", PathBuf::from(r"C:\scan.tif"), 96);
        assert_eq!(
            tokens.source("viewer-1", &token),
            Some((PathBuf::from(r"C:\scan.tif"), Serve::Png(96)))
        );
        let plain = tokens.mint("viewer-1", PathBuf::from(r"C:\a.png"));
        assert_eq!(
            tokens.source("viewer-1", &plain),
            Some((PathBuf::from(r"C:\a.png"), Serve::Bytes))
        );
        let png = bytes_response(b"\x89PNG....".to_vec(), "image/png", Some("bytes=0-3"));
        assert_eq!(png.status(), 206);
        assert_eq!(png.body(), b"\x89PNG");
        assert_eq!(png.headers()["content-type"], "image/png");
    }

    #[test]
    fn only_the_apps_own_page_may_read_a_file_with_fetch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        std::fs::write(&path, b"text").unwrap();
        for origin in ["http://tauri.localhost", "http://localhost:1420"] {
            let answer = with_origin(file_response(&path, None), Some(origin));
            assert_eq!(answer.headers()["access-control-allow-origin"], origin);
        }
        let other = with_origin(file_response(&path, None), Some("http://example.com"));
        assert!(!other.headers().contains_key("access-control-allow-origin"));
        let none = with_origin(file_response(&path, None), None);
        assert!(!none.headers().contains_key("access-control-allow-origin"));
    }

    #[test]
    fn a_thumbnail_is_served_and_kept_but_a_missing_one_isnt() {
        let found = thumb_response(Ok(Thumb {
            bytes: vec![0xFF, 0xD8, 0xFF],
            format: files_shell::ThumbFormat::Jpeg,
            width: 1,
            height: 1,
        }));
        assert_eq!(found.status(), 200);
        assert_eq!(found.headers()["content-type"], "image/jpeg");
        assert_eq!(found.headers()["cache-control"], KEEP_FOR);
        // A download that finishes later can still show its thumbnail.
        let missing = thumb_response(Err(ThumbError::None));
        assert_eq!(missing.status(), 404);
        assert_eq!(missing.headers()["cache-control"], "no-store");
    }
}

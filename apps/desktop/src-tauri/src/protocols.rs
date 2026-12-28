//! The window's picture protocols: `files-icon` (file icons as PNG, the URLs files_shell's)
//! and `files-thumb` (a row's thumbnail), served at `http://<scheme>.localhost/` on
//! Windows for the window's `<img>` tags.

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
    // The builder fails only on a bad header value, and these are fixed strings.
    let empty = |status: u16| {
        Response::builder()
            .status(status)
            .body(Vec::new())
            .unwrap_or_default()
    };
    let Some((spec, size)) = files_shell::parse_icon_url(path, query) else {
        return empty(400);
    };
    match files_shell::icon_png(spec, size) {
        Ok(png) => Response::builder()
            .header(header::CONTENT_TYPE, "image/png")
            .header(header::CACHE_CONTROL, KEEP_FOR)
            .body(png)
            .unwrap_or_default(),
        Err(e) => {
            tracing::debug!(error = %e, path, "no icon");
            empty(404)
        }
    }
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
        Ok(thumb) => Response::builder()
            .header(header::CONTENT_TYPE, thumb.mime())
            .header(header::CACHE_CONTROL, KEEP_FOR)
            .body(thumb.bytes)
            .unwrap_or_default(),
        // Not kept: a download that finishes later can still show its thumbnail.
        Err(_) => Response::builder()
            .status(404)
            .header(header::CACHE_CONTROL, "no-store")
            .body(Vec::new())
            .unwrap_or_default(),
    }
}

/// An empty answer with this status. The builder fails only on a bad header value, and
/// there are none here.
fn status(code: u16) -> Response<Vec<u8>> {
    Response::builder()
        .status(code)
        .body(Vec::new())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use files_shell::StaPool;

    use super::*;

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

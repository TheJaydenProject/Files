//! The `files-icon` protocol: file icons as PNG for the window's `<img>` tags (served
//! at `http://files-icon.localhost/` on Windows; the URLs are files_shell's).

use tauri::http::{Request, Response, header};
use tauri::{Manager, UriSchemeContext, UriSchemeResponder};

use crate::AppState;

/// Icons don't change while Files runs, so the window may keep them for a day.
const KEEP_FOR: &str = "max-age=86400";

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
}

//! PROPFIND replies (RFC 4918 9.1): each `<D:response>` names an href and its properties.
//! Files reads three of them: the size, the time and whether it is a collection.

/// One `<D:response>` of a PROPFIND reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavProps {
    /// The href's path with `%xx` decoded, as the server wrote it (`/dav/My Docs/`).
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    /// Windows' 100 ns ticks since 1601; 0 when the server gave no time.
    pub modified: i64,
}

/// A reply that isn't a PROPFIND reply Files can read, in the parser's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DavError(pub String);

impl std::fmt::Display for DavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The text element being read.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Field {
    None,
    Href,
    Length,
    Modified,
    Status,
}

/// What a propstat says.
#[derive(Default, Clone, Copy)]
struct Props {
    is_dir: bool,
    size: Option<u64>,
    modified: Option<i64>,
}

const DAV: &str = "DAV:";
/// Seconds from 1601 (Windows' epoch) to 1970 (Unix's).
const EPOCH_GAP_SECS: i64 = 11_644_473_600;
const TICKS_PER_SEC: i64 = 10_000_000;

/// Every response in a `<D:multistatus>` reply, its properties read from the propstats
/// whose status is 2xx (a 404 propstat lists what the server doesn't have). A response
/// whose own status isn't 2xx is left out.
pub fn parse_propfind(xml: &str) -> Result<Vec<DavProps>, DavError> {
    use quick_xml::events::Event;
    use quick_xml::name::{Namespace, ResolveResult};

    let mut reader = quick_xml::reader::NsReader::from_str(xml);
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut is_multistatus = false;
    let (mut href, mut kept, mut is_gone) = (None::<String>, Props::default(), false);
    let (mut pending, mut is_ok, mut in_propstat) = (Props::default(), false, false);
    let mut in_resourcetype = false;
    let mut field = Field::None;
    let mut text = String::new();
    loop {
        let (ns, event) = reader
            .read_resolved_event()
            .map_err(|e| DavError(e.to_string()))?;
        let is_dav = matches!(ns, ResolveResult::Bound(Namespace(DAV)));
        match event {
            Event::Start(e) => {
                depth += 1;
                if !is_dav {
                    continue;
                }
                match e.local_name().as_ref() {
                    "multistatus" if depth == 1 => is_multistatus = true,
                    "response" => (href, kept, is_gone) = (None, Props::default(), false),
                    "propstat" => (pending, is_ok, in_propstat) = (Props::default(), false, true),
                    "resourcetype" => in_resourcetype = true,
                    "collection" if in_resourcetype => pending.is_dir = true,
                    "href" => field = Field::Href,
                    "getcontentlength" => field = Field::Length,
                    "getlastmodified" => field = Field::Modified,
                    "status" => field = Field::Status,
                    _ => {}
                }
                text.clear();
            }
            Event::Empty(e) => {
                if is_dav && in_resourcetype && e.local_name().as_ref() == "collection" {
                    pending.is_dir = true;
                }
            }
            Event::Text(t) if field != Field::None => text.push_str(&t.xml10_content()),
            Event::CData(c) if field != Field::None => text.push_str(&c.xml10_content()),
            Event::GeneralRef(r) if field != Field::None => {
                text.push_str(&resolve_reference(&r.into_inner())?);
            }
            Event::End(e) => {
                depth = depth.saturating_sub(1);
                if !is_dav {
                    continue;
                }
                let value = text.trim();
                match e.local_name().as_ref() {
                    "href" if field == Field::Href && !in_propstat => {
                        href = Some(path_of(value));
                    }
                    "getcontentlength" => pending.size = value.parse().ok(),
                    "getlastmodified" => pending.modified = ticks_of(value),
                    "status" if in_propstat => is_ok = is_2xx(value),
                    "status" => is_gone = !is_2xx(value),
                    "resourcetype" => in_resourcetype = false,
                    "propstat" => {
                        in_propstat = false;
                        if is_ok {
                            kept.is_dir |= pending.is_dir;
                            kept.size = pending.size.or(kept.size);
                            kept.modified = pending.modified.or(kept.modified);
                        }
                    }
                    "response" => {
                        if let Some(path) = href.take().filter(|_| !is_gone) {
                            out.push(DavProps {
                                path,
                                is_dir: kept.is_dir,
                                size: if kept.is_dir {
                                    0
                                } else {
                                    kept.size.unwrap_or(0)
                                },
                                modified: kept.modified.unwrap_or(0),
                            });
                        }
                    }
                    _ => {}
                }
                field = Field::None;
                text.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if depth != 0 {
        return Err(DavError("The reply stopped in the middle.".to_owned()));
    }
    if !is_multistatus {
        return Err(DavError(
            "The reply isn't a WebDAV listing: it has no multistatus.".to_owned(),
        ));
    }
    Ok(out)
}

/// `&amp;`, `&#38;` and `&#x26;` inside a value.
fn resolve_reference(name: &str) -> Result<String, DavError> {
    let char_code = match name.strip_prefix('#') {
        Some(hex) if hex.starts_with(['x', 'X']) => u32::from_str_radix(&hex[1..], 16).ok(),
        Some(decimal) => decimal.parse::<u32>().ok(),
        None => {
            return quick_xml::escape::resolve_predefined_entity(name)
                .map(str::to_owned)
                .ok_or_else(|| DavError(format!("The reply uses &{name};, an unknown entity.")));
        }
    };
    char_code
        .and_then(char::from_u32)
        .map(String::from)
        .ok_or_else(|| DavError(format!("The reply uses &{name};, not a character.")))
}

/// An href's path, decoded: a full URL loses its scheme and server.
fn path_of(href: &str) -> String {
    let path = match href.split_once("://") {
        Some((_, after)) => after.find('/').map_or("/", |at| &after[at..]),
        None => href,
    };
    percent_encoding::percent_decode_str(path)
        .decode_utf8_lossy()
        .into_owned()
}

/// `HTTP/1.1 200 OK` and the like.
fn is_2xx(status: &str) -> bool {
    status
        .split_whitespace()
        .nth(1)
        .is_some_and(|code| code.len() == 3 && code.starts_with('2'))
}

/// An HTTP date (`Wed, 01 Jan 2025 10:00:00 GMT`) as Windows ticks.
fn ticks_of(text: &str) -> Option<i64> {
    let since = httpdate::parse_http_date(text)
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    let secs = i64::try_from(since.as_secs()).ok()?;
    Some((secs + EPOCH_GAP_SECS) * TICKS_PER_SEC + i64::from(since.subsec_nanos() / 100))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Shaped like Apache mod_dav's replies (live properties under another prefix, a 404
    /// propstat for what a folder lacks) and another server's (DAV: as the default
    /// namespace, a full URL as the href).
    const REPLY: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<D:multistatus xmlns:D="DAV:" xmlns:lp1="DAV:">
  <D:response>
    <D:href>/dav/docs/</D:href>
    <D:propstat>
      <D:prop>
        <lp1:resourcetype><D:collection/></lp1:resourcetype>
        <lp1:getlastmodified>Tue, 31 Dec 2024 23:59:59 GMT</lp1:getlastmodified>
      </D:prop>
      <D:status>HTTP/1.1 200 OK</D:status>
    </D:propstat>
    <D:propstat>
      <D:prop><D:getcontentlength>999</D:getcontentlength></D:prop>
      <D:status>HTTP/1.1 404 Not Found</D:status>
    </D:propstat>
  </D:response>
  <D:response>
    <D:href>/dav/docs/My%20Report.pdf</D:href>
    <D:propstat>
      <D:prop>
        <lp1:resourcetype/>
        <lp1:getcontentlength>12345</lp1:getcontentlength>
        <lp1:getlastmodified>Wed, 01 Jan 2025 10:00:00 GMT</lp1:getlastmodified>
      </D:prop>
      <D:status>HTTP/1.1 200 OK</D:status>
    </D:propstat>
  </D:response>
  <response xmlns="DAV:">
    <href>http://h.example/dav/docs/sub/</href>
    <propstat>
      <prop><resourcetype><collection/></resourcetype></prop>
      <status>HTTP/1.1 200 OK</status>
    </propstat>
  </response>
</D:multistatus>"#;

    #[test]
    fn parse_propfind_reads_sizes_and_dates() {
        let props = parse_propfind(REPLY).unwrap();
        assert_eq!(
            props,
            vec![
                DavProps {
                    path: "/dav/docs/".to_owned(),
                    is_dir: true,
                    // The 404 propstat's size isn't the folder's.
                    size: 0,
                    // 2024-12-31 23:59:59 UTC.
                    modified: 133_801_631_990_000_000,
                },
                DavProps {
                    path: "/dav/docs/My Report.pdf".to_owned(),
                    is_dir: false,
                    size: 12_345,
                    // 2025-01-01 10:00:00 UTC.
                    modified: 133_801_992_000_000_000,
                },
                DavProps {
                    path: "/dav/docs/sub/".to_owned(),
                    is_dir: true,
                    size: 0,
                    modified: 0,
                },
            ]
        );
    }

    #[test]
    fn a_reply_that_isnt_a_propfind_reply_is_an_error() {
        assert!(parse_propfind("<html><body>Sign in</body></html>").is_err());
        // Cut short, and with mismatched tags.
        assert!(parse_propfind(r#"<D:multistatus xmlns:D="DAV:"><D:response>"#).is_err());
        assert!(parse_propfind(r#"<D:multistatus xmlns:D="DAV:"><D:href></D:response>"#).is_err());
    }
}

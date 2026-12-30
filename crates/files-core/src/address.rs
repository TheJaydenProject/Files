//! Where a pane points. Later slices add remote places; this slice has local paths.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// A place a pane can show, in its display form: `C:\Users\u` or `\\server\share\x`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
pub enum Address {
    Local(String),
    /// This PC, the drives overview (DESIGN 7.4: `pc://This PC`).
    Pc,
    /// A search's results (DESIGN 7.7: `search://<id>`), named by the search Files keeps.
    Search(String),
    /// A folder inside an archive (DESIGN 7.7: `zip://C:\path\file.ext|inner\path`), for
    /// every format: `file` in display form, `inner` its path inside ("" at the top).
    Archive {
        file: String,
        inner: String,
    },
    /// The Recycle Bin (DESIGN 7.7: `bin://Recycle Bin`, B-17).
    Bin,
    /// Every capture in the captures folder, newest first (DESIGN 7.7:
    /// `captures://Captures`, FR-16).
    Captures,
    /// A folder on an SSH server, over SFTP (DESIGN 7.7: `ssh://[user@]host[:port]/path`).
    /// `host` is in lower case; `path` is absolute (`/var/log`) or `~` (the home folder)
    /// with what lies under it (`~/docs`).
    Ssh {
        user: String,
        host: String,
        port: Option<u16>,
        path: String,
    },
    /// A folder on a WebDAV server (DESIGN 7.7: plain `https://host/path` or `http://…`,
    /// no `webdav://`). `tls` is https; `host` is in lower case; `path` is absolute, its
    /// names decoded (`/My Docs`), `/` at the root.
    Dav {
        tls: bool,
        user: String,
        host: String,
        port: Option<u16>,
        path: String,
    },
    /// The Books shelf (DESIGN 7.7: `books://Books`): the books folder's books.
    Books,
}

const PC_ADDRESS: &str = "pc://This PC";
const CAPTURES_SCHEME: &str = "captures://";
const CAPTURES_NAME: &str = "Captures";
const SSH_SCHEME: &str = "ssh://";
const HTTPS_SCHEME: &str = "https://";
const HTTP_SCHEME: &str = "http://";
/// What an SSH address with no folder opens: the home folder.
const HOME: &str = "~";
const SEARCH_SCHEME: &str = "search://";
const ARCHIVE_SCHEME: &str = "zip://";
const BIN_SCHEME: &str = "bin://";
const BIN_NAME: &str = "Recycle Bin";
const BOOKS_SCHEME: &str = "books://";
const BOOKS_NAME: &str = "Books";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    #[error("Type a full path, such as C:\\Users")]
    NotAbsolute,
    #[error("That kind of address isn't supported yet")]
    Unsupported,
    #[error("Type a path")]
    Empty,
    /// `user:password@host`: a password never travels in an address.
    #[error(
        "No secret is written into an address. Files asks for the password and keeps it in \
         Windows Credential Manager."
    )]
    SecretInAddress,
}

impl Address {
    /// Accepts what people paste: surrounding quotes (Explorer's "Copy as path"),
    /// forward slashes, `file:///` and `smb://` URLs and `\\?\` paths. Resolves `.` and
    /// `..` without going above the root, and drops a trailing separator.
    pub fn parse(text: &str) -> Result<Address, AddressError> {
        let mut s = text.trim();
        if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
            s = s[1..s.len() - 1].trim();
        }
        if s.is_empty() {
            return Err(AddressError::Empty);
        }
        if s.eq_ignore_ascii_case(PC_ADDRESS) {
            return Ok(Address::Pc);
        }
        if let Some(id) = strip_prefix_ignore_case(s, SEARCH_SCHEME) {
            return match id.trim() {
                "" => Err(AddressError::Unsupported),
                id => Ok(Address::Search(id.to_owned())),
            };
        }
        if let Some(rest) = strip_prefix_ignore_case(s, ARCHIVE_SCHEME) {
            // `|` can't be in a Windows name, so the first one ends the file's path.
            let (file, inner) = rest.split_once('|').unwrap_or((rest, ""));
            let Address::Local(file) = Address::parse(file)? else {
                return Err(AddressError::Unsupported);
            };
            return Ok(Address::Archive {
                file,
                inner: inner_path(inner),
            });
        }
        if let Some(rest) = strip_prefix_ignore_case(s, SSH_SCHEME) {
            return parse_ssh(rest);
        }
        if let Some(rest) = strip_prefix_ignore_case(s, HTTPS_SCHEME) {
            return parse_dav(true, rest);
        }
        if let Some(rest) = strip_prefix_ignore_case(s, HTTP_SCHEME) {
            return parse_dav(false, rest);
        }
        if let Some(name) = strip_prefix_ignore_case(s, BIN_SCHEME) {
            let name = name.trim();
            return if name.is_empty() || name.eq_ignore_ascii_case(BIN_NAME) {
                Ok(Address::Bin)
            } else {
                Err(AddressError::Unsupported)
            };
        }
        if let Some(name) = strip_prefix_ignore_case(s, CAPTURES_SCHEME) {
            let name = name.trim();
            return if name.is_empty() || name.eq_ignore_ascii_case(CAPTURES_NAME) {
                Ok(Address::Captures)
            } else {
                Err(AddressError::Unsupported)
            };
        }
        if let Some(name) = strip_prefix_ignore_case(s, BOOKS_SCHEME) {
            let name = name.trim();
            return if name.is_empty() || name.eq_ignore_ascii_case(BOOKS_NAME) {
                Ok(Address::Books)
            } else {
                Err(AddressError::Unsupported)
            };
        }
        let s = if let Some(rest) = strip_prefix_ignore_case(s, "file:///") {
            percent_decode(rest)
        } else if let Some(rest) =
            strip_prefix_ignore_case(s, "file://").or_else(|| strip_prefix_ignore_case(s, "smb://"))
        {
            format!(r"\\{}", percent_decode(rest))
        } else if s.contains("://") {
            return Err(AddressError::Unsupported);
        } else {
            s.to_owned()
        };
        let s = s.replace('/', "\\");
        let s = if let Some(rest) = strip_prefix_ignore_case(&s, r"\\?\UNC\") {
            format!(r"\\{rest}")
        } else if let Some(rest) = s.strip_prefix(r"\\?\") {
            rest.to_owned()
        } else {
            s
        };
        let (root, rest) = split_root(&s).ok_or(AddressError::NotAbsolute)?;
        let mut parts: Vec<&str> = Vec::new();
        for part in rest.split('\\') {
            match part {
                "" | "." => {}
                ".." => {
                    parts.pop();
                }
                name => parts.push(name),
            }
        }
        Ok(Address::Local(join_root(&root, &parts.join("\\"))))
    }

    pub fn display(&self) -> String {
        match self {
            Address::Local(s) => s.clone(),
            Address::Pc => PC_ADDRESS.to_owned(),
            Address::Search(id) => format!("{SEARCH_SCHEME}{id}"),
            Address::Archive { file, inner } => format!("{ARCHIVE_SCHEME}{file}|{inner}"),
            Address::Bin => format!("{BIN_SCHEME}{BIN_NAME}"),
            Address::Captures => format!("{CAPTURES_SCHEME}{CAPTURES_NAME}"),
            Address::Ssh {
                user,
                host,
                port,
                path,
            } => format!(
                "{SSH_SCHEME}{}",
                authority_and_path(user, host, *port, path)
            ),
            Address::Dav {
                tls,
                user,
                host,
                port,
                path,
            } => {
                let scheme = if *tls { HTTPS_SCHEME } else { HTTP_SCHEME };
                format!("{scheme}{}", authority_and_path(user, host, *port, path))
            }
            Address::Books => format!("{BOOKS_SCHEME}{BOOKS_NAME}"),
        }
    }

    /// `\\?\C:\x` or `\\?\UNC\server\share\x`, the form Windows file APIs take for long
    /// paths. Places that aren't Windows paths, such as This PC, return `None`.
    pub fn verbatim(&self) -> Option<PathBuf> {
        let Address::Local(s) = self else {
            return None;
        };
        Some(PathBuf::from(match s.strip_prefix(r"\\") {
            Some(unc) => format!(r"\\?\UNC\{unc}"),
            None => format!(r"\\?\{s}"),
        }))
    }

    /// This PC above a drive root, as in Explorer; `None` at a share root and at This PC.
    /// Above an archive's top is the folder it is in; the Recycle Bin sits under This PC,
    /// as in the folder tree.
    pub fn parent(&self) -> Option<Address> {
        if let Address::Ssh { path, .. } | Address::Dav { path, .. } = self {
            // Nothing above the root or the home folder.
            if path == "/" {
                return None;
            }
            let (head, _) = path.rsplit_once('/')?;
            let parent = match head {
                "" => "/",
                head => head,
            };
            return Some(self.with_ssh_path(parent));
        }
        if let Address::Archive { file, inner } = self {
            if inner.is_empty() {
                return Address::Local(file.clone()).parent();
            }
            return Some(Address::Archive {
                file: file.clone(),
                inner: inner
                    .rsplit_once('\\')
                    .map_or("", |(head, _)| head)
                    .to_owned(),
            });
        }
        if matches!(self, Address::Bin | Address::Captures | Address::Books) {
            return Some(Address::Pc);
        }
        let Address::Local(s) = self else {
            return None;
        };
        let (root, rest) = split_root(s)?;
        if rest.is_empty() {
            return (!root.starts_with(r"\\")).then_some(Address::Pc);
        }
        let parent = rest.rsplit_once('\\').map_or("", |(head, _)| head);
        Some(Address::Local(join_root(&root, parent)))
    }

    /// The place `name` inside this one. In This PC, `name` is a drive (`C:`).
    pub fn join(&self, name: &str) -> Address {
        if let Address::Ssh { path, .. } | Address::Dav { path, .. } = self {
            let joined = if path.ends_with('/') {
                format!("{path}{name}")
            } else {
                format!("{path}/{name}")
            };
            return self.with_ssh_path(&joined);
        }
        if let Address::Archive { file, inner } = self {
            return Address::Archive {
                file: file.clone(),
                inner: if inner.is_empty() {
                    name.to_owned()
                } else {
                    format!(r"{inner}\{name}")
                },
            };
        }
        let Address::Local(s) = self else {
            return Address::parse(name).unwrap_or(Address::Pc);
        };
        Address::Local(if s.ends_with('\\') {
            format!("{s}{name}")
        } else {
            format!(r"{s}\{name}")
        })
    }

    /// `None` at a root and at This PC; at an archive's top, the archive's name; "Recycle
    /// Bin" for the bin.
    pub fn file_name(&self) -> Option<String> {
        if let Address::Ssh { path, .. } | Address::Dav { path, .. } = self {
            return path
                .rsplit_once('/')
                .map(|(_, name)| name)
                .filter(|name| !name.is_empty())
                .map(str::to_owned);
        }
        if let Address::Archive { file, inner } = self {
            return match inner.rsplit('\\').next() {
                Some(name) if !name.is_empty() => Some(name.to_owned()),
                _ => Address::Local(file.clone()).file_name(),
            };
        }
        if *self == Address::Bin {
            return Some(BIN_NAME.to_owned());
        }
        if *self == Address::Captures {
            return Some(CAPTURES_NAME.to_owned());
        }
        if *self == Address::Books {
            return Some(BOOKS_NAME.to_owned());
        }
        let Address::Local(s) = self else {
            return None;
        };
        let (_, rest) = split_root(s)?;
        rest.rsplit('\\')
            .next()
            .filter(|n| !n.is_empty())
            .map(str::to_owned)
    }
}

impl Address {
    /// The same server at another folder.
    fn with_ssh_path(&self, path: &str) -> Address {
        let mut at = self.clone();
        if let Address::Ssh { path: p, .. } | Address::Dav { path: p, .. } = &mut at {
            *p = path.to_owned();
        }
        at
    }
}

/// `[user@]host[:port]/path`, as SSH and WebDAV addresses show their server and folder.
fn authority_and_path(user: &str, host: &str, port: Option<u16>, path: &str) -> String {
    let user = if user.is_empty() {
        String::new()
    } else {
        format!("{user}@")
    };
    // An IPv6 address keeps its colons inside brackets.
    let host = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let port = port.map_or(String::new(), |p| format!(":{p}"));
    let path = if path.starts_with('/') {
        path.to_owned()
    } else {
        format!("/{path}")
    };
    format!("{user}{host}{port}{}", shown_path(&path))
}

/// A server path as an address shows it: `%`, `\` and control characters written as
/// `%xx`, so parsing what's shown gives back the same names ("50%25 off", "a\b.txt").
fn shown_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for c in path.chars() {
        if c == '%' || c == '\\' || c.is_control() {
            let mut bytes = [0u8; 4];
            for byte in c.encode_utf8(&mut bytes).bytes() {
                out.push_str(&format!("%{byte:02X}"));
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `[user@]host[:port][/path]` after `https://` or `http://`: always an absolute folder,
/// `/` when none is given.
fn parse_dav(tls: bool, rest: &str) -> Result<Address, AddressError> {
    let (user, host, port, path) = parse_authority(rest)?;
    // `~` means nothing to a web server: every folder is absolute. A typed backslash is a
    // separator; one in a name comes as %5C and is decoded after.
    let path = percent_decode(&path.replace('\\', "/"));
    Ok(Address::Dav {
        tls,
        user,
        host,
        port,
        path: format!("/{}", resolve_dots(&path).join("/")),
    })
}

/// A path's names with empty and `.` parts dropped and `..` resolved without going above
/// the root.
fn resolve_dots(path: &str) -> Vec<&str> {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    parts
}

/// `[user@]host[:port]` and the path after it, as typed (`/…` or nothing).
fn parse_authority(rest: &str) -> Result<(String, String, Option<u16>, &str), AddressError> {
    let (authority, path) = match rest.find('/') {
        Some(at) => (&rest[..at], &rest[at..]),
        None => (rest, ""),
    };
    let (user, host_port) = match authority.rsplit_once('@') {
        // user:password@host: refused whole, so the password is never kept anywhere.
        Some((user, _)) if user.contains(':') => return Err(AddressError::SecretInAddress),
        Some((user, host_port)) => (percent_decode(user), host_port),
        None => (String::new(), authority),
    };
    let (host, port) = if let Some(bracketed) = host_port.strip_prefix('[') {
        let (host, after) = bracketed.split_once(']').ok_or(AddressError::Unsupported)?;
        (host, after.strip_prefix(':'))
    } else {
        match host_port.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (host_port, None),
        }
    };
    if host.is_empty() || host.contains(char::is_whitespace) {
        return Err(AddressError::Unsupported);
    }
    let port = match port {
        Some(text) => Some(text.parse::<u16>().map_err(|_| AddressError::Unsupported)?),
        None => None,
    };
    Ok((user, host.to_ascii_lowercase(), port, path))
}

/// `[user@]host[:port][/path]`, after the scheme.
fn parse_ssh(rest: &str) -> Result<Address, AddressError> {
    let (user, host, port, path) = parse_authority(rest)?;
    // No folder at all is the home folder; `~` and what lies under it stay relative to
    // it; anything else is absolute, with `.` and `..` resolved. A typed backslash is a
    // separator; one in a name comes as %5C and is decoded after.
    let path = percent_decode(&path.replace('\\', "/"));
    let (is_home, body) = match path.strip_prefix('/') {
        None => (true, ""),
        Some(HOME) => (true, ""),
        Some(after) => match after.strip_prefix("~/") {
            Some(under) => (true, under),
            None => (false, after),
        },
    };
    let parts = resolve_dots(body);
    let path = match (is_home, parts.is_empty()) {
        (true, true) => HOME.to_owned(),
        (true, false) => format!("{HOME}/{}", parts.join("/")),
        (false, _) => format!("/{}", parts.join("/")),
    };
    Ok(Address::Ssh {
        user,
        host,
        port,
        path,
    })
}

/// Splits a path with backslashes into its root (`C:\` or `\\server\share`) and the
/// rest, or `None` when it has neither root.
fn split_root(s: &str) -> Option<(String, &str)> {
    let bytes = s.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        let drive = char::from(bytes[0].to_ascii_uppercase());
        return Some((format!(r"{drive}:\"), s[2..].trim_start_matches('\\')));
    }
    let unc = s.strip_prefix(r"\\")?;
    let mut parts = unc.splitn(3, '\\').filter(|p| !p.is_empty());
    let server = parts.next()?;
    let share = parts.next()?;
    let rest = unc
        .splitn(3, '\\')
        .nth(2)
        .unwrap_or("")
        .trim_start_matches('\\');
    Some((format!(r"\\{server}\{share}"), rest))
}

/// A path inside an archive as typed, with backslashes, empty and "." parts dropped and
/// ".." resolved without leaving the archive.
fn inner_path(inner: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in inner.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            name => parts.push(name),
        }
    }
    parts.join("\\")
}

fn join_root(root: &str, rest: &str) -> String {
    match (rest.is_empty(), root.ends_with('\\')) {
        (true, _) => root.to_owned(),
        (false, true) => format!("{root}{rest}"),
        (false, false) => format!(r"{root}\{rest}"),
    }
}

fn strip_prefix_ignore_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    head.eq_ignore_ascii_case(prefix)
        .then(|| &s[prefix.len()..])
}

/// `%20` and friends; a `%` not followed by two hex digits stays as it is.
fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes
            .get(i + 1..i + 3)
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                out.push(byte);
                i += 3;
            }
            (byte, _) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> String {
        Address::parse(s).unwrap().display()
    }

    #[test]
    fn normalises_pasted_forms() {
        assert_eq!(p("\"C:\\Users\\u\""), r"C:\Users\u"); // quotes from Copy as path
        assert_eq!(p("c:/users/u/"), r"C:\users\u"); // slashes, drive case, trailing slash
        assert_eq!(p(r"\\?\C:\x"), r"C:\x");
        assert_eq!(p(r"\\?\UNC\srv\share\x"), r"\\srv\share\x");
        assert_eq!(p("file:///C:/a%20b"), r"C:\a b");
        assert_eq!(p("smb://srv/share/x"), r"\\srv\share\x");
        assert_eq!(p("C:"), r"C:\");
        assert_eq!(p(r"C:\a\.\b\..\c"), r"C:\a\c");
        assert_eq!(p(r"C:\..\.."), r"C:\");
    }

    #[test]
    fn a_search_is_a_place_of_its_own() {
        let search = Address::parse("search://7").unwrap();
        assert_eq!(search, Address::Search("7".to_owned()));
        assert_eq!(search.display(), "search://7");
        assert_eq!(Address::parse("SEARCH://7"), Ok(search.clone()));
        // Not a folder: no Windows path, no parent to go up to.
        assert_eq!(search.verbatim(), None);
        assert_eq!(search.parent(), None);
        assert_eq!(Address::parse("search://"), Err(AddressError::Unsupported));
    }

    #[test]
    fn an_archive_is_a_folder_inside_a_file() {
        let file = r"C:\x\a.zip".to_owned();
        let at = |inner: &str| Address::Archive {
            file: file.clone(),
            inner: inner.to_owned(),
        };
        let deep = Address::parse(r"zip://C:\x\a.zip|docs\deep").unwrap();
        assert_eq!(deep, at(r"docs\deep"));
        assert_eq!(deep.display(), r"zip://C:\x\a.zip|docs\deep");
        // Pasted forms: the scheme's case, slashes, a drive's case, a trailing slash.
        assert_eq!(Address::parse("ZIP://c:/x/a.zip|docs/deep/").unwrap(), deep);
        // The top, with or without the pipe.
        let top = Address::parse(r"zip://C:\x\a.zip|").unwrap();
        assert_eq!(top, at(""));
        assert_eq!(Address::parse(r"zip://C:\x\a.zip").unwrap(), top);
        assert_eq!(top.display(), r"zip://C:\x\a.zip|");
        // ".." inside stays inside.
        assert_eq!(
            Address::parse(r"zip://C:\x\a.zip|docs\..\..\b").unwrap(),
            at("b")
        );
        // Up from the top is the folder the archive is in.
        assert_eq!(deep.parent(), Some(at("docs")));
        assert_eq!(top.parent(), Some(Address::Local(r"C:\x".to_owned())));
        assert_eq!(top.join("docs"), at("docs"));
        assert_eq!(
            deep.join("f.txt").display(),
            r"zip://C:\x\a.zip|docs\deep\f.txt"
        );
        assert_eq!(deep.file_name().as_deref(), Some("deep"));
        assert_eq!(top.file_name().as_deref(), Some("a.zip"));
        // No Windows path reaches inside an archive.
        assert_eq!(deep.verbatim(), None);
        assert_eq!(Address::parse("zip://|x"), Err(AddressError::Empty));
        assert_eq!(
            Address::parse("zip://a.zip|x"),
            Err(AddressError::NotAbsolute)
        );
    }

    #[test]
    fn the_captures_are_a_place_of_their_own() {
        let captures = Address::parse("captures://Captures").unwrap();
        assert_eq!(captures, Address::Captures);
        assert_eq!(captures.display(), "captures://Captures");
        assert_eq!(
            Address::parse(" CAPTURES://captures "),
            Ok(Address::Captures)
        );
        assert_eq!(Address::parse("captures://"), Ok(Address::Captures));
        assert_eq!(
            Address::parse("captures://Snips"),
            Err(AddressError::Unsupported)
        );
        // Not a folder on disk; it sits under This PC, as in the tree.
        assert_eq!(captures.parent(), Some(Address::Pc));
        assert_eq!(captures.file_name().as_deref(), Some("Captures"));
        assert_eq!(captures.verbatim(), None);
    }

    #[test]
    fn the_books_shelf_is_a_place_of_its_own() {
        let books = Address::parse("books://Books").unwrap();
        assert_eq!(books, Address::Books);
        assert_eq!(books.display(), "books://Books");
        assert_eq!(Address::parse(" BOOKS://books "), Ok(Address::Books));
        assert_eq!(Address::parse("books://"), Ok(Address::Books));
        assert_eq!(
            Address::parse("books://Shelf"),
            Err(AddressError::Unsupported)
        );
        // Not a folder of its own: the books folder is shown through it.
        assert_eq!(books.verbatim(), None);
        assert_eq!(books.parent(), Some(Address::Pc));
        assert_eq!(books.file_name().as_deref(), Some("Books"));
    }

    #[test]
    fn the_recycle_bin_is_a_place_of_its_own() {
        let bin = Address::parse("bin://Recycle Bin").unwrap();
        assert_eq!(bin, Address::Bin);
        assert_eq!(bin.display(), "bin://Recycle Bin");
        assert_eq!(Address::parse(" BIN://recycle bin "), Ok(Address::Bin));
        assert_eq!(Address::parse("bin://"), Ok(Address::Bin));
        assert_eq!(
            Address::parse("bin://Trash"),
            Err(AddressError::Unsupported)
        );
        // Not a folder on disk; it sits under This PC, as in the tree.
        assert_eq!(bin.verbatim(), None);
        assert_eq!(bin.parent(), Some(Address::Pc));
        assert_eq!(bin.file_name().as_deref(), Some("Recycle Bin"));
    }

    #[test]
    fn rejects_relative_and_empty() {
        assert_eq!(Address::parse(r"foo\bar"), Err(AddressError::NotAbsolute));
        assert_eq!(Address::parse("   "), Err(AddressError::Empty));
        assert_eq!(Address::parse("ftp://h/x"), Err(AddressError::Unsupported));
    }

    #[test]
    fn an_ssh_address_names_user_host_port_and_folder() {
        let ssh = |user: &str, host: &str, port: Option<u16>, path: &str| Address::Ssh {
            user: user.to_owned(),
            host: host.to_owned(),
            port,
            path: path.to_owned(),
        };
        let log = Address::parse("ssh://me@server.example.com:2222/var/log").unwrap();
        assert_eq!(log, ssh("me", "server.example.com", Some(2222), "/var/log"));
        assert_eq!(log.display(), "ssh://me@server.example.com:2222/var/log");
        // No user, no port, a trailing slash, %20, the scheme's and host's case.
        assert_eq!(
            Address::parse("SSH://Server.Example.com/srv/my%20files/").unwrap(),
            ssh("", "server.example.com", None, "/srv/my files")
        );
        // The root, and the home folder, which `~` stands for.
        let root = Address::parse("ssh://me@h/").unwrap();
        assert_eq!(root, ssh("me", "h", None, "/"));
        let home = Address::parse("ssh://me@h").unwrap();
        assert_eq!(home, ssh("me", "h", None, "~"));
        assert_eq!(home.display(), "ssh://me@h/~");
        assert_eq!(
            Address::parse("ssh://me@h/~/docs").unwrap(),
            home.join("docs")
        );
        // An IPv6 address in brackets keeps its colons.
        assert_eq!(
            Address::parse("ssh://[::1]:2200/tmp").unwrap(),
            ssh("", "::1", Some(2200), "/tmp")
        );
        assert_eq!(
            Address::parse("ssh://[::1]:2200/tmp").unwrap().display(),
            "ssh://[::1]:2200/tmp"
        );
        // `..` stays at the root.
        assert_eq!(
            Address::parse("ssh://h/a/../../b").unwrap(),
            ssh("", "h", None, "/b")
        );
        // Up, in, names.
        assert_eq!(
            log.parent(),
            Some(ssh("me", "server.example.com", Some(2222), "/var"))
        );
        assert_eq!(root.parent(), None);
        assert_eq!(home.parent(), None);
        assert_eq!(home.join("docs").parent(), Some(home.clone()));
        assert_eq!(root.join("etc").display(), "ssh://me@h/etc");
        assert_eq!(log.file_name().as_deref(), Some("log"));
        assert_eq!(root.file_name(), None);
        // No Windows path reaches a server.
        assert_eq!(log.verbatim(), None);
        // A host is a name or address with no spaces.
        assert_eq!(
            Address::parse("ssh://a b/x"),
            Err(AddressError::Unsupported)
        );
        assert_eq!(Address::parse("ssh:///x"), Err(AddressError::Unsupported));
        assert_eq!(
            Address::parse("ssh://h:port/x"),
            Err(AddressError::Unsupported)
        );
    }

    #[test]
    fn a_webdav_address_is_a_plain_http_or_https_url() {
        let dav = |tls: bool, user: &str, host: &str, port: Option<u16>, path: &str| Address::Dav {
            tls,
            user: user.to_owned(),
            host: host.to_owned(),
            port,
            path: path.to_owned(),
        };
        let files = Address::parse("https://Dav.Example.com/remote.php/files/").unwrap();
        assert_eq!(
            files,
            dav(true, "", "dav.example.com", None, "/remote.php/files")
        );
        assert_eq!(files.display(), "https://dav.example.com/remote.php/files");
        // A user, a port, %20 in a name.
        let doc = Address::parse("http://me@127.0.0.1:8080/My%20Docs/a.txt").unwrap();
        assert_eq!(
            doc,
            dav(false, "me", "127.0.0.1", Some(8080), "/My Docs/a.txt")
        );
        assert_eq!(doc.display(), "http://me@127.0.0.1:8080/My Docs/a.txt");
        // No folder is the root, which has no parent.
        let root = Address::parse("HTTPS://h").unwrap();
        assert_eq!(root, dav(true, "", "h", None, "/"));
        assert_eq!(root.display(), "https://h/");
        assert_eq!(root.parent(), None);
        assert_eq!(root.file_name(), None);
        // Up, in, names, as on any server.
        assert_eq!(
            doc.parent(),
            Some(dav(false, "me", "127.0.0.1", Some(8080), "/My Docs"))
        );
        assert_eq!(root.join("a b").display(), "https://h/a b");
        assert_eq!(doc.file_name().as_deref(), Some("a.txt"));
        assert_eq!(doc.verbatim(), None);
        // No webdav:// scheme, and a host has no spaces.
        assert_eq!(
            Address::parse("webdav://h/x"),
            Err(AddressError::Unsupported)
        );
        assert_eq!(
            Address::parse("https://a b/x"),
            Err(AddressError::Unsupported)
        );
        assert_eq!(Address::parse("https:///x"), Err(AddressError::Unsupported));
    }

    #[test]
    fn remote_names_with_percent_or_backslash_survive_display_then_parse() {
        for name in ["Q3%20report.pdf", r"a\b.txt", "50%25 off", "tab\there"] {
            let ssh = Address::parse("ssh://me@box.lan/srv").unwrap().join(name);
            let dav = Address::parse("https://dav.example.com/files")
                .unwrap()
                .join(name);
            for at in [ssh, dav] {
                let shown = at.display();
                assert_eq!(Address::parse(&shown), Ok(at.clone()), "{name}: {shown}");
                assert_eq!(at.file_name().as_deref(), Some(name));
            }
        }
        // Typed or pasted, %20 still reads as a space, and a backslash as a separator.
        assert_eq!(
            Address::parse("https://h/My%20Docs")
                .unwrap()
                .file_name()
                .as_deref(),
            Some("My Docs")
        );
        assert_eq!(
            Address::parse(r"ssh://h/srv\logs").unwrap().display(),
            "ssh://h/srv/logs"
        );
    }

    #[test]
    fn a_password_written_into_an_address_is_refused() {
        // Never shown in the address bar, saved with the tab or written to config.toml.
        for typed in [
            "https://me:hunter2@dav.example.com/files",
            "ssh://me:hunter2@box.lan/srv",
            "http://me:@h/",
        ] {
            assert_eq!(
                Address::parse(typed),
                Err(AddressError::SecretInAddress),
                "{typed}"
            );
        }
        assert_eq!(
            AddressError::SecretInAddress.to_string(),
            "No secret is written into an address. Files asks for the password and keeps \
             it in Windows Credential Manager."
        );
        // A user alone is fine.
        assert!(Address::parse("ssh://me@box.lan/srv").is_ok());
    }

    #[test]
    fn verbatim_forms() {
        assert_eq!(
            Address::parse(r"C:\x").unwrap().verbatim().unwrap(),
            std::path::PathBuf::from(r"\\?\C:\x")
        );
        assert_eq!(
            Address::parse(r"\\srv\share").unwrap().verbatim().unwrap(),
            std::path::PathBuf::from(r"\\?\UNC\srv\share")
        );
    }

    #[test]
    fn this_pc_round_trips() {
        assert_eq!(Address::parse("pc://This PC"), Ok(Address::Pc));
        assert_eq!(Address::parse(" PC://this pc "), Ok(Address::Pc));
        assert_eq!(Address::Pc.display(), "pc://This PC");
        assert_eq!(Address::parse(&Address::Pc.display()), Ok(Address::Pc));
        assert_eq!(Address::Pc.verbatim(), None);
        assert_eq!(Address::Pc.parent(), None);
        assert_eq!(Address::Pc.file_name(), None);
    }

    #[test]
    fn parent_join_and_name() {
        let a = Address::parse(r"C:\a\b").unwrap();
        assert_eq!(a.parent().unwrap().display(), r"C:\a");
        // Up from a drive goes to This PC, as in Explorer.
        assert_eq!(Address::parse(r"C:\").unwrap().parent(), Some(Address::Pc));
        assert_eq!(Address::parse(r"\\srv\share").unwrap().parent(), None);
        assert_eq!(a.join("c.txt").display(), r"C:\a\b\c.txt");
        assert_eq!(a.file_name().as_deref(), Some("b"));
    }
}

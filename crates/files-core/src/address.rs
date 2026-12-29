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
    /// The Recycle Bin (DESIGN 7.7: `bin://Recycle Bin`, B-17).
    Bin,
}

const PC_ADDRESS: &str = "pc://This PC";
const SEARCH_SCHEME: &str = "search://";
const BIN_SCHEME: &str = "bin://";
const BIN_NAME: &str = "Recycle Bin";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    #[error("Type a full path, such as C:\\Users")]
    NotAbsolute,
    #[error("That kind of address isn't supported yet")]
    Unsupported,
    #[error("Type a path")]
    Empty,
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
        if let Some(name) = strip_prefix_ignore_case(s, BIN_SCHEME) {
            let name = name.trim();
            return if name.is_empty() || name.eq_ignore_ascii_case(BIN_NAME) {
                Ok(Address::Bin)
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
            Address::Bin => format!("{BIN_SCHEME}{BIN_NAME}"),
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
    /// The Recycle Bin sits under This PC, as in the folder tree.
    pub fn parent(&self) -> Option<Address> {
        if *self == Address::Bin {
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
        let Address::Local(s) = self else {
            return Address::parse(name).unwrap_or(Address::Pc);
        };
        Address::Local(if s.ends_with('\\') {
            format!("{s}{name}")
        } else {
            format!(r"{s}\{name}")
        })
    }

    /// `None` at a root and at This PC; "Recycle Bin" for the bin.
    pub fn file_name(&self) -> Option<String> {
        if *self == Address::Bin {
            return Some(BIN_NAME.to_owned());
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
        assert_eq!(Address::parse("ssh://h/x"), Err(AddressError::Unsupported));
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

//! Content search (DESIGN Part II "Search", FR-6): the files under a folder that hold the
//! text typed, or a line that matches a regular expression; binary files are passed over.

use std::path::{Path, PathBuf};

use files_core::Address;
use files_win::RawEntry;
use grep_matcher::Matcher as _;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::sinks::Lossy;
use grep_searcher::{BinaryDetection, SearcherBuilder};

use crate::search_names::{SearchError, Visible, pattern_problem, walk};

/// FILE_ATTRIBUTE_OFFLINE, RECALL_ON_OPEN and RECALL_ON_DATA_ACCESS: the file's data isn't
/// on this PC until something reads it.
const AWAY: u32 = 0x1000 | 0x4_0000 | 0x40_0000;
/// How much of a long line the Match column shows, in characters, starting a little before
/// the match.
const PREVIEW_CHARS: usize = 160;
const PREVIEW_LEAD: usize = 40;

/// What a content search looks for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContentQuery {
    pub text: String,
    /// Upper and lower case count as different.
    pub match_case: bool,
    /// `text` is a regular expression; otherwise it is found as typed.
    pub regex: bool,
}

/// The first place a file holds the text: the line (from 1), the column of the match
/// (from 1) and the line itself, trimmed for showing.
#[derive(Debug, Clone)]
pub struct ContentHit {
    pub folder: PathBuf,
    pub entry: RawEntry,
    pub line: u64,
    pub column: u64,
    pub preview: String,
}

/// Whether `query` can be searched for: a regular expression must read.
pub fn check_contents(query: &ContentQuery) -> Result<(), SearchError> {
    matcher_for(query).map(|_| ())
}

/// The text as typed is escaped, so `a.c` finds only "a.c"; `$` also matches before a
/// Windows line end.
fn matcher_for(query: &ContentQuery) -> Result<RegexMatcher, SearchError> {
    let pattern = if query.regex {
        query.text.clone()
    } else {
        regex::escape(&query.text)
    };
    RegexMatcherBuilder::new()
        .case_insensitive(!query.match_case)
        .crlf(true)
        .line_terminator(Some(b'\n'))
        .build(&pattern)
        .map_err(|e| SearchError::BadPattern(pattern_problem(&e.to_string())))
}

/// Walks `root` and the folders under it, telling `sink` each file that holds the text,
/// with its first match, in batches, until it is done or `should_stop` says so. A file with a
/// NUL byte is binary and passed over; one that starts with a UTF-16 byte-order mark is
/// read as UTF-16; one that can't be opened is passed over, as an unreadable folder is.
//
// SIMPLIFICATION: a stop takes effect between files, so a huge file without the text is
// read to its end first. Upgrade: a reader that checks the stop flag as it fills.
pub fn search_contents(
    root: &Path,
    query: &ContentQuery,
    visible: Visible,
    should_stop: &dyn Fn() -> bool,
    sink: &mut dyn FnMut(Vec<ContentHit>),
) -> Result<(), SearchError> {
    let matcher = matcher_for(query)?;
    let mut searcher = SearcherBuilder::new()
        .binary_detection(BinaryDetection::quit(b'\x00'))
        .line_number(true)
        .build();
    let mut batch: Vec<ContentHit> = Vec::new();
    walk(root, visible, should_stop, &mut |folder, entries| {
        // A file kept only online (OneDrive's placeholders) would download to be read.
        for entry in entries
            .iter()
            .filter(|e| !e.is_dir() && e.attributes & AWAY == 0)
        {
            if should_stop() {
                return;
            }
            let path = folder.join(String::from_utf16_lossy(&entry.name));
            // Long paths too: the verbatim form passes the 260-character limit.
            let Some(at) = Address::Local(path.display().to_string()).verbatim() else {
                continue;
            };
            let mut first: Option<(u64, u64, String)> = None;
            let _unreadable = searcher.search_path(
                &matcher,
                &at,
                Lossy(|line_number, line| {
                    let start = matcher
                        .find(line.as_bytes())
                        .ok()
                        .flatten()
                        .map_or(0, |m| m.start());
                    let column = char_index(line, start) as u64 + 1;
                    first = Some((line_number, column, preview_of(line, start)));
                    // The first match is enough to list the file.
                    Ok(false)
                }),
            );
            if let Some((line, column, preview)) = first {
                batch.push(ContentHit {
                    folder: folder.to_path_buf(),
                    entry: (*entry).clone(),
                    line,
                    column,
                    preview,
                });
            }
        }
        // Each file takes a read, so what a folder held shows as soon as it is searched.
        if !batch.is_empty() {
            sink(std::mem::take(&mut batch));
        }
    });
    Ok(())
}

/// How many characters of `line` start before byte `at`. A match of raw bytes can start
/// inside a character; that character counts as before it.
fn char_index(line: &str, at: usize) -> usize {
    line.char_indices().take_while(|&(i, _)| i < at).count()
}

/// `line` without its line end, cut to `PREVIEW_CHARS` around the match at byte `start`.
fn preview_of(line: &str, start: usize) -> String {
    let line = line.trim_end_matches(['\r', '\n']);
    let before = char_index(line, start);
    let skip = before.saturating_sub(PREVIEW_LEAD);
    let shown: String = line.chars().skip(skip).take(PREVIEW_CHARS).collect();
    let cut_start = if skip > 0 { "…" } else { "" };
    let cut_end = if line.chars().count() > skip + PREVIEW_CHARS {
        "…"
    } else {
        ""
    };
    format!("{cut_start}{}{cut_end}", shown.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every hit, as "name line:column preview", sorted.
    fn hits(root: &Path, query: &ContentQuery) -> Vec<String> {
        let mut all = Vec::new();
        search_contents(root, query, Visible::default(), &|| false, &mut |batch| {
            all.extend(batch)
        })
        .unwrap();
        let mut shown: Vec<String> = all
            .iter()
            .map(|h| {
                let name = String::from_utf16_lossy(&h.entry.name);
                format!("{name} {}:{} {}", h.line, h.column, h.preview)
            })
            .collect();
        shown.sort();
        shown
    }

    fn text(text: &str) -> ContentQuery {
        ContentQuery {
            text: text.to_owned(),
            ..ContentQuery::default()
        }
    }

    #[test]
    fn literal_query_escapes_regex_characters() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("x.txt"), "abc\n").unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        std::fs::write(d.path().join("sub").join("y.txt"), "one\ntwo a.c three\n").unwrap();
        assert_eq!(hits(d.path(), &text("a.c")), ["y.txt 2:5 two a.c three"]);
        // Case doesn't count unless asked.
        assert_eq!(hits(d.path(), &text("ABC")), ["x.txt 1:1 abc"]);
        let cased = ContentQuery {
            match_case: true,
            ..text("ABC")
        };
        assert_eq!(hits(d.path(), &cased), Vec::<String>::new());
    }

    #[test]
    fn files_kept_only_online_are_left_unread() {
        // Opening a OneDrive file that lives only online downloads it: content search
        // passes over files Windows marks as away (offline, or recalled when read).
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("here.txt"), "a needle\n").unwrap();
        let away = d.path().join("away.txt");
        std::fs::write(&away, "a needle\n").unwrap();
        files_win::set_attributes(&away, 0x20 | 0x1000).unwrap();
        assert_eq!(hits(d.path(), &text("needle")), ["here.txt 1:3 a needle"]);
    }

    #[test]
    fn a_match_inside_a_character_doesnt_break_the_search() {
        // Raw bytes can match in the middle of "©" (C2 A9): the column and preview count
        // whole characters, and nothing panics.
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("c.txt"), "a © b\n").unwrap();
        let raw = ContentQuery {
            regex: true,
            ..text(r"(?-u:\xA9)")
        };
        assert_eq!(hits(d.path(), &raw).len(), 1);
    }

    #[test]
    fn hits_arrive_folder_by_folder() {
        let d = tempfile::tempdir().unwrap();
        for folder in ["a", "b"] {
            std::fs::create_dir(d.path().join(folder)).unwrap();
            std::fs::write(d.path().join(folder).join("n.txt"), "a needle\n").unwrap();
        }
        let mut deliveries = 0;
        search_contents(
            d.path(),
            &text("needle"),
            Visible::default(),
            &|| false,
            &mut |_| {
                deliveries += 1;
            },
        )
        .unwrap();
        assert_eq!(deliveries, 2);
    }

    #[test]
    fn regex_mode_matches_patterns() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("x.txt"), "abc\n").unwrap();
        std::fs::write(d.path().join("y.txt"), "b42\n").unwrap();
        let pattern = |p: &str| ContentQuery {
            regex: true,
            ..text(p)
        };
        assert_eq!(hits(d.path(), &pattern("a.c")), ["x.txt 1:1 abc"]);
        assert_eq!(hits(d.path(), &pattern(r"^b\d+$")), ["y.txt 1:1 b42"]);
        assert_eq!(
            check_contents(&pattern("(open")).unwrap_err().to_string(),
            "The regular expression doesn't read: unclosed group."
        );
    }

    #[test]
    fn binary_files_are_skipped() {
        let d = tempfile::tempdir().unwrap();
        let mut binary = vec![0u8, 1, 2, 3];
        binary.extend_from_slice(b"needle\n");
        std::fs::write(d.path().join("data.bin"), binary).unwrap();
        std::fs::write(d.path().join("notes.txt"), "a needle here\n").unwrap();
        assert_eq!(
            hits(d.path(), &text("needle")),
            ["notes.txt 1:3 a needle here"]
        );
    }

    #[test]
    fn utf16_files_are_searched() {
        let d = tempfile::tempdir().unwrap();
        // As Notepad saves "UTF-16 LE": a byte-order mark, then two bytes a character.
        let mut wide = vec![0xFF, 0xFE];
        for unit in "first\r\nwide needle\r\n".encode_utf16() {
            wide.extend_from_slice(&unit.to_le_bytes());
        }
        std::fs::write(d.path().join("wide.txt"), wide).unwrap();
        assert_eq!(
            hits(d.path(), &text("needle")),
            ["wide.txt 2:6 wide needle"]
        );
    }
}

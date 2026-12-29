//! Name search (DESIGN Part II "Search", FR-6): a walk of a folder and everything under
//! it for names that hold the words typed, or match a regular expression.

use std::ops::ControlFlow;
use std::path::Path;

use files_core::Address;
use files_vfs::Found;
use files_win::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM, RawEntry};

/// FILE_ATTRIBUTE_REPARSE_POINT: a junction or symbolic link, which could lead back up.
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// What a name search looks for.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NameQuery {
    pub text: String,
    /// Upper and lower case count as different.
    pub match_case: bool,
    /// `text` is a regular expression rather than words to find in a name.
    pub regex: bool,
}

/// Why a search couldn't run.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SearchError {
    #[error("The regular expression doesn't read: {0}")]
    BadPattern(String),
    #[error("{0}")]
    Unreadable(String),
}

/// Which entries the walk shows, as `[folders]` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Visible {
    pub hidden: bool,
    pub system: bool,
}

/// How many matches go to the sink at a time.
const BATCH: usize = 256;

/// Whether `query` can be searched for: a regular expression must read.
pub fn check_query(query: &NameQuery) -> Result<(), SearchError> {
    Matcher::new(query).map(|_| ())
}

/// Why a pattern doesn't read, in one line ("unclosed group."): the last line of the regex
/// crate's message, without its drawing of the pattern above.
pub(crate) fn pattern_problem(message: &str) -> String {
    let last = message
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("");
    let reason = last.trim().trim_start_matches("error: ");
    if reason.ends_with('.') {
        reason.to_owned()
    } else {
        format!("{reason}.")
    }
}

/// Visits `root` and every folder under it, one folder after another, giving `visit` each
/// batch of a folder's entries that `visible` shows, until done or `should_stop` says so. Links
/// to folders aren't followed (a junction can lead back up), and a folder that can't be
/// read is passed over.
//
// SIMPLIFICATION: one thread walks; a whole drive takes as long as its folders take to
// read one after another. Upgrade: a pool of walkers sharing the folders left (Everything
// already answers whole-drive name searches in a moment).
pub(crate) fn walk(
    root: &Path,
    visible: Visible,
    should_stop: &dyn Fn() -> bool,
    visit: &mut dyn FnMut(&Path, &[&RawEntry]),
) {
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        if should_stop() {
            break;
        }
        let Some(dir) = Address::Local(folder.display().to_string()).verbatim() else {
            continue;
        };
        let _unreadable = files_win::read_dir_batches(&dir, &mut |entries| {
            let shown: Vec<&RawEntry> = entries
                .iter()
                .filter(|entry| {
                    let is_hidden = entry.attributes & FILE_ATTRIBUTE_HIDDEN != 0;
                    let is_system = entry.attributes & FILE_ATTRIBUTE_SYSTEM != 0;
                    (visible.hidden || !is_hidden) && (visible.system || !is_system)
                })
                .collect();
            for entry in &shown {
                if entry.is_dir() && entry.attributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
                    folders.push(folder.join(String::from_utf16_lossy(&entry.name)));
                }
            }
            visit(&folder, &shown);
            ControlFlow::Continue(())
        });
    }
}

/// Walks `root` and the folders under it, telling `sink` the entries whose names match,
/// in batches, until it is done or `should_stop` says so.
pub fn search_names(
    root: &Path,
    query: &NameQuery,
    visible: Visible,
    should_stop: &dyn Fn() -> bool,
    sink: &mut dyn FnMut(Vec<Found>),
) -> Result<(), SearchError> {
    let matcher = Matcher::new(query)?;
    let mut batch: Vec<Found> = Vec::new();
    walk(root, visible, should_stop, &mut |folder, entries| {
        for entry in entries {
            if matcher.is_match(&String::from_utf16_lossy(&entry.name)) {
                batch.push(Found {
                    folder: folder.to_path_buf(),
                    entry: (*entry).clone(),
                    detail: None,
                });
                if batch.len() >= BATCH {
                    sink(std::mem::take(&mut batch));
                }
            }
        }
        // What this folder held shows now, not once a batch fills: a walk can be long.
        if !batch.is_empty() {
            sink(std::mem::take(&mut batch));
        }
    });
    if !batch.is_empty() {
        sink(batch);
    }
    Ok(())
}

/// What a name must be like.
enum Matcher {
    /// Every word (split at spaces) somewhere in it, as Everything reads a query; a word
    /// with `*` or `?` is a wildcard the whole name must match.
    Words {
        words: Vec<String>,
        wildcards: Vec<regex::Regex>,
        match_case: bool,
    },
    Pattern(regex::Regex),
}

/// A wildcard word (`*.pdf`, `rep?rt*`) as a pattern for the whole name.
fn wildcard(word: &str, match_case: bool) -> Result<regex::Regex, SearchError> {
    let mut pattern = String::from("^");
    for c in word.chars() {
        match c {
            '*' => pattern.push_str(".*"),
            '?' => pattern.push('.'),
            other => pattern.push_str(&regex::escape(&other.to_string())),
        }
    }
    pattern.push('$');
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(!match_case)
        .build()
        .map_err(|e| SearchError::BadPattern(pattern_problem(&e.to_string())))
}

impl Matcher {
    fn new(query: &NameQuery) -> Result<Matcher, SearchError> {
        if query.regex {
            return regex::RegexBuilder::new(&query.text)
                .case_insensitive(!query.match_case)
                .build()
                .map(Matcher::Pattern)
                .map_err(|e| SearchError::BadPattern(pattern_problem(&e.to_string())));
        }
        let text = if query.match_case {
            query.text.clone()
        } else {
            query.text.to_lowercase()
        };
        let (wild, plain): (Vec<&str>, Vec<&str>) = text
            .split_whitespace()
            .partition(|word| word.contains(['*', '?']));
        Ok(Matcher::Words {
            words: plain.into_iter().map(str::to_owned).collect(),
            wildcards: wild
                .into_iter()
                .map(|word| wildcard(word, query.match_case))
                .collect::<Result<_, _>>()?,
            match_case: query.match_case,
        })
    }

    fn is_match(&self, name: &str) -> bool {
        match self {
            Matcher::Words {
                words,
                wildcards,
                match_case,
            } => {
                let name = if *match_case {
                    name.to_owned()
                } else {
                    name.to_lowercase()
                };
                words.iter().all(|word| name.contains(word.as_str()))
                    && wildcards.iter().all(|pattern| pattern.is_match(&name))
            }
            Matcher::Pattern(pattern) => pattern.is_match(name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        std::fs::create_dir_all(root.join("a").join("b")).unwrap();
        std::fs::create_dir_all(root.join("reports")).unwrap();
        for file in [
            r"a\report.txt",
            r"a\b\Report-2.txt",
            r"a\notes.txt",
            "top-report.md",
            r"reports\inside.txt",
        ] {
            std::fs::write(root.join(file), "x").unwrap();
        }
        d
    }

    /// Every match, as "folder relative to root | name", sorted.
    fn found(root: &Path, query: &NameQuery) -> Result<Vec<String>, SearchError> {
        let mut all = Vec::new();
        search_names(root, query, Visible::default(), &|| false, &mut |batch| {
            all.extend(batch)
        })?;
        let mut shown: Vec<String> = all
            .iter()
            .map(|f| {
                let folder = f.folder.strip_prefix(root).unwrap().display().to_string();
                format!("{folder} | {}", String::from_utf16_lossy(&f.entry.name))
            })
            .collect();
        shown.sort();
        Ok(shown)
    }

    fn words(text: &str) -> NameQuery {
        NameQuery {
            text: text.to_owned(),
            ..NameQuery::default()
        }
    }

    #[test]
    fn finds_names_in_subfolders() {
        let d = tree();
        assert_eq!(
            found(d.path(), &words("report")).unwrap(),
            [
                " | reports",
                " | top-report.md",
                r"a | report.txt",
                r"a\b | Report-2.txt",
            ]
        );
        // Every word, in any order, as Everything reads a query.
        assert_eq!(
            found(d.path(), &words("txt rep")).unwrap(),
            [r"a | report.txt", r"a\b | Report-2.txt"]
        );
    }

    #[test]
    fn wildcards_match_the_whole_name_as_everything_reads_them() {
        let d = tree();
        assert_eq!(
            found(d.path(), &words("*.md")).unwrap(),
            [" | top-report.md"]
        );
        assert_eq!(
            found(d.path(), &words("rep*")).unwrap(),
            [" | reports", r"a | report.txt", r"a\b | Report-2.txt"]
        );
        assert_eq!(
            found(d.path(), &words("*report*.txt")).unwrap(),
            [r"a | report.txt", r"a\b | Report-2.txt"]
        );
        // With other words: every word still has to match.
        assert_eq!(
            found(d.path(), &words("*.txt 2")).unwrap(),
            [r"a\b | Report-2.txt"]
        );
    }

    #[test]
    fn results_arrive_folder_by_folder() {
        // A few matches in each of three folders: each folder's show as soon as it is read,
        // not once 256 have gathered (a whole-PC walk could take minutes to get there).
        let d = tree();
        let mut deliveries = 0;
        search_names(
            d.path(),
            &words("report"),
            Visible::default(),
            &|| false,
            &mut |_| {
                deliveries += 1;
            },
        )
        .unwrap();
        assert_eq!(deliveries, 3);
    }

    #[test]
    fn regex_and_case_options() {
        let d = tree();
        let cased = NameQuery {
            match_case: true,
            ..words("Report")
        };
        assert_eq!(found(d.path(), &cased).unwrap(), [r"a\b | Report-2.txt"]);
        let pattern = NameQuery {
            regex: true,
            ..words(r"^report\.\w+$")
        };
        assert_eq!(found(d.path(), &pattern).unwrap(), [r"a | report.txt"]);
        let broken = NameQuery {
            regex: true,
            ..words("(unclosed")
        };
        assert!(matches!(
            found(d.path(), &broken),
            Err(SearchError::BadPattern(_))
        ));
        // Said in one line a dialog can show, not the parser's drawing of the pattern.
        assert_eq!(
            check_query(&broken).unwrap_err().to_string(),
            "The regular expression doesn't read: unclosed group."
        );
    }
}

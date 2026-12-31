//! Batch rename (DESIGN Part II "File operations": a rules engine, `Ctrl+M`): rules turn
//! each name into a new one, the preview shows every outcome before anything moves, and
//! the job renames in two steps, through temporary names, so names can swap.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use files_core::{Address, ErrorCode, IpcError, name_problem};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::ask::{ForAll, attempt};
use crate::clash::{keep_both_name, split_extension};
use crate::copy::{failure_of, state_of, summary_of};
use crate::held::{check_free, explain_folder_refusal};
use crate::journal::{Journal, OpRecord, now_ms};
use crate::queue::cancelled_error;
use crate::undo::{Moved, UndoStep, not_there, taken};
use crate::{DiskId, JobCtx, JobState, JobSummary, JobWork};

/// How many temporary names a parked item tries before it gives up and keeps its name.
const TEMPORARY_TRIES: u32 = 100;

/// Part II's default pattern.
pub const DEFAULT_PATTERN: &str = "{1} - {2}.{ext}";
/// The default find (decided in the Slice 6 plan): a first part, then a space, underscore
/// or dash, then the rest.
pub const DEFAULT_FIND: &str = r"^(.+?)[ _-]+(.+)$";

/// One rule. The rules apply in turn, each to the name the one before it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct Rule {
    /// A regular expression the name, less its extension, must match for the rule to
    /// change it; its groups are `{1}` to `{9}`. None: every name, `{1}` being all of it.
    pub find: Option<String>,
    /// The new name: tokens `{1}`-`{9}`, `{name}`, `{ext}`, `{n}`, `{n:3}`, `{a}` and the
    /// date parts `%Y %y %m %d %H %M %S` of the modified time.
    pub pattern: String,
}

impl Default for Rule {
    fn default() -> Rule {
        Rule {
            find: Some(DEFAULT_FIND.to_owned()),
            pattern: DEFAULT_PATTERN.to_owned(),
        }
    }
}

/// One item to rename.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RenameItem {
    /// The folder it is in: names clash only within one folder.
    pub folder: String,
    pub name: String,
    /// A folder's name has no extension: all of it is `{name}`.
    pub is_dir: bool,
    #[specta(type = u32)]
    pub modified_ms: i64,
}

/// What the rules make of one item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RenameOutcome {
    Unchanged,
    Renamed { name: String },
    Skipped { reason: String },
}

/// Every item's outcome, in the items' order, and the preview's counts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct RenamePlan {
    pub outcomes: Vec<RenameOutcome>,
    pub unchanged: u32,
    pub skipped: u32,
}

/// A rule that can't run, numbered from 1: "Rule 2: '%x' is not a part of a date".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleError {
    pub rule: usize,
    pub message: String,
}

impl fmt::Display for RuleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rule {}: {}", self.rule, self.message)
    }
}

impl std::error::Error for RuleError {}

/// What `rules` make of `items`, nothing else on disk counted. `offset_at` is this PC's
/// offset from UTC in minutes at a moment (ms since 1970, UTC), for the date parts: with
/// summer time it differs by date, so each file's own moment is asked.
pub fn plan_renames(
    items: &[RenameItem],
    rules: &[Rule],
    offset_at: &dyn Fn(i64) -> i32,
) -> Result<RenamePlan, RuleError> {
    plan_renames_beside(items, rules, offset_at, &|_, _| false)
}

/// The most UTF-16 units Windows takes in one name.
const MAX_NAME: usize = 255;

/// As `plan_renames`; `outside(folder, name)` says a file not in the batch has `name` in
/// `folder`, which skips a rename to it.
pub fn plan_renames_beside(
    items: &[RenameItem],
    rules: &[Rule],
    offset_at: &dyn Fn(i64) -> i32,
    outside: &dyn Fn(&str, &str) -> bool,
) -> Result<RenamePlan, RuleError> {
    let ready = ready(rules)?;
    let mut outcomes: Vec<RenameOutcome> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let name = new_name(item, &ready, index, offset_at);
            let length = name.encode_utf16().count();
            if name == item.name {
                RenameOutcome::Unchanged
            } else if let Some(problem) = name_problem(&name) {
                RenameOutcome::Skipped {
                    reason: problem.explain(&name),
                }
            } else if length > MAX_NAME {
                RenameOutcome::Skipped {
                    reason: format!(
                        "The new name is {length} characters long; Windows allows {MAX_NAME}."
                    ),
                }
            } else {
                RenameOutcome::Renamed { name }
            }
        })
        .collect();
    skip_nested(items, &mut outcomes);
    skip_meetings(items, &mut outcomes, outside);
    let count = |is: fn(&RenameOutcome) -> bool| {
        u32::try_from(outcomes.iter().filter(|o| is(o)).count()).unwrap_or(u32::MAX)
    };
    Ok(RenamePlan {
        unchanged: count(|o| matches!(o, RenameOutcome::Unchanged)),
        skipped: count(|o| matches!(o, RenameOutcome::Skipped { .. })),
        outcomes,
    })
}

/// Skips each rename inside a folder this batch renames too (search results can hold
/// both): the folder's new name would move the item's path from under it mid-batch.
fn skip_nested(items: &[RenameItem], outcomes: &mut [RenameOutcome]) {
    let renamed: HashMap<String, String> = items
        .iter()
        .zip(outcomes.iter())
        .filter(|(_, o)| matches!(o, RenameOutcome::Renamed { .. }))
        .map(|(item, _)| (path_key(&item.folder, &item.name), item.name.clone()))
        .collect();
    if renamed.is_empty() {
        return;
    }
    for (item, outcome) in items.iter().zip(outcomes.iter_mut()) {
        if !matches!(outcome, RenameOutcome::Renamed { .. }) {
            continue;
        }
        if let Some(folder) = renamed_above(&item.folder, &renamed) {
            *outcome = RenameOutcome::Skipped {
                reason: format!(
                    "Its folder “{folder}” is renamed in this batch too. Rename it on its own."
                ),
            };
        }
    }
}

/// `folder\name` as a key: Windows compares names ignoring case.
fn path_key(folder: &str, name: &str) -> String {
    format!(r"{}\{name}", folder.trim_end_matches('\\')).to_lowercase()
}

/// The name of the nearest folder at or above `folder` that `renamed` holds, if any.
fn renamed_above<'a>(folder: &str, renamed: &'a HashMap<String, String>) -> Option<&'a str> {
    let mut at = folder.trim_end_matches('\\').to_lowercase();
    loop {
        if let Some(name) = renamed.get(&at) {
            return Some(name);
        }
        match at.rsplit_once('\\') {
            Some((up, _)) if !up.is_empty() => at = up.to_owned(),
            _ => return None,
        }
    }
}

/// Skips each rename whose new name is taken in its folder: by an item that stays, by an
/// earlier item's new name, or by a file outside the batch. A skipped item stays, which
/// can take a name another rename wanted, so this runs until nothing changes.
//
// SIMPLIFICATION: each round passes over every item, and a chain of k skips takes k
// rounds: O(n * k). Upgrade: a work list of the names freed or taken in the last round.
fn skip_meetings(
    items: &[RenameItem],
    outcomes: &mut [RenameOutcome],
    outside: &dyn Fn(&str, &str) -> bool,
) {
    let key = |folder: &str, name: &str| (folder.to_lowercase(), name.to_lowercase());
    loop {
        let staying: HashSet<(String, String)> = items
            .iter()
            .zip(outcomes.iter())
            .filter(|(_, o)| !matches!(o, RenameOutcome::Renamed { .. }))
            .map(|(item, _)| key(&item.folder, &item.name))
            .collect();
        let mut claimed = HashSet::new();
        let mut changed = false;
        for (item, outcome) in items.iter().zip(outcomes.iter_mut()) {
            let RenameOutcome::Renamed { name } = outcome else {
                continue;
            };
            let name = name.clone();
            let wanted = key(&item.folder, &name);
            let reason = if staying.contains(&wanted) || outside(&item.folder, &name) {
                Some(format!("“{name}” is already there."))
            } else if !claimed.insert(wanted) {
                Some("Another item would get this name too.".to_owned())
            } else {
                None
            };
            if let Some(reason) = reason {
                *outcome = RenameOutcome::Skipped { reason };
                changed = true;
            }
        }
        if !changed {
            return;
        }
    }
}

/// As `plan_renames`, with each item's folder read for names already taken; beside the
/// plan, "Couldn't check for clashes: …" when a folder can't be read.
pub fn plan_on_disk(
    items: &[RenameItem],
    rules: &[Rule],
    offset_at: &dyn Fn(i64) -> i32,
) -> Result<(RenamePlan, Option<String>), RuleError> {
    let mut problem = None;
    let mut there: HashMap<String, HashSet<String>> = HashMap::new();
    for item in items {
        let folder = item.folder.to_lowercase();
        if there.contains_key(&folder) {
            continue;
        }
        match names_in(&item.folder) {
            Ok(names) => {
                there.insert(folder, names);
            }
            Err(e) => {
                problem.get_or_insert_with(|| {
                    format!(
                        "Couldn't check for clashes: “{}” {}.",
                        item.folder,
                        unread(&e)
                    )
                });
                there.insert(folder, HashSet::new());
            }
        }
    }
    let batch: HashSet<(String, String)> = items
        .iter()
        .map(|item| (item.folder.to_lowercase(), item.name.to_lowercase()))
        .collect();
    let outside = |folder: &str, name: &str| {
        let (folder, name) = (folder.to_lowercase(), name.to_lowercase());
        there
            .get(&folder)
            .is_some_and(|names| names.contains(&name))
            && !batch.contains(&(folder, name))
    };
    let plan = plan_renames_beside(items, rules, offset_at, &outside)?;
    Ok((plan, problem))
}

/// The names in `folder`, lower-cased; long paths too.
fn names_in(folder: &str) -> io::Result<HashSet<String>> {
    let path = Address::Local(folder.to_owned())
        .verbatim()
        .unwrap_or_else(|| PathBuf::from(folder));
    fs::read_dir(path)?
        .map(|entry| entry.map(|e| e.file_name().to_string_lossy().to_lowercase()))
        .collect()
}

/// Why a folder couldn't be read, after its name.
fn unread(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::NotFound => "isn't there".to_owned(),
        io::ErrorKind::PermissionDenied => "can't be read: Windows refused access".to_owned(),
        _ => format!("can't be read: {e}"),
    }
}

/// A rule ready to run: its expression compiled, its pattern read into parts.
struct Ready {
    find: Option<Regex>,
    parts: Vec<Part>,
}

/// One part of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Part {
    Text(String),
    /// `{1}` to `{9}`, as 0 to 8.
    Group(usize),
    Name,
    Ext,
    /// `.{ext}`: the dot goes too when there's no extension.
    DotExt,
    /// `{n}`, or `{n:3}` padded with zeros to three digits.
    Number(usize),
    /// `{a}`: a, b, …, z, aa.
    Letters,
    /// `%Y` and the other date parts, by their letter.
    Date(char),
}

fn ready(rules: &[Rule]) -> Result<Vec<Ready>, RuleError> {
    rules
        .iter()
        .enumerate()
        .map(|(at, rule)| {
            let refuse = |message: String| RuleError {
                rule: at + 1,
                message,
            };
            let find = match rule.find.as_deref().map(str::trim) {
                Some(text) if !text.is_empty() => Some(Regex::new(text).map_err(|e| {
                    refuse(format!(
                        "the regular expression doesn't read: {}",
                        pattern_problem(&e.to_string())
                    ))
                })?),
                _ => None,
            };
            Ok(Ready {
                find,
                parts: parts_of(&rule.pattern).map_err(refuse)?,
            })
        })
        .collect()
}

/// A pattern as its parts; why it doesn't read, otherwise.
fn parts_of(pattern: &str) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let flush = |text: &mut String, parts: &mut Vec<Part>| {
        if !text.is_empty() {
            parts.push(Part::Text(std::mem::take(text)));
        }
    };
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                let mut token = String::new();
                let mut is_closed = false;
                for t in chars.by_ref() {
                    if t == '}' {
                        is_closed = true;
                        break;
                    }
                    token.push(t);
                }
                if !is_closed {
                    return Err("'{' isn't closed".to_owned());
                }
                let part = match token.as_str() {
                    "name" => Part::Name,
                    "ext" if text.ends_with('.') => {
                        text.pop();
                        Part::DotExt
                    }
                    "ext" => Part::Ext,
                    "n" => Part::Number(0),
                    "a" => Part::Letters,
                    digit if digit.len() == 1 && ("1"..="9").contains(&digit) => {
                        Part::Group(usize::from(digit.as_bytes()[0] - b'1'))
                    }
                    other => match other
                        .strip_prefix("n:")
                        .and_then(|w| w.parse::<usize>().ok())
                    {
                        Some(width @ 1..=20) => Part::Number(width),
                        _ => return Err(format!("'{{{token}}}' is not a part of a name")),
                    },
                };
                flush(&mut text, &mut parts);
                parts.push(part);
            }
            '%' => match chars.next() {
                Some('%') => text.push('%'),
                Some(letter @ ('Y' | 'y' | 'm' | 'd' | 'H' | 'M' | 'S')) => {
                    flush(&mut text, &mut parts);
                    parts.push(Part::Date(letter));
                }
                Some(other) => return Err(format!("'%{other}' is not a part of a date")),
                None => return Err("'%' is not a part of a date".to_owned()),
            },
            other => text.push(other),
        }
    }
    flush(&mut text, &mut parts);
    Ok(parts)
}

/// Why a regular expression doesn't read, in one line ("unclosed group."): the last line
/// of the regex crate's message, without its drawing of the expression.
fn pattern_problem(message: &str) -> String {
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

/// The name the rules make of `item`, the `index`-th of the batch (from 0), its dates read
/// with this PC's offset at its own moment.
fn new_name(
    item: &RenameItem,
    rules: &[Ready],
    index: usize,
    offset_at: &dyn Fn(i64) -> i32,
) -> String {
    let offset_ms = i64::from(offset_at(item.modified_ms)) * 60_000;
    let when = Clock::of(item.modified_ms.saturating_add(offset_ms));
    let mut name = item.name.clone();
    for rule in rules {
        let (stem, ext) = if item.is_dir {
            (name.as_str(), "")
        } else {
            let (stem, ext) = split_extension(&name);
            (stem, ext.trim_start_matches('.'))
        };
        let groups: Vec<&str> = match &rule.find {
            Some(find) => match find.captures(stem) {
                Some(found) => (1..=9)
                    .map(|g| found.get(g).map_or("", |m| m.as_str()))
                    .collect(),
                // A name the expression doesn't match: this rule leaves it.
                None => continue,
            },
            // No expression: `{1}` is all the name.
            None => std::iter::once(stem)
                .chain(std::iter::repeat_n("", 8))
                .collect(),
        };
        let mut next = String::new();
        for part in &rule.parts {
            match part {
                Part::Text(text) => next.push_str(text),
                Part::Group(g) => next.push_str(groups[*g]),
                Part::Name => next.push_str(stem),
                Part::Ext => next.push_str(ext),
                Part::DotExt if ext.is_empty() => {}
                Part::DotExt => {
                    next.push('.');
                    next.push_str(ext);
                }
                Part::Number(width) => next.push_str(&format!("{:0width$}", index + 1)),
                Part::Letters => next.push_str(&letters(index + 1)),
                Part::Date(letter) => next.push_str(&when.part(*letter)),
            }
        }
        name = next;
    }
    name
}

/// 1 is "a", 26 "z", 27 "aa".
fn letters(mut n: usize) -> String {
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(b'a' + u8::try_from(n % 26).unwrap_or(0));
        n /= 26;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// A clock reading: year, month, day, hour, minute, second.
struct Clock(i64, i64, i64, i64, i64, i64);

impl Clock {
    /// The reading at `ms` milliseconds since 1970 (H. Hinnant's civil_from_days).
    fn of(ms: i64) -> Clock {
        let secs = ms.div_euclid(1000);
        let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let day_of_era = z - era * 146_097;
        let year_of_era =
            (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
        let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
        let shifted = (5 * day_of_year + 2) / 153;
        let day = day_of_year - (153 * shifted + 2) / 5 + 1;
        let month = if shifted < 10 {
            shifted + 3
        } else {
            shifted - 9
        };
        let year = year_of_era + era * 400 + i64::from(month <= 2);
        Clock(year, month, day, rest / 3600, rest % 3600 / 60, rest % 60)
    }

    fn part(&self, letter: char) -> String {
        let Clock(year, month, day, hour, minute, second) = *self;
        match letter {
            'Y' => format!("{year:04}"),
            'y' => format!("{:02}", year.rem_euclid(100)),
            'm' => format!("{month:02}"),
            'd' => format!("{day:02}"),
            'H' => format!("{hour:02}"),
            'M' => format!("{minute:02}"),
            _ => format!("{second:02}"),
        }
    }
}

/// How a batch went: what was renamed (from, to), what was passed over, and why it
/// ended early, if it did.
#[derive(Debug)]
pub(crate) struct BatchOutcome {
    pub done: Vec<Moved>,
    pub skipped: u64,
    /// Items that kept their names though nobody said to skip them: each one's name and
    /// why, for the end note.
    pub failed: Vec<(String, String)>,
    /// Items left neither at their new name nor at their old one: where each waits, as a
    /// step undo can take back.
    pub stranded: Vec<Moved>,
    pub ended: Result<(), IpcError>,
}

/// Renames each `(path, new name)`: first every item to a temporary name in its folder,
/// then each to its new name. An item that can't move keeps its name, and a new name
/// taken by then sends its item back to its old one: skipped, never overwritten.
/// `checkpoint(items done, steps done, item)` comes before each step of each item (two an
/// item, so a count of steps moves through the first pass too); an error from it (Stop
/// renaming) puts every item back under its old name, the ones renamed by then included.
//
// SIMPLIFICATION: if Files is killed between the two steps, items keep their temporary
// names ("~files-rename-…"). Upgrade: journal the batch before it starts and finish or
// put back what a start finds.
pub(crate) fn rename_all(
    renames: &[(PathBuf, String)],
    checkpoint: &mut dyn FnMut(u64, u64, &str) -> Result<(), IpcError>,
) -> BatchOutcome {
    let mut parked: Vec<Option<PathBuf>> = vec![None; renames.len()];
    let mut outcome = BatchOutcome {
        done: Vec::new(),
        skipped: 0,
        failed: Vec::new(),
        stranded: Vec::new(),
        ended: Ok(()),
    };
    let nested = nested_in(renames);
    for (at, (path, _)) in renames.iter().enumerate() {
        let label = label_of(path);
        if let Err(e) = checkpoint(0, at as u64, &label) {
            outcome.stranded.extend(put_back(renames, &mut parked));
            outcome.ended = Err(e);
            return outcome;
        }
        // Inside a folder the batch renames too: its path would move from under it.
        if nested[at] {
            outcome.skipped += 1;
            outcome
                .failed
                .push((label, "Its folder is renamed in this batch too.".to_owned()));
            continue;
        }
        let moved = temporary_beside(path, at)
            .and_then(|temp| files_win::move_path(path, &temp).map(|()| temp));
        match moved {
            Ok(temp) => parked[at] = Some(temp),
            // In use, gone or locked: it keeps its name, and the end note says why.
            Err(e) => {
                outcome.skipped += 1;
                let why = why_unmoved(path, &label, e);
                outcome.failed.push((label, why));
            }
        }
    }
    for (at, (path, name)) in renames.iter().enumerate() {
        let Some(temp) = parked[at].clone() else {
            continue;
        };
        let label = label_of(path);
        let done = outcome.done.len() as u64 + outcome.skipped;
        if let Err(e) = checkpoint(done, (renames.len() + at) as u64, &label) {
            // What was renamed goes back first: a parked item's old name may be another's
            // new one by now (a swap), and it would wait as "name (2)" instead.
            match undo_renames(&outcome.done) {
                Ok(()) => outcome.done.clear(),
                Err(problem) => tracing::warn!(
                    "a stopped batch kept {} renames: {problem:?}",
                    outcome.done.len()
                ),
            }
            outcome.stranded.extend(put_back(renames, &mut parked));
            outcome.ended = Err(e);
            return outcome;
        }
        let to = path.with_file_name(name);
        parked[at] = None;
        match files_win::move_path(&temp, &to) {
            Ok(()) => outcome.done.push(Moved {
                from: path.clone(),
                to,
            }),
            Err(e) => {
                outcome.skipped += 1;
                let why = if fs::symlink_metadata(&to).is_ok() {
                    format!("“{name}” turned up there meanwhile.")
                } else {
                    why_unmoved(&temp, &label, e)
                };
                match back_to(path, &temp) {
                    None => outcome.failed.push((label, why)),
                    Some(waits) => outcome.stranded.push(Moved {
                        from: path.clone(),
                        to: waits,
                    }),
                }
            }
        }
    }
    outcome
}

/// For each item, whether it is inside another item of the batch (names compared as
/// Windows compares them, ignoring case).
fn nested_in(renames: &[(PathBuf, String)]) -> Vec<bool> {
    let key = |path: &Path| path.to_string_lossy().to_lowercase();
    let paths: HashSet<String> = renames.iter().map(|(path, _)| key(path)).collect();
    renames
        .iter()
        .map(|(path, _)| path.ancestors().skip(1).any(|up| paths.contains(&key(up))))
        .collect()
}

/// Why `path` couldn't move: the programs holding it when Windows can tell, as a copy
/// names them, else Windows' reason.
fn why_unmoved(path: &Path, label: &str, error: io::Error) -> String {
    if path.is_dir() {
        return explain_folder_refusal(path, label, error).message;
    }
    if let Err(held) = check_free(path, label) {
        return held.message;
    }
    IpcError::from(error).message
}

/// Every item still on a temporary name, back to its old one; those that couldn't go
/// home, with where each waits.
fn put_back(renames: &[(PathBuf, String)], parked: &mut [Option<PathBuf>]) -> Vec<Moved> {
    let mut stranded = Vec::new();
    for ((path, _), temp) in renames.iter().zip(parked.iter_mut()) {
        if let Some(temp) = temp.take()
            && let Some(waits) = back_to(path, &temp)
        {
            stranded.push(Moved {
                from: path.clone(),
                to: waits,
            });
        }
    }
    stranded
}

/// Moves `temp` to `home`, or, when that is taken now, beside it as "name (2)": the item
/// keeps a name of its own either way. Where it waits, when that isn't `home`.
fn back_to(home: &Path, temp: &Path) -> Option<PathBuf> {
    if files_win::move_path(temp, home).is_ok() {
        return None;
    }
    let (Some(folder), Some(name)) = (home.parent(), home.file_name()) else {
        return Some(temp.to_path_buf());
    };
    let is_taken = |n: &str| fs::symlink_metadata(folder.join(n)).is_ok();
    let free = folder.join(keep_both_name(&name.to_string_lossy(), &is_taken));
    match files_win::move_path(temp, &free) {
        Ok(()) => Some(free),
        Err(e) => {
            tracing::warn!("a renamed item stayed at {}: {e}", temp.display());
            Some(temp.to_path_buf())
        }
    }
}

/// The end note for what a batch passed over without being told to, if anything: first
/// what waits under another name, then what kept its name and why.
pub(crate) fn batch_note(failed: &[(String, String)], stranded: &[Moved]) -> Option<String> {
    let waits = match stranded {
        [] => None,
        [one] => Some(format!(
            "“{}” waits as “{}”, as its own name was taken. Undo rename puts it back once the name is free.",
            label_of(&one.from),
            label_of(&one.to)
        )),
        [first, ..] => Some(format!(
            "{} items wait under other names, such as “{}” as “{}”, as their own names were taken. Undo rename puts them back once the names are free.",
            stranded.len(),
            label_of(&first.from),
            label_of(&first.to)
        )),
    };
    let kept = match failed {
        [] => None,
        [(label, why)] => Some(format!("“{label}” kept its name. {why}")),
        [(label, why), ..] => Some(format!(
            "{} items kept their names, such as “{label}”. {why}",
            failed.len()
        )),
    };
    match (waits, kept) {
        (None, None) => None,
        (Some(one), None) | (None, Some(one)) => Some(one),
        (Some(waits), Some(kept)) => Some(format!("{waits} {kept}")),
    }
}

/// A name no file has in `path`'s folder, for the item to wait under.
fn temporary_beside(path: &Path, at: usize) -> io::Result<PathBuf> {
    let folder = path
        .parent()
        .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    let pid = std::process::id();
    (0..TEMPORARY_TRIES)
        .map(|attempt| folder.join(format!("~files-rename-{pid}-{at}-{attempt}.tmp")))
        .find(|candidate| fs::symlink_metadata(candidate).is_err())
        .ok_or_else(|| io::Error::from(io::ErrorKind::AlreadyExists))
}

fn label_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// Undoes a batch: every item back to its old name, through temporary names as well, so a
/// swap swaps back. Every item is checked first: each new name still there, each old one
/// free or another item's new name.
pub(crate) fn undo_renames(renamed: &[Moved]) -> Result<(), IpcError> {
    let key = |path: &Path| path.to_string_lossy().to_lowercase();
    let moving: HashSet<String> = renamed.iter().map(|m| key(&m.to)).collect();
    for m in renamed {
        if fs::symlink_metadata(&m.to).is_err() {
            return Err(not_there(&m.to));
        }
        if fs::symlink_metadata(&m.from).is_ok() && !moving.contains(&key(&m.from)) {
            return Err(taken(&m.from));
        }
    }
    let mut parked: Vec<(&Moved, PathBuf)> = Vec::new();
    for (at, m) in renamed.iter().enumerate() {
        let moved = temporary_beside(&m.to, at)
            .and_then(|temp| files_win::move_path(&m.to, &temp).map(|()| temp));
        match moved {
            Ok(temp) => parked.push((m, temp)),
            Err(e) => {
                // Nothing undone yet: every parked item goes back where it was.
                for (m, temp) in &parked {
                    if let Some(waits) = back_to(&m.to, temp) {
                        tracing::warn!("a renamed item waits at {}", waits.display());
                    }
                }
                return Err(e.into());
            }
        }
    }
    for (m, temp) in &parked {
        if let Some(waits) = back_to(&m.from, temp) {
            tracing::warn!("an undone rename waits at {}", waits.display());
        }
    }
    Ok(())
}

/// The batch as a job: Stop renaming cancels it; one undo step reverses all it did.
pub struct BatchRenameJob {
    renames: Vec<(PathBuf, String)>,
    journal: Option<Arc<Journal>>,
}

impl BatchRenameJob {
    pub fn new(renames: Vec<(PathBuf, String)>) -> BatchRenameJob {
        BatchRenameJob {
            // In `\\?\` form, so names such as `nul` or `a.` are the ones renamed (B-19).
            renames: renames
                .into_iter()
                .map(|(path, name)| (files_win::verbatim(&path), name))
                .collect(),
            journal: None,
        }
    }

    /// Records the finished batch, and how to undo it, in `journal`.
    pub fn journal(mut self, journal: Arc<Journal>) -> BatchRenameJob {
        self.journal = Some(journal);
        self
    }
}

impl JobWork for BatchRenameJob {
    fn run(&mut self, ctx: &mut JobCtx) -> Result<JobSummary, IpcError> {
        let started_ms = now_ms();
        let total = self.renames.len();
        ctx.set_totals(total as u64, 2 * total as u64);
        ctx.list(self.renames.iter().map(|(path, _)| label_of(path)), total);
        ctx.set_state(JobState::Running);
        // Each item a program holds is asked about first, while nothing is parked yet:
        // Retry, Wait or Skip, as for any job's failed step.
        let mut for_all = ForAll::new();
        let mut renames = Vec::with_capacity(total);
        let mut passed: u64 = 0;
        for (path, name) in &self.renames {
            let label = label_of(path);
            ctx.progress(0, 0, Some(&label));
            match attempt(&mut for_all, ctx, &label, |_| check_free(path, &label))? {
                Some(()) => renames.push((path.clone(), name.clone())),
                None => passed += 1,
            }
        }
        // A rename moves no bytes, so the byte counters carry its steps (two an item):
        // the card's percentage follows them through both passes, and its count stays
        // the items renamed so far.
        ctx.set_totals(total as u64, 2 * renames.len() as u64);
        // Stop renaming cancels; a pause doesn't hold the batch, as its items would wait
        // under temporary names until Go on, or for good if Files quit meanwhile.
        let BatchOutcome {
            done,
            skipped,
            failed,
            stranded,
            ended,
        } = rename_all(&renames, &mut |done, steps, current| {
            ctx.progress(done + passed, steps, Some(current));
            if ctx.is_cancelled() {
                Err(cancelled_error())
            } else {
                Ok(())
            }
        });
        if let Some(note) = batch_note(&failed, &stranded) {
            ctx.note(IpcError::new(ErrorCode::InUse, note));
        }
        let summary = JobSummary {
            items_done: done.len() as u64,
            items_skipped: skipped + passed,
            bytes_done: 0,
        };
        let result = ended.map(|()| summary.clone());
        if let Some(journal) = &self.journal {
            // What waits under another name is undone with the rest: it goes home.
            let mut undoable = done;
            undoable.extend(stranded);
            self.record(journal, undoable, &summary, &result, started_ms);
        }
        result
    }

    fn disks(&self) -> Vec<DiskId> {
        let mut folders: Vec<&Path> = self
            .renames
            .iter()
            .filter_map(|(path, _)| path.parent())
            .collect();
        folders.sort();
        folders.dedup();
        folders
            .into_iter()
            .map(|f| DiskId(files_win::disk_of(f).unwrap_or_else(|| f.display().to_string())))
            .collect()
    }
}

impl BatchRenameJob {
    /// Writes the finished batch to the journal, with one step undoing all it renamed, a
    /// stopped batch's part included.
    fn record(
        &self,
        journal: &Journal,
        done: Vec<Moved>,
        summary: &JobSummary,
        result: &Result<JobSummary, IpcError>,
        started_ms: i64,
    ) {
        let steps = if done.is_empty() {
            Vec::new()
        } else {
            vec![UndoStep::Renames { renamed: done }]
        };
        let paths: Vec<PathBuf> = self.renames.iter().map(|(path, _)| path.clone()).collect();
        let op = OpRecord {
            kind: "rename".to_owned(),
            state: state_of(result).to_owned(),
            started_ms,
            finished_ms: now_ms(),
            items: self.renames.len() as u64,
            done: summary.items_done,
            skipped: summary.items_skipped,
            failed: failure_of(result),
            summary: summary_of(&paths),
        };
        if let Err(e) = journal.record(&op, &steps) {
            tracing::warn!(
                "the undo journal missed a batch rename: {}",
                e.detail.unwrap_or(e.message)
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use files_core::ErrorCode;

    use super::*;
    use crate::undo::{UndoStep, undo};

    fn item(name: &str) -> RenameItem {
        RenameItem {
            folder: r"C:\x".to_owned(),
            name: name.to_owned(),
            is_dir: false,
            modified_ms: 0,
        }
    }

    fn rule(find: Option<&str>, pattern: &str) -> Rule {
        Rule {
            find: find.map(str::to_owned),
            pattern: pattern.to_owned(),
        }
    }

    /// UTC all year: no offset at any moment.
    fn utc(_: i64) -> i32 {
        0
    }

    /// Each outcome as the new name, "=" for unchanged, or "skipped: reason".
    fn shown(plan: &RenamePlan) -> Vec<String> {
        plan.outcomes
            .iter()
            .map(|o| match o {
                RenameOutcome::Unchanged => "=".to_owned(),
                RenameOutcome::Renamed { name } => name.clone(),
                RenameOutcome::Skipped { reason } => format!("skipped: {reason}"),
            })
            .collect()
    }

    fn rename(name: &str, rules: &[Rule]) -> String {
        shown(&plan_renames(&[item(name)], rules, &utc).unwrap()).remove(0)
    }

    #[test]
    fn a_new_name_over_255_characters_is_skipped_in_the_preview() {
        // Windows takes at most 255 UTF-16 units in a name; the job would skip it later.
        let long = "x".repeat(251);
        assert_eq!(
            rename("a.txt", &[rule(None, &format!("{long}{{name}}.{{ext}}"))]),
            "skipped: The new name is 256 characters long; Windows allows 255."
        );
        let fits = format!("{}.txt", "y".repeat(251));
        assert_eq!(rename("a.txt", &[rule(None, &fits)]), fits);
    }

    #[test]
    fn default_rule_splits_into_two_parts() {
        assert_eq!(rename("foo_bar.txt", &[Rule::default()]), "foo - bar.txt");
        assert_eq!(rename("a-b c.md", &[Rule::default()]), "a - b c.md");
        // A name the expression doesn't match stays as it is.
        let plan = plan_renames(&[item("single.txt")], &[Rule::default()], &utc).unwrap();
        assert_eq!(shown(&plan), ["="]);
        assert_eq!((plan.unchanged, plan.skipped), (1, 0));
        // A folder's name has no extension, and "." before an empty {ext} goes with it.
        let folder = RenameItem {
            is_dir: true,
            ..item("my_photos.2026")
        };
        assert_eq!(
            shown(&plan_renames(&[folder], &[Rule::default()], &utc).unwrap()),
            ["my - photos.2026"]
        );
        assert_eq!(rename("notes_draft", &[Rule::default()]), "notes - draft");
    }

    #[test]
    fn numbers_and_letters() {
        let items = [item("a.txt"), item("b.txt")];
        let numbered = plan_renames(&items, &[rule(None, "{n:3} {name}.{ext}")], &utc).unwrap();
        assert_eq!(shown(&numbered), ["001 a.txt", "002 b.txt"]);
        assert_eq!(
            rename("a.txt", &[rule(None, "{n}-{name}.{ext}")]),
            "1-a.txt"
        );
        let many: Vec<RenameItem> = (0..27).map(|i| item(&format!("f{i}.txt"))).collect();
        let lettered = shown(&plan_renames(&many, &[rule(None, "{a}.{ext}")], &utc).unwrap());
        assert_eq!(
            [&lettered[0], &lettered[1], &lettered[25], &lettered[26]],
            ["a.txt", "b.txt", "z.txt", "aa.txt"]
        );
        // The rules apply in turn, each to the last one's name.
        assert_eq!(
            rename(
                "foo_bar.txt",
                &[Rule::default(), rule(None, "{n} {name}.{ext}")]
            ),
            "1 foo - bar.txt"
        );
    }

    #[test]
    fn date_tokens_use_modified_time() {
        // 1 June 2026, 10:30:05 UTC.
        let dated = RenameItem {
            modified_ms: 1_780_309_805_000,
            ..item("x.txt")
        };
        let plan = |pattern: &str, offset: i32| {
            shown(
                &plan_renames(
                    std::slice::from_ref(&dated),
                    &[rule(None, pattern)],
                    &move |_| offset,
                )
                .unwrap(),
            )
            .remove(0)
        };
        assert_eq!(plan("%Y-%m-%d {name}.{ext}", 0), "2026-06-01 x.txt");
        assert_eq!(plan("%y%m%d-%H%M%S.{ext}", 0), "260601-103005.txt");
        // This PC's clock: UTC+8 is 18:30 there.
        assert_eq!(plan("%H%M.{ext}", 480), "1830.txt");
        assert_eq!(plan("100%% {name}.{ext}", 0), "100% x.txt");
    }

    #[test]
    fn date_tokens_use_each_files_own_offset() {
        // A zone with summer time: UTC+0 in winter, UTC+1 from April to October. Each
        // file's date is read with its own moment's offset, as the Modified column is.
        let winter = RenameItem {
            modified_ms: 1_767_268_800_000, // 1 January 2026, 12:00 UTC
            ..item("winter.txt")
        };
        let summer = RenameItem {
            modified_ms: 1_782_907_200_000, // 1 July 2026, 12:00 UTC
            ..item("summer.txt")
        };
        let summer_time = |ms: i64| {
            // 1 April to 1 November 2026, UTC.
            if (1_775_001_600_000..1_793_491_200_000).contains(&ms) {
                60
            } else {
                0
            }
        };
        let plan = plan_renames(
            &[winter, summer],
            &[rule(None, "%H {name}.{ext}")],
            &summer_time,
        )
        .unwrap();
        assert_eq!(shown(&plan), ["12 winter.txt", "13 summer.txt"]);
    }

    #[test]
    fn bad_date_token_names_the_rule() {
        let items = [item("foo_bar.txt")];
        let refused = |rules: &[Rule]| plan_renames(&items, rules, &utc).unwrap_err().to_string();
        assert_eq!(
            refused(&[Rule::default(), rule(None, "%x")]),
            "Rule 2: '%x' is not a part of a date"
        );
        assert_eq!(
            refused(&[rule(None, "{foo}.{ext}")]),
            "Rule 1: '{foo}' is not a part of a name"
        );
        assert_eq!(refused(&[rule(None, "{name")]), "Rule 1: '{' isn't closed");
        assert_eq!(
            refused(&[rule(Some("(open"), "{1}")]),
            "Rule 1: the regular expression doesn't read: unclosed group."
        );
        // Caught even with nothing to rename.
        assert!(plan_renames(&[], &[rule(None, "%q")], &utc).is_err());
    }

    #[test]
    fn names_that_meet_are_skipped_not_lost() {
        // Two items to one name: the first takes it.
        let plan = plan_renames(
            &[item("a.txt"), item("b.txt")],
            &[rule(None, "c.{ext}")],
            &utc,
        )
        .unwrap();
        assert_eq!(
            shown(&plan),
            ["c.txt", "skipped: Another item would get this name too."]
        );
        // A rename onto an item that stays as it is.
        let plan = plan_renames(
            &[item("x_y.txt"), item("x - y.txt")],
            &[Rule::default()],
            &utc,
        )
        .unwrap();
        assert_eq!(
            shown(&plan),
            ["skipped: “x - y.txt” is already there.", "="]
        );
        assert_eq!((plan.unchanged, plan.skipped), (1, 1));
        // A swap is fine: both names move.
        let swap = plan_renames(
            &[item("2.txt"), item("1.txt")],
            &[rule(None, "{n}.{ext}")],
            &utc,
        )
        .unwrap();
        assert_eq!(shown(&swap), ["1.txt", "2.txt"]);
        // Rule 2 turns a's new "b" back to "a", so a stays, and b can't have "a.txt".
        let chained = plan_renames(
            &[item("a.txt"), item("b.txt")],
            &[rule(Some("^a$"), "b.{ext}"), rule(Some("^b$"), "a.{ext}")],
            &utc,
        )
        .unwrap();
        assert_eq!(shown(&chained), ["=", "skipped: “a.txt” is already there."]);
        // In other folders, the same name meets nothing.
        let elsewhere = RenameItem {
            folder: r"C:\y".to_owned(),
            ..item("b.txt")
        };
        let plan =
            plan_renames(&[item("a.txt"), elsewhere], &[rule(None, "c.{ext}")], &utc).unwrap();
        assert_eq!(shown(&plan), ["c.txt", "c.txt"]);
    }

    #[test]
    fn an_item_inside_a_folder_renamed_with_it_waits() {
        // Search results can hold a folder and items inside it. Renamed together, the
        // folder would move the items' paths from under them, so the ones inside wait for
        // a batch of their own, whichever comes first; a sibling folder's item doesn't.
        let folder = RenameItem {
            folder: r"C:\t".to_owned(),
            is_dir: true,
            ..item("z_old")
        };
        let inside = RenameItem {
            folder: r"C:\t\z_old".to_owned(),
            ..item("a_2023.txt")
        };
        let deeper = RenameItem {
            folder: r"C:\t\Z_OLD\sub".to_owned(),
            ..item("b_1.txt")
        };
        let beside = RenameItem {
            folder: r"C:\t\z_older".to_owned(),
            ..item("c_2.txt")
        };
        let why = "skipped: Its folder “z_old” is renamed in this batch too. Rename it on its own.";
        let plan =
            |items: &[RenameItem]| shown(&plan_renames(items, &[Rule::default()], &utc).unwrap());
        assert_eq!(
            plan(&[
                inside.clone(),
                folder.clone(),
                deeper.clone(),
                beside.clone()
            ]),
            [why, "z - old", why, "c - 2.txt"]
        );
        assert_eq!(
            plan(&[folder.clone(), deeper.clone(), inside.clone()]),
            ["z - old", why, why]
        );
        // A folder that stays as it is moves nothing: what is inside renames.
        let staying = RenameItem {
            folder: r"C:\t".to_owned(),
            is_dir: true,
            ..item("plain")
        };
        let in_staying = RenameItem {
            folder: r"C:\t\plain".to_owned(),
            ..item("d_4.txt")
        };
        assert_eq!(plan(&[staying, in_staying]), ["=", "d - 4.txt"]);
    }

    #[test]
    fn forbidden_result_names_are_skipped() {
        assert_eq!(
            rename("x.txt", &[rule(None, "con.{ext}")]),
            "skipped: Windows keeps “con.txt” as a device name."
        );
        assert_eq!(
            rename("x.txt", &[rule(None, "a?.{ext}")]),
            "skipped: “a?.txt” holds “?”, which Windows doesn't allow in a name."
        );
        assert_eq!(
            rename("x.txt", &[rule(None, "")]),
            "skipped: A name can't be empty."
        );
    }

    fn names_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn go_on(_: u64, _: u64, _: &str) -> Result<(), IpcError> {
        Ok(())
    }

    #[test]
    fn swapping_names_is_safe() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a.txt"), d.path().join("b.txt"));
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let outcome = rename_all(
            &[
                (a.clone(), "b.txt".to_owned()),
                (b.clone(), "a.txt".to_owned()),
            ],
            &mut go_on,
        );
        assert!(outcome.ended.is_ok());
        assert_eq!((outcome.done.len(), outcome.skipped), (2, 0));
        assert_eq!(fs::read_to_string(&a).unwrap(), "B");
        assert_eq!(fs::read_to_string(&b).unwrap(), "A");
        // No temporary name is left behind.
        assert_eq!(names_in(d.path()), ["a.txt", "b.txt"]);
        // Undone as one step, the swap swaps back.
        let step = UndoStep::Renames {
            renamed: outcome.done,
        };
        undo(&step).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(names_in(d.path()), ["a.txt", "b.txt"]);
    }

    #[test]
    fn clash_with_existing_file_is_skipped_not_overwritten() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a.txt"), d.path().join("b.txt"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let only_a = RenameItem {
            folder: d.path().display().to_string(),
            ..item("a.txt")
        };
        let (plan, problem) = plan_on_disk(&[only_a], &[rule(None, "b.{ext}")], &utc).unwrap();
        assert_eq!(problem, None);
        assert_eq!(shown(&plan), ["skipped: “b.txt” is already there."]);
        // Taken by the time the job gets there: still skipped, nothing overwritten.
        let outcome = rename_all(&[(a.clone(), "b.txt".to_owned())], &mut go_on);
        assert!(outcome.ended.is_ok());
        assert_eq!((outcome.done.len(), outcome.skipped), (0, 1));
        assert_eq!(fs::read_to_string(&a).unwrap(), "a");
        assert_eq!(fs::read_to_string(&b).unwrap(), "b");
        assert_eq!(names_in(d.path()), ["a.txt", "b.txt"]);
        // A folder that can't be read says so, and the plan still comes.
        let gone = RenameItem {
            folder: d.path().join("gone").display().to_string(),
            ..item("a.txt")
        };
        let (plan, problem) = plan_on_disk(&[gone], &[rule(None, "c.{ext}")], &utc).unwrap();
        assert_eq!(shown(&plan), ["c.txt"]);
        assert!(problem.unwrap().starts_with("Couldn't check for clashes: "));
    }

    #[test]
    fn stopping_puts_every_name_back() {
        let d = tempfile::tempdir().unwrap();
        let (a, b) = (d.path().join("a.txt"), d.path().join("b.txt"));
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        // Checkpoints: a, b to temporary names, then a, b to new names; stop at the last:
        // a, renamed by then, goes back too.
        let mut seen = 0;
        let mut stop_at_four = |_: u64, _: u64, _: &str| {
            seen += 1;
            if seen == 4 {
                Err(IpcError::new(ErrorCode::Cancelled, "Cancelled."))
            } else {
                Ok(())
            }
        };
        let outcome = rename_all(
            &[
                (a.clone(), "x.txt".to_owned()),
                (b.clone(), "y.txt".to_owned()),
            ],
            &mut stop_at_four,
        );
        assert_eq!(outcome.ended.unwrap_err().code, ErrorCode::Cancelled);
        // A stopped batch changes nothing: both are back under their own names.
        assert_eq!(outcome.done, []);
        assert_eq!(names_in(d.path()), ["a.txt", "b.txt"]);
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
    }

    #[test]
    fn an_item_inside_a_renamed_folder_is_left_out_on_disk() {
        // A batch holding a folder and an item inside it (the planner skips that; a batch
        // made otherwise mustn't strand the item in the moved folder), in either order.
        for inner_first in [true, false] {
            let d = tempfile::tempdir().unwrap();
            let folder = d.path().join("z_old");
            fs::create_dir(&folder).unwrap();
            let inner = folder.join("a_2023.txt");
            fs::write(&inner, "inner").unwrap();
            let mut renames = vec![
                (inner.clone(), "a - 2023.txt".to_owned()),
                (folder.clone(), "z - old".to_owned()),
            ];
            if !inner_first {
                renames.reverse();
            }
            let outcome = rename_all(&renames, &mut go_on);
            assert!(outcome.ended.is_ok());
            assert_eq!(
                outcome.done,
                [Moved {
                    from: folder.clone(),
                    to: d.path().join("z - old")
                }],
                "inner first: {inner_first}"
            );
            assert_eq!(names_in(&d.path().join("z - old")), ["a_2023.txt"]);
            assert_eq!(outcome.skipped, 1);
            assert_eq!(
                outcome.failed,
                [(
                    "a_2023.txt".to_owned(),
                    "Its folder is renamed in this batch too.".to_owned()
                )]
            );
            assert_eq!(outcome.stranded, []);
        }
    }

    #[test]
    fn an_item_that_cant_go_home_is_named_where_it_waits() {
        // Between the passes another program takes both the new name and the old one: the
        // item can have neither, so it waits as "a (2).txt", and the batch says where.
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("a.txt");
        fs::write(&a, "A").unwrap();
        let outcome = rename_all(&[(a.clone(), "b.txt".to_owned())], &mut |_, steps, _| {
            if steps == 1 {
                fs::write(d.path().join("b.txt"), "new taken").unwrap();
                fs::write(d.path().join("a.txt"), "old taken").unwrap();
            }
            Ok(())
        });
        assert!(outcome.ended.is_ok());
        assert_eq!(outcome.done, []);
        let waits = d.path().join("a (2).txt");
        assert_eq!(
            outcome.stranded,
            [Moved {
                from: a.clone(),
                to: waits.clone()
            }]
        );
        assert_eq!(fs::read_to_string(&waits).unwrap(), "A");
        // Once its name is free, undoing that step puts it home.
        fs::remove_file(&a).unwrap();
        undo_renames(&outcome.stranded).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
    }

    #[test]
    fn a_batch_names_what_it_passed_over() {
        assert_eq!(batch_note(&[], &[]), None);
        let held = "“a.txt” is open in Excel (PID 4120).".to_owned();
        let one = [("a.txt".to_owned(), held.clone())];
        assert_eq!(
            batch_note(&one, &[]).unwrap(),
            "“a.txt” kept its name. “a.txt” is open in Excel (PID 4120)."
        );
        let three = [
            ("a.txt".to_owned(), held),
            ("b.txt".to_owned(), "Windows refused access.".to_owned()),
            ("c.txt".to_owned(), "Windows refused access.".to_owned()),
        ];
        assert_eq!(
            batch_note(&three, &[]).unwrap(),
            "3 items kept their names, such as “a.txt”. “a.txt” is open in Excel (PID 4120)."
        );
        let waits = [Moved {
            from: PathBuf::from(r"C:\x\a.txt"),
            to: PathBuf::from(r"C:\x\a (2).txt"),
        }];
        assert_eq!(
            batch_note(&[], &waits).unwrap(),
            "“a.txt” waits as “a (2).txt”, as its own name was taken. Undo rename puts it back once the name is free."
        );
        assert_eq!(
            batch_note(&one[..], &waits).unwrap(),
            "“a.txt” waits as “a (2).txt”, as its own name was taken. Undo rename puts it back once the name is free. “a.txt” kept its name. “a.txt” is open in Excel (PID 4120)."
        );
    }

    #[test]
    fn progress_moves_through_both_passes() {
        // Each item takes two steps, away to a temporary name and then to its new one: the
        // steps rise through the first pass too, while the items count only the renamed.
        let d = tempfile::tempdir().unwrap();
        let renames: Vec<(PathBuf, String)> = ["a.txt", "b.txt", "c.txt"]
            .iter()
            .map(|n| {
                let path = d.path().join(n);
                fs::write(&path, n).unwrap();
                (path, format!("new-{n}"))
            })
            .collect();
        let mut seen = Vec::new();
        let outcome = rename_all(&renames, &mut |items, steps, _: &str| {
            seen.push((items, steps));
            Ok(())
        });
        assert!(outcome.ended.is_ok());
        assert_eq!(seen, [(0, 0), (0, 1), (0, 2), (0, 3), (1, 4), (2, 5)]);
    }
}

use std::ffi::OsString;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, Item, Key};

/// Something wrong with a settings file, located for the person who has to fix it.
/// `line` and `column` are 1-based; both are 0 when the problem has no position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct SettingsProblem {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub message: String,
}

impl SettingsProblem {
    fn at(path: &Path, text: &str, span: Option<Range<usize>>, message: &str) -> Self {
        let (line, column) = span.map_or((0, 0), |s| line_column(text, s.start));
        Self {
            file: path.display().to_string(),
            line,
            column,
            message: message.trim().replace('\n', "; "),
        }
    }

    pub(crate) fn whole_file(path: &Path, message: impl Into<String>) -> Self {
        Self {
            file: path.display().to_string(),
            line: 0,
            column: 0,
            message: message.into(),
        }
    }
}

impl fmt::Display for SettingsProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.line == 0 {
            write!(f, "{}: {}", self.file, self.message)
        } else {
            write!(
                f,
                "{}:{}:{}: {}",
                self.file, self.line, self.column, self.message
            )
        }
    }
}

impl std::error::Error for SettingsProblem {}

/// Why `TomlStore::edit` wrote nothing.
#[derive(Debug)]
pub enum EditError {
    /// The file as it is, or the edit, doesn't make valid settings.
    Problem(SettingsProblem),
    /// Windows refused to read or write the file. The error keeps its kind and code, so
    /// the UI can say "in use" or offer "Retry as admin".
    Io { path: PathBuf, error: io::Error },
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Problem(problem) => problem.fmt(f),
            Self::Io { path, error } => write!(f, "{}: couldn't save: {error}", path.display()),
        }
    }
}

impl std::error::Error for EditError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Problem(problem) => Some(problem),
            Self::Io { error, .. } => Some(error),
        }
    }
}

impl From<SettingsProblem> for EditError {
    fn from(problem: SettingsProblem) -> Self {
        Self::Problem(problem)
    }
}

/// One TOML file, parsed so that edits keep the person's comments, blank lines
/// and key order (DESIGN 8.2, B-5).
#[derive(Debug)]
pub struct TomlStore {
    path: PathBuf,
    doc: DocumentMut,
}

impl TomlStore {
    /// A missing file opens as an empty document.
    pub fn open(path: &Path) -> Result<TomlStore, SettingsProblem> {
        let text = read_text(path)?.unwrap_or_default();
        Self::parse(path, &text)
    }

    /// Parses text that was read from `path`; used by `Settings`, which reads first
    /// so it can tell whether the file changed.
    pub(crate) fn parse(path: &Path, text: &str) -> Result<TomlStore, SettingsProblem> {
        let doc = text.parse::<DocumentMut>().map_err(|e| {
            let found = e.span().and_then(|s| text.get(s)).unwrap_or("");
            let message = plain_syntax_message(e.message(), found);
            SettingsProblem::at(path, text, e.span(), &message)
        })?;
        Ok(TomlStore {
            path: path.to_owned(),
            doc,
        })
    }

    pub fn typed<T: serde::de::DeserializeOwned>(&self) -> Result<T, SettingsProblem> {
        self.typed_with_notes().map(|(value, _)| value)
    }

    /// Types the document and notes every key the type doesn't know, with its line and
    /// column. Such keys stay in the file and are applied nowhere; a note never blocks
    /// anything, because a newer Files may know the key (DESIGN 8.2, B-5).
    pub fn typed_with_notes<T: serde::de::DeserializeOwned>(
        &self,
    ) -> Result<(T, Vec<SettingsProblem>), SettingsProblem> {
        let text = self.text();
        let problem =
            |e: toml::de::Error| SettingsProblem::at(&self.path, &text, e.span(), e.message());
        let deserializer = toml::de::Deserializer::parse(&text).map_err(&problem)?;
        let mut unknown: Vec<Vec<String>> = Vec::new();
        let value = serde_ignored::deserialize(deserializer, |path| {
            let mut keys = Vec::new();
            key_path(&path, &mut keys);
            unknown.push(keys);
        })
        .map_err(&problem)?;
        let notes = unknown
            .iter()
            .map(|keys| {
                let at = key_offset(&text, keys);
                let message = format!(
                    "\"{}\" isn't a setting Files knows; it stays in the file but does nothing",
                    keys.join(".")
                );
                SettingsProblem::at(&self.path, &text, at.map(|o| o..o), &message)
            })
            .collect();
        Ok((value, notes))
    }

    /// Sets `dotted_key` (TOML key syntax, so `keys."ops.copy"` works), creating
    /// tables on the way. An existing value keeps its spacing and trailing comment.
    /// The document itself, for an edit `set` can't make (one table of a list).
    pub(crate) fn doc_mut(&mut self) -> &mut toml_edit::DocumentMut {
        &mut self.doc
    }

    /// A problem with this file, in its words.
    pub(crate) fn problem_here(&self, why: String) -> SettingsProblem {
        self.problem(why)
    }

    /// Puts `line`, a comment, first in the file.
    pub(crate) fn put_first(&mut self, line: &str) -> Result<(), SettingsProblem> {
        let text = format!("{line}\n{}", self.text());
        self.doc = text
            .parse::<DocumentMut>()
            .map_err(|e| self.problem(e.message().trim().to_owned()))?;
        Ok(())
    }

    pub fn set(&mut self, dotted_key: &str, value: Item) -> Result<(), SettingsProblem> {
        let parts = self.parse_key(dotted_key)?;
        let Some((last, parents)) = parts.split_last() else {
            return Err(self.problem(format!("`{dotted_key}` is not a setting name")));
        };
        let mut table = self.doc.as_table_mut() as &mut dyn toml_edit::TableLike;
        for part in parents {
            let item = table.entry(part.get()).or_insert(toml_edit::table());
            table = match item.as_table_like_mut() {
                Some(t) => t,
                None => {
                    return Err(SettingsProblem::whole_file(
                        &self.path,
                        format!(
                            "`{}` is a value, not a table, so `{dotted_key}` can't be set",
                            part.get()
                        ),
                    ));
                }
            };
        }
        match table.get_mut(last.get()) {
            Some(existing) => {
                let mut value = value;
                if let (Some(old), Some(new)) = (existing.as_value(), value.as_value_mut()) {
                    *new.decor_mut() = old.decor().clone();
                }
                *existing = value;
            }
            None => {
                table.insert(last.get(), value);
            }
        }
        Ok(())
    }

    /// Whether the document has `key` at its top level.
    pub(crate) fn contains(&self, key: &str) -> bool {
        self.doc.contains_key(key)
    }

    pub fn remove(&mut self, dotted_key: &str) {
        let Ok(parts) = Key::parse(dotted_key) else {
            return;
        };
        let Some((last, parents)) = parts.split_last() else {
            return;
        };
        let mut table = self.doc.as_table_mut() as &mut dyn toml_edit::TableLike;
        for part in parents {
            match table.get_mut(part.get()).and_then(Item::as_table_like_mut) {
                Some(t) => table = t,
                None => return,
            }
        }
        table.remove(last.get());
    }

    /// Reads the file as it is now, lets `change` edit it, and saves, all under the
    /// exclusive lock, so a second process editing at the same moment edits this
    /// result instead of overwriting it. Returns what `change` returned and the saved
    /// text; nothing is written when reading or `change` fails.
    pub fn edit<T>(
        path: &Path,
        change: impl FnOnce(&mut TomlStore) -> Result<T, SettingsProblem>,
    ) -> Result<(T, String), EditError> {
        Self::edit_with(path, false, change)
    }

    /// Like `edit`, but a file that doesn't parse starts again from empty, its text kept
    /// as `<file>.broken`, which later saves don't touch (`<file>.bak` lasts one save).
    /// Only for files Files writes itself (`state.toml`), never for your preferences.
    pub(crate) fn edit_or_reset<T>(
        path: &Path,
        change: impl FnOnce(&mut TomlStore) -> Result<T, SettingsProblem>,
    ) -> Result<(T, String), EditError> {
        Self::edit_with(path, true, change)
    }

    fn edit_with<T>(
        path: &Path,
        reset_broken: bool,
        change: impl FnOnce(&mut TomlStore) -> Result<T, SettingsProblem>,
    ) -> Result<(T, String), EditError> {
        let io = |error: io::Error| EditError::Io {
            path: path.to_owned(),
            error,
        };
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(io)?;
        }
        let mut lock = fd_lock::RwLock::new(open_lock_file(path).map_err(io)?);
        let _guard = lock.write().map_err(io)?;
        recover_locked(path).map_err(io)?;
        let parsed = match read_bytes(path).map_err(io)? {
            Some(bytes) => decode(path, bytes).and_then(|text| Self::parse(path, &text)),
            None => Self::parse(path, ""),
        };
        let mut store = match parsed {
            Ok(store) => store,
            Err(_) if reset_broken => {
                // Nothing of the old text is thrown away until a copy is safe on disk.
                if let Some(bytes) = read_bytes(path).map_err(io)? {
                    write_synced(&sibling(path, ".broken"), &bytes).map_err(io)?;
                }
                Self::parse(path, "")?
            }
            Err(problem) => return Err(problem.into()),
        };
        let value = change(&mut store)?;
        store.write_locked().map_err(io)?;
        Ok((value, store.text()))
    }

    /// Writes the file safely: lock `<file>.lock`, write `<file>.tmp`, flush, then
    /// replace the file, keeping the previous one as `<file>.bak` (DESIGN 8.1).
    /// Creates the folder when it doesn't exist yet.
    pub fn save(&mut self) -> io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut lock = fd_lock::RwLock::new(open_lock_file(&self.path)?);
        let _guard = lock.write()?;
        self.write_locked()
    }

    /// The write itself; the caller holds the exclusive lock.
    fn write_locked(&self) -> io::Result<()> {
        let tmp = sibling(&self.path, ".tmp");
        if let Err(e) = write_synced(&tmp, self.text().as_bytes()) {
            // A half-written temp file must not look like an interrupted replace later.
            let _ = fs::remove_file(&tmp);
            return Err(e);
        }
        files_win::replace_file(&tmp, &self.path, &sibling(&self.path, ".bak"))
    }

    pub fn text(&self) -> String {
        self.doc.to_string()
    }

    fn parse_key(&self, dotted_key: &str) -> Result<Vec<Key>, SettingsProblem> {
        Key::parse(dotted_key).map_err(|e| {
            self.problem(format!(
                "`{dotted_key}` is not a setting name: {}",
                e.message().trim()
            ))
        })
    }

    fn problem(&self, message: String) -> SettingsProblem {
        SettingsProblem::whole_file(&self.path, message)
    }
}

/// toml_edit's messages for the usual hand-editing slips, by how they start, in plain
/// words (DESIGN 10).
const PLAIN_SYNTAX: [(&str, &str); 4] = [
    ("unclosed table", "the [table] name needs a closing ]"),
    (
        "key with no value",
        "the setting needs = and a value, as in theme = \"dark\"",
    ),
    (
        "invalid basic string",
        "the text needs a closing \" on the same line",
    ),
    (
        "unexpected key or value",
        "put one setting on each line; text after a value needs # in front to be a comment",
    ),
];

/// Plain words for a syntax error; anything unusual keeps toml_edit's wording. `found`
/// is the text the parser points at, empty when it points between characters.
fn plain_syntax_message(message: &str, found: &str) -> String {
    if message.starts_with("string values must be quoted") {
        if found.trim().is_empty() {
            return "the setting needs a value after =".to_owned();
        }
        return format!("{found} needs quotes: write \"{found}\"");
    }
    if message.starts_with("duplicate key") {
        return format!("{found} appears twice; keep one");
    }
    if let Some((_, words)) = PLAIN_SYNTAX
        .iter()
        .find(|(start, _)| message.starts_with(start))
    {
        return (*words).to_owned();
    }
    // Windows paths in "..." are the usual way in: "C:\Users" starts a \U escape.
    if message.contains("escape") || message.contains("unicode") {
        return "a backslash inside \"...\" starts an escape such as \\n; write a Windows path \
                in single quotes, as in 'C:\\Users', or double each backslash"
            .to_owned();
    }
    message.to_owned()
}

/// Reads the file as UTF-8 with any byte order mark removed; `None` when it doesn't
/// exist. Holds the shared lock so a concurrent save, which renames the old file away
/// for a moment, is never seen as a missing file.
pub(crate) fn read_text(path: &Path) -> Result<Option<String>, SettingsProblem> {
    recover_interrupted_replace(path).map_err(|e| read_problem(path, &e))?;
    // A missing or read-only folder has no lock file to take; read without it.
    let lock = open_lock_file(path).ok().map(fd_lock::RwLock::new);
    let _guard = match &lock {
        Some(l) => Some(l.read().map_err(|e| read_problem(path, &e))?),
        None => None,
    };
    match read_bytes(path).map_err(|e| read_problem(path, &e))? {
        Some(bytes) => decode(path, bytes).map(Some),
        None => Ok(None),
    }
}

/// The file's bytes, or `None` when it doesn't exist; the caller holds a lock.
fn read_bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// UTF-8 text with any byte order mark removed.
fn decode(path: &Path, bytes: Vec<u8>) -> Result<String, SettingsProblem> {
    let text = String::from_utf8(bytes).map_err(|_| {
        SettingsProblem::whole_file(path, "the file isn't UTF-8 text; save it as UTF-8")
    })?;
    Ok(match text.strip_prefix('\u{feff}') {
        Some(rest) => rest.to_owned(),
        None => text,
    })
}

/// ReplaceFileW is two renames. Stopped between them (a crash, or antivirus holding the
/// new file: ERROR_UNABLE_TO_MOVE_REPLACEMENT_2), only `<file>.bak` (the old text) and
/// `<file>.tmp` (the new) are left. Put the old file back, so the state is never
/// mistaken for a first run and a later save can't drop every other setting.
/// A missing file with only a `.bak` beside it is a deliberate reset and is left alone.
fn recover_interrupted_replace(path: &Path) -> io::Result<()> {
    if !is_interrupted(path)? {
        return Ok(());
    }
    let mut lock = fd_lock::RwLock::new(open_lock_file(path)?);
    let _guard = lock.write()?;
    recover_locked(path)
}

/// The recovery itself; the caller holds the exclusive lock. A save in progress holds
/// that lock while it is between the renames, so look again first.
fn recover_locked(path: &Path) -> io::Result<()> {
    if !is_interrupted(path)? {
        return Ok(());
    }
    fs::rename(sibling(path, ".bak"), path)?;
    let _ = fs::remove_file(sibling(path, ".tmp"));
    Ok(())
}

fn is_interrupted(path: &Path) -> io::Result<bool> {
    Ok(!path.try_exists()?
        && sibling(path, ".tmp").try_exists()?
        && sibling(path, ".bak").try_exists()?)
}

fn write_synced(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

fn read_problem(path: &Path, e: &io::Error) -> SettingsProblem {
    SettingsProblem::whole_file(path, format!("couldn't read the file: {e}"))
}

fn open_lock_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(sibling(path, ".lock"))
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = OsString::from(path.as_os_str());
    name.push(suffix);
    PathBuf::from(name)
}

/// The table keys leading to a value serde ignored; array positions become numbers.
fn key_path(path: &serde_ignored::Path, keys: &mut Vec<String>) {
    match path {
        serde_ignored::Path::Root => {}
        serde_ignored::Path::Map { parent, key } => {
            key_path(parent, keys);
            keys.push(key.clone());
        }
        serde_ignored::Path::Seq { parent, index } => {
            key_path(parent, keys);
            keys.push(index.to_string());
        }
        serde_ignored::Path::Some { parent }
        | serde_ignored::Path::NewtypeStruct { parent }
        | serde_ignored::Path::NewtypeVariant { parent } => key_path(parent, keys),
    }
}

/// Byte offset where the last key of `keys` is written, found through toml's spans.
fn key_offset(text: &str, keys: &[String]) -> Option<usize> {
    let root = toml::de::DeTable::parse(text).ok()?;
    let mut table = root.get_ref();
    for (i, wanted) in keys.iter().enumerate() {
        let (key, value) = table.iter().find(|(k, _)| k.get_ref() == wanted)?;
        if i + 1 == keys.len() {
            return Some(key.span().start);
        }
        match value.get_ref() {
            toml::de::DeValue::Table(inner) => table = inner,
            // An array or a value further down: point at the key that holds it.
            _ => return Some(key.span().start),
        }
    }
    None
}

/// 1-based line and column (in characters) of a byte offset.
fn line_column(text: &str, offset: usize) -> (u32, u32) {
    let mut end = offset.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let before = &text[..end];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (
        u32::try_from(line).unwrap_or(u32::MAX),
        u32::try_from(column).unwrap_or(u32::MAX),
    )
}

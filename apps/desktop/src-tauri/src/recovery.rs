//! Unsaved editor text Files keeps when Windows ends the session anyway (DESIGN 10): this
//! run's copies go to `<data folder>\recovery\<when>\`, with `copies.json` naming each
//! one's file, and the next start offers to open them, once.

use std::collections::HashSet;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

/// A tab's text that isn't saved: its file (None for a new text), its name and its text.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, specta::Type)]
pub struct UnsavedText {
    pub path: Option<String>,
    pub name: String,
    pub text: String,
}

/// A copy kept at a session's end, as the next start offers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct KeptCopy {
    /// The copy's own file.
    pub copy: String,
    /// The file whose text it is; None for a new text.
    pub original: Option<String>,
}

/// This run's copies, in a folder of its own, and the copies earlier runs left.
pub struct Recovery {
    root: PathBuf,
    round: Mutex<Option<PathBuf>>,
}

impl Recovery {
    /// Copies under `data_root\recovery`.
    pub fn new(data_root: &Path) -> Recovery {
        Recovery {
            root: data_root.join("recovery"),
            round: Mutex::new(None),
        }
    }

    /// Keeps `texts` as this run's copies, replacing what this run kept before; none
    /// removes them.
    pub fn keep(&self, texts: &[UnsavedText]) -> std::io::Result<()> {
        let mut round = self.round.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(folder) = round.take() {
            remove_round(&folder);
        }
        if texts.is_empty() {
            return Ok(());
        }
        let folder = new_round(&self.root)?;
        *round = Some(folder.clone());
        let mut kept = Vec::new();
        let mut taken = HashSet::new();
        for text in texts {
            let name = free_name(&safe_name(&text.name), &mut taken);
            let copy = folder.join(&name);
            write_synced(&copy, text.text.as_bytes())?;
            kept.push(KeptCopy {
                copy: copy.display().to_string(),
                original: text.path.clone(),
            });
        }
        // The list last: a folder without one was never finished and isn't offered.
        let list = serde_json::to_vec_pretty(&kept).map_err(std::io::Error::other)?;
        write_synced(&folder.join(LIST), &list)
    }

    /// The session's end was called off: this run's copies go.
    pub fn drop_round(&self) {
        let folder = self
            .round
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(folder) = folder {
            remove_round(&folder);
        }
    }

    /// The copies earlier runs kept that weren't offered yet, oldest first; each is
    /// offered once, and its file stays where it is.
    pub fn take_waiting(&self) -> Vec<KeptCopy> {
        let own = self
            .round
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut folders: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.join(LIST).is_file() && Some(p) != own.as_ref())
            .collect();
        // Named by when they were kept, so by name is oldest first.
        folders.sort();
        let mut offered = Vec::new();
        for folder in folders {
            let list = folder.join(LIST);
            let read = std::fs::read(&list)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Vec<KeptCopy>>(&bytes).ok());
            match read {
                Some(copies) => offered.extend(copies),
                None => tracing::warn!(list = %list.display(), "a list of kept copies didn't read"),
            }
            // Offered once: the list goes, the copies stay.
            if let Err(e) = std::fs::remove_file(&list) {
                tracing::warn!(error = %e, "a list of kept copies stayed");
            }
        }
        offered
    }
}

/// The list of a round's copies, written after them.
const LIST: &str = "copies.json";

/// A folder of its own for this run's copies, named by the time, under `root`.
fn new_round(root: &Path) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(root)?;
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let stamp = format!(
        "{:04}-{:02}-{:02} {:02}-{:02}-{:02}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second()
    );
    let mut taken = HashSet::new();
    loop {
        let name = free_name(&stamp, &mut taken);
        let folder = root.join(&name);
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
}

/// Takes a round away, its copies and its list.
fn remove_round(folder: &Path) {
    if let Err(e) = std::fs::remove_dir_all(folder) {
        tracing::warn!(error = %e, folder = %folder.display(), "kept copies stayed");
    }
}

/// `name` as Windows takes a file name: characters it refuses become `_`, trailing dots and
/// spaces go, and a name with no extension reads as text.
fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_control() || r#"<>:"/\|?*"#.contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let cleaned = cleaned.trim_end_matches(['.', ' ']).trim_start();
    let cleaned = if cleaned.is_empty() { "text" } else { cleaned };
    if Path::new(cleaned).extension().is_some() {
        cleaned.to_owned()
    } else {
        format!("{cleaned}.txt")
    }
}

/// `name`, or `name (2)` and on, whichever `taken` doesn't hold yet (case aside, as
/// Windows compares names); it's added to `taken`.
fn free_name(name: &str, taken: &mut HashSet<String>) -> String {
    let path = Path::new(name);
    let stem = path
        .file_stem()
        .map_or(name.into(), |s| s.to_string_lossy());
    let extension = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let mut candidate = name.to_owned();
    let mut n = 2;
    while !taken.insert(candidate.to_lowercase()) {
        candidate = format!("{stem} ({n}){extension}");
        n += 1;
    }
    candidate
}

fn write_synced(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(path: Option<&str>, name: &str, text: &str) -> UnsavedText {
        UnsavedText {
            path: path.map(str::to_owned),
            name: name.to_owned(),
            text: text.to_owned(),
        }
    }

    fn read(copy: &KeptCopy) -> String {
        std::fs::read_to_string(&copy.copy).unwrap()
    }

    #[test]
    fn copies_of_unsaved_text_are_offered_at_the_next_start_once() {
        let data = tempfile::tempdir().unwrap();
        let ending = Recovery::new(data.path());
        ending
            .keep(&[
                text(Some(r"C:\work\notes.md"), "notes.md", "# Plans\nmore"),
                text(None, "New text", "a new text"),
            ])
            .unwrap();
        // The next start (another run over the same data folder).
        let next = Recovery::new(data.path());
        let offered = next.take_waiting();
        assert_eq!(offered.len(), 2, "{offered:?}");
        assert_eq!(offered[0].original.as_deref(), Some(r"C:\work\notes.md"));
        assert!(offered[0].copy.ends_with("notes.md"), "{}", offered[0].copy);
        assert_eq!(read(&offered[0]), "# Plans\nmore");
        assert_eq!(offered[1].original, None);
        assert!(
            offered[1].copy.ends_with("New text.txt"),
            "{}",
            offered[1].copy
        );
        assert_eq!(read(&offered[1]), "a new text");
        // Offered once; the copies themselves stay for the person to open or delete.
        assert_eq!(next.take_waiting(), []);
        assert_eq!(read(&offered[0]), "# Plans\nmore");
    }

    #[test]
    fn a_later_keep_replaces_this_runs_copies_and_a_called_off_end_removes_them() {
        let data = tempfile::tempdir().unwrap();
        let run = Recovery::new(data.path());
        run.keep(&[text(Some(r"C:\a.txt"), "a.txt", "first")])
            .unwrap();
        run.keep(&[text(Some(r"C:\b.txt"), "b.txt", "second")])
            .unwrap();
        let offered = Recovery::new(data.path()).take_waiting();
        assert_eq!(offered.len(), 1, "{offered:?}");
        assert_eq!(read(&offered[0]), "second");

        let data = tempfile::tempdir().unwrap();
        let run = Recovery::new(data.path());
        run.keep(&[text(Some(r"C:\a.txt"), "a.txt", "kept")])
            .unwrap();
        run.drop_round();
        assert_eq!(Recovery::new(data.path()).take_waiting(), []);
        // Nothing unsaved any more keeps nothing either.
        run.keep(&[text(Some(r"C:\a.txt"), "a.txt", "kept")])
            .unwrap();
        run.keep(&[]).unwrap();
        assert_eq!(Recovery::new(data.path()).take_waiting(), []);
    }

    #[test]
    fn copies_with_one_name_stay_apart_and_names_windows_refuses_are_made_safe() {
        let data = tempfile::tempdir().unwrap();
        Recovery::new(data.path())
            .keep(&[
                text(Some(r"C:\one\a.txt"), "a.txt", "one"),
                text(Some(r"C:\two\a.txt"), "a.txt", "two"),
                text(None, "what: now?.", "odd"),
            ])
            .unwrap();
        let offered = Recovery::new(data.path()).take_waiting();
        let names: Vec<String> = offered
            .iter()
            .map(|c| {
                Path::new(&c.copy)
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["a.txt", "a (2).txt", "what_ now_.txt"]);
        assert_eq!(read(&offered[1]), "two");
    }

    #[test]
    fn a_run_never_takes_away_copies_an_earlier_run_kept() {
        let data = tempfile::tempdir().unwrap();
        // A run Windows ended, whose copies nobody was offered yet.
        Recovery::new(data.path())
            .keep(&[text(Some(r"C:\old.txt"), "old.txt", "old")])
            .unwrap();
        // This run keeps copies at a session end that is then called off.
        let run = Recovery::new(data.path());
        run.keep(&[text(Some(r"C:\new.txt"), "new.txt", "new")])
            .unwrap();
        run.drop_round();
        let offered = Recovery::new(data.path()).take_waiting();
        assert_eq!(offered.len(), 1, "{offered:?}");
        assert_eq!(read(&offered[0]), "old");
    }
}

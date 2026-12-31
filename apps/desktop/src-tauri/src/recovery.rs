//! Unsaved editor text Files keeps when Windows ends the session anyway (DESIGN 10): this
//! run's copies go to `<data folder>\recovery\<when>\`, with `copies.json` naming each
//! one's file, and later starts offer them until the person answers.

use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use files_text::Eol;
use serde::{Deserialize, Serialize};

/// A tab's text that isn't saved: its file (None for a new text), its name, its text,
/// and how its file is written.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, specta::Type)]
pub struct UnsavedText {
    pub path: Option<String>,
    pub name: String,
    pub text: String,
    pub encoding: String,
    pub bom: bool,
    pub eol: Eol,
}

/// A copy kept at a session's end, as a later start offers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub struct KeptCopy {
    /// The copy's own file.
    pub copy: String,
    /// The file whose text it is; None for a new text.
    pub original: Option<String>,
    /// The tab's name: "notes.md", "New text".
    pub name: String,
    /// How the original is written, as the tab knew it when the copy was kept.
    pub encoding: String,
    pub bom: bool,
    pub eol: Eol,
}

/// This run's copies: their folder, and what they hold, so the same text isn't written
/// twice.
struct Round {
    folder: PathBuf,
    fingerprint: u64,
}

/// This run's copies, in a folder of its own, and the copies earlier runs left.
pub struct Recovery {
    root: PathBuf,
    round: Mutex<Option<Round>>,
    /// The window that offers earlier runs' copies this run, chosen when the first asks.
    offered_in: Mutex<Option<Option<String>>>,
}

impl Recovery {
    /// Copies under `data_root\recovery`.
    pub fn new(data_root: &Path) -> Recovery {
        Recovery {
            root: data_root.join("recovery"),
            round: Mutex::new(None),
            offered_in: Mutex::new(None),
        }
    }

    /// Whether the window `label` offers earlier runs' copies: the window `front` names
    /// when the first window asks, and that same window every time after, so one window
    /// asks however the focus moves while the windows open.
    pub fn offers_in(&self, label: &str, front: impl FnOnce() -> Option<String>) -> bool {
        let mut chosen = self
            .offered_in
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        chosen.get_or_insert_with(front).as_deref() == Some(label)
    }

    /// Keeps `texts` as this run's copies; none removes them. A new folder is written
    /// whole, its list last, before this run's earlier one goes, so an end that cuts it
    /// short leaves the earlier copies; the same text again writes nothing.
    pub fn keep(&self, texts: &[UnsavedText]) -> std::io::Result<()> {
        self.keep_with(texts, &write_synced)
    }

    fn keep_with(
        &self,
        texts: &[UnsavedText],
        write: &dyn Fn(&Path, &[u8]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let mut round = self.round.lock().unwrap_or_else(PoisonError::into_inner);
        if texts.is_empty() {
            if let Some(old) = round.take() {
                remove_round(&old.folder);
            }
            return Ok(());
        }
        let fingerprint = fingerprint_of(texts);
        if round
            .as_ref()
            .is_some_and(|r| r.fingerprint == fingerprint && r.folder.join(LIST).is_file())
        {
            return Ok(());
        }
        let folder = new_round(&self.root)?;
        let mut copies = Vec::new();
        let mut failed = None;
        let mut taken = HashSet::new();
        for text in texts {
            let name = free_name(&safe_name(&text.name), &mut taken);
            let copy = folder.join(&name);
            // One copy that can't be written doesn't cost the others.
            match write(&copy, text.text.as_bytes()) {
                Ok(()) => copies.push(KeptCopy {
                    copy: copy.display().to_string(),
                    original: text.path.clone(),
                    name: text.name.clone(),
                    encoding: text.encoding.clone(),
                    bom: text.bom,
                    eol: text.eol,
                }),
                Err(e) => {
                    tracing::warn!(error = %e, copy = %copy.display(), "a copy of unsaved text wasn't written");
                    failed = Some(e);
                }
            }
        }
        if copies.is_empty() {
            remove_round(&folder);
            return Err(failed.unwrap_or_else(|| std::io::Error::other("nothing was kept")));
        }
        // The list last: a folder without one was never finished and isn't offered.
        let list = serde_json::to_vec_pretty(&copies).map_err(std::io::Error::other)?;
        if let Err(e) = write(&folder.join(LIST), &list) {
            remove_round(&folder);
            return Err(e);
        }
        if let Some(old) = round.replace(Round {
            folder,
            fingerprint,
        }) {
            remove_round(&old.folder);
        }
        failed.map_or(Ok(()), Err)
    }

    /// The session's end was called off: this run's copies go.
    pub fn drop_round(&self) {
        let old = self
            .round
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(old) = old {
            remove_round(&old.folder);
        }
    }

    /// The copies earlier runs kept that nobody has answered for yet, oldest first.
    pub fn waiting(&self) -> Vec<KeptCopy> {
        let own = self.own_folder();
        let mut offered = Vec::new();
        for folder in self.rounds() {
            if Some(&folder) == own.as_ref() {
                continue;
            }
            let list = folder.join(LIST);
            match std::fs::read(&list)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Vec<KeptCopy>>(&bytes).ok())
            {
                Some(copies) => offered.extend(copies),
                None => tracing::warn!(list = %list.display(), "a list of kept copies didn't read"),
            }
        }
        offered
    }

    /// The person answered for `copies` (opened them, or left them where they are): their
    /// rounds aren't offered again, and the copies themselves stay.
    pub fn answered(&self, copies: &[KeptCopy]) {
        let own = self.own_folder();
        let folders: HashSet<PathBuf> = copies
            .iter()
            .filter_map(|c| self.round_of(Path::new(&c.copy)))
            .filter(|folder| Some(folder) != own.as_ref())
            .collect();
        for folder in folders {
            if let Err(e) = std::fs::remove_file(folder.join(LIST)) {
                tracing::warn!(error = %e, folder = %folder.display(), "a list of kept copies stayed");
            }
        }
    }

    /// Whether `copy` is a copy an earlier run kept that is still offered: in a round of
    /// the recovery folder's own, whose list nobody has answered for yet.
    pub fn is_waiting(&self, copy: &Path) -> bool {
        self.round_of(copy).is_some_and(|folder| {
            Some(&folder) != self.own_folder().as_ref() && folder.join(LIST).is_file()
        })
    }

    /// The round folder holding `copy`, when it is one of the recovery folder's own.
    fn round_of(&self, copy: &Path) -> Option<PathBuf> {
        let folder = copy.parent()?;
        (folder.parent() == Some(self.root.as_path())).then(|| folder.to_path_buf())
    }

    fn own_folder(&self) -> Option<PathBuf> {
        self.round
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map(|r| r.folder.clone())
    }

    /// The rounds with a list, oldest first (named by when they were kept).
    fn rounds(&self) -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut folders: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.join(LIST).is_file())
            .collect();
        folders.sort();
        folders
    }
}

/// The list of a round's copies, written after them.
const LIST: &str = "copies.json";

/// What `texts` hold, to tell a keep of the same text from a new one.
fn fingerprint_of(texts: &[UnsavedText]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for text in texts {
        text.path.hash(&mut hasher);
        text.name.hash(&mut hasher);
        text.text.hash(&mut hasher);
        text.encoding.hash(&mut hasher);
        text.bom.hash(&mut hasher);
        format!("{:?}", text.eol).hash(&mut hasher);
    }
    hasher.finish()
}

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
/// spaces go, a device name (con, nul.txt) gets `_` in front, and a name with no extension
/// reads as text.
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
    let named = if Path::new(cleaned).extension().is_some() {
        cleaned.to_owned()
    } else {
        format!("{cleaned}.txt")
    };
    if files_core::name_problem(&named) == Some(files_core::NameProblem::ReservedDevice) {
        format!("_{named}")
    } else {
        named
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
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn text(path: Option<&str>, name: &str, text: &str) -> UnsavedText {
        UnsavedText {
            path: path.map(str::to_owned),
            name: name.to_owned(),
            text: text.to_owned(),
            encoding: "UTF-8".to_owned(),
            bom: false,
            eol: Eol::Lf,
        }
    }

    fn read(copy: &KeptCopy) -> String {
        std::fs::read_to_string(&copy.copy).unwrap()
    }

    fn file_name(copy: &KeptCopy) -> String {
        Path::new(&copy.copy)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn copies_are_offered_at_every_start_until_the_person_answers() {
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
        let offered = next.waiting();
        assert_eq!(offered.len(), 2, "{offered:?}");
        assert_eq!(offered[0].original.as_deref(), Some(r"C:\work\notes.md"));
        assert_eq!(file_name(&offered[0]), "notes.md");
        assert_eq!(read(&offered[0]), "# Plans\nmore");
        assert_eq!(offered[1].original, None);
        assert_eq!(file_name(&offered[1]), "New text.txt");
        assert_eq!(offered[1].name, "New text");
        // Not now: offered again, at this start and the next.
        assert_eq!(next.waiting(), offered);
        assert_eq!(Recovery::new(data.path()).waiting(), offered);
        // Answered: never offered again, and the copies stay on disk.
        next.answered(&offered);
        assert_eq!(Recovery::new(data.path()).waiting(), []);
        assert_eq!(read(&offered[0]), "# Plans\nmore");
    }

    #[test]
    fn a_copy_records_how_its_file_is_written() {
        let data = tempfile::tempdir().unwrap();
        let kept = UnsavedText {
            encoding: "UTF-16LE".to_owned(),
            bom: true,
            eol: Eol::CrLf,
            ..text(Some(r"C:\a.txt"), "a.txt", "line\nnext")
        };
        Recovery::new(data.path()).keep(&[kept]).unwrap();
        let offered = Recovery::new(data.path()).waiting();
        assert_eq!(
            (offered[0].encoding.as_str(), offered[0].bom, offered[0].eol),
            ("UTF-16LE", true, Eol::CrLf)
        );
    }

    #[test]
    fn a_later_keep_writes_its_folder_whole_before_the_earlier_one_goes() {
        let data = tempfile::tempdir().unwrap();
        let run = Recovery::new(data.path());
        run.keep(&[text(Some(r"C:\a.txt"), "a.txt", "first")])
            .unwrap();
        // The end cuts the next keep short before its list: the first copies stand.
        let no_list = |path: &Path, bytes: &[u8]| {
            if path.ends_with(LIST) {
                Err(std::io::Error::other("the end came"))
            } else {
                write_synced(path, bytes)
            }
        };
        assert!(
            run.keep_with(&[text(Some(r"C:\a.txt"), "a.txt", "second")], &no_list)
                .is_err()
        );
        let offered = Recovery::new(data.path()).waiting();
        assert_eq!(offered.len(), 1, "{offered:?}");
        assert_eq!(read(&offered[0]), "first");
        // A whole keep replaces them, and leaves one folder.
        run.keep(&[text(Some(r"C:\a.txt"), "a.txt", "third")])
            .unwrap();
        let offered = Recovery::new(data.path()).waiting();
        assert_eq!(offered.len(), 1, "{offered:?}");
        assert_eq!(read(&offered[0]), "third");
        assert_eq!(
            std::fs::read_dir(data.path().join("recovery"))
                .unwrap()
                .count(),
            1
        );
    }

    #[test]
    fn one_copy_that_cant_be_written_costs_only_itself() {
        let data = tempfile::tempdir().unwrap();
        let run = Recovery::new(data.path());
        let not_b = |path: &Path, bytes: &[u8]| {
            if path.ends_with("b.txt") {
                Err(std::io::Error::other("disk full"))
            } else {
                write_synced(path, bytes)
            }
        };
        let result = run.keep_with(
            &[
                text(Some(r"C:\a.txt"), "a.txt", "a"),
                text(Some(r"C:\b.txt"), "b.txt", "b"),
                text(Some(r"C:\c.txt"), "c.txt", "c"),
            ],
            &not_b,
        );
        assert!(result.is_err(), "the failure is reported");
        let names: Vec<String> = Recovery::new(data.path())
            .waiting()
            .iter()
            .map(file_name)
            .collect();
        assert_eq!(names, ["a.txt", "c.txt"]);
    }

    #[test]
    fn keeping_the_same_text_again_writes_nothing() {
        let data = tempfile::tempdir().unwrap();
        let run = Recovery::new(data.path());
        let writes = AtomicUsize::new(0);
        let counting = |path: &Path, bytes: &[u8]| {
            writes.fetch_add(1, Ordering::SeqCst);
            write_synced(path, bytes)
        };
        let texts = [text(Some(r"C:\a.txt"), "a.txt", "same")];
        run.keep_with(&texts, &counting).unwrap();
        let after_first = writes.load(Ordering::SeqCst);
        // Every watched window hears the session's end: the repeats cost nothing.
        run.keep_with(&texts, &counting).unwrap();
        run.keep_with(&texts, &counting).unwrap();
        assert_eq!(writes.load(Ordering::SeqCst), after_first);
        run.keep_with(&[text(Some(r"C:\a.txt"), "a.txt", "changed")], &counting)
            .unwrap();
        assert!(writes.load(Ordering::SeqCst) > after_first);
    }

    #[test]
    fn a_called_off_end_or_nothing_unsaved_removes_this_runs_copies() {
        let data = tempfile::tempdir().unwrap();
        let run = Recovery::new(data.path());
        run.keep(&[text(Some(r"C:\a.txt"), "a.txt", "kept")])
            .unwrap();
        run.drop_round();
        assert_eq!(Recovery::new(data.path()).waiting(), []);
        run.keep(&[text(Some(r"C:\a.txt"), "a.txt", "kept")])
            .unwrap();
        run.keep(&[]).unwrap();
        assert_eq!(Recovery::new(data.path()).waiting(), []);
    }

    #[test]
    fn copies_with_one_name_stay_apart_and_names_windows_refuses_are_made_safe() {
        let data = tempfile::tempdir().unwrap();
        Recovery::new(data.path())
            .keep(&[
                text(Some(r"C:\one\a.txt"), "a.txt", "one"),
                text(Some(r"C:\two\a.txt"), "a.txt", "two"),
                text(None, "what: now?.", "odd"),
                text(None, "con", "device"),
                text(Some(r"C:\nul.txt"), "nul.txt", "device"),
                text(Some(r"C:\COM1.log"), "COM1.log", "device"),
            ])
            .unwrap();
        let offered = Recovery::new(data.path()).waiting();
        let names: Vec<String> = offered.iter().map(file_name).collect();
        assert_eq!(
            names,
            [
                "a.txt",
                "a (2).txt",
                "what_ now_.txt",
                "_con.txt",
                "_nul.txt",
                "_COM1.log"
            ]
        );
        assert_eq!(read(&offered[1]), "two");
    }

    #[test]
    fn a_run_never_takes_away_or_answers_copies_an_earlier_run_kept_by_itself() {
        let data = tempfile::tempdir().unwrap();
        // A run Windows ended, whose copies nobody has answered for yet.
        Recovery::new(data.path())
            .keep(&[text(Some(r"C:\old.txt"), "old.txt", "old")])
            .unwrap();
        // This run keeps copies at a session end that is then called off.
        let run = Recovery::new(data.path());
        run.keep(&[text(Some(r"C:\new.txt"), "new.txt", "new")])
            .unwrap();
        run.drop_round();
        let offered = Recovery::new(data.path()).waiting();
        assert_eq!(offered.len(), 1, "{offered:?}");
        assert_eq!(read(&offered[0]), "old");
        assert!(run.is_waiting(Path::new(&offered[0].copy)));
        // A path outside the recovery folder is never one of its copies.
        assert!(!run.is_waiting(Path::new(r"C:\Windows\win.ini")));
        // Answered: no longer offered.
        run.answered(&offered);
        assert!(!run.is_waiting(Path::new(&offered[0].copy)));
    }
}

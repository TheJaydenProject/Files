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

use crate::commands::editor::FileStamp;

/// A tab's text that isn't saved: its file (None for a new text), its name, its text,
/// how its file is written, and the file as the tab last read or saved it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, specta::Type)]
pub struct UnsavedText {
    pub path: Option<String>,
    pub name: String,
    pub text: String,
    pub encoding: String,
    pub bom: bool,
    pub eol: Eol,
    pub stamp: Option<FileStamp>,
}

/// A copy kept at a session's end, as a later start offers it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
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
    /// The file as the tab last read or saved it: a save of the restored tab asks first
    /// when the file changed since (review W4).
    #[serde(default)]
    pub stamp: Option<FileStamp>,
    /// When its round was kept ("2026-12-31 18-02-11"), filled as it's offered.
    #[serde(default)]
    pub kept_at: String,
    /// Its copy is gone (a removal cut short), filled as it's offered.
    #[serde(default)]
    pub is_gone: bool,
}

/// This run's rounds, oldest first (more than one only while a copy failed, as the earlier
/// ones may hold the only copy of its tab), and what the newest holds, so the same text
/// isn't written twice.
#[derive(Default)]
struct Own {
    folders: Vec<PathBuf>,
    fingerprint: Option<u64>,
}

/// This run's copies, in folders of its own, and the copies earlier runs left.
pub struct Recovery {
    root: PathBuf,
    own: Mutex<Own>,
    /// The window that offers earlier runs' copies this run, chosen when the first asks.
    offered_in: Mutex<Option<Option<String>>>,
}

impl Recovery {
    /// Copies under `data_root\recovery`.
    pub fn new(data_root: &Path) -> Recovery {
        Recovery {
            root: data_root.join("recovery"),
            own: Mutex::new(Own::default()),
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
    /// whole, its list last, before this run's earlier ones go (kept when a copy failed,
    /// as they may hold that tab's only copy), so an end that cuts it short leaves the
    /// earlier copies; the same text again writes nothing.
    pub fn keep(&self, texts: &[UnsavedText]) -> std::io::Result<()> {
        self.keep_with(texts, &write_synced)
    }

    fn keep_with(
        &self,
        texts: &[UnsavedText],
        write: &dyn Fn(&Path, &[u8]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        let mut own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
        if texts.is_empty() {
            for folder in own.folders.drain(..) {
                remove_round(&folder);
            }
            own.fingerprint = None;
            return Ok(());
        }
        let fingerprint = fingerprint_of(texts);
        let is_kept = own.fingerprint == Some(fingerprint)
            && own.folders.last().is_some_and(|f| f.join(LIST).is_file());
        if is_kept {
            return Ok(());
        }
        let (folder, failed) = write_round(&self.root, texts, write)?;
        if failed.is_none() {
            for earlier in own.folders.drain(..) {
                remove_round(&earlier);
            }
        }
        own.folders.push(folder);
        own.fingerprint = failed.is_none().then_some(fingerprint);
        failed.map_or(Ok(()), Err)
    }

    /// Keeps `texts` in a round this run never takes away (a crashed editor's unsaved
    /// text, as its window closes): the next start offers it.
    pub fn keep_apart(&self, texts: &[UnsavedText]) -> std::io::Result<()> {
        if texts.is_empty() {
            return Ok(());
        }
        let (_folder, failed) = write_round(&self.root, texts, &write_synced)?;
        failed.map_or(Ok(()), Err)
    }

    /// The session's end was called off: this run's copies go.
    pub fn drop_round(&self) {
        let folders: Vec<PathBuf> = {
            let mut own = self.own.lock().unwrap_or_else(PoisonError::into_inner);
            own.fingerprint = None;
            std::mem::take(&mut own.folders)
        };
        for folder in folders {
            remove_round(&folder);
        }
    }

    /// The copies earlier runs kept that nobody has answered for yet, oldest first, each
    /// with its round's time and whether its copy is gone (a list never loses a copy
    /// silently: the question names it, review W7).
    pub fn waiting(&self) -> Vec<KeptCopy> {
        let own = self.own_folders();
        let mut offered = Vec::new();
        for folder in self.rounds() {
            if own.contains(&folder) {
                continue;
            }
            let list = folder.join(LIST);
            let Some(copies) = std::fs::read(&list)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Vec<KeptCopy>>(&bytes).ok())
            else {
                tracing::warn!(list = %list.display(), "a list of kept copies didn't read");
                continue;
            };
            let kept_at = folder
                .file_name()
                .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
            offered.extend(copies.into_iter().map(|copy| KeptCopy {
                kept_at: kept_at.clone(),
                is_gone: !Path::new(&copy.copy).exists(),
                ..copy
            }));
        }
        offered
    }

    /// The person answered for `copies` (opened them, or left them where they are): their
    /// rounds aren't offered again, and the copies themselves stay.
    pub fn answered(&self, copies: &[KeptCopy]) {
        let own = self.own_folders();
        let folders: HashSet<PathBuf> = copies
            .iter()
            .filter_map(|c| self.round_of(Path::new(&c.copy)))
            .filter(|folder| !own.contains(folder))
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
            !self.own_folders().contains(&folder) && folder.join(LIST).is_file()
        })
    }

    /// The round folder holding `copy`, when it is one of the recovery folder's own.
    pub fn round_of(&self, copy: &Path) -> Option<PathBuf> {
        let folder = copy.parent()?;
        (folder.parent() == Some(self.root.as_path())).then(|| folder.to_path_buf())
    }

    fn own_folders(&self) -> Vec<PathBuf> {
        self.own
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .folders
            .clone()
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

/// Writes `texts` as a new round under `root`: each copy, then the list naming those
/// written. The folder, and the error of a copy that couldn't be written (the others
/// still are); an error when nothing, or not the list, could be written.
fn write_round(
    root: &Path,
    texts: &[UnsavedText],
    write: &dyn Fn(&Path, &[u8]) -> std::io::Result<()>,
) -> std::io::Result<(PathBuf, Option<std::io::Error>)> {
    let folder = new_round(root)?;
    let mut copies = Vec::new();
    let mut failed = None;
    // The list's own name is taken first: a tab on a file called copies.json gets
    // "copies (2).json", never the list's place (review W1).
    let mut taken = HashSet::from([LIST.to_owned()]);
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
                stamp: text.stamp.clone(),
                kept_at: String::new(),
                is_gone: false,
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
    Ok((folder, failed))
}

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

/// Takes a round away: its list first, so a removal cut short leaves copies no list names,
/// never a list naming copies that are gone (review W7); a list that won't go leaves the
/// copies it names.
fn remove_round(folder: &Path) {
    let list = folder.join(LIST);
    if let Err(e) = std::fs::remove_file(&list)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        tracing::warn!(error = %e, folder = %folder.display(), "a list of kept copies stayed, and so did its copies");
        return;
    }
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
            stamp: None,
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
        let stamp = FileStamp {
            size: 8,
            modified_ms: 1_798_718_400_000,
        };
        let kept = UnsavedText {
            encoding: "UTF-16LE".to_owned(),
            bom: true,
            eol: Eol::CrLf,
            stamp: Some(stamp.clone()),
            ..text(Some(r"C:\a.txt"), "a.txt", "line\nnext")
        };
        Recovery::new(data.path()).keep(&[kept]).unwrap();
        let offered = Recovery::new(data.path()).waiting();
        assert_eq!(
            (offered[0].encoding.as_str(), offered[0].bom, offered[0].eol),
            ("UTF-16LE", true, Eol::CrLf)
        );
        // The file as the tab read it (review W4): a save checks for changes since then.
        assert_eq!(offered[0].stamp, Some(stamp));
    }

    #[test]
    fn offered_copies_carry_their_rounds_time_and_say_when_a_copy_is_gone() {
        // Review W3: two rounds for one file read the same in the question; W7: a list
        // naming a copy that's gone offers the rest and names it.
        let data = tempfile::tempdir().unwrap();
        for (when, body) in [
            ("2026-12-30 09-00-00", "older"),
            ("2026-12-31 18-02-11", "newer"),
        ] {
            let folder = data.path().join("recovery").join(when);
            std::fs::create_dir_all(&folder).unwrap();
            let copy = folder.join("a.txt");
            std::fs::write(&copy, body).unwrap();
            let listed = vec![KeptCopy {
                copy: copy.display().to_string(),
                original: Some(r"C:\a.txt".to_owned()),
                name: "a.txt".to_owned(),
                encoding: "UTF-8".to_owned(),
                bom: false,
                eol: Eol::Lf,
                stamp: None,
                kept_at: String::new(),
                is_gone: false,
            }];
            std::fs::write(folder.join(LIST), serde_json::to_vec(&listed).unwrap()).unwrap();
        }
        std::fs::remove_file(data.path().join("recovery/2026-12-30 09-00-00/a.txt")).unwrap();
        let offered = Recovery::new(data.path()).waiting();
        let seen: Vec<(&str, bool)> = offered
            .iter()
            .map(|c| (c.kept_at.as_str(), c.is_gone))
            .collect();
        assert_eq!(
            seen,
            [
                ("2026-12-30 09-00-00", true),
                ("2026-12-31 18-02-11", false)
            ]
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
    fn a_crashed_editors_text_is_kept_apart_and_offered_at_the_next_start() {
        // Review W2: the editor window of a crashed page closes keeping its unsaved text.
        let data = tempfile::tempdir().unwrap();
        let run = Recovery::new(data.path());
        run.keep_apart(&[text(Some(r"C:\a.txt"), "a.txt", "unsaved")])
            .unwrap();
        // Nothing this run does later takes it away: not a keep of nothing, not a
        // called-off session end.
        run.keep(&[]).unwrap();
        run.drop_round();
        let offered = Recovery::new(data.path()).waiting();
        assert_eq!(offered.len(), 1, "{offered:?}");
        assert_eq!(read(&offered[0]), "unsaved");
    }

    #[test]
    fn a_tab_named_like_the_list_keeps_its_own_copy() {
        // Review W1: a tab on C:\proj\copies.json was copied to <round>\copies.json, and
        // the list then wrote over it, so the next start offered JSON as the file's text.
        let data = tempfile::tempdir().unwrap();
        Recovery::new(data.path())
            .keep(&[
                text(
                    Some(r"C:\proj\copies.json"),
                    "copies.json",
                    "{\"mine\": true}",
                ),
                text(Some(r"C:\other\COPIES.JSON"), "COPIES.JSON", "upper"),
            ])
            .unwrap();
        let offered = Recovery::new(data.path()).waiting();
        let names: Vec<String> = offered.iter().map(file_name).collect();
        assert_eq!(names, ["copies (2).json", "COPIES (3).JSON"]);
        assert_eq!(read(&offered[0]), "{\"mine\": true}");
        assert_eq!(read(&offered[1]), "upper");
    }

    #[test]
    fn a_copy_that_cant_be_written_keeps_the_earlier_round_that_holds_it() {
        // Review W6: B's new copy failed (disk nearly full), A's and C's didn't, and the
        // earlier round, the only one holding B, was removed.
        let data = tempfile::tempdir().unwrap();
        let run = Recovery::new(data.path());
        run.keep(&[
            text(Some(r"C:\a.txt"), "a.txt", "a1"),
            text(Some(r"C:\b.txt"), "b.txt", "b1"),
        ])
        .unwrap();
        let not_b = |path: &Path, bytes: &[u8]| {
            if path.ends_with("b.txt") {
                Err(std::io::Error::other("disk full"))
            } else {
                write_synced(path, bytes)
            }
        };
        assert!(
            run.keep_with(
                &[
                    text(Some(r"C:\a.txt"), "a.txt", "a2"),
                    text(Some(r"C:\b.txt"), "b.txt", "b2"),
                ],
                &not_b,
            )
            .is_err()
        );
        let texts: Vec<String> = Recovery::new(data.path())
            .waiting()
            .iter()
            .map(read)
            .collect();
        assert!(
            texts.contains(&"b1".to_owned()),
            "B's only copy went: {texts:?}"
        );
        assert!(texts.contains(&"a2".to_owned()), "{texts:?}");
        // The next whole keep replaces both rounds.
        run.keep(&[text(Some(r"C:\a.txt"), "a.txt", "a3")]).unwrap();
        let texts: Vec<String> = Recovery::new(data.path())
            .waiting()
            .iter()
            .map(read)
            .collect();
        assert_eq!(texts, ["a3"]);
    }

    #[test]
    fn a_removal_cut_short_never_leaves_a_list_naming_deleted_copies() {
        // Review W7: remove_dir_all goes in name order, so an end between a.txt and
        // copies.json left a list naming a copy that was gone. Here the list can't be
        // deleted (held open), as a kill at that moment would leave it.
        use std::os::windows::fs::OpenOptionsExt;
        let data = tempfile::tempdir().unwrap();
        let run = Recovery::new(data.path());
        run.keep(&[text(Some(r"C:\a.txt"), "a.txt", "kept")])
            .unwrap();
        let folder = run.own_folders()[0].clone();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(folder.join(LIST))
            .unwrap();
        run.keep(&[]).unwrap();
        drop(held);
        for copy in Recovery::new(data.path()).waiting() {
            assert!(
                Path::new(&copy.copy).is_file(),
                "the list names a deleted copy: {}",
                copy.copy
            );
        }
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

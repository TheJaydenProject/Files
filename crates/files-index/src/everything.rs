//! Whole-PC name search (DESIGN Part II "Search", D-26): Everything answers when it runs
//! and has its index loaded; otherwise every drive is walked, with a note saying why.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use files_core::Address;
use files_vfs::Found;
pub use files_win::EverythingHit;
use files_win::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM};

use crate::search_names::{NameQuery, SearchError, Visible};

/// How Everything stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EverythingStatus {
    NotInstalled,
    NotRunning,
    /// Running, its index not loaded yet (Everything's IPC tells no percentage).
    Indexing,
    Ready,
}

impl EverythingStatus {
    /// Why a whole-PC search walks the drives instead (DESIGN 10's words).
    pub fn note(self) -> Option<&'static str> {
        match self {
            EverythingStatus::NotInstalled => {
                Some("Everything isn't installed, so this search reads every folder.")
            }
            EverythingStatus::NotRunning => {
                Some("Everything isn't running, so this search reads every folder.")
            }
            EverythingStatus::Indexing => {
                Some("Everything is still indexing, so this search reads every folder.")
            }
            EverythingStatus::Ready => None,
        }
    }
}

/// How Everything stands now.
pub fn everything_status() -> EverythingStatus {
    match files_win::everything_is_loaded() {
        Some(true) => EverythingStatus::Ready,
        Some(false) => EverythingStatus::Indexing,
        None if everything_exe().is_some() => EverythingStatus::NotRunning,
        None => EverythingStatus::NotInstalled,
    }
}

/// The most results Files asks Everything for at once.
const EVERYTHING_MAX: u32 = 100_000;

/// How long Everything may take to answer before the search walks instead (DESIGN 10).
const EVERYTHING_WAIT: Duration = Duration::from_secs(2);

/// The real Everything, for `search_everywhere`.
pub fn ask_everything(query: &NameQuery) -> io::Result<Vec<EverythingHit>> {
    files_win::everything_query(
        &query.text,
        query.match_case,
        query.regex,
        EVERYTHING_MAX,
        EVERYTHING_WAIT,
    )
}

/// Asks Everything; tests stand in for it.
pub type EverythingAsk<'a> = &'a dyn Fn(&NameQuery) -> io::Result<Vec<EverythingHit>>;

/// Searches all of `roots` (this PC's drives) for names matching `query`: through
/// Everything when `status` is Ready, each hit checked against the disk first (its index
/// can lag), else by walking them. Returns the note to show, if any.
pub fn search_everywhere(
    query: &NameQuery,
    visible: Visible,
    roots: &[PathBuf],
    status: EverythingStatus,
    ask: EverythingAsk<'_>,
    cancel: &AtomicBool,
    sink: &mut dyn FnMut(Vec<Found>),
) -> Result<Option<String>, SearchError> {
    crate::search_names::check_query(query)?;
    let note = if status == EverythingStatus::Ready {
        match ask(query) {
            Ok(hits) => {
                let mut batch = Vec::new();
                for hit in &hits {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Some(found) = recheck(hit, visible) {
                        batch.push(found);
                    }
                    if batch.len() >= BATCH {
                        sink(std::mem::take(&mut batch));
                    }
                }
                if !batch.is_empty() {
                    sink(batch);
                }
                return Ok(None);
            }
            Err(e) => format!("Everything didn't answer ({e}), so this search reads every folder."),
        }
    } else {
        status.note().unwrap_or_default().to_owned()
    };
    for root in roots {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        crate::search_names(root, query, visible, cancel, sink)?;
    }
    Ok(Some(note))
}

/// How many re-checked hits go to the sink at a time.
const BATCH: usize = 256;

/// A hit as the disk has it now (Everything's index can lag a change), shown as
/// `[folders]` says; None when it is gone or hidden.
fn recheck(hit: &EverythingHit, visible: Visible) -> Option<Found> {
    let path = Path::new(&hit.path);
    let (folder, name) = (path.parent()?, path.file_name()?);
    let dir = Address::Local(folder.display().to_string()).verbatim()?;
    let name: Vec<u16> = name.encode_wide().collect();
    let entry = files_win::stat_entry(&dir, &name).ok()?;
    let is_hidden = entry.attributes & FILE_ATTRIBUTE_HIDDEN != 0;
    let is_system = entry.attributes & FILE_ATTRIBUTE_SYSTEM != 0;
    if (is_hidden && !visible.hidden) || (is_system && !visible.system) {
        return None;
    }
    Some(Found {
        folder: folder.to_path_buf(),
        entry,
        detail: None,
    })
}

/// Where Everything is installed, for "Start Everything"; None when it isn't found.
pub fn everything_exe() -> Option<PathBuf> {
    let installed = ["ProgramFiles", "ProgramFiles(x86)"]
        .iter()
        .filter_map(std::env::var_os)
        .map(|programs| PathBuf::from(programs).join("Everything"));
    let per_user = std::env::var_os("LOCALAPPDATA")
        .map(|local| PathBuf::from(local).join("Programs").join("Everything"));
    installed
        .chain(per_user)
        .map(|folder| folder.join("Everything.exe"))
        .find(|exe| exe.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> NameQuery {
        NameQuery {
            text: text.to_owned(),
            ..NameQuery::default()
        }
    }

    fn names(found: &[Found]) -> Vec<String> {
        let mut names: Vec<String> = found
            .iter()
            .map(|f| String::from_utf16_lossy(&f.entry.name))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn everything_states_fall_back_to_walk() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("report.txt"), "x").unwrap();
        std::fs::write(d.path().join("other.txt"), "x").unwrap();
        let cancel = AtomicBool::new(false);
        for status in [
            EverythingStatus::NotRunning,
            EverythingStatus::NotInstalled,
            EverythingStatus::Indexing,
        ] {
            let mut found = Vec::new();
            let note = search_everywhere(
                &words("report"),
                Visible::default(),
                &[d.path().to_path_buf()],
                status,
                &|_| panic!("Everything isn't asked unless it's ready"),
                &cancel,
                &mut |batch| found.extend(batch),
            )
            .unwrap();
            assert_eq!(names(&found), ["report.txt"]);
            assert_eq!(note.as_deref(), status.note());
            assert!(note.is_some());
        }
        assert_eq!(
            EverythingStatus::NotRunning.note(),
            Some("Everything isn't running, so this search reads every folder.")
        );
    }

    #[test]
    fn results_are_rechecked_against_disk() {
        let d = tempfile::tempdir().unwrap();
        let kept = d.path().join("report.txt");
        std::fs::write(&kept, "x").unwrap();
        let gone = d.path().join("report-gone.txt");
        let cancel = AtomicBool::new(false);
        let mut found = Vec::new();
        let hit = |path: &Path| EverythingHit {
            path: path.display().to_string(),
            is_dir: false,
            size: 1,
            modified: 0,
        };
        let (kept_hit, gone_hit) = (hit(&kept), hit(&gone));
        let note = search_everywhere(
            &words("report"),
            Visible::default(),
            &[],
            EverythingStatus::Ready,
            &|_| Ok(vec![kept_hit.clone(), gone_hit.clone()]),
            &cancel,
            &mut |batch| found.extend(batch),
        )
        .unwrap();
        assert_eq!(note, None);
        assert_eq!(names(&found), ["report.txt"]);
        assert_eq!(found[0].folder, d.path());
    }
}

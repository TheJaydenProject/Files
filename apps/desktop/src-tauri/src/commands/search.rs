//! Name and content search (DESIGN Part II "Search", FR-6): a search's results are the
//! listing of a `search://<id>` place, in the tab that asked; Everything answers whole-PC
//! name searches when it can, and a walk does the rest.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use files_core::{Address, ErrorCode, IpcError};
use files_index::{ContentHit, ContentQuery, NameQuery, SearchError, Visible};
use files_vfs::{Found, ListingEvent, PlaceCaps};
use serde::{Deserialize, Serialize};

/// What a search looks for: names (`Ctrl+F`) or the text inside files (`Ctrl+E`).
pub enum SearchQuery {
    Names(NameQuery),
    Contents(ContentQuery),
}

/// What one search looks for, and where.
pub struct SearchSpec {
    /// The folder searched; None searches the whole PC (names only).
    root: Option<PathBuf>,
    query: SearchQuery,
    visible: Visible,
    /// A whole-PC search may ask Everything (`search.everything`).
    everything: bool,
    /// "Stop the search": the results so far stay.
    stop: Arc<AtomicBool>,
}

impl SearchSpec {
    /// A search of `root` and everything under it.
    pub fn under(root: &Path, query: SearchQuery, visible: Visible) -> SearchSpec {
        SearchSpec {
            root: Some(root.to_path_buf()),
            query,
            visible,
            everything: false,
            stop: Arc::new(AtomicBool::new(false)),
        }
    }
}

/// The searches run this session, by id, for their `search://<id>` places.
//
// SIMPLIFICATION: kept until Files quits (a few hundred bytes each); a session of many
// thousand searches keeps them all. Upgrade: drop a search once no tab or history holds it.
#[derive(Default)]
pub struct Searches {
    next: AtomicU64,
    specs: Mutex<HashMap<String, Arc<SearchSpec>>>,
}

impl Searches {
    /// Keeps `spec`; its id, for `search://<id>`.
    pub fn add(&self, spec: SearchSpec) -> String {
        let id = (self.next.fetch_add(1, Ordering::Relaxed) + 1).to_string();
        lock(&self.specs).insert(id.clone(), Arc::new(spec));
        id
    }

    pub fn get(&self, id: &str) -> Option<Arc<SearchSpec>> {
        lock(&self.specs).get(id).cloned()
    }
}

/// A search's results as a place: listing it runs the search.
pub struct SearchPlace(pub Arc<SearchSpec>);

impl files_vfs::Place for SearchPlace {
    fn list(&self, _at: &Address, cancel: &AtomicBool, on_event: &mut dyn FnMut(ListingEvent)) {
        let spec = &self.0;
        // Each run reads afresh (F5 searches again); a stop from the last run is over.
        spec.stop.store(false, Ordering::Relaxed);
        let mut sink = |batch: Vec<Found>| {
            // A newer read took the tab: the walk stops at its next folder.
            if cancel.load(Ordering::Relaxed) {
                spec.stop.store(true, Ordering::Relaxed);
                return;
            }
            on_event(ListingEvent::Found(batch));
        };
        let ran = match (&spec.query, &spec.root) {
            (SearchQuery::Contents(query), Some(root)) => {
                files_index::search_contents(root, query, spec.visible, &spec.stop, &mut |hits| {
                    sink(hits.into_iter().map(found_of_hit).collect())
                })
                .map(|()| None)
            }
            // plan_search refuses these.
            (SearchQuery::Contents(_), None) => Err(SearchError::Unreadable(
                "A contents search needs a folder.".to_owned(),
            )),
            (SearchQuery::Names(query), Some(root)) => {
                files_index::search_names(root, query, spec.visible, &spec.stop, &mut sink)
                    .map(|()| None)
            }
            // Everything turned off: every drive is walked, as the settings asked.
            (SearchQuery::Names(query), None) if !spec.everything => fixed_drives()
                .iter()
                .try_for_each(|root| {
                    files_index::search_names(root, query, spec.visible, &spec.stop, &mut sink)
                })
                .map(|()| None),
            (SearchQuery::Names(query), None) => files_index::search_everywhere(
                query,
                spec.visible,
                &fixed_drives(),
                files_index::everything_status(),
                &files_index::ask_everything,
                &spec.stop,
                &mut sink,
            ),
        };
        // A newer read took over: it reports, not this one.
        if cancel.load(Ordering::Relaxed) {
            return;
        }
        match ran {
            Ok(note) => {
                if let Some(note) = note {
                    on_event(ListingEvent::Note(note));
                }
                // Stopped or not, what was found stays and the listing is done.
                on_event(ListingEvent::Done);
            }
            Err(e) => on_event(ListingEvent::Failed(IpcError::new(
                ErrorCode::Invalid,
                e.to_string(),
            ))),
        }
    }

    fn caps(&self, _at: &Address) -> PlaceCaps {
        PlaceCaps {
            writable: true,
            recycle_bin: true,
            watch: false,
        }
    }
}

/// A content search's hit as a result: the file in its folder, with the line it matched
/// for the Match column ("12: the line").
fn found_of_hit(hit: ContentHit) -> Found {
    Found {
        folder: hit.folder,
        entry: hit.entry,
        detail: Some(format!("{}: {}", hit.line, hit.preview)),
    }
}

/// The error for a search address this session doesn't know (a tab from last time).
pub fn search_is_over() -> IpcError {
    IpcError::new(
        ErrorCode::NotFound,
        "That search has ended. Search again to see its results.",
    )
}

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchRequest {
    /// The folder searched (the tab's); left out of a whole-PC search.
    pub folder: String,
    pub text: String,
    pub match_case: bool,
    pub regex: bool,
    /// "Search everywhere": the whole PC, through Everything when it can (names only).
    pub everywhere: bool,
    /// The text inside files (`Ctrl+E`) rather than names.
    pub contents: bool,
}

/// A search started: where its results are, and why it reads every folder, if it does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SearchStarted {
    /// `search://<id>`, for the tab to open.
    pub address: String,
    pub note: Option<String>,
    /// Everything is installed but stopped: the results' menu offers "Start Everything".
    pub can_start_everything: bool,
}

/// What the tab is told of a search started at `address`, given how Everything stood
/// (None when it wasn't asked) and whether its program was found.
fn started_with(
    address: String,
    status: Option<files_index::EverythingStatus>,
    has_program: bool,
) -> SearchStarted {
    SearchStarted {
        address,
        note: status.and_then(|s| s.note()).map(str::to_owned),
        can_start_everything: has_program
            && status == Some(files_index::EverythingStatus::NotRunning),
    }
}

/// The search `request` asks for, and how Everything stands for it; refused when there is
/// nothing to look for or the pattern doesn't read. `status` is asked only for a whole-PC
/// search that may use Everything.
fn plan_search(
    request: &SearchRequest,
    visible: Visible,
    uses_everything: bool,
    status: impl FnOnce() -> files_index::EverythingStatus,
) -> Result<(SearchSpec, Option<files_index::EverythingStatus>), IpcError> {
    let invalid = |e: SearchError| IpcError::new(ErrorCode::Invalid, e.to_string());
    let text = request.text.trim();
    if text.is_empty() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Type what to search for.",
        ));
    }
    let query = if request.contents {
        if request.everywhere {
            return Err(IpcError::new(
                ErrorCode::Unsupported,
                "Search contents from a folder: reading every file on the PC would take hours.",
            ));
        }
        let query = ContentQuery {
            text: text.to_owned(),
            match_case: request.match_case,
            regex: request.regex,
        };
        files_index::check_contents(&query).map_err(invalid)?;
        SearchQuery::Contents(query)
    } else {
        let query = NameQuery {
            text: text.to_owned(),
            match_case: request.match_case,
            regex: request.regex,
        };
        files_index::check_query(&query).map_err(invalid)?;
        SearchQuery::Names(query)
    };
    if !request.everywhere {
        let Ok(Address::Local(folder)) = Address::parse(&request.folder) else {
            return Err(IpcError::new(
                ErrorCode::Unsupported,
                "Search from a folder on this PC, or search everywhere.",
            ));
        };
        return Ok((SearchSpec::under(Path::new(&folder), query, visible), None));
    }
    let status = uses_everything.then(status);
    let spec = SearchSpec {
        root: None,
        query,
        visible,
        everything: uses_everything,
        stop: Arc::new(AtomicBool::new(false)),
    };
    Ok((spec, status))
}

/// `Ctrl+F`, `Ctrl+E` and "Search everywhere": starts a search and names the place its
/// results are, for the tab to open; the note says why Everything isn't answering.
#[tauri::command(async)]
pub fn search_start(
    state: tauri::State<'_, crate::AppState>,
    request: SearchRequest,
) -> Result<SearchStarted, IpcError> {
    let (hidden, system) = state.panes.visibility();
    let uses_everything = state.settings.config().search.everything;
    let (spec, status) = plan_search(
        &request,
        Visible { hidden, system },
        uses_everything,
        files_index::everything_status,
    )?;
    let id = state.panes.searches().add(spec);
    let has_program = status.is_some() && files_index::everything_exe().is_some();
    Ok(started_with(format!("search://{id}"), status, has_program))
}

#[derive(Debug, Deserialize, specta::Type)]
pub struct SearchStopRequest {
    /// The results' place, `search://<id>`.
    pub address: String,
}

/// "Stop the search": the walk ends at its next folder, and what it found stays.
#[tauri::command]
pub fn search_stop(state: tauri::State<'_, crate::AppState>, request: SearchStopRequest) {
    if let Ok(Address::Search(id)) = Address::parse(&request.address)
        && let Some(spec) = state.panes.searches().get(&id)
    {
        spec.stop.store(true, Ordering::Relaxed);
    }
}

/// "Start Everything", under the note that it isn't running: it starts in the background.
#[tauri::command(async)]
pub fn search_start_everything() -> Result<(), IpcError> {
    let exe = files_index::everything_exe()
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "Everything isn't installed."))?;
    std::process::Command::new(exe)
        .arg("-startup")
        .spawn()
        .map_err(|e| IpcError::new(ErrorCode::Internal, format!("Everything didn't start: {e}")))?;
    Ok(())
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The roots of this PC's own drives, which a whole-PC walk reads.
fn fixed_drives() -> Vec<PathBuf> {
    files_win::drives()
        .into_iter()
        .filter(|drive| drive.kind == files_win::DriveKind::Fixed)
        .map(|drive| PathBuf::from(format!(r"{}:\", drive.letter)))
        .collect()
}

#[cfg(test)]
mod tests {
    use files_index::EverythingStatus;

    use super::*;

    fn asked(text: &str, regex: bool, everywhere: bool) -> SearchRequest {
        SearchRequest {
            folder: r"C:\Users\u".to_owned(),
            text: text.to_owned(),
            match_case: false,
            regex,
            everywhere,
            contents: false,
        }
    }

    #[test]
    fn a_contents_search_stays_in_its_folder() {
        let contents = |everywhere| SearchRequest {
            contents: true,
            ..asked("needle", false, everywhere)
        };
        let (spec, status) = plan_search(&contents(false), Visible::default(), true, || {
            panic!("a contents search doesn't ask Everything")
        })
        .unwrap();
        assert!(matches!(spec.query, SearchQuery::Contents(ref q) if q.text == "needle"));
        assert_eq!(spec.root.as_deref(), Some(Path::new(r"C:\Users\u")));
        assert_eq!(status, None);
        let refused = plan_search(&contents(true), Visible::default(), true, || {
            panic!("refused first")
        })
        .err()
        .map(|e| e.message);
        assert_eq!(
            refused.as_deref(),
            Some("Search contents from a folder: reading every file on the PC would take hours.")
        );
        let broken = SearchRequest {
            regex: true,
            ..contents(false)
        };
        let broken = SearchRequest {
            text: "(open".to_owned(),
            ..broken
        };
        assert!(plan_search(&broken, Visible::default(), true, || panic!("refused")).is_err());
    }

    #[test]
    fn a_search_needs_words_and_a_pattern_that_reads() {
        let refused = |request: &SearchRequest| {
            plan_search(request, Visible::default(), true, || {
                EverythingStatus::Ready
            })
            .err()
            .map(|e| e.message)
        };
        assert_eq!(
            refused(&asked("  ", false, false)).as_deref(),
            Some("Type what to search for.")
        );
        let broken = refused(&asked("(unclosed", true, false)).unwrap();
        assert!(
            broken.starts_with("The regular expression doesn't read"),
            "{broken}"
        );
    }

    #[test]
    fn only_a_whole_pc_search_says_how_everything_stands() {
        let (spec, status) = plan_search(
            &asked("report", false, false),
            Visible::default(),
            true,
            || panic!("a folder's search doesn't ask Everything"),
        )
        .unwrap();
        assert_eq!(spec.root.as_deref(), Some(Path::new(r"C:\Users\u")));
        assert_eq!(status, None);
        let (spec, status) = plan_search(
            &asked("report", false, true),
            Visible::default(),
            true,
            || EverythingStatus::NotRunning,
        )
        .unwrap();
        assert_eq!(spec.root, None);
        assert_eq!(status, Some(EverythingStatus::NotRunning));
        // Everything turned off in the settings: the walk needs no note.
        let (spec, status) = plan_search(
            &asked("report", false, true),
            Visible::default(),
            false,
            || panic!("Everything is off"),
        )
        .unwrap();
        assert!(!spec.everything);
        assert_eq!(status, None);
    }

    #[test]
    fn a_stopped_everything_can_be_started_from_the_results() {
        let started = |status| started_with("search://1".to_owned(), status, true);
        assert_eq!(started(None).note, None);
        let stopped = started(Some(EverythingStatus::NotRunning));
        assert_eq!(stopped.note.as_deref(), EverythingStatus::NotRunning.note());
        assert!(stopped.can_start_everything);
        // Missing or indexing: nothing to start.
        assert!(!started(Some(EverythingStatus::NotInstalled)).can_start_everything);
        assert!(!started(Some(EverythingStatus::Indexing)).can_start_everything);
        assert!(
            !started_with(
                "search://1".to_owned(),
                Some(EverythingStatus::NotRunning),
                false
            )
            .can_start_everything
        );
    }
}

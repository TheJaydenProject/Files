//! The listing model (DESIGN D-13, 8.6): Rust owns every entry of an open folder; the
//! UI asks for the rows on screen.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use files_core::SortField;
use files_win::{RawEntry, sort_key};
use serde::{Deserialize, Serialize};

use crate::columns::{ColumnValue, GitBadge};
use crate::groups::{GroupBy, GroupFacts, GroupLabel, Tz, group_of, unread_group};
use crate::{Found, Selection};

/// FILETIME of the Unix epoch, in 100 ns ticks since 1601.
const UNIX_EPOCH_FILETIME: i64 = 116_444_736_000_000_000;

/// An entry's place in its listing; stable while the listing lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
pub struct EntryId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct SortSpec {
    pub field: SortField,
    pub descending: bool,
    pub folders_first: bool,
}

impl Default for SortSpec {
    fn default() -> Self {
        Self {
            field: SortField::Name,
            descending: false,
            folders_first: true,
        }
    }
}

/// One row as the UI shows it. The 64-bit fields carry `#[specta(type = u32)]` only so
/// TypeScript sees a plain `number` (specta writes f64 as `number | null`); the values
/// stay below 2^53, which a JavaScript number holds exactly.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    pub id: EntryId,
    pub name: String,
    pub is_dir: bool,
    /// `None` for folders.
    #[specta(type = Option<u32>)]
    pub size: Option<u64>,
    /// Milliseconds since 1970.
    #[specta(type = u32)]
    pub modified_ms: i64,
    pub attributes: u32,
    /// "Text Document", as Explorer's Type column says; empty until the app fills it in
    /// (the shell's names come from files-shell, which this crate doesn't use).
    pub type_name: String,
    /// This PC's columns, on a drive's row only; the app fills them in.
    pub drive: Option<DriveColumns>,
    /// Chosen (Space, Ctrl+A, Shift+movement); false for every row while the selection
    /// follows the cursor, which only the window knows.
    pub selected: bool,
    /// The cells of the columns the window asked for, in the same order; the app fills
    /// them in (empty when it asked for none).
    pub values: Vec<ColumnValue>,
    /// Set on a group's header row (DESIGN 8.6), which stands for no entry: its id names
    /// nothing, and the other fields are empty.
    pub group: Option<GroupHeader>,
    /// Git's state for the badges and the name's colour; the app fills it in (None outside
    /// git, for entries git ignores, and for clean ones unless `git.clean` marks them).
    pub git: Option<GitBadge>,
    /// The folder a search result is in, for its path; the app fills it in (None outside
    /// search results).
    pub folder: Option<String>,
    /// OneDrive's state for a cloud file's badge (B-28); None for any other entry.
    pub cloud: Option<CloudBadge>,
}

/// A cloud file's state, as its badge shows it (B-28).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum CloudBadge {
    /// Its data is in the cloud; opening it downloads it.
    OnlineOnly,
    /// Downloaded; OneDrive may free its space again.
    OnThisPc,
    /// Always kept on this device.
    AlwaysKept,
}

/// A group's header row: Part II's bucket name, and how many rows the group holds.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
pub struct GroupHeader {
    pub title: String,
    pub count: u32,
}

/// A drive's columns in This PC (DESIGN Part II): Free Space, Percent Full, Filesystem;
/// its Size column is the total. The 64-bit sizes are typed as numbers, as Row's are.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DriveColumns {
    /// "C".
    pub letter: String,
    #[specta(type = u32)]
    pub total: u64,
    #[specta(type = u32)]
    pub free: u64,
    pub percent_full: u32,
    pub filesystem: String,
}

/// An entry as a thumbnail's cache key needs it (DESIGN 8.5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EntryFacts {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified_ms: i64,
    pub created_ms: i64,
    pub accessed_ms: i64,
    pub attributes: u32,
    /// 0 when the drive doesn't give one.
    pub file_id: u128,
}

/// A change to an open folder, as watching reports it.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// Created or changed: the entry as it is now. It replaces an entry of the same name.
    Upsert(RawEntry),
    /// The entry of this name is gone.
    Removed(Vec<u16>),
    /// `from` was renamed; `to` is the entry as it is now. It keeps its id, and replaces
    /// an entry that already had the new name.
    Renamed { from: Vec<u16>, to: RawEntry },
}

/// A fixed-size record; names and sort keys live in two shared buffers.
struct Record {
    name: (u32, u32),
    key: (u32, u32),
    attributes: u32,
    size: u64,
    modified_ms: i64,
    created_ms: i64,
    accessed_ms: i64,
    /// 0 when the drive doesn't give one, or the entry came from a single lookup.
    file_id: u128,
    /// Removed from the folder; the record stays so other entries keep their ids.
    is_gone: bool,
    /// A folder whose size was counted (FR-8): `size` holds it.
    is_sized: bool,
    /// A cloud placeholder (OneDrive's reparse tag): its badge shows even when its
    /// attributes say nothing (B-28).
    is_cloud: bool,
}

impl Record {
    fn is_dir(&self) -> bool {
        self.attributes & files_win::FILE_ATTRIBUTE_DIRECTORY != 0
    }

    /// The badge OneDrive's state gives it; None for any other entry.
    fn cloud(&self) -> Option<CloudBadge> {
        match files_win::cloud_state(self.attributes, self.is_cloud) {
            files_win::CloudState::NotCloud => None,
            files_win::CloudState::OnlineOnly => Some(CloudBadge::OnlineOnly),
            files_win::CloudState::OnThisPc => Some(CloudBadge::OnThisPc),
            files_win::CloudState::AlwaysKept => Some(CloudBadge::AlwaysKept),
        }
    }

    fn size(&self) -> Option<u64> {
        (!self.is_dir() || self.is_sized).then_some(self.size)
    }
}

pub struct Listing {
    sort: SortSpec,
    names: Vec<u16>,
    keys: Vec<u8>,
    records: Vec<Record>,
    /// Record indexes in display order, filter applied.
    view: Vec<u32>,
    /// Lower-cased, for matching; empty means no filter.
    filter_lower: String,
    /// As typed, for showing.
    filter: String,
    version: u64,
    /// The version it started at: names this listing among a pane's listings.
    first_version: u64,
    folders: u32,
    files: u32,
    bytes: u64,
    /// Records marked gone.
    gone: usize,
    /// Whether hidden entries (the attribute, or a name starting with a dot) and system
    /// entries are in the view; the counts include them either way.
    show_hidden: bool,
    show_system: bool,
    /// Live records by lower-cased name; built when the first change arrives, so a folder
    /// that never changes doesn't pay for it.
    by_name: Option<HashMap<String, u32>>,
    /// Turns a name into the key it sorts by: Windows' own order, unless the listing
    /// says otherwise (This PC sorts drives by letter).
    name_key: fn(&[u16]) -> Vec<u8>,
    selection: Selection,
    /// Each record's type name while the listing sorts by Type (one shared copy per
    /// extension); empty otherwise, so other sorts never ask for type names.
    types: Vec<Arc<str>>,
    type_by_ext: HashMap<String, Arc<str>>,
    /// Each record's key while the listing sorts by one of the Books shelf's columns
    /// (Title, Author, Progress, Server): the text or the percent it sorts by; empty
    /// otherwise, so other sorts never read a book.
    book_keys: Vec<BookSortKey>,
    /// What the rows are grouped by, whether groups have header rows, and the moment
    /// and time zone the date groups are counted from.
    group_by: GroupBy,
    group_headers: bool,
    group_now: i64,
    group_tz: Tz,
    /// Each record's group while grouping, as an index into `group_labels`.
    record_groups: Vec<u32>,
    group_labels: Vec<GroupLabel>,
    group_index: HashMap<GroupLabel, u32>,
    /// Types' names as the Type groups show them, by extension.
    type_titles: HashMap<String, Arc<str>>,
    /// A checksum grouping's labels, by lower-cased entry name, as the app gave them.
    group_given: HashMap<String, GroupLabel>,
    /// When each counted folder's walk began, by record: a change after it undoes the
    /// count. Kept beside the records, as few folders are counted.
    sized_at: HashMap<u32, i64>,
    /// The header rows: where each group starts in `view` and how many rows it holds.
    spans: Vec<Span>,
    /// Each search result's folder, by record, as an index into `found_folders`; empty in
    /// a folder's listing.
    found: Vec<u32>,
    /// The folders results were found in, each once.
    found_folders: Vec<FoundFolder>,
    found_index: HashMap<PathBuf, u32>,
    /// What a content search matched in each result, by record; beside `found`.
    found_details: Vec<Option<Box<str>>>,
}

/// A book's key for the shelf column a listing sorts by: its title or authors in lower
/// case, or how far it's read (unread first).
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord)]
struct BookSortKey {
    text: Box<str>,
    percent: Option<u32>,
}

/// Whether `field` is one of the Books shelf's columns.
fn is_book_field(field: SortField) -> bool {
    matches!(
        field,
        SortField::Title | SortField::Author | SortField::Progress | SortField::Server
    )
}

/// A folder search results were found in.
struct FoundFolder {
    path: PathBuf,
    /// As the Folder column and its group show it.
    shown: String,
    /// `shown` lower-cased, for sorting.
    key: String,
}

/// One group's run of rows in the view.
struct Span {
    at: usize,
    group: u32,
    count: u32,
}

/// What a row of the view shows.
enum Place {
    /// The entry at this position of `view`.
    Entry(usize),
    /// This group's header.
    Header(usize),
}

impl Listing {
    pub fn new(sort: SortSpec) -> Listing {
        Self::starting_at(sort, 0)
    }

    /// A fresh listing whose versions carry on from `version`, so they keep rising
    /// across navigation in one pane.
    pub fn starting_at(sort: SortSpec, version: u64) -> Listing {
        Listing {
            sort,
            names: Vec::new(),
            keys: Vec::new(),
            records: Vec::new(),
            view: Vec::new(),
            filter_lower: String::new(),
            filter: String::new(),
            version,
            first_version: version,
            folders: 0,
            files: 0,
            bytes: 0,
            gone: 0,
            show_hidden: true,
            show_system: true,
            by_name: None,
            name_key: sort_key,
            selection: Selection::FollowsCursor,
            types: Vec::new(),
            type_by_ext: HashMap::new(),
            book_keys: Vec::new(),
            group_by: GroupBy::None,
            group_headers: false,
            group_now: 0,
            group_tz: Tz::default(),
            record_groups: Vec::new(),
            group_labels: Vec::new(),
            group_index: HashMap::new(),
            type_titles: HashMap::new(),
            group_given: HashMap::new(),
            sized_at: HashMap::new(),
            spans: Vec::new(),
            found: Vec::new(),
            found_folders: Vec::new(),
            found_index: HashMap::new(),
            found_details: Vec::new(),
        }
    }

    /// Sorts names by `key` instead of Windows' order. Set before any entry arrives:
    /// the keys of entries already here stay as they were.
    pub fn set_name_key(&mut self, key: fn(&[u16]) -> Vec<u8>) {
        self.name_key = key;
    }

    /// Search results, each with the folder it was found in (`found_folder`); a search's
    /// listing takes all its entries this way, so every record has its folder.
    pub fn push_found(&mut self, found: Vec<Found>) {
        let mut entries = Vec::with_capacity(found.len());
        for Found {
            folder,
            entry,
            detail,
        } in found
        {
            self.found_details.push(detail.map(String::into_boxed_str));
            let at = match self.found_index.get(&folder) {
                Some(&at) => at,
                None => {
                    let at = index(self.found_folders.len());
                    let shown = folder.display().to_string();
                    self.found_folders.push(FoundFolder {
                        path: folder.clone(),
                        key: shown.to_lowercase(),
                        shown,
                    });
                    self.found_index.insert(folder, at);
                    at
                }
            };
            self.found.push(at);
            entries.push(entry);
        }
        self.push_batch(&entries);
    }

    /// The folder search result `id` was found in; None in a folder's listing.
    pub fn found_folder(&self, id: EntryId) -> Option<&Path> {
        let at = *self.found.get(usize::try_from(id.0).ok()?)?;
        Some(&self.found_folders[at as usize].path)
    }

    /// What a content search matched in result `id`; None for any other entry.
    pub fn found_detail(&self, id: EntryId) -> Option<&str> {
        self.found_details
            .get(usize::try_from(id.0).ok()?)?
            .as_deref()
    }

    /// Record `i`'s folder as shown, when it is a search result.
    fn found_shown(&self, i: u32) -> Option<&FoundFolder> {
        let at = *self.found.get(i as usize)?;
        self.found_folders.get(at as usize)
    }

    /// Sorts the batch on its own and merges it into the view in one linear pass, so a
    /// big folder never re-sorts what is already on screen.
    pub fn push_batch(&mut self, batch: &[RawEntry]) {
        let first = self.records.len();
        for entry in batch {
            self.add(entry);
        }
        let mut fresh: Vec<u32> = (first..self.records.len())
            .map(index)
            .filter(|&i| self.passes(i))
            .collect();
        fresh.sort_unstable_by(|&a, &b| self.compare(a, b));
        let old = std::mem::take(&mut self.view);
        let mut merged = Vec::with_capacity(old.len() + fresh.len());
        let (mut i, mut j) = (0, 0);
        while i < old.len() && j < fresh.len() {
            if self.compare(old[i], fresh[j]) == Ordering::Greater {
                merged.push(fresh[j]);
                j += 1;
            } else {
                merged.push(old[i]);
                i += 1;
            }
        }
        merged.extend_from_slice(&old[i..]);
        merged.extend_from_slice(&fresh[j..]);
        self.view = merged;
        self.respan();
        self.version += 1;
    }

    /// Groups the rows (DESIGN Part II), with a header row per group when `headers` is
    /// on (the details views); `now_ms` and `tz` place the date groups.
    pub fn set_group(&mut self, by: GroupBy, headers: bool, now_ms: i64, tz: Tz) {
        if (by, now_ms, tz) != (self.group_by, self.group_now, self.group_tz) {
            self.record_groups.clear();
            self.group_labels.clear();
            self.group_index.clear();
        }
        (self.group_by, self.group_headers) = (by, headers);
        (self.group_now, self.group_tz) = (now_ms, tz);
        self.note_groups();
        self.rebuild_view();
    }

    /// The groups of a checksum or git grouping, by entry name; an entry without one is
    /// "Not read yet".
    pub fn set_group_labels(&mut self, labels: HashMap<String, GroupLabel>) {
        self.group_given = labels
            .into_iter()
            .map(|(name, label)| (name.to_lowercase(), label))
            .collect();
        self.record_groups.clear();
        self.group_labels.clear();
        self.group_index.clear();
        self.rebuild_view();
    }

    /// Something the rows show changed outside the listing (a checksum was read): a new
    /// version, so windows ask for the rows again.
    pub fn touch(&mut self) {
        self.version += 1;
    }

    /// What the rows are grouped by, and whether groups have header rows.
    pub fn group(&self) -> (GroupBy, bool) {
        (self.group_by, self.group_headers)
    }

    /// An empty listing for the next read of a folder, keeping this one's sort,
    /// visibility and grouping; its date groups count from now.
    pub fn fresh(&self) -> Listing {
        let mut next = Listing::starting_at(self.sort, self.version + 1);
        next.set_visibility(self.show_hidden, self.show_system);
        next.group_by = self.group_by;
        next.group_headers = self.group_headers;
        next.group_tz = self.group_tz;
        next.group_now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| {
                i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
            });
        next
    }

    pub fn set_sort(&mut self, sort: SortSpec) {
        if sort.field != self.sort.field {
            self.book_keys.clear();
        }
        self.sort = sort;
        self.note_types();
        self.rebuild_view();
    }

    /// Case-insensitive part of the name; "" clears it.
    pub fn set_filter(&mut self, text: &str) {
        self.filter_lower = text.to_lowercase();
        self.filter = text.to_owned();
        self.rebuild_view();
    }

    /// `[folders] hidden` and `system`. A new listing shows everything.
    pub fn set_visibility(&mut self, show_hidden: bool, show_system: bool) {
        if (show_hidden, show_system) == (self.show_hidden, self.show_system) {
            return;
        }
        (self.show_hidden, self.show_system) = (show_hidden, show_system);
        self.rebuild_view();
    }

    /// (show hidden, show system).
    pub fn visibility(&self) -> (bool, bool) {
        (self.show_hidden, self.show_system)
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn sort(&self) -> SortSpec {
        self.sort
    }

    /// The filter as typed, "" for none; matching ignores case.
    pub fn filter(&self) -> &str {
        &self.filter
    }

    pub fn first_version(&self) -> u64 {
        self.first_version
    }

    /// The rows shown: the entries in view, and a header for each group when grouping
    /// with headers.
    pub fn rows_in_view(&self) -> usize {
        self.view.len() + self.spans.len()
    }

    pub fn total(&self) -> usize {
        self.records.len() - self.gone
    }

    /// Folders, files and the bytes of the files, over every entry (the filter aside).
    pub fn counts(&self) -> (u32, u32, u64) {
        (self.folders, self.files, self.bytes)
    }

    pub fn window(&self, first_row: usize, count: usize) -> Vec<Row> {
        let end = first_row.saturating_add(count).min(self.rows_in_view());
        (first_row..end)
            .filter_map(|row| match self.place(row)? {
                Place::Entry(at) => Some(self.row(self.view[at])),
                Place::Header(group) => Some(self.header_row(group)),
            })
            .collect()
    }

    /// Where `name` is in the view, ignoring case as Windows names do.
    pub fn find_row_by_name(&self, name: &str) -> Option<usize> {
        let wanted = name.to_lowercase();
        self.view
            .iter()
            .position(|&i| self.name_of(i).to_lowercase() == wanted)
            .map(|at| self.row_at(at))
    }

    /// Where entry `id` is in the view; None when it is gone or filtered out.
    pub fn row_of(&self, id: EntryId) -> Option<usize> {
        self.view
            .iter()
            .position(|&i| i == id.0)
            .map(|at| self.row_at(at))
    }

    /// What row `row` shows; None past the end.
    fn place(&self, row: usize) -> Option<Place> {
        if self.spans.is_empty() {
            return (row < self.view.len()).then_some(Place::Entry(row));
        }
        // Group g's header is row `at + g`: the last header at or before `row`.
        let (mut low, mut high) = (0, self.spans.len());
        while low < high {
            let mid = usize::midpoint(low, high);
            if self.spans[mid].at + mid <= row {
                low = mid + 1;
            } else {
                high = mid;
            }
        }
        let group = low.checked_sub(1)?;
        if row == self.spans[group].at + group {
            return Some(Place::Header(group));
        }
        let at = row - group - 1;
        (at < self.view.len()).then_some(Place::Entry(at))
    }

    /// The row showing the entry at `at` in the view: past every header before it.
    fn row_at(&self, at: usize) -> usize {
        at + self.spans.partition_point(|span| span.at <= at)
    }

    /// Group `group`'s header row: its title and size; the id names no entry.
    fn header_row(&self, group: usize) -> Row {
        let span = &self.spans[group];
        let title = self.group_labels[span.group as usize].title.clone();
        Row {
            id: EntryId(u32::MAX),
            name: title.clone(),
            is_dir: false,
            size: None,
            modified_ms: 0,
            attributes: 0,
            type_name: String::new(),
            drive: None,
            selected: false,
            values: Vec::new(),
            git: None,
            folder: None,
            cloud: None,
            group: Some(GroupHeader {
                title,
                count: span.count,
            }),
        }
    }

    pub fn entry(&self, id: EntryId) -> Option<Row> {
        let record = self.records.get(usize::try_from(id.0).ok()?)?;
        (!record.is_gone).then(|| self.row(id.0))
    }

    /// What names an entry's thumbnail in the cache; None when it is gone.
    pub fn facts(&self, id: EntryId) -> Option<EntryFacts> {
        let record = self.records.get(usize::try_from(id.0).ok()?)?;
        (!record.is_gone).then(|| EntryFacts {
            name: self.name_of(id.0),
            is_dir: record.is_dir(),
            size: record.size,
            modified_ms: record.modified_ms,
            created_ms: record.created_ms,
            accessed_ms: record.accessed_ms,
            attributes: record.attributes,
            file_id: record.file_id,
        })
    }

    pub fn selection(&self) -> &Selection {
        &self.selection
    }

    /// Ctrl+A: every row shown. When every entry is shown, no row is visited.
    pub fn select_all(&mut self) {
        self.selection = if self.view.len() == self.total() {
            Selection::all()
        } else {
            self.chosen_as(self.view.clone())
        };
        self.version += 1;
    }

    /// A folder's counted size (FR-8), shown in Size and sorted by; false when `name`
    /// isn't a folder here.
    pub fn set_folder_size(&mut self, name: &str, bytes: u64, counted_ms: i64) -> bool {
        // By the name index: "all folders" tells thousands of sizes, one lookup each.
        self.index_names();
        let found = self
            .by_name
            .as_ref()
            .and_then(|by_name| by_name.get(&name.to_lowercase()).copied());
        let Some(at) = found.filter(|&i| {
            let r = self.record(i);
            !r.is_gone && r.is_dir()
        }) else {
            return false;
        };
        let record = &mut self.records[at as usize];
        record.size = bytes;
        record.is_sized = true;
        self.sized_at.insert(at, counted_ms);
        // The bytes counted change the totals' order only when sorting by size.
        if self.sort.field == SortField::Size {
            self.rebuild_view();
        } else {
            self.version += 1;
        }
        true
    }

    /// "Select the marked files": exactly the shown entries with these names, ignoring
    /// case as Windows names do.
    pub fn select_names(&mut self, names: &[String]) {
        let wanted: std::collections::HashSet<String> =
            names.iter().map(|n| n.to_lowercase()).collect();
        let chosen = self
            .view
            .iter()
            .copied()
            .filter(|&i| wanted.contains(&self.name_of(i).to_lowercase()))
            .collect();
        self.selection = self.chosen_as(chosen);
        self.version += 1;
    }

    /// Ctrl+D: nothing.
    pub fn select_none(&mut self) {
        self.selection = Selection::none();
        self.version += 1;
    }

    /// Plain movement: the row under the cursor is the selection again.
    pub fn follow_cursor(&mut self) {
        if !self.selection.is_following() {
            self.selection = Selection::FollowsCursor;
            self.version += 1;
        }
    }

    /// Space: the entry at view row `row` in or out. `cursor` is the cursor's row, which
    /// stays chosen when the selection followed it.
    pub fn toggle_row(&mut self, row: usize, cursor: Option<usize>) {
        let Some(id) = self.id_at(row) else {
            return;
        };
        let cursor = cursor.and_then(|r| self.id_at(r));
        self.selection.toggle(id, cursor);
        self.version += 1;
    }

    /// Ctrl+movement: the cursor's row stays chosen as the cursor leaves it.
    pub fn keep_cursor(&mut self, cursor: Option<usize>) {
        if self.selection.is_following() {
            let cursor = cursor.and_then(|r| self.id_at(r));
            self.selection.fix(cursor);
            self.version += 1;
        }
    }

    /// Ctrl+Shift+I: the rows shown swap chosen and not chosen; what the filter or the
    /// hidden setting hides stays unchosen.
    pub fn invert_selection(&mut self, cursor: Option<usize>) {
        let cursor = cursor.and_then(|r| self.id_at(r));
        self.selection.fix(cursor);
        if self.view.len() == self.total() {
            self.selection.swap();
        } else {
            let chosen = self
                .view
                .iter()
                .copied()
                .filter(|&i| !self.selection.contains(EntryId(i)))
                .collect();
            self.selection = self.chosen_as(chosen);
        }
        self.version += 1;
    }

    /// Shift+movement: exactly the view rows from `from` to `to`, either way round;
    /// group headers between them choose nothing.
    pub fn select_rows(&mut self, from: usize, to: usize) {
        let last = self.rows_in_view().saturating_sub(1);
        let (low, high) = (from.min(to).min(last), from.max(to).min(last));
        let entry = |row| match self.place(row) {
            Some(Place::Entry(at)) => Some(at),
            _ => None,
        };
        let first = (low..=high).find_map(entry);
        let end = (low..=high).rev().find_map(entry);
        self.selection = match (first, end) {
            (Some(first), Some(end)) if !self.view.is_empty() => {
                self.chosen_as(self.view[first..=end].to_vec())
            }
            _ => Selection::none(),
        };
        self.version += 1;
    }

    /// Folders, files and the bytes of the files chosen among the rows shown; None while
    /// the selection follows the cursor, whose row the window counts.
    ///
    /// SIMPLIFICATION: counted over the rows shown on every call, which the app makes
    /// once per change while something is chosen; at a million rows that is a few
    /// milliseconds. Upgrade: keep running totals as entries are chosen, come and go.
    pub fn selected_counts(&self) -> Option<(u32, u32, u64)> {
        if self.selection.is_following() {
            return None;
        }
        let mut counts = (0, 0, 0);
        for i in self.chosen_rows() {
            let r = self.record(i);
            if r.is_dir() {
                counts.0 += 1;
            } else {
                counts.1 += 1;
                counts.2 += r.size;
            }
        }
        Some(counts)
    }

    /// How many entries an operation acts on (see `chosen_names`), without naming them.
    pub fn chosen_count(&self, cursor: Option<EntryId>) -> usize {
        if self.selection.is_following() {
            return usize::from(cursor.is_some_and(|id| self.row_of(id).is_some()));
        }
        self.chosen_rows().count()
    }

    /// What an operation acts on, in view order: the chosen rows that are shown, or,
    /// while the selection follows the cursor, the entry `cursor` if it is still shown.
    /// What an operation acts on, as `chosen_names` says, by entry.
    pub fn chosen_ids(&self, cursor: Option<EntryId>) -> Vec<EntryId> {
        if self.selection.is_following() {
            return cursor
                .filter(|&id| self.row_of(id).is_some())
                .into_iter()
                .collect();
        }
        self.chosen_rows().map(EntryId).collect()
    }

    pub fn chosen_names(&self, cursor: Option<EntryId>) -> Vec<String> {
        if self.selection.is_following() {
            return cursor
                .filter(|&id| self.row_of(id).is_some())
                .map(|id| self.name_of(id.0))
                .into_iter()
                .collect();
        }
        self.chosen_rows().map(|i| self.name_of(i)).collect()
    }
    /// Applies one change from watching; false when it changed nothing, and then the
    /// version stays as it was.
    pub fn apply(&mut self, change: Change) -> bool {
        self.index_names();
        let changed = match change {
            Change::Upsert(entry) => match self.find(&entry.name) {
                Some(i) => self.update(i, &entry),
                None => {
                    let i = self.add(&entry);
                    self.view_insert(i);
                    true
                }
            },
            Change::Removed(name) => self.find(&name).map(|i| self.remove(i)).is_some(),
            Change::Renamed { from, to } => match self.find(&from) {
                Some(i) => {
                    if let Some(other) = self.find(&to.name).filter(|&j| j != i) {
                        self.remove(other);
                    }
                    self.update(i, &to)
                }
                None => return self.apply(Change::Upsert(to)),
            },
        };
        if changed {
            self.version += 1;
        }
        changed
    }

    /// Makes the listing match `entries`, a fresh read of the whole folder (after the
    /// watch lost track, or a poll). Entries are matched by file id where the drive gives
    /// one, else by name, and keep their ids; the rest come and go. False when nothing
    /// changed.
    pub fn replace_all(&mut self, entries: Vec<RawEntry>) -> bool {
        self.index_names();
        let by_id: HashMap<u128, u32> = self
            .live()
            .filter(|&i| self.record(i).file_id != 0)
            .map(|i| (self.record(i).file_id, i))
            .collect();
        let mut is_matched = vec![false; self.records.len()];
        let mut pairs = Vec::new();
        let mut fresh = Vec::new();
        for (k, entry) in entries.iter().enumerate() {
            let found = (entry.file_id != 0)
                .then(|| by_id.get(&entry.file_id).copied())
                .flatten()
                .or_else(|| self.find(&entry.name))
                .filter(|&i| !is_matched[i as usize]);
            match found {
                Some(i) => {
                    is_matched[i as usize] = true;
                    pairs.push((i, k));
                }
                None => fresh.push(k),
            }
        }
        let mut changed = false;
        for (i, k) in pairs {
            if self.differs(i, &entries[k]) {
                self.set_fields(i, &entries[k]);
                changed = true;
            }
        }
        for (i, &matched) in is_matched.iter().enumerate() {
            if !matched && !self.records[i].is_gone {
                self.records[i].is_gone = true;
                self.gone += 1;
                changed = true;
            }
        }
        for k in fresh {
            self.add(&entries[k]);
            changed = true;
        }
        if changed {
            self.by_name = None;
            self.index_names();
            self.recount();
            self.rebuild_view();
        }
        changed
    }

    /// Appends a record and counts it; returns its index.
    fn add(&mut self, entry: &RawEntry) -> u32 {
        let (name, key) = self.store_name(&entry.name);
        let i = index(self.records.len());
        self.records.push(Record {
            name,
            key,
            attributes: entry.attributes,
            size: entry.size,
            modified_ms: to_unix_ms(entry.modified),
            created_ms: to_unix_ms(entry.created),
            accessed_ms: to_unix_ms(entry.accessed),
            file_id: entry.file_id,
            is_gone: false,
            is_sized: false,
            is_cloud: files_win::is_cloud_tag(entry.reparse_tag),
        });
        self.note_types();
        self.note_book_keys();
        self.note_groups();
        self.tally(i, true);
        if let Some(by_name) = &mut self.by_name {
            by_name.insert(lower(&entry.name), i);
        }
        // Select All chose what was there; what arrives later isn't chosen.
        if let Selection::AllExcept(left_out) = &mut self.selection {
            left_out.insert(EntryId(i));
        }
        i
    }

    /// Puts a name and its sort key in the shared buffers.
    fn store_name(&mut self, name: &[u16]) -> ((u32, u32), (u32, u32)) {
        let at = (index(self.names.len()), index(name.len()));
        self.names.extend_from_slice(name);
        let key_bytes = (self.name_key)(name);
        let key = (index(self.keys.len()), index(key_bytes.len()));
        self.keys.extend_from_slice(&key_bytes);
        (at, key)
    }

    /// Changes record `i` to `entry`, keeping its id, and moves it to its new place.
    fn update(&mut self, i: u32, entry: &RawEntry) -> bool {
        if !self.differs(i, entry) {
            return false;
        }
        self.view_remove(i);
        self.tally(i, false);
        let old = self.name_of(i).to_lowercase();
        self.set_fields(i, entry);
        let new = lower(&entry.name);
        if old != new
            && let Some(by_name) = &mut self.by_name
        {
            by_name.remove(&old);
            by_name.insert(new, i);
        }
        self.tally(i, true);
        self.view_insert(i);
        true
    }

    fn remove(&mut self, i: u32) {
        self.view_remove(i);
        self.tally(i, false);
        let name = self.name_of(i).to_lowercase();
        if let Some(by_name) = &mut self.by_name {
            by_name.remove(&name);
        }
        self.records[i as usize].is_gone = true;
        self.gone += 1;
    }

    fn differs(&self, i: u32, entry: &RawEntry) -> bool {
        let r = self.record(i);
        let (start, len) = r.name;
        self.names[start as usize..(start + len) as usize] != entry.name[..]
            || r.attributes != entry.attributes
            || r.size != entry.size
            || r.modified_ms != to_unix_ms(entry.modified)
            || r.created_ms != to_unix_ms(entry.created)
            || r.accessed_ms != to_unix_ms(entry.accessed)
            || (entry.file_id != 0 && r.file_id != entry.file_id)
    }

    /// Writes `entry` over record `i`; the view, the counts and the name index are the
    /// caller's to keep up.
    fn set_fields(&mut self, i: u32, entry: &RawEntry) {
        let (start, len) = self.record(i).name;
        let is_same_name = self.names[start as usize..(start + len) as usize] == entry.name[..];
        let names = (!is_same_name).then(|| self.store_name(&entry.name));
        let r = &mut self.records[i as usize];
        if let Some((name, key)) = names {
            r.name = name;
            r.key = key;
        }
        // A folder whose own contents changed after its count began loses the count. Being
        // read (as the count's own walk reads it) moves only its access time, and Windows
        // may write down a change from before the count a moment late.
        let modified_ms = to_unix_ms(entry.modified);
        if r.is_sized && self.sized_at.get(&i).is_none_or(|&at| modified_ms > at) {
            r.is_sized = false;
            self.sized_at.remove(&i);
        }
        if !r.is_sized {
            r.size = entry.size;
        }
        r.attributes = entry.attributes;
        r.is_cloud = files_win::is_cloud_tag(entry.reparse_tag);
        r.modified_ms = modified_ms;
        r.created_ms = to_unix_ms(entry.created);
        r.accessed_ms = to_unix_ms(entry.accessed);
        // A single lookup reports no file id; the one from the folder read stays.
        if entry.file_id != 0 {
            r.file_id = entry.file_id;
        }
        // A new name may be a new type, and a changed book new keys.
        if !is_same_name && (i as usize) < self.types.len() {
            self.types[i as usize] = self.type_of(i);
        }
        if (i as usize) < self.book_keys.len() {
            self.book_keys[i as usize] = self.book_key_of(i);
        }
        // A new size, date or name may be a new group.
        if (i as usize) < self.record_groups.len() {
            self.record_groups[i as usize] = self.group_of_record(i);
        }
    }

    /// While sorting by Type: the type names of records that have none yet.
    fn note_types(&mut self) {
        if self.sort.field != SortField::Type {
            return;
        }
        while self.types.len() < self.records.len() {
            let name = self.type_of(index(self.types.len()));
            self.types.push(name);
        }
    }

    /// While sorting by a Books shelf column: the keys of records that have none yet.
    fn note_book_keys(&mut self) {
        if !is_book_field(self.sort.field) {
            return;
        }
        while self.book_keys.len() < self.records.len() {
            let key = self.book_key_of(index(self.book_keys.len()));
            self.book_keys.push(key);
        }
    }

    /// Record `i`'s key for the shelf column it's sorted by: a book on the shelf (a found
    /// entry, with its folder) as the app reads it; anything else sorts as empty.
    fn book_key_of(&self, i: u32) -> BookSortKey {
        let Some(folder) = self.found_shown(i) else {
            return BookSortKey::default();
        };
        let r = self.record(i);
        let path = folder.path.join(self.name_of(i));
        let keys = crate::columns::book_keys(&path, r.size().unwrap_or(0), r.modified_ms);
        match self.sort.field {
            SortField::Title => BookSortKey {
                text: keys.title.to_lowercase().into(),
                percent: None,
            },
            SortField::Author => BookSortKey {
                text: keys.author.to_lowercase().into(),
                percent: None,
            },
            SortField::Progress => BookSortKey {
                text: Box::from(""),
                percent: keys.progress,
            },
            // No books' server yet (Q-4): every book's is empty, and the name decides.
            _ => BookSortKey::default(),
        }
    }

    /// Record `i`'s type name in lower case, as Type sorts by it, shared with every other
    /// record of its extension.
    fn type_of(&mut self, i: u32) -> Arc<str> {
        let name = self.name_of(i);
        let is_dir = self.record(i).is_dir();
        let ext = if is_dir {
            String::new()
        } else {
            name.rsplit_once('.')
                .map(|(_, ext)| format!(".{}", ext.to_lowercase()))
                .unwrap_or_else(|| ".".to_owned())
        };
        self.type_by_ext
            .entry(ext)
            .or_insert_with(|| Arc::from(crate::columns::type_name(&name, is_dir).to_lowercase()))
            .clone()
    }

    /// The extension's part of a name: after the last dot, empty for a folder.
    fn ext_of(&self, i: u32) -> &[u16] {
        let r = self.record(i);
        if r.is_dir() {
            return &[];
        }
        let name = &self.names[r.name.0 as usize..(r.name.0 + r.name.1) as usize];
        name.iter()
            .rposition(|&c| c == u16::from(b'.'))
            .map_or(&[], |dot| &name[dot + 1..])
    }

    /// Adds record `i` to the counts, or takes it out.
    fn tally(&mut self, i: u32, is_adding: bool) {
        let r = self.record(i);
        let (is_dir, size) = (r.is_dir(), r.size);
        if is_adding {
            if is_dir {
                self.folders += 1;
            } else {
                self.files += 1;
                self.bytes += size;
            }
        } else if is_dir {
            self.folders = self.folders.saturating_sub(1);
        } else {
            self.files = self.files.saturating_sub(1);
            self.bytes = self.bytes.saturating_sub(size);
        }
    }

    fn recount(&mut self) {
        (self.folders, self.files, self.bytes) = (0, 0, 0);
        let live: Vec<u32> = self.live().collect();
        for i in live {
            self.tally(i, true);
        }
    }

    fn index_names(&mut self) {
        if self.by_name.is_some() {
            return;
        }
        let by_name = self
            .live()
            .map(|i| (self.name_of(i).to_lowercase(), i))
            .collect();
        self.by_name = Some(by_name);
    }

    fn find(&self, name: &[u16]) -> Option<u32> {
        self.by_name.as_ref()?.get(&lower(name)).copied()
    }

    fn live(&self) -> impl Iterator<Item = u32> + '_ {
        (0..self.records.len())
            .map(index)
            .filter(|&i| !self.record(i).is_gone)
    }

    /// The entry at view row `row`.
    /// The entry row `row` shows; None for a group's header.
    fn id_at(&self, row: usize) -> Option<EntryId> {
        match self.place(row)? {
            Place::Entry(at) => Some(EntryId(self.view[at])),
            Place::Header(_) => None,
        }
    }

    /// The chosen entries among the rows shown, in view order.
    fn chosen_rows(&self) -> impl Iterator<Item = u32> + '_ {
        self.view
            .iter()
            .copied()
            .filter(|&i| self.selection.contains(EntryId(i)))
    }

    /// Exactly the records `chosen`, kept as whichever set is smaller: their ids, or the
    /// live entries left out.
    fn chosen_as(&self, chosen: Vec<u32>) -> Selection {
        if chosen.len() * 2 <= self.total() {
            return Selection::Some(chosen.into_iter().map(EntryId).collect());
        }
        let mut is_chosen = vec![false; self.records.len()];
        for &i in &chosen {
            is_chosen[i as usize] = true;
        }
        Selection::AllExcept(
            self.live()
                .filter(|&i| !is_chosen[i as usize])
                .map(EntryId)
                .collect(),
        )
    }
    /// Takes record `i` out of the view; it must still have the fields it was sorted by.
    fn view_remove(&mut self, i: u32) {
        if let Ok(at) = self.view.binary_search_by(|&j| self.compare(j, i)) {
            self.view.remove(at);
            self.respan();
        }
    }

    fn view_insert(&mut self, i: u32) {
        if !self.passes(i) {
            return;
        }
        let at = self
            .view
            .partition_point(|&j| self.compare(j, i) == Ordering::Less);
        self.view.insert(at, i);
        self.respan();
    }

    fn rebuild_view(&mut self) {
        self.note_types();
        self.note_book_keys();
        self.note_groups();
        let mut view: Vec<u32> = self.live().filter(|&i| self.passes(i)).collect();
        view.sort_unstable_by(|&a, &b| self.compare(a, b));
        self.view = view;
        self.respan();
        self.version += 1;
    }

    /// The header rows again, after the view changed: a group starts wherever a row's
    /// group differs from the row before.
    ///
    /// SIMPLIFICATION: one pass over the view after each change while grouping with
    /// headers; at a million rows a burst of changes costs a few milliseconds each.
    /// Upgrade: shift the spans around the one row that moved.
    fn respan(&mut self) {
        let mut spans: Vec<Span> = Vec::new();
        if self.group_by != GroupBy::None && self.group_headers {
            for (at, &i) in self.view.iter().enumerate() {
                let group = self.record_groups.get(i as usize).copied().unwrap_or(0);
                match spans.last_mut() {
                    Some(span) if span.group == group => span.count += 1,
                    _ => spans.push(Span {
                        at,
                        group,
                        count: 1,
                    }),
                }
            }
        }
        self.spans = spans;
    }

    /// While grouping: the group of every record that has none yet.
    fn note_groups(&mut self) {
        if self.group_by == GroupBy::None {
            return;
        }
        while self.record_groups.len() < self.records.len() {
            let group = self.group_of_record(index(self.record_groups.len()));
            self.record_groups.push(group);
        }
    }

    /// Record `i`'s group, as an index into `group_labels`, adding its label if new.
    fn group_of_record(&mut self, i: u32) -> u32 {
        let name = self.name_of(i);
        let type_name = if self.group_by == GroupBy::Type {
            self.type_title(i)
        } else {
            Arc::from("")
        };
        let r = self.record(i);
        let facts = GroupFacts {
            name: &name,
            is_dir: r.is_dir(),
            size: r.size(),
            modified_ms: r.modified_ms,
            created_ms: r.created_ms,
            accessed_ms: r.accessed_ms,
            type_name: &type_name,
            folder: self.found_shown(i).map(|f| f.shown.as_str()),
        };
        let label = if self.group_by.is_given() {
            self.group_given
                .get(&name.to_lowercase())
                .cloned()
                .unwrap_or_else(|| unread_group(self.group_by))
        } else {
            group_of(self.group_by, &facts, self.group_now, &self.group_tz).unwrap_or(GroupLabel {
                rank: 0,
                title: String::new(),
            })
        };
        if let Some(&group) = self.group_index.get(&label) {
            return group;
        }
        let group = index(self.group_labels.len());
        self.group_labels.push(label.clone());
        self.group_index.insert(label, group);
        group
    }

    /// Record `i`'s type name as the Type column shows it, shared per extension.
    fn type_title(&mut self, i: u32) -> Arc<str> {
        let name = self.name_of(i);
        let is_dir = self.record(i).is_dir();
        let ext = if is_dir {
            String::new()
        } else {
            name.rsplit_once('.')
                .map(|(_, ext)| format!(".{}", ext.to_lowercase()))
                .unwrap_or_else(|| ".".to_owned())
        };
        self.type_titles
            .entry(ext)
            .or_insert_with(|| Arc::from(crate::columns::type_name(&name, is_dir)))
            .clone()
    }

    fn passes(&self, i: u32) -> bool {
        let r = self.record(i);
        let is_hidden = r.attributes & files_win::FILE_ATTRIBUTE_HIDDEN != 0
            || self.names.get(r.name.0 as usize) == Some(&u16::from(b'.'));
        let is_system = r.attributes & files_win::FILE_ATTRIBUTE_SYSTEM != 0;
        (self.show_hidden || !is_hidden)
            && (self.show_system || !is_system)
            && (self.filter_lower.is_empty()
                || self.name_of(i).to_lowercase().contains(&self.filter_lower))
    }

    /// Folders first when asked (in both directions), then the sort field, then the
    /// name's sort key, then arrival order, so the order is total and stable.
    fn compare(&self, a: u32, b: u32) -> Ordering {
        // Groups come first, in their own order whichever way the rows sort.
        if self.group_by != GroupBy::None
            && let (Some(&ga), Some(&gb)) = (
                self.record_groups.get(a as usize),
                self.record_groups.get(b as usize),
            )
            // Two rows of one group need no look at its label.
            && ga != gb
        {
            let by_group = self.group_labels[ga as usize].cmp(&self.group_labels[gb as usize]);
            if by_group != Ordering::Equal {
                return by_group;
            }
        }
        let (ra, rb) = (self.record(a), self.record(b));
        if self.sort.folders_first && ra.is_dir() != rb.is_dir() {
            return if ra.is_dir() {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let by_field = match self.sort.field {
            SortField::Name => Ordering::Equal,
            SortField::Size => ra.size().cmp(&rb.size()),
            SortField::Modified => ra.modified_ms.cmp(&rb.modified_ms),
            SortField::Created => ra.created_ms.cmp(&rb.created_ms),
            SortField::Accessed => ra.accessed_ms.cmp(&rb.accessed_ms),
            SortField::Extension => cmp_ignoring_case(self.ext_of(a), self.ext_of(b)),
            SortField::Type => self.types.get(a as usize).cmp(&self.types.get(b as usize)),
            SortField::Folder => {
                let key = |i| self.found_shown(i).map_or("", |f| f.key.as_str());
                key(a).cmp(key(b))
            }
            SortField::Title | SortField::Author | SortField::Progress | SortField::Server => self
                .book_keys
                .get(a as usize)
                .cmp(&self.book_keys.get(b as usize)),
        };
        let order = by_field
            .then_with(|| self.key_of(ra).cmp(self.key_of(rb)))
            .then(a.cmp(&b));
        if self.sort.descending {
            order.reverse()
        } else {
            order
        }
    }

    fn record(&self, i: u32) -> &Record {
        &self.records[i as usize]
    }

    fn key_of(&self, r: &Record) -> &[u8] {
        &self.keys[r.key.0 as usize..(r.key.0 + r.key.1) as usize]
    }

    fn name_of(&self, i: u32) -> String {
        let (start, len) = self.record(i).name;
        String::from_utf16_lossy(&self.names[start as usize..(start + len) as usize])
    }

    fn row(&self, i: u32) -> Row {
        let r = self.record(i);
        Row {
            id: EntryId(i),
            name: self.name_of(i),
            is_dir: r.is_dir(),
            size: r.size(),
            modified_ms: r.modified_ms,
            attributes: r.attributes,
            type_name: String::new(),
            drive: None,
            selected: self.selection.contains(EntryId(i)),
            values: Vec::new(),
            group: None,
            git: None,
            folder: self.found_shown(i).map(|f| f.shown.clone()),
            cloud: r.cloud(),
        }
    }
}

/// Listings hold far fewer than 2^32 entries, names and key bytes.
fn index(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Compares UTF-16 text ignoring ASCII case, as extensions are compared.
fn cmp_ignoring_case(a: &[u16], b: &[u16]) -> Ordering {
    let fold = |c: u16| {
        if (u16::from(b'A')..=u16::from(b'Z')).contains(&c) {
            c + 32
        } else {
            c
        }
    };
    a.iter().map(|&c| fold(c)).cmp(b.iter().map(|&c| fold(c)))
}

/// A FILETIME as milliseconds since 1970.
fn to_unix_ms(filetime: i64) -> i64 {
    (filetime - UNIX_EPOCH_FILETIME) / 10_000
}

/// The key names are matched by: Windows names ignore case.
fn lower(name: &[u16]) -> String {
    String::from_utf16_lossy(name).to_lowercase()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use files_win::{FILE_ATTRIBUTE_DIRECTORY, RawEntry};

    use super::*;
    use crate::columns::GitBadge;
    use crate::groups::{GroupBy, GroupLabel, Tz, git_group};

    fn raw(name: &str, dir: bool, size: u64, modified_ms: i64) -> RawEntry {
        RawEntry {
            name: name.encode_utf16().collect(),
            attributes: if dir { FILE_ATTRIBUTE_DIRECTORY } else { 0x20 },
            size,
            created: 0,
            modified: modified_ms * 10_000 + UNIX_EPOCH_FILETIME,
            accessed: 0,
            file_id: 0,
            reparse_tag: 0,
        }
    }

    fn names(l: &Listing) -> Vec<String> {
        l.window(0, usize::MAX)
            .into_iter()
            .map(|r| r.name)
            .collect()
    }

    #[test]
    fn rows_carry_their_onedrive_state() {
        // IO_REPARSE_TAG_CLOUD_3 (OneDrive's), FILE_ATTRIBUTE_REPARSE_POINT, the pin and
        // RECALL_ON_DATA_ACCESS.
        const CLOUD: u32 = 0x9000_301A;
        const REPARSE: u32 = 0x400;
        let cloud = |name: &str, attributes: u32| RawEntry {
            attributes: 0x20 | REPARSE | attributes,
            reparse_tag: CLOUD,
            ..raw(name, false, 1, 0)
        };
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[
            raw("local.txt", false, 1, 0),
            cloud("away.docx", 0x40_0000),
            cloud("here.docx", 0),
            cloud("kept.docx", files_win::FILE_ATTRIBUTE_PINNED),
        ]);
        let state = |l: &Listing, name: &str| {
            l.window(0, usize::MAX)
                .into_iter()
                .find(|r| r.name == name)
                .and_then(|r| r.cloud)
        };
        assert_eq!(state(&l, "local.txt"), None);
        assert_eq!(state(&l, "away.docx"), Some(CloudBadge::OnlineOnly));
        assert_eq!(state(&l, "here.docx"), Some(CloudBadge::OnThisPc));
        assert_eq!(state(&l, "kept.docx"), Some(CloudBadge::AlwaysKept));
        // Freed since: the change the folder reports carries the new state.
        l.apply(Change::Upsert(cloud("kept.docx", 0x40_0000)));
        assert_eq!(state(&l, "kept.docx"), Some(CloudBadge::OnlineOnly));
    }

    #[test]
    fn search_results_keep_their_folders_and_sort_and_group_by_them() {
        let found = |folder: &str, name: &str| crate::Found {
            folder: std::path::PathBuf::from(folder),
            entry: raw(name, false, 1, 0),
            detail: None,
        };
        let mut l = Listing::new(SortSpec::default());
        l.push_found(vec![found(r"C:\b", "x.txt"), found(r"C:\Docs", "y.txt")]);
        l.push_found(vec![found(r"C:\a", "z.txt")]);
        let rows = l.window(0, usize::MAX);
        let folder_of = |name: &str| {
            let row = rows.iter().find(|r| r.name == name).unwrap();
            l.found_folder(row.id).map(|f| f.display().to_string())
        };
        assert_eq!(folder_of("x.txt").as_deref(), Some(r"C:\b"));
        assert_eq!(folder_of("z.txt").as_deref(), Some(r"C:\a"));
        // By folder, ignoring case, then by name.
        l.set_sort(SortSpec {
            field: SortField::Folder,
            descending: false,
            folders_first: true,
        });
        assert_eq!(names(&l), ["z.txt", "x.txt", "y.txt"]);
        // One group per folder, each named by its path, in the same order.
        l.set_group(GroupBy::Folder, true, 0, Tz::default());
        let headers: Vec<String> = l
            .window(0, usize::MAX)
            .into_iter()
            .filter_map(|r| r.group.map(|g| g.title))
            .collect();
        assert_eq!(headers, [r"C:\a", r"C:\b", r"C:\Docs"]);
        // A folder's listing has no found folders.
        let mut plain = Listing::new(SortSpec::default());
        plain.push_batch(&[raw("q.txt", false, 1, 0)]);
        assert_eq!(plain.found_folder(plain.window(0, 1)[0].id), None);
    }

    #[test]
    fn the_shelf_sorts_by_title_author_progress_and_server() {
        // The app's keys, as the shelf reads them from each book and reading.toml.
        crate::columns::use_book_keys(|path, _, _| {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let (title, author, progress) = match name.as_str() {
                "a.epub" => ("Zebra Days", "Bo Arden", Some(80)),
                "b.epub" => ("apple tales", "Cy Zeller", None),
                "c.mobi" => ("Middle March", "al Bright", Some(10)),
                _ => ("", "", None),
            };
            crate::columns::BookKeys {
                title: title.to_owned(),
                author: author.to_owned(),
                progress,
            }
        });
        let book = |name: &str| crate::Found {
            folder: std::path::PathBuf::from(r"D:\Books"),
            entry: raw(name, false, 1, 0),
            detail: None,
        };
        let mut l = Listing::new(SortSpec::default());
        l.push_found(vec![book("a.epub"), book("b.epub"), book("c.mobi")]);
        let by = |l: &mut Listing, field: SortField, descending: bool| {
            l.set_sort(SortSpec {
                field,
                descending,
                folders_first: true,
            });
            names(l)
        };
        // By title and by author, ignoring case.
        assert_eq!(
            by(&mut l, SortField::Title, false),
            ["b.epub", "c.mobi", "a.epub"]
        );
        assert_eq!(
            by(&mut l, SortField::Author, false),
            ["c.mobi", "a.epub", "b.epub"]
        );
        // By how far each is read, never opened first; and the other way.
        assert_eq!(
            by(&mut l, SortField::Progress, false),
            ["b.epub", "c.mobi", "a.epub"]
        );
        assert_eq!(
            by(&mut l, SortField::Progress, true),
            ["a.epub", "c.mobi", "b.epub"]
        );
        // No books' server yet: every book's is empty, and the name decides.
        assert_eq!(
            by(&mut l, SortField::Server, false),
            ["a.epub", "b.epub", "c.mobi"]
        );
    }

    #[test]
    fn a_content_result_keeps_what_it_matched() {
        let mut l = Listing::new(SortSpec::default());
        l.push_found(vec![
            crate::Found {
                folder: std::path::PathBuf::from(r"C:\a"),
                entry: raw("x.txt", false, 1, 0),
                detail: Some("12: the needle line".to_owned()),
            },
            crate::Found {
                folder: std::path::PathBuf::from(r"C:\a"),
                entry: raw("named.txt", false, 1, 0),
                detail: None,
            },
        ]);
        let detail_of = |name: &str| {
            let row = l
                .window(0, 10)
                .into_iter()
                .find(|r| r.name == name)
                .unwrap();
            l.found_detail(row.id).map(str::to_owned)
        };
        assert_eq!(detail_of("x.txt").as_deref(), Some("12: the needle line"));
        assert_eq!(detail_of("named.txt"), None);
    }

    #[test]
    fn facts_carry_the_file_id_and_times() {
        let mut l = Listing::new(SortSpec::default());
        let mut photo = raw("photo.jpg", false, 2048, 1_700_000_000_000);
        photo.file_id = 0xABCD;
        photo.created = 1_600_000_000_000 * 10_000 + UNIX_EPOCH_FILETIME;
        photo.accessed = 1_800_000_000_000 * 10_000 + UNIX_EPOCH_FILETIME;
        l.push_batch(&[photo]);
        let id = l.window(0, 1)[0].id;
        assert_eq!(
            l.facts(id),
            Some(EntryFacts {
                name: "photo.jpg".into(),
                is_dir: false,
                size: 2048,
                modified_ms: 1_700_000_000_000,
                created_ms: 1_600_000_000_000,
                accessed_ms: 1_800_000_000_000,
                attributes: 0x20,
                file_id: 0xABCD,
            })
        );
        assert_eq!(l.facts(EntryId(99)), None);
    }

    fn sorted_by(field: SortField) -> SortSpec {
        SortSpec {
            field,
            descending: false,
            folders_first: true,
        }
    }

    /// A file created and last opened at these times (milliseconds since 1970).
    fn timed(name: &str, created_ms: i64, accessed_ms: i64) -> RawEntry {
        RawEntry {
            created: created_ms * 10_000 + UNIX_EPOCH_FILETIME,
            accessed: accessed_ms * 10_000 + UNIX_EPOCH_FILETIME,
            ..raw(name, false, 1, 0)
        }
    }

    /// Rows as names, and group headers as "[title count]".
    fn shown(l: &Listing) -> Vec<String> {
        l.window(0, usize::MAX)
            .into_iter()
            .map(|r| match r.group {
                Some(group) => format!("[{} {}]", group.title, group.count),
                None => r.name,
            })
            .collect()
    }

    fn sized_folder() -> Listing {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[
            raw("big", false, 20_000, 0),
            raw("empty", false, 0, 0),
            raw("dir", true, 0, 0),
            raw("small", false, 100, 0),
        ]);
        l
    }

    #[test]
    fn groups_come_as_header_rows_and_rows_count_past_them() {
        let mut l = sized_folder();
        l.set_group(GroupBy::Size, true, 0, Tz::default());
        assert_eq!(
            shown(&l),
            [
                "[Folders 1]",
                "dir",
                "[Empty 1]",
                "empty",
                "[Tiny 1]",
                "small",
                "[Small 1]",
                "big"
            ]
        );
        assert_eq!(l.rows_in_view(), 8);
        let small = l.window(5, 1)[0].id;
        assert_eq!(l.row_of(small), Some(5));
        assert_eq!(l.find_row_by_name("big"), Some(7));
        // A header can't be chosen, and a range of rows chooses only entries.
        l.toggle_row(0, None);
        assert_eq!(l.selected_counts(), None, "still following the cursor");
        l.select_rows(0, 7);
        assert_eq!(l.chosen_count(None), 4);
        assert_eq!(l.selected_counts(), Some((1, 3, 20_100)));
        // A file that grows moves to its new group.
        l.apply(Change::Upsert(raw("small", false, 2 * 1024 * 1024, 0)));
        assert_eq!(
            shown(&l),
            [
                "[Folders 1]",
                "dir",
                "[Empty 1]",
                "empty",
                "[Small 1]",
                "big",
                "[Medium 1]",
                "small"
            ]
        );
    }

    #[test]
    fn a_counted_folder_shows_its_size_and_sorts_by_it() {
        let mut l = sized_folder();
        // Counted from 10 ms on.
        assert!(l.set_folder_size("DIR", 5_000, 10));
        let dir = l
            .window(0, usize::MAX)
            .into_iter()
            .find(|r| r.name == "dir")
            .unwrap();
        assert_eq!(dir.size, Some(5_000));
        assert!(!l.set_folder_size("big", 1, 10), "a file's size is its own");
        assert!(!l.set_folder_size("gone", 1, 10));
        l.set_sort(SortSpec {
            field: SortField::Size,
            descending: true,
            folders_first: false,
        });
        assert_eq!(names(&l), ["big", "dir", "small", "empty"]);
        // Read since (the count's own walk touches its access time), or a change from
        // before the count that Windows wrote down late: the count stands.
        let size_of_dir = |l: &Listing| {
            l.window(0, usize::MAX)
                .into_iter()
                .find(|r| r.name == "dir")
                .unwrap()
                .size
        };
        l.apply(Change::Upsert(raw("dir", true, 0, 0)));
        assert_eq!(size_of_dir(&l), Some(5_000));
        l.apply(Change::Upsert(raw("dir", true, 0, 5)));
        assert_eq!(size_of_dir(&l), Some(5_000));
        // Changed after the count began: it no longer stands.
        l.apply(Change::Upsert(raw("dir", true, 0, 20)));
        let dir = l
            .window(0, usize::MAX)
            .into_iter()
            .find(|r| r.name == "dir")
            .unwrap();
        assert_eq!(dir.size, None);
    }

    #[test]
    fn the_rows_named_are_chosen_and_names_not_shown_are_left_out() {
        let mut l = sized_folder();
        l.select_names(&["BIG".to_owned(), "small".to_owned(), "gone".to_owned()]);
        let chosen: Vec<String> = l
            .window(0, usize::MAX)
            .into_iter()
            .filter(|r| r.selected)
            .map(|r| r.name)
            .collect();
        assert_eq!(chosen, ["big", "small"]);
        assert!(!l.selection().is_following());
    }

    #[test]
    fn checksum_groups_come_from_the_labels_given() {
        let mut l = sized_folder();
        l.set_group(GroupBy::Sha256, true, 0, Tz::default());
        let label = |rank, title: &str| GroupLabel {
            rank,
            title: title.to_owned(),
        };
        l.set_group_labels(HashMap::from([
            ("big".to_owned(), label(1, "aaa")),
            ("small".to_owned(), label(1, "aaa")),
            ("dir".to_owned(), label(0, "Folders")),
        ]));
        assert_eq!(
            shown(&l),
            [
                "[Folders 1]",
                "dir",
                "[aaa 2]",
                "big",
                "small",
                "[Not read yet 1]",
                "empty"
            ]
        );
    }

    #[test]
    fn git_groups_come_from_the_states_given() {
        let mut l = sized_folder();
        l.set_group(GroupBy::Git, true, 0, Tz::default());
        assert_eq!(
            shown(&l),
            ["[Not read yet 4]", "dir", "big", "empty", "small"]
        );
        l.set_group_labels(HashMap::from([
            ("big".to_owned(), git_group(Some(GitBadge::Modified))),
            ("dir".to_owned(), git_group(Some(GitBadge::Untracked))),
            ("empty".to_owned(), git_group(Some(GitBadge::Clean))),
            ("small".to_owned(), git_group(None)),
        ]));
        assert_eq!(
            shown(&l),
            [
                "[Changed 1]",
                "big",
                "[Untracked 1]",
                "dir",
                "[Clean 1]",
                "empty",
                "[Not in git 1]",
                "small"
            ]
        );
        let label = |by| git_group(Some(by)).title;
        assert_eq!(label(GitBadge::Conflict), "In conflict");
        assert_eq!(label(GitBadge::Staged), "Staged");
        assert!(git_group(Some(GitBadge::Conflict)) < git_group(Some(GitBadge::Staged)));
        assert!(git_group(Some(GitBadge::Staged)) < git_group(Some(GitBadge::Modified)));
    }

    #[test]
    fn without_headers_the_order_is_grouped_and_rows_are_entries() {
        let mut l = sized_folder();
        l.set_group(GroupBy::Size, false, 0, Tz::default());
        assert_eq!(shown(&l), ["dir", "empty", "small", "big"]);
        assert_eq!(l.rows_in_view(), 4);
        l.set_group(GroupBy::None, true, 0, Tz::default());
        assert_eq!(shown(&l), ["dir", "big", "empty", "small"]);
    }

    #[test]
    fn a_fresh_listing_keeps_the_sort_visibility_and_grouping() {
        let mut l = sized_folder();
        l.set_sort(sorted_by(SortField::Size));
        l.set_visibility(false, false);
        l.set_group(GroupBy::Name, true, 0, Tz::default());
        let fresh = l.fresh();
        assert_eq!(fresh.sort(), l.sort());
        assert_eq!(fresh.visibility(), (false, false));
        assert_eq!(fresh.group(), (GroupBy::Name, true));
        assert!(fresh.version() > l.version());
    }

    #[test]
    fn sorts_by_created_and_by_accessed() {
        let mut l = Listing::new(sorted_by(SortField::Created));
        l.push_batch(&[
            timed("a", 300, 100),
            timed("b", 100, 300),
            timed("c", 200, 200),
        ]);
        assert_eq!(names(&l), ["b", "c", "a"]);
        l.set_sort(sorted_by(SortField::Accessed));
        assert_eq!(names(&l), ["a", "c", "b"]);
    }

    #[test]
    fn sorts_by_extension_ignoring_case_then_name() {
        let mut l = Listing::new(sorted_by(SortField::Extension));
        l.push_batch(&[
            raw("b.TXT", false, 1, 0),
            raw("a.png", false, 1, 0),
            raw("c.txt", false, 1, 0),
            raw("noext", false, 1, 0),
            raw("dir", true, 0, 0),
        ]);
        assert_eq!(names(&l), ["dir", "noext", "a.png", "b.TXT", "c.txt"]);
    }

    #[test]
    fn sorts_by_type_then_name_and_follows_a_rename() {
        // Without the app's names, types read "PNG File" and "TXT File".
        let mut l = Listing::new(sorted_by(SortField::Type));
        l.push_batch(&[
            raw("b.txt", false, 1, 0),
            raw("z.png", false, 1, 0),
            raw("a.txt", false, 1, 0),
            raw("dir", true, 0, 0),
        ]);
        assert_eq!(names(&l), ["dir", "z.png", "a.txt", "b.txt"]);
        l.apply(Change::Renamed {
            from: "z.png".encode_utf16().collect(),
            to: raw("z.zip", false, 1, 0),
        });
        assert_eq!(names(&l), ["dir", "a.txt", "b.txt", "z.zip"]);
    }

    #[test]
    fn sorts_by_name_naturally_with_folders_first() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[
            raw("file10", false, 1, 0),
            raw("zdir", true, 0, 0),
            raw("file2", false, 1, 0),
        ]);
        assert_eq!(names(&l), ["zdir", "file2", "file10"]);
    }

    #[test]
    fn descending_keeps_folders_first() {
        let mut l = Listing::new(SortSpec {
            field: SortField::Name,
            descending: true,
            folders_first: true,
        });
        l.push_batch(&[
            raw("a", false, 1, 0),
            raw("d", true, 0, 0),
            raw("b", false, 1, 0),
        ]);
        assert_eq!(names(&l), ["d", "b", "a"]);
    }

    #[test]
    fn sorts_by_size_and_date() {
        let entries = [
            raw("nine", false, 9, 300),
            raw("zero", false, 0, 100),
            raw("five", false, 5, 200),
        ];
        let mut by_size = Listing::new(SortSpec {
            field: SortField::Size,
            descending: false,
            folders_first: true,
        });
        by_size.push_batch(&entries);
        assert_eq!(names(&by_size), ["zero", "five", "nine"]);
        let mut newest_first = Listing::new(SortSpec {
            field: SortField::Modified,
            descending: true,
            folders_first: true,
        });
        newest_first.push_batch(&entries);
        assert_eq!(names(&newest_first), ["nine", "five", "zero"]);
    }

    #[test]
    fn filter_is_case_insensitive_and_counts_ignore_it() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[
            raw("Report.pdf", false, 10, 0),
            raw("notes.txt", false, 5, 0),
            raw("docs", true, 0, 0),
        ]);
        l.set_filter("REP");
        assert_eq!(names(&l), ["Report.pdf"]);
        assert_eq!(l.counts(), (1, 2, 15));
    }

    #[test]
    fn window_is_bounded() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[
            raw("a", false, 1, 0),
            raw("b", false, 1, 0),
            raw("c", false, 1, 0),
        ]);
        assert_eq!(l.window(1, 10).len(), 2);
        assert!(l.window(5, 10).is_empty());
    }

    #[test]
    fn every_change_bumps_the_version() {
        let mut l = Listing::new(SortSpec::default());
        let v0 = l.version();
        l.push_batch(&[raw("a", false, 1, 0)]);
        let v1 = l.version();
        l.set_sort(SortSpec {
            field: SortField::Size,
            descending: false,
            folders_first: true,
        });
        let v2 = l.version();
        l.set_filter("a");
        let v3 = l.version();
        assert!(v0 < v1 && v1 < v2 && v2 < v3, "{v0} {v1} {v2} {v3}");
    }

    #[test]
    fn modified_time_converts_to_unix_ms() {
        let mut l = Listing::new(SortSpec::default());
        let mut entry = raw("a", false, 1, 0);
        entry.modified = UNIX_EPOCH_FILETIME + 10_000;
        l.push_batch(&[entry]);
        assert_eq!(l.window(0, 1)[0].modified_ms, 1);
    }

    #[test]
    fn folders_have_no_size_and_sort_before_sizes() {
        let mut l = Listing::new(SortSpec {
            field: SortField::Size,
            descending: false,
            folders_first: false,
        });
        l.push_batch(&[raw("small", false, 0, 0), raw("dir", true, 4096, 0)]);
        let rows = l.window(0, usize::MAX);
        assert_eq!(names(&l), ["dir", "small"]);
        assert_eq!(rows[0].size, None);
    }

    #[test]
    fn the_filter_keeps_its_typed_case() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[
            raw("Report.pdf", false, 1, 0),
            raw("notes.txt", false, 1, 0),
        ]);
        l.set_filter("REP");
        assert_eq!(l.filter(), "REP");
        assert_eq!(names(&l), ["Report.pdf"]);
    }

    #[test]
    fn the_first_version_names_the_listing() {
        let mut l = Listing::starting_at(SortSpec::default(), 7);
        l.push_batch(&[raw("a", false, 1, 0)]);
        l.set_filter("a");
        assert_eq!(l.first_version(), 7);
        assert!(l.version() > 7);
    }

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn with_id(mut e: RawEntry, file_id: u128) -> RawEntry {
        e.file_id = file_id;
        e
    }

    fn id_of(l: &Listing, name: &str) -> EntryId {
        l.window(0, usize::MAX)
            .into_iter()
            .find(|r| r.name == name)
            .unwrap()
            .id
    }

    #[test]
    fn a_created_file_joins_the_view_in_order_and_the_counts() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[raw("a", false, 1, 0), raw("c", false, 2, 0)]);
        let before = l.version();
        assert!(l.apply(Change::Upsert(raw("b", false, 4, 0))));
        assert_eq!(names(&l), ["a", "b", "c"]);
        assert_eq!((l.total(), l.counts()), (3, (0, 3, 7)));
        assert!(l.version() > before);
    }

    #[test]
    fn a_removed_file_leaves_and_the_others_keep_their_ids() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[raw("a", false, 1, 0), raw("b", false, 2, 0)]);
        let (a, b) = (id_of(&l, "a"), id_of(&l, "b"));
        assert!(l.apply(Change::Removed(w("A"))));
        assert_eq!(names(&l), ["b"]);
        assert_eq!(id_of(&l, "b"), b);
        assert_eq!((l.total(), l.counts()), (1, (0, 1, 2)));
        assert!(l.entry(a).is_none());
        let version = l.version();
        assert!(!l.apply(Change::Removed(w("missing"))));
        assert_eq!(l.version(), version, "nothing changed, so no new version");
    }

    #[test]
    fn a_changed_file_keeps_its_id_and_moves_to_its_new_place() {
        let mut l = Listing::new(SortSpec {
            field: SortField::Size,
            descending: false,
            folders_first: true,
        });
        l.push_batch(&[raw("a", false, 1, 0), raw("b", false, 5, 0)]);
        let a = id_of(&l, "a");
        assert!(l.apply(Change::Upsert(raw("A", false, 9, 0))));
        assert_eq!(names(&l), ["b", "A"]);
        assert_eq!(id_of(&l, "A"), a);
        assert_eq!(l.counts(), (0, 2, 14));
        assert!(!l.apply(Change::Upsert(raw("A", false, 9, 0))));
    }

    #[test]
    fn a_renamed_file_keeps_its_id() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[raw("a", false, 1, 0), raw("m", false, 1, 0)]);
        let a = id_of(&l, "a");
        let renamed = Change::Renamed {
            from: w("a"),
            to: raw("z", false, 1, 0),
        };
        assert!(l.apply(renamed));
        assert_eq!(names(&l), ["m", "z"]);
        assert_eq!(id_of(&l, "z"), a);
    }

    #[test]
    fn renaming_over_another_file_replaces_it() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[raw("a", false, 1, 0), raw("b", false, 2, 0)]);
        l.apply(Change::Renamed {
            from: w("a"),
            to: raw("b", false, 1, 0),
        });
        assert_eq!(names(&l), ["b"]);
        assert_eq!((l.total(), l.counts()), (1, (0, 1, 1)));
    }

    #[test]
    fn live_changes_respect_the_filter() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[raw("report", false, 1, 0)]);
        l.set_filter("rep");
        l.apply(Change::Upsert(raw("notes", false, 1, 0)));
        assert_eq!(names(&l), ["report"]);
        assert_eq!(l.total(), 2);
        l.apply(Change::Renamed {
            from: w("notes"),
            to: raw("report2", false, 1, 0),
        });
        assert_eq!(names(&l), ["report", "report2"]);
    }

    #[test]
    fn replace_all_diffs_by_file_id_and_keeps_ids() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[
            with_id(raw("a", false, 1, 0), 1),
            with_id(raw("b", false, 1, 0), 2),
            with_id(raw("c", false, 1, 0), 3),
        ]);
        let (a, c) = (id_of(&l, "a"), id_of(&l, "c"));
        // b was deleted, c renamed to d, e created, a left alone.
        let disk = vec![
            with_id(raw("a", false, 1, 0), 1),
            with_id(raw("d", false, 1, 0), 3),
            with_id(raw("e", false, 1, 0), 5),
        ];
        assert!(l.replace_all(disk.clone()));
        assert_eq!(names(&l), ["a", "d", "e"]);
        assert_eq!((id_of(&l, "a"), id_of(&l, "d")), (a, c));
        assert_eq!((l.total(), l.counts()), (3, (0, 3, 3)));
        assert!(
            !l.replace_all(disk),
            "the same folder again changes nothing"
        );
    }

    #[test]
    fn replace_all_matches_by_name_where_the_drive_has_no_file_ids() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[raw("a", false, 1, 0), raw("b", false, 1, 0)]);
        let a = id_of(&l, "a");
        assert!(l.replace_all(vec![raw("a", false, 2, 0), raw("c", false, 1, 0)]));
        assert_eq!(names(&l), ["a", "c"]);
        assert_eq!(id_of(&l, "a"), a);
        assert_eq!(l.counts(), (0, 2, 3));
    }

    #[test]
    fn hidden_and_system_entries_leave_the_view_but_not_the_counts() {
        let mut l = Listing::new(SortSpec::default());
        let mut secret = raw("secret", false, 1, 0);
        secret.attributes |= files_win::FILE_ATTRIBUTE_HIDDEN;
        let mut ini = raw("desktop.ini", false, 1, 0);
        ini.attributes |= files_win::FILE_ATTRIBUTE_SYSTEM;
        l.push_batch(&[
            raw("a.txt", false, 1, 0),
            secret,
            raw(".git", true, 0, 0),
            ini,
        ]);
        assert_eq!(names(&l).len(), 4, "a new listing shows everything");
        l.set_visibility(false, true);
        assert_eq!(names(&l), ["a.txt", "desktop.ini"]);
        l.set_visibility(true, false);
        assert_eq!(names(&l), [".git", "a.txt", "secret"]);
        l.set_visibility(false, false);
        assert_eq!(names(&l), ["a.txt"]);
        assert_eq!((l.total(), l.counts()), (4, (1, 3, 3)));
        assert_eq!(l.visibility(), (false, false));
        l.apply(Change::Upsert(raw(".env", false, 1, 0)));
        assert_eq!(
            names(&l),
            ["a.txt"],
            "a hidden file made later stays hidden"
        );
    }

    /// "f0000000", "f0000001", ... in their sorted order, one byte each.
    fn files(count: usize) -> Vec<RawEntry> {
        (0..count)
            .map(|n| raw(&format!("f{n:07}"), false, 1, 0))
            .collect()
    }

    /// What an operation would act on once something is chosen.
    fn chosen(l: &Listing) -> Vec<String> {
        l.chosen_names(None)
    }

    #[test]
    fn select_all_on_a_million_rows_is_constant_time() {
        let mut l = Listing::new(SortSpec::default());
        // The name's own bytes as its key: the same order without a million calls into
        // Windows.
        l.set_name_key(|name| name.iter().flat_map(|c| c.to_be_bytes()).collect());
        l.push_batch(&files(1_000_000));
        l.select_all();
        assert_eq!(
            l.selection(),
            &Selection::AllExcept(HashSet::new()),
            "no row was visited"
        );
        assert_eq!(l.selection().count(l.total()), 1_000_000);
        assert_eq!(l.selected_counts(), Some((0, 1_000_000, 1_000_000)));
    }

    #[test]
    fn invert_then_toggle() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[
            raw("a", false, 1, 0),
            raw("b", false, 2, 0),
            raw("c", false, 4, 0),
        ]);
        l.select_none();
        l.toggle_row(1, Some(1));
        assert_eq!(chosen(&l), ["b"]);
        l.invert_selection(Some(1));
        assert_eq!(chosen(&l), ["a", "c"]);
        l.toggle_row(0, Some(0));
        assert_eq!(chosen(&l), ["c"]);
        assert_eq!(l.selected_counts(), Some((0, 1, 4)));
    }

    #[test]
    fn a_range_selects_exactly_its_rows_either_way_round() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&files(6));
        l.select_rows(1, 3);
        assert_eq!(chosen(&l), ["f0000001", "f0000002", "f0000003"]);
        l.select_rows(3, 2);
        assert_eq!(
            chosen(&l),
            ["f0000002", "f0000003"],
            "a new range replaces the last"
        );
    }

    #[test]
    fn a_range_over_most_rows_keeps_only_the_rows_left_out() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&files(10));
        l.select_rows(0, 7);
        match l.selection() {
            Selection::AllExcept(left_out) => assert_eq!(left_out.len(), 2),
            other => panic!("expected all except two rows, got {other:?}"),
        }
        assert_eq!(chosen(&l).len(), 8);
    }

    #[test]
    fn until_something_is_chosen_the_cursor_row_is_the_selection() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&files(3));
        assert_eq!(
            l.selected_counts(),
            None,
            "the window counts the cursor's row"
        );
        assert!(l.window(0, 3).iter().all(|r| !r.selected));
        let id = l.window(1, 1)[0].id;
        assert_eq!(l.chosen_names(Some(id)), ["f0000001"]);
        // Space on the cursor's row unchooses it; Ctrl+click on another adds that one.
        l.toggle_row(1, Some(1));
        assert_eq!(l.chosen_names(Some(id)), Vec::<String>::new());
        l.follow_cursor();
        l.toggle_row(2, Some(1));
        assert_eq!(chosen(&l), ["f0000001", "f0000002"]);
        // Ctrl+movement: the row the cursor leaves stays chosen.
        l.follow_cursor();
        l.keep_cursor(Some(0));
        assert_eq!(chosen(&l), ["f0000000"]);
        assert!(l.window(0, 1)[0].selected);
    }

    #[test]
    fn the_count_of_what_is_chosen_agrees_with_the_names() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&files(4));
        let id = l.window(2, 1)[0].id;
        assert_eq!((l.chosen_count(Some(id)), l.chosen_count(None)), (1, 0));
        l.select_rows(0, 2);
        assert_eq!(
            l.chosen_count(Some(id)),
            3,
            "the cursor counts only while followed"
        );
        l.set_filter("f0000001");
        assert_eq!(l.chosen_count(None), l.chosen_names(None).len());
    }

    #[test]
    fn select_all_and_invert_keep_to_the_rows_shown() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[
            raw("a1", false, 1, 0),
            raw("a2", false, 1, 0),
            raw("b1", false, 1, 0),
        ]);
        l.set_filter("a");
        l.select_all();
        l.set_filter("");
        assert_eq!(chosen(&l), ["a1", "a2"], "b1 was hidden by the filter");
        l.set_filter("a");
        l.select_none();
        l.toggle_row(0, Some(0));
        l.invert_selection(Some(0));
        l.set_filter("");
        assert_eq!(chosen(&l), ["a2"]);
    }

    #[test]
    fn what_the_filter_hides_is_neither_counted_nor_acted_on() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[raw("docs", true, 0, 0), raw("a.txt", false, 10, 0)]);
        l.select_all();
        assert_eq!(l.selected_counts(), Some((1, 1, 10)));
        l.set_filter("doc");
        assert_eq!(l.selected_counts(), Some((1, 0, 0)));
        assert_eq!(chosen(&l), ["docs"]);
    }

    #[test]
    fn entries_arriving_after_select_all_are_not_selected() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&files(2));
        l.select_all();
        l.apply(Change::Upsert(raw("new.txt", false, 1, 0)));
        assert_eq!(chosen(&l), ["f0000000", "f0000001"]);
    }

    #[test]
    fn selecting_bumps_the_version_so_rows_are_fetched_again() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&files(2));
        let v = l.version();
        l.select_all();
        assert!(l.version() > v);
        let v = l.version();
        l.follow_cursor();
        l.follow_cursor();
        assert_eq!(l.version(), v + 1, "following again changes nothing");
    }
    #[test]
    fn finds_a_row_by_name_ignoring_case() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[raw("Alpha", true, 0, 0), raw("beta", true, 0, 0)]);
        assert_eq!(l.find_row_by_name("BETA"), Some(1));
        assert_eq!(l.find_row_by_name("gamma"), None);
    }
}

//! The listing model (DESIGN D-13, 8.6): Rust owns every entry of an open folder; the
//! UI asks for the rows on screen.

use std::cmp::Ordering;

use files_win::{RawEntry, sort_key};
use serde::{Deserialize, Serialize};

/// FILETIME of the Unix epoch, in 100 ns ticks since 1601.
const UNIX_EPOCH_FILETIME: i64 = 116_444_736_000_000_000;

/// An entry's place in its listing; stable while the listing lives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, specta::Type)]
pub struct EntryId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum SortField {
    Name,
    Size,
    Modified,
}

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
}

/// A fixed-size record; names and sort keys live in two shared buffers.
struct Record {
    name: (u32, u32),
    key: (u32, u32),
    attributes: u32,
    size: u64,
    modified_ms: i64,
}

impl Record {
    fn is_dir(&self) -> bool {
        self.attributes & files_win::FILE_ATTRIBUTE_DIRECTORY != 0
    }

    fn size(&self) -> Option<u64> {
        (!self.is_dir()).then_some(self.size)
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
        }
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
        self.version += 1;
    }

    pub fn set_sort(&mut self, sort: SortSpec) {
        self.sort = sort;
        self.rebuild_view();
    }

    /// Case-insensitive part of the name; "" clears it.
    pub fn set_filter(&mut self, text: &str) {
        self.filter_lower = text.to_lowercase();
        self.filter = text.to_owned();
        self.rebuild_view();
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

    pub fn rows_in_view(&self) -> usize {
        self.view.len()
    }

    pub fn total(&self) -> usize {
        self.records.len()
    }

    /// Folders, files and the bytes of the files, over every entry (the filter aside).
    pub fn counts(&self) -> (u32, u32, u64) {
        (self.folders, self.files, self.bytes)
    }

    pub fn window(&self, first_row: usize, count: usize) -> Vec<Row> {
        self.view
            .iter()
            .skip(first_row)
            .take(count)
            .map(|&i| self.row(i))
            .collect()
    }

    /// Where `name` is in the view, ignoring case as Windows names do.
    pub fn find_row_by_name(&self, name: &str) -> Option<usize> {
        let wanted = name.to_lowercase();
        self.view
            .iter()
            .position(|&i| self.name_of(i).to_lowercase() == wanted)
    }

    pub fn entry(&self, id: EntryId) -> Option<Row> {
        (usize::try_from(id.0).ok()? < self.records.len()).then(|| self.row(id.0))
    }

    fn add(&mut self, entry: &RawEntry) {
        let name = (index(self.names.len()), index(entry.name.len()));
        self.names.extend_from_slice(&entry.name);
        let key_bytes = sort_key(&entry.name);
        let key = (index(self.keys.len()), index(key_bytes.len()));
        self.keys.extend_from_slice(&key_bytes);
        let record = Record {
            name,
            key,
            attributes: entry.attributes,
            size: entry.size,
            modified_ms: (entry.modified - UNIX_EPOCH_FILETIME) / 10_000,
        };
        if record.is_dir() {
            self.folders += 1;
        } else {
            self.files += 1;
            self.bytes += record.size;
        }
        self.records.push(record);
    }

    fn rebuild_view(&mut self) {
        let mut view: Vec<u32> = (0..self.records.len())
            .map(index)
            .filter(|&i| self.passes(i))
            .collect();
        view.sort_unstable_by(|&a, &b| self.compare(a, b));
        self.view = view;
        self.version += 1;
    }

    fn passes(&self, i: u32) -> bool {
        self.filter_lower.is_empty() || self.name_of(i).to_lowercase().contains(&self.filter_lower)
    }

    /// Folders first when asked (in both directions), then the sort field, then the
    /// name's sort key, then arrival order, so the order is total and stable.
    fn compare(&self, a: u32, b: u32) -> Ordering {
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
        }
    }
}

/// Listings hold far fewer than 2^32 entries, names and key bytes.
fn index(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use files_win::{FILE_ATTRIBUTE_DIRECTORY, RawEntry};

    use super::*;

    fn raw(name: &str, dir: bool, size: u64, modified_ms: i64) -> RawEntry {
        RawEntry {
            name: name.encode_utf16().collect(),
            attributes: if dir { FILE_ATTRIBUTE_DIRECTORY } else { 0x20 },
            size,
            created: 0,
            modified: modified_ms * 10_000 + UNIX_EPOCH_FILETIME,
            accessed: 0,
            file_id: 0,
        }
    }

    fn names(l: &Listing) -> Vec<String> {
        l.window(0, usize::MAX)
            .into_iter()
            .map(|r| r.name)
            .collect()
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

    #[test]
    fn finds_a_row_by_name_ignoring_case() {
        let mut l = Listing::new(SortSpec::default());
        l.push_batch(&[raw("Alpha", true, 0, 0), raw("beta", true, 0, 0)]);
        assert_eq!(l.find_row_by_name("BETA"), Some(1));
        assert_eq!(l.find_row_by_name("gamma"), None);
    }
}

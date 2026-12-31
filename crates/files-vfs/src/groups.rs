//! Grouped rows (DESIGN Part II "Columns, sorting, grouping"): which group a row falls
//! in, with Part II's bucket names, in the order the groups are shown.

use serde::{Deserialize, Serialize};

use crate::columns::GitBadge;

/// What a tab groups its rows by; `none` shows no groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum GroupBy {
    #[default]
    None,
    Name,
    Type,
    Size,
    Modified,
    Created,
    Accessed,
    /// A checksum column's groups, which the app works out from the checksums it knows
    /// and hands to the listing (`Listing::set_group_labels`).
    Sha256,
    Md5,
    Sha1,
    Crc32,
    Blake3,
    Sha512,
    /// The Git column's states, which the app reads and hands to the listing.
    Git,
    /// The folder each search result was found in ("Group the results by folder").
    Folder,
}

impl GroupBy {
    /// Grouped by a checksum column, with labels the app gives.
    pub fn is_checksum(self) -> bool {
        matches!(
            self,
            GroupBy::Sha256
                | GroupBy::Md5
                | GroupBy::Sha1
                | GroupBy::Crc32
                | GroupBy::Blake3
                | GroupBy::Sha512
        )
    }

    /// Grouped with labels the app gives (`Listing::set_group_labels`).
    pub fn is_given(self) -> bool {
        self.is_checksum() || self == GroupBy::Git
    }
}

/// The group of a row whose label the app hasn't given yet: its checksum or git state
/// isn't read.
pub fn unread_group(by: GroupBy) -> GroupLabel {
    GroupLabel {
        // Git's come after every state; a checksum's after the hashes (`checksum_labels`).
        rank: if by == GroupBy::Git { 6 } else { 3 },
        title: "Not read yet".to_owned(),
    }
}

/// The Git column's group for a state, most pressing first; None is an entry git ignores
/// (or a folder outside any repository).
pub fn git_group(state: Option<GitBadge>) -> GroupLabel {
    let (rank, title) = match state {
        Some(GitBadge::Conflict) => (0, "In conflict"),
        Some(GitBadge::Staged) => (1, "Staged"),
        Some(GitBadge::Modified) => (2, "Changed"),
        Some(GitBadge::Untracked) => (3, "Untracked"),
        Some(GitBadge::Clean) => (4, "Clean"),
        None => (5, "Not in git"),
    };
    GroupLabel {
        rank,
        title: title.to_owned(),
    }
}

/// The local time zone, for the date groups: minutes ahead of UTC at a moment
/// (milliseconds since 1970), so each date is read with its own day's offset.
#[derive(Debug, Clone, Copy)]
pub struct Tz {
    pub offset_at: fn(i64) -> i32,
}

impl Default for Tz {
    /// UTC.
    fn default() -> Self {
        Tz { offset_at: |_| 0 }
    }
}

/// The same zone when it's the same function: a listing groups again only when the zone
/// (or the time) it grouped by changes.
impl PartialEq for Tz {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::fn_addr_eq(self.offset_at, other.offset_at)
    }
}

impl Eq for Tz {}

/// A group's name and where it stands: groups show by rank, then by title, ignoring case
/// as names sort ("C:\a" before "C:\Docs").
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GroupLabel {
    pub rank: u32,
    pub title: String,
}

impl Ord for GroupLabel {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        // Lower-cased as it is compared, character by character: sorting calls this for
        // pairs of rows, so it makes no strings of its own.
        self.rank
            .cmp(&other.rank)
            .then_with(|| {
                self.title
                    .chars()
                    .flat_map(char::to_lowercase)
                    .cmp(other.title.chars().flat_map(char::to_lowercase))
            })
            // Equal only when the same, as Eq says.
            .then_with(|| self.title.cmp(&other.title))
    }
}

impl PartialOrd for GroupLabel {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// What a row's group comes from.
#[derive(Debug, Clone, Copy)]
pub struct GroupFacts<'a> {
    pub name: &'a str,
    pub is_dir: bool,
    /// None when it was never read (a remote place's cold listing).
    pub size: Option<u64>,
    pub modified_ms: i64,
    pub created_ms: i64,
    pub accessed_ms: i64,
    pub type_name: &'a str,
    /// The folder a search result was found in; None elsewhere.
    pub folder: Option<&'a str>,
}

const DAY_MS: i64 = 86_400_000;
const KB: u64 = 1024;
const MB: u64 = 1024 * KB;
const GB: u64 = 1024 * MB;
/// FILETIME 0 (the year 1601), and anything before it, reads as no date.
const NO_DATE_BEFORE: i64 = -11_644_473_600_000;
/// Part II's name for the first name group.
const SIGNS: &str = "0–9 and signs";

/// The group a row falls in; None when not grouping.
pub fn group_of(by: GroupBy, row: &GroupFacts<'_>, now_ms: i64, tz: &Tz) -> Option<GroupLabel> {
    match by {
        GroupBy::None => None,
        GroupBy::Name => Some(name_group(row.name)),
        GroupBy::Type => Some(label(0, row.type_name)),
        GroupBy::Size => Some(size_group(row)),
        GroupBy::Modified => Some(date_group(row.modified_ms, now_ms, tz)),
        GroupBy::Created => Some(date_group(row.created_ms, now_ms, tz)),
        GroupBy::Accessed => Some(date_group(row.accessed_ms, now_ms, tz)),
        GroupBy::Folder => Some(label(0, row.folder.unwrap_or_default())),
        // The listing takes these from the labels the app gives.
        GroupBy::Sha256
        | GroupBy::Md5
        | GroupBy::Sha1
        | GroupBy::Crc32
        | GroupBy::Blake3
        | GroupBy::Sha512
        | GroupBy::Git => None,
    }
}

fn label(rank: u32, title: impl Into<String>) -> GroupLabel {
    GroupLabel {
        rank,
        title: title.into(),
    }
}

/// "0–9 and signs", then A to Z, then other letters (É, Ж, 日) by themselves.
fn name_group(name: &str) -> GroupLabel {
    match name.chars().next() {
        Some(first) if first.is_ascii_alphabetic() => {
            let letter = first.to_ascii_uppercase();
            label(1 + u32::from(letter as u8 - b'A'), letter.to_string())
        }
        Some(first) if first.is_alphabetic() => {
            label(100, first.to_uppercase().collect::<String>())
        }
        _ => label(0, SIGNS),
    }
}

/// Folders, then Part II's sizes smallest first, then sizes never read.
fn size_group(row: &GroupFacts<'_>) -> GroupLabel {
    if row.is_dir {
        return label(0, "Folders");
    }
    match row.size {
        None => label(7, "Size not known"),
        Some(0) => label(1, "Empty"),
        Some(size) if size < 16 * KB => label(2, "Tiny"),
        Some(size) if size < MB => label(3, "Small"),
        Some(size) if size < 128 * MB => label(4, "Medium"),
        Some(size) if size < GB => label(5, "Large"),
        Some(_) => label(6, "Huge"),
    }
}

/// Part II's date groups, newest first; older years by their number, then no date.
fn date_group(ms: i64, now_ms: i64, tz: &Tz) -> GroupLabel {
    if ms <= NO_DATE_BEFORE {
        return label(u32::MAX, "No date");
    }
    // Each moment on its own day's clock: a summer evening stays on its summer date.
    let local = |at: i64| at.saturating_add(i64::from((tz.offset_at)(at)) * 60_000);
    let day = local(ms).div_euclid(DAY_MS);
    let today = local(now_ms).div_euclid(DAY_MS);
    if day > today {
        return label(0, "Later");
    }
    if day == today {
        return label(1, "Today");
    }
    if day == today - 1 {
        return label(2, "Yesterday");
    }
    // Weeks start on Monday.
    let week_start = today - weekday(today);
    if day >= week_start {
        return label(3, "Earlier this week");
    }
    if day >= week_start - 7 {
        return label(4, "Last week");
    }
    let (year, month) = civil(day);
    let (now_year, now_month) = civil(today);
    if (year, month) == (now_year, now_month) {
        return label(5, "Earlier this month");
    }
    let last_month = if now_month == 1 {
        (now_year - 1, 12)
    } else {
        (now_year, now_month - 1)
    };
    if (year, month) == last_month {
        return label(6, "Last month");
    }
    if year == now_year {
        return label(7, "Earlier this year");
    }
    let years_ago = u32::try_from(now_year - year).unwrap_or(u32::MAX);
    label(
        100u32.saturating_add(years_ago).min(u32::MAX - 1),
        year.to_string(),
    )
}

/// Monday 0 to Sunday 6, for days since 1970 (a Thursday).
fn weekday(day: i64) -> i64 {
    (day + 3).rem_euclid(7)
}

/// The year and month of a day counted from 1970 (Howard Hinnant's civil-from-days).
fn civil(days: i64) -> (i64, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, u32::try_from(month).unwrap_or(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 86_400_000;
    /// Thursday 31 December 2026, noon UTC.
    const NOW: i64 = 1_798_718_400_000;

    fn file(name: &str) -> GroupFacts<'_> {
        GroupFacts {
            name,
            is_dir: false,
            size: Some(1),
            modified_ms: NOW,
            created_ms: NOW,
            accessed_ms: NOW,
            type_name: "Text Document",
            folder: None,
        }
    }

    fn title(by: GroupBy, row: &GroupFacts<'_>) -> String {
        group_of(by, row, NOW, &Tz::default())
            .map(|label| label.title)
            .unwrap_or_default()
    }

    #[test]
    fn size_buckets_match_part_ii() {
        let sized = |size| GroupFacts { size, ..file("a") };
        let titles: Vec<String> = [
            Some(0),
            Some(16_383),
            Some(16 * KB),
            Some(MB - 1),
            Some(MB),
            Some(128 * MB),
            Some(GB - 1),
            Some(GB),
            None,
        ]
        .into_iter()
        .map(|size| title(GroupBy::Size, &sized(size)))
        .collect();
        assert_eq!(
            titles,
            [
                "Empty",
                "Tiny",
                "Small",
                "Small",
                "Medium",
                "Large",
                "Large",
                "Huge",
                "Size not known"
            ]
        );
        let folder = GroupFacts {
            is_dir: true,
            size: None,
            ..file("dir")
        };
        assert_eq!(title(GroupBy::Size, &folder), "Folders");
        // Shown smallest first, folders before every size.
        let rank = |row: &GroupFacts<'_>| group_of(GroupBy::Size, row, NOW, &Tz::default());
        assert!(rank(&folder) < rank(&sized(Some(0))));
        assert!(rank(&sized(Some(0))) < rank(&sized(Some(GB))));
        assert!(rank(&sized(Some(GB))) < rank(&sized(None)));
    }

    #[test]
    fn date_buckets_match_part_ii() {
        let at = |ms| GroupFacts {
            modified_ms: ms,
            ..file("a")
        };
        let titles: Vec<String> = [
            NOW + DAY,
            NOW - 3_600_000,
            NOW - DAY,
            NOW - 3 * DAY,
            NOW - 7 * DAY,
            NOW - 15 * DAY,
            NOW - 40 * DAY,
            NOW - 200 * DAY,
            NOW - 400 * DAY,
            i64::MIN,
        ]
        .into_iter()
        .map(|ms| title(GroupBy::Modified, &at(ms)))
        .collect();
        assert_eq!(
            titles,
            [
                "Later",
                "Today",
                "Yesterday",
                "Earlier this week",
                "Last week",
                "Earlier this month",
                "Last month",
                "Earlier this year",
                "2025",
                "No date"
            ]
        );
        // A local time zone moves the day's edge: 11 pm UTC is tomorrow in UTC+2.
        let late = at(NOW + 11 * 3_600_000);
        let east = group_of(GroupBy::Modified, &late, NOW, &Tz { offset_at: |_| 120 });
        assert_eq!(east.map(|label| label.title).as_deref(), Some("Later"));
        // Created and accessed use their own dates.
        let created = GroupFacts {
            created_ms: NOW - DAY,
            ..file("a")
        };
        assert_eq!(title(GroupBy::Created, &created), "Yesterday");
        assert_eq!(title(GroupBy::Accessed, &created), "Today");
    }

    /// Central Europe in 2026: summer time (UTC+2) from 29 March to 25 October, 01:00 UTC.
    fn europe(ms: i64) -> i32 {
        if (1_774_746_000_000..1_792_890_000_000).contains(&ms) {
            120
        } else {
            60
        }
    }

    #[test]
    fn a_date_falls_on_the_day_its_own_offset_says() {
        // Monday 26 October 2026, 00:30 in Central Europe: winter time (UTC+1) since
        // Sunday.
        let now = 1_792_971_000_000;
        // 22:30 UTC on Saturday the 24th was 00:30 on Sunday on that day's summer clock:
        // yesterday, not last week.
        let saved = GroupFacts {
            modified_ms: 1_792_881_000_000,
            ..file("a")
        };
        let tz = Tz { offset_at: europe };
        let group = group_of(GroupBy::Modified, &saved, now, &tz).map(|g| g.title);
        assert_eq!(group.as_deref(), Some("Yesterday"));
    }

    #[test]
    fn name_bucket_for_digits_is_hash() {
        assert_eq!(title(GroupBy::Name, &file("7up.txt")), "0–9 and signs");
        assert_eq!(title(GroupBy::Name, &file("_notes")), "0–9 and signs");
        assert_eq!(title(GroupBy::Name, &file("apple")), "A");
        assert_eq!(title(GroupBy::Name, &file("Zebra")), "Z");
        assert_eq!(title(GroupBy::Name, &file("éclair")), "É");
        let rank = |name| group_of(GroupBy::Name, &file(name), NOW, &Tz::default());
        assert!(rank("1") < rank("a") && rank("a") < rank("b") && rank("z") < rank("é"));
    }

    #[test]
    fn type_groups_by_the_type_name_and_none_groups_nothing() {
        let pdf = GroupFacts {
            type_name: "PDF Document",
            ..file("a.pdf")
        };
        assert_eq!(title(GroupBy::Type, &pdf), "PDF Document");
        assert!(
            group_of(GroupBy::Type, &pdf, NOW, &Tz::default())
                < group_of(GroupBy::Type, &file("b"), NOW, &Tz::default())
        );
        assert_eq!(group_of(GroupBy::None, &pdf, NOW, &Tz::default()), None);
    }
}

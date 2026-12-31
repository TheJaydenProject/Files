//! The local time, for names made from it ("Pasted 2026-12-24 10-30-00.png"), and its
//! offset from UTC, for the date groups.

use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
use windows::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTimeEx};

/// Milliseconds from 1601-01-01 (FILETIME's start) to 1970-01-01.
const MS_1601_TO_1970: i64 = 11_644_473_600_000;

/// A local date and time, to the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
}

pub fn local_now() -> LocalTime {
    // SAFETY: GetLocalTime only fills the struct it returns.
    let t = unsafe { GetLocalTime() };
    LocalTime {
        year: t.wYear,
        month: t.wMonth,
        day: t.wDay,
        hour: t.wHour,
        minute: t.wMinute,
        second: t.wSecond,
    }
}

/// How many minutes the local time is ahead of UTC now, daylight saving included.
pub fn utc_offset_minutes() -> i32 {
    // SAFETY: both only fill the structs they return.
    let (local, utc) = unsafe { (GetLocalTime(), GetSystemTime()) };
    let minutes = |t: &SYSTEMTIME| {
        days_from_civil(t.wYear, t.wMonth, t.wDay) * 1440
            + i64::from(t.wHour) * 60
            + i64::from(t.wMinute)
    };
    // The clocks are read a moment apart; real offsets are whole quarter hours.
    let quarters = (minutes(&local) - minutes(&utc) + 7).div_euclid(15);
    i32::try_from(quarters * 15).unwrap_or(0)
}

/// How many minutes the local time was, or will be, ahead of UTC at `ms` milliseconds
/// since 1970 (UTC), by this PC's time zone and that year's summer-time rules: a file
/// saved in summer reads its summer hour in winter too. The offset now when Windows can't
/// say. Remembered by day, as a folder grouped by date asks about each of its files; the
/// days are forgotten when the zone's offset now changes (read at most once a second), so
/// a zone changed while Files runs shows in the next listing read (review A-M9).
//
// SIMPLIFICATION: a change between two zones with the same offset now but different
// summer-time rules isn't seen until Files restarts, and a listing already shown keeps its
// date groups until it is read again (F5); the upgrade path is clearing the days and
// regrouping open listings on WM_TIMECHANGE.
pub fn utc_offset_minutes_at(ms: i64) -> i32 {
    thread_local! {
        static DAYS: std::cell::RefCell<DayCache> = std::cell::RefCell::new(DayCache::default());
    }
    DAYS.with(|days| {
        offset_through(
            &mut days.borrow_mut(),
            ms,
            std::time::Instant::now(),
            utc_offset_minutes,
            offset_from_windows,
        )
    })
}

/// `utc_offset_minutes_at` with its clock and Windows' answers given: at most once a
/// second (`now`), the zone's offset now (`offset_now`) tells the days whether the zone
/// changed; then the day's offset, looked up with `lookup` when not remembered.
fn offset_through(
    days: &mut DayCache,
    ms: i64,
    now: std::time::Instant,
    offset_now: impl FnOnce() -> i32,
    lookup: impl Fn(i64) -> i32,
) -> i32 {
    let is_due = days
        .zone_read
        .is_none_or(|read| now.duration_since(read) >= std::time::Duration::from_secs(1));
    if is_due {
        days.zone_read = Some(now);
        days.follow_zone(offset_now());
    }
    days.offset(ms, lookup)
}

const DAY_MS: i64 = 86_400_000;

/// Offsets by UTC day: a zone changes its offset at most once in a day, so a look at each
/// end of a day answers for all of it, and only a day with a change asks again.
#[derive(Default)]
struct DayCache {
    /// The day's offset, or None for a day whose clocks change.
    days: std::collections::HashMap<i64, Option<i32>>,
    /// The zone's offset now when the days were remembered.
    zone: Option<i32>,
    /// When the offset now was last read.
    zone_read: Option<std::time::Instant>,
}

impl DayCache {
    /// About 22 years of days, then they're forgotten and looked up again.
    const KEPT: usize = 8192;

    /// The zone's offset now: one other than the days were remembered under means the
    /// zone (or the clock's season) changed, and the days are looked up again.
    fn follow_zone(&mut self, offset_now: i32) {
        if self.zone != Some(offset_now) {
            if self.zone.is_some() {
                self.days.clear();
            }
            self.zone = Some(offset_now);
        }
    }

    fn offset(&mut self, ms: i64, lookup: impl Fn(i64) -> i32) -> i32 {
        let day = ms.div_euclid(DAY_MS);
        let whole = match self.days.get(&day) {
            Some(whole) => *whole,
            None => {
                let start = day.saturating_mul(DAY_MS);
                let (first, last) = (lookup(start), lookup(start.saturating_add(DAY_MS - 1)));
                if self.days.len() >= Self::KEPT {
                    self.days.clear();
                }
                let whole = (first == last).then_some(first);
                self.days.insert(day, whole);
                whole
            }
        };
        whole.unwrap_or_else(|| lookup(ms))
    }
}

/// `utc_offset_minutes_at`, asking Windows every time.
fn offset_from_windows(ms: i64) -> i32 {
    let Some(ticks) = ms
        .checked_add(MS_1601_TO_1970)
        .and_then(|from_1601| from_1601.checked_mul(10_000))
        .and_then(|ticks| u64::try_from(ticks).ok())
    else {
        return utc_offset_minutes();
    };
    let file_time = FILETIME {
        dwLowDateTime: u32::try_from(ticks & 0xFFFF_FFFF).unwrap_or(0),
        dwHighDateTime: u32::try_from(ticks >> 32).unwrap_or(0),
    };
    let mut utc = SYSTEMTIME::default();
    let mut local = SYSTEMTIME::default();
    // SAFETY: each call reads only the struct it is given first and fills the one it is
    // given second; all three live on this stack for the calls' length.
    let converted = unsafe {
        FileTimeToSystemTime(&file_time, &mut utc).is_ok()
            && SystemTimeToTzSpecificLocalTimeEx(None, &utc, &mut local).is_ok()
    };
    if !converted {
        return utc_offset_minutes();
    }
    let minutes = |t: &SYSTEMTIME| {
        days_from_civil(t.wYear, t.wMonth, t.wDay) * 1440
            + i64::from(t.wHour) * 60
            + i64::from(t.wMinute)
    };
    i32::try_from(minutes(&local) - minutes(&utc)).unwrap_or(0)
}

/// Days from 1970-01-01 to a civil date (Howard Hinnant's days-from-civil).
fn days_from_civil(year: u16, month: u16, day: u16) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year.rem_euclid(400);
    // Months counted from March, so February's leap day comes last.
    let month_index = (i64::from(month) + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_local_time_is_now() {
        let now = local_now();
        assert!(now.year >= 2026 && (1..=12).contains(&now.month) && now.second < 60);
    }

    #[test]
    fn the_utc_offset_is_a_real_time_zone() {
        let offset = utc_offset_minutes();
        assert!((-720..=840).contains(&offset), "{offset}");
        assert_eq!(offset % 15, 0, "{offset}");
        // Agrees with the local clock: local minus offset is UTC.
        let utc = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs() as i64
            / 60;
        let now = local_now();
        let local = days_from_civil(now.year, now.month, now.day) * 1440
            + i64::from(now.hour) * 60
            + i64::from(now.minute);
        assert!((local - i64::from(offset) - utc).abs() <= 1);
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
    fn a_day_is_looked_up_once_unless_its_clocks_change() {
        let asked = std::cell::Cell::new(0);
        let lookup = |ms: i64| {
            asked.set(asked.get() + 1);
            europe(ms)
        };
        let mut days = DayCache::default();
        // A whole summer day, every quarter hour: two lookups, one at each end.
        let july = 1_782_864_000_000;
        for quarter in 0..96 {
            let ms = july + quarter * 900_000;
            assert_eq!(days.offset(ms, lookup), europe(ms));
        }
        assert_eq!(asked.get(), 2);
        // 25 October, when the clocks go back at 01:00 UTC: each moment asks again.
        let change = 1_792_886_400_000;
        for quarter in 0..96 {
            let ms = change + quarter * 900_000;
            assert_eq!(days.offset(ms, lookup), europe(ms), "{ms}");
        }
        assert_eq!(asked.get(), 2 + 2 + 96);
    }

    #[test]
    fn a_time_zone_changed_while_files_runs_takes_effect() {
        // Review A-M9: days were remembered for the thread's life, so a zone changed while
        // Files ran never showed in dates already seen.
        let july = 1_782_864_000_000;
        let mut days = DayCache::default();
        days.follow_zone(120);
        assert_eq!(days.offset(july, |_| 120), 120);
        // Another zone: its offset now differs, and the days remembered go.
        days.follow_zone(-300);
        assert_eq!(days.offset(july, |_| -240), -240);
        // The same zone again forgets nothing.
        days.follow_zone(-300);
        assert_eq!(days.offset(july, |_| 0), -240);
    }

    #[test]
    fn the_offset_at_a_moment_follows_a_zone_changed_while_files_runs() {
        // Review W12: the zone test above passed even if utc_offset_minutes_at never told
        // the cache about the zone. This goes through what utc_offset_minutes_at runs.
        use std::time::{Duration, Instant};
        let july = 1_782_864_000_000;
        let mut days = DayCache::default();
        let start = Instant::now();
        assert_eq!(offset_through(&mut days, july, start, || 120, |_| 120), 120);
        // The zone changes. Within the second, the offset now isn't read again.
        let soon = start + Duration::from_millis(500);
        assert_eq!(
            offset_through(&mut days, july, soon, || -300, |_| -240),
            120
        );
        // Past it, the new zone is seen and the day looked up again.
        let later = start + Duration::from_millis(1500);
        assert_eq!(
            offset_through(&mut days, july, later, || -300, |_| -240),
            -240
        );
    }

    #[test]
    fn a_remembered_day_gives_what_windows_says_through_a_change_of_clocks() {
        // Every quarter hour of 2026 (zones change their offset only on a quarter hour),
        // asked twice so the second answer comes from what was remembered.
        let start = 1_767_225_600_000_i64;
        for round in 0..2 {
            for quarter in 0..(365 * 96) {
                let ms = start + quarter * 900_000;
                assert_eq!(
                    utc_offset_minutes_at(ms),
                    offset_from_windows(ms),
                    "round {round}, {ms}"
                );
            }
        }
    }

    #[test]
    fn the_offset_at_a_moment_is_the_zones_offset_then() {
        let now_ms = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_millis(),
        )
        .unwrap();
        // Now, it is the offset the clock shows now.
        assert_eq!(utc_offset_minutes_at(now_ms), utc_offset_minutes());
        // Any moment's offset is a real one, in quarter hours: winter and summer of 2026,
        // 1970 and a day before it.
        for ms in [1_767_268_800_000, 1_782_907_200_000, 0, -86_400_000] {
            let offset = utc_offset_minutes_at(ms);
            assert!((-720..=840).contains(&offset), "{ms}: {offset}");
            assert_eq!(offset % 15, 0, "{ms}: {offset}");
        }
    }
}

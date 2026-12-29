//! The local time, for names made from it ("Pasted 2026-12-24 10-30-00.png"), and its
//! offset from UTC, for the date groups.

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};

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
}

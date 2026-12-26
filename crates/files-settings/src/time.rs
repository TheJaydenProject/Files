//! TOML date-times (state.toml's `last = 2026-12-23T09:31:00Z`) and the milliseconds
//! since 1970 the window counts in, in UTC and whole seconds.

use toml::value::{Date, Datetime, Offset, Time};

const MS_PER_DAY: i64 = 86_400_000;

/// Days from 1970-01-01 to the date (Howard Hinnant's days_from_civil).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The date `days` after 1970-01-01, as (year, month, day).
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

/// A UTC date-time for `ms` milliseconds since 1970, to the second.
pub fn datetime_from_unix_ms(ms: i64) -> Datetime {
    let (days, in_day) = (ms.div_euclid(MS_PER_DAY), ms.rem_euclid(MS_PER_DAY));
    let (year, month, day) = civil_from_days(days);
    let seconds = in_day / 1000;
    // Every part fits its field: the ranges come from the arithmetic above.
    let narrow = |v: i64| u8::try_from(v).unwrap_or(0);
    Datetime {
        date: Some(Date {
            year: u16::try_from(year).unwrap_or(1970),
            month: narrow(month),
            day: narrow(day),
        }),
        time: Some(Time {
            hour: narrow(seconds / 3600),
            minute: narrow(seconds / 60 % 60),
            second: Some(narrow(seconds % 60)),
            nanosecond: None,
        }),
        offset: Some(Offset::Z),
    }
}

/// Milliseconds since 1970 for a date-time with a date; a missing time is midnight and a
/// missing offset is UTC.
pub fn unix_ms_of(datetime: &Datetime) -> Option<i64> {
    let date = datetime.date?;
    let days = days_from_civil(
        i64::from(date.year),
        i64::from(date.month),
        i64::from(date.day),
    );
    let (hour, minute, second) = datetime
        .time
        .map_or((0, 0, 0), |t| (t.hour, t.minute, t.second.unwrap_or(0)));
    let offset_minutes = match datetime.offset {
        Some(Offset::Custom { minutes }) => i64::from(minutes),
        _ => 0,
    };
    let seconds =
        i64::from(hour) * 3600 + i64::from(minute) * 60 + i64::from(second) - offset_minutes * 60;
    Some(days * MS_PER_DAY + seconds * 1000)
}

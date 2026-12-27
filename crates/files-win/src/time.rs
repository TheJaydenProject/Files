//! The local time, for names made from it ("Pasted 2026-12-24 10-30-00.png").

use windows::Win32::System::SystemInformation::GetLocalTime;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_local_time_is_now() {
        let now = local_now();
        assert!(now.year >= 2026 && (1..=12).contains(&now.month) && now.second < 60);
    }
}

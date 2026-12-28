//! Crash reports (DESIGN 13, B-22): a panic writes `crashes/<local time>.txt` with what and
//! where, the backtrace and the log's last 200 lines. A crash the panic hook never sees
//! leaves a minidump instead (files-win). `crashes/` keeps the newest twenty of both.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use time::OffsetDateTime;

/// Reports and minidumps `crashes/` keeps (DESIGN 8.1).
pub const KEEP: usize = 20;
/// Log lines a report carries.
pub const LOG_LINES: usize = 200;

/// A report's name: the local time to the millisecond, as files-win names its minidumps,
/// so the two kinds sort together.
fn report_name(now: OffsetDateTime) -> String {
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}.{:03}",
        now.year(),
        u8::from(now.month()),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
        now.millisecond()
    )
}

/// The reports and minidumps in `dir`, oldest first.
fn reports(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "txt" || x == "dmp"))
        .collect();
    found.sort();
    found
}

/// Writes one report, then keeps the newest `KEEP`.
pub fn write_report(
    dir: &Path,
    what: &str,
    place: &str,
    backtrace: &str,
    log_tail: &[String],
    now: OffsetDateTime,
) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let name = report_name(now);
    let mut path = dir.join(format!("{name}.txt"));
    // Two panics in one millisecond: the second gets a number.
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{name}-{n}.txt"));
        n += 1;
    }
    let mut text = format!(
        "Files {} panicked at {place}:\n{what}\n\nBacktrace:\n{backtrace}\n\nThe log's last {} lines:\n",
        env!("CARGO_PKG_VERSION"),
        log_tail.len()
    );
    for line in log_tail {
        text.push_str(line);
        text.push('\n');
    }
    fs::write(&path, text)?;
    for old in reports(dir).iter().rev().skip(KEEP) {
        let _ = fs::remove_file(old);
    }
    Ok(path)
}

/// The newest report or minidump, if any: their names sort by time.
pub fn newest(dir: &Path) -> Option<PathBuf> {
    reports(dir).pop()
}

/// Installs the panic hook: each panic writes a report and a log line, then Rust prints
/// its own message as before.
pub fn install_panic_hook(
    crashes: PathBuf,
    log_tail: impl Fn() -> Vec<String> + Send + Sync + 'static,
) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload();
        let what = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no message".to_owned());
        let place = info
            .location()
            .map_or_else(|| "an unknown place".to_owned(), ToString::to_string);
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        // now_local is sound on Windows; time refuses it only on some Unix setups.
        let now = OffsetDateTime::now_local().unwrap_or_else(|_| OffsetDateTime::now_utc());
        match write_report(&crashes, &what, &place, &backtrace, &log_tail(), now) {
            Ok(report) => {
                tracing::error!(%what, %place, report = %report.display(), "Files panicked");
            }
            Err(e) => {
                tracing::error!(%what, %place, error = %e, "Files panicked; no crash report");
            }
        }
        previous(info);
    }));
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    /// The panic hook is the process's own: one test at a time replaces it.
    static HOOK: Mutex<()> = Mutex::new(());

    fn names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn panic_writes_a_report_with_log_tail() {
        let dir = tempfile::tempdir().unwrap();
        let crashes = dir.path().join("crashes");
        let _one_at_a_time = HOOK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = std::panic::take_hook();
        install_panic_hook(crashes.clone(), || vec!["the log's last line".to_owned()]);
        let panicked = std::panic::catch_unwind(|| panic!("a forced panic"));
        std::panic::set_hook(before);
        assert!(panicked.is_err());
        // Another test's panic could land here too: find this one by its words.
        let report = names(&crashes)
            .into_iter()
            .map(|name| fs::read_to_string(crashes.join(name)).unwrap())
            .find(|text| text.contains("a forced panic"))
            .expect("a report for the forced panic");
        assert!(report.contains("crash.rs"), "where it panicked: {report}");
        assert!(report.contains("the log's last line"), "{report}");
        assert!(newest(&crashes).is_some());
    }

    #[test]
    fn only_twenty_reports_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("2027-01-01_00-00-00.000.dmp"), b"dump").unwrap();
        let start = OffsetDateTime::from_unix_timestamp(1_800_000_000).unwrap();
        for i in 0..25 {
            let at = start + time::Duration::seconds(i);
            write_report(dir.path(), "boom", "here", "", &[], at).unwrap();
        }
        let kept = names(dir.path());
        assert_eq!(kept.len(), KEEP);
        assert!(
            kept.iter().all(|name| name.ends_with(".txt")),
            "the old minidump went first: {kept:?}"
        );
        let newest = newest(dir.path()).unwrap();
        assert_eq!(
            newest.file_name().unwrap().to_str(),
            kept.last().map(String::as_str)
        );
    }
}

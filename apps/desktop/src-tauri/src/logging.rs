use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use time::{Date, OffsetDateTime};
use tracing_appender::non_blocking::WorkerGuard;
use tracing_subscriber::EnvFilter;

/// Log files kept, one per day (DESIGN 13).
const KEEP_DAYS: usize = 7;

/// One log file per local day, `files.YYYY-MM-DD.log`, keeping the newest few.
/// tracing-appender rolls on UTC days, so "yesterday's file" in local time could be
/// split across two files (DESIGN 13).
struct DailyFile {
    dir: PathBuf,
    keep: usize,
    open: Option<(Date, File)>,
}

impl DailyFile {
    fn new(dir: &Path, keep: usize) -> Self {
        Self {
            dir: dir.to_owned(),
            keep,
            open: None,
        }
    }

    fn write_on(&mut self, date: Date, buf: &[u8]) -> io::Result<usize> {
        let file = match &mut self.open {
            Some((open_date, file)) if *open_date == date => file,
            _ => {
                let file = OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(self.dir.join(format!("files.{date}.log")))?;
                self.prune();
                &mut self.open.insert((date, file)).1
            }
        };
        // DESIGN 13: anything shaped like a password, token or private key never reaches
        // the file. Each write is one whole event, so a secret isn't split across two.
        let text = String::from_utf8_lossy(buf);
        file.write_all(crate::diagnostics::redact_secrets(&text).as_bytes())?;
        Ok(buf.len())
    }

    /// Names sort by date, so everything before the newest `keep` goes.
    fn prune(&self) {
        let logs = day_files(&self.dir);
        let excess = logs.len().saturating_sub(self.keep);
        for old in &logs[..excess] {
            let _ = fs::remove_file(old);
        }
    }
}

impl Write for DailyFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        // now_local is sound on Windows; time refuses it only on some Unix setups.
        let today = OffsetDateTime::now_local()
            .unwrap_or_else(|_| OffsetDateTime::now_utc())
            .date();
        self.write_on(today, buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        match &mut self.open {
            Some((_, file)) => file.flush(),
            None => Ok(()),
        }
    }
}

/// The day files in `dir`, oldest first: their names sort by date.
fn day_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut logs: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("files.") && n.ends_with(".log"))
        })
        .collect();
    logs.sort();
    logs
}

/// The log's last `n` lines, oldest first, read across the newest day files.
pub fn tail(logs_dir: &Path, n: usize) -> Vec<String> {
    let mut lines = std::collections::VecDeque::with_capacity(n);
    for file in day_files(logs_dir).iter().rev() {
        let text = fs::read(file).map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        for line in text.unwrap_or_default().lines().rev() {
            if lines.len() == n {
                return lines.into();
            }
            lines.push_front(line.to_owned());
        }
    }
    lines.into()
}

/// Sends `tracing` output to one file per local day in `logs_dir`, keeping seven
/// (DESIGN 13). `filter` uses `EnvFilter` syntax and defaults to `info`. Keep the guard
/// for the life of the process: dropping it flushes whatever is still queued.
pub fn init_logging(logs_dir: &Path, filter: Option<String>) -> WorkerGuard {
    let wanted = filter
        .as_deref()
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .unwrap_or("info");
    let (env_filter, bad_filter) = match EnvFilter::try_new(wanted) {
        Ok(f) => (f, false),
        Err(_) => (EnvFilter::new("info"), true),
    };
    let (writer, guard) = match fs::create_dir_all(logs_dir) {
        Ok(()) => tracing_appender::non_blocking(DailyFile::new(logs_dir, KEEP_DAYS)),
        // Files still runs without a log folder; there is just nothing to read later.
        Err(e) => {
            eprintln!("Files can't write logs to {}: {e}", logs_dir.display());
            tracing_appender::non_blocking(io::sink())
        }
    };
    // Fails only when a subscriber is already installed, which happens in tests.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
        .with_timer(tracing_subscriber::fmt::time::LocalTime::rfc_3339())
        .with_writer(writer)
        .with_ansi(false)
        .try_init();
    if bad_filter {
        tracing::warn!(
            filter = wanted,
            "FILES_LOG isn't a valid filter; logging at info"
        );
    }
    guard
}

#[cfg(test)]
mod tests {
    use super::*;

    // The only test that installs the global subscriber: a second one would send its
    // lines to whichever folder the first test chose.
    #[test]
    fn writes_local_time_lines_to_todays_file() {
        let d = tempfile::tempdir().unwrap();
        {
            let _g = init_logging(d.path(), Some("info".into()));
            tracing::info!("hello-log-test");
        }
        let today = OffsetDateTime::now_local().unwrap().date();
        let text = std::fs::read_to_string(d.path().join(format!("files.{today}.log"))).unwrap();
        let line = text.lines().find(|l| l.contains("hello-log-test")).unwrap();
        let stamp = line.split_whitespace().next().unwrap();
        let at =
            OffsetDateTime::parse(stamp, &time::format_description::well_known::Rfc3339).unwrap();
        let local = time::UtcOffset::current_local_offset().unwrap();
        assert_eq!(at.offset(), local, "{line}");
    }

    fn day(n: u8) -> time::Date {
        time::Date::from_calendar_date(2026, time::Month::December, n).unwrap()
    }

    #[test]
    fn each_local_day_gets_its_own_file() {
        let d = tempfile::tempdir().unwrap();
        let mut log = DailyFile::new(d.path(), 7);
        log.write_on(day(24), b"first\n").unwrap();
        log.write_on(day(25), b"second\n").unwrap();
        let read = |name: &str| std::fs::read_to_string(d.path().join(name)).unwrap();
        assert_eq!(read("files.2026-12-24.log"), "first\n");
        assert_eq!(read("files.2026-12-25.log"), "second\n");
    }

    #[test]
    fn the_tail_runs_across_day_files() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("files.2026-12-24.log"), "a\nb\n").unwrap();
        std::fs::write(d.path().join("files.2026-12-25.log"), "c\nd\n").unwrap();
        std::fs::write(d.path().join("notes.txt"), "not a log\n").unwrap();
        assert_eq!(tail(d.path(), 3), ["b", "c", "d"]);
        assert_eq!(tail(d.path(), 10), ["a", "b", "c", "d"]);
        assert!(tail(&d.path().join("missing"), 3).is_empty());
    }

    #[test]
    fn secrets_never_reach_the_log_file() {
        let d = tempfile::tempdir().unwrap();
        DailyFile::new(d.path(), 7)
            .write_on(day(26), b"signing in with password=hunter2 now\n")
            .unwrap();
        let written = std::fs::read_to_string(d.path().join("files.2026-12-26.log")).unwrap();
        assert!(!written.contains("hunter2"), "{written}");
        assert!(written.contains("password=<redacted>"), "{written}");
    }

    #[test]
    fn keeps_the_newest_seven_days() {
        let d = tempfile::tempdir().unwrap();
        for n in 1..=9 {
            std::fs::write(d.path().join(format!("files.2026-12-0{n}.log")), "old").unwrap();
        }
        std::fs::write(d.path().join("notes.txt"), "not a log").unwrap();
        DailyFile::new(d.path(), 7)
            .write_on(day(10), b"new\n")
            .unwrap();
        let mut names: Vec<String> = std::fs::read_dir(d.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names.first().unwrap(), "files.2026-12-04.log");
        assert_eq!(names.len(), 8, "{names:?}"); // seven logs and notes.txt
        assert!(names.contains(&"notes.txt".to_owned()));
    }
}

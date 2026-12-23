use std::path::Path;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;

/// Sends `tracing` output to one file per day in `logs_dir`, keeping seven (DESIGN 13).
/// `filter` uses `EnvFilter` syntax and defaults to `info`. Keep the guard for the life
/// of the process: dropping it flushes whatever is still queued.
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
    // tracing-appender prunes old files before it creates the folder, which prints an
    // error on the very first run. A real failure here still surfaces from build().
    let _ = std::fs::create_dir_all(logs_dir);
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix("files")
        .filename_suffix("log")
        .max_log_files(7)
        .build(logs_dir);
    let (writer, guard) = match appender {
        Ok(appender) => tracing_appender::non_blocking(appender),
        // Files still runs without a log folder; there is just nothing to read later.
        Err(e) => {
            eprintln!("Files can't write logs to {}: {e}", logs_dir.display());
            tracing_appender::non_blocking(std::io::sink())
        }
    };
    // Fails only when a subscriber is already installed, which happens in tests.
    let _ = tracing_subscriber::fmt()
        .with_env_filter(env_filter)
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

    #[test]
    fn writes_a_daily_log_file() {
        let d = tempfile::tempdir().unwrap();
        {
            let _g = init_logging(d.path(), Some("info".into()));
            tracing::info!("hello-log-test");
        }
        let entry = std::fs::read_dir(d.path())
            .unwrap()
            .next()
            .unwrap()
            .unwrap();
        assert!(entry.file_name().to_string_lossy().starts_with("files."));
        assert!(
            std::fs::read_to_string(entry.path())
                .unwrap()
                .contains("hello-log-test")
        );
    }
}

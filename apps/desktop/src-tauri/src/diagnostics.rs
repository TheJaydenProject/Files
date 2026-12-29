//! "Copy diagnostics" and what it may say (DESIGN 13, B-22): version, Windows build,
//! WebView2 version, a settings summary, the log's last 500 lines and the newest crash
//! report, with the home folder as `~` and anything shaped like a secret removed.

use std::borrow::Cow;
use std::fmt::Write as _;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::{LazyLock, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::Instant;

use files_core::IpcError;
use regex::Regex;
use serde::Serialize;

use crate::AppState;

/// CREATE_NO_WINDOW, for `ver`.
const NO_WINDOW: u32 = 0x0800_0000;

/// Log lines "Copy diagnostics" carries.
pub const LOG_LINES: usize = 500;
const HIDDEN: &str = "<redacted>";

/// `name=value`, `name: value` and `"name": "value"`, for names that end in a secret's
/// word: `password`, but also `DB_PASSWORD`, `GITHUB_TOKEN` and `sessionToken`.
static NAMED_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)([A-Za-z0-9_.-]*(?:password|passwd|pwd|passphrase|secret|token|api[_-]?key|access[_-]?key|private[_-]?key))("?\s*[=:]\s*)("[^"]*"|'[^']*'|[^\s,;&"']+)"#,
    )
    .expect("a valid pattern")
});
/// The credentials in an `Authorization:` header, whatever their scheme.
static AUTH_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\b((?:proxy-)?authorization)(\s*[:=]\s*)(?:(?:bearer|basic|token|digest)\s+)?\S+",
    )
    .expect("a valid pattern")
});
/// A bearer token on its own: long enough not to be an ordinary word.
static SCHEME_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(bearer)\s+[A-Za-z0-9._~+/=-]{16,}").expect("a valid pattern")
});
/// The password in `scheme://user:password@host`.
static URL_SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b([a-z][a-z0-9+.-]*://[^\s:/@]+):[^\s@/]+@").expect("a valid pattern")
});
static PRIVATE_KEY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?(?:-----END [A-Z0-9 ]*PRIVATE KEY-----|\z)",
    )
    .expect("a valid pattern")
});

/// Anything shaped like a password, token or private key, replaced: logs are written
/// through this, and so is everything "Copy diagnostics" puts on the clipboard.
pub fn redact_secrets(text: &str) -> Cow<'_, str> {
    // Most lines hold nothing secret: those go through untouched, with no copy.
    let patterns = [
        &PRIVATE_KEY,
        &AUTH_HEADER,
        &SCHEME_SECRET,
        &URL_SECRET,
        &NAMED_SECRET,
    ];
    if !patterns.iter().any(|pattern| pattern.is_match(text)) {
        return Cow::Borrowed(text);
    }
    let text = PRIVATE_KEY.replace_all(text, "<private key redacted>");
    let text = AUTH_HEADER
        .replace_all(&text, format!("$1$2{HIDDEN}").as_str())
        .into_owned();
    let text = SCHEME_SECRET
        .replace_all(&text, format!("$1 {HIDDEN}").as_str())
        .into_owned();
    let text = URL_SECRET
        .replace_all(&text, format!("$1:{HIDDEN}@").as_str())
        .into_owned();
    let text = NAMED_SECRET
        .replace_all(&text, format!("$1$2{HIDDEN}").as_str())
        .into_owned();
    Cow::Owned(text)
}

/// `redact_secrets`, and the home folder shown as `~`, whatever its case or slashes.
pub fn redact(text: &str, home: &str) -> String {
    let text = redact_secrets(text);
    let home = home.trim_end_matches(['\\', '/']);
    if home.is_empty() {
        return text.into_owned();
    }
    // Backslashes, forward slashes, or doubled backslashes as JSON writes them.
    let pattern = home
        .split(['\\', '/'])
        .map(regex::escape)
        .collect::<Vec<_>>()
        .join(r"(?:\\\\|\\|/)");
    // Ending at a word's edge: `C:\Users\me` isn't the start of `C:\Users\melissa`.
    match Regex::new(&format!(r"(?i){pattern}\b")) {
        Ok(home) => home.replace_all(&text, "~").into_owned(),
        Err(_) => text.into_owned(),
    }
}

/// What "Copy diagnostics" gathers.
pub struct Facts {
    pub version: String,
    pub windows: String,
    pub webview2: String,
    /// The settings in force, as text.
    pub settings: String,
    pub log_tail: Vec<String>,
    /// The newest crash report's name and text.
    pub newest_crash: Option<(String, String)>,
    pub home: String,
}

/// The text "Copy diagnostics" puts on the clipboard, with nothing private in it.
pub fn diagnostics_text(facts: &Facts) -> String {
    let mut text = format!(
        "Files {}\nWindows {}\nWebView2 {}\n\nSettings in force:\n{}\n\nThe log's last {} lines:\n",
        facts.version,
        facts.windows,
        facts.webview2,
        facts.settings,
        facts.log_tail.len()
    );
    for line in &facts.log_tail {
        text.push_str(line);
        text.push('\n');
    }
    match &facts.newest_crash {
        Some((name, report)) => {
            let _ = write!(text, "\nThe newest crash report, {name}:\n{report}\n");
        }
        None => text.push_str("\nNo crash reports.\n"),
    }
    redact(&text, &facts.home)
}

/// How long windows took to open, for the Diagnostics page: from a launch (Win+E, a folder,
/// the tray) reaching Files to the new window's first paint, over the last 100.
#[derive(Debug, Default)]
pub struct OpenTimes {
    recent: std::collections::VecDeque<std::time::Duration>,
}

/// `OpenTimes` in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenSummary {
    pub count: u32,
    pub median_ms: u32,
    pub p95_ms: u32,
    pub last_ms: u32,
}

/// Window opens `OpenTimes` keeps.
const KEEP_OPENS: usize = 100;

impl OpenTimes {
    pub fn record(&mut self, took: std::time::Duration) {
        if self.recent.len() == KEEP_OPENS {
            self.recent.pop_front();
        }
        self.recent.push_back(took);
    }

    /// None until a window has opened.
    pub fn summary(&self) -> Option<OpenSummary> {
        let last = *self.recent.back()?;
        let mut sorted: Vec<_> = self.recent.iter().copied().collect();
        sorted.sort();
        // Nearest rank: the p-th percentile is the value at rank ceil(p × n / 100).
        let at = |p: usize| sorted[(p * sorted.len()).div_ceil(100).max(1) - 1];
        let ms = |d: std::time::Duration| u32::try_from(d.as_millis()).unwrap_or(u32::MAX);
        Some(OpenSummary {
            count: u32::try_from(sorted.len()).unwrap_or(u32::MAX),
            median_ms: ms(at(50)),
            p95_ms: ms(at(95)),
            last_ms: ms(last),
        })
    }
}

/// A launch is opening window `label`, asked for at `asked_at`; its first paint ends the
/// timing.
pub fn opening(state: &AppState, label: &str, asked_at: Instant) {
    lock(&state.opening).insert(label.to_owned(), asked_at);
}

/// What the Diagnostics page shows.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DiagnosticsInfo {
    pub version: String,
    pub windows: String,
    pub webview2: String,
    /// The log folder, which "Open log folder" opens in the pane.
    pub logs: String,
    /// The newest crash report's or minidump's name.
    pub newest_crash: Option<String>,
    pub window_opens: Option<OpenSummary>,
    /// None until a view first shows a thumbnail.
    pub thumbnails: Option<ThumbSummary>,
}

/// Thumbnails since Files started (DESIGN 13): waiting, made, timings, cache trouble.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct ThumbSummary {
    pub queued: u32,
    pub made: u32,
    pub timed_out: u32,
    pub median_ms: u32,
    pub p95_ms: u32,
    /// The thumbnail cache's latest error.
    pub problem: Option<String>,
}

impl From<files_shell::ThumbStats> for ThumbSummary {
    fn from(stats: files_shell::ThumbStats) -> Self {
        ThumbSummary {
            queued: stats.queued,
            made: stats.made,
            timed_out: stats.timed_out,
            median_ms: stats.median_ms,
            p95_ms: stats.p95_ms,
            problem: stats.problem,
        }
    }
}

/// The Windows version, as `ver` prints it inside its brackets: language-proof.
fn windows_version() -> String {
    static VERSION: OnceLock<String> = OnceLock::new();
    VERSION
        .get_or_init(|| {
            let printed = Command::new("cmd")
                .args(["/c", "ver"])
                .creation_flags(NO_WINDOW)
                .output()
                .map(|out| String::from_utf8_lossy(&out.stdout).into_owned())
                .unwrap_or_default();
            printed
                .split('[')
                .nth(1)
                .and_then(|inside| inside.split(']').next())
                .and_then(|inside| inside.split_whitespace().last())
                .unwrap_or("unknown")
                .to_owned()
        })
        .clone()
}

fn newest_crash_name(state: &AppState) -> Option<String> {
    crate::crash::newest(&state.settings.dir().crashes())
        .and_then(|path| path.file_name()?.to_str().map(str::to_owned))
}

#[tauri::command(async)]
pub fn diagnostics_info(state: tauri::State<'_, AppState>) -> DiagnosticsInfo {
    DiagnosticsInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        windows: windows_version(),
        webview2: tauri::webview_version().unwrap_or_else(|_| "unknown".to_owned()),
        logs: state.settings.dir().logs().display().to_string(),
        newest_crash: newest_crash_name(&state),
        window_opens: lock(&state.open_times).summary(),
        thumbnails: state.thumbs.get().map(|thumbs| thumbs.stats().into()),
    }
}

/// "Copy diagnostics": puts the diagnostics text on the clipboard.
#[tauri::command(async)]
pub fn diagnostics_copy(state: tauri::State<'_, AppState>) -> Result<(), IpcError> {
    let crashes = state.settings.dir().crashes();
    let newest_crash = crate::crash::newest(&crashes).and_then(|path| {
        let name = path.file_name()?.to_str()?.to_owned();
        let text = if path.extension().is_some_and(|x| x == "dmp") {
            format!("a minidump, kept in {}", crashes.display())
        } else {
            std::fs::read_to_string(&path).ok()?
        };
        Some((name, text))
    });
    let facts = Facts {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        windows: windows_version(),
        webview2: tauri::webview_version().unwrap_or_else(|_| "unknown".to_owned()),
        settings: serde_json::to_string_pretty(&*state.settings.config()).unwrap_or_default(),
        log_tail: crate::logging::tail(&state.settings.dir().logs(), LOG_LINES),
        newest_crash,
        home: std::env::var("USERPROFILE").unwrap_or_default(),
    };
    let text = diagnostics_text(&facts);
    let utf16: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    files_win::clipboard_set(&[(files_win::ClipFormat::Text, utf16)]).map_err(IpcError::from)
}

/// A window's page painted for the first time; one a launch opened counts toward the
/// window-open times.
#[tauri::command]
pub fn diagnostics_window_painted(window: tauri::Window, state: tauri::State<'_, AppState>) {
    let asked_at = lock(&state.opening).remove(window.label());
    if let Some(asked_at) = asked_at {
        lock(&state.open_times).record(asked_at.elapsed());
    }
}

/// The crash report Files hasn't asked about yet, once ("Files closed unexpectedly last
/// time. Copy diagnostics?"); later calls, and other windows, get none.
#[tauri::command]
pub fn diagnostics_crashed_last_time(state: tauri::State<'_, AppState>) -> Option<String> {
    let unseen = lock(&state.crash_unseen).take()?;
    lock(&state.last_crash_seen).clone_from(&unseen);
    state.save_flags();
    Some(unseen)
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const HOME: &str = r"C:\Users\me";

    #[test]
    fn window_open_times_give_the_median_and_95th() {
        let mut times = OpenTimes::default();
        assert_eq!(times.summary(), None);
        for ms in (1..=100).rev() {
            times.record(Duration::from_millis(ms));
        }
        let summary = times.summary().unwrap();
        assert_eq!(
            (
                summary.count,
                summary.median_ms,
                summary.p95_ms,
                summary.last_ms
            ),
            (100, 50, 95, 1)
        );
        times.record(Duration::from_millis(1000));
        let summary = times.summary().unwrap();
        assert_eq!(summary.count, 100, "the oldest goes");
        assert_eq!(summary.last_ms, 1000);
    }

    #[test]
    fn diagnostics_hide_home_folder_and_secrets() {
        let line = r#"INFO files: signing in with password=hunter2 from C:\Users\me\Documents; token: abc123 {"api_key": "zzz"} Authorization: Bearer eyJhbGciOi c:\users\ME\x"#;
        let shown = redact(line, HOME);
        for private in [
            "hunter2",
            "abc123",
            "zzz",
            "eyJhbGciOi",
            r"C:\Users\me",
            r"c:\users\ME",
        ] {
            assert!(!shown.contains(private), "{private} in {shown}");
        }
        assert!(shown.contains(r"~\Documents"), "{shown}");
        assert!(shown.contains("password=<redacted>"), "{shown}");
        let key = "-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXk\n-----END OPENSSH PRIVATE KEY-----";
        assert!(!redact(key, HOME).contains("b3BlbnNzaC1rZXk"));
        assert_eq!(redact("nothing to hide here", HOME), "nothing to hide here");
    }

    #[test]
    fn common_secret_shapes_are_hidden() {
        for (line, secret) in [
            ("DB_PASSWORD=hunter2", "hunter2"),
            ("GITHUB_TOKEN=ghp_abc123", "ghp_abc123"),
            ("AWS_SECRET_ACCESS_KEY=wJalrXUt", "wJalrXUt"),
            ("sessionToken=s3ss10n", "s3ss10n"),
            ("my_client_secret: shh", "shh"),
            ("cloning ssh://jay:p4ss@host/repo", "p4ss"),
            ("Authorization: token abc123def456", "abc123def456"),
        ] {
            let shown = redact_secrets(line);
            assert!(!shown.contains(secret), "{line} -> {shown}");
        }
    }

    #[test]
    fn ordinary_log_text_comes_through_whole() {
        for line in [
            "basic settings saved",
            "token refreshed for the session",
            "the keyword list has 12 tokens: fine",
        ] {
            assert_eq!(redact_secrets(line), line);
        }
    }

    #[test]
    fn copied_diagnostics_hold_what_was_asked_and_nothing_private() {
        let facts = Facts {
            version: "0.4.0".into(),
            windows: "10.0.26200.1234".into(),
            webview2: "131.0.2903.70".into(),
            settings: r#"{"favourites": [{"path": "C:\\Users\\me\\Work"}]}"#.into(),
            log_tail: vec!["first line".into(), "token=abc123 last line".into()],
            newest_crash: Some((
                "2026-12-28_10-00-00.000.txt".into(),
                r"Files panicked at C:\Users\me\src\x.rs".into(),
            )),
            home: HOME.into(),
        };
        let text = diagnostics_text(&facts);
        for wanted in [
            "Files 0.4.0",
            "Windows 10.0.26200.1234",
            "WebView2 131.0.2903.70",
            "first line",
            "last line",
            "2026-12-28_10-00-00.000.txt",
            r"~\\Work",
            r"~\src\x.rs",
        ] {
            assert!(text.contains(wanted), "{wanted} missing from:\n{text}");
        }
        assert!(
            !text.contains("abc123") && !text.contains(r"C:\Users\me"),
            "{text}"
        );
    }
}

//! Automatic updates (DESIGN D-32, B-2): Tauri's updater plugin reads latest.json from
//! GitHub Releases. An update installs only once its signature checks out against the
//! public key built into Files, and only while no job is running.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use files_core::{ErrorCode, IpcError};
use files_settings::UpdateCheck;
use tauri::{AppHandle, Manager, Runtime, Url};
use tauri_plugin_updater::{Update, UpdaterExt};
use tauri_specta::Event;

use crate::AppState;
use crate::cli::{CliIo, ExitCode};

/// Where installed copies look for a newer Files (DESIGN D-32).
pub const FEED: &str =
    "https://github.com/TheJaydenProject/Files/releases/latest/download/latest.json";
/// What a refused update says (DESIGN §10).
pub const REFUSED: &str = "Update refused: the signature didn't match.";

/// A newer Files, as the feed describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateInfo {
    pub version: String,
    pub notes: Option<String>,
}

/// A downloaded update whose signature checked out, kept in memory until it installs.
pub struct Ready {
    update: Update,
    bytes: Vec<u8>,
}

impl Ready {
    pub fn version(&self) -> &str {
        &self.update.version
    }
}

/// Checks for, downloads and installs updates for this Files.
pub struct Updater<R: Runtime> {
    app: AppHandle<R>,
    feed: Url,
    found: Mutex<Option<Update>>,
}

impl<R: Runtime> Updater<R> {
    /// `feed` is `[updates] feed`: empty for the official one.
    pub fn new(app: AppHandle<R>, feed: &str) -> Result<Self, IpcError> {
        let feed = if feed.trim().is_empty() {
            FEED
        } else {
            feed.trim()
        };
        let feed = Url::parse(feed).map_err(|e| {
            IpcError::new(
                ErrorCode::Invalid,
                format!("The update feed {feed} isn't a web address: {e}"),
            )
        })?;
        Ok(Self {
            app,
            feed,
            found: Mutex::new(None),
        })
    }

    fn plugin(&self) -> Result<tauri_plugin_updater::Updater, IpcError> {
        self.app
            .updater_builder()
            .endpoints(vec![self.feed.clone()])
            .map_err(update_error)?
            .timeout(ASK_WITHIN)
            .build()
            .map_err(update_error)
    }

    /// Asks the feed now; `None` when this Files is the newest.
    pub fn check_now(&self) -> Result<Option<UpdateInfo>, IpcError> {
        let found = tauri::async_runtime::block_on(self.plugin()?.check()).map_err(update_error)?;
        let info = found.as_ref().map(|update| UpdateInfo {
            version: update.version.clone(),
            notes: update.body.clone(),
        });
        *lock(&self.found) = found;
        Ok(info)
    }

    /// Downloads what `check_now` found; refused unless its signature checks out. The bytes
    /// stay in memory, so a refused update never reaches the disk.
    pub fn download(&self) -> Result<Ready, IpcError> {
        let update = lock(&self.found).clone().ok_or_else(|| {
            IpcError::new(ErrorCode::NotFound, "There's no newer Files to download.")
        })?;
        let bytes = tauri::async_runtime::block_on(update.download(|_, _| {}, || {}))
            .map_err(update_error)?;
        Ok(Ready { update, bytes })
    }

    /// Installs `ready` once no job runs (DESIGN D-32), running `before` just ahead of the
    /// installer. The installer replaces Files, which exits; it comes back afterwards when
    /// `restart` says so.
    pub fn install_when_idle(
        &self,
        ready: Ready,
        restart: bool,
        jobs_idle: impl Fn() -> bool,
        before: impl FnOnce(),
    ) -> Result<(), IpcError> {
        when_idle(jobs_idle, IDLE_POLL, move || {
            before();
            ready
                .update
                .restart_after_install(restart)
                .install(&ready.bytes)
                .map_err(update_error)
        })
    }
}

/// Sent to the windows with a note about updates: one is ready, or installing it failed.
#[derive(Debug, Clone, serde::Serialize, specta::Type, tauri_specta::Event)]
pub struct UpdateNotice {
    pub message: String,
}

const NOT_SET_UP: &str = "Updates aren't set up in this build of Files.";
/// How often the background watch looks whether a check is due.
const LOOK_EVERY: Duration = Duration::from_secs(60 * 60);

/// Whether a failed check is worth a note in the windows: a refused update is (DESIGN 13
/// alerts); being offline isn't, and the next period tries again.
fn tells_the_windows(e: &IpcError) -> bool {
    e.message == REFUSED
}

/// Whether `exe` is the installed Files: a copy elsewhere doesn't update itself (DESIGN
/// 6.6). `install_dir` is where the installer put Files.
fn is_installed_copy(exe: &Path, install_dir: Option<&Path>) -> bool {
    install_dir.is_some_and(|dir| {
        exe.parent()
            .is_some_and(|folder| files_ipc::same_program(folder, dir))
    })
}

/// Where the installer put Files: it records that as its vendor key's default value.
fn install_dir() -> Option<std::path::PathBuf> {
    files_win::hkcu_get(r"Software\TheJaydenProject\Files", "")
        .ok()
        .flatten()
        .and_then(|value| value.as_text())
        .map(std::path::PathBuf::from)
}

/// Whether this running files.exe is the installed one.
fn this_is_installed() -> bool {
    std::env::current_exe().is_ok_and(|exe| is_installed_copy(&exe, install_dir().as_deref()))
}

const NOT_INSTALLED: &str =
    "This copy of Files isn't the installed one, so it doesn't update itself.";

/// Whether this build carries an update key: without one, Files never looks for updates.
pub fn has_update_key<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|updater| updater.get("pubkey"))
        .and_then(|key| key.as_str())
        .is_some_and(|key| !key.trim().is_empty())
}

/// Looks for updates in the background (DESIGN D-32): at start, then hourly, it asks the
/// feed when a check is due and downloads a newer Files. Only the everyday Files does, in a
/// release build with an update key: a test copy never updates itself.
pub fn watch_for_updates(app: &AppHandle, role: &str) {
    if cfg!(debug_assertions) || role != "main" || !has_update_key(app) || !this_is_installed() {
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        loop {
            check_once(&app);
            std::thread::sleep(LOOK_EVERY);
        }
    });
}

fn check_once(app: &AppHandle) {
    let state = app.state::<AppState>();
    if lock(&state.update_ready).is_some() {
        return;
    }
    let config = state.settings.config();
    let updater = match Updater::new(app.clone(), &config.updates.feed) {
        Ok(updater) => updater,
        Err(e) => {
            tracing::warn!(error = %e, "updates.feed can't be used");
            return;
        }
    };
    let last = match state.last_update_check.load(Ordering::SeqCst) {
        0 => None,
        seconds => Some(UNIX_EPOCH + Duration::from_secs(seconds)),
    };
    let now = SystemTime::now();
    match scheduled_round(&updater, config.updates.check, last, now) {
        Round::NotDue => return,
        // Not recorded: until it installs, each start offers it again.
        Round::Ready(ready) => return offer(app, *ready),
        Round::Newest => {}
        Round::Failed(e) => {
            if tells_the_windows(&e) {
                notice(app, e.message.clone());
            }
            tracing::warn!(error = %e, detail = ?e.detail, "the update check didn't finish; the next one tries again");
        }
    }
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    state.last_update_check.store(seconds, Ordering::SeqCst);
    state.save_flags();
}

/// Keeps `ready` for "Restart to update", and tells the windows.
fn offer(app: &AppHandle, ready: Ready) {
    let message = format!("Files {} is ready: restart to update", ready.version());
    *lock(&app.state::<AppState>().update_ready) = Some(ready);
    notice(app, message);
}

fn notice(app: &AppHandle, message: String) {
    if let Err(e) = (UpdateNotice { message }).emit(app) {
        tracing::warn!(error = %e, "the windows weren't told about the update");
    }
}

/// Whether an update installs now: installing ends Files and its helper, so it waits while
/// `jobs` run or a `recording` does (A-1).
pub fn installs_now(jobs: usize, recording: bool) -> bool {
    jobs == 0 && !recording
}

/// Whether an update could install now, from what runs.
fn idle(state: &AppState) -> bool {
    installs_now(
        state.running_jobs.list().len(),
        crate::commands::app::recording_runs(state),
    )
}

/// "Restart to update": installs the waiting update once no job or recording runs; Files
/// exits and comes back as the new version. True while it waits for them to finish.
#[tauri::command]
pub fn update_restart(app: AppHandle, state: tauri::State<'_, AppState>) -> Result<bool, IpcError> {
    let ready = lock(&state.update_ready)
        .take()
        .ok_or_else(|| IpcError::new(ErrorCode::NotFound, "No update is ready yet."))?;
    let waits = !idle(&state);
    std::thread::spawn(move || install(&app, ready, true));
    Ok(waits)
}

/// Installs `ready` once no job or recording runs. Files saves what an exit saves, and the
/// helper lets go so the installer can replace files.exe; Files comes back afterwards when
/// `restart` says so.
fn install(app: &AppHandle, ready: Ready, restart: bool) {
    let state = app.state::<AppState>();
    let jobs_idle = || idle(&state);
    let before_installing = || {
        state.save_before_exit();
        let helper = state
            .helper
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(helper) = helper {
            helper.stop(true);
        }
    };
    let installed = Updater::new(app.clone(), "").and_then(|updater| {
        updater.install_when_idle(ready, restart, jobs_idle, before_installing)
    });
    // Reached only when installing failed: otherwise Files has exited.
    if let Err(e) = installed {
        tracing::warn!(error = %e, detail = ?e.detail, "the update didn't install");
        notice(app, format!("The update didn't install. {}", e.message));
    }
}

/// `--update` handed to the running Files: it checks now, and installs a newer Files once no
/// job runs (asked for by name, so it doesn't wait for a restart).
pub fn update_now(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let state = app.state::<AppState>();
        let waiting = lock(&state.update_ready).take();
        let found = match waiting {
            Some(ready) => Ok(Some(ready)),
            None if !has_update_key(&app) => Err(IpcError::new(ErrorCode::Unsupported, NOT_SET_UP)),
            None if !this_is_installed() => {
                Err(IpcError::new(ErrorCode::Unsupported, NOT_INSTALLED))
            }
            None => Updater::new(app.clone(), &state.settings.config().updates.feed).and_then(
                |updater| match updater.check_now()? {
                    Some(_) => updater.download().map(Some),
                    None => Ok(None),
                },
            ),
        };
        match found {
            Ok(Some(ready)) => {
                let version = ready.version().to_owned();
                notice(
                    &app,
                    format!("Updating to Files {version} once no job is running."),
                );
                install(&app, ready, true);
            }
            Ok(None) => {
                let version = &app.package_info().version;
                notice(&app, format!("Files {version} is the newest version."));
            }
            Err(e) => notice(&app, e.message),
        }
    });
}

/// `--update` with no Files running: checks now and installs a newer Files, printing what
/// happened; exit code 5 when the update was refused.
pub fn update_from_cli<R: Runtime>(app: &AppHandle<R>, io: &mut dyn CliIo) -> ExitCode {
    if !has_update_key(app) {
        io.err(NOT_SET_UP);
        return ExitCode::Error;
    }
    if !this_is_installed() {
        io.err(NOT_INSTALLED);
        return ExitCode::Error;
    }
    let feed = io
        .data_dir()
        .map(|dir| {
            files_settings::Settings::load(dir)
                .config()
                .updates
                .feed
                .clone()
        })
        .unwrap_or_default();
    let updater = match Updater::new(app.clone(), &feed) {
        Ok(updater) => updater,
        Err(e) => {
            io.err(&e.message);
            return ExitCode::Error;
        }
    };
    let downloaded = match updater.check_now() {
        Ok(None) => {
            io.out(&format!(
                "Files {} is the newest version.",
                app.package_info().version
            ));
            return ExitCode::Ok;
        }
        Ok(Some(_)) => updater.download(),
        Err(e) => Err(e),
    };
    match downloaded {
        Ok(ready) => {
            io.out(&format!("Installing Files {}.", ready.version()));
            // Files wasn't running, so the installer doesn't start it afterwards.
            match updater.install_when_idle(ready, false, || true, || {}) {
                Ok(()) => ExitCode::Ok,
                Err(e) => {
                    io.err(&e.message);
                    ExitCode::Error
                }
            }
        }
        Err(e) if e.message == REFUSED => {
            io.err(REFUSED);
            ExitCode::UpdateRefused
        }
        Err(e) => {
            io.err(&e.message);
            ExitCode::Error
        }
    }
}

/// How long one request to the feed may take.
const ASK_WITHIN: Duration = Duration::from_secs(30);
/// How often a waiting install looks at the jobs again.
const IDLE_POLL: Duration = Duration::from_secs(2);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// The update's own failure, in words: a bad signature is refused (exit code 5 for
/// `--update`); anything else says what went wrong.
fn update_error(e: tauri_plugin_updater::Error) -> IpcError {
    use tauri_plugin_updater::Error as E;
    let detail = e.to_string();
    let ipc = match e {
        E::Minisign(_)
        | E::Base64(_)
        | E::SignatureUtf8(_)
        | E::SignedVersionMismatch { .. }
        | E::MissingSignedVersion => IpcError::new(ErrorCode::Invalid, REFUSED),
        E::Reqwest(_) | E::Network(_) => IpcError::new(
            ErrorCode::RemoteDown,
            "Files couldn't reach GitHub to look for updates.",
        ),
        _ => IpcError::new(
            ErrorCode::Internal,
            format!("The update didn't work: {detail}"),
        ),
    };
    IpcError {
        detail: Some(detail),
        ..ipc
    }
}

/// What one scheduled round did.
pub enum Round {
    /// No check was due, so the feed wasn't asked.
    NotDue,
    /// This Files is the newest.
    Newest,
    /// A newer Files, downloaded and its signature checked.
    Ready(Box<Ready>),
    /// The check or the download didn't work (offline, or refused).
    Failed(IpcError),
}

/// One scheduled round (DESIGN D-32): nothing unless a check is due; then asks the feed,
/// and downloads a newer Files.
pub fn scheduled_round<R: Runtime>(
    updater: &Updater<R>,
    check: UpdateCheck,
    last: Option<SystemTime>,
    now: SystemTime,
) -> Round {
    if !check_due(check, last, now) {
        return Round::NotDue;
    }
    match updater.check_now() {
        Ok(None) => Round::Newest,
        Ok(Some(_)) => match updater.download() {
            Ok(ready) => Round::Ready(Box::new(ready)),
            Err(e) => Round::Failed(e),
        },
        Err(e) => Round::Failed(e),
    }
}

/// Runs `install` once `jobs_idle` says no job runs, looking again every `every`.
pub fn when_idle<T>(
    jobs_idle: impl Fn() -> bool,
    every: Duration,
    install: impl FnOnce() -> T,
) -> T {
    while !jobs_idle() {
        std::thread::sleep(every);
    }
    install()
}

/// Whether a scheduled check is due: never with `off`; otherwise a day (or a week) after
/// the last one, or at once when there was none (or the clock went back past it).
pub fn check_due(check: UpdateCheck, last: Option<SystemTime>, now: SystemTime) -> bool {
    let every = match check {
        UpdateCheck::Off => return false,
        UpdateCheck::Daily => DAY,
        UpdateCheck::Weekly => DAY * 7,
    };
    let Some(last) = last else {
        return true;
    };
    now.duration_since(last)
        .map_or(true, |since| since >= every)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod recording_tests {
    use super::*;

    #[test]
    fn an_update_waits_for_a_recording_as_for_jobs() {
        // Installing ends the helper: a running recording waits as a running job does
        // (A-1), and "Restart to update" says it waits.
        assert!(installs_now(0, false));
        assert!(!installs_now(1, false));
        assert!(!installs_now(0, true));
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use tauri::test::MockRuntime;

    use super::*;

    const INSTALLER: &[u8] = b"not really an installer";

    /// A throwaway key pair, with its public key as minisign writes it.
    fn keypair() -> (String, minisign::KeyPair) {
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let public = pair.pk.to_box().unwrap().to_string();
        (public, pair)
    }

    /// `data` signed by `pair` for `version`, as latest.json carries it; the Tauri CLI puts
    /// the version in the trusted comment the same way.
    fn sign_for(pair: &minisign::KeyPair, data: &[u8], version: &str) -> String {
        let trusted = format!("timestamp:0\tfile:files-setup.exe\tversion:{version}");
        let signature = minisign::sign(
            Some(&pair.pk),
            &pair.sk,
            Cursor::new(data),
            Some(&trusted),
            None,
        )
        .unwrap();
        BASE64.encode(signature.to_string())
    }

    fn sign(pair: &minisign::KeyPair, data: &[u8]) -> String {
        sign_for(pair, data, "99.0.0")
    }

    struct Feed {
        url: String,
        requests: Arc<AtomicUsize>,
    }

    /// A local feed: latest.json announcing `version`, and the installer it names.
    fn serve(version: &str, signature: String) -> Feed {
        serve_bytes(version, signature, INSTALLER.to_vec())
    }

    /// `serve`, with `installer` as the download.
    fn serve_bytes(version: &str, signature: String, installer: Vec<u8>) -> Feed {
        let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let base = format!("http://127.0.0.1:{port}");
        // Both platforms, as a release's latest.json lists them: the updater asks for the
        // one it was built for, and the tests also run on Arm (the nightly ARM64 job).
        let entry =
            serde_json::json!({ "url": format!("{base}/files-setup.exe"), "signature": signature });
        let latest = serde_json::json!({
            "version": version,
            "notes": "A test release.",
            "pub_date": "2026-12-28T00:00:00Z",
            "platforms": {
                "windows-x86_64": entry.clone(),
                "windows-aarch64": entry
            }
        })
        .to_string();
        let requests = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&requests);
        std::thread::spawn(move || {
            for request in server.incoming_requests() {
                counted.fetch_add(1, Ordering::SeqCst);
                let body = if request.url() == "/latest.json" {
                    latest.clone().into_bytes()
                } else {
                    installer.clone()
                };
                let _ = request.respond(tiny_http::Response::from_data(body));
            }
        });
        Feed {
            url: format!("{base}/latest.json"),
            requests,
        }
    }

    /// A mock Files with the app's own updater settings (tauri.conf.json), but whose built-in
    /// update key is `public`.
    fn app_trusting(public: &str) -> tauri::App<MockRuntime> {
        let app_config: serde_json::Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        let mut updater = app_config["plugins"]["updater"].clone();
        updater["pubkey"] = serde_json::Value::String(BASE64.encode(public));
        let mut context = tauri::test::mock_context(tauri::test::noop_assets());
        context
            .config_mut()
            .plugins
            .0
            .insert("updater".into(), updater);
        tauri::test::mock_builder()
            .plugin(tauri_plugin_updater::Builder::new().build())
            .build(context)
            .unwrap()
    }

    #[test]
    fn update_with_wrong_signature_is_refused() {
        let (trusted, _) = keypair();
        let (_, attacker) = keypair();
        let feed = serve("99.0.0", sign(&attacker, INSTALLER));
        let app = app_trusting(&trusted);
        let updater = Updater::new(app.handle().clone(), &feed.url).unwrap();
        let found = updater
            .check_now()
            .unwrap()
            .expect("the feed has a newer Files");
        assert_eq!(found.version, "99.0.0");
        let refused = updater
            .download()
            .err()
            .expect("a signature from another key is refused");
        assert_eq!(refused.message, REFUSED);
    }

    #[test]
    fn update_signed_with_the_built_in_key_downloads() {
        let (trusted, pair) = keypair();
        let feed = serve("99.0.0", sign(&pair, INSTALLER));
        let app = app_trusting(&trusted);
        let updater = Updater::new(app.handle().clone(), &feed.url).unwrap();
        assert!(updater.check_now().unwrap().is_some());
        assert_eq!(updater.download().unwrap().version(), "99.0.0");
    }

    #[test]
    fn update_signed_for_another_version_is_refused() {
        // A genuine older release passed off as a newer one: a downgrade.
        let (trusted, pair) = keypair();
        let feed = serve("99.0.0", sign_for(&pair, INSTALLER, "1.0.0"));
        let app = app_trusting(&trusted);
        let updater = Updater::new(app.handle().clone(), &feed.url).unwrap();
        assert!(updater.check_now().unwrap().is_some());
        let refused = updater
            .download()
            .err()
            .expect("a signature for another version is refused");
        assert_eq!(refused.message, REFUSED);
    }

    #[test]
    fn update_signed_without_a_version_is_refused() {
        // Every Files release is signed for its version (the CLI writes it), so a signature
        // without one, even from the right key, isn't one of them.
        let (trusted, pair) = keypair();
        let signature = minisign::sign(
            Some(&pair.pk),
            &pair.sk,
            Cursor::new(INSTALLER),
            Some("timestamp:0\tfile:files-setup.exe"),
            None,
        )
        .unwrap();
        let feed = serve("99.0.0", BASE64.encode(signature.to_string()));
        let app = app_trusting(&trusted);
        let updater = Updater::new(app.handle().clone(), &feed.url).unwrap();
        assert!(updater.check_now().unwrap().is_some());
        let refused = updater
            .download()
            .err()
            .expect("a signature that names no version is refused");
        assert_eq!(refused.message, REFUSED);
    }

    #[test]
    fn a_cut_off_download_is_refused() {
        let (trusted, pair) = keypair();
        let half = INSTALLER[..INSTALLER.len() / 2].to_vec();
        let feed = serve_bytes("99.0.0", sign(&pair, INSTALLER), half);
        let app = app_trusting(&trusted);
        let updater = Updater::new(app.handle().clone(), &feed.url).unwrap();
        assert!(updater.check_now().unwrap().is_some());
        let refused = updater
            .download()
            .err()
            .expect("half an installer is refused");
        assert_eq!(refused.message, REFUSED);
    }

    #[test]
    fn a_refused_update_is_told_and_an_offline_one_isnt() {
        let refused = IpcError::new(ErrorCode::Invalid, REFUSED);
        let offline = IpcError::new(ErrorCode::RemoteDown, "Files couldn't reach GitHub.");
        assert!(tells_the_windows(&refused));
        assert!(
            !tells_the_windows(&offline),
            "skipped quietly, tried next period"
        );
    }

    #[test]
    fn only_the_installed_copy_updates_itself() {
        let installed = Path::new(r"C:\Users\me\AppData\Local\Files");
        assert!(is_installed_copy(
            &installed.join("files.exe"),
            Some(installed)
        ));
        assert!(!is_installed_copy(
            Path::new(r"D:\Downloads\files.exe"),
            Some(installed)
        ));
        assert!(
            !is_installed_copy(&installed.join("files.exe"), None),
            "never installed"
        );
    }

    #[test]
    fn install_waits_for_running_jobs() {
        let looks = AtomicUsize::new(0);
        let installed_after = when_idle(
            || looks.fetch_add(1, Ordering::SeqCst) >= 3,
            Duration::from_millis(1),
            || looks.load(Ordering::SeqCst),
        );
        assert_eq!(installed_after, 4, "installed only once no job ran");
    }

    #[test]
    fn check_off_never_calls_the_network() {
        let (trusted, pair) = keypair();
        let feed = serve("99.0.0", sign(&pair, INSTALLER));
        let app = app_trusting(&trusted);
        let updater = Updater::new(app.handle().clone(), &feed.url).unwrap();
        let now = SystemTime::now();
        let round = scheduled_round(&updater, UpdateCheck::Off, None, now);
        assert!(matches!(round, Round::NotDue));
        assert_eq!(feed.requests.load(Ordering::SeqCst), 0, "off asks nothing");
        let round = scheduled_round(&updater, UpdateCheck::Daily, None, now);
        assert!(
            matches!(round, Round::Ready(_)),
            "a due check finds and downloads it"
        );
        assert_eq!(
            feed.requests.load(Ordering::SeqCst),
            2,
            "latest.json, then the installer"
        );
    }

    #[test]
    fn checks_come_a_day_or_a_week_apart() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let ago = |hours: u64| Some(now - Duration::from_secs(hours * 3600));
        assert!(check_due(UpdateCheck::Daily, None, now));
        assert!(!check_due(UpdateCheck::Daily, ago(23), now));
        assert!(check_due(UpdateCheck::Daily, ago(24), now));
        assert!(!check_due(UpdateCheck::Weekly, ago(24 * 6), now));
        assert!(check_due(UpdateCheck::Weekly, ago(24 * 7), now));
        assert!(!check_due(UpdateCheck::Off, None, now));
    }
}

//! Main's side of the captures (DESIGN FR-16, §7.3): the settings the resident helper
//! works by, and the capture keys' status for Settings, Captures.

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use files_capture::{
    CaptureEvent, CaptureKind, CaptureRequest, CaptureSettings, Conflict, KeysReport,
};
use files_core::{ErrorCode, IpcError};
use files_settings::Config;
use serde::{Deserialize, Serialize};
use tauri::Manager;
use tauri_specta::Event;

use crate::AppState;

/// `text` trimmed, without one pair of quotes around it (Copy as path adds them).
fn unquoted(text: &str) -> &str {
    let text = text.trim();
    text.strip_prefix('"')
        .and_then(|inner| inner.strip_suffix('"'))
        .unwrap_or(text)
        .trim()
}

/// Where captures go: `[captures] folder` when it is a full path, or Captures in the
/// Pictures folder (the Known Folder, so OneDrive's redirection is followed), or in
/// `home`'s Pictures when Windows can't say where that is. A relative folder would send
/// captures to the helper's start folder (System32 at sign-in), so it counts as none
/// (B-I5).
pub fn captures_folder(folder: &str, pictures: Option<PathBuf>, home: &Path) -> PathBuf {
    let folder = unquoted(folder);
    if Path::new(folder).is_absolute() {
        return PathBuf::from(folder);
    }
    pictures
        .unwrap_or_else(|| home.join("Pictures"))
        .join("Captures")
}

/// `captures.folder` as Settings stores it: a full path (quotes taken off), or empty for
/// Files' own; anything else is refused with why.
pub fn captures_folder_setting(text: &str) -> Result<String, IpcError> {
    let folder = unquoted(text);
    if folder.is_empty() || Path::new(folder).is_absolute() {
        return Ok(folder.to_owned());
    }
    Err(IpcError::new(
        ErrorCode::Invalid,
        r"Type a full path, such as D:\Shots.",
    ))
}

/// The capture settings the helper works by, from `config`.
pub fn capture_settings(config: &Config) -> CaptureSettings {
    let captures = &config.captures;
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    CaptureSettings {
        keys: captures.keys,
        snip: captures.snip,
        copy_recordings: captures.copy_recordings,
        gif_fps: captures.gif_fps,
        gif_offer_mb: captures.gif_offer_mb,
        max_fps: captures.max_fps,
        follow_window: captures.follow_window,
        size: captures.size.clone(),
        audio_two_tracks: captures.audio_two_tracks,
        keep_awake: captures.keep_awake,
        folder: captures_folder(&captures.folder, files_win::pictures_folder().ok(), &home),
        hdr_tonemap: captures.hdr_tonemap,
    }
}

/// Tells the helper the capture settings as they stand now, and the Captures place its
/// folder.
pub fn push_settings(state: &AppState) {
    let settings = capture_settings(&state.settings.config());
    state.panes.set_captures_folder(settings.folder.clone());
    if let Some(helper) = state
        .helper
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
    {
        helper.push_settings(settings);
    }
}

/// A capture key the helper couldn't take.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct FailedKey {
    /// "Ctrl+PrtSc".
    pub chord: String,
    /// Who holds it, when Files can tell.
    pub holder: Option<String>,
}

/// The capture keys as Settings shows them (DESIGN Part II, Capture hotkeys).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CapturesStatus {
    /// The helper answers: capture mode is running.
    pub running: bool,
    /// This Files keeps a data folder of its own, so it leaves the keys alone.
    pub own_folder: bool,
    /// `[captures] keys`.
    pub keys_on: bool,
    /// The keys held, as chords ("PrtSc").
    pub held: Vec<String>,
    pub failed: Vec<FailedKey>,
    /// Each conflict's sentence, with its fix.
    pub fixes: Vec<String>,
}

/// The status from the helper's last report and the conflicts on this PC now. A conflict
/// is shown only while it may hold a key the helper couldn't take: the hook takes PrtSc
/// from Windows' setting, so "Held: PrtSc" never stands beside "it holds PrtSc" (B-9).
/// With no report yet, nothing says which keys are held, so every conflict is shown.
pub fn status_of(
    report: Option<&KeysReport>,
    running: bool,
    own_folder: bool,
    keys_on: bool,
    conflicts: &[Conflict],
) -> CapturesStatus {
    let (held, failed) = report.map_or_else(Default::default, |report| {
        let held = report
            .held
            .iter()
            .map(|key| key.chord_text().to_owned())
            .collect();
        let failed = report
            .failed
            .iter()
            .map(|(key, holder)| FailedKey {
                chord: key.chord_text().to_owned(),
                holder: holder.clone(),
            })
            .collect();
        (held, failed)
    });
    CapturesStatus {
        running,
        own_folder,
        keys_on,
        held,
        failed,
        fixes: conflicts
            .iter()
            .filter(|conflict| {
                report.is_none_or(|report| {
                    report.failed.iter().any(|(key, _)| conflict.may_hold(*key))
                })
            })
            .map(Conflict::fix)
            .collect(),
    }
}

/// Settings, Captures: which capture keys are held, who holds the rest, and the fixes.
#[tauri::command(async)]
pub fn captures_status(state: tauri::State<'_, AppState>) -> CapturesStatus {
    let running = state
        .helper
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .is_some_and(files_capture::Supervisor::is_connected);
    let report = state
        .capture_keys
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let keys_on = state.settings.config().captures.keys;
    let own_folder = state.role != "main";
    let conflicts = if keys_on && !own_folder {
        files_capture::conflicts()
    } else {
        Vec::new()
    };
    status_of(report.as_ref(), running, own_folder, keys_on, &conflicts)
}

/// Told to the windows when a capture ends: the note to show, and the file when there is
/// one (a pane showing its folder reads it again).
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct CaptureEnded {
    pub message: String,
    pub path: Option<String>,
}

/// Told to the windows when a command made, moved or put back captures: a pane showing
/// the Captures place reads it again, since that place has no folder watch (B-12).
#[derive(Debug, Clone, Serialize, specta::Type, tauri_specta::Event)]
pub struct CapturesChanged;

/// Tells the windows the captures changed.
pub fn captures_changed(app: &tauri::AppHandle) {
    if let Err(e) = CapturesChanged.emit(app) {
        tracing::warn!(error = %e, "the windows weren't told the captures changed");
    }
}

/// What a capture the windows ask for takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum CaptureStartKind {
    Screen,
    Window,
    Region,
    /// The region `[captures] last` keeps.
    LastRegion,
    /// "Record an MP4": a region or window picked over the frozen screens.
    RecordMp4,
    /// "Record the last region again (MP4)".
    RecordLastRegionMp4,
    /// "Record a GIF": a region or window picked over the frozen screens.
    RecordGif,
    /// "Record the last region again (GIF)".
    RecordLastRegionGif,
    /// "Record 1280x720 here": `captures.size` around the pointer.
    RecordHere,
}

#[derive(Debug, Clone, Deserialize, specta::Type)]
pub struct CaptureStartRequest {
    pub kind: CaptureStartKind,
}

/// How long the helper waits before a capture the palette asked for: the palette closes
/// and the window under it paints first.
const AFTER_THE_PALETTE_MS: u32 = 150;

/// "Capture the whole screen", "the front window", "a region", "the last region again":
/// the helper takes it; how it ends comes as CaptureEnded.
#[tauri::command(async)]
pub fn capture_start(
    state: tauri::State<'_, AppState>,
    request: CaptureStartRequest,
) -> Result<(), IpcError> {
    let saved_region = || {
        let (saved, _) = files_settings::State::load(state.settings.dir());
        let screens: Vec<[i32; 4]> = files_win::monitors()
            .unwrap_or_default()
            .iter()
            .map(|m| [m.rect.left, m.rect.top, m.rect.width(), m.rect.height()])
            .collect();
        match last_region(&saved.captures, &screens)? {
            LastRegion::Capture(region) => Ok(region),
            LastRegion::OffScreen => Err(off_screen_question()),
        }
    };
    let (kind, region, size) = match request.kind {
        CaptureStartKind::Screen => (CaptureKind::Screen, None, None),
        CaptureStartKind::Window => (CaptureKind::Window, None, None),
        CaptureStartKind::Region => (CaptureKind::Region, None, None),
        CaptureStartKind::LastRegion => (CaptureKind::Region, Some(saved_region()?), None),
        CaptureStartKind::RecordMp4 => (CaptureKind::Mp4, None, None),
        CaptureStartKind::RecordLastRegionMp4 => (CaptureKind::Mp4, Some(saved_region()?), None),
        CaptureStartKind::RecordGif => (CaptureKind::Gif, None, None),
        CaptureStartKind::RecordLastRegionGif => (CaptureKind::Gif, Some(saved_region()?), None),
        CaptureStartKind::RecordHere => {
            let preset = &state.settings.config().captures.size;
            let (width, height) = files_capture::preset_size(preset).ok_or_else(|| {
                IpcError::new(
                    ErrorCode::Invalid,
                    format!("captures.size is \"{preset}\", not a size such as 1280x720."),
                )
            })?;
            (CaptureKind::Mp4, None, Some([width, height]))
        }
    };
    let helper = state.helper.lock().unwrap_or_else(PoisonError::into_inner);
    let refusal = match helper.as_ref() {
        Some(helper) => helper.start_capture(&CaptureRequest {
            kind,
            region,
            delay_ms: AFTER_THE_PALETTE_MS,
            size,
        }),
        None => Err(files_capture::CaptureRefusal::NotRunning),
    };
    refusal.map_err(|e| IpcError::new(ErrorCode::Internal, e.to_string()))
}

/// A capture ended: a region is kept as `[captures] last`, and every window hears.
pub fn capture_ended(app: &tauri::AppHandle, event: &CaptureEvent) {
    let state = app.state::<AppState>();
    let root = capture_settings(&state.settings.config()).folder;
    if let CaptureEvent::Done(done) = event
        && let Some(region) = done.region
    {
        let kept = kept_captures(region, &screens_when_taken(done));
        if let Err(e) = files_settings::save_captures(state.settings.dir(), &kept) {
            tracing::warn!(error = %e, "the last region wasn't kept");
        }
    }
    let ended = CaptureEnded {
        message: recording_note_of(
            event,
            &root,
            state.settings.config().captures.copy_recordings,
        ),
        path: match event {
            CaptureEvent::Done(done) => Some(done.path.display().to_string()),
            CaptureEvent::Failed(_) => None,
        },
    };
    if let Err(e) = ended.emit(app) {
        tracing::warn!(error = %e, "the windows weren't told a capture ended");
    }
}

/// What to do with the snip key: take it (true), give it back (false), or nothing, from
/// `captures.snip`, whether this Files keeps a data folder of its own (which never
/// touches Explorer's keys), whether Files has the S in DisabledHotkeys now, and whether
/// its record is kept: an S taken out by hand still has its record cleared (A-M13).
pub fn snip_change(wanted: bool, own_folder: bool, taken: bool, recorded: bool) -> Option<bool> {
    if own_folder {
        return None;
    }
    if wanted {
        (!taken).then_some(true)
    } else {
        (taken || recorded).then_some(false)
    }
}

/// Puts the snip key where `captures.snip` says (Task 9.3): S in DisabledHotkeys, or out
/// again; Explorer follows when it restarts.
pub fn sync_snip(state: &AppState) {
    let takeover = files_shell::Takeover::new(files_shell::RegRoot::user());
    let wanted = state.settings.config().captures.snip;
    let changed = match snip_change(
        wanted,
        state.role != "main",
        takeover.snip_key_taken(),
        takeover.snip_key_recorded(),
    ) {
        Some(true) => takeover.take_snip_key(),
        Some(false) => takeover.give_back_snip_key(),
        None => return,
    };
    if let Err(e) = changed {
        tracing::warn!(error = %e, "the snip key wasn't changed");
    }
}

/// `note_of` for every kind: a recording says "Recorded", and "and copied it" only with
/// `copies_recordings` (`captures.copy_recordings`).
pub fn recording_note_of(event: &CaptureEvent, root: &Path, copies_recordings: bool) -> String {
    let CaptureEvent::Done(done) = event else {
        return note_of(event, root);
    };
    if !done.kind.is_recording() {
        return note_of(event, root);
    }
    let (name, place) = name_and_place(done, root);
    let refused = done
        .note
        .as_deref()
        .is_some_and(|note| note.contains("It isn't on the clipboard"));
    let copied = if copies_recordings && !refused {
        ", and copied it."
    } else {
        "."
    };
    match &done.note {
        Some(note) => format!("Recorded {name}, in {place}{copied} {note}"),
        None => format!("Recorded {name}, in {place}{copied}"),
    }
}

/// The longest path Windows' video tools open.
const LONGEST_MEDIA_PATH: usize = 260;

/// Refuses a recording Windows' video tools can't reach, before anything is read or made
/// (Review Focus 1): Media Foundation takes plain paths only, so a name it would misread,
/// or a path past 260 characters (its own, or `made`'s beside it), is refused with why.
fn refuse_for_video_tools(src: &Path, made: &Path) -> Result<(), IpcError> {
    crate::commands::ops::refuse_unreachable(
        &[src.to_path_buf()],
        "Windows' video tools would open another file under that name: rename it first (F2).",
    )?;
    let length = |path: &Path| path.as_os_str().encode_wide().count();
    let why = if length(src) > LONGEST_MEDIA_PATH {
        "its path is longer than 260 characters."
    } else if length(made) > LONGEST_MEDIA_PATH {
        "the file made beside it would have a path longer than 260 characters."
    } else {
        return Ok(());
    };
    Err(IpcError::new(
        ErrorCode::Unsupported,
        format!(
            "“{}” is too deep for Windows' video tools: {why} Move it to a shorter path first.",
            name_of(src)
        ),
    ))
}

/// Names tried for a partial before a make gives up.
const PARTIAL_TRIES: u32 = 100;

/// Claims `<wanted>.files-partial` in `folder`, or `<wanted>.2.files-partial` and on when
/// another make holds it: made before anything is written, so two makes of one output at
/// once never write the same file (B-3).
fn claim_partial(folder: &Path, wanted: &str) -> std::io::Result<PathBuf> {
    for n in 1..=PARTIAL_TRIES {
        let name = if n == 1 {
            format!("{wanted}.files-partial")
        } else {
            format!("{wanted}.{n}.files-partial")
        };
        let path = folder.join(name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(_) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free name was found for the file being made",
    ))
}

/// A file made from `src` beside it, named `<stem><suffix>.<extension>` ("clip.mp4", or
/// "clip (2).mp4" when that is taken): `make` writes it under a partial of its own first,
/// and it is moved into place without ever replacing a file, so a failure leaves nothing.
fn make_beside<T>(
    src: &Path,
    suffix: &str,
    extension: &str,
    make: impl FnOnce(&Path) -> Result<T, files_media::MediaError>,
) -> Result<(PathBuf, T), IpcError> {
    let folder = src.parent().unwrap_or(Path::new(""));
    let stem = src
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let wanted = format!("{stem}{suffix}.{extension}");
    refuse_for_video_tools(src, &folder.join(format!("{wanted}.files-partial")))?;
    let partial = claim_partial(folder, &wanted).map_err(|e| {
        IpcError::new(
            ErrorCode::Internal,
            format!("{wanted} couldn't be made: {e}"),
        )
    })?;
    let failed = |e: String| {
        let _ = std::fs::remove_file(&partial);
        IpcError::new(ErrorCode::Internal, e)
    };
    let made = make(&partial).map_err(|e| failed(e.to_string()))?;
    let taken = |name: &str| folder.join(name).exists();
    let free = if taken(&wanted) {
        files_jobs::keep_both_name(&wanted, &taken)
    } else {
        wanted
    };
    let path = folder.join(free);
    files_win::move_path(&partial, &path).map_err(|e| failed(e.to_string()))?;
    Ok((path, made))
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(extension))
}

fn name_of(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `gif` as an MP4 beside it, named for it, frame for frame; with a note when the GIF is
/// damaged part way, so the MP4 has only the frames before the damage.
pub fn mp4_beside(gif: &Path) -> Result<(PathBuf, Option<String>), IpcError> {
    if !has_extension(gif, "gif") {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("{} isn't a GIF.", name_of(gif)),
        ));
    }
    let (mp4, made) = make_beside(gif, "", "mp4", |mp4| files_media::gif_to_mp4(gif, mp4))?;
    let note = made.damaged_after.map(|frame| {
        format!(
            "{} is damaged after frame {frame}, so {} has only the frames before it.",
            name_of(gif),
            name_of(&mp4)
        )
    });
    Ok((mp4, note))
}

/// What filing away did: the captures moved (one undo step), and why it stopped, when a
/// capture wouldn't move.
#[derive(Debug)]
pub struct FileAway {
    pub moved: Vec<files_jobs::Moved>,
    pub failure: Option<IpcError>,
}

/// "Rename and file away…" (Part II `captures.fileAway`): each capture renamed for
/// `name` ("<name>.png" for one; "<name> 1.png", "<name> 2.mp4" … for several, oldest
/// first, each keeping its ending) and moved into `folder`, never over a file there.
/// Within the captures' own drive, so undo puts each back under its own name; a capture
/// that fails to move puts back those already moved.
pub fn file_away(captures: &[PathBuf], name: &str, folder: &Path) -> Result<FileAway, IpcError> {
    file_away_with(captures, name, folder, &|from, to| {
        files_win::move_path(from, to)
    })
}

/// `file_away`, moving through `mover`. A capture that can't be put back stays moved:
/// the failure names it and where it is, and it is kept for one undo step (B-13).
pub fn file_away_with(
    captures: &[PathBuf],
    name: &str,
    folder: &Path,
    mover: &dyn Fn(&Path, &Path) -> std::io::Result<()>,
) -> Result<FileAway, IpcError> {
    let invalid = |message: String| IpcError::new(ErrorCode::Invalid, message);
    let name = name.trim();
    if name.is_empty() {
        return Err(invalid("Give a name.".to_owned()));
    }
    if let Some(problem) = files_core::name_problem(name) {
        return Err(invalid(problem.explain(name)));
    }
    if !folder.is_dir() {
        return Err(invalid("Choose the folder to file them in.".to_owned()));
    }
    let modified = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mut files: Vec<&PathBuf> = captures.iter().filter(|p| p.is_file()).collect();
    if files.is_empty() {
        return Err(invalid("No capture is picked.".to_owned()));
    }
    files.sort_by_key(|p| (modified(p), name_of(p)));
    if let Some(away) = files.iter().find(|p| !files_win::same_volume(p, folder)) {
        let drive = away
            .ancestors()
            .last()
            .map(|root| root.display().to_string())
            .unwrap_or_default();
        return Err(IpcError::new(
            ErrorCode::Unsupported,
            format!(
                "Filing away moves captures within their own drive: choose a folder on {drive}, or use Move (F8)."
            ),
        ));
    }
    let numbered = files.len() > 1;
    let mut moved: Vec<files_jobs::Moved> = Vec::with_capacity(files.len());
    for (n, from) in files.iter().enumerate() {
        let ending = from
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy()))
            .unwrap_or_default();
        let wanted = if numbered {
            format!("{name} {}{ending}", n + 1)
        } else {
            format!("{name}{ending}")
        };
        let taken = |candidate: &str| folder.join(candidate).exists();
        let free = if taken(&wanted) {
            files_jobs::keep_both_name(&wanted, &taken)
        } else {
            wanted
        };
        let to = folder.join(free);
        if let Err(e) = mover(from, &to) {
            let mut words = format!("“{}” couldn't be filed away: {e}.", name_of(from));
            let mut stayed: Vec<files_jobs::Moved> = moved
                .into_iter()
                .rev()
                .filter(|back| mover(&back.to, &back.from).is_err())
                .collect();
            stayed.reverse();
            match stayed.as_slice() {
                [] => {}
                [one] => words.push_str(&format!(
                    " “{}” couldn't be put back either: it is “{}” in {} now, and Undo \
                     (Ctrl+Z) can move it back.",
                    name_of(&one.from),
                    name_of(&one.to),
                    name_of(folder)
                )),
                [first @ .., last] => {
                    let names: Vec<String> = first
                        .iter()
                        .map(|m| format!("“{}”", name_of(&m.from)))
                        .collect();
                    words.push_str(&format!(
                        " {} and “{}” couldn't be put back either: they are in {} now, and \
                         Undo (Ctrl+Z) can move them back.",
                        names.join(", "),
                        name_of(&last.from),
                        name_of(folder)
                    ));
                }
            }
            return Ok(FileAway {
                moved: stayed,
                failure: Some(IpcError::new(ErrorCode::Internal, words)),
            });
        }
        moved.push(files_jobs::Moved {
            from: (*from).clone(),
            to,
        });
    }
    Ok(FileAway {
        moved,
        failure: None,
    })
}

/// "Rename and file away…": the chosen captures, renamed and moved into `folder`, as
/// one undo step; where each went.
#[tauri::command(async)]
pub fn capture_file_away(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    items: crate::commands::ops::Items,
    name: String,
    folder: String,
) -> Result<Vec<String>, IpcError> {
    if folder.trim().is_empty() {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            "Choose the folder to file them in.",
        ));
    }
    let captures = crate::commands::ops::resolve(items, &window, &state)?;
    let folder = crate::commands::ops::full_path(folder.trim())?;
    let done = file_away(&captures, &name, &folder)?;
    // What stayed moved is one undo step, even when filing away stopped part way.
    if !done.moved.is_empty() {
        crate::commands::ops::record_now(
            &state.journal,
            "move",
            files_jobs::UndoStep::Move {
                moved: done.moved.clone(),
            },
            name.trim(),
        );
    }
    captures_changed(window.app_handle());
    if let Some(failure) = done.failure {
        return Err(failure);
    }
    Ok(done
        .moved
        .into_iter()
        .map(|m| m.to.display().to_string())
        .collect())
}

/// "Choose…" in the file-away and captures-folder dialogs: Windows' folder picker over
/// `window`, starting at `start`; None when cancelled. Off the window's thread: it waits
/// for the person.
#[tauri::command(async)]
pub fn capture_choose_folder(
    window: tauri::Window,
    title: String,
    start: String,
) -> Result<Option<String>, IpcError> {
    let owner = window
        .hwnd()
        .map_err(|e| IpcError::new(ErrorCode::Internal, e.to_string()))?;
    let start = PathBuf::from(start.trim());
    let start = start.is_dir().then_some(start);
    files_win::pick_folder(owner.0 as isize, &title, start.as_deref())
        .map(|chosen| chosen.map(|p| p.display().to_string()))
        .map_err(|e| IpcError::new(ErrorCode::Internal, e.to_string()))
}

/// The captures folder Files picks when `captures.folder` is empty: Captures in your
/// Pictures folder ("Files' own: <path>" in `captures.folder`).
#[tauri::command(async)]
pub fn capture_own_folder() -> String {
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    captures_folder("", files_win::pictures_folder().ok(), &home)
        .display()
        .to_string()
}

/// A trim, as the window hears of it.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct TrimDone {
    pub path: String,
    /// Copied as stored, from a key frame.
    pub lossless: bool,
}

/// `src` from `start_ms` to `end_ms`, as "<name> (trimmed).mp4" beside it.
pub fn trim_beside(src: &Path, start_ms: u32, end_ms: u32) -> Result<TrimDone, IpcError> {
    let (path, outcome) = make_beside(src, " (trimmed)", "mp4", |dst| {
        files_media::trim(src, dst, u64::from(start_ms), u64::from(end_ms))
    })?;
    Ok(TrimDone {
        path: path.display().to_string(),
        lossless: outcome == files_media::TrimOutcome::Lossless,
    })
}

/// The largest GIF side the dialog makes.
const LARGEST_GIF_SIDE: u32 = 4096;

/// The recording at `src` as a `width` x `height` GIF at `fps`, beside it.
pub fn gif_beside(src: &Path, width: u32, height: u32, fps: u32) -> Result<PathBuf, IpcError> {
    if !(1..=LARGEST_GIF_SIDE).contains(&width) || !(1..=LARGEST_GIF_SIDE).contains(&height) {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("A GIF is at most {LARGEST_GIF_SIDE} pixels a side."),
        ));
    }
    make_beside(src, "", "gif", |gif| {
        files_media::mp4_to_gif(src, gif, width, height, fps)
    })
    .map(|(gif, _)| gif)
}

/// At most `most` of `times`, spread evenly, the first always among them.
pub fn strip_times(times: &[u64], most: usize) -> Vec<u64> {
    if times.len() <= most {
        return times.to_vec();
    }
    (0..most).map(|i| times[i * times.len() / most]).collect()
}

/// The filmstrip's most key frames: enough to aim at, few enough to read quickly.
const STRIP_FRAMES: usize = 48;
/// A filmstrip picture's width.
const STRIP_WIDTH: u32 = 160;

/// A key frame in the trim dialog's filmstrip.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FilmFrame {
    pub ts_ms: u32,
    /// A small PNG of it, as a data: URL.
    pub picture: String,
}

/// What the trim and GIF dialogs show of a recording.
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct RecordingInfo {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration_ms: u32,
    /// Every key frame's time, for the rule that a lossless trim starts on one.
    pub keyframes_ms: Vec<u32>,
    /// Pictures of some of them, when asked for.
    pub filmstrip: Vec<FilmFrame>,
}

/// The trim dialog's (with `filmstrip`) or the GIF dialog's facts of the recording at
/// `path`. Off the window's thread: it decodes.
#[tauri::command(async)]
pub fn capture_recording_info(path: String, filmstrip: bool) -> Result<RecordingInfo, IpcError> {
    use base64::Engine as _;
    let src = crate::commands::ops::full_path(&path)?;
    refuse_for_video_tools(&src, &src)?;
    let failed = |e: files_media::MediaError| IpcError::new(ErrorCode::Internal, e.to_string());
    let index = files_media::read_index(&src).map_err(failed)?;
    let keys: Vec<u64> = files_media::keyframes(&src)
        .map_err(failed)?
        .iter()
        .map(|k| k.ts_ms)
        .collect();
    let reader = files_win::MediaReader::open(&src, false)
        .map_err(|e| IpcError::new(ErrorCode::Internal, e.to_string()))?;
    let shown = if filmstrip {
        let times = strip_times(&keys, STRIP_FRAMES);
        let pictures = files_media::filmstrip(&src, &times, STRIP_WIDTH).map_err(failed)?;
        times
            .iter()
            .zip(pictures)
            .map(|(ts, png)| FilmFrame {
                ts_ms: u32::try_from(*ts).unwrap_or(u32::MAX),
                picture: format!(
                    "data:image/png;base64,{}",
                    base64::engine::general_purpose::STANDARD.encode(png)
                ),
            })
            .collect()
    } else {
        Vec::new()
    };
    let ms = |t: u64| u32::try_from(t).unwrap_or(u32::MAX);
    Ok(RecordingInfo {
        name: name_of(&src),
        width: reader.width,
        height: reader.height,
        fps: reader.fps,
        duration_ms: ms(index.duration_ms),
        keyframes_ms: keys.into_iter().map(ms).collect(),
        filmstrip: shown,
    })
}

/// "Trim the recording…": the recording at `path` from `start_ms` to `end_ms`, beside
/// it. Off the window's thread: it copies or encodes.
#[tauri::command(async)]
pub fn capture_trim(
    app: tauri::AppHandle,
    path: String,
    start_ms: u32,
    end_ms: u32,
) -> Result<TrimDone, IpcError> {
    let src = crate::commands::ops::full_path(&path)?;
    let trimmed = trim_beside(&src, start_ms, end_ms);
    captures_changed(&app);
    trimmed
}

/// "Make a GIF of the recording…": the GIF beside it. Off the window's thread: it
/// decodes and encodes.
#[tauri::command(async)]
pub fn capture_make_gif(
    app: tauri::AppHandle,
    path: String,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<String, IpcError> {
    let src = crate::commands::ops::full_path(&path)?;
    let made = gif_beside(&src, width, height, fps).map(|gif| gif.display().to_string());
    captures_changed(&app);
    made
}

/// "As MP4 instead": the GIF becomes an MP4 beside it, then goes to the bin through
/// `recycle`; the MP4, and where the GIF went. A GIF damaged part way stays: the MP4
/// lacks what came after the damage.
pub fn swap_for_mp4(
    gif: &Path,
    recycle: &dyn Fn(&Path) -> std::io::Result<files_win::Recycled>,
) -> Result<(PathBuf, files_win::Recycled), IpcError> {
    let (mp4, damage) = mp4_beside(gif)?;
    let stayed = |why: String| {
        IpcError::new(
            ErrorCode::Internal,
            format!("{} was made, but the GIF stayed: {why}", name_of(&mp4)),
        )
    };
    if let Some(damage) = damage {
        return Err(stayed(damage));
    }
    let went = recycle(gif).map_err(|e| stayed(e.to_string()))?;
    Ok((mp4, went))
}

/// What "As MP4 instead" says it did: the MP4 made, and what became of the GIF (B-I6).
pub fn as_mp4_note(mp4: &Path, went: &files_win::Recycled) -> String {
    let made = name_of(mp4);
    match went {
        files_win::Recycled::Bin(_) => {
            format!("Made {made}, and put the GIF in the Recycle Bin.")
        }
        files_win::Recycled::Kept => {
            format!("Made {made}, and kept the GIF: the Recycle Bin couldn't take it.")
        }
        files_win::Recycled::Deleted => {
            format!("Made {made}; the Recycle Bin couldn't take the GIF, so it was deleted.")
        }
    }
}

/// Sends `path` to the Recycle Bin from any thread: Tauri runs a command on a worker
/// thread with no COM apartment, which the shell's file operation needs (B-I6).
pub fn recycle_anywhere(path: &Path) -> std::io::Result<files_win::Recycled> {
    let _apartment = files_win::ComApartment::enter();
    files_win::recycle(path)
}

/// An MP4 made of a GIF, and what its note adds: a GIF damaged part way.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct MadeMp4 {
    pub path: String,
    pub note: Option<String>,
}

/// "Make an MP4 of the GIF": each chosen GIF as an MP4 beside it, the GIFs kept; the
/// MP4s made. Off the window's thread: it encodes.
#[tauri::command(async)]
pub fn capture_gif_to_mp4(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    items: crate::commands::ops::Items,
) -> Result<Vec<MadeMp4>, IpcError> {
    let gifs: Vec<PathBuf> = crate::commands::ops::resolve(items, &window, &state)?
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")))
        .collect();
    if gifs.is_empty() {
        return Err(IpcError::new(ErrorCode::Invalid, "No GIF is picked."));
    }
    let made = gifs
        .iter()
        .map(|gif| {
            mp4_beside(gif).map(|(mp4, note)| MadeMp4 {
                path: mp4.display().to_string(),
                note,
            })
        })
        .collect();
    captures_changed(window.app_handle());
    made
}

/// What "As MP4 instead" made, and the note that says what became of the GIF.
#[derive(Debug, Clone, Serialize, specta::Type)]
pub struct AsMp4Done {
    pub path: String,
    pub message: String,
}

/// "As MP4 instead": the GIF just recorded (its full path, from CaptureEnded) becomes an
/// MP4 beside it, and the GIF goes to the Recycle Bin.
#[tauri::command(async)]
pub fn capture_as_mp4_instead(app: tauri::AppHandle, path: String) -> Result<AsMp4Done, IpcError> {
    let gif = crate::commands::ops::full_path(&path)?;
    let swapped = swap_for_mp4(&gif, &recycle_anywhere);
    captures_changed(&app);
    let (mp4, went) = swapped?;
    Ok(AsMp4Done {
        message: as_mp4_note(&mp4, &went),
        path: mp4.display().to_string(),
    })
}

/// A capture's file name, and its folder relative to the captures folder `root` when
/// it is inside it.
fn name_and_place(done: &files_capture::CaptureDone, root: &Path) -> (String, String) {
    let name = done
        .path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let folder = done.path.parent().unwrap_or(Path::new(""));
    let place = match (folder.strip_prefix(root), root.file_name()) {
        (Ok(inside), Some(root_name)) => Path::new(root_name).join(inside).display().to_string(),
        _ => folder.display().to_string(),
    };
    (name, place)
}

/// The monitors when `done` was taken, as the helper saw them then (13A fix X25: main
/// may hear of a capture long after, Files having been closed); a helper that didn't
/// send them gives way to the monitors now.
fn screens_when_taken(done: &files_capture::CaptureDone) -> Vec<[i32; 4]> {
    if !done.screens.is_empty() {
        return done.screens.clone();
    }
    files_win::monitors()
        .unwrap_or_default()
        .iter()
        .map(|m| [m.rect.left, m.rect.top, m.rect.width(), m.rect.height()])
        .collect()
}

/// What state.toml keeps of a region taken on `screens` (the monitors when it was taken).
pub fn kept_captures(region: [i32; 4], screens: &[[i32; 4]]) -> files_settings::CapturesState {
    files_settings::CapturesState {
        last: region.to_vec(),
        last_layout: files_capture::layout_key(screens),
        under: files_capture::monitors_under(region, screens),
    }
}

/// The region "Capture the last region again" takes: state.toml's `[captures] last`,
/// clipped to the `screens` there are now (`[x, y, width, height]` each). A hand-edited
/// or stale one can't ask for a huge picture, nor record nothing off every screen (B-2).
pub fn last_region(
    captures: &files_settings::CapturesState,
    screens: &[[i32; 4]],
) -> Result<LastRegion, IpcError> {
    let region = match captures.last.as_slice() {
        &[x, y, width, height] if width > 0 && height > 0 => [x, y, width, height],
        _ => {
            return Err(IpcError::new(
                ErrorCode::Invalid,
                "No region was captured yet. Capture a region first (Ctrl+PrtSc).",
            ));
        }
    };
    // The monitors changed since it was grabbed (B-35): it is taken at once only while
    // every monitor it lay on is still there as it was, so it shows what it showed then;
    // one unplugged or moved asks, even when the region now lands on another (13A fix
    // X25). A state.toml from before the monitors under it were kept asks too.
    let is_same_layout = captures.last_layout.is_empty()
        || captures.last_layout == files_capture::layout_key(screens);
    let are_its_screens_there =
        !captures.under.is_empty() && captures.under.iter().all(|m| screens.contains(m));
    if !is_same_layout && !are_its_screens_there {
        return Ok(LastRegion::OffScreen);
    }
    files_capture::region_on_screen(region, screens)
        .map(LastRegion::Capture)
        .ok_or_else(|| {
            IpcError::new(
                ErrorCode::Invalid,
                "The last region is on no screen now. Capture a region first (Ctrl+PrtSc).",
            )
        })
}

/// What "Capture the last region again" does now (B-35).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LastRegion {
    /// The region, clipped to the screens there are.
    Capture([i32; 4]),
    /// The monitors changed and the region isn't wholly on one: the page asks.
    OffScreen,
}

/// The question capture_start answers with for `LastRegion::OffScreen`.
pub fn off_screen_question() -> IpcError {
    IpcError::new(
        ErrorCode::NeedsAnswer,
        "That region is off-screen now. Pick a new one?",
    )
}

/// The note a finished capture shows: where it went, relative to the captures folder
/// `root` when it is inside it, with anything the helper added; or why it failed.
pub fn note_of(event: &CaptureEvent, root: &Path) -> String {
    let done = match event {
        CaptureEvent::Done(done) => done,
        CaptureEvent::Failed(reason) => return format!("The capture failed: {reason}"),
    };
    let (name, place) = name_and_place(done, root);
    match &done.note {
        None => format!("Captured {name}, in {place}, and copied it."),
        Some(note) => format!("Captured {name}, in {place}. {note}"),
    }
}

#[cfg(test)]
mod tests {
    use files_capture::{CaptureDone, CaptureKey, CaptureKind};

    use super::*;

    #[test]
    fn the_helper_is_told_whether_hdr_screens_are_tone_mapped() {
        // 13A fix X32: the helper takes the captures, so the switch goes to it.
        let mut config = Config::default();
        assert!(capture_settings(&config).hdr_tonemap);
        config.captures.hdr_tonemap = false;
        assert!(!capture_settings(&config).hdr_tonemap);
    }

    #[test]
    fn only_the_everyday_files_moves_the_snip_key() {
        // (wanted, data folder of its own, S taken now, Files' record kept) -> take (true)
        // or give back (false).
        assert_eq!(snip_change(true, false, false, false), Some(true));
        assert_eq!(snip_change(true, false, true, true), None, "taken already");
        assert_eq!(snip_change(false, false, true, true), Some(false));
        assert_eq!(snip_change(false, false, false, false), None);
        // An S taken out by hand still has its record cleared (A-M13).
        assert_eq!(snip_change(false, false, false, true), Some(false));
        // A copy with a data folder of its own never touches Explorer's keys.
        assert_eq!(snip_change(true, true, false, false), None);
        assert_eq!(snip_change(false, true, true, true), None);
    }

    /// Two screens: the main one, and one to its left a little lower.
    const SCREENS: [[i32; 4]; 2] = [[0, 0, 2560, 1440], [-1920, 200, 1920, 1080]];

    fn kept_on(region: [i32; 4], screens: &[[i32; 4]]) -> files_settings::CapturesState {
        kept_captures(region, screens)
    }

    #[test]
    fn a_region_on_screens_still_there_is_taken_however_others_changed() {
        // 13A fix X25 (review B-M3): across both screens, then a third plugged in: the
        // screens under it are as they were, so it is taken at once.
        let kept = kept_on([-320, 300, 640, 480], &SCREENS);
        assert_eq!(kept.under, vec![SCREENS[0], SCREENS[1]]);
        let three = [SCREENS[0], SCREENS[1], [2560, 0, 1920, 1080]];
        assert_eq!(
            last_region(&kept, &three).unwrap(),
            LastRegion::Capture([-320, 300, 640, 480])
        );
    }

    #[test]
    fn a_region_whose_screen_moved_or_went_asks_even_if_it_lands_on_another() {
        // 13A fix X25: the left screen unplugged and another put where it was, a little
        // higher: the region lies wholly on the new one, which isn't what it showed.
        let kept = kept_on([-1920, 240, 640, 480], &SCREENS);
        let moved = [SCREENS[0], [-1920, 0, 1920, 1080]];
        assert_eq!(last_region(&kept, &moved).unwrap(), LastRegion::OffScreen);
        // A state.toml from before the screens under it were kept asks too.
        let old = files_settings::CapturesState {
            under: Vec::new(),
            ..kept
        };
        assert_eq!(last_region(&old, &moved).unwrap(), LastRegion::OffScreen);
    }

    #[test]
    fn same_layout_captures_directly() {
        let kept = kept_on([-1920, 240, 640, 480], &SCREENS);
        assert_eq!(
            last_region(&kept, &SCREENS).unwrap(),
            LastRegion::Capture([-1920, 240, 640, 480])
        );
        // The screens listed in another order are the same layout.
        let swapped = [SCREENS[1], SCREENS[0]];
        assert_eq!(
            last_region(&kept, &swapped).unwrap(),
            LastRegion::Capture([-1920, 240, 640, 480])
        );
    }

    #[test]
    fn changed_layout_asks() {
        // The left screen unplugged: its region is off-screen now (B-35).
        let main_only = [SCREENS[0]];
        let kept = kept_on([-1920, 240, 640, 480], &SCREENS);
        assert_eq!(
            last_region(&kept, &main_only).unwrap(),
            LastRegion::OffScreen
        );
        // Half on the screen that's left isn't fully on a monitor either.
        let straddling = kept_on([-320, 100, 640, 480], &SCREENS);
        assert_eq!(
            last_region(&straddling, &main_only).unwrap(),
            LastRegion::OffScreen
        );
        // Wholly on a screen that's still there: captured, layout changed or not.
        let on_main = kept_on([100, 100, 640, 480], &SCREENS);
        assert_eq!(
            last_region(&on_main, &main_only).unwrap(),
            LastRegion::Capture([100, 100, 640, 480])
        );
        // What capture_start says then, for the page to ask.
        let asked = off_screen_question();
        assert_eq!(asked.code, ErrorCode::NeedsAnswer);
        assert_eq!(
            asked.message,
            "That region is off-screen now. Pick a new one?"
        );
    }

    #[test]
    fn the_last_region_comes_from_state_toml() {
        let kept = files_settings::CapturesState {
            last: vec![-1920, 240, 640, 480],
            last_layout: String::new(),
            under: Vec::new(),
        };
        assert_eq!(
            last_region(&kept, &SCREENS).unwrap(),
            LastRegion::Capture([-1920, 240, 640, 480])
        );
        let none = last_region(&files_settings::CapturesState::default(), &SCREENS).unwrap_err();
        assert_eq!(
            none.message,
            "No region was captured yet. Capture a region first (Ctrl+PrtSc)."
        );
        // A hand-edited value that isn't four numbers with a size is as good as none.
        for bad in [vec![1, 2, 3], vec![0, 0, 0, 480], vec![0, 0, 640, -1]] {
            let bad = files_settings::CapturesState {
                last: bad,
                last_layout: String::new(),
                under: Vec::new(),
            };
            assert!(last_region(&bad, &SCREENS).is_err(), "{:?}", bad.last);
        }
    }

    #[test]
    fn the_last_region_is_clipped_to_the_screens_and_refused_off_them() {
        // A hand-edited or stale [captures] last can't ask for an 83 GB picture (B-2) nor
        // record nothing behind an off-screen bar (A-M6).
        let huge = files_settings::CapturesState {
            last: vec![0, 0, 192_000, 108_000],
            last_layout: files_capture::layout_key(&SCREENS),
            under: vec![SCREENS[0]],
        };
        assert_eq!(
            last_region(&huge, &SCREENS).unwrap(),
            LastRegion::Capture([0, 0, 2560, 1440])
        );
        let gone = files_settings::CapturesState {
            last: vec![5_000, 5_000, 640, 480],
            last_layout: files_capture::layout_key(&SCREENS),
            under: vec![SCREENS[0]],
        };
        assert_eq!(
            last_region(&gone, &SCREENS).unwrap_err().message,
            "The last region is on no screen now. Capture a region first (Ctrl+PrtSc)."
        );
    }

    #[test]
    fn a_captures_folder_that_isnt_a_full_path_falls_back_to_files_own() {
        // A relative folder would send captures to the helper's start folder (System32 at
        // sign-in); Copy as path's quotes would fail every capture (B-I5).
        let home = Path::new(r"C:\Users\me");
        let pictures = || Some(PathBuf::from(r"C:\Users\me\Pictures"));
        for typed in ["Shots", r"D:Shots", r"\Shots", r#""Shots""#] {
            assert_eq!(
                captures_folder(typed, pictures(), home),
                PathBuf::from(r"C:\Users\me\Pictures\Captures"),
                "{typed}"
            );
        }
        assert_eq!(
            captures_folder(r#""D:\Shots""#, pictures(), home),
            PathBuf::from(r"D:\Shots")
        );
        assert_eq!(
            captures_folder(r"\\server\share\Shots", pictures(), home),
            PathBuf::from(r"\\server\share\Shots")
        );
    }

    #[test]
    fn the_captures_folder_setting_takes_only_a_full_path() {
        assert_eq!(
            captures_folder_setting(r#" "D:\Shots" "#).unwrap(),
            r"D:\Shots"
        );
        assert_eq!(captures_folder_setting("  ").unwrap(), "", "Files' own");
        assert_eq!(
            captures_folder_setting(r"\\server\share\Shots").unwrap(),
            r"\\server\share\Shots"
        );
        for relative in ["Shots", r"D:Shots", r"\Shots"] {
            assert_eq!(
                captures_folder_setting(relative).unwrap_err().message,
                r"Type a full path, such as D:\Shots.",
                "{relative}"
            );
        }
    }

    #[test]
    fn two_makes_of_one_output_write_partials_of_their_own() {
        // "Make a GIF of the recording…" started twice: each make writes its own partial,
        // so neither spoils the other (B-3).
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("clip.mp4");
        std::fs::write(&src, b"recording").unwrap();
        let write = |path: &Path, text: &[u8]| {
            std::fs::write(path, text).map_err(|e| files_media::MediaError::Failed(e.to_string()))
        };
        let outer_partial = std::cell::RefCell::new(PathBuf::new());
        let inner_partial = std::cell::RefCell::new(PathBuf::new());
        let (outer, ()) = make_beside(&src, "", "gif", |partial| {
            *outer_partial.borrow_mut() = partial.to_path_buf();
            let (inner, ()) = make_beside(&src, "", "gif", |partial| {
                *inner_partial.borrow_mut() = partial.to_path_buf();
                write(partial, b"inner")
            })
            .unwrap();
            assert_eq!(inner, dir.path().join("clip.gif"));
            write(partial, b"outer")
        })
        .unwrap();
        assert_ne!(
            *outer_partial.borrow(),
            *inner_partial.borrow(),
            "each make wrote a partial of its own"
        );
        assert_eq!(outer, dir.path().join("clip (2).gif"));
        assert_eq!(std::fs::read(&outer).unwrap(), b"outer");
        assert_eq!(
            std::fs::read(dir.path().join("clip.gif")).unwrap(),
            b"inner"
        );
    }

    #[test]
    fn a_recording_the_video_tools_cant_open_is_refused_up_front() {
        // Media Foundation takes plain paths: a name it would misread, or a path past 260
        // characters, is refused with the reason before anything is read or made (Review
        // Focus 1).
        let dotted = trim_beside(Path::new(r"C:\Captures\clip.mp4."), 0, 1_000).unwrap_err();
        assert_eq!(
            dotted.message,
            "“clip.mp4.” ends with a dot or a space, which Windows doesn't allow. Windows' video tools would open another file under that name: rename it first (F2)."
        );
        let deep = PathBuf::from(format!(r"C:\{}\clip.mp4", "a".repeat(250)));
        assert_eq!(
            gif_beside(&deep, 80, 60, 5).unwrap_err().message,
            "“clip.mp4” is too deep for Windows' video tools: its path is longer than 260 characters. Move it to a shorter path first."
        );
    }

    #[test]
    fn a_failed_put_back_names_what_stayed_moved_and_keeps_its_undo() {
        // The second capture won't move, and the first can't go back (its old place was
        // taken meanwhile): the error names it, and an undo step keeps it (B-13).
        let dir = tempfile::tempdir().unwrap();
        let month = dir.path().join("2026-12");
        std::fs::create_dir(&month).unwrap();
        let (first, second) = (month.join("a.png"), month.join("b.png"));
        std::fs::write(&first, b"a").unwrap();
        std::fs::write(&second, b"b").unwrap();
        let away = dir.path().join("Away");
        std::fs::create_dir(&away).unwrap();
        let calls = std::cell::Cell::new(0);
        let mover = |from: &Path, to: &Path| -> std::io::Result<()> {
            calls.set(calls.get() + 1);
            match calls.get() {
                1 => files_win::move_path(from, to),
                2 => Err(std::io::Error::other("held by another program")),
                _ => Err(std::io::Error::other("its old place is taken")),
            }
        };
        let done = file_away_with(&[first.clone(), second.clone()], "Trip", &away, &mover).unwrap();
        assert_eq!(
            done.moved,
            [files_jobs::Moved {
                from: first.clone(),
                to: away.join("Trip 1.png")
            }]
        );
        assert_eq!(
            done.failure.unwrap().message,
            "“b.png” couldn't be filed away: held by another program. “a.png” couldn't be put back either: it is “Trip 1.png” in Away now, and Undo (Ctrl+Z) can move it back."
        );
        assert!(away.join("Trip 1.png").exists() && second.exists());
    }

    #[test]
    fn as_mp4_instead_says_what_became_of_the_gif() {
        if !files_win::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let kept = gif_in(dir.path(), "kept.gif", 2);
        let (mp4, went) = swap_for_mp4(&kept, &|_| Ok(files_win::Recycled::Kept)).unwrap();
        assert_eq!(
            as_mp4_note(&mp4, &went),
            "Made kept.mp4, and kept the GIF: the Recycle Bin couldn't take it."
        );
        assert!(kept.exists());
        assert_eq!(
            as_mp4_note(&mp4, &files_win::Recycled::Deleted),
            "Made kept.mp4; the Recycle Bin couldn't take the GIF, so it was deleted."
        );
    }

    #[test]
    fn the_bin_takes_a_gif_from_a_thread_without_an_apartment() {
        // Tauri runs the command on a worker thread that has no COM apartment, which the
        // shell's file operation needs (B-I6).
        let dir = tempfile::tempdir().unwrap();
        let gif = dir.path().join("binned.gif");
        std::fs::write(&gif, b"GIF89a").unwrap();
        let sent = gif.clone();
        let landed = std::thread::spawn(move || recycle_anywhere(&sent))
            .join()
            .unwrap()
            .unwrap();
        let files_win::Recycled::Bin(item) = landed else {
            panic!("not in the bin: {landed:?}");
        };
        assert!(!gif.exists());
        // Take back only what this test put in the bin: the $R file and its $I record.
        let name = item
            .in_bin
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let record = item.in_bin.with_file_name(name.replacen("$R", "$I", 1));
        std::fs::remove_file(&item.in_bin).unwrap();
        std::fs::remove_file(record).unwrap();
    }

    #[test]
    fn a_capture_note_says_where_it_went() {
        let root = Path::new(r"C:\Users\me\Pictures\Captures");
        let done = |path: &str, note: Option<&str>| {
            CaptureEvent::Done(CaptureDone {
                path: PathBuf::from(path),
                kind: CaptureKind::Screen,
                bytes: 1,
                region: None,
                screens: Vec::new(),
                note: note.map(str::to_owned),
            })
        };
        assert_eq!(
            note_of(
                &done(
                    r"C:\Users\me\Pictures\Captures\2026-12\2026-12-30 10-00-00.png",
                    None
                ),
                root
            ),
            r"Captured 2026-12-30 10-00-00.png, in Captures\2026-12, and copied it."
        );
        assert_eq!(
            note_of(
                &done(
                    r"D:\Shots\2026-12\a.png",
                    Some("It isn't on the clipboard: busy")
                ),
                root
            ),
            r"Captured a.png, in D:\Shots\2026-12. It isn't on the clipboard: busy"
        );
        assert_eq!(
            note_of(
                &CaptureEvent::Failed("Windows gave no picture of it in time.".into()),
                root
            ),
            "The capture failed: Windows gave no picture of it in time."
        );
        // A recording says recorded, and is copied only when copy_recordings says so (the
        // helper adds its note when the clipboard refused).
        let recorded = |copy: bool, note: Option<&str>| {
            let event = CaptureEvent::Done(CaptureDone {
                path: PathBuf::from(r"C:\Users\me\Pictures\Captures\2026-12\clip.mp4"),
                kind: CaptureKind::Mp4,
                bytes: 1,
                region: None,
                screens: Vec::new(),
                note: note.map(str::to_owned),
            });
            recording_note_of(&event, root, copy)
        };
        assert_eq!(
            recorded(true, None),
            r"Recorded clip.mp4, in Captures\2026-12, and copied it."
        );
        assert_eq!(
            recorded(false, None),
            r"Recorded clip.mp4, in Captures\2026-12."
        );
        assert_eq!(
            recorded(
                false,
                Some("The window closed, so the recording ended there.")
            ),
            r"Recorded clip.mp4, in Captures\2026-12. The window closed, so the recording ended there."
        );
        let gif = CaptureEvent::Done(CaptureDone {
            path: PathBuf::from(r"C:\Users\me\Pictures\Captures\2026-12\clip.gif"),
            kind: CaptureKind::Gif,
            bytes: 9 * 1024 * 1024,
            region: None,
            screens: Vec::new(),
            note: Some("It is 9.0 MB; \"As MP4 instead\" swaps it for a smaller MP4.".into()),
        });
        assert_eq!(
            recording_note_of(&gif, root, true),
            r#"Recorded clip.gif, in Captures\2026-12, and copied it. It is 9.0 MB; "As MP4 instead" swaps it for a smaller MP4."#
        );
    }

    /// A GIF of `frames` different frames in `folder`.
    fn gif_in(folder: &Path, name: &str, frames: u8) -> PathBuf {
        let path = folder.join(name);
        let mut gif = files_media::GifWriter::new(&path, 64, 48, 10).unwrap();
        for n in 0..frames {
            let pixels: Vec<u8> = (0..64 * 48)
                .flat_map(|i| [n.wrapping_mul(30), (i % 200) as u8, 90, 255])
                .collect();
            gif.push(&pixels).unwrap();
        }
        gif.finish().unwrap();
        path
    }

    #[test]
    fn a_gif_becomes_an_mp4_beside_it_at_a_free_name() {
        if !files_win::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let gif = gif_in(dir.path(), "clip.gif", 6);
        std::fs::write(dir.path().join("clip.mp4"), b"someone else's").unwrap();
        let (mp4, note) = mp4_beside(&gif).unwrap();
        assert_eq!(mp4, dir.path().join("clip (2).mp4"));
        assert_eq!(note, None, "nothing damaged");
        assert_eq!(files_win::media_info(&mp4).unwrap().frames, 6);
        assert_eq!(
            std::fs::read(dir.path().join("clip.mp4")).unwrap(),
            b"someone else's",
            "never over a file already there"
        );
        assert!(gif.exists(), "Make an MP4 of the GIF keeps the GIF");
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            !names.iter().any(|n| n.ends_with(".files-partial")),
            "{names:?}"
        );
        // Not a GIF: refused, nothing made.
        let not_gif = mp4_beside(&dir.path().join("clip.mp4")).unwrap_err();
        assert_eq!(not_gif.message, "clip.mp4 isn't a GIF.");
    }

    /// A 320 x 240 recording `name` of `seconds` at 10 frames a second in `folder`.
    fn recording_in(folder: &Path, name: &str, seconds: u32) -> PathBuf {
        let path = folder.join(name);
        let video = files_win::VideoFormat {
            width: 320,
            height: 240,
            fps: 10,
            bitrate: 500_000,
        };
        let mut sink = files_win::Mp4Sink::create(&path, video, &[], None).unwrap();
        for n in 0..seconds * 10 {
            let shade = (n * 20 % 200) as u8;
            let pixels: Vec<u8> = (0..320 * 240)
                .flat_map(|_| [shade, 128, 200 - shade, 255])
                .collect();
            sink.push_bgra(&pixels, i64::from(n) * 1_000_000).unwrap();
        }
        sink.finish().unwrap();
        path
    }

    #[test]
    fn a_trim_goes_beside_its_recording_at_a_free_name() {
        if !files_win::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let src = recording_in(dir.path(), "clip.mp4", 4);
        let first = trim_beside(&src, 1_000, 3_000).unwrap();
        assert_eq!(
            first.path,
            dir.path().join("clip (trimmed).mp4").display().to_string()
        );
        assert!(first.lossless, "1 s is a key frame");
        let second = trim_beside(&src, 1_500, 3_000).unwrap();
        assert_eq!(
            second.path,
            dir.path()
                .join("clip (trimmed) (2).mp4")
                .display()
                .to_string()
        );
        assert!(!second.lossless);
        let refused = trim_beside(&src, 3_000, 1_000).unwrap_err();
        assert_eq!(
            refused.message,
            "Start must be before the end, at least 0.1 s apart, within 0:04.0"
        );
        let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().collect();
        assert_eq!(left.len(), 3, "the recording and its two trims: {left:?}");
    }

    #[test]
    fn a_gif_of_a_recording_goes_beside_it() {
        if !files_win::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let src = recording_in(dir.path(), "clip.mp4", 2);
        let gif = gif_beside(&src, 80, 60, 5).unwrap();
        assert_eq!(gif, dir.path().join("clip.gif"));
        assert_eq!(&std::fs::read(&gif).unwrap()[..6], b"GIF89a");
        let too_big = gif_beside(&src, 9_000, 60, 5).unwrap_err();
        assert_eq!(too_big.message, "A GIF is at most 4096 pixels a side.");
    }

    #[test]
    fn file_away_renames_and_moves_as_one_undo_step() {
        let dir = tempfile::tempdir().unwrap();
        let month = dir.path().join("Captures").join("2026-12");
        std::fs::create_dir_all(&month).unwrap();
        let older = month.join("2026-12-30 10-00-00.png");
        let newer = month.join("2026-12-30 10-05-00.mp4");
        std::fs::write(&older, b"older").unwrap();
        std::fs::write(&newer, b"newer").unwrap();
        let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(300);
        std::fs::File::options()
            .write(true)
            .open(&older)
            .unwrap()
            .set_modified(earlier)
            .unwrap();
        let holiday = dir.path().join("Holiday");
        std::fs::create_dir(&holiday).unwrap();
        std::fs::write(holiday.join("Beach 1.png"), b"already there").unwrap();
        // Chosen newest first, as the Captures place lists them; numbered oldest first,
        // each keeping its own ending, and never over a file already there.
        let moved = file_away(&[newer.clone(), older.clone()], " Beach ", &holiday)
            .unwrap()
            .moved;
        assert_eq!(
            moved.iter().map(|m| m.to.clone()).collect::<Vec<_>>(),
            [holiday.join("Beach 1 (2).png"), holiday.join("Beach 2.mp4")]
        );
        assert_eq!(
            std::fs::read(holiday.join("Beach 1.png")).unwrap(),
            b"already there"
        );
        assert!(!older.exists() && !newer.exists());
        // One undo step puts both back where they were, under their own names.
        let journal = files_jobs::Journal::in_memory().unwrap();
        crate::commands::ops::record_now(
            &journal,
            "move",
            files_jobs::UndoStep::Move {
                moved: moved.clone(),
            },
            "Beach",
        );
        let (_, step) = journal.newest_undoable().unwrap().unwrap();
        assert_eq!(files_jobs::undo(&step).unwrap(), files_jobs::UndoPlan::Done);
        assert_eq!(std::fs::read(&older).unwrap(), b"older");
        assert_eq!(std::fs::read(&newer).unwrap(), b"newer");
        // One capture takes the name alone.
        let one = file_away(std::slice::from_ref(&older), "Sunset", &holiday)
            .unwrap()
            .moved;
        assert_eq!(one[0].to, holiday.join("Sunset.png"));
        // The dialog's own words for what is missing.
        let refused = |name: &str, folder: &Path| {
            file_away(std::slice::from_ref(&newer), name, folder)
                .unwrap_err()
                .message
        };
        assert_eq!(refused("  ", &holiday), "Give a name.");
        assert_eq!(
            refused("Beach", &dir.path().join("nowhere")),
            "Choose the folder to file them in."
        );
        assert_eq!(
            refused("a:b", &holiday),
            files_core::NameProblem::ForbiddenCharacter(':').explain("a:b")
        );
    }

    #[test]
    fn the_filmstrip_shows_at_most_48_key_frames() {
        let few = [0, 1_000, 2_000];
        assert_eq!(strip_times(&few, 48), few);
        let many: Vec<u64> = (0..100).map(|n| n * 1_000).collect();
        let picked = strip_times(&many, 48);
        assert_eq!(picked.len(), 48);
        assert_eq!(picked[0], 0, "the start is always there");
        assert!(picked.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn as_mp4_instead_bins_the_gif_once_the_mp4_is_made() {
        if !files_win::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let gif = gif_in(dir.path(), "big.gif", 3);
        let binned = std::cell::RefCell::new(Vec::new());
        let (mp4, _) = swap_for_mp4(&gif, &|path| {
            binned.borrow_mut().push(path.to_path_buf());
            Ok(files_win::Recycled::Deleted)
        })
        .unwrap();
        assert_eq!(mp4, dir.path().join("big.mp4"));
        assert_eq!(*binned.borrow(), std::slice::from_ref(&gif));
        // The bin refusing keeps both, and says so.
        let other = gif_in(dir.path(), "other.gif", 2);
        let refused =
            swap_for_mp4(&other, &|_| Err(std::io::Error::other("bin is off"))).unwrap_err();
        assert_eq!(
            refused.message,
            "other.mp4 was made, but the GIF stayed: bin is off"
        );
        assert!(other.exists() && dir.path().join("other.mp4").exists());
    }

    #[test]
    fn captures_go_to_pictures_unless_a_folder_is_set() {
        let home = Path::new(r"C:\Users\me");
        let onedrive = PathBuf::from(r"C:\Users\me\OneDrive\Pictures");
        assert_eq!(
            captures_folder("", Some(onedrive), home),
            PathBuf::from(r"C:\Users\me\OneDrive\Pictures\Captures"),
            "the Known Folder, wherever OneDrive keeps it"
        );
        assert_eq!(
            captures_folder(r"D:\Shots", Some(PathBuf::from(r"C:\P")), home),
            PathBuf::from(r"D:\Shots")
        );
        assert_eq!(
            captures_folder("  ", None, home),
            PathBuf::from(r"C:\Users\me\Pictures\Captures"),
            "a blank folder is none; no Known Folder falls back to home's Pictures"
        );
    }

    #[test]
    fn the_status_names_keys_by_their_chords() {
        let report = KeysReport {
            held: vec![CaptureKey::Screen, CaptureKey::Window],
            failed: vec![
                (CaptureKey::Snip, Some("File Explorer".into())),
                (CaptureKey::Region, None),
            ],
            conflicts: Vec::new(),
        };
        let status = status_of(Some(&report), true, false, true, &[Conflict::ShareXRunning]);
        assert_eq!(status.held, ["PrtSc", "Alt+PrtSc"]);
        assert_eq!(
            status.failed,
            [
                FailedKey {
                    chord: "Win+Shift+S".into(),
                    holder: Some("File Explorer".into())
                },
                FailedKey {
                    chord: "Ctrl+PrtSc".into(),
                    holder: None
                },
            ]
        );
        assert_eq!(status.fixes, [Conflict::ShareXRunning.fix()]);
        // No report yet: nothing held, nothing failed.
        let none = status_of(None, false, false, true, &[]);
        assert!(none.held.is_empty() && none.failed.is_empty() && !none.running);
    }

    #[test]
    fn a_conflict_whose_keys_files_holds_anyway_isnt_shown() {
        // The hook takes PrtSc from Windows' setting: Settings doesn't say "Held: PrtSc."
        // beside "...setting holds PrtSc. Turn it off..." (B-9).
        let all = KeysReport {
            held: CaptureKey::ALL[..5].to_vec(),
            failed: Vec::new(),
            conflicts: Vec::new(),
        };
        let conflicts = [Conflict::SnippingToolPrintScreen, Conflict::ShareXRunning];
        assert!(
            status_of(Some(&all), true, false, true, &conflicts)
                .fixes
                .is_empty()
        );
        // A conflict still in the way of a key is shown, and only that one.
        let blocked = KeysReport {
            held: vec![CaptureKey::Window],
            failed: vec![(CaptureKey::Screen, None)],
            conflicts: Vec::new(),
        };
        assert_eq!(
            status_of(
                Some(&blocked),
                true,
                false,
                true,
                &[Conflict::SnippingToolPrintScreen]
            )
            .fixes,
            [Conflict::SnippingToolPrintScreen.fix()]
        );
        // No report yet: every conflict is shown, since nothing says which keys are held.
        assert_eq!(
            status_of(None, false, false, true, &conflicts).fixes.len(),
            2
        );
    }
}

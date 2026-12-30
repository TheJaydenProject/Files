//! Main's side of the captures (DESIGN FR-16, §7.3): the settings the resident helper
//! works by, and the capture keys' status for Settings, Captures.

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

/// Where captures go: `[captures] folder`, or Captures in the Pictures folder (the Known
/// Folder, so OneDrive's redirection is followed), or in `home`'s Pictures when Windows
/// can't say where that is.
pub fn captures_folder(folder: &str, pictures: Option<PathBuf>, home: &Path) -> PathBuf {
    let folder = folder.trim();
    if !folder.is_empty() {
        return PathBuf::from(folder);
    }
    pictures
        .unwrap_or_else(|| home.join("Pictures"))
        .join("Captures")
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

/// The status from the helper's last report and the conflicts on this PC now.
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
        fixes: conflicts.iter().map(Conflict::fix).collect(),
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
        last_region(&saved.captures)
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
        let kept = files_settings::CapturesState {
            last: region.to_vec(),
        };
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
/// touches Explorer's keys), and whether Files has the S in DisabledHotkeys now.
pub fn snip_change(wanted: bool, own_folder: bool, taken: bool) -> Option<bool> {
    (!own_folder && wanted != taken).then_some(wanted)
}

/// Puts the snip key where `captures.snip` says (Task 9.3): S in DisabledHotkeys, or out
/// again; Explorer follows when it restarts.
pub fn sync_snip(state: &AppState) {
    let takeover = files_shell::Takeover::new(files_shell::RegRoot::user());
    let wanted = state.settings.config().captures.snip;
    let changed = match snip_change(wanted, state.role != "main", takeover.snip_key_taken()) {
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

/// A file made from `src` beside it, named `<stem><suffix>.<extension>` ("clip.mp4", or
/// "clip (2).mp4" when that is taken): `make` writes it under a passing name first, and
/// it is moved into place without ever replacing a file, so a failure leaves nothing.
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
    let partial = folder.join(format!("{wanted}.files-partial"));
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

/// `gif` as an MP4 beside it, named for it, frame for frame.
pub fn mp4_beside(gif: &Path) -> Result<PathBuf, IpcError> {
    if !has_extension(gif, "gif") {
        return Err(IpcError::new(
            ErrorCode::Invalid,
            format!("{} isn't a GIF.", name_of(gif)),
        ));
    }
    make_beside(gif, "", "mp4", |mp4| files_media::gif_to_mp4(gif, mp4)).map(|(mp4, _)| mp4)
}

/// "Rename and file away…" (Part II `captures.fileAway`): each capture renamed for
/// `name` ("<name>.png" for one; "<name> 1.png", "<name> 2.mp4" … for several, oldest
/// first, each keeping its ending) and moved into `folder`, never over a file there.
/// Within the captures' own drive, so undo puts each back under its own name; a capture
/// that fails to move puts back those already moved. What moved, for one undo step.
pub fn file_away(
    captures: &[PathBuf],
    name: &str,
    folder: &Path,
) -> Result<Vec<files_jobs::Moved>, IpcError> {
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
        if let Err(e) = files_win::move_path(from, &to) {
            for back in moved.iter().rev() {
                let _ = files_win::move_path(&back.to, &back.from);
            }
            return Err(IpcError::new(
                ErrorCode::Internal,
                format!("“{}” couldn't be filed away: {e}", name_of(from)),
            ));
        }
        moved.push(files_jobs::Moved {
            from: (*from).clone(),
            to,
        });
    }
    Ok(moved)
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
    let moved = file_away(&captures, &name, &folder)?;
    crate::commands::ops::record_now(
        &state.journal,
        "move",
        files_jobs::UndoStep::Move {
            moved: moved.clone(),
        },
        name.trim(),
    );
    Ok(moved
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
pub fn capture_trim(path: String, start_ms: u32, end_ms: u32) -> Result<TrimDone, IpcError> {
    let src = crate::commands::ops::full_path(&path)?;
    trim_beside(&src, start_ms, end_ms)
}

/// "Make a GIF of the recording…": the GIF beside it. Off the window's thread: it
/// decodes and encodes.
#[tauri::command(async)]
pub fn capture_make_gif(
    path: String,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<String, IpcError> {
    let src = crate::commands::ops::full_path(&path)?;
    gif_beside(&src, width, height, fps).map(|gif| gif.display().to_string())
}

/// "As MP4 instead": the GIF becomes an MP4 beside it, then goes to the bin through
/// `recycle`; the MP4.
pub fn swap_for_mp4(
    gif: &Path,
    recycle: &dyn Fn(&Path) -> std::io::Result<()>,
) -> Result<PathBuf, IpcError> {
    let mp4 = mp4_beside(gif)?;
    if let Err(e) = recycle(gif) {
        let made = mp4
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Err(IpcError::new(
            ErrorCode::Internal,
            format!("{made} was made, but the GIF stayed: {e}"),
        ));
    }
    Ok(mp4)
}

/// "Make an MP4 of the GIF": each chosen GIF as an MP4 beside it, the GIFs kept; the
/// MP4s made. Off the window's thread: it encodes.
#[tauri::command(async)]
pub fn capture_gif_to_mp4(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    items: crate::commands::ops::Items,
) -> Result<Vec<String>, IpcError> {
    let gifs: Vec<PathBuf> = crate::commands::ops::resolve(items, &window, &state)?
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif")))
        .collect();
    if gifs.is_empty() {
        return Err(IpcError::new(ErrorCode::Invalid, "No GIF is picked."));
    }
    gifs.iter()
        .map(|gif| mp4_beside(gif).map(|mp4| mp4.display().to_string()))
        .collect()
}

/// "As MP4 instead": the GIF just recorded (its full path, from CaptureEnded) becomes an
/// MP4 beside it, and the GIF goes to the Recycle Bin; the MP4.
#[tauri::command(async)]
pub fn capture_as_mp4_instead(path: String) -> Result<String, IpcError> {
    let gif = crate::commands::ops::full_path(&path)?;
    swap_for_mp4(&gif, &|gif| files_win::recycle(gif).map(|_| ()))
        .map(|mp4| mp4.display().to_string())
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

/// The region "Capture the last region again" takes: state.toml's `[captures] last`.
pub fn last_region(captures: &files_settings::CapturesState) -> Result<[i32; 4], IpcError> {
    match captures.last.as_slice() {
        &[x, y, width, height] if width > 0 && height > 0 => Ok([x, y, width, height]),
        _ => Err(IpcError::new(
            ErrorCode::Invalid,
            "No region was captured yet. Capture a region first (Ctrl+PrtSc).",
        )),
    }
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
    fn only_the_everyday_files_moves_the_snip_key() {
        // (wanted, data folder of its own, S taken now) -> take (true) or give back (false).
        assert_eq!(snip_change(true, false, false), Some(true));
        assert_eq!(snip_change(true, false, true), None, "taken already");
        assert_eq!(snip_change(false, false, true), Some(false));
        assert_eq!(snip_change(false, false, false), None);
        // A copy with a data folder of its own never touches Explorer's keys.
        assert_eq!(snip_change(true, true, false), None);
        assert_eq!(snip_change(false, true, true), None);
    }

    #[test]
    fn the_last_region_comes_from_state_toml() {
        let kept = files_settings::CapturesState {
            last: vec![-1920, 40, 640, 480],
        };
        assert_eq!(last_region(&kept).unwrap(), [-1920, 40, 640, 480]);
        let none = last_region(&files_settings::CapturesState::default()).unwrap_err();
        assert_eq!(
            none.message,
            "No region was captured yet. Capture a region first (Ctrl+PrtSc)."
        );
        // A hand-edited value that isn't four numbers with a size is as good as none.
        for bad in [vec![1, 2, 3], vec![0, 0, 0, 480], vec![0, 0, 640, -1]] {
            let bad = files_settings::CapturesState { last: bad };
            assert!(last_region(&bad).is_err(), "{:?}", bad.last);
        }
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
        let mp4 = mp4_beside(&gif).unwrap();
        assert_eq!(mp4, dir.path().join("clip (2).mp4"));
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
        let moved = file_away(&[newer.clone(), older.clone()], " Beach ", &holiday).unwrap();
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
        let one = file_away(std::slice::from_ref(&older), "Sunset", &holiday).unwrap();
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
        let mp4 = swap_for_mp4(&gif, &|path| {
            binned.borrow_mut().push(path.to_path_buf());
            Ok(())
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
}

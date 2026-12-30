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

/// Tells the helper the capture settings as they stand now.
pub fn push_settings(state: &AppState) {
    let settings = capture_settings(&state.settings.config());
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
    if done.kind != CaptureKind::Mp4 {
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

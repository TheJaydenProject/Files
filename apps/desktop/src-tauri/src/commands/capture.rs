//! Main's side of the captures (DESIGN FR-16, §7.3): the settings the resident helper
//! works by, and the capture keys' status for Settings, Captures.

use std::path::{Path, PathBuf};
use std::sync::PoisonError;

use files_capture::{CaptureSettings, Conflict, KeysReport};
use files_settings::Config;
use serde::Serialize;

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

#[cfg(test)]
mod tests {
    use files_capture::CaptureKey;

    use super::*;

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

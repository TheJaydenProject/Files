//! OneDrive's file states (B-28): "Free up space" and "Always keep on this device" for the
//! chosen files. Files sets the attributes OneDrive watches; OneDrive does the rest.

use std::path::{Path, PathBuf};

use files_core::IpcError;
use serde::{Deserialize, Serialize};

use crate::AppState;
use crate::commands::ops::Items;

#[derive(Debug, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CloudKeepRequest {
    pub items: Items,
    /// "Always keep on this device"; false for "Free up space".
    pub keep: bool,
}

/// How many were asked of OneDrive, and each refusal as "name: why".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
pub struct CloudKeepOutcome {
    pub done: u32,
    pub refused: Vec<String>,
}

/// Asks OneDrive to free the chosen files' space, or keep them on this device.
#[tauri::command(async)]
pub fn cloud_keep(
    window: tauri::Window,
    state: tauri::State<'_, AppState>,
    request: CloudKeepRequest,
) -> Result<CloudKeepOutcome, IpcError> {
    let paths = crate::commands::ops::resolve(request.items, &window, &state)?;
    // Freeing a file a preview handler holds would be refused as open elsewhere (13A fix X5).
    if !request.keep {
        crate::commands::preview::release(&paths);
    }
    Ok(keep_all(&paths, request.keep, files_win::set_cloud_keep))
}

/// `set` for each of `paths`; one refused doesn't stop the others.
fn keep_all(
    paths: &[PathBuf],
    keep: bool,
    set: impl Fn(&Path, bool) -> Result<(), String>,
) -> CloudKeepOutcome {
    let mut outcome = CloudKeepOutcome {
        done: 0,
        refused: Vec::new(),
    };
    for path in paths {
        match set(path, keep) {
            Ok(()) => outcome.done += 1,
            Err(why) => {
                let name = path.file_name().map_or_else(
                    || path.display().to_string(),
                    |n| n.to_string_lossy().into_owned(),
                );
                outcome.refused.push(format!("{name}: {why}"));
            }
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_file_is_asked_and_refusals_are_named() {
        let paths = [
            PathBuf::from(r"C:\Users\u\OneDrive\a.docx"),
            PathBuf::from(r"C:\Users\u\OneDrive\draft.docx"),
            PathBuf::from(r"C:\Users\u\OneDrive\b.docx"),
        ];
        let asked = std::cell::RefCell::new(Vec::new());
        let outcome = keep_all(&paths, false, |path, keep| {
            asked.borrow_mut().push((path.to_path_buf(), keep));
            if path.ends_with("draft.docx") {
                Err("It hasn't finished uploading.".to_owned())
            } else {
                Ok(())
            }
        });
        assert_eq!(asked.borrow().len(), 3, "one refusal doesn't stop the rest");
        assert!(asked.borrow().iter().all(|(_, keep)| !keep));
        assert_eq!(
            outcome,
            CloudKeepOutcome {
                done: 2,
                refused: vec!["draft.docx: It hasn't finished uploading.".to_owned()],
            }
        );
    }
}

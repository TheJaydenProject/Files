//! Drag and drop (DESIGN Part II, B-14): what a drop does by default, as Explorer
//! decides it, and the shortcuts "Create shortcuts here" makes. The OLE side lives in
//! files-win.

use std::io;
use std::path::{Path, PathBuf};

pub use files_win::{DragKeys, DropEffect, Effects};

/// What a drop of `sources` into `target` does, as Explorer decides: Alt, or Ctrl with
/// Shift, makes shortcuts; Ctrl copies; Shift moves; with no key, a move within one drive
/// and a copy onto another. A key asking for what the source doesn't allow drops nothing;
/// with no key, the first the source allows of copy, move and link.
pub fn default_effect(
    sources: &[PathBuf],
    target: &Path,
    keys: DragKeys,
    allowed: Effects,
) -> DropEffect {
    let asked = if keys.alt || (keys.ctrl && keys.shift) {
        Some(DropEffect::Link)
    } else if keys.ctrl {
        Some(DropEffect::Copy)
    } else if keys.shift {
        Some(DropEffect::Move)
    } else {
        None
    };
    if let Some(effect) = asked {
        return if allowed.allows(effect) {
            effect
        } else {
            DropEffect::None
        };
    }
    let is_one_drive = sources
        .iter()
        .all(|source| files_win::same_volume(source, target));
    let wanted = if is_one_drive {
        DropEffect::Move
    } else {
        DropEffect::Copy
    };
    if allowed.allows(wanted) {
        return wanted;
    }
    [DropEffect::Copy, DropEffect::Move, DropEffect::Link]
        .into_iter()
        .find(|&effect| allowed.allows(effect))
        .unwrap_or(DropEffect::None)
}

/// "Create shortcuts here": a shortcut in `folder` to each of `targets`, named as
/// Explorer names them ("report.txt - Shortcut.lnk", then "report.txt - Shortcut
/// (2).lnk"); the shortcut files made.
pub fn create_shortcuts(targets: &[PathBuf], folder: &Path) -> io::Result<Vec<PathBuf>> {
    let mut made = Vec::with_capacity(targets.len());
    for target in targets {
        // A drive's root has no file name: "C:\" is named "C".
        let name = target.file_name().map_or_else(
            || target.display().to_string().replace([':', '\\'], ""),
            |n| n.to_string_lossy().into_owned(),
        );
        let stem = format!("{name} - Shortcut");
        let mut number = 1;
        loop {
            let file = if number == 1 {
                folder.join(format!("{stem}.lnk"))
            } else {
                folder.join(format!("{stem} ({number}).lnk"))
            };
            match files_win::make_shortcut(target, &file) {
                Ok(()) => {
                    made.push(file);
                    break;
                }
                // Taken: the next number. make_shortcut never replaces a file.
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => number += 1,
                Err(e) => return Err(e),
            }
        }
    }
    Ok(made)
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drop_effect_defaults() {
        let here = tempfile::tempdir().unwrap();
        let file = here.path().join("a.txt");
        std::fs::write(&file, "x").unwrap();
        let sub = here.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let from = std::slice::from_ref(&file);
        let plain = DragKeys::default();
        assert_eq!(
            default_effect(from, &sub, plain, Effects::ALL),
            DropEffect::Move
        );
        let alt = DragKeys { alt: true, ..plain };
        assert_eq!(
            default_effect(from, &sub, alt, Effects::ALL),
            DropEffect::Link
        );
        let ctrl = DragKeys {
            ctrl: true,
            ..plain
        };
        assert_eq!(
            default_effect(from, &sub, ctrl, Effects::ALL),
            DropEffect::Copy
        );
        let shift = DragKeys {
            shift: true,
            ..plain
        };
        assert_eq!(
            default_effect(from, &sub, shift, Effects::ALL),
            DropEffect::Move
        );
        let both = DragKeys {
            ctrl: true,
            shift: true,
            ..plain
        };
        assert_eq!(
            default_effect(from, &sub, both, Effects::ALL),
            DropEffect::Link
        );
        // What the source allows wins: a source that only copies is copied.
        assert_eq!(
            default_effect(from, &sub, plain, Effects::COPY),
            DropEffect::Copy
        );
        assert_eq!(
            default_effect(from, &sub, plain, Effects(0)),
            DropEffect::None
        );
        // Another drive: a copy.
        let other = Path::new(r"D:\");
        if other.exists() && !files_win::same_volume(here.path(), other) {
            assert_eq!(
                default_effect(from, other, plain, Effects::ALL),
                DropEffect::Copy
            );
        }
    }

    #[test]
    fn create_shortcuts_makes_working_lnk_files() {
        let here = tempfile::tempdir().unwrap();
        let file = here.path().join("report.txt");
        std::fs::write(&file, "x").unwrap();
        let into = here.path().join("links");
        std::fs::create_dir(&into).unwrap();
        let made = create_shortcuts(std::slice::from_ref(&file), &into).unwrap();
        assert_eq!(made, [into.join("report.txt - Shortcut.lnk")]);
        // Compare the files, not their spellings: a shortcut stores the long form of a path
        // reached by its short 8.3 name (CI's temp folder is `C:\Users\RUNNER~1\…`).
        let target = files_win::shortcut_target(&made[0]).unwrap();
        assert_eq!(
            std::fs::canonicalize(target).unwrap(),
            std::fs::canonicalize(&file).unwrap()
        );
        let again = create_shortcuts(std::slice::from_ref(&file), &into).unwrap();
        assert_eq!(again, [into.join("report.txt - Shortcut (2).lnk")]);
    }
}

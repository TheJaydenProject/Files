//! What the stub does with what Explorer hands it (DESIGN §7.11, §9.3).

use std::path::{Path, PathBuf};

/// The stub's three ways.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// A shell-namespace target only Explorer opens.
    ExplorerNamespace,
    /// Files is there: hand it over.
    ForwardToFiles(PathBuf),
    /// Files is gone: Explorer opens it, and the takeover undoes itself.
    RestoreAndExplorer,
}

/// What to do with `arg` (`--wine` for Win+E, else a folder), given the `files.exe` the
/// undo record names and a way to tell whether a path is there.
pub fn decide(arg: &str, recorded: Option<&Path>, exists: &dyn Fn(&Path) -> bool) -> Action {
    if is_namespace(arg) {
        return Action::ExplorerNamespace;
    }
    match recorded {
        Some(files) if exists(files) => Action::ForwardToFiles(files.to_path_buf()),
        _ => Action::RestoreAndExplorer,
    }
}

/// `::{GUID}` paths (This PC, Control Panel, Libraries) and `shell:` folders.
fn is_namespace(arg: &str) -> bool {
    let arg = arg.trim().trim_matches('"').to_ascii_lowercase();
    arg.starts_with("::") || arg.starts_with("shell:") || arg.contains("\\::{")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_restores_explorer_when_files_is_gone() {
        assert_eq!(
            decide(r"D:\x", Some(Path::new(r"C:\gone\files.exe")), &|_| false),
            Action::RestoreAndExplorer
        );
        assert_eq!(
            decide("--wine", None, &|_| true),
            Action::RestoreAndExplorer,
            "no record at all"
        );
    }

    #[test]
    fn stub_passes_namespace_targets_to_explorer() {
        for target in [
            "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}",
            "shell:Downloads",
            r#""::{26EE0668-A00A-44D7-9371-BEB064C98683}\0""#,
        ] {
            assert_eq!(
                decide(target, Some(Path::new(r"C:\f\files.exe")), &|_| true),
                Action::ExplorerNamespace,
                "{target}"
            );
        }
    }

    #[test]
    fn stub_hands_folders_and_win_e_to_files() {
        let files = Path::new(r"C:\f\files.exe");
        for arg in [r"D:\x", "--wine", r"C:\"] {
            assert_eq!(
                decide(arg, Some(files), &|_| true),
                Action::ForwardToFiles(files.to_path_buf()),
                "{arg}"
            );
        }
    }
}

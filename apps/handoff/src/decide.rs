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

/// This PC, where Win+E opens Explorer when the stub opens it.
pub const THIS_PC: &str = "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}";

/// `arg` as the shell meant it: `"C:\"` reaches a Rust program as `C:"`, its backslash
/// having escaped the closing quote.
pub fn shell_arg(raw: &str) -> String {
    match raw.strip_suffix('"') {
        Some(rest) if !rest.contains('"') && !rest.ends_with('\\') => format!("{rest}\\"),
        Some(rest) if !rest.contains('"') => rest.to_owned(),
        _ => raw.to_owned(),
    }
}

/// What Explorer is asked to open for `arg`: always a place, since bare explorer.exe goes
/// through the very Win+E verb takeover replaced.
pub fn explorer_target(arg: &str) -> &str {
    if arg.is_empty() || arg == "--wine" {
        THIS_PC
    } else {
        arg
    }
}

/// Whether the files.exe handed the work ended without taking it (3: Files didn't answer;
/// 1: an error), so Explorer opens it instead. Still running: it's Files itself.
pub fn falls_back(exit_code: Option<i32>) -> bool {
    matches!(exit_code, Some(code) if code != 0)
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
    fn a_drive_root_arrives_whole() {
        // `"C:\"` reaches a Rust program as `C:"`: its backslash escaped the quote.
        assert_eq!(shell_arg(r#"C:""#), r"C:\");
        assert_eq!(shell_arg(r#"D:\Work""#), r"D:\Work\");
        assert_eq!(shell_arg(r"D:\Work"), r"D:\Work");
        assert_eq!(shell_arg("--wine"), "--wine");
    }

    #[test]
    fn explorer_takes_over_when_files_doesnt_answer() {
        assert!(falls_back(Some(3)), "Files didn't answer");
        assert!(falls_back(Some(1)));
        assert!(!falls_back(Some(0)), "handed over");
        assert!(!falls_back(None), "still running: Files itself");
    }

    #[test]
    fn explorer_opens_an_explicit_place_for_win_e() {
        // Bare explorer.exe goes through the Win+E verb takeover replaced: never that.
        assert_eq!(explorer_target("--wine"), THIS_PC);
        assert_eq!(explorer_target(""), THIS_PC);
        assert_eq!(explorer_target(r"D:\x"), r"D:\x");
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

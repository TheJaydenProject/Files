//! A later launch handing its work to the running instance (DESIGN §7.3, B-3): what it
//! says, and the notice when the two are different copies of Files.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::same_program;

/// `{kind: "launch", args, cwd, exe_path, version}`: what a later launch hands over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchRequest {
    pub args: Vec<String>,
    pub cwd: String,
    pub exe_path: String,
    pub version: String,
}

/// The notice when the running copy and the launched one differ in place or version
/// (B-3); None when they're the same copy. Each is `(exe path, version)`.
pub fn stale_notice(running: (&str, &str), launched: (&str, &str)) -> Option<String> {
    let is_same =
        same_program(Path::new(running.0), Path::new(launched.0)) && running.1 == launched.1;
    (!is_same).then(|| {
        format!(
            "Another Files is running from {} (version {}), and you started {} (version {}). Switch to the one you started?",
            running.0, running.1, launched.0, launched.1
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_copy_gets_a_notice() {
        let notice = stale_notice(
            (r"C:\a\files.exe", "0.4.0"),
            (r"C:\Downloads\files.exe", "0.3.0"),
        )
        .expect("a stale copy gets a notice");
        for named in [
            r"C:\a\files.exe",
            "0.4.0",
            r"C:\Downloads\files.exe",
            "0.3.0",
        ] {
            assert!(notice.contains(named), "{notice} names {named}");
        }
    }

    #[test]
    fn same_copy_gets_no_notice() {
        let running = (r"C:\Apps\Files\files.exe", "0.4.0");
        assert_eq!(stale_notice(running, running), None);
        // The same file, however Windows spells its path.
        assert_eq!(
            stale_notice(running, (r"\\?\c:\apps\files\FILES.EXE", "0.4.0")),
            None
        );
        assert!(stale_notice(running, (r"C:\Apps\Files\files.exe", "0.4.1")).is_some());
    }
}

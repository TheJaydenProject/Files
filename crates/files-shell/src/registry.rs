//! Where Files' registry changes go (DESIGN §7.11: everything under HKCU): the real place,
//! or a sandbox key a test owns, so tests never touch the values Windows reads.

use std::io;

/// Where tests' sandboxes go.
const SANDBOXES: &str = r"Software\TheJaydenProject\Files\Test";

/// What registry paths hang from: HKCU itself, or a sandbox key under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegRoot {
    prefix: String,
}

impl RegRoot {
    /// HKCU itself: the values Windows reads.
    pub fn user() -> RegRoot {
        RegRoot {
            prefix: String::new(),
        }
    }

    /// A key of its own under `HKCU\Software\TheJaydenProject\Files\Test`, for a test.
    pub fn sandbox(name: &str) -> RegRoot {
        RegRoot {
            prefix: format!(r"{SANDBOXES}\{name}\"),
        }
    }

    /// `key`, a path under HKCU, under this root.
    pub fn path(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }

    /// Removes a sandbox and everything in it, and the sandboxes' own key once no test
    /// holds one there; HKCU itself is never removed.
    pub fn remove_sandbox(&self) -> io::Result<()> {
        if self.prefix.is_empty() {
            return Ok(());
        }
        files_win::hkcu_delete_tree(self.prefix.trim_end_matches('\\'))?;
        for parent in [
            SANDBOXES,
            r"Software\TheJaydenProject\Files",
            r"Software\TheJaydenProject",
        ] {
            files_win::hkcu_delete_key_if_empty(parent)?;
        }
        Ok(())
    }
}

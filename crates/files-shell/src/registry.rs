//! Where Files' registry changes go (DESIGN §7.11: everything under HKCU): the real place,
//! or a sandbox key a test owns, so tests never touch the values Windows reads.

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

    /// A key of its own under `HKCU\Software\TheJaydenProject\Files\Test`, for a test
    /// (`files_win::test_sandbox`: no other sandbox, made at once or before, shares it).
    /// Tests and the `test-support` feature only.
    #[cfg(any(test, feature = "test-support"))]
    pub fn sandbox(name: &str) -> RegRoot {
        RegRoot {
            prefix: format!(r"{}\", files_win::test_sandbox(name)),
        }
    }

    /// `key`, a path under HKCU, under this root.
    pub fn path(&self, key: &str) -> String {
        format!("{}{key}", self.prefix)
    }

    /// Removes a sandbox and everything in it, and nothing else: the key the sandboxes
    /// share stays, as another test may be making its sandbox there at that moment. HKCU
    /// itself is never removed.
    #[cfg(any(test, feature = "test-support"))]
    pub fn remove_sandbox(&self) -> std::io::Result<()> {
        if self.prefix.is_empty() {
            return Ok(());
        }
        files_win::hkcu_delete_tree(self.prefix.trim_end_matches('\\'))
    }
}

#[cfg(test)]
mod tests {
    use files_win::RegValue;

    use super::*;

    /// Two tests' sandboxes made, used and removed at the same moment never touch each
    /// other: removing one used to delete the shared key above them while it looked empty,
    /// just as the other was being made under it (error 1018, a key marked for deletion).
    #[test]
    fn sandboxes_made_used_and_removed_at_once_never_disturb_each_other() {
        let sides: Vec<_> = ["a", "b"]
            .into_iter()
            .map(|side| {
                std::thread::spawn(move || -> Result<(), String> {
                    for round in 0..500 {
                        let root = RegRoot::sandbox(&format!("at-once-{side}"));
                        let key = root.path(r"Software\Classes\files-app");
                        let mine = RegValue::string(&format!("{side} {round}"));
                        let fail = |step: &str, e: std::io::Error| {
                            format!("{side} round {round}: {step}: {e}")
                        };
                        files_win::hkcu_set(&key, "", &mine).map_err(|e| fail("set", e))?;
                        let read = files_win::hkcu_get(&key, "").map_err(|e| fail("get", e))?;
                        if read.as_ref() != Some(&mine) {
                            return Err(format!("{side} round {round}: read back {read:?}"));
                        }
                        root.remove_sandbox().map_err(|e| fail("remove", e))?;
                    }
                    Ok(())
                })
            })
            .collect();
        let failed: Vec<String> = sides
            .into_iter()
            .filter_map(|side| side.join().unwrap().err())
            .collect();
        assert!(failed.is_empty(), "{failed:?}");
    }
}

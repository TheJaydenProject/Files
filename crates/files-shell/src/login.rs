//! `[captures] at_login`: Windows starts the resident helper at sign-in (DESIGN §6.1),
//! through HKCU's Run key.

use std::io;
use std::path::Path;

use crate::registry::RegRoot;

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const VALUE: &str = "Files capture";

/// Writes or removes the Run value that starts `files_exe --capture` at sign-in; a value
/// already as asked is left alone.
pub fn set_helper_at_login(root: &RegRoot, files_exe: &Path, on: bool) -> io::Result<()> {
    let wanted = on.then(|| format!("\"{}\" --capture", files_exe.display()));
    if helper_at_login(root)? == wanted {
        return Ok(());
    }
    let key = root.path(RUN);
    match wanted {
        Some(command) => files_win::hkcu_set(&key, VALUE, &files_win::RegValue::string(&command)),
        None => files_win::hkcu_delete_value(&key, VALUE),
    }
}

/// The command the Run value holds, if there is one.
pub fn helper_at_login(root: &RegRoot) -> io::Result<Option<String>> {
    Ok(files_win::hkcu_get(&root.path(RUN), VALUE)?.and_then(|value| value.as_text()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_value_points_at_this_exe() {
        let root = RegRoot::sandbox(&format!("login-{}", std::process::id()));
        let exe = Path::new(r"C:\Users\me\AppData\Local\Files\files.exe");
        set_helper_at_login(&root, exe, true).unwrap();
        assert_eq!(
            helper_at_login(&root).unwrap().as_deref(),
            Some(r#""C:\Users\me\AppData\Local\Files\files.exe" --capture"#)
        );
        set_helper_at_login(&root, exe, true).unwrap();
        set_helper_at_login(&root, exe, false).unwrap();
        assert_eq!(helper_at_login(&root).unwrap(), None, "off removes it");
        set_helper_at_login(&root, exe, false).unwrap();
        root.remove_sandbox().unwrap();
    }
}

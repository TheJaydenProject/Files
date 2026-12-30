//! Whether opening a file type runs code, by Windows' own judgement (AssocIsDangerous: the
//! list Windows checks before opening a downloaded file, plus types marked always unsafe).

use windows::Win32::UI::Shell::{
    ASSOCF_INIT_IGNOREUNKNOWN, ASSOCF_NOTRUNCATE, ASSOCSTR_COMMAND, AssocIsDangerous,
    AssocQueryStringW,
};
use windows_core::{PCWSTR, PWSTR};

/// The command line Windows runs to "open" a file with extension `ext` (`.sh` or `sh`),
/// as the registry's association says (`"C:\…\git-bash.exe" --no-cd "%L" %*`); None when
/// no program is associated.
pub fn assoc_open_command(ext: &str) -> Option<String> {
    let dotted = if ext.starts_with('.') {
        ext.to_owned()
    } else {
        format!(".{ext}")
    };
    let wide: Vec<u16> = dotted.encode_utf16().chain(std::iter::once(0)).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    let mut buffer = vec![0u16; 2048];
    let mut len = buffer.len() as u32;
    // SAFETY: both strings are NUL-terminated and live for the call; `buffer` holds `len`
    // UTF-16 units, and AssocQueryStringW writes at most that many, NUL included.
    let result = unsafe {
        // Not the Unknown class's "Open with" fallback: an unassociated type has none.
        AssocQueryStringW(
            ASSOCF_INIT_IGNOREUNKNOWN | ASSOCF_NOTRUNCATE,
            ASSOCSTR_COMMAND,
            PCWSTR(wide.as_ptr()),
            PCWSTR(verb.as_ptr()),
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut len,
        )
    };
    if result.is_err() {
        return None;
    }
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    let command = String::from_utf16_lossy(&buffer[..end]);
    (!command.trim().is_empty()).then_some(command)
}

/// True when opening a file with extension `ext` (`.hta` or `hta`) would run a program.
pub fn assoc_is_dangerous(ext: &str) -> bool {
    let dotted = if ext.starts_with('.') {
        ext.to_owned()
    } else {
        format!(".{ext}")
    };
    let wide: Vec<u16> = dotted.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated and lives for the call, which only reads it.
    unsafe { AssocIsDangerous(PCWSTR(wide.as_ptr())) }.as_bool()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_dangerous_and_text_is_not() {
        assert!(assoc_is_dangerous(".exe"));
        assert!(assoc_is_dangerous("hta"));
        assert!(!assoc_is_dangerous(".txt"));
    }

    #[test]
    fn the_open_command_of_a_type_is_read_and_an_unknown_type_has_none() {
        // .exe runs itself on every Windows: its command names the file itself.
        let exe = assoc_open_command(".exe").unwrap_or_default();
        assert!(exe.contains("%1"), "{exe}");
        assert_eq!(assoc_open_command(".files-no-such-type-s07"), None);
    }
}

//! Whether opening a file type runs code, by Windows' own judgement (AssocIsDangerous: the
//! list Windows checks before opening a downloaded file, plus types marked always unsafe).

use windows::Win32::UI::Shell::AssocIsDangerous;
use windows_core::PCWSTR;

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
}

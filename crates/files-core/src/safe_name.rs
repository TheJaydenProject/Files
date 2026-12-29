//! Names Windows refuses, made into names it takes (B-20): for copies out of archives and
//! from places that allow any name. Two styles: look-alike characters, or underscores.

use crate::names::{FORBIDDEN, is_device_name};

/// How a forbidden character is replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafeStyle {
    /// `:` becomes `꞉`, `?` becomes `？`, and so on: the name still reads the same.
    LookAlike,
    /// Every forbidden character becomes `_`.
    Underscore,
}

/// `name` as Windows takes it: forbidden characters replaced in `style`, control
/// characters as `_`, trailing dots and spaces removed, and a device name given `_` before
/// its extension (`con.txt` becomes `con_.txt`). A name with nothing left is `_`.
pub fn safe_name(name: &str, style: SafeStyle) -> String {
    let mapped: String = name
        .chars()
        .map(|c| match style {
            // Windows refuses U+0000 to U+001F.
            _ if c < ' ' => '_',
            SafeStyle::Underscore if FORBIDDEN.contains(&c) => '_',
            SafeStyle::Underscore => c,
            SafeStyle::LookAlike => look_alike(c),
        })
        .collect();
    let trimmed = mapped.trim_end_matches(['.', ' ']);
    let mut safe = if trimmed.is_empty() {
        "_".to_owned()
    } else {
        trimmed.to_owned()
    };
    if is_device_name(&safe) {
        // Before the first dot, where Windows reads the device name.
        let at = safe.find('.').unwrap_or(safe.len());
        safe.insert(at, '_');
    }
    safe
}

/// The character that stands in for one Windows forbids, as the Slice 6 plan lists them.
fn look_alike(c: char) -> char {
    match c {
        ':' => '\u{A789}',
        '?' => '\u{FF1F}',
        '*' => '\u{FF0A}',
        '"' => '\u{FF02}',
        '<' => '\u{FF1C}',
        '>' => '\u{FF1E}',
        '|' => '\u{FF5C}',
        '\\' => '\u{FF3C}',
        '/' => '\u{FF0F}',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::name_problem;

    #[test]
    fn safe_name_lookalike() {
        assert_eq!(safe_name("a:b?.txt", SafeStyle::LookAlike), "a꞉b？.txt");
        assert_eq!(
            safe_name(r#"<*>"|\/"#, SafeStyle::LookAlike),
            "＜＊＞＂｜＼／"
        );
    }

    #[test]
    fn safe_name_underscore() {
        assert_eq!(safe_name("a:b?.txt", SafeStyle::Underscore), "a_b_.txt");
        assert_eq!(safe_name("tab\there", SafeStyle::Underscore), "tab_here");
    }

    #[test]
    fn device_name_gets_suffix() {
        for style in [SafeStyle::LookAlike, SafeStyle::Underscore] {
            assert_eq!(safe_name("con.txt", style), "con_.txt");
            assert_eq!(safe_name("NUL", style), "NUL_");
            assert_eq!(safe_name("lpt1.tar.gz", style), "lpt1_.tar.gz");
            // Only device names: these are fine as they are.
            assert_eq!(safe_name("console.txt", style), "console.txt");
        }
    }

    #[test]
    fn trailing_dots_and_spaces_go_and_nothing_left_is_an_underscore() {
        assert_eq!(safe_name("notes. ", SafeStyle::LookAlike), "notes");
        assert_eq!(safe_name("..", SafeStyle::LookAlike), "_");
        assert_eq!(safe_name("", SafeStyle::Underscore), "_");
    }

    #[test]
    fn every_safe_name_is_one_windows_takes() {
        for name in [
            "a:b",
            "con",
            "aux.",
            "x ",
            "..",
            "",
            "a\u{1}b",
            "com¹.log",
            "?*",
            " . ",
        ] {
            for style in [SafeStyle::LookAlike, SafeStyle::Underscore] {
                let safe = safe_name(name, style);
                assert_eq!(name_problem(&safe), None, "{name:?} gave {safe:?}");
            }
        }
    }
}

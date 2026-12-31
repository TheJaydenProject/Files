//! Text another PC sent, made safe to show (DESIGN 11): no control or format characters
//! (Unicode's Cc and Cf), no line or paragraph separators (Zl, Zp), so no right-to-left
//! override or invisible character can reorder or hide what a window shows beside it, and
//! never longer than a set number of characters. Both sides clean what they show.

/// A PC's name: at most this many characters.
pub const LONGEST_NAME: usize = 64;
/// A notice, or the reason a session ended: at most this many characters.
pub const LONGEST_NOTICE: usize = 300;

/// Unicode's format characters (general category Cf), as ranges.
const FORMAT: &[(u32, u32)] = &[
    (0x00AD, 0x00AD),
    (0x0600, 0x0605),
    (0x061C, 0x061C),
    (0x06DD, 0x06DD),
    (0x070F, 0x070F),
    (0x0890, 0x0891),
    (0x08E2, 0x08E2),
    (0x180E, 0x180E),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x2064),
    (0x2066, 0x206F),
    (0xFEFF, 0xFEFF),
    (0xFFF9, 0xFFFB),
    (0x110BD, 0x110BD),
    (0x110CD, 0x110CD),
    (0x13430, 0x1343F),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
    (0xE0001, 0xE0001),
    (0xE0020, 0xE007F),
];

fn is_hidden(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}')
        || FORMAT
            .iter()
            .any(|&(from, to)| (from..=to).contains(&u32::from(c)))
}

/// `text` without hidden characters, trimmed, at most `most` characters.
pub fn clean_text(text: &str, most: usize) -> String {
    let shown: String = text.chars().filter(|c| !is_hidden(*c)).collect();
    let cut: String = shown.trim().chars().take(most).collect();
    cut.trim_end().to_owned()
}

/// A name another PC gave, made safe to show; when nothing is left, it says so.
pub fn clean_name(name: &str) -> String {
    let name = clean_text(name, LONGEST_NAME);
    if name.is_empty() {
        "A PC with no name".to_owned()
    } else {
        name
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lose_hidden_characters_and_stay_short() {
        // A right-to-left override could make "laptop (FPR...)" read as something else.
        assert_eq!(clean_name("lap\u{202E}top\u{2066}"), "laptop");
        assert_eq!(clean_name("a\u{200B}b\u{FEFF}c\u{00AD}d"), "abcd");
        assert_eq!(clean_name("line\u{2028}one\u{2029}two\n\t"), "lineonetwo");
        assert_eq!(clean_name("tag\u{E0041}s"), "tags");
        assert_eq!(clean_name(" \u{202E} "), "A PC with no name");
        assert_eq!(clean_name(&"x".repeat(100)).chars().count(), LONGEST_NAME);
        // Letters of every script stay.
        assert_eq!(clean_name("Büro-PC 東京 مكتب"), "Büro-PC 東京 مكتب");
        assert_eq!(
            clean_text(&"y".repeat(1_000), LONGEST_NOTICE).len(),
            LONGEST_NOTICE
        );
    }
}

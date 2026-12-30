//! Line endings and indentation.

use serde::{Deserialize, Serialize};

/// A text's line endings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
pub enum Eol {
    Lf,
    CrLf,
    /// More than one kind: kept exactly as they are.
    Mixed,
}

/// The line endings `text` uses; a text with none gets LF, as a new file does.
pub fn detect_eol(text: &str) -> Eol {
    let bytes = text.as_bytes();
    let (mut lf, mut crlf, mut cr) = (0usize, 0usize, 0usize);
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\r' if bytes.get(at + 1) == Some(&b'\n') => {
                crlf += 1;
                at += 1;
            }
            b'\r' => cr += 1,
            b'\n' => lf += 1,
            _ => {}
        }
        at += 1;
    }
    match (lf, crlf, cr) {
        (_, 0, 0) => Eol::Lf,
        (0, _, 0) => Eol::CrLf,
        _ => Eol::Mixed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_endings_are_named() {
        assert_eq!(detect_eol("a\nb\n"), Eol::Lf);
        assert_eq!(detect_eol("a\r\nb\r\n"), Eol::CrLf);
        assert_eq!(detect_eol("a\r\nb\n"), Eol::Mixed);
        assert_eq!(detect_eol("a\rb"), Eol::Mixed);
        // One line, no ending at all: a new line gets LF.
        assert_eq!(detect_eol("alone"), Eol::Lf);
    }
}

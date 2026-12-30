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

/// How a text indents.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, specta::Type)]
#[serde(tag = "kind", content = "width", rename_all = "camelCase")]
pub enum Indent {
    /// This many spaces a level.
    Spaces(u8),
    Tabs,
    /// Nothing to tell by.
    Unknown,
}

/// Detection looks at this many lines that hold something; a file's start tells.
const DETECT_LINES: usize = 10_000;

/// How `text` indents (the editor's `detect_indent`): tabs when more lines start with a
/// tab than with spaces, else the step between neighbouring lines' indents seen most
/// (the smaller on a tie). A one-column step (a block comment's ` *`) doesn't count.
pub fn detect_indent(text: &str) -> Indent {
    let (mut tab_lines, mut space_lines) = (0usize, 0usize);
    let mut steps = [0usize; 17];
    let mut previous: Option<usize> = None;
    let lines = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .take(DETECT_LINES);
    for line in lines {
        if line.starts_with('\t') {
            tab_lines += 1;
            previous = None;
            continue;
        }
        let width = line.len() - line.trim_start_matches(' ').len();
        if width > 0 {
            space_lines += 1;
        }
        if let Some(before) = previous {
            let step = width.abs_diff(before);
            if (2..steps.len()).contains(&step) {
                steps[step] += 1;
            }
        }
        previous = Some(width);
    }
    if tab_lines > space_lines {
        return Indent::Tabs;
    }
    // On a tie the earlier (smaller) step wins: max_by_key keeps the last maximum.
    let best = (2..steps.len())
        .rev()
        .max_by_key(|&step| steps[step])
        .filter(|&step| steps[step] > 0);
    best.map_or(Indent::Unknown, |step| {
        Indent::Spaces(u8::try_from(step).unwrap_or(u8::MAX))
    })
}

/// `text` with each line's leading whitespace written as `to`; a level is `tab_width`
/// columns (a tab reaches the next multiple of it), and columns short of a level stay
/// spaces. What follows the leading whitespace is never touched.
pub fn convert_indent(text: &str, to: Indent, tab_width: u8) -> String {
    if to == Indent::Unknown {
        return text.to_owned();
    }
    let width = usize::from(tab_width.max(1));
    let mut out = String::with_capacity(text.len());
    for (at, line) in text.split('\n').enumerate() {
        if at > 0 {
            out.push('\n');
        }
        let body = line.trim_start_matches([' ', '\t']);
        let columns = line[..line.len() - body.len()]
            .chars()
            .fold(0, |column, c| match c {
                '\t' => (column / width + 1) * width,
                _ => column + 1,
            });
        let (levels, rest) = (columns / width, columns % width);
        match to {
            Indent::Tabs => {
                out.extend(std::iter::repeat_n('\t', levels));
                out.extend(std::iter::repeat_n(' ', rest));
            }
            Indent::Spaces(each) => {
                out.extend(std::iter::repeat_n(' ', levels * usize::from(each) + rest));
            }
            Indent::Unknown => {}
        }
        out.push_str(body);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_two_four_and_tabs() {
        let two = "fn main() {\n  let x = 1;\n  if x > 0 {\n    go();\n  }\n}\n";
        assert_eq!(detect_indent(two), Indent::Spaces(2));
        let four = "def f():\n    if x:\n        return 1\n    return 2\n";
        assert_eq!(detect_indent(four), Indent::Spaces(4));
        let tabs = "fn main() {\n\tlet x = 1;\n\tif x {\n\t\tgo();\n\t}\n}\n";
        assert_eq!(detect_indent(tabs), Indent::Tabs);
        assert_eq!(detect_indent("no\nindent\nhere\n"), Indent::Unknown);
        // A block comment's one-space lines don't make a one-space file.
        let commented = "/**\n * Doc.\n */\nfn a() {\n    b();\n}\n";
        assert_eq!(detect_indent(commented), Indent::Spaces(4));
        // CRLF ends and blank lines change nothing.
        assert_eq!(detect_indent("a {\r\n\r\n   b\r\n}\r\n"), Indent::Spaces(3));
    }

    #[test]
    fn converts_both_ways_without_touching_strings_after_code() {
        let tabs = "fn a() {\n\tlet s = \"\tx  y\";\n\tif s {\n\t\tgo();\t// done\n\t}\n}\n";
        let spaces = convert_indent(tabs, Indent::Spaces(4), 4);
        assert_eq!(
            spaces,
            "fn a() {\n    let s = \"\tx  y\";\n    if s {\n        go();\t// done\n    }\n}\n"
        );
        assert_eq!(convert_indent(&spaces, Indent::Tabs, 4), tabs);
        // Indent with 2: four columns a level become two spaces.
        assert_eq!(
            convert_indent(&spaces, Indent::Spaces(2), 4),
            "fn a() {\n  let s = \"\tx  y\";\n  if s {\n    go();\t// done\n  }\n}\n"
        );
        // Columns that don't fill a level stay spaces; CRLF ends stay as they are.
        assert_eq!(
            convert_indent("a\r\n      b\r\n", Indent::Tabs, 4),
            "a\r\n\t  b\r\n"
        );
        // Spaces then a tab reach the tab's stop.
        assert_eq!(convert_indent("  \tc", Indent::Spaces(4), 4), "    c");
        assert_eq!(convert_indent(" x", Indent::Unknown, 4), " x");
    }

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

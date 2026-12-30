//! A file opened for editing, and the bytes an edit saves as.

use std::borrow::Cow;
use std::io;
use std::path::Path;

use serde::Serialize;

use crate::encoding::{Detected, EncodeError, decode, detect, encode, encoding_named};
use crate::eol_indent::{Eol, Indent, detect_eol, detect_indent};

/// A file as the editor opens it.
#[derive(Debug, Clone, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct OpenedText {
    /// The text, with LF line ends unless they are mixed; None when the file is too big
    /// to edit or isn't text: its lines come from the line index, or the byte view.
    pub text: Option<String>,
    /// The encoding's name: `UTF-8`, `UTF-16LE`, `windows-1252`, `Shift_JIS`...
    pub encoding: String,
    pub bom: bool,
    pub eol: Eol,
    pub read_only: bool,
    /// Why it opened read-only, in a sentence.
    pub note: Option<String>,
    #[specta(type = u32)]
    pub size: u64,
    pub is_binary: bool,
    /// How the text indents (`detect_indent` decides whether the editor uses it).
    pub indent: Indent,
}

/// How much of a file says whether it's text, and which encoding and line ends it has
/// when it's too big to read whole.
const HEAD: u64 = 64 << 10;

/// `path` opened for the editor: whole as text when it is at most `bound_bytes` and
/// decodes cleanly; read-only, with the reason, when it is bigger (its lines then come
/// from a LineIndex), isn't text, or has bytes its encoding doesn't take.
pub fn open_text(path: &Path, bound_bytes: u64) -> io::Result<OpenedText> {
    use std::io::Read;
    let size = std::fs::metadata(path)?.len();
    if size > bound_bytes {
        let mut head = Vec::new();
        std::fs::File::open(path)?
            .take(HEAD)
            .read_to_end(&mut head)?;
        let d = detect(&head);
        let is_binary = looks_binary(&head, &d);
        return Ok(OpenedText {
            text: None,
            encoding: d.encoding.name().to_owned(),
            bom: d.bom,
            eol: detect_eol(&decode(&head, &d).0),
            read_only: true,
            note: Some(format!(
                "Opened read-only: it's larger than the {} MB editing limit.",
                bound_bytes >> 20
            )),
            size,
            is_binary,
            indent: Indent::Unknown,
        });
    }
    let bytes = std::fs::read(path)?;
    let d = detect(&bytes);
    let encoding = d.encoding.name().to_owned();
    if looks_binary(&bytes, &d) {
        return Ok(OpenedText {
            text: None,
            encoding,
            bom: false,
            eol: Eol::Lf,
            read_only: true,
            note: Some(
                "Opened read-only: it holds binary data, which the byte view (Ctrl+Shift+H) shows."
                    .to_owned(),
            ),
            size,
            is_binary: true,
            indent: Indent::Unknown,
        });
    }
    let (text, had_errors) = decode(&bytes, &d);
    let eol = detect_eol(&text);
    // The editor holds LF lines; a file of CRLF ones gets them back when saved.
    let text = if eol == Eol::CrLf {
        text.replace("\r\n", "\n")
    } else {
        text
    };
    let note = had_errors.then(|| {
        format!(
            "Opened read-only: some bytes aren't valid {encoding}, and saving would change them."
        )
    });
    Ok(OpenedText {
        encoding,
        bom: d.bom,
        eol,
        read_only: had_errors,
        note,
        size,
        is_binary: false,
        indent: detect_indent(&text),
        text: Some(text),
    })
}

/// A zero byte early on means binary, unless the file is UTF-16, whose Latin letters each
/// carry one.
fn looks_binary(bytes: &[u8], d: &Detected) -> bool {
    if d.encoding == encoding_rs::UTF_16LE || d.encoding == encoding_rs::UTF_16BE {
        return false;
    }
    let head = &bytes[..bytes.len().min(HEAD as usize)];
    head.contains(&0)
}

/// The bytes the editor writes for `text`: its line ends back to `eol` (mixed ones were
/// never changed), in `encoding`, with the mark when it had one.
pub fn prepare_save(
    text: &str,
    encoding: &str,
    bom: bool,
    eol: Eol,
) -> Result<Vec<u8>, EncodeError> {
    let encoding =
        encoding_named(encoding).ok_or_else(|| EncodeError::Unknown(encoding.to_owned()))?;
    let text: Cow<'_, str> = if eol == Eol::CrLf {
        Cow::Owned(text.replace('\n', "\r\n"))
    } else {
        Cow::Borrowed(text)
    };
    encode(&text, &Detected { encoding, bom })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    const BOUND: u64 = 64 << 20;

    fn utf16(text: &str, little: bool) -> Vec<u8> {
        text.encode_utf16()
            .flat_map(|u| {
                if little {
                    u.to_le_bytes()
                } else {
                    u.to_be_bytes()
                }
            })
            .collect()
    }

    fn fixtures() -> Vec<(&'static str, Vec<u8>)> {
        let japanese = "日本語のテキストです。これは文字コードの判定を試すための文章です。\nこんにちは、世界。今日はとても良い天気ですね。\n";
        let french = "Le café est très chaud, déjà prêt à boire.\r\nOù est la crème brûlée, s'il vous plaît?\r\n";
        vec![
            ("utf-8 lf", b"line one\nline two\n".to_vec()),
            ("utf-8 bom crlf", b"\xEF\xBB\xBFa\r\nb\r\n".to_vec()),
            (
                "utf-16le bom crlf",
                [vec![0xFF, 0xFE], utf16("Grüße\r\nzwei\r\n", true)].concat(),
            ),
            (
                "utf-16be bom lf",
                [vec![0xFE, 0xFF], utf16("hello\nworld\n", false)].concat(),
            ),
            (
                "windows-1252 crlf",
                encoding_rs::WINDOWS_1252.encode(french).0.into_owned(),
            ),
            (
                "shift_jis lf",
                encoding_rs::SHIFT_JIS.encode(japanese).0.into_owned(),
            ),
            ("utf-8 mixed", b"a\r\nb\nc\rd".to_vec()),
        ]
    }

    #[test]
    fn unchanged_save_is_byte_identical() {
        let d = tempfile::tempdir().unwrap();
        for (name, bytes) in fixtures() {
            let path = d.path().join("doc.txt");
            fs::write(&path, &bytes).unwrap();
            let opened = open_text(&path, BOUND).unwrap();
            assert!(
                !opened.read_only,
                "{name} opened read-only: {:?}",
                opened.note
            );
            let text = opened.text.expect(name);
            let saved = prepare_save(&text, &opened.encoding, opened.bom, opened.eol).unwrap();
            assert_eq!(saved, bytes, "{name} ({}) changed", opened.encoding);
        }
    }

    #[test]
    fn line_ends_arrive_as_lf_unless_mixed() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("crlf.txt");
        fs::write(&path, b"a\r\nb\r\n").unwrap();
        let opened = open_text(&path, BOUND).unwrap();
        assert_eq!(
            (opened.text.as_deref(), opened.eol),
            (Some("a\nb\n"), Eol::CrLf)
        );
        fs::write(&path, b"a\r\nb\n").unwrap();
        let opened = open_text(&path, BOUND).unwrap();
        assert_eq!(
            (opened.text.as_deref(), opened.eol),
            (Some("a\r\nb\n"), Eol::Mixed)
        );
    }

    #[test]
    fn a_files_indent_is_found_when_it_opens() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("main.rs");
        fs::write(&path, b"fn a() {\r\n  b();\r\n}\r\n").unwrap();
        assert_eq!(open_text(&path, BOUND).unwrap().indent, Indent::Spaces(2));
        fs::write(&path, b"fn a() {\n\tb();\n}\n").unwrap();
        assert_eq!(open_text(&path, BOUND).unwrap().indent, Indent::Tabs);
    }

    #[test]
    fn over_bound_opens_read_only_with_note() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("big.log");
        let file = fs::File::create(&path).unwrap();
        file.set_len(65 << 20).unwrap();
        drop(file);
        let opened = open_text(&path, BOUND).unwrap();
        assert!(opened.read_only);
        assert_eq!(opened.text, None);
        assert_eq!(
            opened.note.as_deref(),
            Some("Opened read-only: it's larger than the 64 MB editing limit.")
        );
    }

    #[test]
    fn bytes_that_dont_decode_open_read_only() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("broken.txt");
        // UTF-16 with a byte left over at the end: saving would change it.
        let mut odd = vec![0xFF, 0xFE];
        odd.extend(utf16("hello", true));
        odd.push(0x41);
        fs::write(&path, &odd).unwrap();
        let opened = open_text(&path, BOUND).unwrap();
        assert!(opened.read_only);
        assert_eq!(
            opened.note.as_deref(),
            Some(
                "Opened read-only: some bytes aren't valid UTF-16LE, and saving would change them."
            )
        );
        // NUL bytes that aren't UTF-16: binary, for the byte view.
        fs::write(&path, [0u8, 1, 2, 3, 0, 0, 0xFF, 0x10, 0, 7]).unwrap();
        let opened = open_text(&path, BOUND).unwrap();
        assert!(opened.is_binary && opened.read_only && opened.text.is_none());
    }
}

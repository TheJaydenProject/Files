//! A file opened for editing, and the bytes an edit saves as.

use std::borrow::Cow;
use std::io;
use std::path::Path;

use encoding_rs::Encoding;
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
    /// The file's last change when it was read (ms since 1970): with `size`, what a save
    /// checks to find the file changed by another program meanwhile.
    #[specta(type = u32)]
    pub modified_ms: i64,
    pub is_binary: bool,
    /// How the text indents (`detect_indent` decides whether the editor uses it).
    pub indent: Indent,
}

/// A file's last change in ms since 1970 (0 when Windows can't tell).
fn modified_ms(meta: &std::fs::Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// How much of a file says whether it's text, and which encoding and line ends it has
/// when it's too big to read whole.
const HEAD: u64 = 64 << 10;

/// `path` opened for the editor: whole as text when it is at most `bound_bytes` and
/// decodes cleanly; read-only, with the reason, when it is bigger (its lines then come
/// from a LineIndex), isn't text, or has bytes its encoding doesn't take.
pub fn open_text(path: &Path, bound_bytes: u64) -> io::Result<OpenedText> {
    open_text_as(path, bound_bytes, None)
}

/// The encoding of `bytes`: the one `forced` names (its mark taken when the bytes start
/// with it), or the one found.
fn encoding_of(bytes: &[u8], forced: Option<&'static Encoding>) -> Detected {
    match forced {
        Some(encoding) => Detected {
            encoding,
            bom: Encoding::for_bom(bytes).is_some_and(|(found, _)| found == encoding),
        },
        None => detect(bytes),
    }
}

/// `path` opened as open_text opens it, but in the encoding named (Reopen with
/// encoding…) when one is; a name no encoding has is refused.
pub fn open_text_as(
    path: &Path,
    bound_bytes: u64,
    encoding: Option<&str>,
) -> io::Result<OpenedText> {
    use std::io::Read;
    let forced = match encoding {
        Some(name) => Some(encoding_named(name).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Files doesn't know the encoding “{name}”"),
            )
        })?),
        None => None,
    };
    let meta = std::fs::metadata(path)?;
    let size = meta.len();
    let modified_ms = modified_ms(&meta);
    if size > bound_bytes {
        let mut head = Vec::new();
        std::fs::File::open(path)?
            .take(HEAD)
            .read_to_end(&mut head)?;
        let d = encoding_of(&head, forced);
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
            modified_ms,
            is_binary,
            indent: Indent::Unknown,
        });
    }
    let bytes = std::fs::read(path)?;
    let d = encoding_of(&bytes, forced);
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
            modified_ms,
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
    // A clean decode isn't enough: some encodings read bytes their encoder writes
    // otherwise (Shift_JIS ED 40 comes back FA 5C), so saving such a text, even
    // unchanged, would change the file (final review I4).
    let note = if had_errors {
        Some(format!(
            "Opened read-only: some bytes aren't valid {encoding}, and saving would change them."
        ))
    } else if !saves_back(&bytes, &text, &d, eol) {
        Some(format!(
            "Opened read-only: saving it in {encoding} wouldn't give back the same bytes."
        ))
    } else {
        None
    };
    Ok(OpenedText {
        encoding,
        bom: d.bom,
        eol,
        read_only: note.is_some(),
        note,
        size,
        modified_ms,
        is_binary: false,
        indent: detect_indent(&text),
        text: Some(text),
    })
}

/// The most a window can hold as one text: a JavaScript string holds about 512 million
/// characters, and the text crosses to the window as JSON, so bigger files open read-only
/// in the big-file view whatever `[editor] bound` says (it goes up to 1024 MB).
const HOLD_LIMIT: u64 = 256 << 20;

/// The most the editor holds as text: `[editor] bound`, up to what a window can hold.
pub fn editing_limit(bound_bytes: u64) -> u64 {
    bound_bytes.min(HOLD_LIMIT)
}

/// Whether `text`, saved in `d`'s encoding with `eol` line ends, gives back `bytes`.
fn saves_back(bytes: &[u8], text: &str, d: &Detected, eol: Eol) -> bool {
    prepare_save(text, d.encoding.name(), d.bom, eol).is_ok_and(|out| out == bytes)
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
    fn a_text_that_wouldnt_save_back_the_same_opens_read_only() {
        use encoding_rs::{BIG5, EUC_JP, GBK, SHIFT_JIS};
        let japanese = "日本語のテキストです。これは文字コードの判定を試すための文章です。";
        let with = |encoding: &'static encoding_rs::Encoding, text: &str, tail: &[u8]| {
            [encoding.encode(text).0.into_owned(), tail.to_vec()].concat()
        };
        // Each decodes cleanly, but its encoder writes other bytes for it, or none.
        let cases = [
            (
                "Shift_JIS ED 40",
                SHIFT_JIS,
                with(SHIFT_JIS, japanese, &[0xED, 0x40]),
            ),
            (
                "Big5 A2 A4",
                BIG5,
                with(BIG5, "繁體中文的文字", &[0xA2, 0xA4]),
            ),
            (
                "GB18030 A2 E3 read as GBK",
                GBK,
                with(GBK, "简体中文的文字", &[0xA2, 0xE3]),
            ),
            (
                "EUC-JP JIS X 0212",
                EUC_JP,
                with(EUC_JP, japanese, &[0x8F, 0xB0, 0xA1]),
            ),
            (
                "GB18030 four bytes read as GBK",
                GBK,
                with(GBK, "简体中文", &[0x81, 0x30, 0x81, 0x30]),
            ),
        ];
        for (name, encoding, bytes) in cases {
            let d = Detected {
                encoding,
                bom: false,
            };
            let (text, had_errors) = decode(&bytes, &d);
            assert!(!had_errors, "{name} decodes cleanly");
            assert!(
                !saves_back(&bytes, &text, &d, Eol::Lf),
                "{name} saves back the same"
            );
        }
        // Ordinary text does save back the same.
        let plain = SHIFT_JIS.encode(japanese).0.into_owned();
        let d = Detected {
            encoding: SHIFT_JIS,
            bom: false,
        };
        assert!(saves_back(&plain, &decode(&plain, &d).0, &d, Eol::Lf));
        // Opened, such a file is read-only and says why.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.txt");
        fs::write(&path, with(SHIFT_JIS, &japanese.repeat(4), &[0xED, 0x40])).unwrap();
        let opened = open_text(&path, BOUND).unwrap();
        assert_eq!(opened.encoding, "Shift_JIS");
        assert!(opened.read_only);
        assert_eq!(
            opened.note.as_deref(),
            Some("Opened read-only: saving it in Shift_JIS wouldn't give back the same bytes.")
        );
    }

    #[test]
    fn a_file_reopens_in_the_encoding_asked_for() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("cafe.txt");
        fs::write(&path, "café\n").unwrap();
        let as_1252 = open_text_as(&path, BOUND, Some("windows-1252")).unwrap();
        assert_eq!(as_1252.encoding, "windows-1252");
        assert_eq!(as_1252.text.as_deref(), Some("cafÃ©\n"));
        let as_utf8 = open_text_as(&path, BOUND, Some("utf-8")).unwrap();
        assert_eq!(as_utf8.text.as_deref(), Some("café\n"));
        let unknown = open_text_as(&path, BOUND, Some("klingon")).unwrap_err();
        assert_eq!(unknown.kind(), io::ErrorKind::InvalidInput);
        assert!(unknown.to_string().contains("klingon"), "{unknown}");
    }

    #[test]
    fn the_editing_limit_stays_below_what_a_window_can_hold() {
        assert_eq!(editing_limit(64 << 20), 64 << 20);
        // A JavaScript string can't hold a gigabyte: bigger texts open read-only.
        assert_eq!(editing_limit(1024 << 20), 256 << 20);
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

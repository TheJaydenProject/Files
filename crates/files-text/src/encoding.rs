//! Which encoding a file's bytes are in, and the way back to the same bytes.

use encoding_rs::{EncoderResult, Encoding, UTF_8, UTF_16BE, UTF_16LE};

/// A file's encoding, and whether it starts with a byte order mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Detected {
    pub encoding: &'static Encoding,
    pub bom: bool,
}

/// Why text can't be saved as asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodeError {
    /// The encoding has no bytes for this character (the first such one).
    Unmappable {
        encoding: &'static str,
        character: char,
    },
    /// A name no encoding has.
    Unknown(String),
}

impl std::fmt::Display for EncodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unmappable {
                encoding,
                character,
            } => write!(f, "“{character}” can't be written in {encoding}"),
            Self::Unknown(name) => write!(f, "Files doesn't know the encoding “{name}”"),
        }
    }
}

impl std::error::Error for EncodeError {}

/// How much of a file the guesses look at.
const SAMPLE: usize = 64 << 10;

/// The encoding of `bytes`: from a byte order mark when there is one; else UTF-16 when
/// every other byte is zero, UTF-8 when the bytes are valid UTF-8, and chardetng's guess
/// for the rest.
pub fn detect(bytes: &[u8]) -> Detected {
    if let Some((encoding, _)) = Encoding::for_bom(bytes) {
        return Detected {
            encoding,
            bom: true,
        };
    }
    let sample = &bytes[..bytes.len().min(SAMPLE)];
    if let Some(encoding) = utf16_without_bom(sample) {
        return Detected {
            encoding,
            bom: false,
        };
    }
    if Encoding::utf8_valid_up_to(bytes) == bytes.len() {
        return Detected {
            encoding: UTF_8,
            bom: false,
        };
    }
    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(sample, sample.len() == bytes.len());
    Detected {
        encoding: detector.guess(None, true),
        bom: false,
    }
}

/// UTF-16 with no mark: in text of mostly Latin letters, one byte of each pair is zero.
fn utf16_without_bom(sample: &[u8]) -> Option<&'static Encoding> {
    let pairs = sample.len() / 2;
    if pairs < 2 {
        return None;
    }
    let (mut first_zero, mut second_zero) = (0usize, 0usize);
    for [first, second] in sample.as_chunks::<2>().0 {
        first_zero += usize::from(*first == 0);
        second_zero += usize::from(*second == 0);
    }
    let is_most = |n: usize| n * 10 >= pairs * 7;
    let is_few = |n: usize| n * 20 <= pairs;
    if is_most(second_zero) && is_few(first_zero) {
        Some(UTF_16LE)
    } else if is_most(first_zero) && is_few(second_zero) {
        Some(UTF_16BE)
    } else {
        None
    }
}

/// The byte order mark's length for `encoding`.
fn bom_len(encoding: &'static Encoding) -> usize {
    if encoding == UTF_8 { 3 } else { 2 }
}

/// `bytes` as text, and whether some of them weren't valid in the encoding (each such
/// run became U+FFFD, so saving would change them).
pub fn decode(bytes: &[u8], d: &Detected) -> (String, bool) {
    let body = if d.bom {
        bytes.get(bom_len(d.encoding)..).unwrap_or_default()
    } else {
        bytes
    };
    let (text, had_errors) = d.encoding.decode_without_bom_handling(body);
    (text.into_owned(), had_errors)
}

/// `text` in the encoding, with its mark when it had one. Never writes a stand-in: a
/// character the encoding lacks is refused (encoding_rs would write `&#NNNN;`).
pub fn encode(text: &str, d: &Detected) -> Result<Vec<u8>, EncodeError> {
    let mut out = Vec::with_capacity(text.len() + 3);
    if d.encoding == UTF_16LE || d.encoding == UTF_16BE {
        // encoding_rs decodes UTF-16 but encodes it as UTF-8, so it's done here.
        let little = d.encoding == UTF_16LE;
        if d.bom {
            out.extend_from_slice(if little { &[0xFF, 0xFE] } else { &[0xFE, 0xFF] });
        }
        for unit in text.encode_utf16() {
            out.extend_from_slice(&if little {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        return Ok(out);
    }
    if d.encoding == UTF_8 {
        if d.bom {
            out.extend_from_slice(b"\xEF\xBB\xBF");
        }
        out.extend_from_slice(text.as_bytes());
        return Ok(out);
    }
    let mut encoder = d.encoding.new_encoder();
    let mut rest = text;
    let mut buffer = vec![0u8; text.len().saturating_mul(2).max(64)];
    loop {
        let (result, read, written) =
            encoder.encode_from_utf8_without_replacement(rest, &mut buffer, true);
        out.extend_from_slice(&buffer[..written]);
        rest = &rest[read..];
        match result {
            EncoderResult::InputEmpty => return Ok(out),
            EncoderResult::OutputFull => buffer.resize(buffer.len() * 2, 0),
            EncoderResult::Unmappable(character) => {
                return Err(EncodeError::Unmappable {
                    encoding: d.encoding.name(),
                    character,
                });
            }
        }
    }
}

/// The encoding a name (or any of its labels) stands for.
pub fn encoding_named(name: &str) -> Option<&'static Encoding> {
    Encoding::for_label(name.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16le(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn utf16le_bom_detected() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(utf16le("hi there"));
        let d = detect(&bytes);
        assert_eq!((d.encoding, d.bom), (encoding_rs::UTF_16LE, true));
        assert_eq!(decode(&bytes, &d), ("hi there".to_owned(), false));
        // Without a mark, the zero byte after each ASCII letter still says UTF-16 LE.
        let d = detect(&utf16le("plain words, no mark"));
        assert_eq!((d.encoding, d.bom), (encoding_rs::UTF_16LE, false));
    }

    #[test]
    fn windows_1252_detected() {
        let text =
            "Le café est très chaud, déjà prêt à boire. Où est la crème brûlée, s'il vous plaît?";
        let (bytes, _, unmappable) = encoding_rs::WINDOWS_1252.encode(text);
        assert!(!unmappable);
        let d = detect(&bytes);
        assert_eq!((d.encoding, d.bom), (encoding_rs::WINDOWS_1252, false));
        assert_eq!(decode(&bytes, &d), (text.to_owned(), false));
    }

    #[test]
    fn utf8_with_and_without_bom() {
        let d = detect("naïve ünïcödé".as_bytes());
        assert_eq!((d.encoding, d.bom), (encoding_rs::UTF_8, false));
        let d = detect(b"\xEF\xBB\xBFmarked");
        assert_eq!((d.encoding, d.bom), (encoding_rs::UTF_8, true));
        assert_eq!(decode(b"\xEF\xBB\xBFmarked", &d).0, "marked");
    }

    #[test]
    fn text_an_encoding_lacks_is_refused_not_written_as_entities() {
        let d = Detected {
            encoding: encoding_rs::WINDOWS_1252,
            bom: false,
        };
        let refused = encode("price: 5€ 中", &d).unwrap_err();
        assert_eq!(
            refused,
            EncodeError::Unmappable {
                encoding: "windows-1252",
                character: '中'
            }
        );
        assert_eq!(refused.to_string(), "“中” can't be written in windows-1252");
    }
}

//! The editor's inspector (Alt+I, DESIGN Part II "Text editor"): what a file's bytes
//! look like: format, encoding guesses, frequent words, PGP armor, protobuf.

use std::collections::HashMap;
use std::path::PathBuf;

use encoding_rs::{
    BIG5, EUC_KR, Encoding, GBK, SHIFT_JIS, UTF_8, UTF_16BE, UTF_16LE, WINDOWS_1251, WINDOWS_1252,
};
use prost_reflect::text_format::FormatOptions;
use prost_reflect::{DescriptorPool, DynamicMessage};
use serde::Serialize;

use crate::encoding::detect;

/// How many encoding guesses and words the inspector lists.
const GUESSES: usize = 5;
const TOP_WORDS: usize = 20;
/// Words shorter than this are left out of the count ("a", "of", "0x").
const WORD_MIN: usize = 3;

/// What the inspector found in some bytes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub format: Option<String>,
    pub encodings: Vec<(String, f32)>,
    pub top_words: Vec<(String, u32)>,
    pub pgp_armor: bool,
    pub protobuf: Option<String>,
    pub problems: Vec<String>,
}

/// Looks at `bytes` (a file's first part); `descriptors` are `.desc` files (protobuf
/// FileDescriptorSets) to decode protobuf with.
pub fn inspect(bytes: &[u8], descriptors: &[PathBuf]) -> Inspection {
    let mut problems = Vec::new();
    let guesses = encoding_guesses(bytes);
    let best = guesses.first().map_or(UTF_8, |(encoding, _)| *encoding);
    let text = decode_for_reading(best, bytes);
    let protobuf =
        load_descriptors(descriptors, &mut problems).and_then(|pool| decode_protobuf(&pool, bytes));
    Inspection {
        format: crate::recognize(bytes).map(str::to_owned),
        encodings: guesses
            .into_iter()
            .map(|(encoding, score)| (encoding.name().to_owned(), score))
            .collect(),
        top_words: top_words(&text),
        pgp_armor: has_pgp_armor(&text),
        protobuf,
        problems,
    }
}

/// The encodings `bytes` read as, best first, with the share of characters that came
/// out as text. UTF-16 is a guess only when its BOM or zero bytes say so: any even run of
/// bytes "decodes" as UTF-16.
fn encoding_guesses(bytes: &[u8]) -> Vec<(&'static Encoding, f32)> {
    let detected = detect(bytes).encoding;
    let mut candidates = vec![detected];
    for encoding in [
        UTF_8,
        WINDOWS_1252,
        SHIFT_JIS,
        GBK,
        EUC_KR,
        BIG5,
        WINDOWS_1251,
    ] {
        if !candidates.contains(&encoding) {
            candidates.push(encoding);
        }
    }
    candidates.retain(|e| (*e != UTF_16LE && *e != UTF_16BE) || *e == detected);
    let mut scored: Vec<(&'static Encoding, f32)> = candidates
        .into_iter()
        .map(|encoding| (encoding, text_share(encoding, bytes)))
        .filter(|(_, score)| *score > 0.0)
        .collect();
    // Stable: on a tie the detected encoding stays first.
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));
    scored.truncate(GUESSES);
    scored
}

/// The share of characters that decode as text: not a replacement character, and not a
/// control character other than tab, line feed, carriage return and form feed.
fn text_share(encoding: &'static Encoding, bytes: &[u8]) -> f32 {
    let (text, _) = encoding.decode_without_bom_handling(bytes);
    let (mut total, mut good) = (0u32, 0u32);
    for c in text.chars() {
        total += 1;
        let is_text =
            c != '\u{fffd}' && (!c.is_control() || matches!(c, '\t' | '\n' | '\r' | '\u{c}'));
        good += u32::from(is_text);
    }
    if total == 0 {
        0.0
    } else {
        // Two decimals: a share, not a measurement.
        ((good as f32 / total as f32) * 100.0).round() / 100.0
    }
}

fn decode_for_reading(encoding: &'static Encoding, bytes: &[u8]) -> String {
    let body = Encoding::for_bom(bytes)
        .filter(|(bom, _)| *bom == encoding)
        .map_or(bytes, |(_, len)| &bytes[len..]);
    encoding.decode_without_bom_handling(body).0.into_owned()
}

/// The most frequent words (letters, digits and `_`, at least one letter), most first.
fn top_words(text: &str) -> Vec<(String, u32)> {
    let mut counts: HashMap<String, u32> = HashMap::new();
    for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        if word.chars().count() >= WORD_MIN && word.chars().any(char::is_alphabetic) {
            *counts.entry(word.to_lowercase()).or_default() += 1;
        }
    }
    let mut words: Vec<(String, u32)> = counts.into_iter().collect();
    words.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    words.truncate(TOP_WORDS);
    words
}

/// A line that opens OpenPGP armor (`-----BEGIN PGP MESSAGE-----`, signatures, keys).
fn has_pgp_armor(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim_end();
        line.starts_with("-----BEGIN PGP ") && line.ends_with("-----") && line.len() > 20
    })
}

/// The descriptor sets as one pool; a file that can't be read or parsed is a problem.
fn load_descriptors(paths: &[PathBuf], problems: &mut Vec<String>) -> Option<DescriptorPool> {
    if paths.is_empty() {
        return None;
    }
    let mut pool = DescriptorPool::new();
    for path in paths {
        let added = std::fs::read(path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| {
                pool.decode_file_descriptor_set(bytes.as_slice())
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = added {
            problems.push(format!("“{}”: {e}", path.display()));
        }
    }
    Some(pool)
}

/// The pool's message that `bytes` decode as with no unknown fields, the one setting the
/// most fields, as its name and then its text format.
fn decode_protobuf(pool: &DescriptorPool, bytes: &[u8]) -> Option<String> {
    let mut best: Option<(usize, String)> = None;
    for message in pool.all_messages() {
        let Ok(decoded) = DynamicMessage::decode(message.clone(), bytes) else {
            continue;
        };
        // Bytes that parse only as fields the message doesn't have aren't that message.
        if decoded.unknown_fields().next().is_some() {
            continue;
        }
        let set = decoded.fields().count();
        if set == 0 || best.as_ref().is_some_and(|(most, _)| set <= *most) {
            continue;
        }
        let text = decoded.to_text_format_with_options(&FormatOptions::new().pretty(true));
        best = Some((set, format!("{}\n{text}", message.full_name())));
    }
    best.map(|(_, text)| text)
}

#[cfg(test)]
mod tests {
    use prost_reflect::prost::Message as _;
    use prost_reflect::prost_types::{
        DescriptorProto, FieldDescriptorProto, FileDescriptorProto, FileDescriptorSet,
        field_descriptor_proto::{Label, Type},
    };

    use super::*;

    /// A descriptor set for `package demo; message Point { int32 x = 1; int32 y = 2;
    /// string label = 3; }`, built here rather than by protoc.
    fn point_descriptor_set() -> Vec<u8> {
        let field = |name: &str, number: i32, kind: Type| FieldDescriptorProto {
            name: Some(name.into()),
            number: Some(number),
            label: Some(Label::Optional as i32),
            r#type: Some(kind as i32),
            json_name: Some(name.into()),
            ..Default::default()
        };
        FileDescriptorSet {
            file: vec![FileDescriptorProto {
                name: Some("demo.proto".into()),
                package: Some("demo".into()),
                syntax: Some("proto3".into()),
                message_type: vec![DescriptorProto {
                    name: Some("Point".into()),
                    field: vec![
                        field("x", 1, Type::Int32),
                        field("y", 2, Type::Int32),
                        field("label", 3, Type::String),
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            }],
        }
        .encode_to_vec()
    }

    #[test]
    fn detects_pgp_armor() {
        let message =
            b"-----BEGIN PGP MESSAGE-----\n\nhQEMA0XyZ\n=abcd\n-----END PGP MESSAGE-----\n";
        assert!(inspect(message, &[]).pgp_armor);
        let signed = b"-----BEGIN PGP SIGNED MESSAGE-----\r\nHash: SHA256\r\n\r\nhello\r\n-----BEGIN PGP SIGNATURE-----\r\n\r\niQEz\r\n-----END PGP SIGNATURE-----\r\n";
        assert!(inspect(signed, &[]).pgp_armor);
        // Words about armor aren't armor.
        assert!(!inspect(b"a line -----BEGIN PGP MESSAGE----- starts it", &[]).pgp_armor);
        assert!(!inspect(b"plain text", &[]).pgp_armor);
    }

    #[test]
    fn decodes_protobuf_with_a_descriptor() {
        let d = tempfile::tempdir().unwrap();
        let desc = d.path().join("demo.desc");
        std::fs::write(&desc, point_descriptor_set()).unwrap();
        // x: 3, y: 4, label: "hi"
        let message = [0x08, 0x03, 0x10, 0x04, 0x1a, 0x02, b'h', b'i'];
        let found = inspect(&message, std::slice::from_ref(&desc))
            .protobuf
            .expect("decoded");
        assert!(found.starts_with("demo.Point"), "{found}");
        for part in ["x: 3", "y: 4", "label: \"hi\""] {
            assert!(found.contains(part), "{part} in {found}");
        }
        // Bytes that aren't such a message aren't shown as one.
        assert_eq!(
            inspect(b"\xff\xff\xff\xff", std::slice::from_ref(&desc)).protobuf,
            None
        );
        // A descriptor file that can't be read is told, not skipped.
        let missing = inspect(&message, &[d.path().join("nope.desc")]);
        assert_eq!(missing.protobuf, None);
        assert_eq!(missing.problems.len(), 1, "{:?}", missing.problems);
        assert!(missing.problems[0].contains("nope.desc"));
    }

    #[test]
    fn guesses_encodings_and_counts_words() {
        let mut utf16 = vec![0xff, 0xfe];
        for unit in "hello hello world".encode_utf16() {
            utf16.extend(unit.to_le_bytes());
        }
        let seen = inspect(&utf16, &[]);
        assert_eq!(seen.encodings[0].0, "UTF-16LE");
        assert_eq!(seen.top_words[0], ("hello".to_string(), 2));
        let plain = inspect(b"one two two three three three", &[]);
        assert_eq!(plain.encodings[0], ("UTF-8".to_string(), 1.0));
        assert_eq!(
            plain.top_words,
            [
                ("three".to_string(), 3),
                ("two".to_string(), 2),
                ("one".to_string(), 1)
            ]
        );
        // Bytes that aren't text in any encoding score low.
        let noise: Vec<u8> = (0..=255u8).cycle().take(1024).collect();
        assert!(inspect(&noise, &[]).encodings.iter().all(|(_, s)| *s < 0.9));
        assert_eq!(
            inspect(b"\x1f\x8b\x08\x00", &[]).format.as_deref(),
            Some("gz")
        );
    }
}

//! The byte view's Copy as… (Part II "Text editor window"): a selection as paste-ready
//! literals.

use serde::Deserialize;

/// The forms Copy as… writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub enum CopyAs {
    Hex,
    CArray,
    RustArray,
    PythonBytes,
    Base64,
    TextColumn,
}

/// `bytes` written as `form`; `upper` is the byte view's upper-case hex (`bytesupper`).
pub fn copy_as(bytes: &[u8], form: CopyAs, upper: bool) -> String {
    use base64::Engine as _;
    let hex = |b: u8| {
        if upper {
            format!("{b:02X}")
        } else {
            format!("{b:02x}")
        }
    };
    let listed = |prefix: &str| {
        bytes
            .iter()
            .map(|&b| format!("{prefix}{}", hex(b)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    match form {
        CopyAs::Hex => bytes.iter().map(|&b| hex(b)).collect::<Vec<_>>().join(" "),
        CopyAs::CArray => format!("{{ {} }}", listed("0x")),
        CopyAs::RustArray => format!("[{}]", listed("0x")),
        CopyAs::PythonBytes => {
            let mut out = String::from("b\"");
            for &b in bytes {
                match b {
                    b'"' => out.push_str("\\\""),
                    b'\\' => out.push_str("\\\\"),
                    b'\n' => out.push_str("\\n"),
                    b'\r' => out.push_str("\\r"),
                    b'\t' => out.push_str("\\t"),
                    0x20..=0x7E => out.push(char::from(b)),
                    _ => out.push_str(&format!("\\x{b:02x}")),
                }
            }
            out.push('"');
            out
        }
        CopyAs::Base64 => base64::engine::general_purpose::STANDARD.encode(bytes),
        CopyAs::TextColumn => bytes
            .iter()
            .map(|&b| {
                if (0x20..=0x7E).contains(&b) {
                    char::from(b)
                } else {
                    '.'
                }
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_as_forms() {
        let bytes = [0x41, 0xff];
        assert_eq!(copy_as(&bytes, CopyAs::Hex, true), "41 FF");
        assert_eq!(copy_as(&bytes, CopyAs::Hex, false), "41 ff");
        assert_eq!(copy_as(&bytes, CopyAs::CArray, false), "{ 0x41, 0xff }");
        assert_eq!(copy_as(&bytes, CopyAs::RustArray, false), "[0x41, 0xff]");
        assert_eq!(copy_as(&bytes, CopyAs::PythonBytes, false), r#"b"A\xff""#);
        assert_eq!(copy_as(&bytes, CopyAs::Base64, false), "Qf8=");
        assert_eq!(copy_as(&bytes, CopyAs::TextColumn, false), "A.");
        // Python's own escapes for a quote, a backslash and the common controls.
        assert_eq!(
            copy_as(b"\"\\\n\t\0", CopyAs::PythonBytes, false),
            r#"b"\"\\\n\t\x00""#
        );
    }
}

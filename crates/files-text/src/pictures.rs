//! Pictures inside JSON (Part II "Text editor": base64 payloads that decode to images are
//! drawn as pictures, with their path on top).

use serde::Serialize;

/// A picture a string holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct FoundPicture {
    /// `image/png`, `image/jpeg`, `image/gif` or `image/webp`.
    pub mime: String,
    pub width: u32,
    pub height: u32,
    /// The decoded picture's size in bytes.
    pub bytes: u32,
}

/// Strings shorter than this hold no picture worth drawing.
const SHORTEST: usize = 32;

/// The picture a JSON string holds: base64 (or a `data:` URL's) whose decoded bytes start
/// as a PNG, JPEG, GIF or WebP does; its size read from its header.
pub fn find_pictures(value: &str) -> Option<FoundPicture> {
    use base64::Engine as _;
    let text = value.trim();
    let data = match text.strip_prefix("data:") {
        Some(rest) => rest.split_once(";base64,")?.1,
        None => text,
    };
    if data.len() < SHORTEST {
        return None;
    }
    let is_base64 = data.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_' | b'\r' | b'\n')
    });
    if !is_base64 {
        return None;
    }
    let compact: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&compact)
        .or_else(|_| base64::engine::general_purpose::URL_SAFE.decode(&compact))
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(&compact))
        .ok()?;
    let (mime, width, height) = header_size(&bytes)?;
    Some(FoundPicture {
        mime: mime.to_owned(),
        width,
        height,
        bytes: u32::try_from(bytes.len()).unwrap_or(u32::MAX),
    })
}

fn u16_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_be_bytes([
        *b.get(at)?,
        *b.get(at + 1)?,
    ])))
}

fn u16_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from(u16::from_le_bytes([
        *b.get(at)?,
        *b.get(at + 1)?,
    ])))
}

fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u24_le(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes([
        *b.get(at)?,
        *b.get(at + 1)?,
        *b.get(at + 2)?,
        0,
    ]))
}

/// A picture's kind and size from its first bytes.
fn header_size(b: &[u8]) -> Option<(&'static str, u32, u32)> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.get(12..16) == Some(b"IHDR") {
        return Some(("image/png", u32_be(b, 16)?, u32_be(b, 20)?));
    }
    if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        return Some(("image/gif", u16_le(b, 6)?, u16_le(b, 8)?));
    }
    if b.starts_with(&[0xFF, 0xD8]) {
        return jpeg_size(b).map(|(w, h)| ("image/jpeg", w, h));
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        let size = match b.get(12..16)? {
            b"VP8 " if b.get(23..26) == Some(&[0x9D, 0x01, 0x2A]) => {
                (u16_le(b, 26)? & 0x3FFF, u16_le(b, 28)? & 0x3FFF)
            }
            b"VP8L" if b.get(20) == Some(&0x2F) => {
                let bits = u32::from_le_bytes(b.get(21..25)?.try_into().ok()?);
                ((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1)
            }
            b"VP8X" => (u24_le(b, 24)? + 1, u24_le(b, 27)? + 1),
            _ => return None,
        };
        return Some(("image/webp", size.0, size.1));
    }
    None
}

/// A JPEG's size, from its first start-of-frame segment.
fn jpeg_size(b: &[u8]) -> Option<(u32, u32)> {
    let mut at = 2;
    while at + 3 < b.len() {
        if b[at] != 0xFF {
            at += 1;
            continue;
        }
        let marker = b[at + 1];
        let is_frame = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_frame {
            return Some((u16_be(b, at + 7)?, u16_be(b, at + 5)?));
        }
        // Markers that carry no length: SOI, EOI, RST0 to RST7, TEM, and fill bytes.
        if matches!(marker, 0x01 | 0xD0..=0xD9 | 0xFF) {
            at += if marker == 0xFF { 1 } else { 2 };
            continue;
        }
        at += 2 + usize::try_from(u16_be(b, at + 2)?).ok()?;
    }
    None
}

/// A size as Explorer shows it: three figures in the first unit below 999.5 (1,024s).
fn size_text(bytes: u32) -> String {
    if bytes < 1024 {
        return if bytes == 1 {
            "1 byte".to_owned()
        } else {
            format!("{bytes} bytes")
        };
    }
    let units = ["KB", "MB", "GB"];
    let mut divisor = 1024.0;
    let mut unit = 0;
    while f64::from(bytes) / divisor >= 999.5 && unit < units.len() - 1 {
        divisor *= 1024.0;
        unit += 1;
    }
    let value = f64::from(bytes) / divisor;
    let text = if (value * 100.0).round() < 1000.0 {
        format!("{value:.2}")
    } else if (value * 10.0).round() < 1000.0 {
        format!("{value:.1}")
    } else {
        format!("{value:.0}")
    };
    format!("{text} {}", units[unit])
}

/// The label over a picture in the tree (Part II):
/// `26.data.object.0.image.data - JPEG 512x233, 18.9 KB`.
pub fn picture_label(path: &str, picture: &FoundPicture) -> String {
    let kind = match picture.mime.as_str() {
        "image/png" => "PNG",
        "image/jpeg" => "JPEG",
        "image/gif" => "GIF",
        "image/webp" => "WebP",
        other => other,
    };
    format!(
        "{path} - {kind} {}x{}, {}",
        picture.width,
        picture.height,
        size_text(picture.bytes)
    )
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;

    use super::*;

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    /// A JPEG's start with a baseline frame of `width` x `height`, padded to `size` bytes.
    fn jpeg(width: u16, height: u16, size: usize) -> Vec<u8> {
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        bytes.extend_from_slice(b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0");
        bytes.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08]);
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.resize(size, 0);
        bytes
    }

    #[test]
    fn picture_label_format() {
        let found = find_pictures(&b64(&jpeg(512, 233, 19_354))).unwrap();
        assert_eq!(
            found,
            FoundPicture {
                mime: "image/jpeg".into(),
                width: 512,
                height: 233,
                bytes: 19_354
            }
        );
        assert_eq!(
            picture_label("26.data.object.0.image.data", &found),
            "26.data.object.0.image.data - JPEG 512x233, 18.9 KB"
        );
    }

    #[test]
    fn png_gif_and_webp_are_known_by_their_first_bytes() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        png.resize(100, 0);
        let found = find_pictures(&b64(&png)).unwrap();
        assert_eq!(
            (found.mime.as_str(), found.width, found.height),
            ("image/png", 640, 480)
        );
        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&32u16.to_le_bytes());
        gif.extend_from_slice(&16u16.to_le_bytes());
        gif.resize(64, 0);
        let found = find_pictures(&b64(&gif)).unwrap();
        assert_eq!(
            (found.mime.as_str(), found.width, found.height),
            ("image/gif", 32, 16)
        );
        // WebP, lossy (VP8): the size sits after the frame's start code.
        let mut webp = b"RIFF\0\0\0\0WEBPVP8 \0\0\0\0\0\0\0\x9d\x01\x2a".to_vec();
        webp.extend_from_slice(&300u16.to_le_bytes());
        webp.extend_from_slice(&200u16.to_le_bytes());
        webp.resize(80, 0);
        let found = find_pictures(&b64(&webp)).unwrap();
        assert_eq!(
            (found.mime.as_str(), found.width, found.height),
            ("image/webp", 300, 200)
        );
    }

    #[test]
    fn text_that_isnt_a_picture_is_none() {
        assert_eq!(find_pictures("hello world"), None);
        assert_eq!(
            find_pictures(&b64(b"just some bytes, not a picture at all")),
            None
        );
        // A data: URL's picture counts too.
        let url = format!("data:image/jpeg;base64,{}", b64(&jpeg(4, 3, 200)));
        assert_eq!(
            find_pictures(&url).map(|p| (p.width, p.height)),
            Some((4, 3))
        );
    }
}

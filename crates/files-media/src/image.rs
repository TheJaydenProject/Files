//! Which pictures the window shows itself and which WIC turns into PNG first.

use std::path::Path;

const NATIVE: [&str; 10] = [
    "png", "jpg", "jpeg", "jfif", "gif", "webp", "bmp", "ico", "svg", "avif",
];

// Kinds Windows reads with its own codecs (some from the Store); not Photoshop's, which
// no Windows codec reads, so its own app keeps opening it.
const TRANSCODED: [&str; 21] = [
    "heic", "heif", "hif", "tif", "tiff", "jxl", "jxr", "wdp", "dds",
    // Camera raw, which Windows' Raw Image Extension reads.
    "cr2", "cr3", "nef", "nrw", "arw", "dng", "orf", "rw2", "raf", "srw", "pef", "x3f",
];

fn is_one_of(ext: &str, list: &[&str]) -> bool {
    list.iter().any(|known| known.eq_ignore_ascii_case(ext))
}

/// What WebView2 draws itself in an `<img>`.
pub fn shows_natively(ext: &str) -> bool {
    is_one_of(ext, &NATIVE)
}

/// Kinds the window can't draw, which WIC reads when a codec is installed: HEIC and
/// HEIF, TIFF, camera raw, JPEG XL.
pub fn needs_transcode(ext: &str) -> bool {
    is_one_of(ext, &TRANSCODED)
}

/// A picture the viewer opens: one the window draws, or one WIC may read.
pub fn is_picture(ext: &str) -> bool {
    shows_natively(ext) || needs_transcode(ext)
}

/// Every kind the viewer opens, without the dot: what Files offers Windows to open.
pub fn picture_extensions() -> Vec<&'static str> {
    NATIVE.iter().chain(TRANSCODED.iter()).copied().collect()
}

/// A JPEG whose frame header says four components (CMYK), which WebView2 draws with
/// wrong colours; `head` is the file's start.
pub fn is_cmyk_jpeg(head: &[u8]) -> bool {
    if !head.starts_with(&[0xFF, 0xD8]) {
        return false;
    }
    // Segments after SOI: FF, a marker, then a big-endian length that counts itself.
    let mut at = 2;
    while let [0xFF, marker, len_hi, len_lo, ..] = head[at.min(head.len())..] {
        let len = usize::from(u16::from_be_bytes([len_hi, len_lo]));
        // SOF0..SOF15 hold the frame header, but C4, C8 and CC aren't frames.
        let is_frame = (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker);
        if is_frame {
            // Length (2), precision (1), height (2), width (2), then components.
            return head.get(at + 9) == Some(&4);
        }
        if len < 2 {
            return false;
        }
        at += 2 + len;
    }
    false
}

/// How much of a JPEG's start is read for its frame header.
const JPEG_HEAD: usize = 64 * 1024;

/// Whether the file at `path` goes through WIC: by its kind, or, for a JPEG, by its
/// header.
pub fn needs_transcode_file(path: &Path) -> bool {
    use std::io::Read;
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    if needs_transcode(&ext) {
        return true;
    }
    if !is_one_of(&ext, &["jpg", "jpeg", "jfif"]) {
        return false;
    }
    let mut head = Vec::with_capacity(JPEG_HEAD);
    std::fs::File::open(path)
        .and_then(|file| file.take(JPEG_HEAD as u64).read_to_end(&mut head))
        .is_ok_and(|_| is_cmyk_jpeg(&head))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_the_window_cant_draw_are_transcoded() {
        for ext in [
            "heic", "HEIF", "tif", "tiff", "cr2", "nef", "arw", "dng", "jxl",
        ] {
            assert!(needs_transcode(ext), "{ext}");
            assert!(is_picture(ext), "{ext}");
        }
        // Windows has no Photoshop codec at all: its own app opens a .psd, not the viewer.
        assert!(!is_picture("psd"));
        assert!(!picture_extensions().contains(&"psd"));
        for ext in [
            "png", "JPG", "jpeg", "gif", "webp", "bmp", "ico", "svg", "avif",
        ] {
            assert!(shows_natively(ext), "{ext}");
            assert!(!needs_transcode(ext), "{ext}");
        }
        assert!(!is_picture("txt"));
        assert!(!is_picture(""));
    }

    /// A JPEG's start: SOI, then a baseline frame header with `components`.
    fn jpeg_head(components: u8) -> Vec<u8> {
        let mut head = vec![0xFF, 0xD8];
        // An APP0 segment first, as most files have, to be stepped over.
        head.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x04, 0x4A, 0x46]);
        head.extend_from_slice(&[0xFF, 0xC0, 0x00, 0x11, 0x08, 0x00, 0x10, 0x00, 0x10]);
        head.push(components);
        head
    }

    #[test]
    fn a_cmyk_jpeg_is_told_by_its_frame_header() {
        assert!(is_cmyk_jpeg(&jpeg_head(4)));
        assert!(!is_cmyk_jpeg(&jpeg_head(3)));
        assert!(!is_cmyk_jpeg(b"\x89PNG\r\n\x1a\n"));
        assert!(!is_cmyk_jpeg(&[0xFF, 0xD8, 0xFF]));
        let dir = tempfile::tempdir().unwrap();
        let cmyk = dir.path().join("print.jpg");
        std::fs::write(&cmyk, jpeg_head(4)).unwrap();
        assert!(needs_transcode_file(&cmyk));
        let rgb = dir.path().join("photo.jpg");
        std::fs::write(&rgb, jpeg_head(3)).unwrap();
        assert!(!needs_transcode_file(&rgb));
        assert!(needs_transcode_file(&dir.path().join("scan.tif")));
    }
}

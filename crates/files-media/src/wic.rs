//! Pictures the window can't draw, turned into PNG through WIC (files-win).

use std::path::Path;

/// Why a picture couldn't be turned into one the window draws.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MediaError {
    /// No decoder on this PC reads the file.
    #[error("{}", no_codec_text(.ext))]
    NoCodec { ext: String },
    /// A decoder read it and failed.
    #[error("This picture couldn't be read. {0}")]
    Unreadable(String),
    /// Making a picture or a recording failed; the text says why.
    #[error("{0}")]
    Failed(String),
    /// A PDF that opens only with its password: its first page can't be drawn.
    #[error("This PDF opens only with its password.")]
    Locked,
    /// A PDF Windows couldn't draw (damaged, or a kind it doesn't read): a PDF, not a
    /// picture, in what the preview says (final review A-M5).
    #[error("This PDF's first page couldn't be drawn. {0}")]
    PdfUnreadable(String),
    #[error("This book couldn't be read: {0}")]
    BookUnreadable(String),
}

/// What to install, by kind: the Store's extension Windows offers for it.
fn no_codec_text(ext: &str) -> String {
    match ext {
        "heic" | "heif" | "hif" => format!(
            "Install the HEIF Image Extensions from the Microsoft Store to view .{ext} files."
        ),
        "jxl" => "Windows has no codec for .jxl pictures. Install one, such as the JPEG XL \
                  Image Extension from the Microsoft Store."
            .to_owned(),
        _ => format!(
            "Windows has no codec for .{ext} pictures. For camera raw files, install the \
             Raw Image Extension from the Microsoft Store."
        ),
    }
}

/// The picture at `path` as PNG, neither side over `max_px`.
// SIMPLIFICATION: EXIF orientation isn't applied, so a TIFF or raw file stored on its
// side shows as stored (HEIF's own rotation is its codec's to apply). Upgrade: read
// `System.Photo.Orientation` through WIC's metadata reader and add a flip-rotator.
pub fn transcode_to_png(path: &Path, max_px: u32) -> Result<Vec<u8>, MediaError> {
    let _com = files_win::ComApartment::enter();
    files_win::picture_as_png(path, max_px).map_err(|e| {
        if e.kind() == std::io::ErrorKind::Unsupported {
            let ext = path
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            MediaError::NoCodec { ext }
        } else {
            MediaError::Unreadable(e.to_string())
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 2 x 2 uncompressed RGB TIFF, as files-win's own test builds it.
    fn tiff_2x2() -> Vec<u8> {
        let mut tiff = b"II*\0".to_vec();
        tiff.extend_from_slice(&8u32.to_le_bytes());
        let entries: [(u16, u16, u32, u32); 10] = [
            (256, 3, 1, 2),
            (257, 3, 1, 2),
            (258, 3, 3, 134),
            (259, 3, 1, 1),
            (262, 3, 1, 2),
            (273, 4, 1, 140),
            (277, 3, 1, 3),
            (278, 3, 1, 2),
            (279, 4, 1, 12),
            (284, 3, 1, 1),
        ];
        tiff.extend_from_slice(&10u16.to_le_bytes());
        for (tag, kind, count, value) in entries {
            tiff.extend_from_slice(&tag.to_le_bytes());
            tiff.extend_from_slice(&kind.to_le_bytes());
            tiff.extend_from_slice(&count.to_le_bytes());
            tiff.extend_from_slice(&value.to_le_bytes());
        }
        tiff.extend_from_slice(&0u32.to_le_bytes());
        for _ in 0..3 {
            tiff.extend_from_slice(&8u16.to_le_bytes());
        }
        tiff.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        tiff
    }

    #[test]
    fn heic_and_tiff_transcode_or_explain() {
        let dir = tempfile::tempdir().unwrap();
        let tiff = dir.path().join("scan.tiff");
        std::fs::write(&tiff, tiff_2x2()).unwrap();
        let png = transcode_to_png(&tiff, 8192).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // No HEIF file is checked in; bytes no decoder claims stand for a HEIC on a PC
        // without the HEIF extensions. With them, a real HEIC would come back as PNG.
        let heic = dir.path().join("IMG_0001.HEIC");
        std::fs::write(&heic, b"ftypheic but not really").unwrap();
        match transcode_to_png(&heic, 8192) {
            Ok(png) => assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n"),
            Err(e) => {
                assert_eq!(e, MediaError::NoCodec { ext: "heic".into() });
                assert_eq!(
                    e.to_string(),
                    "Install the HEIF Image Extensions from the Microsoft Store to view .heic files."
                );
            }
        }
        let jxl = MediaError::NoCodec { ext: "jxl".into() };
        assert_eq!(
            jxl.to_string(),
            "Windows has no codec for .jxl pictures. Install one, such as the JPEG XL Image Extension from the Microsoft Store."
        );
    }
}

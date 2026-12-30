//! A captured frame as a PNG file and as the clipboard's picture (DESIGN Part II: snips
//! go to the clipboard as CF_DIBV5 plus PNG, and are saved as PNG).

use crate::{Frame, MediaError};

/// `frame` as PNG bytes, its transparency kept.
pub fn encode_png(frame: &Frame) -> Result<Vec<u8>, MediaError> {
    let _com = files_win::ComApartment::enter();
    files_win::bgra_png(frame.width, frame.height, &frame.pixels)
        .map_err(|e| MediaError::Failed(format!("The picture couldn't be made. {e}")))
}

/// `frame` as a CF_DIBV5 bitmap: 32 bits a pixel with alpha, bottom row first.
pub fn clipboard_bitmap(frame: &Frame) -> Vec<u8> {
    files_win::bgra_dib_v5(frame.width, frame.height, &frame.pixels)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 2 x 1: an opaque red pixel and a half-transparent blue one.
    fn glass() -> Frame {
        Frame::new(2, 1, vec![0, 0, 255, 255, 255, 0, 0, 128]).unwrap()
    }

    #[test]
    fn transparent_frames_stay_png() {
        let png = encode_png(&glass()).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // IHDR: width and height, big-endian, then bit depth 8 and colour type 6 (RGBA).
        assert_eq!(&png[16..24], &[0, 0, 0, 2, 0, 0, 0, 1]);
        assert_eq!((png[24], png[25]), (8, 6), "8-bit RGBA: transparency kept");
        // Read back through Windows: the second pixel is still half transparent.
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("glass.png");
        std::fs::write(&file, &png).unwrap();
        let _com = files_win::ComApartment::enter();
        let (dib, _) = files_win::picture_for_clipboard(&file).unwrap();
        // After the 124-byte header: one row, blue green red alpha per pixel.
        assert_eq!(&dib[124..132], &[0, 0, 255, 255, 255, 0, 0, 128]);
    }

    #[test]
    fn the_clipboard_gets_a_bitmap_with_alpha() {
        let dib = clipboard_bitmap(&glass());
        let field = |at: usize| u32::from_le_bytes(dib[at..at + 4].try_into().unwrap());
        assert_eq!(
            (field(0), field(4), field(8)),
            (124, 2, 1),
            "BITMAPV5HEADER, 2 x 1"
        );
        assert_eq!(u16::from_le_bytes([dib[14], dib[15]]), 32);
        assert_eq!(field(52), 0xFF00_0000, "an alpha mask");
        assert_eq!(&dib[124..], &[0, 0, 255, 255, 255, 0, 0, 128]);
    }
}

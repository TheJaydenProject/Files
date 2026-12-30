//! A PDF's first page as a picture, for thumbnails and the preview panel (DESIGN D-19:
//! Windows.Data.Pdf through files-win).

use std::path::Path;

use crate::wic::MediaError;

/// The first page of the PDF at `path` as PNG, its longer side `px` pixels.
pub fn pdf_first_page_png(path: &Path, px: u32) -> Result<Vec<u8>, MediaError> {
    let _com = files_win::ComApartment::enter();
    files_win::pdf_page_png(path, 0, px)
        .map(|page| page.bytes)
        .map_err(|e| match e {
            files_win::PdfError::Locked => MediaError::Locked,
            files_win::PdfError::Unreadable(why) => {
                MediaError::Unreadable(format!("Windows says: {why}"))
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// files-win's one-page US Letter PDF fixture, upright.
    const LETTER: &[u8] = include_bytes!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../files-win/tests/fixtures/letter.pdf"
    ));

    #[test]
    fn renders_page_one_to_requested_size() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("letter.pdf");
        std::fs::write(&path, LETTER).unwrap();
        let png = pdf_first_page_png(&path, 128).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
        assert_eq!(height, 128, "the longer side is the size asked for");
    }

    #[test]
    fn a_pdf_that_needs_its_password_has_no_picture() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("locked.pdf");
        std::fs::write(
            &path,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../files-win/tests/fixtures/locked.pdf"
            )),
        )
        .unwrap();
        let refused = pdf_first_page_png(&path, 128).unwrap_err();
        assert_eq!(refused, MediaError::Locked);
        assert_eq!(
            refused.to_string(),
            "This PDF opens only with its password."
        );
    }
}

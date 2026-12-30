//! A PDF page drawn as PNG by Windows.Data.Pdf (DESIGN D-19): thumbnails and previews of
//! PDFs where the shell has no thumbnailer for them. Safe WinRT calls: no `unsafe` here.

use std::path::Path;

use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows_core::HSTRING;

/// Why a PDF page wasn't drawn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    /// It opens only with its password.
    Locked,
    /// Windows couldn't read it: why, in its words.
    Unreadable(String),
}

/// A page drawn as PNG, and its size in pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfPagePng {
    pub bytes: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// What Windows.Data.Pdf answers for a PDF opened without its password:
/// HRESULT_FROM_WIN32(ERROR_WRONG_PASSWORD).
const WRONG_PASSWORD: i32 = 0x8007_052B_u32 as i32;

/// A PNG's width and height, from its IHDR chunk; None for anything shorter.
fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let at =
        |i: usize| -> Option<u32> { Some(u32::from_be_bytes(png.get(i..i + 4)?.try_into().ok()?)) };
    Some((at(16)?, at(20)?))
}

/// Page `index` (from 0) of the PDF at `path` as PNG, its longer side `px` pixels. Call it
/// on a thread in a COM apartment.
pub fn pdf_page_png(path: &Path, index: u32, px: u32) -> Result<PdfPagePng, PdfError> {
    let unreadable = |e: windows_core::Error| PdfError::Unreadable(e.message());
    // StorageFile takes only a plain full path: no `..`, no forward slashes.
    let full = std::path::absolute(path).map_err(|e| PdfError::Unreadable(e.to_string()))?;
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(full.as_os_str()))
        .and_then(|op| op.join())
        .map_err(unreadable)?;
    let doc = match PdfDocument::LoadFromFileAsync(&file).and_then(|op| op.join()) {
        Ok(doc) => doc,
        Err(e) if e.code().0 == WRONG_PASSWORD => return Err(PdfError::Locked),
        Err(e) => return Err(unreadable(e)),
    };
    let page = doc.GetPage(index).map_err(unreadable)?;
    let size = page.Size().map_err(unreadable)?;
    let options = PdfPageRenderOptions::new().map_err(unreadable)?;
    // Only the longer side is set: Windows keeps the page's shape for the other.
    let sized = if size.Width >= size.Height {
        options.SetDestinationWidth(px)
    } else {
        options.SetDestinationHeight(px)
    };
    sized.map_err(unreadable)?;
    let stream = InMemoryRandomAccessStream::new().map_err(unreadable)?;
    page.RenderWithOptionsToStreamAsync(&stream, &options)
        .and_then(|op| op.join())
        .map_err(unreadable)?;
    let len = stream.Size().map_err(unreadable)?;
    let len = u32::try_from(len)
        .map_err(|_| PdfError::Unreadable("The drawn page is too big.".to_owned()))?;
    let reader = stream
        .GetInputStreamAt(0)
        .and_then(|input| DataReader::CreateDataReader(&input))
        .map_err(unreadable)?;
    reader
        .LoadAsync(len)
        .and_then(|op| op.join())
        .map_err(unreadable)?;
    let mut bytes = vec![0u8; len as usize];
    reader.ReadBytes(&mut bytes).map_err(unreadable)?;
    let (width, height) = png_size(&bytes)
        .ok_or_else(|| PdfError::Unreadable("Windows drew no picture.".to_owned()))?;
    Ok(PdfPagePng {
        bytes,
        width,
        height,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ComApartment;

    /// A one-page US Letter PDF (612 x 792 points) with a filled rectangle on it.
    fn letter_pdf() -> Vec<u8> {
        let stream = "0.2 0.4 0.8 rg 72 72 468 648 re f";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>".to_owned(),
            format!(
                "<< /Length {} >>\nstream\n{stream}\nendstream",
                stream.len()
            ),
        ];
        let mut out = String::from("%PDF-1.7\n");
        let mut offsets = Vec::new();
        for (at, body) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.push_str(&format!("{} 0 obj\n{body}\nendobj\n", at + 1));
        }
        let xref = out.len();
        out.push_str(&format!(
            "xref\n0 {}\n0000000000 65535 f \n",
            objects.len() + 1
        ));
        for offset in offsets {
            out.push_str(&format!("{offset:010} 00000 n \n"));
        }
        out.push_str(&format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        ));
        out.into_bytes()
    }

    /// A PNG's width and height, from its IHDR chunk.
    fn png_size(png: &[u8]) -> (u32, u32) {
        let at = |i: usize| u32::from_be_bytes([png[i], png[i + 1], png[i + 2], png[i + 3]]);
        (at(16), at(20))
    }

    #[test]
    fn renders_page_one_to_requested_size() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("letter.pdf");
        std::fs::write(&path, letter_pdf()).unwrap();
        let page = pdf_page_png(&path, 0, 256).unwrap();
        assert_eq!(&page.bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!((page.width, page.height), png_size(&page.bytes));
        // Upright, so its longer side, the height, is the size asked for.
        assert_eq!(page.height, 256);
        assert!(page.width.abs_diff(198) <= 1, "width {}", page.width);
    }

    #[test]
    fn a_password_protected_pdf_is_told_apart_from_a_broken_one() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked.pdf");
        std::fs::write(
            &locked,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/fixtures/locked.pdf"
            )),
        )
        .unwrap();
        assert_eq!(pdf_page_png(&locked, 0, 128).unwrap_err(), PdfError::Locked);
        let broken = dir.path().join("broken.pdf");
        std::fs::write(&broken, b"%PDF-1.7 and then nothing").unwrap();
        assert!(matches!(
            pdf_page_png(&broken, 0, 128).unwrap_err(),
            PdfError::Unreadable(_)
        ));
    }

    #[test]
    fn a_path_with_dot_dot_and_forward_slashes_still_draws() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("sub")).unwrap();
        std::fs::write(dir.path().join("letter.pdf"), letter_pdf()).unwrap();
        let roundabout = format!("{}/sub/../letter.pdf", dir.path().display());
        assert!(pdf_page_png(Path::new(&roundabout), 0, 64).is_ok());
    }
}

//! Pictures through WIC: a clipboard bitmap written as PNG or JPEG, and a picture file
//! read for the clipboard.

use std::io;
use std::path::Path;

use windows::Win32::Foundation::{GENERIC_READ, WINCODEC_ERR_COMPONENTNOTFOUND};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatJpeg, GUID_ContainerFormatPng,
    GUID_WICPixelFormat24bppBGR, GUID_WICPixelFormat32bppBGRA, IWICBitmapSource,
    IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapEncoderNoCache,
    WICBitmapInterpolationModeFant, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, IStream, STATFLAG_NONAME, STATSTG, STREAM_SEEK_SET,
};
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::core::{HSTRING, Interface};

/// What a picture is written as: `[pasted_pictures] format`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureFormat {
    Png,
    Jpeg,
}

/// A picture as the clipboard holds it.
#[derive(Debug, Clone, Copy)]
pub enum PictureBytes<'a> {
    /// A PNG file's bytes ("PNG").
    Png(&'a [u8]),
    /// CF_DIB or CF_DIBV5: a bitmap header, its colours or masks, then the pixels.
    Dib(&'a [u8]),
}

const BI_BITFIELDS: u32 = 3;

/// `picture` written as `format`. A JPEG drops transparency. Call it inside a COM
/// apartment (`ComApartment::enter`).
pub fn encode_picture(picture: PictureBytes<'_>, format: PictureFormat) -> io::Result<Vec<u8>> {
    let file = match picture {
        PictureBytes::Png(bytes) => bytes.to_vec(),
        PictureBytes::Dib(dib) => bmp_file(dib)?,
    };
    // SAFETY (whole block): standard WIC calls on interfaces made here; every out
    // pointer is a local of the right type.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let input = SHCreateMemStream(Some(&file))
            .ok_or_else(|| io::Error::other("no memory for the picture"))?;
        let decoder = wic
            .CreateDecoderFromStream(&input, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
            .map_err(not_a_picture)?;
        let frame = decoder.GetFrame(0).map_err(not_a_picture)?;
        encode(&wic, &frame.cast()?, format)
    }
}

/// The picture file at `path` as the clipboard takes a picture: a CF_DIBV5 bitmap (32
/// bits a pixel, with transparency) and PNG bytes. InvalidData when it isn't a picture
/// Windows can read. Call it inside a COM apartment.
pub fn picture_for_clipboard(path: &Path) -> io::Result<(Vec<u8>, Vec<u8>)> {
    let name = HSTRING::from(path.as_os_str());
    // SAFETY (whole block): as in `encode_picture`; `pixels` is exactly the
    // `width * 4 * height` bytes CopyPixels writes, a size pixel_bytes checked.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = wic
            .CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .map_err(not_a_picture)?;
        let frame = decoder.GetFrame(0).map_err(not_a_picture)?;
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            &frame,
            &GUID_WICPixelFormat32bppBGRA,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (mut width, mut height) = (0u32, 0u32);
        converter.GetSize(&raw mut width, &raw mut height)?;
        let len = pixel_bytes(width, height)?;
        let mut pixels = Vec::new();
        pixels.try_reserve_exact(len).map_err(|_| {
            io::Error::new(
                io::ErrorKind::OutOfMemory,
                "There isn't enough memory for the picture.",
            )
        })?;
        pixels.resize(len, 0);
        // Fits: pixel_bytes checked the whole picture's sum.
        converter.CopyPixels(std::ptr::null(), width * 4, &mut pixels)?;
        let dib = dib_v5(width, height, &pixels);
        let png = encode(&wic, &converter.cast()?, PictureFormat::Png)?;
        Ok((dib, png))
    }
}

/// The picture file at `path` as PNG bytes, scaled down so neither side passes `max_px`:
/// how a picture the window can't show (HEIC, TIFF, a CMYK JPEG) reaches it. Unsupported
/// when no decoder on this PC reads it, InvalidData when one does but fails. Call it
/// inside a COM apartment.
pub fn picture_as_png(path: &Path, max_px: u32) -> io::Result<Vec<u8>> {
    let name = HSTRING::from(path.as_os_str());
    // SAFETY (whole block): standard WIC calls on interfaces made here; every out
    // pointer is a local of the right type.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = wic
            .CreateDecoderFromFilename(&name, None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)
            .map_err(unreadable)?;
        let frame = decoder.GetFrame(0).map_err(unreadable)?;
        let (mut width, mut height) = (0u32, 0u32);
        frame
            .GetSize(&raw mut width, &raw mut height)
            .map_err(unreadable)?;
        let longest = width.max(height);
        let limit = max_px.max(1);
        if longest <= limit {
            return encode(&wic, &frame.cast()?, PictureFormat::Png);
        }
        let scale = f64::from(limit) / f64::from(longest);
        // Rounded, and never below one pixel; the result fits in u32 as the sides did.
        let side = |n: u32| ((f64::from(n) * scale).round() as u32).max(1);
        let scaler = wic.CreateBitmapScaler()?;
        scaler.Initialize(
            &frame,
            side(width),
            side(height),
            WICBitmapInterpolationModeFant,
        )?;
        encode(&wic, &scaler.cast()?, PictureFormat::Png)
    }
}

/// `pixels` (blue, green, red, alpha; top row first, `width * 4` bytes a row) as PNG
/// bytes, transparency kept: how a capture is saved. Call it inside a COM apartment.
pub fn bgra_png(width: u32, height: u32, pixels: &[u8]) -> io::Result<Vec<u8>> {
    if pixels.len() != pixel_bytes(width, height)? {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The picture's pixels don't fill its size.",
        ));
    }
    // SAFETY (whole block): standard WIC calls on interfaces made here; the bitmap copies
    // `pixels`, whose length was checked against its size and stride above.
    unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bitmap = wic.CreateBitmapFromMemory(
            width,
            height,
            &GUID_WICPixelFormat32bppBGRA,
            width * 4,
            pixels,
        )?;
        encode(&wic, &bitmap.cast()?, PictureFormat::Png)
    }
}

/// `pixels` (as `bgra_png` takes them) as a CF_DIBV5 bitmap with alpha, for the clipboard.
pub fn bgra_dib_v5(width: u32, height: u32, pixels: &[u8]) -> Vec<u8> {
    dib_v5(width, height, pixels)
}

/// Unsupported when no decoder on this PC claims the file (a HEIC without the HEIF
/// extensions), else InvalidData with Windows' reason.
fn unreadable(e: windows::core::Error) -> io::Error {
    if e.code() == WINCODEC_ERR_COMPONENTNOTFOUND {
        return io::Error::new(io::ErrorKind::Unsupported, e.message());
    }
    not_a_picture(e)
}

/// The most a picture may take on the clipboard: 512 MiB of pixels, about 134 million at
/// four bytes each, more than any camera makes. A few bytes of file can claim a picture
/// of any size, so the claim is checked before anything is allocated.
const CLIPBOARD_PIXELS_MAX: u64 = 512 * 1024 * 1024;

/// The bytes `width` x `height` pixels take at four bytes each; FileTooLarge past
/// CLIPBOARD_PIXELS_MAX.
fn pixel_bytes(width: u32, height: u32) -> io::Result<usize> {
    u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(4))
        .filter(|&bytes| bytes <= CLIPBOARD_PIXELS_MAX)
        .and_then(|bytes| usize::try_from(bytes).ok())
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!("{width} x {height} pixels is more than the clipboard takes."),
            )
        })
}

fn not_a_picture(e: windows::core::Error) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("It isn't a picture Windows can read. {}", e.message()),
    )
}

/// `dib` (CF_DIB) as a .bmp file, for WIC's decoder: a file header naming where the
/// pixels start, after the header, any bit masks and any colour table.
fn bmp_file(dib: &[u8]) -> io::Result<Vec<u8>> {
    let short = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "The picture on the clipboard is cut short.",
        )
    };
    let u32_at = |at: usize| -> io::Result<u32> {
        let bytes = dib.get(at..at + 4).ok_or_else(short)?;
        Ok(u32::from_le_bytes(bytes.try_into().map_err(|_| short())?))
    };
    let header = u32_at(0)?;
    let bits = u32::from(u16::from_le_bytes([
        *dib.get(14).ok_or_else(short)?,
        *dib.get(15).ok_or_else(short)?,
    ]));
    let compression = u32_at(16)?;
    let used = u32_at(32)?;
    let colours = match (used, bits) {
        (0, ..=8) => 1 << bits,
        (0, _) => 0,
        (used, _) => used,
    };
    let masks = if header == 40 && compression == BI_BITFIELDS {
        12
    } else {
        0
    };
    // Each size is the bitmap's own claim: summed with overflow checks, and the pixels
    // must start inside the bitmap.
    let offset = colours
        .checked_mul(4)
        .and_then(|bytes| bytes.checked_add(masks))
        .and_then(|bytes| bytes.checked_add(header))
        .and_then(|bytes| bytes.checked_add(14))
        .filter(|&offset| offset as usize <= 14 + dib.len())
        .ok_or_else(short)?;
    let size = u32::try_from(14 + dib.len()).map_err(|_| short())?;
    let mut file = Vec::with_capacity(14 + dib.len());
    file.extend_from_slice(b"BM");
    file.extend_from_slice(&size.to_le_bytes());
    file.extend_from_slice(&[0; 4]);
    file.extend_from_slice(&offset.to_le_bytes());
    file.extend_from_slice(dib);
    Ok(file)
}

/// A BITMAPV5HEADER for 32-bit BGRA pixels with alpha, then `top_down`'s rows bottom
/// first, as CF_DIBV5 holds them.
fn dib_v5(width: u32, height: u32, top_down: &[u8]) -> Vec<u8> {
    let mut dib = Vec::with_capacity(124 + top_down.len());
    let mut put = |value: u32| dib.extend_from_slice(&value.to_le_bytes());
    put(124);
    put(width);
    put(height);
    put(1 | (32 << 16)); // one plane, 32 bits a pixel
    put(BI_BITFIELDS);
    put(u32::try_from(top_down.len()).unwrap_or(0));
    for _ in 0..4 {
        put(0); // resolution x and y, colours used and important
    }
    for mask in [0x00FF_0000, 0x0000_FF00, 0x0000_00FF, 0xFF00_0000] {
        put(mask);
    }
    put(0x7352_4742); // LCS_sRGB
    for _ in 0..12 {
        put(0); // the colour space's end points and gammas, unused for sRGB
    }
    put(4); // LCS_GM_IMAGES
    for _ in 0..3 {
        put(0); // no profile
    }
    let row = width as usize * 4;
    if row > 0 {
        for line in top_down.chunks_exact(row).rev() {
            dib.extend_from_slice(line);
        }
    }
    dib
}

/// `source` encoded as `format` in memory.
///
/// # Safety
/// `wic` and `source` must be live WIC interfaces, used on this thread.
pub(crate) unsafe fn encode(
    wic: &IWICImagingFactory,
    source: &IWICBitmapSource,
    format: PictureFormat,
) -> io::Result<Vec<u8>> {
    let (container, pixels) = match format {
        PictureFormat::Png => (GUID_ContainerFormatPng, GUID_WICPixelFormat32bppBGRA),
        PictureFormat::Jpeg => (GUID_ContainerFormatJpeg, GUID_WICPixelFormat24bppBGR),
    };
    // SAFETY (whole block): standard WIC calls on interfaces made here or passed in live;
    // every out pointer is a local of the right type.
    unsafe {
        let converter = wic.CreateFormatConverter()?;
        converter.Initialize(
            source,
            &pixels,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )?;
        let (mut width, mut height) = (0u32, 0u32);
        converter.GetSize(&raw mut width, &raw mut height)?;
        let stream =
            SHCreateMemStream(None).ok_or_else(|| io::Error::other("no memory for the picture"))?;
        let encoder = wic.CreateEncoder(&container, std::ptr::null())?;
        encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
        let mut frame = None;
        let mut options = None;
        encoder.CreateNewFrame(&raw mut frame, &raw mut options)?;
        let frame = frame.ok_or_else(|| io::Error::other("the encoder made no frame"))?;
        frame.Initialize(options.as_ref())?;
        frame.SetSize(width, height)?;
        let mut written = pixels;
        frame.SetPixelFormat(&raw mut written)?;
        frame.WriteSource(&converter, std::ptr::null())?;
        frame.Commit()?;
        encoder.Commit()?;
        read_all(&stream)
    }
}

/// Everything `stream` holds, from its start.
///
/// # Safety
/// `stream` must be a live IStream used on this thread.
unsafe fn read_all(stream: &IStream) -> io::Result<Vec<u8>> {
    // SAFETY: as the function's contract says; `bytes` has room for `len` bytes.
    unsafe {
        let mut stat = STATSTG::default();
        stream.Stat(&raw mut stat, STATFLAG_NONAME)?;
        stream.Seek(0, STREAM_SEEK_SET, None)?;
        let len = usize::try_from(stat.cbSize).map_err(io::Error::other)?;
        let mut bytes = vec![0u8; len];
        let mut read = 0u32;
        stream
            .Read(
                bytes.as_mut_ptr().cast(),
                u32::try_from(len).map_err(io::Error::other)?,
                Some(&raw mut read),
            )
            .ok()?;
        bytes.truncate(read as usize);
        Ok(bytes)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::ComApartment;

    /// A 2 x 2 bitmap as CF_DIB holds it: 24 bits a pixel, bottom row first, rows padded
    /// to four bytes.
    pub(crate) fn dib_2x2() -> Vec<u8> {
        let mut dib = Vec::new();
        for field in [40u32, 2, 2] {
            dib.extend_from_slice(&field.to_le_bytes());
        }
        dib.extend_from_slice(&1u16.to_le_bytes());
        dib.extend_from_slice(&24u16.to_le_bytes());
        for field in [0u32, 16, 0, 0, 0, 0] {
            dib.extend_from_slice(&field.to_le_bytes());
        }
        dib.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0]);
        dib.extend_from_slice(&[0, 0, 255, 255, 255, 255, 0, 0]);
        dib
    }

    #[test]
    fn a_picture_too_big_for_the_clipboard_is_refused_before_allocating() {
        // A few bytes of file can claim a picture of any size.
        assert_eq!(pixel_bytes(2, 2).unwrap(), 16);
        assert_eq!(pixel_bytes(8192, 8192).unwrap(), 256 * 1024 * 1024);
        for (width, height) in [(100_000, 100_000), (1 << 30, 1), (u32::MAX, u32::MAX)] {
            let refused = pixel_bytes(width, height).unwrap_err();
            assert_eq!(
                refused.kind(),
                io::ErrorKind::FileTooLarge,
                "{width} x {height}"
            );
        }
    }

    #[test]
    fn a_clipboard_bitmap_claiming_impossible_sizes_is_refused() {
        // A header 4 GB long, a billion colours, and colours past the bitmap's end.
        for (header, bits, used) in [
            (0xFFFF_FFF0u32, 32u16, 0u32),
            (40, 8, 0x4000_0000),
            (40, 8, 1000),
        ] {
            let mut dib = Vec::new();
            for field in [header, 2, 2] {
                dib.extend_from_slice(&field.to_le_bytes());
            }
            dib.extend_from_slice(&1u16.to_le_bytes());
            dib.extend_from_slice(&bits.to_le_bytes());
            for field in [0u32, 0, 0, 0, used, 0] {
                dib.extend_from_slice(&field.to_le_bytes());
            }
            let refused = bmp_file(&dib).unwrap_err();
            assert_eq!(
                refused.kind(),
                io::ErrorKind::InvalidData,
                "header {header}, {used} colours"
            );
        }
    }

    /// A 2 x 2 uncompressed RGB TIFF, little-endian: the IFD's ten entries, then the
    /// bits per sample, then the pixels.
    pub(crate) fn tiff_2x2() -> Vec<u8> {
        let mut tiff = b"II*\0".to_vec();
        tiff.extend_from_slice(&8u32.to_le_bytes());
        let entries: [(u16, u16, u32, u32); 10] = [
            (256, 3, 1, 2),   // width
            (257, 3, 1, 2),   // height
            (258, 3, 3, 134), // bits per sample, at 134
            (259, 3, 1, 1),   // no compression
            (262, 3, 1, 2),   // RGB
            (273, 4, 1, 140), // the pixels, at 140
            (277, 3, 1, 3),   // samples per pixel
            (278, 3, 1, 2),   // rows per strip
            (279, 4, 1, 12),  // the strip's bytes
            (284, 3, 1, 1),   // chunky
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
    fn a_picture_file_becomes_a_png_no_bigger_than_asked() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let tiff = dir.path().join("two.tif");
        std::fs::write(&tiff, tiff_2x2()).unwrap();
        let png = picture_as_png(&tiff, 4096).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        // IHDR's width and height, big-endian, right after its type.
        assert_eq!(&png[16..24], &[0, 0, 0, 2, 0, 0, 0, 2]);
        let smaller = picture_as_png(&tiff, 1).unwrap();
        assert_eq!(&smaller[16..24], &[0, 0, 0, 1, 0, 0, 0, 1]);
        // No decoder claims these bytes: Unsupported, which callers read as "no codec".
        let junk = dir.path().join("photo.heic");
        std::fs::write(&junk, b"not a picture at all").unwrap();
        assert_eq!(
            picture_as_png(&junk, 4096).unwrap_err().kind(),
            io::ErrorKind::Unsupported
        );
    }

    #[test]
    fn a_clipboard_bitmap_becomes_a_png_or_a_jpeg() {
        let _com = ComApartment::enter();
        let png = encode_picture(PictureBytes::Dib(&dib_2x2()), PictureFormat::Png).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let jpeg = encode_picture(PictureBytes::Dib(&dib_2x2()), PictureFormat::Jpeg).unwrap();
        assert_eq!(&jpeg[..3], &[0xFF, 0xD8, 0xFF]);
        // A PNG from the clipboard can become a JPEG too.
        let again = encode_picture(PictureBytes::Png(&png), PictureFormat::Jpeg).unwrap();
        assert_eq!(&again[..3], &[0xFF, 0xD8, 0xFF]);
    }

    #[test]
    fn a_picture_file_goes_to_the_clipboard_as_a_bitmap_and_a_png() {
        let _com = ComApartment::enter();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("two.png");
        let png = encode_picture(PictureBytes::Dib(&dib_2x2()), PictureFormat::Png).unwrap();
        std::fs::write(&file, &png).unwrap();
        let (dib, png) = picture_for_clipboard(&file).unwrap();
        let field = |at: usize| u32::from_le_bytes(dib[at..at + 4].try_into().unwrap());
        assert_eq!(
            (field(0), field(4), field(8)),
            (124, 2, 2),
            "a BITMAPV5HEADER, 2 x 2"
        );
        assert_eq!(
            u16::from_le_bytes([dib[14], dib[15]]),
            32,
            "32 bits a pixel"
        );
        assert_eq!(dib.len(), 124 + 2 * 2 * 4);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, "not a picture").unwrap();
        let refused = picture_for_clipboard(&text).unwrap_err();
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidData);
    }
}

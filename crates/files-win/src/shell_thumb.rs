//! Shell thumbnails (DESIGN D-18): what Explorer shows for pictures, videos, PDFs and
//! documents, from IShellItemImageFactory, encoded with WIC.

use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use windows::Win32::Foundation::SIZE;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
    DeleteObject, GetDIBits, GetObjectW, HBITMAP,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, GUID_WICPixelFormat32bppPBGRA,
    IWICImagingFactory,
};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Shell::{
    IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY,
};
use windows::core::{Interface, PCWSTR};

use crate::picture::{PictureFormat, encode};

/// The largest thumbnail made; tiles and the viewer's strip stay well under it.
const MAX_PX: u32 = 1024;

/// A thumbnail as the shell made it, encoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellThumbnail {
    pub bytes: Vec<u8>,
    /// JPEG when the picture is opaque, PNG when it has transparency: WIC has no WebP
    /// encoder, and a JPEG of a photo is a fraction of a PNG's size.
    pub format: PictureFormat,
    pub width: u32,
    pub height: u32,
}

/// The shell's thumbnail of `path`, fitting inside `px` x `px`. NotFound when the shell
/// has only an icon for it. Call it inside a COM single-threaded apartment.
pub fn shell_thumbnail(path: &Path, px: u32) -> io::Result<ShellThumbnail> {
    let side = i32::try_from(px.clamp(16, MAX_PX)).unwrap_or(256);
    // The plain path: the shell doesn't take \\?\ paths.
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call; no bind context.
    let factory: IShellItemImageFactory =
        unsafe { SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None) }
            .map_err(no_thumbnail)?;
    // SAFETY: a live factory; the bitmap it returns is this function's to delete.
    let bitmap = unsafe { factory.GetImage(SIZE { cx: side, cy: side }, SIIGBF_THUMBNAILONLY) }
        .map_err(no_thumbnail)?;
    let read = bitmap_pixels(bitmap);
    // SAFETY: `bitmap` came from GetImage, and nothing uses it after this.
    let _ = unsafe { DeleteObject(bitmap.into()) };
    let (width, height, mut pixels) = read?;
    let (pixel_format, format) = if has_transparency(&mut pixels) {
        // The shell's bitmaps carry premultiplied alpha.
        (GUID_WICPixelFormat32bppPBGRA, PictureFormat::Png)
    } else {
        (GUID_WICPixelFormat32bppBGRA, PictureFormat::Jpeg)
    };
    // SAFETY (whole block): WIC calls on interfaces made here; `pixels` holds exactly
    // `height` rows of `width * 4` bytes, as bitmap_pixels made them.
    let bytes = unsafe {
        let wic: IWICImagingFactory =
            CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let source =
            wic.CreateBitmapFromMemory(width, height, &pixel_format, width * 4, &pixels)?;
        encode(&wic, &source.cast()?, format)?
    };
    Ok(ShellThumbnail {
        bytes,
        format,
        width,
        height,
    })
}

fn no_thumbnail(e: windows::core::Error) -> io::Error {
    io::Error::new(
        io::ErrorKind::NotFound,
        format!("The shell has no thumbnail for it. {}", e.message()),
    )
}

/// The bitmap's size, and its pixels as 32-bit BGRA rows, top row first.
fn bitmap_pixels(bitmap: HBITMAP) -> io::Result<(u32, u32, Vec<u8>)> {
    let unreadable = || io::Error::other("The shell's thumbnail couldn't be read.");
    let mut info = BITMAP::default();
    // SAFETY: `info` is a BITMAP, passed with its own size; `bitmap` is a live bitmap.
    let filled = unsafe {
        GetObjectW(
            bitmap.into(),
            size_of::<BITMAP>() as i32,
            Some((&raw mut info).cast()),
        )
    };
    let (width, height) = (info.bmWidth.unsigned_abs(), info.bmHeight.unsigned_abs());
    // The shell fits the picture to the size asked; anything far past it is a bad bitmap.
    if filled == 0 || width == 0 || height == 0 || width > 2 * MAX_PX || height > 2 * MAX_PX {
        return Err(unreadable());
    }
    let mut header = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            // Negative: rows top first.
            biHeight: -(height as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    // SAFETY: a memory DC made and deleted here; `pixels` has room for the `height` rows
    // of `width` 32-bit pixels that `header` describes.
    let lines = unsafe {
        let dc = CreateCompatibleDC(None);
        let lines = GetDIBits(
            dc,
            bitmap,
            0,
            height,
            Some(pixels.as_mut_ptr().cast()),
            &raw mut header,
            DIB_RGB_COLORS,
        );
        let _ = DeleteDC(dc);
        lines
    };
    if lines != height as i32 {
        return Err(unreadable());
    }
    Ok((width, height, pixels))
}

/// Whether 32-bit pixels show any transparency. Some providers leave every alpha at 0,
/// which means none: those pixels are made opaque.
fn has_transparency(pixels: &mut [u8]) -> bool {
    let (lowest, highest) = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .fold((u8::MAX, u8::MIN), |(lo, hi), p| {
            (lo.min(p[3]), hi.max(p[3]))
        });
    if highest == 0 {
        for pixel in pixels.as_chunks_mut::<4>().0 {
            pixel[3] = u8::MAX;
        }
        return false;
    }
    lowest != u8::MAX
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixels(alphas: &[u8]) -> Vec<u8> {
        alphas.iter().flat_map(|&a| [10, 20, 30, a]).collect()
    }

    #[test]
    fn pixels_without_any_alpha_are_opaque() {
        let mut empty = pixels(&[0, 0, 0]);
        assert!(!has_transparency(&mut empty));
        assert!(
            empty.as_chunks::<4>().0.iter().all(|p| p[3] == 255),
            "made opaque: {empty:?}"
        );
        let mut solid = pixels(&[255, 255]);
        assert!(!has_transparency(&mut solid));
    }

    #[test]
    fn pixels_with_some_alpha_are_transparent() {
        assert!(has_transparency(&mut pixels(&[255, 128, 255])));
        assert!(has_transparency(&mut pixels(&[0, 255])));
    }
}

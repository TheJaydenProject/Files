//! A captured picture: BGRA pixels, top row first, as screen captures and recordings
//! hand them over.

use crate::MediaError;

/// A picture as captures hold it: four bytes a pixel (blue, green, red, alpha), rows top
/// first, no padding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl Frame {
    /// A frame of `pixels`, which must be exactly `width * height * 4` bytes.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Result<Frame, MediaError> {
        let wanted = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|n| n.checked_mul(4));
        if wanted.is_none() || wanted != u64::try_from(pixels.len()).ok() {
            return Err(MediaError::Failed(format!(
                "A {width} x {height} picture doesn't fit in {} bytes.",
                pixels.len()
            )));
        }
        Ok(Frame {
            width,
            height,
            pixels,
        })
    }

    /// The part of the frame inside `x, y, width, height`, clipped to the frame; an empty
    /// frame when nothing of it is inside.
    pub fn crop(&self, x: i64, y: i64, width: u32, height: u32) -> Frame {
        let left = x.max(0);
        let top = y.max(0);
        let right = (x + i64::from(width)).min(i64::from(self.width));
        let bottom = (y + i64::from(height)).min(i64::from(self.height));
        if right <= left || bottom <= top {
            return Frame {
                width: 0,
                height: 0,
                pixels: Vec::new(),
            };
        }
        // All four are inside 0..=u32::MAX here, as the frame's own sides are.
        let (left, top, right, bottom) =
            (left as usize, top as usize, right as usize, bottom as usize);
        let row = self.width as usize * 4;
        let mut pixels = Vec::with_capacity((right - left) * (bottom - top) * 4);
        for line in self.pixels.chunks_exact(row).skip(top).take(bottom - top) {
            pixels.extend_from_slice(&line[left * 4..right * 4]);
        }
        Frame {
            width: (right - left) as u32,
            height: (bottom - top) as u32,
            pixels,
        }
    }

    /// Whether any pixel is less than fully opaque.
    pub fn has_transparency(&self) -> bool {
        self.pixels
            .as_chunks::<4>()
            .0
            .iter()
            .any(|pixel| pixel[3] != 255)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 x 2 frame whose pixels count up, so a crop shows where it came from.
    fn counting() -> Frame {
        let pixels = (0u8..6).flat_map(|n| [n, n, n, 255]).collect();
        Frame::new(3, 2, pixels).unwrap()
    }

    #[test]
    fn a_frame_holds_exactly_its_pixels() {
        assert!(Frame::new(2, 2, vec![0; 16]).is_ok());
        assert!(Frame::new(2, 2, vec![0; 15]).is_err(), "a byte short");
        assert!(
            Frame::new(u32::MAX, u32::MAX, Vec::new()).is_err(),
            "no overflow"
        );
    }

    #[test]
    fn a_crop_keeps_what_is_inside() {
        let frame = counting();
        let right = frame.crop(1, 0, 2, 2);
        assert_eq!((right.width, right.height), (2, 2));
        let blues: Vec<u8> = right.pixels.chunks(4).map(|p| p[0]).collect();
        assert_eq!(blues, [1, 2, 4, 5]);
        // Half outside: clipped to what is inside.
        let clipped = frame.crop(-1, 1, 3, 5);
        assert_eq!((clipped.width, clipped.height), (2, 1));
        let blues: Vec<u8> = clipped.pixels.chunks(4).map(|p| p[0]).collect();
        assert_eq!(blues, [3, 4]);
        let none = frame.crop(10, 10, 4, 4);
        assert_eq!((none.width, none.height, none.pixels.len()), (0, 0, 0));
    }

    #[test]
    fn transparency_is_any_pixel_not_fully_opaque() {
        assert!(!counting().has_transparency());
        let mut glass = counting();
        glass.pixels[7] = 128;
        assert!(glass.has_transparency());
    }
}

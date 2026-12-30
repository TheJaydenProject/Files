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

    /// The frame at `width` x `height` (each at least 1): each pixel the average of the
    /// pixels it covers when smaller, the nearest one when bigger.
    pub fn scaled(&self, width: u32, height: u32) -> Frame {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == (self.width, self.height) {
            return self.clone();
        }
        let (from_w, from_h) = (self.width as usize, self.height as usize);
        let (to_w, to_h) = (width as usize, height as usize);
        let mut pixels = Vec::with_capacity(to_w * to_h * 4);
        if from_w == 0 || from_h == 0 {
            pixels.resize(to_w * to_h * 4, 0);
            return Frame {
                width,
                height,
                pixels,
            };
        }
        for y in 0..to_h {
            let top = y * from_h / to_h;
            let bottom = ((y + 1) * from_h / to_h).max(top + 1);
            for x in 0..to_w {
                let left = x * from_w / to_w;
                let right = ((x + 1) * from_w / to_w).max(left + 1);
                let mut sum = [0u32; 4];
                for row in top..bottom {
                    let start = (row * from_w + left) * 4;
                    for pixel in self.pixels[start..start + (right - left) * 4]
                        .as_chunks::<4>()
                        .0
                    {
                        for (total, value) in sum.iter_mut().zip(pixel) {
                            *total += u32::from(*value);
                        }
                    }
                }
                let count = ((bottom - top) * (right - left)) as u32;
                pixels.extend(sum.map(|total| ((total + count / 2) / count) as u8));
            }
        }
        Frame {
            width,
            height,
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
    fn scaling_averages_down_and_repeats_up() {
        // 4 x 2: blues 0, 10, 20, 30 / 40, 50, 60, 70.
        let pixels = (0u8..8).flat_map(|n| [n * 10, 0, 0, 255]).collect();
        let frame = Frame::new(4, 2, pixels).unwrap();
        let half = frame.scaled(2, 1);
        let blues: Vec<u8> = half.pixels.chunks(4).map(|p| p[0]).collect();
        assert_eq!(blues, [25, 45], "each the average of the four it covers");
        let up = Frame::new(1, 1, vec![9, 8, 7, 255]).unwrap().scaled(2, 2);
        assert_eq!(up.pixels, [9, 8, 7, 255].repeat(4));
        assert_eq!(frame.scaled(4, 2), frame, "the same size is the same frame");
        let zero = frame.scaled(0, 0);
        assert_eq!((zero.width, zero.height), (1, 1), "at least one pixel");
    }

    #[test]
    fn transparency_is_any_pixel_not_fully_opaque() {
        assert!(!counting().has_transparency());
        let mut glass = counting();
        glass.pixels[7] = 128;
        assert!(glass.has_transparency());
    }
}

//! What a recording is made at (DESIGN D-34, §6.7): the source's own size in real pixels
//! (even, and inside the H.264 hardware limit of 4,096), the screen's refresh rate up to
//! `captures.max_fps`, and about 0.1 bit per pixel per frame.

/// The size of what is recorded, in real pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceSize {
    pub width: u32,
    pub height: u32,
}

/// What a recording is encoded at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordingPlan {
    /// The frame encoded.
    pub width: u32,
    pub height: u32,
    /// The picture in it: the source's own size (even), or scaled down to fit. Smaller
    /// than the frame only for a region under the smallest side encoders take, which is
    /// padded, never stretched.
    pub picture_width: u32,
    pub picture_height: u32,
    pub fps: u32,
    pub bitrate_bps: u32,
    /// The source was over 4,096 pixels wide or tall and is scaled down to fit; the
    /// finished note says so.
    pub scaled_down: bool,
}

/// The largest side H.264 hardware encoders take.
pub const LARGEST_SIDE: u32 = 4096;
/// The smallest side H.264 encoders here take (32 is refused, 48 taken): a smaller
/// region is scaled up to it.
pub const SMALLEST_SIDE: u32 = 48;
/// GIF can't time frames shorter than 20 ms.
pub const GIF_MAX_FPS: u32 = 50;

/// The plan for recording `source` on a screen refreshing at `refresh_hz`, capped at
/// `max_fps`.
pub fn plan(source: SourceSize, refresh_hz: f64, max_fps: u32) -> RecordingPlan {
    let (mut width, mut height) = (
        u64::from(source.width.max(1)),
        u64::from(source.height.max(1)),
    );
    let largest = width.max(height);
    let scaled_down = largest > u64::from(LARGEST_SIDE);
    if scaled_down {
        // Whole pixels, rounded down, so the longer side lands exactly on 4,096.
        width = width * u64::from(LARGEST_SIDE) / largest;
        height = height * u64::from(LARGEST_SIDE) / largest;
    }
    // The encoder needs even sides: odd ones lose their last column or row.
    let even = |side: u64| (u32::try_from(side).unwrap_or(LARGEST_SIDE) & !1).max(2);
    let (picture_width, picture_height) = (even(width), even(height));
    // A side under what encoders take gets a frame that big, the picture padded in it.
    let (width, height) = (
        picture_width.max(SMALLEST_SIDE),
        picture_height.max(SMALLEST_SIDE),
    );
    let fps = if refresh_hz.is_finite() && refresh_hz >= 0.5 {
        (refresh_hz.round() as u32).clamp(1, max_fps.max(1))
    } else {
        1
    };
    // About 0.1 bit per pixel per frame, and never below what an encoder takes.
    let bitrate = u64::from(width) * u64::from(height) * u64::from(fps) / 10;
    RecordingPlan {
        width,
        height,
        picture_width,
        picture_height,
        fps,
        bitrate_bps: u32::try_from(bitrate.max(MIN_BITRATE)).unwrap_or(u32::MAX),
        scaled_down,
    }
}

/// The lowest bitrate a recording asks for, so a tiny region still encodes.
const MIN_BITRATE: u64 = 100_000;

/// A GIF's frame rate: `captures.gif_fps`, at least 1 and at most 50.
pub fn gif_fps(wanted: u32) -> u32 {
    wanted.clamp(1, GIF_MAX_FPS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sz(width: u32, height: u32) -> SourceSize {
        SourceSize { width, height }
    }

    #[test]
    fn plan_1080p60() {
        assert_eq!(
            plan(sz(1920, 1080), 60.0, 60),
            RecordingPlan {
                width: 1920,
                height: 1080,
                picture_width: 1920,
                picture_height: 1080,
                fps: 60,
                bitrate_bps: 12_441_600,
                scaled_down: false
            }
        );
    }

    #[test]
    fn a_region_too_small_for_encoders_is_padded_not_stretched() {
        // 640 x 20: the encoder takes 48 rows, so the picture keeps its 20 and the rest is
        // padding, not the picture stretched to 48 (A-M4).
        let thin = plan(sz(640, 20), 60.0, 60);
        assert_eq!((thin.width, thin.height), (640, 48));
        assert_eq!((thin.picture_width, thin.picture_height), (640, 20));
        let tiny = plan(sz(10, 10), 60.0, 60);
        assert_eq!((tiny.picture_width, tiny.picture_height), (10, 10));
        // Big ones fill the frame: scaled down whole, or as they are.
        let wide = plan(sz(4480, 1440), 60.0, 60);
        assert_eq!((wide.picture_width, wide.picture_height), (4096, 1316));
        let odd = plan(sz(1921, 1081), 60.0, 60);
        assert_eq!((odd.picture_width, odd.picture_height), (1920, 1080));
    }

    #[test]
    fn plan_caps_high_refresh_at_max_fps() {
        assert_eq!(plan(sz(2560, 1440), 359.0, 60).fps, 60);
        assert_eq!(plan(sz(2560, 1440), 359.0, 144).fps, 144);
    }

    #[test]
    fn plan_follows_lower_refresh_and_rounds() {
        assert_eq!(plan(sz(1920, 1080), 50.0, 60).fps, 50);
        assert_eq!(plan(sz(1920, 1080), 59.94, 60).fps, 60);
    }

    #[test]
    fn plan_rounds_odd_sizes_down() {
        let p = plan(sz(1921, 1081), 60.0, 60);
        assert_eq!((p.width, p.height), (1920, 1080));
    }

    #[test]
    fn plan_scales_wide_regions_to_4096() {
        let p = plan(sz(4480, 1440), 60.0, 60);
        assert_eq!((p.width, p.height, p.scaled_down), (4096, 1316, true));
        let tall = plan(sz(1200, 5000), 60.0, 60);
        assert_eq!(
            (tall.width, tall.height, tall.scaled_down),
            (982, 4096, true)
        );
    }

    #[test]
    fn plan_never_goes_below_what_encoders_take() {
        // H.264 encoders here refuse sides of 32 pixels and take 48.
        let p = plan(sz(1, 1), 0.0, 60);
        assert_eq!((p.width, p.height, p.fps), (48, 48, 1));
        assert!(p.bitrate_bps > 0);
        let thin = plan(sz(640, 20), 60.0, 60);
        assert_eq!((thin.width, thin.height), (640, 48));
    }

    #[test]
    fn gif_fps_is_clamped_to_50() {
        assert_eq!(gif_fps(15), 15);
        assert_eq!(gif_fps(60), 50);
        assert_eq!(gif_fps(0), 1);
    }
}

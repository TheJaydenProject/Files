//! The host's video helpers (DESIGN 7.9, 12): the size a screen is streamed at, BGRA to
//! NV12 for the encoder, the bitrate as the round trip changes, and the H.264 parameter
//! sets a key frame needs in front of it.

use std::time::{Duration, Instant};

/// The largest picture streamed: 1080p (DESIGN 12: 1080p30 at 4 to 8 Mbit/s).
const MOST_WIDTH: u64 = 1920;
const MOST_HEIGHT: u64 = 1080;

/// The size a `width` x `height` screen is streamed at: as it is when it fits 1920 x
/// 1080, else scaled down to fit, keeping its shape; both sides even, as H.264 needs.
pub fn stream_size(width: u32, height: u32) -> (u32, u32) {
    let (w, h) = (u64::from(width.max(2)), u64::from(height.max(2)));
    let (fit_w, fit_h) = if w <= MOST_WIDTH && h <= MOST_HEIGHT {
        (w, h)
    } else if w * MOST_HEIGHT >= h * MOST_WIDTH {
        (MOST_WIDTH, h * MOST_WIDTH / w)
    } else {
        (w * MOST_HEIGHT / h, MOST_HEIGHT)
    };
    let even = |v: u64| (u32::try_from(v).unwrap_or(u32::MAX) & !1).max(2);
    (even(fit_w), even(fit_h))
}

/// BT.709 luma and chroma in video range, in 8-bit fixed point.
fn luma(r: i32, g: i32, b: i32) -> u8 {
    (((47 * r + 157 * g + 16 * b + 128) >> 8) + 16).clamp(0, 255) as u8
}

fn chroma_blue(r: i32, g: i32, b: i32) -> u8 {
    (((-26 * r - 86 * g + 112 * b + 128) >> 8) + 128).clamp(0, 255) as u8
}

fn chroma_red(r: i32, g: i32, b: i32) -> u8 {
    (((112 * r - 102 * g - 10 * b + 128) >> 8) + 128).clamp(0, 255) as u8
}

/// A BGRA picture (top row first) as NV12: the luma plane, then blue and red chroma
/// interleaved, one pair for each 2 x 2 block (their mean). `width` and `height` are
/// even and `bgra` holds that many pixels.
pub fn bgra_to_nv12(width: u32, height: u32, bgra: &[u8]) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let mut out = vec![0u8; w * h + w * h / 2];
    let (lumas, chromas) = out.split_at_mut(w * h);
    let pixel = |x: usize, y: usize| {
        let at = (y * w + x) * 4;
        (
            i32::from(bgra[at + 2]),
            i32::from(bgra[at + 1]),
            i32::from(bgra[at]),
        )
    };
    for y in 0..h {
        for x in 0..w {
            let (r, g, b) = pixel(x, y);
            lumas[y * w + x] = luma(r, g, b);
        }
    }
    for cy in 0..h / 2 {
        for cx in 0..w / 2 {
            let (mut r, mut g, mut b) = (0, 0, 0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (pr, pg, pb) = pixel(cx * 2 + dx, cy * 2 + dy);
                (r, g, b) = (r + pr, g + pg, b + pb);
            }
            let (r, g, b) = ((r + 2) / 4, (g + 2) / 4, (b + 2) / 4);
            chromas[cy * w + cx * 2] = chroma_blue(r, g, b);
            chromas[cy * w + cx * 2 + 1] = chroma_red(r, g, b);
        }
    }
    out
}

/// Where the bitrate starts, and its floor and ceiling.
pub const START_BPS: u32 = 6_000_000;
const LEAST_BPS: u32 = 1_000_000;
const MOST_BPS: u32 = 8_000_000;
/// Over this round trip the bitrate drops (DESIGN 10: "drops to lower bitrate above
/// 150 ms"); under the calm one long enough, it climbs back.
const SLOW_MS: u32 = 150;
const CALM_MS: u32 = 100;
const CALM_FOR: Duration = Duration::from_secs(5);

/// The host's bitrate, following the round trip the viewer's answers give.
#[derive(Debug, Clone)]
pub struct BitrateControl {
    bps: u32,
    calm_since: Option<Instant>,
}

impl Default for BitrateControl {
    fn default() -> Self {
        BitrateControl {
            bps: START_BPS,
            calm_since: None,
        }
    }
}

impl BitrateControl {
    pub fn bps(&self) -> u32 {
        self.bps
    }

    /// Takes a round trip measured at `now`: the new bitrate when it changes. Over 150 ms
    /// it drops by a quarter (not under 1 Mbit/s); under 100 ms for 5 s it climbs by a
    /// tenth (to 8 Mbit/s at most); between the two it holds.
    pub fn on_round_trip(&mut self, rtt_ms: u32, now: Instant) -> Option<u32> {
        if rtt_ms > SLOW_MS {
            self.calm_since = None;
            let lower = (u64::from(self.bps) * 3 / 4) as u32;
            return self.change(lower.max(LEAST_BPS));
        }
        if rtt_ms >= CALM_MS {
            self.calm_since = None;
            return None;
        }
        match self.calm_since {
            Some(since) if now.duration_since(since) >= CALM_FOR => {
                self.calm_since = Some(now);
                let higher = (u64::from(self.bps) * 11 / 10) as u32;
                self.change(higher.min(MOST_BPS))
            }
            Some(_) => None,
            None => {
                self.calm_since = Some(now);
                None
            }
        }
    }

    fn change(&mut self, next: u32) -> Option<u32> {
        (next != self.bps).then(|| {
            self.bps = next;
            next
        })
    }
}

/// The NAL units of an Annex B access unit, each with its start code (3 or 4 bytes)
/// and the type in its header.
fn nal_units(au: &[u8]) -> Vec<(&[u8], u8)> {
    let mut starts = Vec::new();
    let mut at = 0;
    while at + 3 < au.len() {
        if au[at] == 0 && au[at + 1] == 0 && au[at + 2] == 1 {
            let code = if at > 0 && au[at - 1] == 0 {
                at - 1
            } else {
                at
            };
            starts.push((code, au[at + 3] & 0x1F));
            at += 3;
        } else {
            at += 1;
        }
    }
    starts
        .iter()
        .enumerate()
        .map(|(i, &(from, kind))| {
            let to = starts.get(i + 1).map_or(au.len(), |next| next.0);
            (&au[from..to], kind)
        })
        .collect()
}

/// The NAL unit types of an Annex B access unit, in order (7 SPS, 8 PPS, 5 IDR, 1 slice).
pub fn nal_kinds(au: &[u8]) -> Vec<u8> {
    nal_units(au).into_iter().map(|(_, kind)| kind).collect()
}

const SPS: u8 = 7;
const PPS: u8 = 8;
const IDR: u8 = 5;

/// The last SPS and PPS a stream carried, so every key frame can go with them.
#[derive(Debug, Default)]
pub struct ParameterSets {
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
}

impl ParameterSets {
    /// `au`, with the last SPS and PPS put in front when it is a key frame without its
    /// own; those it carries are kept for later.
    pub fn complete(&mut self, au: Vec<u8>) -> Vec<u8> {
        let (mut has_sps, mut has_pps, mut is_key) = (false, false, false);
        for (unit, kind) in nal_units(&au) {
            match kind {
                SPS => {
                    self.sps = Some(unit.to_vec());
                    has_sps = true;
                }
                PPS => {
                    self.pps = Some(unit.to_vec());
                    has_pps = true;
                }
                IDR => is_key = true,
                _ => {}
            }
        }
        if !is_key || (has_sps && has_pps) {
            return au;
        }
        let mut completed = Vec::with_capacity(au.len() + 64);
        if !has_sps && let Some(sps) = &self.sps {
            completed.extend_from_slice(sps);
        }
        if !has_pps && let Some(pps) = &self.pps {
            completed.extend_from_slice(pps);
        }
        completed.extend_from_slice(&au);
        completed
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// `width` x `height` pixels of one BGRA colour.
    fn filled(width: u32, height: u32, [b, g, r]: [u8; 3]) -> Vec<u8> {
        [b, g, r, 255].repeat((width * height) as usize)
    }

    #[test]
    fn nv12_of_white_black_and_red() {
        // BT.709, video range: white 235, black 16, red's chroma well off grey.
        for (bgr, y, u, v) in [
            ([255, 255, 255], 235, 128, 128),
            ([0, 0, 0], 16, 128, 128),
            ([0, 0, 255], 63, 102, 240),
        ] {
            let nv12 = bgra_to_nv12(4, 2, &filled(4, 2, bgr));
            assert_eq!(
                nv12.len(),
                4 * 2 + 4,
                "a luma plane, then half as much chroma"
            );
            assert!(
                nv12[..8].iter().all(|&l| l == y),
                "{bgr:?}: {:?}",
                &nv12[..8]
            );
            assert_eq!(&nv12[8..], &[u, v, u, v], "{bgr:?}");
        }
    }

    #[test]
    fn chroma_is_the_mean_of_each_two_by_two_block() {
        // Left block white, right block black: each block's chroma is grey, and its luma
        // is its own.
        let mut bgra = filled(4, 2, [0, 0, 0]);
        for row in 0..2 {
            for col in 0..2 {
                let at = (row * 4 + col) * 4;
                bgra[at..at + 3].copy_from_slice(&[255, 255, 255]);
            }
        }
        let nv12 = bgra_to_nv12(4, 2, &bgra);
        assert_eq!(&nv12[..4], &[235, 235, 16, 16]);
        assert_eq!(&nv12[8..], &[128, 128, 128, 128]);
    }

    #[test]
    fn the_stream_fits_1080p_in_even_sizes() {
        assert_eq!(stream_size(2560, 1440), (1920, 1080));
        assert_eq!(stream_size(3840, 2160), (1920, 1080));
        assert_eq!(stream_size(1920, 1200), (1728, 1080));
        assert_eq!(stream_size(1920, 1080), (1920, 1080));
        // A smaller screen keeps its own size, made even.
        assert_eq!(stream_size(1366, 768), (1366, 768));
        assert_eq!(stream_size(1365, 767), (1364, 766));
        // A tall screen: its height is what limits it.
        assert_eq!(stream_size(1080, 1920), (606, 1080));
    }

    #[test]
    fn bitrate_drops_above_150_ms_and_climbs_back_when_calm() {
        // DESIGN 10 and 12: 1080p30 at 4 to 8 Mbit/s, lower above 150 ms round trip.
        let start = Instant::now();
        let mut bitrate = BitrateControl::default();
        assert_eq!(bitrate.bps(), 6_000_000);
        assert_eq!(bitrate.on_round_trip(200, start), Some(4_500_000));
        assert_eq!(bitrate.on_round_trip(200, start), Some(3_375_000));
        for _ in 0..20 {
            bitrate.on_round_trip(400, start);
        }
        assert_eq!(bitrate.bps(), 1_000_000, "never under 1 Mbit/s");
        // Between 100 and 150 ms it holds.
        assert_eq!(bitrate.on_round_trip(120, start), None);
        // Under 100 ms for 5 s, it climbs a tenth, and again 5 s later.
        assert_eq!(bitrate.on_round_trip(20, start), None);
        let later = start + Duration::from_secs(5);
        assert_eq!(bitrate.on_round_trip(20, later), Some(1_100_000));
        assert_eq!(
            bitrate.on_round_trip(20, later + Duration::from_secs(1)),
            None
        );
        let much_later = later + Duration::from_secs(300);
        for _ in 0..40 {
            bitrate.on_round_trip(20, much_later);
        }
        let mut at = much_later;
        for _ in 0..40 {
            at += Duration::from_secs(5);
            bitrate.on_round_trip(20, at);
        }
        assert_eq!(bitrate.bps(), 8_000_000, "never over 8 Mbit/s");
    }

    /// A NAL unit of `kind` after a 4-byte start code.
    fn nal(kind: u8, body: &[u8]) -> Vec<u8> {
        let mut unit = vec![0, 0, 0, 1, kind];
        unit.extend_from_slice(body);
        unit
    }

    #[test]
    fn nal_units_are_found_after_three_and_four_byte_start_codes() {
        let mut au = nal(0x67, &[1, 2]);
        au.extend([0, 0, 1, 0x68, 3]);
        au.extend(nal(0x65, &[4, 5, 6]));
        assert_eq!(nal_kinds(&au), [7, 8, 5]);
        assert!(nal_kinds(&[1, 2, 3]).is_empty());
    }

    #[test]
    fn a_key_frame_without_parameter_sets_gets_the_last_ones() {
        // A decoder that joins at a later key frame needs the SPS and PPS before it.
        let mut sets = ParameterSets::default();
        let mut first = nal(0x67, &[0x42, 0, 0x1E]);
        first.extend(nal(0x68, &[0xCE]));
        first.extend(nal(0x65, &[1]));
        assert_eq!(
            sets.complete(first.clone()),
            first,
            "the first has them already"
        );
        let later = nal(0x65, &[2]);
        let completed = sets.complete(later.clone());
        assert_eq!(nal_kinds(&completed), [7, 8, 5]);
        assert!(completed.ends_with(&later));
        // A P frame goes as it is.
        let delta = nal(0x41, &[3]);
        assert_eq!(sets.complete(delta.clone()), delta);
    }
}

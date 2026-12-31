//! HDR screenshots (B-36): a monitor in HDR is captured in scRGB (linear light, 16-bit
//! floats, 1.0 = 80 nits), and turned into the 8-bit sRGB a PNG holds, with the monitor's
//! SDR white at full white, so a snip isn't washed out.

/// A 16-bit float (IEEE 754 binary16) as an f32.
pub fn half_to_f32(half: u16) -> f32 {
    let sign = if half & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((half >> 10) & 0x1f);
    let mantissa = f32::from(half & 0x3ff);
    match exponent {
        0 => sign * mantissa * 2f32.powi(-24),
        31 if mantissa == 0.0 => sign * f32::INFINITY,
        31 => f32::NAN,
        _ => sign * (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15),
    }
}

/// Linear light (0 to 1) on sRGB's curve, as a byte.
fn srgb_byte(linear: f32) -> u8 {
    // NaN, negatives (outside sRGB's gamut) and highlights past SDR white clip.
    let v = if linear.is_nan() {
        0.0
    } else {
        linear.clamp(0.0, 1.0)
    };
    let encoded = if v <= 0.003_130_8 {
        12.92 * v
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    };
    (encoded * 255.0).round() as u8
}

/// scRGB pixels (RGBA, 16-bit floats, little-endian, 8 bytes each) as BGRA bytes: each
/// colour divided by `white` (the monitor's SDR white in scRGB: 2.5 for 200 nits), so SDR
/// white is 255; brighter light is clipped; then sRGB's curve. Alpha is opaque. Each
/// colour is looked up in a table of every half, built once a capture (13A fix X20: three
/// powf a pixel took about 0.5 s for a 4K snip in release, past NFR-8's 300 ms).
pub fn scrgb_to_bgra(pixels: &[u8], white: f32) -> Vec<u8> {
    let white = if white > 0.0 { white } else { 1.0 };
    let table = lookup_table(white);
    let byte =
        |p: &[u8; 8], i: usize| table[usize::from(u16::from_le_bytes([p[i * 2], p[i * 2 + 1]]))];
    let (whole, _) = pixels.as_chunks::<8>();
    let mut out = Vec::with_capacity(whole.len() * 4);
    for p in whole {
        out.extend_from_slice(&[byte(p, 2), byte(p, 1), byte(p, 0), 255]);
    }
    out
}

/// The byte each of the 65,536 halves becomes for `white`.
fn lookup_table(white: f32) -> Vec<u8> {
    (0..=u16::MAX)
        .map(|half| srgb_byte(half_to_f32(half) / white))
        .collect()
}

/// The BGRA bytes a capture keeps: SDR pixels as they came (`hdr_white` None), HDR ones
/// tone-mapped.
pub fn frame_pixels(raw: Vec<u8>, hdr_white: Option<f32>) -> Vec<u8> {
    match hdr_white {
        None => raw,
        Some(white) => scrgb_to_bgra(&raw, white),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One scRGB pixel's bytes.
    fn pixel(r: f32, g: f32, b: f32) -> Vec<u8> {
        [r, g, b, 1.0]
            .iter()
            .flat_map(|v| f32_to_half(*v).to_le_bytes())
            .collect()
    }

    /// The test's own encoder: exact for the values used here.
    fn f32_to_half(v: f32) -> u16 {
        if v == 0.0 {
            return 0;
        }
        let bits = v.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exponent = ((bits >> 23) & 0xff) as i32 - 127 + 15;
        let mantissa = ((bits >> 13) & 0x3ff) as u16;
        sign | ((exponent as u16) << 10) | mantissa
    }

    #[test]
    fn halves_read_as_their_values() {
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0x4000), 2.0);
        assert_eq!(half_to_f32(0x3800), 0.5);
        assert_eq!(half_to_f32(0xc000), -2.0);
        assert_eq!(half_to_f32(0x0000), 0.0);
        // Subnormals and infinity.
        assert!((half_to_f32(0x0001) - 5.960_464_5e-8).abs() < 1e-12);
        assert_eq!(half_to_f32(0x7c00), f32::INFINITY);
    }

    #[test]
    fn tonemap_maps_scrgb_white_to_255() {
        // A monitor whose SDR white is 200 nits: 2.5 in scRGB.
        let white = 2.5;
        let pixels = [
            pixel(2.5, 2.5, 2.5),
            pixel(0.0, 0.0, 0.0),
            // Brighter than SDR white (an HDR highlight): clipped to white, not wrapped.
            pixel(10.0, 10.0, 10.0),
            // Linear 0.2140 of white is sRGB's 128.
            pixel(0.214 * 2.5, 0.214 * 2.5, 0.214 * 2.5),
            // Red only: BGRA order.
            pixel(2.5, 0.0, 0.0),
            // Negative scRGB (out of sRGB's gamut) is held at 0.
            pixel(-1.0, 2.5, 2.5),
        ]
        .concat();
        let out = scrgb_to_bgra(&pixels, white);
        assert_eq!(out.len(), 6 * 4);
        assert_eq!(&out[0..4], &[255, 255, 255, 255]);
        assert_eq!(&out[4..8], &[0, 0, 0, 255]);
        assert_eq!(&out[8..12], &[255, 255, 255, 255]);
        assert!((i32::from(out[12]) - 128).abs() <= 1, "{:?}", &out[12..16]);
        assert_eq!(&out[16..20], &[0, 0, 255, 255]);
        assert_eq!(&out[20..24], &[255, 255, 0, 255]);
    }

    #[test]
    fn the_table_maps_every_half_as_the_curve_does() {
        // 13A fix X20: the table gives exactly what the curve gives, for every half.
        for white in [1.0, 2.5, 3.75] {
            let table = lookup_table(white);
            assert_eq!(table.len(), 65_536);
            for half in 0..=u16::MAX {
                let curve = srgb_byte(half_to_f32(half) / white);
                assert_eq!(table[usize::from(half)], curve, "{half:#06x} at {white}");
            }
        }
    }

    #[test]
    #[ignore = "a timing: run by hand in a release build"]
    fn a_4k_snip_tone_maps_within_nfr_8() {
        // 13A fix X20 (review A-M7): NFR-8 gives a snip 300 ms; three powf a pixel were
        // estimated at about a second for 3840 x 2160.
        let pixel = pixel(1.0, 0.5, 0.25);
        let pixels = pixel.repeat(3840 * 2160);
        let started = std::time::Instant::now();
        let out = scrgb_to_bgra(&pixels, 2.5);
        let took = started.elapsed();
        eprintln!("3840x2160 tone-mapped in {took:?}");
        assert_eq!(out.len(), 3840 * 2160 * 4);
        assert!(took < std::time::Duration::from_millis(300), "{took:?}");
    }

    #[test]
    fn sdr_outputs_skip_tonemapping() {
        let bgra = vec![10, 20, 30, 255, 40, 50, 60, 255];
        assert_eq!(frame_pixels(bgra.clone(), None), bgra);
        // An HDR frame comes as 8 bytes a pixel and leaves as 4.
        let hdr = pixel(2.5, 2.5, 2.5);
        assert_eq!(frame_pixels(hdr, Some(2.5)), [255, 255, 255, 255]);
    }
}

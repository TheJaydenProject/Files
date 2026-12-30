//! Recordings for tests: made with the sink recordings use, in a temp folder.

use std::path::{Path, PathBuf};

use files_win::{AudioFormat, Mp4Sink, VideoFormat};

/// Whether this PC can encode H.264 (CI's Windows Server image can't): tests that need
/// it say so and stop there.
pub fn encoder_here() -> bool {
    if files_win::can_encode_h264() {
        return true;
    }
    assert!(
        std::env::var_os("CI").is_some(),
        "this PC should have Media Foundation's H.264 encoder"
    );
    eprintln!("skipped: no H.264 encoder here");
    false
}

/// Frame `n`'s colour (blue, green, red): it changes each frame.
pub fn shade(n: u32) -> [u8; 3] {
    let step = (n * 20 % 200) as u8;
    [20 + step, 128, 220 - step]
}

/// A 320 x 240 recording `name` of `seconds` at 10 frames a second (a key frame each
/// second, as every recording has), with a quiet tone when `with_sound`.
pub fn recording(dir: &Path, name: &str, seconds: u32, with_sound: bool) -> PathBuf {
    let path = dir.join(name);
    let video = VideoFormat {
        width: 320,
        height: 240,
        fps: 10,
        bitrate: 800_000,
    };
    let tone = AudioFormat {
        sample_rate: 48_000,
        channels: 2,
    };
    let sound: &[AudioFormat] = if with_sound { &[tone] } else { &[] };
    let mut sink = Mp4Sink::create(&path, video, sound, None).unwrap();
    for n in 0..seconds * 10 {
        let [b, g, r] = shade(n);
        let pixels: Vec<u8> = (0..320 * 240).flat_map(|_| [b, g, r, 255]).collect();
        sink.push_bgra(&pixels, i64::from(n) * 1_000_000).unwrap();
        if with_sound {
            let samples: Vec<i16> = (0..4_800)
                .flat_map(|i| {
                    let t = f64::from(n * 4_800 + i) / 48_000.0;
                    let v = ((t * 440.0 * std::f64::consts::TAU).sin() * 3_000.0) as i16;
                    [v, v]
                })
                .collect();
            sink.push_audio(0, &samples, i64::from(n) * 1_000_000)
                .unwrap();
        }
    }
    sink.finish().unwrap();
    path
}

/// Whether two colours are the same but for H.264's loss.
pub fn close(a: [u8; 3], b: [u8; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 12)
}

/// The middle pixel's blue, green and red of a BGRA picture.
pub fn middle(pixels: &[u8], width: u32, height: u32) -> [u8; 3] {
    let at = ((height / 2 * width + width / 2) * 4) as usize;
    [pixels[at], pixels[at + 1], pixels[at + 2]]
}

//! B-10: on a PC without ffmpeg, snips, MP4 and GIF recordings, trims and video
//! thumbnails all work. The test runs itself again as a child whose PATH holds only
//! Windows' own folders (nothing on the machine is uninstalled or renamed), and the child
//! does each of them.

use std::path::{Path, PathBuf};
use std::process::Command;

use files_media::{Frame, GifWriter, TrimOutcome};
use files_win::{AudioFormat, Mp4Sink, VideoFormat};

/// Set in the child, which does the work.
const CHILD: &str = "FILES_WITHOUT_FFMPEG_CHILD";

/// Windows' own folders: every DLL Files loads is there, and no ffmpeg.
fn windows_only_path() -> String {
    let windows = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    format!(r"{windows}\System32;{windows}")
}

#[test]
fn works_without_ffmpeg() {
    if std::env::var_os(CHILD).is_some() {
        every_step_without_ffmpeg();
        return;
    }
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["works_without_ffmpeg", "--exact", "--nocapture"])
        .env("PATH", windows_only_path())
        .env(CHILD, "1")
        .status()
        .unwrap();
    assert!(status.success(), "the child with no ffmpeg on PATH failed");
}

/// A 320 x 240 recording of 2 s at 10 frames a second with a quiet tone.
fn recording(dir: &Path) -> PathBuf {
    let path = dir.join("clip.mp4");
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
    let mut sink = Mp4Sink::create(&path, video, &[tone], None).unwrap();
    for n in 0..20u32 {
        let shade = (n * 12) as u8;
        let pixels: Vec<u8> = (0..320 * 240)
            .flat_map(|_| [shade, 128, 255 - shade, 255])
            .collect();
        sink.push_bgra(&pixels, i64::from(n) * 1_000_000).unwrap();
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
    sink.finish().unwrap();
    path
}

fn every_step_without_ffmpeg() {
    // Nothing called ffmpeg can be found from here.
    let found = Command::new("where").arg("ffmpeg").output().unwrap();
    assert!(!found.status.success(), "ffmpeg is on this PATH");
    if !files_win::can_encode_h264() {
        assert!(
            std::env::var_os("CI").is_some(),
            "this PC should have Media Foundation's H.264 encoder"
        );
        eprintln!("skipped: no H.264 encoder here");
        return;
    }
    let dir = tempfile::tempdir().unwrap();

    // A snip: a still as PNG, Files' own encoder.
    let pixels: Vec<u8> = (0..64u32 * 48)
        .flat_map(|i| [(i % 256) as u8, 90, 200, 255])
        .collect();
    let png = files_media::encode_png(&Frame::new(64, 48, pixels).unwrap()).unwrap();
    assert_eq!(&png[1..4], b"PNG");

    // An MP4 recording, through Media Foundation.
    let mp4 = recording(dir.path());
    let info = files_win::media_info(&mp4).unwrap();
    assert_eq!((info.frames, info.audio_tracks), (20, 1));

    // A GIF recording, Files' own encoder, and the MP4 of it.
    let gif_path = dir.path().join("clip.gif");
    let mut gif = GifWriter::new(&gif_path, 64, 48, 10).unwrap();
    for n in 0..5u8 {
        let pixels: Vec<u8> = (0..64u32 * 48)
            .flat_map(|_| [n * 40, 100, 50, 255])
            .collect();
        gif.push(&pixels).unwrap();
    }
    assert!(gif.finish().unwrap() > 0);
    assert_eq!(
        files_media::gif_to_mp4(&gif_path, &dir.path().join("from-gif.mp4"))
            .unwrap()
            .frames,
        5
    );

    // Trims: one copied as stored from the key frame at 1 s, one encoded again.
    let kept = files_media::trim(&mp4, &dir.path().join("lossless.mp4"), 1_000, 1_900).unwrap();
    assert_eq!(kept, TrimOutcome::Lossless);
    let again = files_media::trim(&mp4, &dir.path().join("again.mp4"), 500, 1_500).unwrap();
    assert_eq!(again, TrimOutcome::ReEncoded);

    // A video thumbnail, from Windows' own thumbnailer.
    let _com = files_win::ComApartment::enter();
    let thumb = files_win::shell_thumbnail(&mp4, 128).unwrap();
    assert!(thumb.width > 0 && thumb.height > 0 && !thumb.bytes.is_empty());
}

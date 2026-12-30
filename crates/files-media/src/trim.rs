//! Trimming a recording (DESIGN FR-16, Part II `captures.trim`): a cut that starts on a
//! key frame copies the pictures and sound as stored (lossless); any other is decoded
//! and encoded again. And the trim dialog's filmstrip: a small picture of each key frame.

use std::path::Path;

use files_win::{AudioFormat, Decoded, MediaReader, Mp4Sink, VideoFormat};

use crate::MediaError;
use crate::frame::Frame;
use crate::keyframes::read_index;
use crate::png::encode_png;

/// A picture this close before the start still counts as at it: times given in
/// milliseconds round away up to half of one.
const ROUNDING_100NS: i64 = 10_000;
/// The shortest trim, as the dialog's rule says.
const SHORTEST_MS: u64 = 100;

/// How a trim was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimOutcome {
    /// Copied as stored, from a key frame: nothing lost.
    Lossless,
    /// Decoded and encoded again, as it doesn't start on a key frame.
    ReEncoded,
}

fn failed(e: std::io::Error) -> MediaError {
    MediaError::Failed(e.to_string())
}

/// `ms` as the trim dialog writes times: "0:04.0", "12:30.5", "1:02:03.4".
pub fn clock_text(ms: u64) -> String {
    let tenths = (ms + 50) / 100;
    let (hours, minutes) = (tenths / 36_000, tenths / 600 % 60);
    let (seconds, tenth) = (tenths / 10 % 60, tenths % 10);
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}.{tenth}")
    } else {
        format!("{minutes}:{seconds:02}.{tenth}")
    }
}

/// Why a trim from `start_ms` to `end_ms` of a recording `duration_ms` long can't be
/// made, in the dialog's words; None when it can.
pub fn trim_problem(start_ms: u64, end_ms: u64, duration_ms: u64) -> Option<String> {
    let fits = start_ms < end_ms && end_ms - start_ms >= SHORTEST_MS && end_ms <= duration_ms;
    (!fits).then(|| {
        format!(
            "Start must be before the end, at least 0.1 s apart, within {}",
            clock_text(duration_ms)
        )
    })
}

/// The recording at `src` from `start_ms` to `end_ms`, as a new MP4 at `dst`: copied as
/// stored when it starts on a key frame (and pictures are stored in the order they
/// show), otherwise encoded again.
pub fn trim(src: &Path, dst: &Path, start_ms: u64, end_ms: u64) -> Result<TrimOutcome, MediaError> {
    let index = read_index(src)?;
    if let Some(problem) = trim_problem(start_ms, end_ms, index.duration_ms) {
        return Err(MediaError::Failed(problem));
    }
    let (start, end) = (start_ms as i64 * 10_000, end_ms as i64 * 10_000);
    let on_key = index
        .pictures
        .iter()
        .any(|p| p.key && p.ts_ms.abs_diff(start_ms) <= 1);
    if on_key && !index.reorders {
        // A stream Media Foundation won't copy as stored is still trimmed, encoded again.
        if files_win::copy_range(src, dst, start, end).is_ok() {
            return Ok(TrimOutcome::Lossless);
        }
        let _ = std::fs::remove_file(dst);
    }
    reencode(src, dst, start, end)?;
    Ok(TrimOutcome::ReEncoded)
}

/// `src` from `start` to `end` (100 ns units), decoded and encoded again into `dst`:
/// the pictures at the source's own size (even sides) and rate, the sound as AAC.
fn reencode(src: &Path, dst: &Path, start: i64, end: i64) -> Result<(), MediaError> {
    let mut reader = MediaReader::open(src, true).map_err(failed)?;
    let (width, height) = ((reader.width & !1).max(2), (reader.height & !1).max(2));
    let fps = (reader.fps.round() as u32).clamp(1, 240);
    let video = VideoFormat {
        width,
        height,
        fps,
        bitrate: (width * height * fps / 10).max(100_000),
    };
    // Every sound track, each as one of its own (two-track recordings keep both).
    let sound: Vec<AudioFormat> = reader.sound.clone();
    let mut sink = Mp4Sink::create(dst, video, &sound, None).map_err(failed)?;
    reader.seek(start).map_err(failed)?;
    let mut pictures_done = false;
    let mut sound_done = vec![false; sound.len()];
    let mut pictures = 0u32;
    while !(pictures_done && sound_done.iter().all(|done| *done)) {
        let Some(decoded) = reader.decode_next().map_err(failed)? else {
            break;
        };
        match decoded {
            Decoded::Picture(frame) => {
                if pictures_done || frame.at_100ns + ROUNDING_100NS < start {
                    continue;
                }
                if frame.at_100ns >= end {
                    pictures_done = true;
                    continue;
                }
                let pixels = if (frame.width, frame.height) == (width, height) {
                    frame.pixels
                } else {
                    Frame::new(frame.width, frame.height, frame.pixels)?
                        .crop(0, 0, width, height)
                        .pixels
                };
                sink.push_bgra(&pixels, (frame.at_100ns - start).max(0))
                    .map_err(failed)?;
                pictures += 1;
            }
            Decoded::Sound {
                track,
                at_100ns,
                samples,
            } => {
                let Some(format) = sound
                    .get(track)
                    .filter(|_| !sound_done.get(track).copied().unwrap_or(true))
                else {
                    continue;
                };
                if at_100ns >= end {
                    sound_done[track] = true;
                    continue;
                }
                let channels = format.channels.max(1) as usize;
                let rate = i64::from(format.sample_rate.max(1));
                let lasts = (samples.len() / channels) as i64 * 10_000_000 / rate;
                if at_100ns + lasts <= start {
                    continue;
                }
                // Only the part between the start and the end.
                let to_sample =
                    |t: i64| ((t * rate / 10_000_000) as usize * channels).min(samples.len());
                let from = to_sample((start - at_100ns).max(0));
                let until = to_sample((end - at_100ns).min(lasts));
                if from < until {
                    sink.push_audio(track, &samples[from..until], (at_100ns - start).max(0))
                        .map_err(failed)?;
                }
            }
        }
    }
    if pictures == 0 {
        return Err(MediaError::Failed(
            "No picture falls between the start and the end.".to_owned(),
        ));
    }
    sink.finish().map_err(failed)
}

/// A PNG of each of `times_ms` (key frames) in the recording at `src`, at most
/// `max_width` wide.
pub fn filmstrip(src: &Path, times_ms: &[u64], max_width: u32) -> Result<Vec<Vec<u8>>, MediaError> {
    let mut reader = MediaReader::open(src, false).map_err(failed)?;
    let width = max_width.min(reader.width).max(1);
    let height = ((u64::from(reader.height) * u64::from(width) + u64::from(reader.width) / 2)
        / u64::from(reader.width.max(1)))
    .max(1) as u32;
    let mut strip = Vec::with_capacity(times_ms.len());
    for &ms in times_ms {
        reader.seek(ms as i64 * 10_000).map_err(failed)?;
        let frame = loop {
            match reader.decode_next().map_err(failed)? {
                Some(Decoded::Picture(frame)) => break frame,
                Some(Decoded::Sound { .. }) => {}
                None => {
                    return Err(MediaError::Failed(
                        "The recording ended before one of its key frames.".to_owned(),
                    ));
                }
            }
        };
        let small = Frame::new(frame.width, frame.height, frame.pixels)?.scaled(width, height);
        strip.push(encode_png(&small)?);
    }
    Ok(strip)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyframes::read_index;
    use crate::test_media::{close, encoder_here, middle, recording, shade};

    #[test]
    fn times_read_as_the_dialog_writes_them() {
        assert_eq!(clock_text(0), "0:00.0");
        assert_eq!(clock_text(4_000), "0:04.0");
        assert_eq!(clock_text(62_450), "1:02.5");
        assert_eq!(clock_text(750_500), "12:30.5");
        assert_eq!(clock_text(3_723_400), "1:02:03.4");
    }

    #[test]
    fn a_trim_outside_the_rules_is_refused() {
        let rule =
            Some("Start must be before the end, at least 0.1 s apart, within 0:04.0".to_owned());
        assert_eq!(trim_problem(3_000, 1_000, 4_000), rule, "end before start");
        assert_eq!(trim_problem(1_000, 1_050, 4_000), rule, "under 0.1 s apart");
        assert_eq!(trim_problem(1_000, 5_000, 4_000), rule, "past the end");
        assert_eq!(trim_problem(1_000, 1_100, 4_000), None);
        assert_eq!(trim_problem(0, 4_000, 4_000), None, "the whole recording");
    }

    #[test]
    fn trim_on_keyframe_is_lossless_and_exact() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let src = recording(dir.path(), "clip.mp4", 4, true);
        let dst = dir.path().join("cut.mp4");
        assert_eq!(
            trim(&src, &dst, 1_000, 3_000).unwrap(),
            TrimOutcome::Lossless
        );
        let before = read_index(&src).unwrap();
        let after = read_index(&dst).unwrap();
        let stored = |index: &crate::keyframes::Mp4Index| -> Vec<u32> {
            index.pictures.iter().map(|p| p.bytes).collect()
        };
        assert_eq!(
            stored(&after),
            stored(&before)[10..30],
            "the pictures from 1 s to 3 s, byte for byte"
        );
        assert_eq!(after.pictures[0].ts_ms, 0);
        assert!(
            after.duration_ms.abs_diff(2_000) <= 100,
            "{}",
            after.duration_ms
        );
        assert_eq!(files_win::media_info(&dst).unwrap().audio_tracks, 1);
    }

    #[test]
    fn trim_off_keyframe_reencodes_the_range() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let src = recording(dir.path(), "clip.mp4", 4, true);
        let dst = dir.path().join("cut.mp4");
        assert_eq!(
            trim(&src, &dst, 1_500, 3_000).unwrap(),
            TrimOutcome::ReEncoded
        );
        let after = read_index(&dst).unwrap();
        assert_eq!(
            after.pictures.len(),
            15,
            "1.5 s to 3 s at 10 frames a second"
        );
        assert!(after.pictures[0].key, "it starts on a key frame of its own");
        let mut reader = files_win::MediaReader::open(&dst, false).unwrap();
        let Some(files_win::Decoded::Picture(first)) = reader.decode_next().unwrap() else {
            panic!("a picture");
        };
        let seen = middle(&first.pixels, first.width, first.height);
        assert!(close(seen, shade(15)), "the picture at 1.5 s: {seen:?}");
        assert_eq!(files_win::media_info(&dst).unwrap().audio_tracks, 1);
        // Refused before anything is written.
        let refused = trim(&src, &dir.path().join("no.mp4"), 3_000, 1_000).unwrap_err();
        assert_eq!(
            refused.to_string(),
            "Start must be before the end, at least 0.1 s apart, within 0:04.0"
        );
        assert!(!dir.path().join("no.mp4").exists());
    }

    #[test]
    fn an_off_keyframe_trim_keeps_every_sound_track() {
        // "Record sound as two tracks" (the PC and the microphone): a re-encoded trim keeps
        // both, as a lossless one does (A-10).
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("two.mp4");
        let video = VideoFormat {
            width: 160,
            height: 120,
            fps: 10,
            bitrate: 300_000,
        };
        let tone = AudioFormat {
            sample_rate: 48_000,
            channels: 2,
        };
        let mut sink = Mp4Sink::create(&src, video, &[tone, tone], None).unwrap();
        for n in 0..30i64 {
            let shade = shade(n as u32);
            let pixels: Vec<u8> = (0..160 * 120)
                .flat_map(|_| [shade[2], shade[1], shade[0], 255])
                .collect();
            sink.push_bgra(&pixels, n * 1_000_000).unwrap();
            for track in 0..2 {
                sink.push_audio(track, &[0i16; 9_600], n * 1_000_000)
                    .unwrap();
            }
        }
        sink.finish().unwrap();
        assert_eq!(files_win::media_info(&src).unwrap().audio_tracks, 2);
        let dst = dir.path().join("cut.mp4");
        assert_eq!(
            trim(&src, &dst, 1_500, 2_500).unwrap(),
            TrimOutcome::ReEncoded
        );
        assert_eq!(files_win::media_info(&dst).unwrap().audio_tracks, 2);
    }

    #[test]
    fn each_key_frame_gets_a_small_picture() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let src = recording(dir.path(), "clip.mp4", 4, false);
        let strip = filmstrip(&src, &[0, 1_000, 2_000, 3_000], 160).unwrap();
        assert_eq!(strip.len(), 4);
        for png in &strip {
            assert_eq!(&png[1..4], b"PNG");
            let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
            let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
            assert_eq!((width, height), (160, 120));
        }
    }
}

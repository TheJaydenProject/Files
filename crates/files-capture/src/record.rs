//! Recording the screen (DESIGN FR-16, D-34): a picked region or a followed window,
//! encoded on the GPU into an MP4 at the screen's own size and refresh rate, with the
//! PC's sound, while the recording bar offers Pause or Resume, Stop and Abort.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use files_media::{RecordingPlan, SourceSize};
use files_win::{
    AudioFormat, BarAction, ClipFormat, FeedSource, FrameComposer, Gpu, GpuTexture, KeepAwake,
    Mp4Sink, RecordBar, ScreenFeed, SoundCapture, SoundSource, VideoFormat,
};

use crate::messages::{CaptureDone, CaptureKind, CaptureSettings};
use crate::overlay::{Point, Rect};
use crate::pacing::{Pacer, drop_files};
use crate::still::capture_path;

/// What a recording takes, once picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordTarget {
    Region(Rect),
    /// A window followed until it closes, with where it was when recording started.
    Window {
        hwnd: isize,
        start: Rect,
    },
}

/// What the bar or main asks of a recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Control {
    PauseResume,
    Stop,
    Abort,
}

/// The longest a recording loop sleeps, so controls and new frames are taken promptly.
const LONGEST_NAP: Duration = Duration::from_millis(4);
/// The PC's sound falling this far behind the picture (loopback says nothing while
/// nothing plays) is made up with silence.
const SOUND_SLACK_100NS: i64 = 3_000_000;

/// One sound track being recorded: what it delivers, and how much it has written.
struct Track {
    _capture: SoundCapture,
    format: AudioFormat,
    chunks: mpsc::Receiver<Vec<i16>>,
    written_frames: i64,
}

impl Track {
    fn start(source: SoundSource) -> Option<Track> {
        let (send, chunks) = mpsc::channel();
        let capture = SoundCapture::start(source, move |samples| {
            let _ = send.send(samples.to_vec());
        })
        .ok()?;
        Some(Track {
            format: capture.format,
            _capture: capture,
            chunks,
            written_frames: 0,
        })
    }

    fn time_100ns(&self) -> i64 {
        self.written_frames * 10_000_000 / i64::from(self.format.sample_rate.max(1))
    }
}

/// How a recording went (NFR-9): frames written, and those written more than a frame's
/// time late (dropped, as far as a viewer can tell).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecordingStats {
    pub frames: u64,
    pub late: u64,
}

/// Records `target` into the captures folder until stopped (Done, the file kept) or
/// aborted (None, nothing kept), telling `on_paused` as the pause button is pressed;
/// `stats` says how it went.
pub fn record_mp4(
    target: RecordTarget,
    settings: &CaptureSettings,
    controls: mpsc::Receiver<Control>,
    bar_controls: mpsc::Sender<Control>,
    on_paused: &dyn Fn(bool),
    stats: &mut RecordingStats,
) -> Result<Option<CaptureDone>, String> {
    let text = |e: std::io::Error| e.to_string();
    let monitors = files_win::monitors().map_err(text)?;
    let (rect, source) = match target {
        RecordTarget::Region(region) => {
            let parts = monitors
                .iter()
                .filter(|m| rect_of(m.rect).intersect(region).is_some())
                .map(|m| (m.handle, m.rect))
                .collect();
            (
                region,
                FeedSource::Region {
                    monitors: parts,
                    region: win_rect(region),
                },
            )
        }
        RecordTarget::Window { hwnd, start } => (start, FeedSource::Window(hwnd)),
    };
    let centre = Point {
        x: rect.x + rect.width / 2,
        y: rect.y + rect.height / 2,
    };
    let refresh = monitors
        .iter()
        .find(|m| rect_of(m.rect).contains(centre))
        .or_else(|| monitors.iter().find(|m| m.primary))
        .map_or(60.0, |m| m.refresh_hz);
    let plan = files_media::plan(
        SourceSize {
            width: rect.width.max(1) as u32,
            height: rect.height.max(1) as u32,
        },
        refresh,
        settings.max_fps,
    );
    let gpu = Gpu::new().map_err(text)?;
    let mut feed = ScreenFeed::start(&gpu, source, true).map_err(text)?;
    let mut composer = FrameComposer::new(
        &gpu,
        (rect.width.max(1) as u32, rect.height.max(1) as u32),
        (plan.width, plan.height),
    )
    .map_err(text)?;
    let mut tracks: Vec<Track> = Track::start(SoundSource::System).into_iter().collect();
    if settings.audio_two_tracks
        && let Some(microphone) = Track::start(SoundSource::Microphone)
    {
        tracks.push(microphone);
    }
    let formats: Vec<AudioFormat> = tracks.iter().map(|t| t.format).collect();
    let path = capture_path(&settings.folder, files_win::local_now(), "mp4", &|p| {
        p.exists()
    });
    if let Some(month) = path.parent() {
        std::fs::create_dir_all(month).map_err(text)?;
    }
    let partial = path.with_extension("mp4.files-partial");
    let video = VideoFormat {
        width: plan.width,
        height: plan.height,
        fps: plan.fps,
        bitrate: plan.bitrate_bps,
    };
    let mut sink = Mp4Sink::create(&partial, video, &formats, Some(&gpu)).map_err(text)?;
    let awake = KeepAwake::new("Files is recording").ok();
    let bar = RecordBar::show(win_rect(rect), false, move |action| {
        let _ = bar_controls.send(match action {
            BarAction::PauseResume => Control::PauseResume,
            BarAction::Stop => Control::Stop,
            BarAction::Abort => Control::Abort,
        });
    })
    .ok();
    let mut pacer: Option<Pacer> = None;
    let mut last: Option<GpuTexture> = None;
    let mut ended = None;
    let kept = loop {
        let mut stop = None;
        while let Ok(control) = controls.try_recv() {
            match control {
                Control::PauseResume => {
                    if let Some(pacer) = pacer.as_mut() {
                        let now = Instant::now();
                        let paused = !pacer.is_paused();
                        if paused {
                            pacer.pause(now);
                        } else {
                            pacer.resume(now);
                        }
                        if let Some(bar) = &bar {
                            bar.set_paused(paused);
                        }
                        on_paused(paused);
                    }
                }
                Control::Stop => stop = Some(true),
                Control::Abort => stop = Some(false),
            }
        }
        if let Some(keep) = stop {
            break keep;
        }
        if feed.has_ended() {
            ended = Some(if matches!(target, RecordTarget::Window { .. }) {
                Ended::WindowClosed
            } else {
                Ended::DisplayChanged
            });
            break true;
        }
        if feed.take_new(&gpu).map_err(text)? {
            last = feed.frame(&gpu, &mut composer).map_err(text)?;
        }
        let Some(frame) = last.as_ref() else {
            std::thread::sleep(LONGEST_NAP);
            continue;
        };
        // The clock starts with the first frame, so the file starts with a picture.
        let pacer = pacer.get_or_insert_with(|| Pacer::new(plan.fps, Instant::now()));
        let now = Instant::now();
        for n in pacer.due(now) {
            sink.push_texture(frame, pacer.timestamp(n)).map_err(text)?;
        }
        let picture_time = pacer.timestamp(pacer.written());
        for (index, track) in tracks.iter_mut().enumerate() {
            while let Ok(chunk) = track.chunks.try_recv() {
                if pacer.is_paused() {
                    continue;
                }
                sink.push_audio(index, &chunk, track.time_100ns())
                    .map_err(text)?;
                track.written_frames +=
                    chunk.len() as i64 / i64::from(track.format.channels.max(1));
            }
            let behind = picture_time - track.time_100ns();
            if !pacer.is_paused() && behind > SOUND_SLACK_100NS {
                let frames = behind * i64::from(track.format.sample_rate) / 10_000_000;
                let silence = vec![0i16; frames.max(0) as usize * track.format.channels as usize];
                sink.push_audio(index, &silence, track.time_100ns())
                    .map_err(text)?;
                track.written_frames += frames.max(0);
            }
        }
        std::thread::sleep(pacer.wait(Instant::now()).min(LONGEST_NAP));
    };
    drop(bar);
    if let Some(pacer) = &pacer {
        *stats = RecordingStats {
            frames: pacer.written(),
            late: pacer.late(),
        };
    }
    if !kept || pacer.is_none() {
        // Abort, or nothing came to record: nothing is kept.
        drop(sink);
        let _ = std::fs::remove_file(&partial);
        drop(awake);
        return Ok(None);
    }
    sink.finish().map_err(text)?;
    let path = keep_as(&partial, &path).map_err(text)?;
    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let mut note = recording_note(&plan, ended);
    if settings.copy_recordings
        && let Err(e) = files_win::clipboard_set(&[(
            ClipFormat::Files,
            drop_files(std::slice::from_ref(&path)),
        )])
    {
        let words = format!("It isn't on the clipboard: {e}");
        note = Some(note.map_or(words.clone(), |n| format!("{n} {words}")));
    }
    keep_awake_after(awake, settings.keep_awake);
    Ok(Some(CaptureDone {
        path,
        kind: CaptureKind::Mp4,
        bytes,
        region: match target {
            RecordTarget::Region(r) => Some([r.x, r.y, r.width, r.height]),
            RecordTarget::Window { .. } => None,
        },
        note,
    }))
}

/// Moves the finished `partial` to `wanted`, or the next free name beside it.
fn keep_as(partial: &Path, wanted: &Path) -> std::io::Result<PathBuf> {
    let mut path = wanted.to_path_buf();
    let mut n = 2;
    while path.exists() {
        let stem = wanted
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        path = wanted.with_file_name(format!("{stem} ({n}).mp4"));
        n += 1;
    }
    std::fs::rename(partial, &path)?;
    Ok(path)
}

/// `captures.keep_awake`: the PC stays awake that many minutes after a recording.
fn keep_awake_after(awake: Option<KeepAwake>, minutes: u32) {
    if minutes == 0 {
        return;
    }
    if let Some(awake) = awake {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(u64::from(minutes) * 60));
            drop(awake);
        });
    }
}

fn rect_of(r: files_win::Rect) -> Rect {
    Rect {
        x: r.left,
        y: r.top,
        width: r.width(),
        height: r.height(),
    }
}

fn win_rect(r: Rect) -> files_win::Rect {
    files_win::Rect {
        left: r.x,
        top: r.y,
        right: r.x + r.width,
        bottom: r.y + r.height,
    }
}

/// Why a recording ended before it was stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The followed window closed.
    WindowClosed,
    /// A monitor changed resolution or went away.
    DisplayChanged,
}

/// "Record 1280x720 here": a region of `size` (even, at most the monitor's) centred on
/// the pointer and kept inside `monitor`.
pub fn region_at_pointer(size: (i32, i32), pointer: Point, monitor: Rect) -> Rect {
    let width = (size.0.min(monitor.width) & !1).max(2);
    let height = (size.1.min(monitor.height) & !1).max(2);
    let x = (pointer.x - width / 2).clamp(monitor.x, monitor.x + monitor.width - width);
    let y = (pointer.y - height / 2).clamp(monitor.y, monitor.y + monitor.height - height);
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// What the finished-recording note adds to where the file went.
pub fn recording_note(plan: &RecordingPlan, ended: Option<Ended>) -> Option<String> {
    let mut parts = Vec::new();
    if plan.scaled_down {
        parts.push(format!(
            "It was scaled down to {} × {}, the most H.264 hardware encoders take.",
            plan.width, plan.height
        ));
    }
    match ended {
        Some(Ended::WindowClosed) => {
            parts.push("The window closed, so the recording ended there.".to_owned());
        }
        Some(Ended::DisplayChanged) => {
            parts.push("The display changed, so the recording ended there.".to_owned());
        }
        None => {}
    }
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// `captures.size` ("1280x720") as a width and height; None when it isn't one.
pub fn preset_size(text: &str) -> Option<(i32, i32)> {
    let lower = text.trim().to_ascii_lowercase();
    let (width, height) = lower.split_once('x')?;
    let width: i32 = width.trim().parse().ok()?;
    let height: i32 = height.trim().parse().ok()?;
    (width > 0 && height > 0).then_some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The primary monitor as a region.
    fn primary() -> Rect {
        let monitors = files_win::monitors().unwrap();
        let primary = monitors.iter().find(|m| m.primary).unwrap();
        rect_of(primary.rect)
    }

    /// Records `target` for `seconds` into a temp folder, then stops: the file and stats.
    fn record_for(
        target: RecordTarget,
        seconds: u64,
        max_fps: u32,
    ) -> (CaptureDone, RecordingStats) {
        let dir = tempfile::tempdir().unwrap();
        let settings = CaptureSettings {
            folder: dir.path().to_path_buf(),
            max_fps,
            copy_recordings: false,
            ..CaptureSettings::default()
        };
        let (controls, heard) = mpsc::channel();
        let stopper = controls.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(seconds));
            let _ = stopper.send(Control::Stop);
        });
        let mut stats = RecordingStats::default();
        let done = record_mp4(target, &settings, heard, controls, &|_| {}, &mut stats)
            .unwrap()
            .unwrap();
        // Kept past the folder's removal for the asserts on what it held.
        let info = files_win::media_info(&done.path).unwrap();
        assert!(info.frames > 0);
        std::mem::forget(dir);
        (done, stats)
    }

    // E-5 and NFR-9, for the owner on the reference PC: it records the primary screen for
    // 60 s, so it never runs anywhere else. `cargo test -p files-capture records_1440p60
    // -- --ignored`, once as is and once with max_fps 144 (edit the call), then put both
    // results in DESIGN 12.
    #[test]
    #[ignore]
    fn records_1440p60_without_drops() {
        let (done, stats) = record_for(RecordTarget::Region(primary()), 60, 60);
        let share = stats.late as f64 / stats.frames.max(1) as f64;
        eprintln!(
            "{}: {} frames, {} late ({:.3} %)",
            done.path.display(),
            stats.frames,
            stats.late,
            share * 100.0
        );
        assert!(share < 0.001, "dropped frames under 0.1 %");
    }

    // For the owner: change the primary screen's resolution during the 20 s; the file ends
    // there, playable, and the note says so.
    #[test]
    #[ignore]
    fn display_change_finishes_a_playable_file() {
        let (done, _) = record_for(RecordTarget::Region(primary()), 20, 60);
        assert_eq!(
            done.note.as_deref(),
            Some("The display changed, so the recording ended there.")
        );
    }

    const SCREEN: Rect = Rect {
        x: 0,
        y: 0,
        width: 2560,
        height: 1440,
    };

    #[test]
    fn the_preset_is_centred_on_the_pointer_and_kept_on_the_monitor() {
        let middle = region_at_pointer((1280, 720), Point { x: 1280, y: 720 }, SCREEN);
        assert_eq!(
            middle,
            Rect {
                x: 640,
                y: 360,
                width: 1280,
                height: 720
            }
        );
        let corner = region_at_pointer((1280, 720), Point { x: 10, y: 1430 }, SCREEN);
        assert_eq!((corner.x, corner.y), (0, 720), "kept inside");
        // Bigger than the monitor: the monitor.
        let huge = region_at_pointer((4000, 3000), Point { x: 5, y: 5 }, SCREEN);
        assert_eq!(huge, SCREEN);
        // A monitor left of the primary, at negative x.
        let left = Rect {
            x: -1920,
            y: 0,
            width: 1920,
            height: 1080,
        };
        let there = region_at_pointer((1280, 720), Point { x: -100, y: 100 }, left);
        assert_eq!((there.x, there.y), (-1280, 0));
    }

    #[test]
    fn the_preset_reads_width_by_height() {
        assert_eq!(preset_size("1280x720"), Some((1280, 720)));
        assert_eq!(preset_size(" 1920 X 1080 "), Some((1920, 1080)));
        assert_eq!(preset_size("big"), None);
        assert_eq!(preset_size("0x720"), None);
    }

    #[test]
    fn the_note_says_when_a_recording_was_scaled_or_cut_short() {
        let plain = RecordingPlan {
            width: 1920,
            height: 1080,
            fps: 60,
            bitrate_bps: 12_441_600,
            scaled_down: false,
        };
        assert_eq!(recording_note(&plain, None), None);
        let wide = RecordingPlan {
            width: 4096,
            height: 1316,
            scaled_down: true,
            ..plain
        };
        assert_eq!(
            recording_note(&wide, None).as_deref(),
            Some("It was scaled down to 4096 × 1316, the most H.264 hardware encoders take.")
        );
        assert_eq!(
            recording_note(&plain, Some(Ended::WindowClosed)).as_deref(),
            Some("The window closed, so the recording ended there.")
        );
        assert_eq!(
            recording_note(&wide, Some(Ended::DisplayChanged)).as_deref(),
            Some(
                "It was scaled down to 4096 × 1316, the most H.264 hardware encoders take. The display changed, so the recording ended there."
            )
        );
    }
}

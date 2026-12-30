//! Recording the screen (DESIGN FR-16, D-34): a picked region or a followed window,
//! encoded on the GPU into an MP4 at the screen's own size and refresh rate with the
//! PC's sound, or into a GIF at its own rate, while the recording bar offers Pause or
//! Resume, Stop and Abort (Cancel the GIF).

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use files_media::{GifWriter, MediaError, RecordingPlan, SourceSize};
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

/// What a recording is written as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordForm {
    /// H.264 on the GPU with the PC's sound, at the screen's own size and rate (D-34).
    Mp4,
    /// 256 colours a frame at `captures.gif_fps`, the source's own size, no sound.
    Gif,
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

/// Where a recording's frames go.
enum Output {
    Mp4 {
        sink: Mp4Sink,
        tracks: Vec<Track>,
    },
    /// `fresh`: a new picture came since the last GIF frame, so the next one reads it
    /// back from the GPU; otherwise the last frame only shows longer.
    Gif {
        gif: GifWriter,
        fresh: bool,
    },
}

/// The unfinished file, deleted when the recording is aborted or fails; declared before
/// the writer, so the writer has closed it by the time this goes.
struct Partial(Option<PathBuf>);

impl Drop for Partial {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// How a recording went (NFR-9): frames written, and those written more than a frame's
/// time late (dropped, as far as a viewer can tell).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RecordingStats {
    pub frames: u64,
    pub late: u64,
}

/// Records `target` as `form` into the captures folder until stopped (Done, the file
/// kept) or aborted (None, nothing kept), telling `on_paused` as the pause button is
/// pressed; `stats` says how it went.
pub fn record(
    target: RecordTarget,
    form: RecordForm,
    settings: &CaptureSettings,
    controls: mpsc::Receiver<Control>,
    bar_controls: mpsc::Sender<Control>,
    on_paused: &dyn Fn(bool),
    stats: &mut RecordingStats,
) -> Result<Option<CaptureDone>, String> {
    let text = |e: std::io::Error| e.to_string();
    let media = |e: MediaError| e.to_string();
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
    let size = SourceSize {
        width: rect.width.max(1) as u32,
        height: rect.height.max(1) as u32,
    };
    let plan = files_media::plan(size, refresh, settings.max_fps);
    // A GIF keeps the source's size and its own rate (D-34).
    let (out, fps, extension) = match form {
        RecordForm::Mp4 => ((plan.width, plan.height), plan.fps, "mp4"),
        RecordForm::Gif => (
            (size.width, size.height),
            files_media::gif_fps(settings.gif_fps),
            "gif",
        ),
    };
    let gpu = Gpu::new().map_err(text)?;
    let mut feed = ScreenFeed::start(&gpu, source, true).map_err(text)?;
    let mut composer = FrameComposer::new(&gpu, (size.width, size.height), out).map_err(text)?;
    let path = capture_path(&settings.folder, files_win::local_now(), extension, &|p| {
        p.exists()
    });
    if let Some(month) = path.parent() {
        std::fs::create_dir_all(month).map_err(text)?;
    }
    let partial_path = path.with_extension(format!("{extension}.files-partial"));
    let mut partial = Partial(Some(partial_path.clone()));
    let mut output = match form {
        RecordForm::Mp4 => {
            let mut tracks: Vec<Track> = Track::start(SoundSource::System).into_iter().collect();
            if settings.audio_two_tracks
                && let Some(microphone) = Track::start(SoundSource::Microphone)
            {
                tracks.push(microphone);
            }
            let formats: Vec<AudioFormat> = tracks.iter().map(|t| t.format).collect();
            let video = VideoFormat {
                width: plan.width,
                height: plan.height,
                fps: plan.fps,
                bitrate: plan.bitrate_bps,
            };
            let sink = Mp4Sink::create(&partial_path, video, &formats, Some(&gpu)).map_err(text)?;
            Output::Mp4 { sink, tracks }
        }
        RecordForm::Gif => Output::Gif {
            gif: GifWriter::new(&partial_path, out.0, out.1, fps).map_err(media)?,
            fresh: false,
        },
    };
    let awake = KeepAwake::new("Files is recording").ok();
    let bar = RecordBar::show(win_rect(rect), form == RecordForm::Gif, move |action| {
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
            if let Output::Gif { fresh, .. } = &mut output {
                *fresh = true;
            }
        }
        let Some(frame) = last.as_ref() else {
            std::thread::sleep(LONGEST_NAP);
            continue;
        };
        // The clock starts with the first frame, so the file starts with a picture.
        let pacer = pacer.get_or_insert_with(|| Pacer::new(fps, Instant::now()));
        let due = pacer.due(Instant::now());
        match &mut output {
            Output::Mp4 { sink, tracks } => {
                for n in due {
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
                        let silence =
                            vec![0i16; frames.max(0) as usize * track.format.channels as usize];
                        sink.push_audio(index, &silence, track.time_100ns())
                            .map_err(text)?;
                        track.written_frames += frames.max(0);
                    }
                }
            }
            Output::Gif { gif, fresh } => {
                for _ in due {
                    if std::mem::take(fresh) {
                        let picture = gpu.download(frame).map_err(text)?;
                        gif.push(&picture.pixels).map_err(media)?;
                    } else {
                        gif.repeat();
                    }
                }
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
        // Abort, or nothing came to record: nothing is kept (Partial deletes the file).
        return Ok(None);
    }
    let (kind, mut note) = match output {
        Output::Mp4 { sink, tracks } => {
            drop(tracks);
            sink.finish().map_err(text)?;
            (CaptureKind::Mp4, recording_note(&plan, ended))
        }
        Output::Gif { gif, .. } => {
            let bytes = gif.finish().map_err(media)?;
            (
                CaptureKind::Gif,
                gif_note(bytes, settings.gif_offer_mb, ended),
            )
        }
    };
    let path = keep_as(&partial_path, &path).map_err(text)?;
    partial.0 = None;
    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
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
        kind,
        bytes,
        region: match target {
            RecordTarget::Region(r) => Some([r.x, r.y, r.width, r.height]),
            RecordTarget::Window { .. } => None,
        },
        note,
    }))
}

/// Moves the finished `partial` to `wanted`, or the next free name beside it; never over
/// a file already there.
fn keep_as(partial: &Path, wanted: &Path) -> std::io::Result<PathBuf> {
    let stem = wanted
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let extension = wanted
        .extension()
        .map(|e| e.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut path = wanted.to_path_buf();
    for n in 2..=NAME_TRIES {
        match files_win::move_path(partial, &path) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                path = wanted.with_file_name(format!("{stem} ({n}).{extension}"));
            }
            moved => return moved.map(|()| path),
        }
    }
    files_win::move_path(partial, &path).map(|()| path)
}

/// Names tried beside a taken one before a recording gives up on keeping its file.
const NAME_TRIES: u32 = 1000;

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

/// Why a recording ended early, in words for its note.
fn ended_words(ended: Option<Ended>) -> Option<&'static str> {
    match ended? {
        Ended::WindowClosed => Some("The window closed, so the recording ended there."),
        Ended::DisplayChanged => Some("The display changed, so the recording ended there."),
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
    parts.extend(ended_words(ended).map(str::to_owned));
    (!parts.is_empty()).then(|| parts.join(" "))
}

/// What a finished GIF's note adds: why it ended early, and the MP4 offer for one over
/// `captures.gif_offer_mb`.
pub fn gif_note(bytes: u64, offer_mb: u32, ended: Option<Ended>) -> Option<String> {
    let mut parts: Vec<String> = ended_words(ended).map(str::to_owned).into_iter().collect();
    if files_media::offers_mp4(bytes, offer_mb) {
        parts.push(format!(
            "It is {:.1} MB; \"As MP4 instead\" swaps it for a smaller MP4.",
            bytes as f64 / 1_048_576.0
        ));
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
        let done = record(
            target,
            RecordForm::Mp4,
            &settings,
            heard,
            controls,
            &|_| {},
            &mut stats,
        )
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

    /// E-5 and NFR-9 on synthetic frames (no screen is captured): 2560x1440 textures that
    /// change every frame, encoded on the GPU at the recorder's own pace for `seconds`.
    /// Frames written, frames late, and the share of all cores used.
    fn synthetic_run(fps: u32, seconds: u64) -> (u64, u64, f64) {
        let (width, height) = (2560u32, 1440u32);
        let gpu = Gpu::new().unwrap();
        let textures: Vec<GpuTexture> = (0..8u32)
            .map(|n| {
                let pixels: Vec<u8> = (0..width * height)
                    .flat_map(|i| {
                        let (x, y) = (i % width, i / width);
                        [
                            (x / 8 + n * 30) as u8,
                            (y / 8) as u8,
                            ((x ^ y) / 16) as u8,
                            255,
                        ]
                    })
                    .collect();
                gpu.upload(width, height, &pixels).unwrap()
            })
            .collect();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.mp4");
        let plan = files_media::plan(SourceSize { width, height }, f64::from(fps), fps);
        let video = VideoFormat {
            width: plan.width,
            height: plan.height,
            fps: plan.fps,
            bitrate: plan.bitrate_bps,
        };
        let mut sink = Mp4Sink::create(&path, video, &[], Some(&gpu)).unwrap();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f64;
        let cpu_before = files_win::process_cpu_time().unwrap();
        let started = Instant::now();
        let mut pacer = Pacer::new(plan.fps, started);
        while started.elapsed() < Duration::from_secs(seconds) {
            for n in pacer.due(Instant::now()) {
                sink.push_texture(&textures[(n % 8) as usize], pacer.timestamp(n))
                    .unwrap();
            }
            std::thread::sleep(pacer.wait(Instant::now()).min(LONGEST_NAP));
        }
        let wall = started.elapsed();
        sink.finish().unwrap();
        let used = files_win::process_cpu_time().unwrap() - cpu_before;
        let info = files_win::media_info(&path).unwrap();
        assert_eq!(
            u64::from(info.frames),
            pacer.written(),
            "every frame is in the file"
        );
        let cpu = used.as_secs_f64() / wall.as_secs_f64() / cores * 100.0;
        (pacer.written(), pacer.late(), cpu)
    }

    /// A synthetic run at `fps`, reported, against NFR-9's budget.
    fn keeps_pace(fps: u32) {
        let (frames, late, cpu) = synthetic_run(fps, 20);
        let share = late as f64 / frames.max(1) as f64 * 100.0;
        eprintln!(
            "2560x1440 at {fps} fps for 20 s: {frames} frames, {late} late ({share:.3} %), CPU {cpu:.1} % of all cores"
        );
        assert!(share < 0.1, "dropped frames under 0.1 %");
        assert!(cpu <= 15.0, "CPU at most 15 %");
    }

    // E-5 and NFR-9's encoding half, on synthetic frames: `cargo test -p files-capture
    // --release synthetic_1440p -- --ignored --nocapture`. The numbers go in DESIGN 12;
    // the real 60 s screen recordings stay the owner's (records_1440p60_without_drops).
    #[test]
    #[ignore]
    fn synthetic_1440p60_keeps_pace() {
        keeps_pace(60);
    }

    // The same with captures.max_fps raised to 144 (E-5's second run).
    #[test]
    #[ignore]
    fn synthetic_1440p144_keeps_pace() {
        keeps_pace(144);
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

    // Ignored: it shows a window of its own on the second monitor (never the primary) and
    // records that window alone as a GIF (no sound), never a screen; the recording bar
    // shows beside it. `cargo test -p files-capture a_gif_of -- --ignored`.
    #[test]
    #[ignore]
    fn a_gif_of_a_window_this_test_made() {
        files_win::use_physical_pixels();
        let Some(window) = files_win::TestWindow::on_second_monitor([0x20, 0x80, 0xC0]) else {
            eprintln!("skipped: the test needs a second monitor");
            return;
        };
        let start = rect_of(files_win::window_bounds(window.hwnd()).unwrap());
        let dir = tempfile::tempdir().unwrap();
        let settings = CaptureSettings {
            folder: dir.path().to_path_buf(),
            gif_fps: 10,
            copy_recordings: false,
            ..CaptureSettings::default()
        };
        let (controls, heard) = mpsc::channel();
        let stopper = controls.clone();
        let target = RecordTarget::Window {
            hwnd: window.hwnd(),
            start,
        };
        let recording = std::thread::spawn(move || {
            let mut stats = RecordingStats::default();
            let done = record(
                target,
                RecordForm::Gif,
                &settings,
                heard,
                controls,
                &|_| {},
                &mut stats,
            );
            (done, stats)
        });
        // The window's own thread answers while it's recorded.
        window.pump(Duration::from_secs(2));
        stopper.send(Control::Stop).unwrap();
        let (done, stats) = recording.join().unwrap();
        let done = done.unwrap().unwrap();
        assert_eq!(done.kind, CaptureKind::Gif);
        assert_eq!(done.path.extension().and_then(|e| e.to_str()), Some("gif"));
        assert_eq!(done.region, None, "a followed window has no region to keep");
        let bytes = std::fs::read(&done.path).unwrap();
        assert_eq!(&bytes[..6], b"GIF89a");
        let size = (
            i32::from(u16::from_le_bytes([bytes[6], bytes[7]])),
            i32::from(u16::from_le_bytes([bytes[8], bytes[9]])),
        );
        assert_eq!(size, (start.width, start.height));
        assert!(stats.frames >= 15, "about 2 s at 10 fps: {stats:?}");
        // Nothing unfinished is left beside it.
        let month = done.path.parent().unwrap();
        let left: Vec<_> = std::fs::read_dir(month).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "{left:?}");
        let mp4 = dir.path().join("check.mp4");
        assert!(files_media::gif_to_mp4(&done.path, &mp4).unwrap() >= 1);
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
    fn a_finished_recording_never_replaces_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let wanted = dir.path().join("2026-12-30 10-00-00.gif");
        std::fs::write(&wanted, b"first").unwrap();
        std::fs::write(dir.path().join("2026-12-30 10-00-00 (2).gif"), b"second").unwrap();
        let partial = dir.path().join("2026-12-30 10-00-00.gif.files-partial");
        std::fs::write(&partial, b"new").unwrap();
        let kept = keep_as(&partial, &wanted).unwrap();
        assert_eq!(kept, dir.path().join("2026-12-30 10-00-00 (3).gif"));
        assert_eq!(std::fs::read(&wanted).unwrap(), b"first");
        assert_eq!(std::fs::read(&kept).unwrap(), b"new");
        assert!(!partial.exists());
    }

    #[test]
    fn a_big_gif_offers_an_mp4() {
        assert_eq!(
            gif_note(9 * 1024 * 1024, 8, None).as_deref(),
            Some("It is 9.0 MB; \"As MP4 instead\" swaps it for a smaller MP4.")
        );
        assert_eq!(gif_note(8 * 1024 * 1024, 8, None), None, "over, not at");
        assert_eq!(
            gif_note(1024, 8, Some(Ended::WindowClosed)).as_deref(),
            Some("The window closed, so the recording ended there.")
        );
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

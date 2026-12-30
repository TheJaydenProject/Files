//! GIF recordings (DESIGN D-25, FR-16): frames reduced to 256 colours each (NeuQuant,
//! with Floyd-Steinberg dithering: gifski and libimagequant are banned by C-7), timed in
//! the centiseconds GIF counts in, at most 50 frames a second; and an MP4 made from a
//! GIF ("Make an MP4 of the GIF", "As MP4 instead").

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;

use color_quant::NeuQuant;

use crate::MediaError;
use crate::plan::{GIF_MAX_FPS, SMALLEST_SIDE, gif_fps};

/// NeuQuant learns from about this many pixels a frame: enough for a good palette,
/// few enough that a full screen takes milliseconds (its sampling runs 1 to 30).
const LEARN_FROM: usize = 30_000;
/// Frames waiting for a worker, per worker, before `push` waits.
const QUEUE_PER_WORKER: usize = 2;

fn failed(what: &str) -> impl Fn(std::fmt::Arguments<'_>) -> MediaError + '_ {
    move |why| MediaError::Failed(format!("{what} {why}"))
}

/// A frame for a worker: its place in the GIF, its pixels and how long it shows.
struct Job {
    seq: u64,
    bgra: Vec<u8>,
    delay: u16,
}

/// A frame reduced to its palette, for the writer to put in place.
struct Reduced {
    seq: u64,
    palette: Vec<u8>,
    indices: Vec<u8>,
    delay: u16,
}

/// A GIF being written. Colour reduction, the slow part, runs on a few worker threads,
/// so a full screen at 15 frames a second keeps up; one writer thread puts the frames
/// in the file in order.
pub struct GifWriter {
    width: u16,
    height: u16,
    /// Frames a second, 1 to 50.
    fps: u32,
    /// Frame slots timed so far: each push or repeat takes the next one's time.
    slots: u64,
    /// The last frame pushed, held back so a repeat only makes it show longer.
    pending: Option<(Vec<u8>, u16)>,
    next_seq: u64,
    jobs: Option<mpsc::SyncSender<Job>>,
    workers: Vec<JoinHandle<()>>,
    writer: Option<JoinHandle<Result<u64, MediaError>>>,
    /// Set when the GIF is dropped unfinished: queued frames are skipped.
    cancelled: Arc<AtomicBool>,
}

impl GifWriter {
    /// Starts a `width` x `height` GIF at `path`, at `fps` (clamped to 1..=50).
    pub fn new(path: &Path, width: u32, height: u32, fps: u32) -> Result<GifWriter, MediaError> {
        let bad = failed("The GIF couldn't be started:");
        let (Ok(w), Ok(h)) = (u16::try_from(width), u16::try_from(height)) else {
            return Err(MediaError::Failed(format!(
                "{width} x {height} is bigger than a GIF can be."
            )));
        };
        let file = File::create(path).map_err(|e| bad(format_args!("{e}")))?;
        let mut encoder = gif::Encoder::new(BufWriter::new(file), w, h, &[])
            .map_err(|e| bad(format_args!("{e}")))?;
        encoder
            .set_repeat(gif::Repeat::Infinite)
            .map_err(|e| bad(format_args!("{e}")))?;
        let fps = gif_fps(fps);
        let cancelled = Arc::new(AtomicBool::new(false));
        // One core is left for the recording itself.
        let count = std::thread::available_parallelism()
            .map_or(2, |n| n.get())
            .saturating_sub(1)
            .clamp(1, 4);
        let (jobs, job_queue) = mpsc::sync_channel::<Job>(count * QUEUE_PER_WORKER);
        let job_queue = Arc::new(Mutex::new(job_queue));
        let (reduced, reduced_queue) = mpsc::channel::<Reduced>();
        let width = usize::from(w);
        let workers = (0..count)
            .map(|_| {
                let queue = Arc::clone(&job_queue);
                let reduced = reduced.clone();
                let cancelled = Arc::clone(&cancelled);
                std::thread::spawn(move || {
                    loop {
                        // The lock is held only to take a job, never while reducing it.
                        let job = match queue.lock() {
                            Ok(queue) => queue.recv(),
                            Err(_) => return,
                        };
                        let Ok(job) = job else { return };
                        if cancelled.load(Ordering::Relaxed) {
                            continue;
                        }
                        let (palette, indices) = reduce(&job.bgra, width);
                        let sent = reduced.send(Reduced {
                            seq: job.seq,
                            palette,
                            indices,
                            delay: job.delay,
                        });
                        if sent.is_err() {
                            return;
                        }
                    }
                })
            })
            .collect();
        drop(reduced);
        let writer_cancelled = Arc::clone(&cancelled);
        let writer = std::thread::spawn(move || {
            write_in_order(encoder, w, h, &reduced_queue, &writer_cancelled)
        });
        Ok(GifWriter {
            width: w,
            height: h,
            fps,
            slots: 0,
            pending: None,
            next_seq: 0,
            jobs: Some(jobs),
            workers,
            writer: Some(writer),
            cancelled,
        })
    }

    /// The next frame slot's time, in centiseconds. GIF counts whole ones, so they
    /// alternate (15 fps: 7, 6, 7, 7, 6, 7, …) and a second of frames lasts a second;
    /// at most 50 frames a second, none is under the 2 players stretch.
    fn next_delay(&mut self) -> u16 {
        let fps = u64::from(self.fps);
        let at = |slot: u64| (slot * 100 + fps / 2) / fps;
        let delay = at(self.slots + 1) - at(self.slots);
        self.slots += 1;
        u16::try_from(delay.max(2)).unwrap_or(u16::MAX)
    }

    /// One frame (BGRA, top row first, the GIF's size); one the same as the last only
    /// makes the last show longer. Waits while the workers are a few frames behind.
    pub fn push(&mut self, bgra: &[u8]) -> Result<(), MediaError> {
        if bgra.len() != usize::from(self.width) * usize::from(self.height) * 4 {
            return Err(MediaError::Failed(
                "A frame isn't the GIF's size.".to_owned(),
            ));
        }
        let slot = self.next_delay();
        if let Some((pixels, delay)) = self.pending.as_mut()
            && pixels.as_slice() == bgra
        {
            *delay = delay.saturating_add(slot);
            return Ok(());
        }
        self.send_pending()?;
        self.pending = Some((bgra.to_vec(), slot));
        Ok(())
    }

    /// The last frame shows one frame longer (nothing new came on screen).
    pub fn repeat(&mut self) {
        if self.pending.is_none() {
            return;
        }
        let slot = self.next_delay();
        if let Some((_, delay)) = self.pending.as_mut() {
            *delay = delay.saturating_add(slot);
        }
    }

    fn send_pending(&mut self) -> Result<(), MediaError> {
        let Some((bgra, delay)) = self.pending.take() else {
            return Ok(());
        };
        let job = Job {
            seq: self.next_seq,
            bgra,
            delay,
        };
        self.next_seq += 1;
        let sent = self.jobs.as_ref().map(|jobs| jobs.send(job));
        match sent {
            Some(Ok(())) => Ok(()),
            // The writer stopped (a disk error): finish says why.
            _ => Err(MediaError::Failed(
                "The GIF couldn't be written.".to_owned(),
            )),
        }
    }

    /// Writes the last frame and the trailer, once every frame is in: the file's size in
    /// bytes.
    pub fn finish(mut self) -> Result<u64, MediaError> {
        let sent = self.send_pending();
        self.jobs = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        let written = match self.writer.take().map(JoinHandle::join) {
            Some(Ok(result)) => result,
            _ => Err(MediaError::Failed(
                "The GIF couldn't be finished.".to_owned(),
            )),
        };
        // The writer's own error says more than a refused frame.
        let bytes = written?;
        sent?;
        Ok(bytes)
    }
}

impl Drop for GifWriter {
    /// An unfinished GIF (cancelled) stops its threads and closes its file, so the
    /// caller can delete it.
    fn drop(&mut self) {
        if self.writer.is_none() {
            return;
        }
        self.cancelled.store(true, Ordering::Relaxed);
        self.jobs = None;
        for worker in self.workers.drain(..) {
            let _ = worker.join();
        }
        if let Some(writer) = self.writer.take() {
            let _ = writer.join();
        }
    }
}

/// The writer thread: frames as workers finish them, written in their order; then the
/// trailer. The file's size.
fn write_in_order(
    mut encoder: gif::Encoder<BufWriter<File>>,
    width: u16,
    height: u16,
    reduced: &mpsc::Receiver<Reduced>,
    cancelled: &AtomicBool,
) -> Result<u64, MediaError> {
    let mut waiting: BTreeMap<u64, Reduced> = BTreeMap::new();
    let mut next = 0u64;
    for frame in reduced {
        waiting.insert(frame.seq, frame);
        while let Some(frame) = waiting.remove(&next) {
            next += 1;
            if cancelled.load(Ordering::Relaxed) {
                continue;
            }
            let gif_frame = gif::Frame {
                width,
                height,
                delay: frame.delay,
                palette: Some(frame.palette),
                buffer: Cow::Owned(frame.indices),
                ..gif::Frame::default()
            };
            encoder
                .write_frame(&gif_frame)
                .map_err(|e| MediaError::Failed(format!("The GIF couldn't be written: {e}")))?;
        }
    }
    let bad = failed("The GIF couldn't be finished:");
    let writer = encoder.into_inner().map_err(|e| bad(format_args!("{e}")))?;
    let file = writer
        .into_inner()
        .map_err(|e| bad(format_args!("{}", e.error())))?;
    file.sync_all().map_err(|e| bad(format_args!("{e}")))?;
    Ok(file.metadata().map(|m| m.len()).unwrap_or(0))
}

/// One frame (BGRA, `width` wide) as a 256-colour palette (RGB) and each pixel's index.
fn reduce(bgra: &[u8], width: usize) -> (Vec<u8>, Vec<u8>) {
    // RGBA for NeuQuant, opaque: a window's frame may carry alpha a GIF can't keep.
    let rgba: Vec<u8> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[2], p[1], p[0], 255])
        .collect();
    let sampling = (rgba.len() / 4 / LEARN_FROM).clamp(1, 30) as i32;
    let quant = NeuQuant::new(sampling, 256, &rgba);
    let palette = quant.color_map_rgb();
    let indices = dither(&quant, &palette, &rgba, width);
    (palette, indices)
}

/// Each pixel's palette index, with Floyd-Steinberg dithering: what one pixel's colour
/// lost to the palette is spread over the next ones, so gradients stay smooth. Nearest
/// colours are cached on 6 bits a channel: screens repeat colours, and the dithering
/// makes up what the rounding costs.
fn dither(quant: &NeuQuant, palette: &[u8], rgba: &[u8], width: usize) -> Vec<u8> {
    const UNKNOWN: u16 = u16::MAX;
    let pixels = rgba.len() / 4;
    let height = pixels / width.max(1);
    let mut nearest = vec![UNKNOWN; 1 << 18];
    // This row's and the next row's carried error, one spare column each side.
    let mut this_row = vec![[0i32; 3]; width + 2];
    let mut next_row = vec![[0i32; 3]; width + 2];
    let mut indices = Vec::with_capacity(pixels);
    for y in 0..height {
        for x in 0..width {
            let at = (y * width + x) * 4;
            let carried = this_row[x + 1];
            let wanted: [u8; 3] = std::array::from_fn(|c| {
                (i32::from(rgba[at + c]) + carried[c] / 16).clamp(0, 255) as u8
            });
            let key = (usize::from(wanted[0] >> 2) << 12)
                | (usize::from(wanted[1] >> 2) << 6)
                | usize::from(wanted[2] >> 2);
            let index = match nearest[key] {
                UNKNOWN => {
                    // The middle of the cached cell, so the cache never depends on order.
                    let middle = wanted.map(|v| (v & !3) | 2);
                    let found = quant.index_of(&[middle[0], middle[1], middle[2], 255]) as u16;
                    nearest[key] = found;
                    found
                }
                found => found,
            };
            indices.push(index as u8);
            let got = &palette[usize::from(index) * 3..usize::from(index) * 3 + 3];
            for (c, (&want, &have)) in wanted.iter().zip(got).enumerate() {
                let lost = i32::from(want) - i32::from(have);
                this_row[x + 2][c] += lost * 7;
                next_row[x][c] += lost * 3;
                next_row[x + 1][c] += lost * 5;
                next_row[x + 2][c] += lost;
            }
        }
        std::mem::swap(&mut this_row, &mut next_row);
        next_row.fill([0; 3]);
    }
    indices
}

/// Whether a finished GIF of `bytes` is big enough to offer an MP4 instead
/// (`captures.gif_offer_mb`).
pub fn offers_mp4(bytes: u64, offer_mb: u32) -> bool {
    bytes > u64::from(offer_mb) * 1024 * 1024
}

/// The largest GIF side "Make an MP4 of the GIF" takes, as the GIF dialog makes at most:
/// a GIF's header can claim 65535 x 65535 around one tiny frame.
const LARGEST_GIF_SIDE: usize = 4096;

/// What making an MP4 of a GIF came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GifToMp4 {
    /// The frames written.
    pub frames: u32,
    /// The GIF is damaged after this many frames: the MP4 has the ones before.
    pub damaged_after: Option<u32>,
}

/// The GIF at `gif` as an MP4 at `mp4`, frame for frame, each shown as long as it was;
/// a GIF smaller than encoders take is scaled up, and an odd side loses its last row or
/// column (D-34). A GIF damaged part way keeps the frames before the damage.
pub fn gif_to_mp4(gif: &Path, mp4: &Path) -> Result<GifToMp4, MediaError> {
    let bad = failed("The GIF couldn't be read:");
    let mut options = gif::DecodeOptions::new();
    options.set_color_output(gif::ColorOutput::RGBA);
    let file = File::open(gif).map_err(|e| bad(format_args!("{e}")))?;
    let mut decoder = options
        .read_info(std::io::BufReader::new(file))
        .map_err(|e| bad(format_args!("{e}")))?;
    let (width, height) = (usize::from(decoder.width()), usize::from(decoder.height()));
    if width == 0 || height == 0 {
        return Err(MediaError::Failed("The GIF has no picture.".to_owned()));
    }
    // Checked before anything of its size is asked for.
    if width > LARGEST_GIF_SIDE || height > LARGEST_GIF_SIDE {
        return Err(MediaError::Failed(format!(
            "The GIF is {width} x {height}; Files makes MP4s of GIFs up to {LARGEST_GIF_SIDE} pixels a side."
        )));
    }
    // Scaled up a whole number of times, pixels kept square and sharp.
    let times = (SMALLEST_SIDE as usize).div_ceil(width.min(height)).max(1);
    let (out_w, out_h) = ((width * times) & !1, (height * times) & !1);
    // Frames keep their own times in the MP4; the rate only guides the encoder.
    let fps = gif_rate(gif)?;
    let video = files_win::VideoFormat {
        width: out_w as u32,
        height: out_h as u32,
        fps,
        bitrate: (out_w as u32 * out_h as u32 * fps / 10).max(100_000),
    };
    let mut sink = files_win::Mp4Sink::create(mp4, video, &[], None)
        .map_err(|e| MediaError::Failed(format!("The MP4 couldn't be started: {e}")))?;
    // The picture as frames build it up: each frame draws over the last.
    let mut canvas = Vec::new();
    canvas
        .try_reserve_exact(width * height * 4)
        .map_err(|_| MediaError::Failed("There isn't memory for the GIF's picture.".to_owned()))?;
    canvas.resize(width * height * 4, 0u8);
    let mut at_100ns = 0i64;
    let mut frames = 0u32;
    let mut damaged_after = None;
    // What the last frame asked to leave behind it (GIF's disposal).
    let mut dispose: Option<(gif::DisposalMethod, [usize; 4], Option<Vec<u8>>)> = None;
    loop {
        let frame = match decoder.read_next_frame() {
            Ok(Some(frame)) => frame,
            Ok(None) => break,
            // Damage after some frames: the MP4 keeps the frames before it.
            Err(_) if frames > 0 => {
                damaged_after = Some(frames);
                break;
            }
            Err(e) => return Err(bad(format_args!("{e}"))),
        };
        match dispose.take() {
            Some((gif::DisposalMethod::Background, [left, top, w, h], _)) => {
                for y in top..(top + h).min(height) {
                    let from = (y * width + left.min(width)) * 4;
                    let to = (y * width + (left + w).min(width)) * 4;
                    canvas[from..to].fill(0);
                }
            }
            Some((gif::DisposalMethod::Previous, _, Some(saved))) => canvas = saved,
            _ => {}
        }
        let place = [
            usize::from(frame.left),
            usize::from(frame.top),
            usize::from(frame.width),
            usize::from(frame.height),
        ];
        let saved = (frame.dispose == gif::DisposalMethod::Previous).then(|| canvas.clone());
        dispose = Some((frame.dispose, place, saved));
        let [left, top, frame_w, _] = place;
        for (row, line) in frame.buffer.chunks(frame_w.max(1) * 4).enumerate() {
            let y = top + row;
            if y >= height {
                break;
            }
            for (col, pixel) in line.as_chunks::<4>().0.iter().enumerate() {
                let x = left + col;
                // A transparent pixel leaves what was there.
                if x < width && pixel[3] != 0 {
                    let at = (y * width + x) * 4;
                    canvas[at..at + 4].copy_from_slice(&[pixel[2], pixel[1], pixel[0], 255]);
                }
            }
        }
        let bgra = scaled(&canvas, width, times, out_w, out_h);
        let lasts = i64::from(shown_cs(frame.delay)) * 100_000;
        sink.push_bgra_lasting(&bgra, at_100ns, lasts)
            .map_err(|e| MediaError::Failed(format!("The MP4 couldn't be written: {e}")))?;
        at_100ns += lasts;
        frames += 1;
    }
    sink.finish()
        .map_err(|e| MediaError::Failed(format!("The MP4 couldn't be finished: {e}")))?;
    Ok(GifToMp4 {
        frames,
        damaged_after,
    })
}

/// Which GIF frames fall due as a recording's pictures come: one every `step` (100 ns
/// units) from the start, never past `limit`, the recording's stated length, so a
/// picture timed far ahead (a crafted file) can't add frames for hours.
struct GifClock {
    step: i64,
    limit: i64,
    due: i64,
}

impl GifClock {
    fn new(step: i64, limit: i64) -> GifClock {
        GifClock {
            step: step.max(1),
            limit,
            due: 0,
        }
    }

    /// How many GIF frames fall due before `at`: they show the picture before it.
    fn due_before(&mut self, at: i64) -> u64 {
        let until = at.min(self.limit);
        let mut due = 0;
        while self.due < until {
            self.due += self.step;
            due += 1;
        }
        due
    }
}

/// The recording at `mp4` as a GIF at `gif`, `width` x `height` at `fps` (clamped to
/// 1..=50): each GIF frame shows the picture on screen at its time. The GIF's bytes.
pub fn mp4_to_gif(
    mp4: &Path,
    gif: &Path,
    width: u32,
    height: u32,
    fps: u32,
) -> Result<u64, MediaError> {
    let failed = |e: std::io::Error| MediaError::Failed(e.to_string());
    let mut reader = files_win::MediaReader::open(mp4, false).map_err(failed)?;
    let mut out = GifWriter::new(gif, width, height, fps)?;
    let step = 10_000_000 / i64::from(gif_fps(fps));
    let picture_lasts = (10_000_000.0 / reader.fps.max(1.0)) as i64;
    // Never past the recording's stated length, when Media Foundation can tell it.
    let limit = if reader.duration_100ns > 0 {
        reader.duration_100ns
    } else {
        i64::MAX
    };
    let mut clock = GifClock::new(step, limit);
    // The picture on screen now, and whether the GIF has it yet.
    let mut showing: Option<files_win::DecodedFrame> = None;
    let mut given = false;
    let mut ends = 0i64;
    let give = |out: &mut GifWriter,
                showing: &Option<files_win::DecodedFrame>,
                given: &mut bool|
     -> Result<(), MediaError> {
        let Some(frame) = showing else {
            return Ok(());
        };
        if *given {
            out.repeat();
            return Ok(());
        }
        let small = crate::Frame::new(frame.width, frame.height, frame.pixels.clone())?
            .scaled(width, height);
        out.push(&small.pixels)?;
        *given = true;
        Ok(())
    };
    while let Some(decoded) = reader.decode_next().map_err(failed)? {
        let files_win::Decoded::Picture(frame) = decoded else {
            continue;
        };
        if frame.at_100ns >= limit {
            break;
        }
        // Each GIF frame due before this picture shows the one before it.
        for _ in 0..clock.due_before(frame.at_100ns) {
            give(&mut out, &showing, &mut given)?;
        }
        ends = frame.at_100ns.saturating_add(picture_lasts);
        showing = Some(frame);
        given = false;
    }
    // Up to the last picture's end: the file's own length may run on with its sound,
    // which a GIF doesn't keep.
    for _ in 0..clock.due_before(ends) {
        give(&mut out, &showing, &mut given)?;
    }
    out.finish()
}

/// How long players show a frame of `delay` cs: under 2 plays as 10.
fn shown_cs(delay: u16) -> u16 {
    if delay < 2 { 10 } else { delay }
}

/// The frame rate whose frame time divides every frame's time in the GIF at `path`, at
/// most 50.
fn gif_rate(path: &Path) -> Result<u32, MediaError> {
    let bad = failed("The GIF couldn't be read:");
    let file = File::open(path).map_err(|e| bad(format_args!("{e}")))?;
    let mut decoder = gif::DecodeOptions::new()
        .read_info(std::io::BufReader::new(file))
        .map_err(|e| bad(format_args!("{e}")))?;
    let mut step = 0u32;
    loop {
        match decoder.next_frame_info() {
            Ok(Some(frame)) => step = gcd(step, u32::from(shown_cs(frame.delay))),
            Ok(None) => break,
            // Damage after some frames: the rate of the frames before it.
            Err(_) if step > 0 => break,
            Err(e) => return Err(bad(format_args!("{e}"))),
        }
    }
    Ok((100 / step.max(2)).clamp(1, GIF_MAX_FPS))
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// `canvas` (BGRA, `width` wide) scaled up `times` by repeating pixels, then cut to
/// `out_w` x `out_h`.
fn scaled(canvas: &[u8], width: usize, times: usize, out_w: usize, out_h: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(out_w * out_h * 4);
    for y in 0..out_h {
        let row = (y / times) * width;
        for x in 0..out_w {
            let at = (row + x / times) * 4;
            out.extend_from_slice(&canvas[at..at + 4]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn colour(width: u32, height: u32, n: u8) -> Vec<u8> {
        (0..width * height)
            .flat_map(|i| [n.wrapping_mul(40), (i % 251) as u8, 255 - n, 255])
            .collect()
    }

    /// The delays, in centiseconds, of the GIF at `path`.
    fn delays_of(path: &Path) -> Vec<u16> {
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = options
            .read_info(std::fs::File::open(path).unwrap())
            .unwrap();
        let mut delays = Vec::new();
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            delays.push(frame.delay);
        }
        delays
    }

    /// `frames` different frames at `fps`, written and read back: the delays.
    fn delays_at(fps: u32, frames: u32) -> Vec<u16> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("timed.gif");
        let mut gif = GifWriter::new(&path, 8, 8, fps).unwrap();
        for n in 0..frames {
            gif.push(&colour(8, 8, n as u8)).unwrap();
        }
        gif.finish().unwrap();
        delays_of(&path)
    }

    #[test]
    fn gif_fps_is_clamped_to_50() {
        assert!(delays_at(120, 5).iter().all(|&d| d == 2), "50 a second");
        assert_eq!(delays_at(0, 2), [100, 100], "at least one a second");
    }

    #[test]
    fn frame_delays_add_up_to_real_time() {
        // GIF counts whole centiseconds: delays alternate so a second of frames lasts a
        // second; 15 frames at 7 cs would play 5% long, 30 at 3 cs 10% short (A-M5).
        for fps in [10u32, 15, 20, 25, 30, 50] {
            let delays = delays_at(fps, fps);
            let total: u32 = delays.iter().map(|&d| u32::from(d)).sum();
            assert_eq!(total, 100, "{fps} fps: {delays:?}");
            assert!(delays.iter().all(|&d| d >= 2), "{fps} fps: {delays:?}");
        }
        // Two frames at 15 fps last 2/15 s, to the centisecond.
        assert_eq!(
            delays_at(15, 2).iter().map(|&d| u32::from(d)).sum::<u32>(),
            13
        );
    }

    #[test]
    fn a_picture_far_in_the_future_ends_at_the_recording_s_length() {
        // A crafted MP4 may time a picture years ahead: the GIF's frames stop at the
        // recording's stated length instead of being added for hours (A-M8).
        let mut clock = GifClock::new(1_000_000, 20_000_000);
        assert_eq!(
            clock.due_before(10_000_000),
            10,
            "a second's frames at 10 fps"
        );
        assert_eq!(
            clock.due_before(1_000_000_000_000_000),
            10,
            "the rest of 2 s"
        );
        assert_eq!(clock.due_before(i64::MAX), 0, "nothing past the end");
    }

    #[test]
    fn a_damaged_gif_becomes_an_mp4_of_the_frames_before_the_damage() {
        // A GIF cut short (a copy or download that stopped): the MP4 keeps the frames
        // before the damage and says where it stopped, instead of failing outright
        // (A-M11).
        if !files_win::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let whole = dir.path().join("whole.gif");
        let mut gif = GifWriter::new(&whole, 64, 48, 10).unwrap();
        for n in 0..6 {
            gif.push(&colour(64, 48, n)).unwrap();
        }
        gif.finish().unwrap();
        let bytes = std::fs::read(&whole).unwrap();
        let cut = dir.path().join("cut.gif");
        std::fs::write(&cut, &bytes[..bytes.len() * 3 / 4]).unwrap();
        let mp4 = dir.path().join("cut.mp4");
        let made = gif_to_mp4(&cut, &mp4).unwrap();
        assert!((1..6).contains(&made.frames), "{made:?}");
        assert_eq!(made.damaged_after, Some(made.frames));
        assert_eq!(files_win::media_info(&mp4).unwrap().frames, made.frames);
    }

    #[test]
    fn a_gif_claiming_a_huge_screen_is_refused_before_anything_is_made() {
        // A GIF's logical screen may claim 8192 x 8192 (or 65535) around one small frame:
        // refused at once, before a canvas of its size is asked for (A-7).
        let dir = tempfile::tempdir().unwrap();
        let gif_path = dir.path().join("vast.gif");
        {
            let file = std::fs::File::create(&gif_path).unwrap();
            let mut encoder =
                gif::Encoder::new(file, 8192, 8192, &[0, 0, 0, 255, 255, 255]).unwrap();
            let frame = gif::Frame {
                width: 1,
                height: 1,
                buffer: Cow::Owned(vec![1]),
                ..gif::Frame::default()
            };
            encoder.write_frame(&frame).unwrap();
        }
        let mp4 = dir.path().join("vast.mp4");
        let err = gif_to_mp4(&gif_path, &mp4).unwrap_err();
        assert_eq!(
            err.to_string(),
            "The GIF is 8192 x 8192; Files makes MP4s of GIFs up to 4096 pixels a side."
        );
        assert!(!mp4.exists(), "no MP4 was started");
    }

    #[test]
    fn large_gif_offers_mp4() {
        assert!(offers_mp4(9 * 1024 * 1024, 8));
        assert!(!offers_mp4(7 * 1024 * 1024, 8));
        assert!(!offers_mp4(8 * 1024 * 1024, 8), "over, not at");
    }

    #[test]
    fn a_gif_is_written_and_repeats_only_stretch_the_last_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rec.gif");
        let mut gif = GifWriter::new(&path, 32, 16, 10).unwrap();
        gif.push(&colour(32, 16, 1)).unwrap();
        gif.push(&colour(32, 16, 1)).unwrap();
        gif.push(&colour(32, 16, 2)).unwrap();
        let bytes = gif.finish().unwrap();
        let data = std::fs::read(&path).unwrap();
        assert_eq!(&data[..6], b"GIF89a");
        assert_eq!(bytes, data.len() as u64);
        // Read back: two frames, the first shown for two frames' time.
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = options
            .read_info(std::fs::File::open(&path).unwrap())
            .unwrap();
        let mut delays = Vec::new();
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            delays.push(frame.delay);
        }
        assert_eq!(delays, [20, 10]);
    }

    /// A frame of one colour (BGRA).
    fn flat(width: u32, height: u32, bgr: [u8; 3]) -> Vec<u8> {
        (0..width * height)
            .flat_map(|_| [bgr[0], bgr[1], bgr[2], 255])
            .collect()
    }

    #[test]
    fn many_frames_come_out_in_order_and_repeats_stretch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("order.gif");
        let mut gif = GifWriter::new(&path, 40, 30, 10).unwrap();
        let shades: Vec<u8> = (0..12).map(|n| n * 20).collect();
        for &shade in &shades {
            gif.push(&flat(40, 30, [shade, 255 - shade, 128])).unwrap();
        }
        gif.repeat();
        gif.finish().unwrap();
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = options
            .read_info(std::fs::File::open(&path).unwrap())
            .unwrap();
        let mut seen = Vec::new();
        let mut delays = Vec::new();
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            // RGBA out: blue is the third byte.
            seen.push(frame.buffer[2]);
            delays.push(frame.delay);
        }
        assert_eq!(seen.len(), shades.len());
        for (got, wanted) in seen.iter().zip(&shades) {
            assert!(got.abs_diff(*wanted) <= 4, "{seen:?} against {shades:?}");
        }
        assert_eq!(
            delays.last(),
            Some(&20),
            "the repeat stretched the last frame"
        );
    }

    // How fast GIF frames go in (synthetic: changing gradients, the hard case for colour
    // reduction). `cargo test -p files-media --release gif_frames_keep_up -- --ignored
    // --nocapture`; the numbers go in DESIGN 12.
    #[test]
    #[ignore]
    fn gif_frames_keep_up() {
        for (width, height) in [(1280u32, 720u32), (2560, 1440)] {
            let dir = tempfile::tempdir().unwrap();
            let mut gif = GifWriter::new(&dir.path().join("speed.gif"), width, height, 15).unwrap();
            let frames: Vec<Vec<u8>> = (0..4u32)
                .map(|n| {
                    (0..width * height)
                        .flat_map(|i| {
                            let (x, y) = (i % width, i / width);
                            [
                                (x + n * 7) as u8,
                                (y + n * 3) as u8,
                                ((x ^ y) + n) as u8,
                                255,
                            ]
                        })
                        .collect()
                })
                .collect();
            let count = 45;
            let started = std::time::Instant::now();
            for n in 0..count {
                gif.push(&frames[n % frames.len()]).unwrap();
            }
            let bytes = gif.finish().unwrap();
            let took = started.elapsed();
            let per_frame = took / count as u32;
            eprintln!(
                "{width}x{height}: {count} frames in {took:?} ({per_frame:?} a frame, {:.1} fps), {:.1} MB",
                count as f64 / took.as_secs_f64(),
                bytes as f64 / 1_048_576.0
            );
            assert!(per_frame.as_millis() < 67, "keeps up with 15 fps");
        }
    }

    #[test]
    fn a_cancelled_gif_lets_go_of_its_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gone.gif");
        let mut gif = GifWriter::new(&path, 64, 64, 15).unwrap();
        for n in 0..6 {
            gif.push(&colour(64, 64, n)).unwrap();
        }
        drop(gif);
        std::fs::remove_file(&path).expect("nothing holds the file once dropped");
    }

    #[test]
    fn a_recording_becomes_a_gif_of_its_length() {
        if !crate::test_media::encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let src = crate::test_media::recording(dir.path(), "clip.mp4", 2, true);
        let dst = dir.path().join("clip.gif");
        let bytes = mp4_to_gif(&src, &dst, 80, 60, 5).unwrap();
        assert_eq!(bytes, std::fs::metadata(&dst).unwrap().len());
        let mut options = gif::DecodeOptions::new();
        options.set_color_output(gif::ColorOutput::RGBA);
        let mut decoder = options
            .read_info(std::fs::File::open(&dst).unwrap())
            .unwrap();
        assert_eq!((decoder.width(), decoder.height()), (80, 60));
        let mut delays = Vec::new();
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            delays.push(frame.delay);
        }
        assert_eq!(delays.len(), 10, "2 s at 5 frames a second, each different");
        assert_eq!(
            delays.iter().map(|d| u32::from(*d)).sum::<u32>(),
            200,
            "2 s long"
        );
    }

    #[test]
    fn gif_to_mp4_keeps_frame_count() {
        if !files_win::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let gif_path = dir.path().join("clip.gif");
        // Tiny and odd: scaled up three times to reach the 48 pixels encoders take, then
        // the odd column goes (D-34 rounds sides down).
        let mut gif = GifWriter::new(&gif_path, 33, 18, 10).unwrap();
        for n in 0..10 {
            gif.push(&colour(33, 18, n)).unwrap();
        }
        gif.finish().unwrap();
        let mp4 = dir.path().join("clip.mp4");
        let made = gif_to_mp4(&gif_path, &mp4).unwrap();
        assert_eq!((made.frames, made.damaged_after), (10, None));
        let info = files_win::media_info(&mp4).unwrap();
        assert_eq!((info.width, info.height, info.frames), (98, 54, 10));
        assert!(
            (info.duration_100ns - 10_000_000).abs() <= 1_000_000,
            "about a second: {}",
            info.duration_100ns
        );
    }
}

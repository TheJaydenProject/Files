//! Reading MP4s back (DESIGN FR-16, "Post-recording: trim, frame scrubbing"): pictures
//! decoded to BGRA for the trim dialog's filmstrip, a GIF of a recording and a
//! re-encoded trim; sound decoded to 16-bit PCM; and a time range copied as it is
//! stored, for a lossless trim.

use std::collections::HashMap;
use std::io;
use std::mem::ManuallyDrop;
use std::path::Path;

use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer2, IMFAttributes, IMFMediaType, IMFSample, IMFSourceReader,
    MF_MT_AUDIO_BITS_PER_SAMPLE, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
    MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_PD_DURATION, MF_SOURCE_READER_ALL_STREAMS,
    MF_SOURCE_READER_ANY_STREAM, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_TRANSCODE_CONTAINERTYPE,
    MF2DBuffer_LockFlags_Read, MFAudioFormat_PCM, MFCreateAttributes, MFCreateMediaType,
    MFCreateSinkWriterFromURL, MFCreateSourceReaderFromURL, MFMediaType_Audio, MFMediaType_Video,
    MFSampleExtension_CleanPoint, MFTranscodeContainerType_MPEG4, MFVideoArea, MFVideoFormat_RGB32,
};
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0, PropVariantClear,
};
use windows::Win32::System::Variant::VT_I8;
use windows::core::{GUID, HSTRING, Interface};

use crate::media::{AudioFormat, Started};

/// A sample this close before an asked-for start still counts as at it: times given in
/// milliseconds round away up to half of one.
const ROUNDING_100NS: i64 = 10_000;

/// A picture decoded from a recording: BGRA, top row first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedFrame {
    pub at_100ns: i64,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// What a reader decoded next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decoded {
    Picture(DecodedFrame),
    /// Interleaved 16-bit samples of sound track `track` (an index into `sound`).
    Sound {
        track: usize,
        at_100ns: i64,
        samples: Vec<i16>,
    },
}

/// Where a decoded picture's rows are: the buffer's size and the part that shows.
#[derive(Debug, Clone, Copy)]
struct Layout {
    frame_height: u32,
    /// Bytes from one row to the next; negative for a picture stored bottom row first.
    stride: i32,
    left: u32,
    top: u32,
    width: u32,
    height: u32,
}

/// An MP4 being decoded: its picture, and every sound track when asked.
pub struct MediaReader {
    reader: IMFSourceReader,
    video_index: u32,
    /// The sound tracks' stream indexes, in the order of `sound`.
    audio_indexes: Vec<u32>,
    layout: Layout,
    video_done: bool,
    /// Each sound track still going.
    audio_open: Vec<bool>,
    pub width: u32,
    pub height: u32,
    /// Frames a second, as the file says.
    pub fps: f64,
    pub duration_100ns: i64,
    /// Each sound track's PCM, as decoded.
    pub sound: Vec<AudioFormat>,
    _started: Started,
}

fn attributes(count: u32) -> io::Result<IMFAttributes> {
    let mut made: Option<IMFAttributes> = None;
    // SAFETY: the out pointer is a local.
    unsafe { MFCreateAttributes(&raw mut made, count) }?;
    made.ok_or_else(|| io::Error::other("Media Foundation made no attributes"))
}

/// The streams of `reader`: each one's index and type as stored.
///
/// # Safety
/// `reader` is a live source reader.
unsafe fn native_streams(reader: &IMFSourceReader) -> Vec<(u32, IMFMediaType)> {
    let mut streams = Vec::new();
    let mut index = 0u32;
    // SAFETY: as the function's contract says.
    while let Ok(native) = unsafe { reader.GetNativeMediaType(index, 0) } {
        streams.push((index, native));
        index += 1;
    }
    streams
}

fn major_of(media_type: &IMFMediaType) -> GUID {
    // SAFETY: a plain call on a live media type.
    unsafe { media_type.GetGUID(&MF_MT_MAJOR_TYPE) }.unwrap_or_default()
}

/// The length `reader`'s file says it has.
///
/// # Safety
/// `reader` is a live source reader.
unsafe fn duration_of(reader: &IMFSourceReader) -> i64 {
    // SAFETY: as the function's contract says; the PROPVARIANT is cleared after its
    // 64-bit value is read.
    unsafe {
        let Ok(mut duration) =
            reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
        else {
            return 0;
        };
        let value = i64::try_from(duration.Anonymous.Anonymous.Anonymous.uhVal).unwrap_or(0);
        let _ = PropVariantClear(&raw mut duration);
        value
    }
}

/// Where a decoded picture of `media_type` keeps its rows.
fn layout_of(media_type: &IMFMediaType) -> io::Result<Layout> {
    // SAFETY (whole block): plain reads of a live media type's attributes; the blob is
    // read into a buffer of exactly an MFVideoArea's size, then copied out unaligned.
    unsafe {
        let size = media_type.GetUINT64(&MF_MT_FRAME_SIZE)?;
        let (frame_width, frame_height) = ((size >> 32) as u32, (size & 0xFFFF_FFFF) as u32);
        // An RGB picture without a stride is stored bottom row first.
        let stride = media_type
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map_or(-((frame_width * 4) as i32), |s| s as i32);
        let mut area = [0u8; size_of::<MFVideoArea>()];
        let mut got = 0u32;
        let visible = media_type
            .GetBlob(
                &MF_MT_MINIMUM_DISPLAY_APERTURE,
                &mut area,
                Some(&raw mut got),
            )
            .ok()
            .filter(|()| got as usize == area.len())
            .map(|()| std::ptr::read_unaligned(area.as_ptr().cast::<MFVideoArea>()));
        let (left, top, width, height) = match visible {
            Some(a) if a.Area.cx > 0 && a.Area.cy > 0 => (
                a.OffsetX.value.max(0) as u32,
                a.OffsetY.value.max(0) as u32,
                a.Area.cx as u32,
                a.Area.cy as u32,
            ),
            _ => (0, 0, frame_width, frame_height),
        };
        if left + width > frame_width || top + height > frame_height {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The picture's visible part is outside it.",
            ));
        }
        Ok(Layout {
            frame_height,
            stride,
            left,
            top,
            width,
            height,
        })
    }
}

/// Whether every row `layout` shows lies in a block of `length` bytes holding the
/// frame's rows `pitch` bytes apart (negative: stored bottom row first): the pitch takes
/// a whole row, the rows shown are inside the frame, and the frame inside the block.
fn rows_fit(length: usize, pitch: i32, layout: &Layout) -> bool {
    let stride = pitch.unsigned_abs() as usize;
    let row_bytes = (layout.left as usize + layout.width as usize) * 4;
    stride >= row_bytes
        && layout.top as usize + layout.height as usize <= layout.frame_height as usize
        && stride
            .checked_mul(layout.frame_height as usize)
            .is_some_and(|needed| needed <= length)
}

fn too_small() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "A decoded picture is smaller than its size says.",
    )
}

/// A decoded picture's visible part, as BGRA top row first.
fn picture_of(sample: &IMFSample, layout: Layout) -> io::Result<Vec<u8>> {
    let row_bytes = layout.width as usize * 4;
    let mut out = vec![0u8; row_bytes * layout.height as usize];
    // SAFETY (whole block): the buffer is locked while read, and no row is read until
    // rows_fit has checked every one against the bytes Windows says it locked: Lock2DSize
    // gives the 2D buffer's first row, real pitch, start and length; Lock gives a
    // contiguous buffer's start and length.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let (first_row, pitch, two_d) = match buffer.cast::<IMF2DBuffer2>() {
            Ok(two_d) => {
                let mut first = std::ptr::null_mut();
                let mut pitch = 0i32;
                let mut start = std::ptr::null_mut();
                let mut length = 0u32;
                two_d.Lock2DSize(
                    MF2DBuffer_LockFlags_Read,
                    &raw mut first,
                    &raw mut pitch,
                    &raw mut start,
                    &raw mut length,
                )?;
                // The lowest row's start: the first row, or the last one when the rows
                // go bottom up; the block runs from there to the buffer's end.
                let into = first.offset_from(start);
                let rows_up = (layout.frame_height as isize - 1) * pitch as isize;
                let lowest = into + rows_up.min(0);
                let block = length as isize - lowest;
                if lowest < 0 || block < 0 || !rows_fit(block as usize, pitch, &layout) {
                    let _ = two_d.Unlock2D();
                    return Err(too_small());
                }
                (first, pitch, Some(two_d))
            }
            Err(_) => {
                let mut data = std::ptr::null_mut();
                let mut length = 0u32;
                buffer.Lock(&raw mut data, None, Some(&raw mut length))?;
                if !rows_fit(length as usize, layout.stride, &layout) {
                    let _ = buffer.Unlock();
                    return Err(too_small());
                }
                let first = if layout.stride < 0 {
                    data.add(
                        (layout.frame_height as usize - 1) * layout.stride.unsigned_abs() as usize,
                    )
                } else {
                    data
                };
                (first, layout.stride, None)
            }
        };
        for (y, row) in out.chunks_exact_mut(row_bytes).enumerate() {
            let from = first_row
                .offset((layout.top as isize + y as isize) * pitch as isize)
                .add(layout.left as usize * 4);
            std::ptr::copy_nonoverlapping(from, row.as_mut_ptr(), row_bytes);
        }
        match two_d {
            Some(two_d) => two_d.Unlock2D()?,
            None => buffer.Unlock()?,
        }
    }
    // RGB32's fourth byte is padding, not alpha.
    for pixel in out.as_chunks_mut::<4>().0 {
        pixel[3] = 255;
    }
    Ok(out)
}

/// A sample's bytes as 16-bit samples.
fn sound_of(sample: &IMFSample) -> io::Result<Vec<i16>> {
    // SAFETY: the buffer is locked while its `length` bytes are copied out.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data = std::ptr::null_mut();
        let mut length = 0u32;
        buffer.Lock(&raw mut data, None, Some(&raw mut length))?;
        let bytes = std::slice::from_raw_parts(data, length as usize).to_vec();
        buffer.Unlock()?;
        Ok(bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| i16::from_le_bytes(*b))
            .collect())
    }
}

/// A position for SetCurrentPosition: `at_100ns` as a 64-bit integer.
fn position(at_100ns: i64) -> PROPVARIANT {
    PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                vt: VT_I8,
                Anonymous: PROPVARIANT_0_0_0 { hVal: at_100ns },
                ..Default::default()
            }),
        },
    }
}

impl MediaReader {
    /// Opens the MP4 at `path` for decoding; every sound track too when `with_sound`.
    pub fn open(path: &Path, with_sound: bool) -> io::Result<MediaReader> {
        let started = Started::new()?;
        let url = HSTRING::from(path.as_os_str());
        let settings = attributes(1)?;
        // SAFETY (whole block): standard Source Reader calls on a reader made here; the
        // media types are made here and every out pointer is a local.
        unsafe {
            // Media Foundation's own conversion from the decoder's YUV to RGB32.
            settings.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromURL(&url, &settings)?;
            let streams = native_streams(&reader);
            let (video_index, video) = streams
                .iter()
                .find(|(_, t)| major_of(t) == MFMediaType_Video)
                .cloned()
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "The file has no picture.")
                })?;
            let fps = video.GetUINT64(&MF_MT_FRAME_RATE).map_or(0.0, |rate| {
                let (num, den) = ((rate >> 32) as f64, (rate & 0xFFFF_FFFF) as f64);
                if den > 0.0 { num / den } else { 0.0 }
            });
            // Every sound track: a trim of a two-track recording keeps both (A-10).
            let audio_indexes: Vec<u32> = if with_sound {
                streams
                    .iter()
                    .filter(|(_, t)| major_of(t) == MFMediaType_Audio)
                    .map(|(i, _)| *i)
                    .collect()
            } else {
                Vec::new()
            };
            reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
            reader.SetStreamSelection(video_index, true)?;
            let rgb = MFCreateMediaType()?;
            rgb.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            rgb.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(video_index, None, &rgb)?;
            let layout = layout_of(&reader.GetCurrentMediaType(video_index)?)?;
            let mut sound = Vec::with_capacity(audio_indexes.len());
            for &audio in &audio_indexes {
                reader.SetStreamSelection(audio, true)?;
                let pcm = MFCreateMediaType()?;
                pcm.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
                pcm.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
                pcm.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
                reader.SetCurrentMediaType(audio, None, &pcm)?;
                let now = reader.GetCurrentMediaType(audio)?;
                sound.push(AudioFormat {
                    sample_rate: now.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?,
                    channels: now.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?,
                });
            }
            let duration_100ns = duration_of(&reader);
            let audio_open = vec![true; audio_indexes.len()];
            Ok(MediaReader {
                reader,
                video_index,
                audio_indexes,
                layout,
                video_done: false,
                audio_open,
                width: layout.width,
                height: layout.height,
                fps,
                duration_100ns,
                sound,
                _started: started,
            })
        }
    }

    /// Goes to the key frame at or before `at_100ns`; decoding goes on from there.
    pub fn seek(&mut self, at_100ns: i64) -> io::Result<()> {
        let at = position(at_100ns.max(0));
        // SAFETY: a plain call on the live reader; the position outlives it and needs no
        // clearing (an integer).
        unsafe {
            self.reader
                .SetCurrentPosition(&GUID::zeroed(), &raw const at)
        }?;
        self.video_done = false;
        self.audio_open.fill(true);
        Ok(())
    }

    /// The next picture or sound, in the order the file holds them; None at the end.
    pub fn decode_next(&mut self) -> io::Result<Option<Decoded>> {
        while !(self.video_done && self.audio_open.iter().all(|open| !open)) {
            let mut index = 0u32;
            let mut flags = 0u32;
            let mut at = 0i64;
            let mut sample: Option<IMFSample> = None;
            // SAFETY: a plain call on the live reader; every out pointer is a local.
            unsafe {
                self.reader.ReadSample(
                    MF_SOURCE_READER_ANY_STREAM.0 as u32,
                    0,
                    Some(&raw mut index),
                    Some(&raw mut flags),
                    Some(&raw mut at),
                    Some(&raw mut sample),
                )
            }?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err(io::Error::other("The file couldn't be read on."));
            }
            if index == self.video_index {
                if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
                    // SAFETY: a plain call on the live reader.
                    let now = unsafe { self.reader.GetCurrentMediaType(self.video_index) }?;
                    self.layout = layout_of(&now)?;
                }
                if let Some(sample) = sample {
                    return Ok(Some(Decoded::Picture(DecodedFrame {
                        at_100ns: at,
                        width: self.layout.width,
                        height: self.layout.height,
                        pixels: picture_of(&sample, self.layout)?,
                    })));
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.video_done = true;
                }
            } else if let Some(track) = self.audio_indexes.iter().position(|i| *i == index) {
                if let Some(sample) = sample {
                    return Ok(Some(Decoded::Sound {
                        track,
                        at_100ns: at,
                        samples: sound_of(&sample)?,
                    }));
                }
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    self.audio_open[track] = false;
                }
            }
        }
        Ok(None)
    }
}

/// Copies `src` from `start_100ns` (a key frame) to `end_100ns` into a new MP4 at `dst`,
/// as stored: nothing decoded or encoded. The pictures copied.
pub fn copy_range(src: &Path, dst: &Path, start_100ns: i64, end_100ns: i64) -> io::Result<u32> {
    let _started = Started::new()?;
    let from = HSTRING::from(src.as_os_str());
    let to = HSTRING::from(dst.as_os_str());
    let container = attributes(1)?;
    let mut pictures = 0u32;
    // SAFETY (whole block): standard Source Reader and Sink Writer calls on objects made
    // here; samples pass from one to the other with only their times changed, and every
    // out pointer is a local.
    unsafe {
        container.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
        let reader = MFCreateSourceReaderFromURL(&from, None)?;
        let writer = MFCreateSinkWriterFromURL(&to, None, &container)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        // Each picture and sound stream, written as it is stored (no encoder between).
        let mut outputs: HashMap<u32, (u32, bool)> = HashMap::new();
        for (index, native) in native_streams(&reader) {
            let major = major_of(&native);
            if major != MFMediaType_Video && major != MFMediaType_Audio {
                continue;
            }
            reader.SetStreamSelection(index, true)?;
            let output = writer.AddStream(&native)?;
            writer.SetInputMediaType(output, &native, None)?;
            outputs.insert(index, (output, major == MFMediaType_Video));
        }
        if !outputs.values().any(|(_, is_video)| *is_video) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "The file has no picture.",
            ));
        }
        writer.BeginWriting()?;
        let at = position(start_100ns.max(0));
        reader.SetCurrentPosition(&GUID::zeroed(), &raw const at)?;
        let mut open = outputs.len();
        let mut started_video = false;
        while open > 0 {
            let mut index = 0u32;
            let mut flags = 0u32;
            let mut time = 0i64;
            let mut sample: Option<IMFSample> = None;
            reader.ReadSample(
                MF_SOURCE_READER_ANY_STREAM.0 as u32,
                0,
                Some(&raw mut index),
                Some(&raw mut flags),
                Some(&raw mut time),
                Some(&raw mut sample),
            )?;
            if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
                return Err(io::Error::other("The file couldn't be read on."));
            }
            let Some(&(output, is_video)) = outputs.get(&index) else {
                continue;
            };
            let ended = flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0;
            let past_end = sample.is_some() && time >= end_100ns;
            if ended || past_end {
                reader.SetStreamSelection(index, false)?;
                outputs.remove(&index);
                open -= 1;
                continue;
            }
            let Some(sample) = sample else { continue };
            if time + ROUNDING_100NS < start_100ns {
                continue;
            }
            if is_video {
                if !started_video
                    && sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) != 1
                {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "The start isn't a key frame, so it can't be copied as stored.",
                    ));
                }
                started_video = true;
                pictures += 1;
            }
            sample.SetSampleTime((time - start_100ns).max(0))?;
            writer.WriteSample(output, &sample)?;
        }
        if pictures == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "No picture falls between the start and the end.",
            ));
        }
        writer.Finalize()?;
    }
    Ok(pictures)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::media::{Mp4Sink, VideoFormat, can_encode_h264, media_info};

    #[test]
    fn a_picture_is_read_only_when_its_rows_fit_the_buffer() {
        // The 2D buffer's pitch, the layout and the bytes locked must agree, or no row is
        // read (A-M9: the 2D path read rows at the decoder's word).
        let layout = Layout {
            frame_height: 1088,
            stride: 7680,
            left: 0,
            top: 0,
            width: 1920,
            height: 1080,
        };
        assert!(rows_fit(7680 * 1088, 7680, &layout));
        assert!(
            !rows_fit(7680 * 1000, 7680, &layout),
            "fewer rows than the frame"
        );
        assert!(
            rows_fit(8192 * 1088, 8192, &layout),
            "a wider pitch, as GPUs align it"
        );
        assert!(
            !rows_fit(4000 * 1088, 4000, &layout),
            "a pitch narrower than a row"
        );
        let past = Layout { top: 10, ..layout };
        assert!(!rows_fit(7680 * 1088, 7680, &past), "rows past the frame");
        assert!(rows_fit(7680 * 1088, -7680, &layout), "rows bottom up");
    }

    /// Media Foundation's H.264 encoder isn't on CI's Windows Server image.
    fn encoder_here() -> bool {
        if can_encode_h264() {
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
    fn shade(n: u32) -> [u8; 3] {
        let step = (n * 20 % 200) as u8;
        [20 + step, 128, 220 - step]
    }

    /// A 320 x 240 recording of `seconds` at 10 frames a second (a key frame each
    /// second), with a quiet tone when `with_sound`.
    fn recording(dir: &Path, seconds: u32, with_sound: bool) -> PathBuf {
        let path = dir.join("source.mp4");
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

    /// The middle pixel's blue, green and red.
    fn middle(frame: &DecodedFrame) -> [u8; 3] {
        let at = ((frame.height / 2 * frame.width + frame.width / 2) * 4) as usize;
        [frame.pixels[at], frame.pixels[at + 1], frame.pixels[at + 2]]
    }

    fn close(a: [u8; 3], b: [u8; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 12)
    }

    #[test]
    fn pictures_decode_to_bgra_in_order() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), 2, false);
        let mut reader = MediaReader::open(&path, false).unwrap();
        assert_eq!((reader.width, reader.height), (320, 240));
        assert!((reader.fps - 10.0).abs() < 0.01, "{}", reader.fps);
        assert!((reader.duration_100ns - 20_000_000).abs() <= 1_000_000);
        let mut frames = Vec::new();
        while let Some(decoded) = reader.decode_next().unwrap() {
            if let Decoded::Picture(frame) = decoded {
                frames.push(frame);
            }
        }
        assert_eq!(frames.len(), 20);
        assert!(frames.windows(2).all(|w| w[0].at_100ns < w[1].at_100ns));
        let first = &frames[0];
        assert_eq!(first.pixels.len(), 320 * 240 * 4);
        assert!(close(middle(first), shade(0)), "{:?}", middle(first));
        assert!(
            close(middle(&frames[13]), shade(13)),
            "{:?}",
            middle(&frames[13])
        );
    }

    #[test]
    fn a_seek_lands_on_the_key_frame_at_or_before() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), 3, false);
        let mut reader = MediaReader::open(&path, false).unwrap();
        reader.seek(15_000_000).unwrap();
        let Some(Decoded::Picture(frame)) = reader.decode_next().unwrap() else {
            panic!("a picture after the seek");
        };
        assert_eq!(frame.at_100ns, 10_000_000, "the key frame at 1 s");
        assert!(close(middle(&frame), shade(10)), "{:?}", middle(&frame));
    }

    #[test]
    fn sound_decodes_to_pcm() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), 1, true);
        let mut reader = MediaReader::open(&path, true).unwrap();
        assert_eq!(
            reader.sound,
            [AudioFormat {
                sample_rate: 48_000,
                channels: 2
            }]
        );
        let mut samples = 0usize;
        let mut loudest = 0i16;
        while let Some(decoded) = reader.decode_next().unwrap() {
            if let Decoded::Sound { samples: s, .. } = decoded {
                samples += s.len();
                loudest = loudest.max(s.iter().map(|v| v.saturating_abs()).max().unwrap_or(0));
            }
        }
        assert!(samples >= 80_000, "about a second of stereo: {samples}");
        assert!((1_500..6_000).contains(&loudest), "the tone: {loudest}");
    }

    #[test]
    fn a_range_is_copied_as_stored() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = recording(dir.path(), 4, true);
        let cut = dir.path().join("cut.mp4");
        let copied = copy_range(&path, &cut, 10_000_000, 30_000_000).unwrap();
        assert_eq!(copied, 20, "1 s to 3 s at 10 frames a second");
        let info = media_info(&cut).unwrap();
        assert_eq!(info.frames, 20);
        assert_eq!(info.keyframes_100ns, [0, 10_000_000]);
        assert_eq!(info.audio_tracks, 1);
        assert!((info.duration_100ns - 20_000_000).abs() <= 1_000_000);
        let mut reader = MediaReader::open(&cut, false).unwrap();
        let Some(Decoded::Picture(first)) = reader.decode_next().unwrap() else {
            panic!("a picture");
        };
        assert!(close(middle(&first), shade(10)), "{:?}", middle(&first));
        // Not a key frame: refused, as a lossless copy can't start there.
        let refused = copy_range(&path, &dir.path().join("no.mp4"), 15_000_000, 30_000_000);
        assert!(refused.is_err());
    }
}

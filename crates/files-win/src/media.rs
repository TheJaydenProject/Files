//! Media Foundation for recordings (DESIGN D-25, §12): MP4 files with H.264 video (the
//! graphics card's encoder where it has one) and AAC sound, written by a Sink Writer from
//! frames in memory or on the GPU; and an MP4's facts read back (size, length, frames,
//! key frames).

use std::io;
use std::path::Path;

use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Multithread, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize, IMF2DBuffer, IMFActivate,
    IMFAttributes, IMFDXGIDeviceManager, IMFMediaType, IMFSample, IMFSinkWriter,
    MF_E_INVALIDMEDIATYPE, MF_MT_AUDIO_AVG_BYTES_PER_SECOND, MF_MT_AUDIO_BITS_PER_SAMPLE,
    MF_MT_AUDIO_BLOCK_ALIGNMENT, MF_MT_AUDIO_NUM_CHANNELS, MF_MT_AUDIO_SAMPLES_PER_SECOND,
    MF_MT_AVG_BITRATE, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MF_PD_DURATION, MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
    MF_SINK_WRITER_D3D_MANAGER, MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_ENDOFSTREAM, MF_TRANSCODE_CONTAINERTYPE,
    MF_VERSION, MFAudioFormat_AAC, MFAudioFormat_PCM, MFCreateAttributes,
    MFCreateDXGIDeviceManager, MFCreateDXGISurfaceBuffer, MFCreateMediaType, MFCreateMemoryBuffer,
    MFCreateSample, MFCreateSinkWriterFromURL, MFCreateSourceReaderFromURL, MFMediaType_Audio,
    MFMediaType_Video, MFSTARTUP_FULL, MFSampleExtension_CleanPoint, MFShutdown, MFStartup,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_ASYNCMFT, MFT_ENUM_FLAG_HARDWARE,
    MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT, MFT_REGISTER_TYPE_INFO, MFTEnumEx,
    MFTranscodeContainerType_MPEG4, MFVideoFormat_H264, MFVideoFormat_RGB32,
    MFVideoInterlace_Progressive, eAVEncH264VProfile_High,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::core::{HSTRING, Interface};

use crate::capture::CapturedFrame;
use crate::d3d::D3d;

/// The video a recording is encoded at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoFormat {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub bitrate: u32,
}

/// A sound track: 16-bit PCM in, AAC out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFormat {
    pub sample_rate: u32,
    pub channels: u32,
}

/// Media Foundation, started for as long as this lives (startups are counted).
pub(crate) struct Started;

impl Started {
    pub(crate) fn new() -> io::Result<Started> {
        // SAFETY: a plain call, paired with MFShutdown in Drop.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }?;
        Ok(Started)
    }
}

impl Drop for Started {
    fn drop(&mut self) {
        // SAFETY: pairs with the MFStartup in `new`.
        unsafe {
            let _ = MFShutdown();
        }
    }
}

/// The graphics card for frames that stay on it: a Direct3D 11 device shared with Media
/// Foundation's encoder.
pub struct Gpu {
    pub(crate) d3d: D3d,
    manager: IMFDXGIDeviceManager,
    _started: Started,
}

/// A BGRA picture on the graphics card.
pub struct GpuTexture {
    pub(crate) texture: ID3D11Texture2D,
    pub width: u32,
    pub height: u32,
}

impl Gpu {
    pub fn new() -> io::Result<Gpu> {
        let started = Started::new()?;
        let d3d = D3d::new()?;
        // The encoder uses the device from threads of its own.
        let guarded: ID3D11Multithread = d3d.device.cast()?;
        let mut token = 0u32;
        let mut manager = None;
        // SAFETY: plain calls on a live device; the out pointers are locals.
        unsafe {
            let _ = guarded.SetMultithreadProtected(true);
            MFCreateDXGIDeviceManager(&raw mut token, &raw mut manager)?;
        }
        let manager =
            manager.ok_or_else(|| io::Error::other("Media Foundation made no device manager"))?;
        // SAFETY: hands the live device to the manager with the token it gave.
        unsafe { manager.ResetDevice(&d3d.device, token) }?;
        Ok(Gpu {
            d3d,
            manager,
            _started: started,
        })
    }

    /// `pixels` (BGRA, top row first) as a texture.
    pub fn upload(&self, width: u32, height: u32, pixels: &[u8]) -> io::Result<GpuTexture> {
        if u64::try_from(pixels.len()).ok() != Some(u64::from(width) * u64::from(height) * 4) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "The pixels don't fill the texture.",
            ));
        }
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: pixels.as_ptr().cast(),
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let texture = self.texture(width, height, Some(&data))?;
        Ok(GpuTexture {
            texture,
            width,
            height,
        })
    }

    /// A new BGRA texture of this device, filled from `data` when given.
    pub(crate) fn texture(
        &self,
        width: u32,
        height: u32,
        data: Option<&D3D11_SUBRESOURCE_DATA>,
    ) -> io::Result<ID3D11Texture2D> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture = None;
        // SAFETY: a description and initial data (if any) of exactly the texture's size;
        // `data`'s pixels outlive the call.
        unsafe {
            self.d3d.device.CreateTexture2D(
                &raw const desc,
                data.map(|d| d as *const D3D11_SUBRESOURCE_DATA),
                Some(&raw mut texture),
            )
        }?;
        texture.ok_or_else(|| io::Error::other("Direct3D made no texture"))
    }

    /// A texture's pixels, read back.
    pub fn download(&self, texture: &GpuTexture) -> io::Result<CapturedFrame> {
        let (width, height, pixels) =
            self.d3d
                .read_bgra(&texture.texture, texture.width, texture.height)?;
        Ok(CapturedFrame {
            width,
            height,
            pixels,
        })
    }
}

/// `high` and `low` in one u64, as Media Foundation packs sizes and rates.
fn pack(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

/// One frame's length at `fps`, in 100-nanosecond units.
fn frame_100ns(fps: u32) -> i64 {
    10_000_000 / i64::from(fps.max(1))
}

/// An MP4 being written.
pub struct Mp4Sink {
    writer: IMFSinkWriter,
    video: u32,
    audio: Vec<(u32, AudioFormat)>,
    format: VideoFormat,
    _started: Started,
}

impl Mp4Sink {
    /// Starts `path` with `video` and one AAC track per `audio`; frames go to the GPU's
    /// encoder through `gpu` when given.
    pub fn create(
        path: &Path,
        video: VideoFormat,
        audio: &[AudioFormat],
        gpu: Option<&Gpu>,
    ) -> io::Result<Mp4Sink> {
        match Mp4Sink::create_with(path, video, audio, gpu, true) {
            // A graphics card's encoder refuses pictures below its smallest size (a tiny
            // GIF): Windows' own software encoder takes them, for frames in memory.
            Err(e) if gpu.is_none() && e.raw_os_error() == Some(MF_E_INVALIDMEDIATYPE.0) => {
                let _ = std::fs::remove_file(path);
                Mp4Sink::create_with(path, video, audio, None, false)
            }
            made => made,
        }
    }

    fn create_with(
        path: &Path,
        video: VideoFormat,
        audio: &[AudioFormat],
        gpu: Option<&Gpu>,
        hardware: bool,
    ) -> io::Result<Mp4Sink> {
        let started = Started::new()?;
        let url = HSTRING::from(path.as_os_str());
        // SAFETY (whole block): standard Media Foundation calls on objects made here;
        // every GUID and out pointer is a constant or a local.
        unsafe {
            let mut attributes: Option<IMFAttributes> = None;
            MFCreateAttributes(&raw mut attributes, 4)?;
            let attributes = attributes
                .ok_or_else(|| io::Error::other("Media Foundation made no attributes"))?;
            attributes.SetUINT32(
                &MF_READWRITE_ENABLE_HARDWARE_TRANSFORMS,
                u32::from(hardware),
            )?;
            attributes.SetGUID(&MF_TRANSCODE_CONTAINERTYPE, &MFTranscodeContainerType_MPEG4)?;
            if let Some(gpu) = gpu {
                attributes.SetUnknown(&MF_SINK_WRITER_D3D_MANAGER, &gpu.manager)?;
            }
            let writer = MFCreateSinkWriterFromURL(&url, None, &attributes)?;
            let out = MFCreateMediaType()?;
            out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            out.SetUINT32(&MF_MT_AVG_BITRATE, video.bitrate)?;
            out.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            out.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_High.0 as u32)?;
            set_picture(&out, video)?;
            let stream = writer.AddStream(&out)?;
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            input.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
            // A positive stride: rows top first, as the frames come.
            input.SetUINT32(&MF_MT_DEFAULT_STRIDE, video.width * 4)?;
            set_picture(&input, video)?;
            // A key frame each second, so a trim can start losslessly there, and no
            // B-frames, so frames are stored in the order they show and a cut is exact.
            let mut encoding: Option<IMFAttributes> = None;
            MFCreateAttributes(&raw mut encoding, 2)?;
            let encoding =
                encoding.ok_or_else(|| io::Error::other("Media Foundation made no attributes"))?;
            encoding.SetUINT32(&CODECAPI_AVEncMPVGOPSize, video.fps.max(1))?;
            encoding.SetUINT32(&CODECAPI_AVEncMPVDefaultBPictureCount, 0)?;
            writer.SetInputMediaType(stream, &input, &encoding)?;
            let mut tracks = Vec::with_capacity(audio.len());
            for format in audio {
                tracks.push((add_audio(&writer, *format)?, *format));
            }
            writer.BeginWriting()?;
            Ok(Mp4Sink {
                writer,
                video: stream,
                audio: tracks,
                format: video,
                _started: started,
            })
        }
    }

    /// One frame from memory (BGRA, top row first, the video's size), shown at
    /// `at_100ns` (100-nanosecond units from the start) for one frame's time.
    pub fn push_bgra(&mut self, pixels: &[u8], at_100ns: i64) -> io::Result<()> {
        self.push_bgra_lasting(pixels, at_100ns, frame_100ns(self.format.fps))
    }

    /// `push_bgra` for a frame shown `lasts_100ns` (a GIF's frames each have their own
    /// time).
    pub fn push_bgra_lasting(
        &mut self,
        pixels: &[u8],
        at_100ns: i64,
        lasts_100ns: i64,
    ) -> io::Result<()> {
        let size = u64::from(self.format.width) * u64::from(self.format.height) * 4;
        if u64::try_from(pixels.len()).ok() != Some(size) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "A frame isn't the recording's size.",
            ));
        }
        let sample = memory_sample(pixels)?;
        self.write(self.video, &sample, at_100ns, lasts_100ns)
    }

    /// One frame on the GPU (a texture of the sink's `gpu`, the video's size).
    pub fn push_texture(&mut self, texture: &GpuTexture, at_100ns: i64) -> io::Result<()> {
        // SAFETY (whole block): wraps a live texture of the sink's device in a buffer; the
        // sample holds its own reference for as long as the encoder needs it.
        let sample = unsafe {
            let buffer =
                MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &texture.texture, 0, false)?;
            let two_d: IMF2DBuffer = buffer.cast()?;
            buffer.SetCurrentLength(two_d.GetContiguousLength()?)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample
        };
        self.write(self.video, &sample, at_100ns, frame_100ns(self.format.fps))
    }

    /// Sound for track `track`: interleaved 16-bit samples, starting at `at_100ns`.
    pub fn push_audio(&mut self, track: usize, samples: &[i16], at_100ns: i64) -> io::Result<()> {
        let (stream, format) = *self.audio.get(track).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "There is no such sound track.")
        })?;
        if samples.is_empty() {
            return Ok(());
        }
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let frames = samples.len() as i64 / i64::from(format.channels.max(1));
        let duration = frames * 10_000_000 / i64::from(format.sample_rate.max(1));
        let sample = memory_sample(&bytes)?;
        self.write(stream, &sample, at_100ns, duration)
    }

    fn write(&self, stream: u32, sample: &IMFSample, at: i64, duration: i64) -> io::Result<()> {
        // SAFETY: plain calls on the live sample and writer.
        unsafe {
            sample.SetSampleTime(at)?;
            sample.SetSampleDuration(duration)?;
            self.writer.WriteSample(stream, sample)?;
        }
        Ok(())
    }

    /// Writes the file's index and closes it.
    pub fn finish(self) -> io::Result<()> {
        // SAFETY: a plain call on the live writer, once.
        unsafe { self.writer.Finalize() }?;
        Ok(())
    }
}

/// Frame size, frame rate and square pixels on a video type.
///
/// # Safety
/// `media_type` is a live media type.
unsafe fn set_picture(media_type: &IMFMediaType, video: VideoFormat) -> io::Result<()> {
    // SAFETY: as the function's contract says.
    unsafe {
        media_type.SetUINT64(&MF_MT_FRAME_SIZE, pack(video.width, video.height))?;
        media_type.SetUINT64(&MF_MT_FRAME_RATE, pack(video.fps.max(1), 1))?;
        media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
    }
    Ok(())
}

/// An AAC track taking 16-bit PCM in `format`: its stream index.
///
/// # Safety
/// `writer` is a live sink writer that hasn't begun writing.
unsafe fn add_audio(writer: &IMFSinkWriter, format: AudioFormat) -> io::Result<u32> {
    // SAFETY: as the function's contract says; the types are made here.
    unsafe {
        let out = MFCreateMediaType()?;
        out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        out.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_AAC)?;
        out.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        out.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, format.sample_rate)?;
        out.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, format.channels)?;
        // 192 kbit/s, one of the four rates Windows' AAC encoder takes.
        out.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 24_000)?;
        let stream = writer.AddStream(&out)?;
        let input = MFCreateMediaType()?;
        input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)?;
        input.SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_PCM)?;
        input.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?;
        input.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, format.sample_rate)?;
        input.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, format.channels)?;
        input.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, format.channels * 2)?;
        input.SetUINT32(
            &MF_MT_AUDIO_AVG_BYTES_PER_SECOND,
            format.sample_rate * format.channels * 2,
        )?;
        writer.SetInputMediaType(stream, &input, None)?;
        Ok(stream)
    }
}

/// A sample holding a copy of `bytes` in memory.
fn memory_sample(bytes: &[u8]) -> io::Result<IMFSample> {
    let len = u32::try_from(bytes.len()).map_err(io::Error::other)?;
    // SAFETY: the buffer holds at least `len` bytes; it is written only while locked.
    unsafe {
        let buffer = MFCreateMemoryBuffer(len)?;
        let mut data = std::ptr::null_mut();
        buffer.Lock(&raw mut data, None, None)?;
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data, bytes.len());
        buffer.Unlock()?;
        buffer.SetCurrentLength(len)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        Ok(sample)
    }
}

/// What an MP4 holds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaInfo {
    pub width: u32,
    pub height: u32,
    pub duration_100ns: i64,
    /// Video frames, counted.
    pub frames: u32,
    /// When each key frame shows, from the start.
    pub keyframes_100ns: Vec<i64>,
    pub audio_tracks: u32,
}

/// The facts of the MP4 at `path`, read through Media Foundation.
pub fn media_info(path: &Path) -> io::Result<MediaInfo> {
    let _started = Started::new()?;
    let url = HSTRING::from(path.as_os_str());
    let mut info = MediaInfo::default();
    // SAFETY (whole block): standard Source Reader calls on a reader made here; the
    // PROPVARIANT is cleared after reading its 64-bit value, and every out pointer is a
    // local.
    unsafe {
        let reader = MFCreateSourceReaderFromURL(&url, None)?;
        let mut duration = reader
            .GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)?;
        info.duration_100ns =
            i64::try_from(duration.Anonymous.Anonymous.Anonymous.uhVal).unwrap_or(0);
        let _ = PropVariantClear(&raw mut duration);
        let mut index = 0u32;
        while let Ok(native) = reader.GetNativeMediaType(index, 0) {
            if native.GetGUID(&MF_MT_MAJOR_TYPE)? == MFMediaType_Audio {
                info.audio_tracks += 1;
            }
            index += 1;
        }
        let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
        let native = reader.GetNativeMediaType(video, 0)?;
        let size = native.GetUINT64(&MF_MT_FRAME_SIZE)?;
        info.width = (size >> 32) as u32;
        info.height = (size & 0xFFFF_FFFF) as u32;
        // Only the video, as it is stored: nothing is decoded to count it.
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(video, true)?;
        loop {
            let mut flags = 0u32;
            let mut at = 0i64;
            let mut sample: Option<IMFSample> = None;
            reader.ReadSample(
                video,
                0,
                None,
                Some(&raw mut flags),
                Some(&raw mut at),
                Some(&raw mut sample),
            )?;
            if let Some(sample) = sample {
                info.frames += 1;
                if sample.GetUINT32(&MFSampleExtension_CleanPoint).unwrap_or(0) == 1 {
                    info.keyframes_100ns.push(at);
                }
            }
            if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                break;
            }
        }
    }
    Ok(info)
}

/// Whether this PC can make H.264: Media Foundation is there (Windows Server leaves it
/// out unless its feature is added) with an H.264 encoder.
pub fn can_encode_h264() -> bool {
    let Ok(_started) = Started::new() else {
        return false;
    };
    let wanted = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut found: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: MFTEnumEx hands back an array of `count` activation objects it allocated;
    // each is released by dropping it and the array is freed with CoTaskMemFree.
    unsafe {
        let listed = MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_SYNCMFT
                | MFT_ENUM_FLAG_ASYNCMFT
                | MFT_ENUM_FLAG_HARDWARE
                | MFT_ENUM_FLAG_SORTANDFILTER,
            None,
            Some(&raw const wanted),
            &raw mut found,
            &raw mut count,
        );
        if !found.is_null() {
            for i in 0..count as usize {
                drop(std::ptr::read(found.add(i)));
            }
            CoTaskMemFree(Some(found.cast_const().cast()));
        }
        listed.is_ok() && count > 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `width` x `height` frame of one colour that changes with `n`.
    fn colour(width: u32, height: u32, n: u32) -> Vec<u8> {
        let shade = (n * 8 % 256) as u8;
        (0..width * height)
            .flat_map(|_| [shade, 255 - shade, 128, 255])
            .collect()
    }

    /// Media Foundation's H.264 encoder isn't on every PC: CI's Windows Server image has
    /// none. The tests say so there and stop; on a desktop they run in full.
    fn encoder_here() -> bool {
        if can_encode_h264() {
            return true;
        }
        assert!(
            std::env::var_os("CI").is_some(),
            "this PC should have Media Foundation's H.264 encoder"
        );
        eprintln!("skipped: no H.264 encoder here (Windows Server without Media Foundation)");
        false
    }

    #[test]
    fn frames_from_memory_make_an_mp4() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("memory.mp4");
        let video = VideoFormat {
            width: 320,
            height: 240,
            fps: 30,
            bitrate: 1_000_000,
        };
        let mut sink = Mp4Sink::create(&path, video, &[], None).unwrap();
        for n in 0..45u32 {
            sink.push_bgra(&colour(320, 240, n), i64::from(n) * 333_333)
                .unwrap();
        }
        sink.finish().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[4..8], b"ftyp", "an MP4");
        let info = media_info(&path).unwrap();
        assert_eq!((info.width, info.height), (320, 240));
        assert_eq!(info.frames, 45, "every frame pushed is in the file");
        assert!(
            (info.duration_100ns - 15_000_000).abs() <= 1_000_000,
            "about 1.5 s: {}",
            info.duration_100ns
        );
        assert_eq!(
            info.keyframes_100ns.first(),
            Some(&0),
            "it starts on a key frame"
        );
        assert_eq!(info.audio_tracks, 0);
    }

    #[test]
    fn key_frames_come_every_second() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keys.mp4");
        let video = VideoFormat {
            width: 320,
            height: 240,
            fps: 10,
            bitrate: 500_000,
        };
        let mut sink = Mp4Sink::create(&path, video, &[], None).unwrap();
        for n in 0..35u32 {
            sink.push_bgra(&colour(320, 240, n), i64::from(n) * 1_000_000)
                .unwrap();
        }
        sink.finish().unwrap();
        let info = media_info(&path).unwrap();
        assert_eq!(
            info.keyframes_100ns,
            [0, 10_000_000, 20_000_000, 30_000_000],
            "a trim can start losslessly at each second"
        );
    }

    #[test]
    fn frames_on_the_gpu_make_an_mp4() {
        if !encoder_here() {
            return;
        }
        let gpu = Gpu::new().unwrap();
        let texture = gpu.upload(640, 360, &colour(640, 360, 3)).unwrap();
        let back = gpu.download(&texture).unwrap();
        assert_eq!((back.width, back.height), (640, 360));
        assert_eq!(&back.pixels[..4], &[24, 231, 128, 255], "uploaded as given");
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("gpu.mp4");
        let video = VideoFormat {
            width: 640,
            height: 360,
            fps: 60,
            bitrate: 2_000_000,
        };
        let mut sink = Mp4Sink::create(&path, video, &[], Some(&gpu)).unwrap();
        for n in 0..30u32 {
            sink.push_texture(&texture, i64::from(n) * 166_667).unwrap();
        }
        sink.finish().unwrap();
        let info = media_info(&path).unwrap();
        assert_eq!((info.width, info.height, info.frames), (640, 360, 30));
    }

    #[test]
    fn sound_makes_an_aac_track() {
        if !encoder_here() {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sound.mp4");
        let video = VideoFormat {
            width: 160,
            height: 120,
            fps: 10,
            bitrate: 300_000,
        };
        let stereo = AudioFormat {
            sample_rate: 48_000,
            channels: 2,
        };
        let mut sink = Mp4Sink::create(&path, video, &[stereo], None).unwrap();
        for n in 0..10u32 {
            sink.push_bgra(&colour(160, 120, n), i64::from(n) * 1_000_000)
                .unwrap();
        }
        // A second of a quiet 440 Hz tone, in tenths.
        for tenth in 0..10i64 {
            let samples: Vec<i16> = (0..4_800)
                .flat_map(|i| {
                    let t = (tenth * 4_800 + i) as f64 / 48_000.0;
                    let v = ((t * 440.0 * std::f64::consts::TAU).sin() * 3_000.0) as i16;
                    [v, v]
                })
                .collect();
            sink.push_audio(0, &samples, tenth * 1_000_000).unwrap();
        }
        sink.finish().unwrap();
        let info = media_info(&path).unwrap();
        assert_eq!(info.audio_tracks, 1);
        assert_eq!(info.frames, 10);
    }
}

//! Link's video encoder (DESIGN 7.9, 12): H.264 a frame at a time, for streaming rather
//! than a file. Media Foundation's synchronous H.264 encoder in low-latency mode: an
//! NV12 frame in, its access unit out at once (Annex B, start codes), at a constant
//! bitrate that can change mid-stream, with a key frame whenever one is asked for.
//! Slice 9's Mp4Sink writes MP4 files through a Sink Writer, which hands out no access
//! units, so this drives the encoder itself.

use std::io;
use std::mem::ManuallyDrop;

use windows::Win32::Foundation::VARIANT_BOOL;
use windows::Win32::Media::MediaFoundation::{
    CODECAPI_AVEncCommonMeanBitRate, CODECAPI_AVEncCommonRateControlMode,
    CODECAPI_AVEncMPVDefaultBPictureCount, CODECAPI_AVEncMPVGOPSize,
    CODECAPI_AVEncVideoForceKeyFrame, CODECAPI_AVLowLatencyMode, ICodecAPI, IMFActivate,
    IMFMediaType, IMFSample, IMFTransform, MF_E_NOTACCEPTING, MF_E_TRANSFORM_NEED_MORE_INPUT,
    MF_E_TRANSFORM_STREAM_CHANGE, MF_MT_AVG_BITRATE, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE,
    MF_MT_INTERLACE_MODE, MF_MT_MAJOR_TYPE, MF_MT_MPEG2_PROFILE, MF_MT_PIXEL_ASPECT_RATIO,
    MF_MT_SUBTYPE, MFCreateMediaType, MFCreateMemoryBuffer, MFCreateSample, MFMediaType_Video,
    MFT_CATEGORY_VIDEO_ENCODER, MFT_ENUM_FLAG_SORTANDFILTER, MFT_ENUM_FLAG_SYNCMFT,
    MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, MFT_MESSAGE_NOTIFY_END_OF_STREAM,
    MFT_MESSAGE_NOTIFY_END_STREAMING, MFT_MESSAGE_NOTIFY_START_OF_STREAM, MFT_OUTPUT_DATA_BUFFER,
    MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES, MFT_OUTPUT_STREAM_PROVIDES_SAMPLES,
    MFT_REGISTER_TYPE_INFO, MFTEnumEx, MFVideoFormat_H264, MFVideoFormat_NV12,
    MFVideoInterlace_Progressive, eAVEncCommonRateControlMode_CBR, eAVEncH264VProfile_Main,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Variant::{
    VARIANT, VARIANT_0, VARIANT_0_0, VARIANT_0_0_0, VT_BOOL, VT_UI4,
};
use windows::core::Interface;

use crate::media::Started;

/// A key frame every 4 seconds even when none is asked for.
const KEY_FRAME_SECONDS: u32 = 4;

fn variant(vt: windows::Win32::System::Variant::VARENUM, value: VARIANT_0_0_0) -> VARIANT {
    VARIANT {
        Anonymous: VARIANT_0 {
            Anonymous: ManuallyDrop::new(VARIANT_0_0 {
                vt,
                wReserved1: 0,
                wReserved2: 0,
                wReserved3: 0,
                Anonymous: value,
            }),
        },
    }
}

fn number(value: u32) -> VARIANT {
    variant(VT_UI4, VARIANT_0_0_0 { ulVal: value })
}

fn yes() -> VARIANT {
    // VARIANT_TRUE is all bits set.
    variant(
        VT_BOOL,
        VARIANT_0_0_0 {
            boolVal: VARIANT_BOOL(-1),
        },
    )
}

/// `high` and `low` in one u64, as Media Foundation packs sizes and rates.
fn pack(high: u32, low: u32) -> u64 {
    (u64::from(high) << 32) | u64::from(low)
}

/// An H.264 encoder for one stream of `width` x `height` NV12 frames.
pub struct H264Encoder {
    transform: IMFTransform,
    codec: ICodecAPI,
    width: u32,
    height: u32,
    fps: u32,
    /// The encoder hands out its own samples; else each output needs one of this size.
    provides_samples: bool,
    output_size: u32,
    _started: Started,
}

// SAFETY: the encoder is a free-threaded COM object used from one thread at a time (the
// struct is never shared, only moved), as Media Foundation allows for synchronous MFTs.
unsafe impl Send for H264Encoder {}

impl H264Encoder {
    /// An encoder at `bitrate` bits a second; `width` and `height` are even.
    pub fn new(width: u32, height: u32, fps: u32, bitrate: u32) -> io::Result<H264Encoder> {
        if width == 0 || height == 0 || width % 2 == 1 || height % 2 == 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "H.264 frames need even sides",
            ));
        }
        let started = Started::new()?;
        let transform = find_encoder()?;
        let fps = fps.max(1);
        let codec: ICodecAPI = transform.cast()?;
        // SAFETY (whole block): standard calls on the encoder made above; every GUID and
        // VARIANT passed is a constant or a local alive for the call.
        unsafe {
            codec.SetValue(&CODECAPI_AVLowLatencyMode, &yes())?;
            codec.SetValue(
                &CODECAPI_AVEncCommonRateControlMode,
                &number(eAVEncCommonRateControlMode_CBR.0 as u32),
            )?;
            codec.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &number(bitrate))?;
            codec.SetValue(&CODECAPI_AVEncMPVGOPSize, &number(fps * KEY_FRAME_SECONDS))?;
            codec.SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &number(0))?;
            // Encoders take their output type first.
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_H264)?;
            output.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            output.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
            set_picture(&output, width, height, fps)?;
            transform.SetOutputType(0, &output, 0)?;
            let input = MFCreateMediaType()?;
            input.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            input.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
            set_picture(&input, width, height, fps)?;
            transform.SetInputType(0, &input, 0)?;
            let info = transform.GetOutputStreamInfo(0)?;
            let provides = (MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0
                | MFT_OUTPUT_STREAM_CAN_PROVIDE_SAMPLES.0) as u32;
            let provides_samples = info.dwFlags & provides != 0;
            // A key frame is never bigger than its raw frame.
            let output_size = info.cbSize.max(width * height * 3 / 2);
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            Ok(H264Encoder {
                transform,
                codec,
                width,
                height,
                fps,
                provides_samples,
                output_size,
                _started: started,
            })
        }
    }

    /// Encodes one NV12 frame (the luma plane, then interleaved chroma) shown at
    /// `at_100ns`: the access units that came out (one, in low-latency mode). With
    /// `keyframe`, this frame is a key frame.
    pub fn encode(
        &mut self,
        nv12: &[u8],
        at_100ns: i64,
        keyframe: bool,
    ) -> io::Result<Vec<Vec<u8>>> {
        let expected = self.width as usize * self.height as usize * 3 / 2;
        if nv12.len() != expected {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "A frame isn't the stream's size.",
            ));
        }
        if keyframe {
            // SAFETY: a plain call with a constant GUID and a local VARIANT.
            unsafe {
                self.codec
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &number(1))?;
            }
        }
        let sample = memory_sample(nv12)?;
        let duration = 10_000_000 / i64::from(self.fps);
        // SAFETY: plain calls on the live sample.
        unsafe {
            sample.SetSampleTime(at_100ns)?;
            sample.SetSampleDuration(duration)?;
        }
        let mut units = Vec::new();
        // SAFETY: the sample and encoder are live; ProcessInput takes its own reference.
        match unsafe { self.transform.ProcessInput(0, &sample, 0) } {
            Ok(()) => {}
            Err(e) if e.code() == MF_E_NOTACCEPTING => {
                // Output waiting first: take it, then the frame goes in.
                self.drain(&mut units)?;
                // SAFETY: as above.
                unsafe { self.transform.ProcessInput(0, &sample, 0) }?;
            }
            Err(e) => return Err(e.into()),
        }
        self.drain(&mut units)?;
        Ok(units)
    }

    /// A new constant bitrate, from the next frame on.
    pub fn set_bitrate(&mut self, bitrate: u32) -> io::Result<()> {
        // SAFETY: a plain call with a constant GUID and a local VARIANT.
        unsafe {
            self.codec
                .SetValue(&CODECAPI_AVEncCommonMeanBitRate, &number(bitrate))?;
        }
        Ok(())
    }

    /// Takes every access unit the encoder has ready.
    fn drain(&mut self, units: &mut Vec<Vec<u8>>) -> io::Result<()> {
        loop {
            let given = if self.provides_samples {
                None
            } else {
                Some(empty_sample(self.output_size)?)
            };
            let mut buffers = [MFT_OUTPUT_DATA_BUFFER {
                dwStreamID: 0,
                pSample: ManuallyDrop::new(given),
                dwStatus: 0,
                pEvents: ManuallyDrop::new(None),
            }];
            let mut status = 0u32;
            // SAFETY: one output buffer for stream 0; whatever the encoder puts in it
            // (or leaves there) is taken out of the ManuallyDrop below and dropped once.
            let produced = unsafe { self.transform.ProcessOutput(0, &mut buffers, &mut status) };
            // SAFETY: each field is taken once; both are dropped when these go.
            let (sample, events) = unsafe {
                (
                    ManuallyDrop::take(&mut buffers[0].pSample),
                    ManuallyDrop::take(&mut buffers[0].pEvents),
                )
            };
            drop(events);
            match produced {
                Ok(()) => {
                    if let Some(sample) = sample {
                        units.push(sample_bytes(&sample)?);
                    }
                }
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(()),
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                    // The encoder changed its output type: take the one it offers.
                    // SAFETY: plain calls on the live encoder.
                    unsafe {
                        let offered = self.transform.GetOutputAvailableType(0, 0)?;
                        self.transform.SetOutputType(0, &offered, 0)?;
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for H264Encoder {
    fn drop(&mut self) {
        // SAFETY: plain calls on the live encoder, once.
        unsafe {
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_OF_STREAM, 0);
            let _ = self
                .transform
                .ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
        }
    }
}

/// The first synchronous (software) H.264 encoder that takes NV12.
fn find_encoder() -> io::Result<IMFTransform> {
    let input = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_NV12,
    };
    let output = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: MFVideoFormat_H264,
    };
    let mut found: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    // SAFETY: MFTEnumEx hands back an array of `count` activation objects it allocated;
    // each is taken out (and released when dropped) and the array freed with CoTaskMemFree.
    unsafe {
        MFTEnumEx(
            MFT_CATEGORY_VIDEO_ENCODER,
            MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_SORTANDFILTER,
            Some(&raw const input),
            Some(&raw const output),
            &raw mut found,
            &raw mut count,
        )?;
        let mut activates: Vec<IMFActivate> = Vec::new();
        if !found.is_null() {
            for i in 0..count as usize {
                if let Some(activate) = std::ptr::read(found.add(i)) {
                    activates.push(activate);
                }
            }
            CoTaskMemFree(Some(found.cast_const().cast()));
        }
        let first = activates
            .first()
            .ok_or_else(|| io::Error::other("Windows has no H.264 encoder for NV12 frames"))?;
        Ok(first.ActivateObject::<IMFTransform>()?)
    }
}

/// Frame size, frame rate, square pixels and progressive frames on a video type.
///
/// # Safety
/// `media_type` is a live media type.
unsafe fn set_picture(
    media_type: &IMFMediaType,
    width: u32,
    height: u32,
    fps: u32,
) -> io::Result<()> {
    // SAFETY: as the function's contract says.
    unsafe {
        media_type.SetUINT64(&MF_MT_FRAME_SIZE, pack(width, height))?;
        media_type.SetUINT64(&MF_MT_FRAME_RATE, pack(fps, 1))?;
        media_type.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, pack(1, 1))?;
        media_type.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
    }
    Ok(())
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

/// An empty sample with one buffer of `size` bytes, for the encoder to fill.
fn empty_sample(size: u32) -> io::Result<IMFSample> {
    // SAFETY: plain creation calls; the sample keeps the buffer.
    unsafe {
        let buffer = MFCreateMemoryBuffer(size)?;
        let sample = MFCreateSample()?;
        sample.AddBuffer(&buffer)?;
        Ok(sample)
    }
}

/// The bytes `sample` holds, as one block.
fn sample_bytes(sample: &IMFSample) -> io::Result<Vec<u8>> {
    // SAFETY: the buffer is locked while its bytes are copied, then unlocked.
    unsafe {
        let buffer = sample.ConvertToContiguousBuffer()?;
        let mut data = std::ptr::null_mut();
        let mut length = 0u32;
        buffer.Lock(&raw mut data, None, Some(&raw mut length))?;
        let bytes = std::slice::from_raw_parts(data, length as usize).to_vec();
        buffer.Unlock()?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The NAL unit types in an Annex B access unit (after 3- or 4-byte start codes).
    fn nal_kinds(au: &[u8]) -> Vec<u8> {
        let mut kinds = Vec::new();
        let mut at = 0;
        while at + 3 < au.len() {
            if au[at] == 0 && au[at + 1] == 0 && au[at + 2] == 1 {
                kinds.push(au[at + 3] & 0x1F);
                at += 3;
            }
            at += 1;
        }
        kinds
    }

    /// A synthetic NV12 frame: a gradient that moves with `n`, so frames differ.
    fn frame(width: u32, height: u32, n: u32) -> Vec<u8> {
        let (w, h) = (width as usize, height as usize);
        let mut nv12 = vec![128u8; w * h * 3 / 2];
        for y in 0..h {
            for x in 0..w {
                nv12[y * w + x] = ((x + y + n as usize * 8) % 220 + 16) as u8;
            }
        }
        nv12
    }

    #[test]
    fn the_link_encoder_makes_annex_b_access_units() {
        if !crate::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let (width, height, fps) = (640, 360, 30);
        let mut encoder = H264Encoder::new(width, height, fps, 2_000_000).unwrap();
        let mut units = Vec::new();
        for n in 0..30u32 {
            let at = i64::from(n) * 10_000_000 / i64::from(fps);
            units.extend(
                encoder
                    .encode(&frame(width, height, n), at, n == 0)
                    .unwrap(),
            );
        }
        // Low latency: a frame in, its access unit out, not a queue of them later.
        assert!(
            units.len() >= 28,
            "{} access units for 30 frames",
            units.len()
        );
        let first = &units[0];
        assert!(first.starts_with(&[0, 0, 0, 1]) || first.starts_with(&[0, 0, 1]));
        let kinds = nal_kinds(first);
        for wanted in [7, 8, 5] {
            assert!(kinds.contains(&wanted), "first unit's NAL types: {kinds:?}");
        }
        assert!(
            units[1..].iter().all(|au| !nal_kinds(au).contains(&5)),
            "no key frame until asked for one"
        );
        // A key frame on demand (a viewer that needs one), and a new bitrate mid-stream.
        encoder.set_bitrate(1_000_000).unwrap();
        let mut asked = Vec::new();
        for n in 30..33u32 {
            let at = i64::from(n) * 10_000_000 / i64::from(fps);
            asked.extend(
                encoder
                    .encode(&frame(width, height, n), at, n == 30)
                    .unwrap(),
            );
        }
        assert!(
            asked.iter().any(|au| nal_kinds(au).contains(&5)),
            "a key frame came when asked"
        );
        // A frame of the wrong size is refused, not encoded.
        assert!(encoder.encode(&[0; 10], 0, false).is_err());
    }
}

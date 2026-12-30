//! Sound for recordings (DESIGN Part II, Capture studio): what the PC plays (WASAPI
//! loopback) and, as a second track when asked, the microphone, as 16-bit PCM. Never
//! started by a test: it would record what the PC plays or hears.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX,
    WAVEFORMATEXTENSIBLE, eCapture, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::WAVE_FORMAT_EXTENSIBLE;
use windows::Win32::Media::Multimedia::{KSDATAFORMAT_SUBTYPE_IEEE_FLOAT, WAVE_FORMAT_IEEE_FLOAT};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize,
};

use crate::media::AudioFormat;

/// Whose sound is recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundSource {
    /// What the PC plays (loopback of the default output).
    System,
    /// The default microphone.
    Microphone,
}

/// A sound being captured, on a thread of its own, until dropped.
pub struct SoundCapture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    /// The PCM it delivers: the device's own rate and channels, 16 bits a sample.
    pub format: AudioFormat,
}

/// How the device's mix format stores a sample.
#[derive(Debug, Clone, Copy)]
enum Sample {
    Float32,
    Int16,
    Int32,
}

impl SoundCapture {
    /// Starts capturing `source`; `on_samples` gets interleaved 16-bit samples as they come.
    pub fn start(
        source: SoundSource,
        on_samples: impl FnMut(&[i16]) + Send + 'static,
    ) -> io::Result<SoundCapture> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        let (ready, hear_ready) = mpsc::channel::<io::Result<AudioFormat>>();
        let thread = thread::Builder::new()
            .name("sound".into())
            .spawn(move || run_capture(source, &stopping, on_samples, &ready))?;
        match hear_ready.recv() {
            Ok(Ok(format)) => Ok(SoundCapture {
                stop,
                thread: Some(thread),
                format,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err(io::Error::other("the sound thread ended")),
        }
    }
}

impl Drop for SoundCapture {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The sound thread: sets the device up, says its format, then delivers until stopped.
fn run_capture(
    source: SoundSource,
    stop: &AtomicBool,
    mut on_samples: impl FnMut(&[i16]),
    ready: &mpsc::Sender<io::Result<AudioFormat>>,
) {
    // SAFETY: paired with CoUninitialize below, on this thread.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let started = (|| -> io::Result<(IAudioClient, IAudioCaptureClient, AudioFormat, Sample)> {
        // SAFETY (whole block): standard WASAPI calls on objects made here; the mix
        // format Windows allocates is read, then freed with CoTaskMemFree.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let flow = match source {
                SoundSource::System => eRender,
                SoundSource::Microphone => eCapture,
            };
            let device = devices.GetDefaultAudioEndpoint(flow, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let mix = client.GetMixFormat()?;
            let format = AudioFormat {
                sample_rate: (*mix).nSamplesPerSec,
                channels: u32::from((*mix).nChannels),
            };
            let sample = sample_kind(mix);
            let flags = match source {
                SoundSource::System => AUDCLNT_STREAMFLAGS_LOOPBACK,
                SoundSource::Microphone => 0,
            };
            // 100 ms of buffer, in 100-nanosecond units.
            let initialized =
                client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, mix, None);
            CoTaskMemFree(Some(mix.cast_const().cast()));
            initialized?;
            let sample = sample.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::Unsupported,
                    "This sound device's format can't be recorded.",
                )
            })?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok((client, capture, format, sample))
        }
    })();
    match started {
        Err(e) => {
            let _ = ready.send(Err(e));
        }
        Ok((client, capture, format, sample)) => {
            let _ = ready.send(Ok(format));
            let mut chunk: Vec<i16> = Vec::new();
            while !stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
                // SAFETY: each buffer is read between GetBuffer and ReleaseBuffer, within
                // the frames and channels Windows says it holds.
                unsafe {
                    while capture.GetNextPacketSize().unwrap_or(0) > 0 {
                        let mut data = std::ptr::null_mut();
                        let mut frames = 0u32;
                        let mut flags = 0u32;
                        if capture
                            .GetBuffer(&raw mut data, &raw mut frames, &raw mut flags, None, None)
                            .is_err()
                        {
                            break;
                        }
                        let count = frames as usize * format.channels as usize;
                        chunk.clear();
                        if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                            chunk.resize(count, 0);
                        } else {
                            match sample {
                                Sample::Float32 => {
                                    let values =
                                        std::slice::from_raw_parts(data.cast::<f32>(), count);
                                    chunk.extend(
                                        values
                                            .iter()
                                            .map(|v| (v.clamp(-1.0, 1.0) * 32_767.0) as i16),
                                    );
                                }
                                Sample::Int16 => {
                                    chunk.extend_from_slice(std::slice::from_raw_parts(
                                        data.cast::<i16>(),
                                        count,
                                    ));
                                }
                                Sample::Int32 => {
                                    let values =
                                        std::slice::from_raw_parts(data.cast::<i32>(), count);
                                    chunk.extend(values.iter().map(|v| (v >> 16) as i16));
                                }
                            }
                        }
                        let _ = capture.ReleaseBuffer(frames);
                        on_samples(&chunk);
                    }
                }
            }
            // SAFETY: a plain call on the started client.
            unsafe {
                let _ = client.Stop();
            }
        }
    }
    if com.is_ok() {
        // SAFETY: pairs with the successful CoInitializeEx above.
        unsafe { CoUninitialize() };
    }
}

/// How `mix` stores a sample, when it's one Files converts.
///
/// # Safety
/// `mix` points at a WAVEFORMATEX (or WAVEFORMATEXTENSIBLE, as its tag says).
unsafe fn sample_kind(mix: *const WAVEFORMATEX) -> Option<Sample> {
    // SAFETY: as the function's contract says.
    unsafe {
        let tag = u32::from((*mix).wFormatTag);
        let bits = (*mix).wBitsPerSample;
        let is_float = if tag == WAVE_FORMAT_EXTENSIBLE {
            // The struct is packed: its GUID is read unaligned.
            let extensible = mix.cast::<WAVEFORMATEXTENSIBLE>();
            std::ptr::read_unaligned(&raw const (*extensible).SubFormat)
                == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT
        } else {
            tag == WAVE_FORMAT_IEEE_FLOAT
        };
        match (is_float, bits) {
            (true, 32) => Some(Sample::Float32),
            (false, 16) => Some(Sample::Int16),
            (false, 32) => Some(Sample::Int32),
            _ => None,
        }
    }
}

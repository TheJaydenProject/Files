//! Sound for recordings (DESIGN Part II, Capture studio): what the PC plays (WASAPI
//! loopback) and, as a second track when asked, the microphone, as 16-bit PCM. Never
//! started by a test: it would record what the PC plays or hears.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
    AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, IAudioCaptureClient,
    IAudioClient, IMMDeviceEnumerator, MMDeviceEnumerator, WAVE_FORMAT_PCM, WAVEFORMATEX, eCapture,
    eConsole, eRender,
};
use windows::Win32::System::Com::{
    CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};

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
    /// The PCM it delivers: always RECORDED.
    pub format: AudioFormat,
}

/// The PCM every recording's sound is taken in: 48 kHz stereo, 16 bits a sample, which
/// Windows' AAC encoder always takes. Windows' audio engine converts any device to it
/// (AUTOCONVERTPCM), so a 16 kHz headset, a 192 kHz DAC or a 7.1 headset records (A-6).
pub const RECORDED: AudioFormat = AudioFormat {
    sample_rate: 48_000,
    channels: 2,
};

/// RECORDED, as the format the audio client is asked for.
fn recorded_wave() -> WAVEFORMATEX {
    let channels = RECORDED.channels as u16;
    let block = channels * 2;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: channels,
        nSamplesPerSec: RECORDED.sample_rate,
        nAvgBytesPerSec: RECORDED.sample_rate * u32::from(block),
        nBlockAlign: block,
        wBitsPerSample: 16,
        cbSize: 0,
    }
}

/// The audio client's stream flags for `source`: loopback for the PC's sound, and the
/// audio engine's own conversion to RECORDED for both.
fn stream_flags(source: SoundSource) -> u32 {
    let convert = AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
    match source {
        SoundSource::System => AUDCLNT_STREAMFLAGS_LOOPBACK | convert,
        SoundSource::Microphone => convert,
    }
}

impl SoundCapture {
    /// Starts capturing `source`; `on_samples` gets interleaved 16-bit samples as they
    /// come, with when the first of them was heard (100 ns units on the clock
    /// `qpc_now_100ns` reads). The capture ends by itself when the device goes away or
    /// changes: `on_samples` is then dropped.
    pub fn start(
        source: SoundSource,
        on_samples: impl FnMut(&[i16], i64) + Send + 'static,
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

/// The sound thread: sets the device up, says its format, then delivers until stopped,
/// or until the device goes away or changes (an error from the client), which ends it.
fn run_capture(
    source: SoundSource,
    stop: &AtomicBool,
    mut on_samples: impl FnMut(&[i16], i64),
    ready: &mpsc::Sender<io::Result<AudioFormat>>,
) {
    // SAFETY: paired with CoUninitialize below, on this thread.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let started = (|| -> io::Result<(IAudioClient, IAudioCaptureClient)> {
        // SAFETY (whole block): standard WASAPI calls on objects made here; the format
        // asked for is a local that outlives Initialize.
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let flow = match source {
                SoundSource::System => eRender,
                SoundSource::Microphone => eCapture,
            };
            let device = devices.GetDefaultAudioEndpoint(flow, eConsole)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            let wave = recorded_wave();
            // 100 ms of buffer, in 100-nanosecond units.
            client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                stream_flags(source),
                1_000_000,
                0,
                &raw const wave,
                None,
            )?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok((client, capture))
        }
    })();
    match started {
        Err(e) => {
            let _ = ready.send(Err(e));
        }
        Ok((client, capture)) => {
            let _ = ready.send(Ok(RECORDED));
            let channels = RECORDED.channels as usize;
            let mut chunk: Vec<i16> = Vec::new();
            let mut gone = false;
            while !gone && !stop.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(10));
                // SAFETY: each buffer is read between GetBuffer and ReleaseBuffer, within
                // the frames Windows says it holds, as RECORDED's 16-bit samples.
                unsafe {
                    loop {
                        match capture.GetNextPacketSize() {
                            Ok(0) => break,
                            Ok(_) => {}
                            Err(_) => {
                                gone = true;
                                break;
                            }
                        }
                        let mut data = std::ptr::null_mut();
                        let mut frames = 0u32;
                        let mut flags = 0u32;
                        let mut heard_at = 0u64;
                        if capture
                            .GetBuffer(
                                &raw mut data,
                                &raw mut frames,
                                &raw mut flags,
                                None,
                                Some(&raw mut heard_at),
                            )
                            .is_err()
                        {
                            gone = true;
                            break;
                        }
                        let count = frames as usize * channels;
                        chunk.clear();
                        if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                            chunk.resize(count, 0);
                        } else {
                            chunk.extend_from_slice(std::slice::from_raw_parts(
                                data.cast::<i16>(),
                                count,
                            ));
                        }
                        let _ = capture.ReleaseBuffer(frames);
                        on_samples(&chunk, i64::try_from(heard_at).unwrap_or(i64::MAX));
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

/// Now on the clock WASAPI stamps captured sound with (QueryPerformanceCounter), in 100 ns
/// units: a recording reads it at its first frame, to place its sound against it.
pub fn qpc_now_100ns() -> i64 {
    let (mut counter, mut frequency) = (0i64, 0i64);
    // SAFETY: plain queries filling locals.
    unsafe {
        let _ = QueryPerformanceCounter(&raw mut counter);
        let _ = QueryPerformanceFrequency(&raw mut frequency);
    }
    if frequency <= 0 {
        return 0;
    }
    i64::try_from(i128::from(counter) * 10_000_000 / i128::from(frequency)).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sound_is_asked_for_at_48_khz_stereo_whatever_the_device_uses() {
        // Windows' audio engine converts any device to what the AAC encoder takes, so a
        // 16 kHz headset, a 192 kHz DAC or a 7.1 headset records (A-6). Only the request
        // is checked: no sound is captured by a test (privacy rule 1).
        let wave = recorded_wave();
        assert_eq!(u32::from(wave.wFormatTag), WAVE_FORMAT_PCM);
        let (channels, rate, bits) = (wave.nChannels, wave.nSamplesPerSec, wave.wBitsPerSample);
        assert_eq!((channels, rate, bits), (2, 48_000, 16));
        let (align, bytes) = (wave.nBlockAlign, wave.nAvgBytesPerSec);
        assert_eq!((align, bytes), (4, 192_000));
        assert_eq!(
            RECORDED,
            AudioFormat {
                sample_rate: 48_000,
                channels: 2
            }
        );
        assert_ne!(
            stream_flags(SoundSource::System) & AUDCLNT_STREAMFLAGS_LOOPBACK,
            0
        );
        assert_eq!(
            stream_flags(SoundSource::Microphone) & AUDCLNT_STREAMFLAGS_LOOPBACK,
            0
        );
        for source in [SoundSource::System, SoundSource::Microphone] {
            let flags = stream_flags(source);
            assert_ne!(flags & AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, 0);
            assert_ne!(flags & AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 0);
        }
    }
}

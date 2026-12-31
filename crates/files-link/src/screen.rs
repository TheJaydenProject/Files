//! This PC's desktop for a real session (DESIGN 12): the primary monitor captured with
//! Windows.Graphics.Capture through Slice 9's ScreenFeed and FrameComposer (frames stay on
//! the GPU until scaled to fit 1080p), read back, turned into NV12 and encoded; input
//! through SendInput; the clipboard through files-win. Only a real host session uses it:
//! no test captures the owner's screens or drives this PC.

use std::io;
use std::time::Instant;

use files_win::{ClipFormat, FeedSource, FrameComposer, Gpu, H264Encoder, ScreenFeed};

use crate::codec::Screen;
use crate::host::{EncodedUnit, HostDesk, ScreenSource};
use crate::input::{InputSink, WindowsInput};
use crate::video::{ParameterSets, START_BPS, bgra_to_nv12, nal_kinds, stream_size};

/// Frames a second the stream aims at (DESIGN 12: 1080p30).
const FPS: u32 = 30;
const IDR: u8 = 5;

/// The real desktop: the primary monitor, SendInput and the clipboard.
pub struct WindowsDesk;

impl HostDesk for WindowsDesk {
    fn open(&self) -> io::Result<(Box<dyn ScreenSource>, Box<dyn InputSink>)> {
        let monitors = files_win::monitors()?;
        let primary = monitors
            .iter()
            .find(|m| m.primary)
            .or_else(|| monitors.first())
            .cloned()
            .ok_or_else(|| io::Error::other("Windows lists no monitor"))?;
        let rect = primary.rect;
        let size = (
            u32::try_from(rect.width()).unwrap_or(0),
            u32::try_from(rect.height()).unwrap_or(0),
        );
        let source = FeedSource::Region {
            monitors: vec![(primary.handle, rect)],
            region: rect,
        };
        let screen = WindowsScreen::start(source, size)?;
        let input = WindowsInput::new(rect, files_win::virtual_desktop());
        Ok((Box::new(screen), Box::new(input)))
    }

    fn set_clipboard(&self, text: &str) -> io::Result<()> {
        let units: Vec<u8> = text
            .encode_utf16()
            .chain(std::iter::once(0))
            .flat_map(u16::to_le_bytes)
            .collect();
        files_win::clipboard_set(&[(ClipFormat::Text, units)])
    }
}

/// A captured screen (or window), streamed as H.264.
pub struct WindowsScreen {
    gpu: Gpu,
    feed: ScreenFeed,
    composer: FrameComposer,
    encoder: H264Encoder,
    sets: ParameterSets,
    streamed: (u32, u32),
    started: Instant,
    encoded: u64,
}

impl WindowsScreen {
    /// Captures `source`, `size` physical pixels, for streaming at its fitted size.
    pub fn start(source: FeedSource, size: (u32, u32)) -> io::Result<WindowsScreen> {
        let gpu = Gpu::new()?;
        let feed = ScreenFeed::start(&gpu, source, true)?;
        let streamed = stream_size(size.0, size.1);
        let composer = FrameComposer::new(&gpu, size, streamed)?;
        let encoder = H264Encoder::new(streamed.0, streamed.1, FPS, START_BPS)?;
        Ok(WindowsScreen {
            gpu,
            feed,
            composer,
            encoder,
            sets: ParameterSets::default(),
            streamed,
            started: Instant::now(),
            encoded: 0,
        })
    }
}

impl ScreenSource for WindowsScreen {
    fn screen(&self) -> Screen {
        Screen {
            width: self.streamed.0,
            height: self.streamed.1,
        }
    }

    fn next_unit(&mut self, keyframe: bool) -> io::Result<Option<EncodedUnit>> {
        let changed = self.feed.take_new(&self.gpu)?;
        if self.feed.has_ended() {
            return Err(io::Error::other("the screen changed size or went away"));
        }
        let first = self.encoded == 0;
        if !changed && !keyframe && !first {
            return Ok(None);
        }
        // None until the first frame has come.
        let Some(texture) = self.feed.frame(&self.gpu, &mut self.composer)? else {
            return Ok(None);
        };
        let began = Instant::now();
        let picture = self.gpu.download(&texture)?;
        let nv12 = bgra_to_nv12(picture.width, picture.height, &picture.pixels);
        let elapsed = self.started.elapsed();
        let at_100ns = i64::try_from(elapsed.as_nanos() / 100).unwrap_or(i64::MAX);
        let au = self
            .encoder
            .encode(&nv12, at_100ns, keyframe || first)?
            .concat();
        if au.is_empty() {
            return Ok(None);
        }
        self.encoded += 1;
        let is_key = nal_kinds(&au).contains(&IDR);
        Ok(Some(EncodedUnit {
            au: self.sets.complete(au),
            keyframe: is_key,
            ts_us: u64::try_from(elapsed.as_micros()).unwrap_or(u64::MAX),
            encode_ms: began.elapsed().as_secs_f32() * 1000.0,
        }))
    }

    fn set_bitrate(&mut self, bps: u32) {
        let _ = self.encoder.set_bitrate(bps);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    // Ignored: it shows a window of its own on the second monitor (never the primary) and
    // streams that window alone, through the capture, scaling, NV12 and encoder a real
    // session uses. Run with the in-app lock held:
    // `cargo test -p files-link screen -- --ignored`.
    #[test]
    #[ignore]
    fn a_window_this_test_made_streams_as_h264() {
        if !files_win::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let Some(window) = files_win::TestWindow::on_second_monitor([40, 160, 224]) else {
            eprintln!("skipped: the test needs a second monitor");
            return;
        };
        let bounds = files_win::window_bounds(window.hwnd()).unwrap();
        let size = (bounds.width() as u32, bounds.height() as u32);
        let mut screen = WindowsScreen::start(FeedSource::Window(window.hwnd()), size).unwrap();
        assert_eq!(
            (screen.screen().width, screen.screen().height),
            stream_size(size.0, size.1)
        );
        let mut units = Vec::new();
        for n in 0..120 {
            window.pump(Duration::from_millis(16));
            if let Some(unit) = screen.next_unit(n % 30 == 0).unwrap() {
                units.push(unit);
            }
            if units.len() >= 3 {
                break;
            }
        }
        assert!(!units.is_empty(), "no access unit came");
        assert!(units[0].keyframe, "the first is a key frame");
        let kinds = nal_kinds(&units[0].au);
        assert!(
            kinds.contains(&7) && kinds.contains(&8) && kinds.contains(&IDR),
            "{kinds:?}"
        );
    }
}

//! A recording's source as Windows.Graphics.Capture delivers it (DESIGN §12: frames stay
//! on the GPU): one session per monitor a region touches, or one following a window.
//! Each tick takes in what arrived; the newest frame of each source is kept, copied off
//! the capture pool, so a tick with nothing new repeats the last picture.

use std::ffi::c_void;
use std::io;

use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{D3D11_BOX, ID3D11Texture2D};
use windows::Win32::Graphics::Gdi::HMONITOR;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::IsWindow;
use windows::core::{Interface, factory};

use crate::compose::FrameComposer;
use crate::media::{Gpu, GpuTexture};
use crate::window::Rect;

/// What a recording takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeedSource {
    /// A region of the virtual desktop, from each monitor it touches (handle and place).
    Region {
        monitors: Vec<(isize, Rect)>,
        region: Rect,
    },
    /// A window, followed wherever it goes, until it closes.
    Window(isize),
}

/// How often (in ticks) the monitors are looked at, so one unplugged ends the recording.
const MONITOR_CHECK_EVERY: u32 = 30;

/// One Windows.Graphics.Capture session and the newest frame it gave.
struct Session {
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    device: IDirect3DDevice,
    /// The pool's buffers are this big; a window that grew needs bigger ones.
    pool_size: SizeInt32,
    /// The monitor's handle and place, for a region; None for a window.
    monitor: Option<(isize, Rect)>,
    latest: Option<GpuTexture>,
}

/// The live capture of a recording's source.
pub struct ScreenFeed {
    sessions: Vec<Session>,
    region: Option<Rect>,
    window: Option<isize>,
    ended: bool,
    ticks: u32,
}

impl ScreenFeed {
    /// Starts capturing `source` on `gpu`'s device; the pointer is drawn when `cursor`.
    pub fn start(gpu: &Gpu, source: FeedSource, cursor: bool) -> io::Result<ScreenFeed> {
        let device = gpu.d3d.winrt_device()?;
        let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
        let mut sessions = Vec::new();
        let (region, window) = match source {
            FeedSource::Region { monitors, region } => {
                for (handle, place) in monitors {
                    // SAFETY: a capture item for a monitor handle; a stale one fails.
                    let item: GraphicsCaptureItem =
                        unsafe { interop.CreateForMonitor(HMONITOR(handle as *mut c_void)) }?;
                    sessions.push(open(&device, &item, cursor, Some((handle, place)))?);
                }
                (Some(region), None)
            }
            FeedSource::Window(hwnd) => {
                // SAFETY: a capture item for a window handle; a closed window fails.
                let item: GraphicsCaptureItem =
                    unsafe { interop.CreateForWindow(HWND(hwnd as *mut c_void)) }?;
                sessions.push(open(&device, &item, cursor, None)?);
                (None, Some(hwnd))
            }
        };
        Ok(ScreenFeed {
            sessions,
            region,
            window,
            ended: false,
            ticks: 0,
        })
    }

    /// Takes in the frames that arrived: true when anything new did.
    pub fn take_new(&mut self, gpu: &Gpu) -> io::Result<bool> {
        self.ticks = self.ticks.wrapping_add(1);
        if let Some(hwnd) = self.window {
            // SAFETY: a plain query; any handle value is safe to ask about.
            if !unsafe { IsWindow(Some(HWND(hwnd as *mut c_void))) }.as_bool() {
                self.ended = true;
                return Ok(false);
            }
        }
        if self.ticks.is_multiple_of(MONITOR_CHECK_EVERY) && self.region.is_some() {
            let now = crate::capture::monitors().unwrap_or_default();
            let moved = self.sessions.iter().any(|s| {
                s.monitor.is_some_and(|(handle, place)| {
                    !now.iter().any(|m| m.handle == handle && m.rect == place)
                })
            });
            if moved {
                self.ended = true;
                return Ok(false);
            }
        }
        let mut any = false;
        for session in &mut self.sessions {
            let mut newest = None;
            // The newest only: older frames waiting are let go.
            while let Ok(frame) = session.pool.TryGetNextFrame() {
                if let Some(older) = newest.replace(frame) {
                    let _ = older.Close();
                }
            }
            let Some(frame) = newest else {
                continue;
            };
            let content = frame.ContentSize()?;
            if let Some((_, place)) = session.monitor
                && (content.Width, content.Height) != (place.width(), place.height())
            {
                // The monitor changed resolution: the file ends playable here.
                self.ended = true;
                let _ = frame.Close();
                return Ok(false);
            }
            let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
            // SAFETY: the frame's surface is a texture of the gpu's device, alive while
            // `frame` is.
            let texture: ID3D11Texture2D = unsafe { access.GetInterface() }?;
            let (width, height) = (content.Width.max(1) as u32, content.Height.max(1) as u32);
            let fits = session
                .latest
                .as_ref()
                .is_some_and(|t| (t.width, t.height) == (width, height));
            if !fits {
                session.latest = Some(GpuTexture {
                    texture: gpu.texture(width, height, None)?,
                    width,
                    height,
                });
            }
            if let Some(latest) = &session.latest {
                let part = D3D11_BOX {
                    left: 0,
                    top: 0,
                    front: 0,
                    right: width,
                    bottom: height,
                    back: 1,
                };
                // SAFETY: two textures of one device and format; the box is the frame's
                // content, inside both.
                unsafe {
                    gpu.d3d.context.CopySubresourceRegion(
                        &latest.texture,
                        0,
                        0,
                        0,
                        0,
                        &texture,
                        0,
                        Some(&raw const part),
                    );
                }
            }
            let _ = frame.Close();
            // A window that grew past the pool's buffers gets bigger ones.
            if content.Width > session.pool_size.Width || content.Height > session.pool_size.Height
            {
                session.pool.Recreate(
                    &session.device,
                    DirectXPixelFormat::B8G8R8A8UIntNormalized,
                    2,
                    content,
                )?;
                session.pool_size = content;
            }
            any = true;
        }
        Ok(any)
    }

    /// The followed window closed, or a monitor changed size or went away: the
    /// recording ends here.
    pub fn has_ended(&self) -> bool {
        self.ended
    }

    /// The picture now, put together by `composer` into a new frame; None until the
    /// first frame has come from every source.
    pub fn frame(&self, gpu: &Gpu, composer: &mut FrameComposer) -> io::Result<Option<GpuTexture>> {
        if self.sessions.iter().any(|s| s.latest.is_none()) {
            return Ok(None);
        }
        let Some(region) = self.region else {
            let Some(latest) = self.sessions.first().and_then(|s| s.latest.as_ref()) else {
                return Ok(None);
            };
            let whole = Rect {
                left: 0,
                top: 0,
                right: latest.width as i32,
                bottom: latest.height as i32,
            };
            return composer.fit(gpu, latest, whole).map(Some);
        };
        for session in &self.sessions {
            let (Some((_, place)), Some(latest)) = (session.monitor, session.latest.as_ref())
            else {
                continue;
            };
            let left = region.left.max(place.left);
            let top = region.top.max(place.top);
            let right = region.right.min(place.right);
            let bottom = region.bottom.min(place.bottom);
            if right <= left || bottom <= top {
                continue;
            }
            let part = Rect {
                left: left - place.left,
                top: top - place.top,
                right: right - place.left,
                bottom: bottom - place.top,
            };
            let at = ((left - region.left) as u32, (top - region.top) as u32);
            composer.place(gpu, latest, part, at);
        }
        composer.frame(gpu).map(Some)
    }
}

impl Drop for ScreenFeed {
    fn drop(&mut self) {
        for session in &self.sessions {
            let _ = session.session.Close();
            let _ = session.pool.Close();
        }
    }
}

/// A started capture session for `item`.
fn open(
    device: &IDirect3DDevice,
    item: &GraphicsCaptureItem,
    cursor: bool,
    monitor: Option<(isize, Rect)>,
) -> io::Result<Session> {
    let size = item.Size()?;
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
        device,
        DirectXPixelFormat::B8G8R8A8UIntNormalized,
        2,
        size,
    )?;
    let session = pool.CreateCaptureSession(item)?;
    let _ = session.SetIsCursorCaptureEnabled(cursor);
    let _ = session.SetIsBorderRequired(false);
    session.StartCapture()?;
    Ok(Session {
        pool,
        session,
        device: device.clone(),
        pool_size: size,
        monitor,
        latest: None,
    })
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
    use windows::Win32::Graphics::Gdi::{CreateSolidBrush, DeleteObject, HBRUSH, HGDIOBJ};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE,
        PeekMessageW, RegisterClassExW, SW_SHOWNOACTIVATE, ShowWindow, TranslateMessage,
        WNDCLASSEXW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
    };
    use windows::core::w;

    use super::*;
    use crate::media::{Mp4Sink, VideoFormat, can_encode_h264, media_info};

    unsafe extern "system" fn plain_procedure(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // SAFETY: Windows' own handling for a window that does nothing of its own.
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    /// Runs this thread's messages for `how_long`.
    fn pump(how_long: Duration) {
        let until = Instant::now() + how_long;
        while Instant::now() < until {
            let mut message = MSG::default();
            // SAFETY: this thread's own message queue.
            unsafe {
                while PeekMessageW(&raw mut message, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&raw const message);
                    DispatchMessageW(&raw const message);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    // Ignored: it shows a window of its own on the second monitor (never the primary),
    // records that window alone for about a second, then closes it mid-recording: the
    // recording ends and keeps what came before (plan: followed_window_closing_ends_recording).
    // Run on a PC with two monitors: `cargo test -p files-win feed -- --ignored`.
    #[test]
    #[ignore]
    fn followed_window_closing_ends_recording() {
        if !can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let Some(second) = crate::monitors().unwrap().into_iter().find(|m| !m.primary) else {
            eprintln!("skipped: the test needs a second monitor");
            return;
        };
        // SAFETY (whole block): a window class and window of this thread's own, filled with
        // a brush that lives until the window goes.
        let (hwnd, brush) = unsafe {
            let brush: HBRUSH = CreateSolidBrush(COLORREF(0x0040_A0E0));
            let instance = GetModuleHandleW(None).unwrap();
            let class = WNDCLASSEXW {
                cbSize: size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(plain_procedure),
                hInstance: instance.into(),
                hbrBackground: brush,
                lpszClassName: w!("FilesRecordTest"),
                ..Default::default()
            };
            RegisterClassExW(&raw const class);
            let hwnd = CreateWindowExW(
                WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                w!("FilesRecordTest"),
                w!("Files record test"),
                WS_POPUP,
                second.rect.left + 120,
                second.rect.top + 120,
                320,
                240,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .unwrap();
            let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
            (hwnd, brush)
        };
        pump(Duration::from_millis(300));
        let gpu = Gpu::new().unwrap();
        let mut feed = ScreenFeed::start(&gpu, FeedSource::Window(hwnd.0 as isize), false).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("window.mp4");
        let bounds = crate::window_bounds(hwnd.0 as isize).unwrap();
        let (width, height) = ((bounds.width() as u32) & !1, (bounds.height() as u32) & !1);
        let video = VideoFormat {
            width,
            height,
            fps: 30,
            bitrate: 2_000_000,
        };
        let mut composer = FrameComposer::new(&gpu, (width, height), (width, height)).unwrap();
        let mut sink = Mp4Sink::create(&path, video, &[], Some(&gpu)).unwrap();
        let mut written = 0i64;
        let started = Instant::now();
        let mut closed_at = None;
        while !feed.has_ended() && started.elapsed() < Duration::from_secs(5) {
            pump(Duration::from_millis(33));
            feed.take_new(&gpu).unwrap();
            if let Some(frame) = feed.frame(&gpu, &mut composer).unwrap() {
                sink.push_texture(&frame, written * 333_333).unwrap();
                written += 1;
            }
            if written == 30 && closed_at.is_none() {
                // SAFETY: the window made above, gone once here.
                unsafe {
                    let _ = DestroyWindow(hwnd);
                }
                closed_at = Some(written);
            }
        }
        sink.finish().unwrap();
        // SAFETY: the brush made above; its window is gone.
        unsafe {
            let _ = DeleteObject(HGDIOBJ(brush.0));
        }
        assert!(feed.has_ended(), "the window closing ends the recording");
        assert!(
            written <= 32,
            "it stopped soon after the close: {written} frames"
        );
        let info = media_info(&path).unwrap();
        assert_eq!((info.width, info.height), (width, height));
        assert_eq!(
            i64::from(info.frames),
            written,
            "every frame before the close is kept"
        );
    }
}

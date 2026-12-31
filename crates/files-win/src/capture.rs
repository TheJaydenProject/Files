//! Screen capture for the capture helper (DESIGN FR-16, §12): the monitors with their
//! exact refresh rates, the windows a region can snap to, and single frames of a
//! monitor or a window through Windows.Graphics.Capture.

use std::collections::HashMap;
use std::ffi::c_void;
use std::io;
use std::time::{Duration, Instant};

use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_HEADER,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
    QueryDisplayConfig,
};
use windows::Win32::Foundation::{ERROR_SUCCESS, HMODULE, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplayMonitors, EnumDisplaySettingsW, GetMonitorInfoW,
    HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::LibraryLoader::{GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW};
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetForegroundWindow, GetPhysicalCursorPos, GetSystemMetrics,
    IsIconic, IsWindowVisible, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN,
};
use windows::core::{BOOL, Interface, PCWSTR, factory, w};

use crate::d3d::D3d;
use crate::window::Rect;

/// MONITORINFOF_PRIMARY.
const PRIMARY: u32 = 1;

/// A monitor, in physical pixels of the virtual desktop.
#[derive(Debug, Clone, PartialEq)]
pub struct MonitorInfo {
    /// The HMONITOR.
    pub handle: isize,
    pub rect: Rect,
    /// Its refresh rate now, fractions kept (59.94).
    pub refresh_hz: f64,
    pub primary: bool,
}

/// A captured frame: BGRA pixels, top row first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Every monitor, the primary among them.
pub fn monitors() -> io::Result<Vec<MonitorInfo>> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only pushes onto `handles`, which outlives the call; dwdata
    // carries a pointer to it for the call's length.
    let listed = unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(collect_monitor),
            LPARAM((&raw mut handles) as isize),
        )
    };
    if !listed.as_bool() {
        return Err(io::Error::last_os_error());
    }
    let rates = refresh_rates();
    let mut found = Vec::with_capacity(handles.len());
    for handle in handles {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        // SAFETY: `info` is a MONITORINFOEXW whose cbSize says so, as GetMonitorInfoW
        // takes for the device name.
        let known =
            unsafe { GetMonitorInfoW(handle, (&raw mut info).cast::<MONITORINFO>()) }.as_bool();
        if !known {
            continue;
        }
        let device = wide_text(&info.szDevice);
        let r = info.monitorInfo.rcMonitor;
        found.push(MonitorInfo {
            handle: handle.0 as isize,
            rect: Rect {
                left: r.left,
                top: r.top,
                right: r.right,
                bottom: r.bottom,
            },
            refresh_hz: rates
                .get(&device)
                .copied()
                .or_else(|| current_mode_hz(&info.szDevice))
                .unwrap_or(60.0),
            primary: info.monitorInfo.dwFlags & PRIMARY != 0,
        });
    }
    Ok(found)
}

unsafe extern "system" fn collect_monitor(
    monitor: HMONITOR,
    _hdc: HDC,
    _clip: *mut RECT,
    data: LPARAM,
) -> BOOL {
    // SAFETY: `data` is the pointer `monitors` passed, to a Vec alive for the whole
    // enumeration, which runs on its thread.
    unsafe { (*(data.0 as *mut Vec<HMONITOR>)).push(monitor) };
    BOOL(1)
}

/// The text of a NUL-terminated UTF-16 buffer.
fn wide_text(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|&u| u == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

/// Each active display's exact refresh rate (59.94, not 59), by its GDI device name
/// (`\\.\DISPLAY1`), from Windows' display configuration.
fn refresh_rates() -> HashMap<String, f64> {
    let mut rates = HashMap::new();
    let (mut path_count, mut mode_count) = (0u32, 0u32);
    // SAFETY: the counts are locals; the arrays are sized by them, and QueryDisplayConfig
    // writes at most those many entries back, with the counts it wrote.
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            != ERROR_SUCCESS
        {
            return rates;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        ) != ERROR_SUCCESS
        {
            return rates;
        }
        paths.truncate(path_count as usize);
        for path in &paths {
            let rate = path.targetInfo.refreshRate;
            if rate.Denominator == 0 {
                continue;
            }
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut name.header) == 0 {
                rates.insert(
                    wide_text(&name.viewGdiDeviceName),
                    f64::from(rate.Numerator) / f64::from(rate.Denominator),
                );
            }
        }
    }
    rates
}

/// The display mode's refresh rate in whole hertz, when the display configuration
/// didn't say.
fn current_mode_hz(device: &[u16]) -> Option<f64> {
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: `device` is the NUL-terminated name GetMonitorInfoW gave; `mode` is a local
    // whose dmSize says its size.
    let read =
        unsafe { EnumDisplaySettingsW(PCWSTR(device.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode) };
    (read.as_bool() && mode.dmDisplayFrequency > 1).then(|| f64::from(mode.dmDisplayFrequency))
}

/// One frame of the monitor `handle` (an HMONITOR from `monitors`), with the pointer drawn
/// when `cursor`.
pub fn grab_monitor(handle: isize, cursor: bool) -> io::Result<CapturedFrame> {
    let _apartment = Mta::enter();
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let monitor = HMONITOR(handle as *mut c_void);
    // SAFETY: asks for a capture item of a monitor handle; a stale handle fails.
    let item: GraphicsCaptureItem = unsafe { interop.CreateForMonitor(monitor) }?;
    grab(&item, cursor, hdr_white(monitor))
}

/// What a monitor's HDR is taken as when Windows doesn't say its SDR white: 200 nits,
/// 2.5 in scRGB.
const DEFAULT_SDR_WHITE: f32 = 2.5;

/// `[captures] hdr_tonemap` as the helper was last told (13A fix X32): on, an HDR screen
/// is captured in 16-bit floats and tone-mapped; off, Windows converts it, as in 1.0.
static HDR_TONEMAP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Sets `[captures] hdr_tonemap` for the captures this process takes from now on.
pub fn set_hdr_tonemap(on: bool) {
    HDR_TONEMAP.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// `[captures] hdr_tonemap` as this process takes it now.
pub fn hdr_tonemap() -> bool {
    HDR_TONEMAP.load(std::sync::atomic::Ordering::Relaxed)
}

/// The SDR white of `monitor` in scRGB (1.0 is 80 nits) while it shows HDR (B-36); None
/// for an SDR monitor, which is captured as before, and for every monitor while
/// tone-mapping is off.
fn hdr_white(monitor: HMONITOR) -> Option<f32> {
    let tonemap = HDR_TONEMAP.load(std::sync::atomic::Ordering::Relaxed);
    if !taken_as_hdr(tonemap, || shows_hdr(monitor)) {
        return None;
    }
    let mut info = MONITORINFOEXW::default();
    info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    // SAFETY: `info` is a MONITORINFOEXW whose cbSize says so.
    let known =
        unsafe { GetMonitorInfoW(monitor, (&raw mut info).cast::<MONITORINFO>()) }.as_bool();
    let white = known
        .then(|| sdr_white_levels().get(&wide_text(&info.szDevice)).copied())
        .flatten();
    Some(white.unwrap_or(DEFAULT_SDR_WHITE))
}

/// Whether a screen is captured as HDR: tone-mapping on, and the screen showing HDR, which
/// isn't even asked while it is off.
fn taken_as_hdr(tonemap: bool, shows_hdr: impl FnOnce() -> bool) -> bool {
    tonemap && shows_hdr()
}

/// Whether `monitor` shows HDR now: its DXGI output's colour space is HDR10's (ST 2084,
/// BT.2020).
fn shows_hdr(monitor: HMONITOR) -> bool {
    use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
    // SAFETY: makes a DXGI factory; it and what it lists are released when dropped.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        return false;
    };
    for a in 0.. {
        // SAFETY: lists the adapters until DXGI says there are no more.
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(a) }) else {
            return false;
        };
        for o in 0.. {
            // SAFETY: lists the adapter's outputs until DXGI says there are no more.
            let Ok(output) = (unsafe { adapter.EnumOutputs(o) }) else {
                break;
            };
            let Ok(output6) = output.cast::<IDXGIOutput6>() else {
                continue;
            };
            // SAFETY: describes a live output.
            let Ok(desc) = (unsafe { output6.GetDesc1() }) else {
                continue;
            };
            if desc.Monitor == monitor {
                return desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
            }
        }
    }
    false
}

/// Each active display's SDR white in scRGB (1000 in Windows' units is 80 nits, 1.0), by
/// its GDI device name, from Windows' display configuration.
fn sdr_white_levels() -> HashMap<String, f32> {
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_SDR_WHITE_LEVEL,
    };
    let mut levels = HashMap::new();
    let (mut path_count, mut mode_count) = (0u32, 0u32);
    // SAFETY: as in refresh_rates: locals for the counts, arrays sized by them, and each
    // request packet a local whose header gives its own size.
    unsafe {
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
            != ERROR_SUCCESS
        {
            return levels;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        ) != ERROR_SUCCESS
        {
            return levels;
        }
        paths.truncate(path_count as usize);
        for path in &paths {
            let mut name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                    size: size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                    adapterId: path.targetInfo.adapterId,
                    id: path.targetInfo.id,
                },
                SDRWhiteLevel: 0,
            };
            if DisplayConfigGetDeviceInfo(&mut name.header) == 0
                && DisplayConfigGetDeviceInfo(&mut white.header) == 0
                && white.SDRWhiteLevel > 0
            {
                levels.insert(
                    wide_text(&name.viewGdiDeviceName),
                    white.SDRWhiteLevel as f32 / 1000.0,
                );
            }
        }
    }
    levels
}

/// One frame of the window `hwnd`, as Windows draws it, without its shadow and whatever
/// covers it, with the pointer drawn when `cursor`.
pub fn grab_window(hwnd: isize, cursor: bool) -> io::Result<CapturedFrame> {
    let _apartment = Mta::enter();
    let interop = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
    let window = HWND(hwnd as *mut c_void);
    // SAFETY: asks for a capture item of a window handle; a closed window fails.
    let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(window) }?;
    // SAFETY: names the monitor most of the window is on; any handle gets one.
    let monitor = unsafe {
        windows::Win32::Graphics::Gdi::MonitorFromWindow(
            window,
            windows::Win32::Graphics::Gdi::MONITOR_DEFAULTTONEAREST,
        )
    };
    grab(&item, cursor, hdr_white(monitor))
}

/// Has this process work in physical pixels on every monitor (per-monitor DPI awareness,
/// version 2), as captures and the region picker need; harmless when the process already
/// chose, as files.exe's manifest does.
pub fn use_physical_pixels() {
    // SAFETY: a plain call; it fails without effect once the process has chosen.
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// The window in front now, if any.
pub fn foreground_window() -> Option<isize> {
    // SAFETY: a plain query.
    let hwnd = unsafe { GetForegroundWindow() };
    (!hwnd.is_invalid()).then_some(hwnd.0 as isize)
}

/// Where the window `hwnd` is drawn, without its invisible borders and shadow.
pub fn window_bounds(hwnd: isize) -> Option<Rect> {
    if hwnd == 0 {
        return None;
    }
    let mut r = RECT::default();
    // SAFETY: fills a local RECT; a window that's gone makes it fail.
    unsafe {
        DwmGetWindowAttribute(
            HWND(hwnd as *mut c_void),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            size_of::<RECT>() as u32,
        )
    }
    .ok()?;
    let rect = Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    };
    (rect.width() > 0 && rect.height() > 0).then_some(rect)
}

/// Whether a window of `class` drawn at `rect` is one a region may snap to: not Program
/// Manager or WorkerW (the wallpaper and icons, which span every monitor), nor anything
/// else covering the whole `desktop`, which would offer every monitor for one click.
pub fn snappable(class: &str, rect: Rect, desktop: Rect) -> bool {
    let covers_desktop = rect.left <= desktop.left
        && rect.top <= desktop.top
        && rect.right >= desktop.right
        && rect.bottom >= desktop.bottom;
    !matches!(class, "Progman" | "WorkerW") && !covers_desktop
}

/// The windows on screen, front first, with where each is drawn: the ones a region can
/// snap to. Minimised, hidden and cloaked windows (other virtual desktops, suspended
/// apps) are left out, and so are the desktop's own (`snappable`).
pub fn visible_windows() -> Vec<(isize, Rect)> {
    let mut found: Vec<(isize, Rect, String)> = Vec::new();
    // SAFETY: the callback only pushes onto `found`, which outlives the call; lparam
    // carries a pointer to it for the call's length.
    unsafe {
        let _ = EnumWindows(Some(collect_window), LPARAM((&raw mut found) as isize));
    }
    let desktop = virtual_desktop();
    found
        .into_iter()
        .filter(|(_, rect, class)| snappable(class, *rect, desktop))
        .map(|(hwnd, rect, _)| (hwnd, rect))
        .collect()
}

unsafe extern "system" fn collect_window(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY (whole block): plain queries on a window Windows just named; `data` is the
    // Vec `visible_windows` passed, alive for the whole enumeration; GetClassNameW writes
    // at most the buffer's length.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut cloaked = 0u32;
        let is_cloaked = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
        .is_ok()
            && cloaked != 0;
        if is_cloaked {
            return BOOL(1);
        }
        if let Some(rect) = window_bounds(hwnd.0 as isize) {
            let mut class = [0u16; 64];
            let length = GetClassNameW(hwnd, &mut class);
            let class = String::from_utf16_lossy(&class[..usize::try_from(length).unwrap_or(0)]);
            (*(data.0 as *mut Vec<(isize, Rect, String)>)).push((hwnd.0 as isize, rect, class));
        }
    }
    BOOL(1)
}

/// Where the pointer is, in physical pixels of the virtual desktop.
pub fn pointer_position() -> Option<(i32, i32)> {
    let mut at = POINT::default();
    // SAFETY: fills a local POINT.
    unsafe { GetPhysicalCursorPos(&raw mut at) }.ok()?;
    Some((at.x, at.y))
}

/// The rectangle every monitor fits in.
pub fn virtual_desktop() -> Rect {
    // SAFETY: plain queries.
    let (x, y, w, h) = unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN),
            GetSystemMetrics(SM_CYVIRTUALSCREEN),
        )
    };
    Rect {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

/// How long the first frame may take to come.
const FIRST_FRAME_WITHIN: Duration = Duration::from_secs(2);

/// One frame of `item`, read back to memory as BGRA. On a monitor in HDR (`hdr_white`,
/// its SDR white in scRGB), it's captured in 16-bit floats and tone-mapped (B-36).
fn grab(
    item: &GraphicsCaptureItem,
    cursor: bool,
    hdr_white: Option<f32>,
) -> io::Result<CapturedFrame> {
    pin_capture_dll();
    let d3d = D3d::new()?;
    let device = d3d.winrt_device()?;
    let size = item.Size()?;
    let (format, bytes_per_pixel) = if hdr_white.is_some() {
        (DirectXPixelFormat::R16G16B16A16Float, 8)
    } else {
        (DirectXPixelFormat::B8G8R8A8UIntNormalized, 4)
    };
    let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, format, 1, size)?;
    let session = pool.CreateCaptureSession(item)?;
    let _ = session.SetIsCursorCaptureEnabled(cursor);
    // Windows 11 draws no yellow border when asked not to; older builds refuse, harmlessly.
    let _ = session.SetIsBorderRequired(false);
    session.StartCapture()?;
    let deadline = Instant::now() + FIRST_FRAME_WITHIN;
    let frame = loop {
        // No frame yet comes back as an error with no object.
        if let Ok(frame) = pool.TryGetNextFrame() {
            break frame;
        }
        if Instant::now() > deadline {
            let _ = session.Close();
            let _ = pool.Close();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Windows gave no picture of it in time.",
            ));
        }
        std::thread::sleep(Duration::from_millis(4));
    };
    let content = frame.ContentSize()?;
    let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
    // SAFETY: the frame's surface is a D3D11 texture of `d3d`'s device, alive while
    // `frame` is.
    let texture: ID3D11Texture2D = unsafe { access.GetInterface() }?;
    let (width, height) = (
        u32::try_from(content.Width).unwrap_or(0),
        u32::try_from(content.Height).unwrap_or(0),
    );
    let read = d3d.read_pixels(&texture, width, height, bytes_per_pixel);
    let _ = frame.Close();
    let _ = session.Close();
    let _ = pool.Close();
    let (width, height, raw) = read?;
    Ok(CapturedFrame {
        width,
        height,
        pixels: crate::tonemap::frame_pixels(raw, hdr_white),
    })
}

/// Keeps Windows.Graphics.Capture's DLL loaded for the rest of the process, once a capture
/// item exists. A capture whose window closes leaves work of the DLL's own pending, and
/// COM may unload the DLL once Files lets go of every capture object: that work then ran
/// in unloaded code, an access violation in the next capture (found by the followed-window
/// test).
pub(crate) fn pin_capture_dll() {
    static PINNED: std::sync::Once = std::sync::Once::new();
    PINNED.call_once(|| {
        let mut module = HMODULE::default();
        // SAFETY: the name is a NUL-terminated literal and `module` a local; the PIN flag
        // keeps the DLL, which a capture item just loaded, until the process ends. When it
        // isn't loaded the call fails harmlessly.
        let _ = unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_PIN,
                w!("GraphicsCapture.dll"),
                &raw mut module,
            )
        };
    });
}

/// The multithreaded apartment Windows.Graphics.Capture's free-threaded pool works in,
/// entered for a call when the thread hasn't joined one.
struct Mta {
    is_entered: bool,
}

impl Mta {
    fn enter() -> Mta {
        // SAFETY: no reserved pointer; a success is paired with CoUninitialize in Drop on
        // this thread. A thread already in a single-threaded apartment says so and stays.
        let entered = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Mta {
            is_entered: entered.is_ok(),
        }
    }
}

impl Drop for Mta {
    fn drop(&mut self) {
        if self.is_entered {
            // SAFETY: pairs with the successful CoInitializeEx in `enter`.
            unsafe { CoUninitialize() };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_window::TestWindow;

    #[test]
    fn shell_windows_and_desktop_covers_are_never_snapped_to() {
        // Program Manager and WorkerW span every monitor: snapping to them would offer
        // the whole desktop for a click on empty wallpaper, and "Follow the clicked
        // window" would follow the wallpaper (A-9).
        let desktop = Rect {
            left: -1920,
            top: 0,
            right: 2560,
            bottom: 1440,
        };
        let window = Rect {
            left: 100,
            top: 100,
            right: 900,
            bottom: 700,
        };
        assert!(snappable("Notepad", window, desktop));
        assert!(!snappable("Progman", desktop, desktop));
        assert!(!snappable("WorkerW", window, desktop));
        let cover = Rect {
            left: -2000,
            top: -10,
            right: 2600,
            bottom: 1500,
        };
        assert!(!snappable("SomeOverlay", cover, desktop), "covers it all");
        // A maximised window on one monitor is a window.
        let maximised = Rect {
            left: 0,
            top: 0,
            right: 2560,
            bottom: 1400,
        };
        assert!(snappable("Chrome_WidgetWin_1", maximised, desktop));
    }

    // Ignored: it shows a window of its own on the second monitor (never the primary) and
    // captures that window alone, never a screen. Run it on a PC with two monitors with
    // `cargo test -p files-win capture -- --ignored`.
    #[test]
    #[ignore]
    fn a_window_this_test_made_is_captured() {
        let Some(window) = TestWindow::on_second_monitor([0x20, 0x80, 0xC0]) else {
            eprintln!("skipped: the test needs a second monitor");
            return;
        };
        let frame = grab_window(window.hwnd(), false).unwrap();
        assert!(
            frame.width >= 300 && frame.height >= 200,
            "{} x {}",
            frame.width,
            frame.height
        );
        assert_eq!(
            frame.pixels.len(),
            frame.width as usize * frame.height as usize * 4
        );
        let middle = ((frame.height / 2 * frame.width + frame.width / 2) * 4) as usize;
        assert_eq!(
            &frame.pixels[middle..middle + 3],
            &[0xC0, 0x80, 0x20],
            "blue, green, red of the window's fill"
        );
    }

    #[test]
    fn the_windows_on_screen_have_places() {
        // Only reads where windows are; nothing is shown or captured.
        use_physical_pixels();
        let windows = visible_windows();
        assert!(
            windows.iter().all(|(_, r)| r.width() > 0 && r.height() > 0),
            "{windows:?}"
        );
        let pointer = pointer_position();
        // A session without a pointer (a service) has none; any other has one.
        if let Some((x, y)) = pointer {
            let desktop = virtual_desktop();
            assert!(x >= desktop.left && x < desktop.right, "{x} in {desktop:?}");
            assert!(y >= desktop.top && y < desktop.bottom, "{y} in {desktop:?}");
        }
        assert_eq!(window_bounds(0), None, "no window, no place");
    }

    #[test]
    fn the_monitors_have_sizes_and_refresh_rates() {
        let monitors = monitors().unwrap();
        assert!(!monitors.is_empty());
        assert_eq!(monitors.iter().filter(|m| m.primary).count(), 1);
        for monitor in &monitors {
            assert!(
                monitor.rect.width() > 0 && monitor.rect.height() > 0,
                "{monitor:?}"
            );
            assert!((1.0..1000.0).contains(&monitor.refresh_hz), "{monitor:?}");
        }
    }

    #[test]
    fn with_tone_mapping_off_no_screen_is_taken_as_hdr() {
        // 13A fix X32: off, a screen showing HDR is captured as Files 1.0 captured it.
        assert!(taken_as_hdr(true, || true));
        assert!(!taken_as_hdr(true, || false));
        assert!(!taken_as_hdr(false, || true));
        assert!(!taken_as_hdr(false, || panic!("not asked while off")));
    }
}

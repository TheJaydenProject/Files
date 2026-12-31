//! A Direct3D 11 device for screen capture and recording, with BGRA support (Windows.Graphics
//! .Capture and the video processor need it), and reading a texture back to memory.

use std::io;

use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_FLAG,
    D3D11_CREATE_DEVICE_VIDEO_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device,
    ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::System::WinRT::Direct3D11::CreateDirect3D11DeviceFromDXGIDevice;
use windows::core::Interface;

/// The devices to try, in order: the graphics card, with video support (the video
/// processor scales and fits frames, and the encoder takes its textures), then WARP, the
/// software renderer a PC without a graphics card gets. WARP has no video support, and
/// asking it for some fails the whole device, so it is asked for none: capture and
/// recordings still work there, and frames that need scaling are scaled on the CPU.
fn drivers() -> [(D3D_DRIVER_TYPE, D3D11_CREATE_DEVICE_FLAG); 2] {
    let video = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT;
    [
        (D3D_DRIVER_TYPE_HARDWARE, video),
        (D3D_DRIVER_TYPE_WARP, D3D11_CREATE_DEVICE_BGRA_SUPPORT),
    ]
}

/// A Direct3D 11 device and its immediate context (cloning takes a reference to each).
#[derive(Clone)]
pub(crate) struct D3d {
    pub device: ID3D11Device,
    pub context: ID3D11DeviceContext,
}

impl D3d {
    /// The graphics card's device, or WARP (software) where there is none, as on a
    /// server without a GPU.
    pub fn new() -> io::Result<D3d> {
        // The graphics driver may load just below: the PDF renderer goes first (dll.rs).
        crate::load_pdf_renderer_first();
        // Tests can ask for WARP alone, so a PC with a graphics card can run what a PC
        // without one runs (and, like GitHub's runners, gets no video processor).
        #[cfg(test)]
        if std::env::var_os("FILES_TEST_SOFTWARE_GPU").is_some() {
            return D3d::first_of(&drivers()[1..]);
        }
        D3d::first_of(&drivers())
    }

    /// WARP alone, as a PC without a graphics card gets it: for tests on any PC.
    #[cfg(test)]
    pub fn software() -> io::Result<D3d> {
        D3d::first_of(&drivers()[1..])
    }

    /// The first of `drivers` that gives a device.
    fn first_of(drivers: &[(D3D_DRIVER_TYPE, D3D11_CREATE_DEVICE_FLAG)]) -> io::Result<D3d> {
        let mut failure = None;
        for &(driver, flags) in drivers {
            let mut device = None;
            let mut context = None;
            // SAFETY: the out pointers are locals; no adapter or feature levels are passed.
            let made = unsafe {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    flags,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&raw mut device),
                    None,
                    Some(&raw mut context),
                )
            };
            match (made, device, context) {
                (Ok(()), Some(device), Some(context)) => return Ok(D3d { device, context }),
                (Err(e), _, _) => failure = Some(e),
                _ => {}
            }
        }
        Err(failure.map_or_else(
            || io::Error::other("Direct3D made no device"),
            io::Error::from,
        ))
    }

    /// The same device as Windows Runtime APIs take it.
    pub fn winrt_device(&self) -> io::Result<IDirect3DDevice> {
        let dxgi: IDXGIDevice = self.device.cast()?;
        // SAFETY: wraps a live DXGI device; the result holds its own reference.
        let inspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }?;
        Ok(inspectable.cast()?)
    }

    /// The top-left `width` x `height` of `texture` (a BGRA texture of this device), kept
    /// inside the texture, as its width, height and BGRA bytes, top row first.
    pub fn read_bgra(
        &self,
        texture: &ID3D11Texture2D,
        width: u32,
        height: u32,
    ) -> io::Result<(u32, u32, Vec<u8>)> {
        self.read_pixels(texture, width, height, 4)
    }

    /// The texture's pixels, `bytes_per_pixel` each (4 for BGRA, 8 for the 16-bit floats
    /// of an HDR capture), top row first, the rows packed.
    pub fn read_pixels(
        &self,
        texture: &ID3D11Texture2D,
        width: u32,
        height: u32,
        bytes_per_pixel: usize,
    ) -> io::Result<(u32, u32, Vec<u8>)> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        // SAFETY: fills a local description of a live texture.
        unsafe { texture.GetDesc(&raw mut desc) };
        let (width, height) = (width.min(desc.Width), height.min(desc.Height));
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            MipLevels: 1,
            ArraySize: 1,
            ..desc
        };
        let mut staging = None;
        // SAFETY: a staging copy of the texture's own description, made on this device.
        unsafe {
            self.device
                .CreateTexture2D(&raw const staging_desc, None, Some(&raw mut staging))
        }?;
        let staging = staging.ok_or_else(|| io::Error::other("Direct3D made no texture"))?;
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        let row = width as usize * bytes_per_pixel;
        let mut pixels = Vec::with_capacity(row * height as usize);
        // SAFETY: both textures belong to this device and share size and format; the
        // mapped memory is read only while mapped, row by row within RowPitch, which is
        // at least the texture's width in bytes.
        unsafe {
            self.context.CopyResource(&staging, texture);
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&raw mut mapped))?;
            let base = mapped.pData.cast::<u8>();
            for y in 0..height as usize {
                let line = std::slice::from_raw_parts(base.add(y * mapped.RowPitch as usize), row);
                pixels.extend_from_slice(line);
            }
            self.context.Unmap(&staging, 0);
        }
        Ok((width, height, pixels))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pc_without_a_graphics_card_still_gets_a_device() {
        // The last device tried is what such a PC (or a virtual machine) falls back to.
        let warp = drivers()[1];
        assert_eq!(warp.0, D3D_DRIVER_TYPE_WARP);
        let made = D3d::first_of(&[warp]);
        assert!(made.is_ok(), "WARP gave no device: {:?}", made.err());
    }
}

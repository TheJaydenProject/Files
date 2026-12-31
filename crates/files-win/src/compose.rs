//! Putting a recording's frames together on the graphics card (DESIGN D-34): parts of
//! captured textures copied into a canvas the size of what is recorded (a region over
//! several monitors), then fitted to the recording's size (scaled down past 4,096
//! pixels, or a followed window that changed size), into a new texture for each frame.

use std::io;
use std::mem::ManuallyDrop;

use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_TEX2D_VPIV, D3D11_TEX2D_VPOV, D3D11_VIDEO_COLOR, D3D11_VIDEO_COLOR_0,
    D3D11_VIDEO_COLOR_RGBA, D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
    D3D11_VIDEO_PROCESSOR_CONTENT_DESC, D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC,
    D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0, D3D11_VIDEO_PROCESSOR_STREAM,
    D3D11_VIDEO_USAGE_PLAYBACK_NORMAL, D3D11_VPIV_DIMENSION_TEXTURE2D,
    D3D11_VPOV_DIMENSION_TEXTURE2D, ID3D11Texture2D, ID3D11VideoContext, ID3D11VideoDevice,
    ID3D11VideoProcessor, ID3D11VideoProcessorEnumerator,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_RATIONAL;
use windows::core::{BOOL, Interface};

use crate::media::{Gpu, GpuTexture};
use crate::window::Rect;

/// The video processor fitting one input size into the output size.
struct Fitter {
    input: (u32, u32),
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}

/// A canvas of the recorded size, and what fits it to the recording.
pub struct FrameComposer {
    canvas: ID3D11Texture2D,
    source: (u32, u32),
    output: (u32, u32),
    fitter: Option<Fitter>,
}

impl FrameComposer {
    /// A composer for a canvas `source` pixels big, making frames `output` big.
    pub fn new(gpu: &Gpu, source: (u32, u32), output: (u32, u32)) -> io::Result<FrameComposer> {
        if source.0 == 0 || source.1 == 0 || output.0 == 0 || output.1 == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "A recording needs a size.",
            ));
        }
        Ok(FrameComposer {
            canvas: gpu.texture(source.0, source.1, None)?,
            source,
            output,
            fitter: None,
        })
    }

    /// Copies `part` of `texture` into the canvas at `at`; what falls outside either
    /// texture is left out.
    pub fn place(&self, gpu: &Gpu, texture: &GpuTexture, part: Rect, at: (u32, u32)) {
        let left = part.left.max(0) as u32;
        let top = part.top.max(0) as u32;
        let right = (part.right.max(0) as u32)
            .min(texture.width)
            .min(left + self.source.0.saturating_sub(at.0));
        let bottom = (part.bottom.max(0) as u32)
            .min(texture.height)
            .min(top + self.source.1.saturating_sub(at.1));
        if right <= left || bottom <= top {
            return;
        }
        let region = D3D11_BOX {
            left,
            top,
            front: 0,
            right,
            bottom,
            back: 1,
        };
        // SAFETY: both textures belong to the gpu's device and share their format; the box
        // lies inside the source and lands inside the canvas (both clipped above).
        unsafe {
            gpu.d3d.context.CopySubresourceRegion(
                &self.canvas,
                0,
                at.0,
                at.1,
                0,
                &texture.texture,
                0,
                Some(&raw const region),
            );
        }
    }

    /// The canvas as a new frame of the output size.
    pub fn frame(&mut self, gpu: &Gpu) -> io::Result<GpuTexture> {
        let canvas = self.canvas.clone();
        let whole = Rect {
            left: 0,
            top: 0,
            right: self.source.0 as i32,
            bottom: self.source.1 as i32,
        };
        self.fit_texture(gpu, &canvas, self.source, whole)
    }

    /// `part` of `texture` fitted alone into a new frame of the output size (a followed
    /// window, whatever size it is now).
    pub fn fit(&mut self, gpu: &Gpu, texture: &GpuTexture, part: Rect) -> io::Result<GpuTexture> {
        self.fit_texture(gpu, &texture.texture, (texture.width, texture.height), part)
    }

    fn fit_texture(
        &mut self,
        gpu: &Gpu,
        texture: &ID3D11Texture2D,
        size: (u32, u32),
        part: Rect,
    ) -> io::Result<GpuTexture> {
        let out = gpu.texture(self.output.0, self.output.1, None)?;
        let same = part.left == 0
            && part.top == 0
            && part.width() as u32 == self.output.0
            && part.height() as u32 == self.output.1
            && size == self.output;
        if same {
            // SAFETY: two textures of one device, one size and one format.
            unsafe { gpu.d3d.context.CopyResource(&out, texture) };
        } else {
            self.scale(gpu, texture, size, part, &out)?;
        }
        Ok(GpuTexture {
            texture: out,
            width: self.output.0,
            height: self.output.1,
        })
    }

    /// `part` of `texture` scaled into the whole of `out`, by the video processor, or by
    /// the CPU on a device that has none (WARP: no graphics card, some virtual machines).
    fn scale(
        &mut self,
        gpu: &Gpu,
        texture: &ID3D11Texture2D,
        size: (u32, u32),
        part: Rect,
        out: &ID3D11Texture2D,
    ) -> io::Result<()> {
        let source = RECT {
            left: part.left.max(0),
            top: part.top.max(0),
            right: part.right.min(size.0 as i32),
            bottom: part.bottom.min(size.1 as i32),
        };
        // Never scaled up: a picture smaller than the frame (a region under the smallest
        // side encoders take) sits in its middle, the rest black (A-M4).
        let (width, height) = picture_size(
            (
                (source.right - source.left).max(1) as u32,
                (source.bottom - source.top).max(1) as u32,
            ),
            self.output,
        );
        let left = ((self.output.0 - width) / 2) as i32;
        let top = ((self.output.1 - height) / 2) as i32;
        let target = RECT {
            left,
            top,
            right: left + width as i32,
            bottom: top + height as i32,
        };
        let Ok(video) = gpu.d3d.device.cast::<ID3D11VideoDevice>() else {
            let (_, _, pixels) = gpu.d3d.read_bgra(texture, size.0, size.1)?;
            let frame = scale_bgra(
                &pixels,
                size,
                rect_of(&source),
                self.output,
                rect_of(&target),
            );
            // SAFETY: `out` is a default-usage BGRA texture of this device, `output` big,
            // and `frame` holds exactly its rows, `output.0 * 4` bytes each.
            unsafe {
                gpu.d3d.context.UpdateSubresource(
                    out,
                    0,
                    None,
                    frame.as_ptr().cast(),
                    self.output.0 * 4,
                    0,
                );
            }
            return Ok(());
        };
        let context: ID3D11VideoContext = gpu.d3d.context.cast()?;
        if self.fitter.as_ref().is_none_or(|f| f.input != size) {
            self.fitter = Some(fitter(&video, size, self.output)?);
        }
        let Some(fitter) = self.fitter.as_ref() else {
            return Err(io::Error::other("no video processor"));
        };
        let input_desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
            FourCC: 0,
            ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPIV {
                    MipSlice: 0,
                    ArraySlice: 0,
                },
            },
        };
        let output_desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
            },
        };
        let whole = RECT {
            left: 0,
            top: 0,
            right: self.output.0 as i32,
            bottom: self.output.1 as i32,
        };
        let black = D3D11_VIDEO_COLOR {
            Anonymous: D3D11_VIDEO_COLOR_0 {
                RGBA: D3D11_VIDEO_COLOR_RGBA {
                    R: 0.0,
                    G: 0.0,
                    B: 0.0,
                    A: 1.0,
                },
            },
        };
        // SAFETY (whole block): views of two live textures of the processor's device; the
        // stream's input view is a reference taken here and released after the blit.
        unsafe {
            let mut input = None;
            video.CreateVideoProcessorInputView(
                texture,
                &fitter.enumerator,
                &raw const input_desc,
                Some(&raw mut input),
            )?;
            let mut output = None;
            video.CreateVideoProcessorOutputView(
                out,
                &fitter.enumerator,
                &raw const output_desc,
                Some(&raw mut output),
            )?;
            let output = output.ok_or_else(|| io::Error::other("no output view"))?;
            context.VideoProcessorSetStreamSourceRect(
                &fitter.processor,
                0,
                true,
                Some(&raw const source),
            );
            context.VideoProcessorSetStreamDestRect(
                &fitter.processor,
                0,
                true,
                Some(&raw const target),
            );
            context.VideoProcessorSetOutputTargetRect(
                &fitter.processor,
                true,
                Some(&raw const whole),
            );
            context.VideoProcessorSetOutputBackgroundColor(
                &fitter.processor,
                false,
                &raw const black,
            );
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: BOOL(1),
                pInputSurface: ManuallyDrop::new(input),
                ..Default::default()
            };
            let blitted = context.VideoProcessorBlt(
                &fitter.processor,
                &output,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            blitted?;
        }
        Ok(())
    }
}

/// A Win32 rectangle as Files' own.
fn rect_of(r: &RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}

/// The size a `part` takes in a frame of `output`: as it is when it fits (never scaled
/// up), else scaled down to fit with its shape kept. Within two pixels of the frame it
/// fills it: that is whole-pixel rounding, not a different shape.
fn picture_size(part: (u32, u32), output: (u32, u32)) -> (u32, u32) {
    let (pw, ph) = (u64::from(part.0.max(1)), u64::from(part.1.max(1)));
    let (ow, oh) = (u64::from(output.0), u64::from(output.1));
    let (w, h) = if pw <= ow && ph <= oh {
        (pw, ph)
    } else if pw * oh >= ph * ow {
        (ow, (ph * ow / pw).max(1))
    } else {
        ((pw * oh / ph).max(1), oh)
    };
    if ow - w <= 2 && oh - h <= 2 {
        output
    } else {
        (w as u32, h as u32)
    }
}

/// `part` of a `size` BGRA picture scaled into `target` of an `output` frame, black around
/// it, on the CPU: each pixel of the target is the average of the part's pixels it covers
/// (never scaled up, as the video processor is never asked to).
//
// SIMPLIFICATION: whole source pixels per output pixel, read on one thread; ceiling: a
// 4K frame takes tens of milliseconds, so a PC without a graphics card records large
// scaled regions at a lower frame rate; the upgrade path is a pixel shader on WARP.
fn scale_bgra(
    pixels: &[u8],
    size: (u32, u32),
    part: Rect,
    output: (u32, u32),
    target: Rect,
) -> Vec<u8> {
    let (out_w, out_h) = (output.0 as usize, output.1 as usize);
    let mut frame: Vec<u8> = [0, 0, 0, 255].repeat(out_w * out_h);
    let (src_w, src_h) = (size.0 as usize, size.1 as usize);
    let part_left = part.left.clamp(0, size.0 as i32) as usize;
    let part_top = part.top.clamp(0, size.1 as i32) as usize;
    let part_w = (part.right.clamp(0, size.0 as i32) as usize).saturating_sub(part_left);
    let part_h = (part.bottom.clamp(0, size.1 as i32) as usize).saturating_sub(part_top);
    let target_left = target.left.clamp(0, output.0 as i32) as usize;
    let target_top = target.top.clamp(0, output.1 as i32) as usize;
    let target_w = (target.right.clamp(0, output.0 as i32) as usize).saturating_sub(target_left);
    let target_h = (target.bottom.clamp(0, output.1 as i32) as usize).saturating_sub(target_top);
    if part_w == 0 || part_h == 0 || target_w == 0 || target_h == 0 {
        return frame;
    }
    // The source pixels [from, to) one output pixel covers, along one side.
    let span = |at: usize, out: usize, src: usize, start: usize| {
        let from = start + at * src / out;
        let to = (start + (at + 1) * src / out)
            .max(from + 1)
            .min(start + src);
        (from, to)
    };
    for y in 0..target_h {
        let (y0, y1) = span(y, target_h, part_h, part_top);
        for x in 0..target_w {
            let (x0, x1) = span(x, target_w, part_w, part_left);
            let mut sum = [0u64; 3];
            for sy in y0..y1.min(src_h) {
                let row = sy * src_w * 4;
                for sx in x0..x1.min(src_w) {
                    let at = row + sx * 4;
                    for (c, total) in sum.iter_mut().enumerate() {
                        *total += u64::from(pixels.get(at + c).copied().unwrap_or(0));
                    }
                }
            }
            let count = ((y1 - y0) * (x1 - x0)).max(1) as u64;
            let at = ((target_top + y) * out_w + target_left + x) * 4;
            for c in 0..3 {
                frame[at + c] = (sum[c] / count) as u8;
            }
        }
    }
    frame
}

/// A video processor for `input`-sized textures into `output`-sized ones.
fn fitter(video: &ID3D11VideoDevice, input: (u32, u32), output: (u32, u32)) -> io::Result<Fitter> {
    let rate = DXGI_RATIONAL {
        Numerator: 60,
        Denominator: 1,
    };
    let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
        InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
        InputFrameRate: rate,
        InputWidth: input.0,
        InputHeight: input.1,
        OutputFrameRate: rate,
        OutputWidth: output.0,
        OutputHeight: output.1,
        Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
    };
    // SAFETY: plain calls on a live video device with a description made here.
    unsafe {
        let enumerator = video.CreateVideoProcessorEnumerator(&raw const desc)?;
        let processor = video.CreateVideoProcessor(&enumerator, 0)?;
        Ok(Fitter {
            input,
            enumerator,
            processor,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `width` x `height` texture of one colour (blue, green, red).
    fn solid(gpu: &Gpu, width: u32, height: u32, bgr: [u8; 3]) -> GpuTexture {
        let pixels: Vec<u8> = (0..width * height)
            .flat_map(|_| [bgr[0], bgr[1], bgr[2], 255])
            .collect();
        gpu.upload(width, height, &pixels).unwrap()
    }

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> Rect {
        Rect {
            left,
            top,
            right,
            bottom,
        }
    }

    fn pixel(frame: &crate::CapturedFrame, x: u32, y: u32) -> [u8; 3] {
        let at = ((y * frame.width + x) * 4) as usize;
        [frame.pixels[at], frame.pixels[at + 1], frame.pixels[at + 2]]
    }

    const RED: [u8; 3] = [0, 0, 255];
    const BLUE: [u8; 3] = [255, 0, 0];

    // Scaling, padding and fitting use the device's video processor where it has one, and
    // the CPU where it hasn't (WARP, and the display adapter of GitHub's runners), so these
    // tests run everywhere; without_a_video_processor... runs the CPU's way on any PC.

    #[test]
    fn two_monitors_side_by_side_make_one_frame() {
        let gpu = Gpu::new().unwrap();
        let left = solid(&gpu, 64, 32, RED);
        let right = solid(&gpu, 64, 32, BLUE);
        let mut composer = FrameComposer::new(&gpu, (64, 32), (64, 32)).unwrap();
        // A region from x=32 on the left monitor to x=32 on the right one.
        composer.place(&gpu, &left, rect(32, 0, 64, 32), (0, 0));
        composer.place(&gpu, &right, rect(0, 0, 32, 32), (32, 0));
        let frame = gpu.download(&composer.frame(&gpu).unwrap()).unwrap();
        assert_eq!((frame.width, frame.height), (64, 32));
        assert_eq!(pixel(&frame, 0, 0), RED);
        assert_eq!(pixel(&frame, 31, 31), RED);
        assert_eq!(pixel(&frame, 32, 0), BLUE);
        assert_eq!(pixel(&frame, 63, 31), BLUE);
    }

    #[test]
    fn a_big_canvas_is_scaled_down_to_the_recording() {
        let gpu = Gpu::new().unwrap();
        let left = solid(&gpu, 64, 32, RED);
        let right = solid(&gpu, 64, 32, BLUE);
        let mut composer = FrameComposer::new(&gpu, (128, 32), (64, 16)).unwrap();
        composer.place(&gpu, &left, rect(0, 0, 64, 32), (0, 0));
        composer.place(&gpu, &right, rect(0, 0, 64, 32), (64, 0));
        let frame = gpu.download(&composer.frame(&gpu).unwrap()).unwrap();
        assert_eq!((frame.width, frame.height), (64, 16));
        // Away from the seam, where scaling blends nothing.
        assert_eq!(pixel(&frame, 4, 8), RED);
        assert_eq!(pixel(&frame, 60, 8), BLUE);
    }

    #[test]
    fn a_region_too_small_for_the_encoder_is_padded_not_stretched() {
        // 640 x 20 recorded in the encoder's 640 x 48: the picture keeps its 20 rows, in
        // the middle, with black above and below, never stretched (A-M4).
        let gpu = Gpu::new().unwrap();
        let strip = solid(&gpu, 640, 20, RED);
        let mut composer = FrameComposer::new(&gpu, (640, 20), (640, 48)).unwrap();
        composer.place(&gpu, &strip, rect(0, 0, 640, 20), (0, 0));
        let frame = gpu.download(&composer.frame(&gpu).unwrap()).unwrap();
        assert_eq!((frame.width, frame.height), (640, 48));
        assert_eq!(pixel(&frame, 320, 24), RED, "the picture, at its own size");
        assert_eq!(pixel(&frame, 320, 2), [0, 0, 0], "black above it");
        assert_eq!(pixel(&frame, 320, 46), [0, 0, 0], "black below it");
    }

    #[test]
    fn two_wide_monitors_go_through_the_compositor_and_the_sink_to_a_playable_file() {
        // Focus 3 end to end on synthetic textures (no screen is captured): a 4480 x 1440
        // region over two monitors is put together, scaled to 4096 x 1316 and encoded on
        // the GPU into a file that plays (A-14).
        if !crate::media::can_encode_h264() {
            eprintln!("skipped: no H.264 encoder here");
            return;
        }
        let gpu = Gpu::new().unwrap();
        let left = solid(&gpu, 1920, 1080, RED);
        let right = solid(&gpu, 2560, 1440, BLUE);
        let mut composer = FrameComposer::new(&gpu, (4480, 1440), (4096, 1316)).unwrap();
        composer.place(&gpu, &left, rect(0, 0, 1920, 1080), (0, 360));
        composer.place(&gpu, &right, rect(0, 0, 2560, 1440), (1920, 0));
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("wide.mp4");
        let video = crate::media::VideoFormat {
            width: 4096,
            height: 1316,
            fps: 30,
            bitrate: 16_000_000,
        };
        let mut sink = crate::media::Mp4Sink::create(&path, video, &[], Some(&gpu)).unwrap();
        for n in 0..10i64 {
            let frame = composer.frame(&gpu).unwrap();
            sink.push_texture(&frame, n * 333_333).unwrap();
        }
        sink.finish().unwrap();
        let info = crate::media::media_info(&path).unwrap();
        assert_eq!((info.width, info.height, info.frames), (4096, 1316, 10));
    }

    #[test]
    fn without_a_video_processor_frames_are_scaled_padded_and_fitted_on_the_cpu() {
        // Follow-up 7: WARP (a PC without a graphics card, some virtual machines) has no
        // video processor, and every recording that needed one failed there.
        let gpu = Gpu::software().unwrap();
        assert!(
            gpu.d3d.device.cast::<ID3D11VideoDevice>().is_err(),
            "WARP has no video processor"
        );
        // Scaled down: two 64 x 32 monitors into 64 x 16.
        let left = solid(&gpu, 64, 32, RED);
        let right = solid(&gpu, 64, 32, BLUE);
        let mut composer = FrameComposer::new(&gpu, (128, 32), (64, 16)).unwrap();
        composer.place(&gpu, &left, rect(0, 0, 64, 32), (0, 0));
        composer.place(&gpu, &right, rect(0, 0, 64, 32), (64, 0));
        let frame = gpu.download(&composer.frame(&gpu).unwrap()).unwrap();
        assert_eq!((frame.width, frame.height), (64, 16));
        assert_eq!(pixel(&frame, 4, 8), RED);
        assert_eq!(pixel(&frame, 60, 8), BLUE);
        // Padded: a 640 x 20 strip in 640 x 48 keeps its rows, black above and below.
        let strip = solid(&gpu, 640, 20, RED);
        let mut composer = FrameComposer::new(&gpu, (640, 20), (640, 48)).unwrap();
        composer.place(&gpu, &strip, rect(0, 0, 640, 20), (0, 0));
        let frame = gpu.download(&composer.frame(&gpu).unwrap()).unwrap();
        assert_eq!(pixel(&frame, 320, 24), RED);
        assert_eq!(pixel(&frame, 320, 2), [0, 0, 0]);
        assert_eq!(pixel(&frame, 320, 46), [0, 0, 0]);
        // Fitted: a followed window that grew to 200 x 100, into its first 100 x 50.
        let grown = solid(&gpu, 200, 100, BLUE);
        let mut composer = FrameComposer::new(&gpu, (100, 50), (100, 50)).unwrap();
        let frame = gpu
            .download(&composer.fit(&gpu, &grown, rect(0, 0, 200, 100)).unwrap())
            .unwrap();
        assert_eq!((frame.width, frame.height), (100, 50));
        assert_eq!(pixel(&frame, 50, 25), BLUE);
    }

    #[test]
    fn a_picture_scaled_on_the_cpu_averages_what_it_covers() {
        // 4 x 2 pixels, red then blue, halved: each output pixel is its 2 x 2 block.
        let mut pixels = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                pixels.extend(if x < 2 {
                    [0, 0, 255, 255]
                } else {
                    [255, 0, 0, 255]
                });
            }
        }
        let out = scale_bgra(&pixels, (4, 2), rect(0, 0, 4, 2), (2, 1), rect(0, 0, 2, 1));
        assert_eq!(out, [0, 0, 255, 255, 255, 0, 0, 255]);
        // Outside the target, black: a 1 x 1 picture in the middle of 3 x 1.
        let one = [9, 8, 7, 255];
        let out = scale_bgra(&one, (1, 1), rect(0, 0, 1, 1), (3, 1), rect(1, 0, 2, 1));
        assert_eq!(out, [0, 0, 0, 255, 9, 8, 7, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn a_window_that_grew_is_fitted_to_its_first_size() {
        let gpu = Gpu::new().unwrap();
        let grown = solid(&gpu, 200, 100, BLUE);
        let mut composer = FrameComposer::new(&gpu, (100, 50), (100, 50)).unwrap();
        let frame = composer.fit(&gpu, &grown, rect(0, 0, 200, 100)).unwrap();
        let frame = gpu.download(&frame).unwrap();
        assert_eq!((frame.width, frame.height), (100, 50));
        assert_eq!(pixel(&frame, 50, 25), BLUE);
        // The same size passes straight through.
        let same = solid(&gpu, 100, 50, RED);
        let frame = gpu
            .download(&composer.fit(&gpu, &same, rect(0, 0, 100, 50)).unwrap())
            .unwrap();
        assert_eq!(pixel(&frame, 99, 49), RED);
    }
}

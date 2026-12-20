//! `ISwapChainPanelNative` surfaces (Windows, D3D11 renderer): the preview is a composition swap
//! chain of this library, shown under the UI by DirectComposition. Each NV12 or YUY2 frame is
//! uploaded once and the GPU's video processor converts, scales and mirrors it into the swap
//! chain; other layouts (and a turned, mirrored picture) are drawn by the CPU into the back buffer.

use crate::convert::{Fit, Image, Order, Placement, Planes, Range, Scaler, Target};
use crate::present::{Presenter, Status};
use crate::session::{Keep, TargetSpec};
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::Arc;
use windows::Win32::Foundation::{HMODULE, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::core::{HRESULT, Interface};

/// `ISwapChainPanelNative` vtable slots: IUnknown's three, then `SetSwapChain`.
const RELEASE: usize = 2;
const SET_SWAP_CHAIN: usize = 3;

/// # Safety
/// `object` is a live COM object whose vtable has `slot`.
unsafe fn slot(object: usize, slot: usize) -> usize {
    // SAFETY: the caller's promise.
    unsafe { *(*(object as *const *const usize)).add(slot) }
}

/// # Safety
/// `panel` is a live `ISwapChainPanelNative*`; `chain` null or a live swap chain.
unsafe fn set_swap_chain(panel: usize, chain: *mut c_void) -> HRESULT {
    // SAFETY: SetSwapChain(this, IDXGISwapChain*) of a live panel.
    unsafe {
        let call: unsafe extern "system" fn(usize, *mut c_void) -> HRESULT =
            std::mem::transmute(slot(panel, SET_SWAP_CHAIN));
        call(panel, chain)
    }
}

/// The library's own reference to a surface's `ISwapChainPanelNative`, released on drop.
pub struct PanelRef {
    panel: usize,
    target: crate::runtime::Target,
    handle: u64,
}

// SAFETY: the core's panel objects are free-threaded: the capture thread calls them, any thread releases them.
unsafe impl Send for PanelRef {}
unsafe impl Sync for PanelRef {}

impl PanelRef {
    /// The panel of the surface whose `ready` handle is `handle`, from the runtime's
    /// `tarve_surface_target`; None once the surface is gone.
    pub fn of_surface(target: crate::runtime::Target, handle: u64) -> Option<PanelRef> {
        // SAFETY: tarve_surface_target takes any handle and hands over a reference of its own, or null.
        let panel = unsafe { target(handle) } as usize;
        (panel != 0).then(|| PanelRef {
            panel,
            target,
            handle,
        })
    }

    /// False once the surface is gone, also when its window closed (which sends no `destroyed`).
    fn live(&self) -> bool {
        PanelRef::of_surface(self.target, self.handle).is_some()
    }
}

impl Drop for PanelRef {
    fn drop(&mut self) {
        // SAFETY: Release(this) of the reference `of_surface` was handed.
        unsafe {
            let release: unsafe extern "system" fn(usize) -> u32 =
                std::mem::transmute(slot(self.panel, RELEASE));
            release(self.panel);
        }
    }
}

struct Video {
    device: ID3D11VideoDevice,
    context: ID3D11VideoContext,
    mirror: Option<ID3D11VideoContext1>,
}

struct Processor {
    key: (u32, u32, DXGI_FORMAT, u32, u32),
    enumerator: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
    rotation: bool,
}

struct Input {
    key: (u32, u32, DXGI_FORMAT),
    texture: ID3D11Texture2D,
    view: Option<ID3D11VideoProcessorInputView>,
}

pub struct Panel {
    /// The library's reference to the panel, taken by `camera_target`.
    panel: Arc<PanelRef>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    video: Option<Video>,
    chain: IDXGISwapChain1,
    width: u32,
    height: u32,
    processor: Option<Processor>,
    input: Option<Input>,
    output: Option<ID3D11VideoProcessorOutputView>,
    /// Packed NV12 rows (planes that are not one block) or BGRA pixels (the CPU path), kept between frames.
    staging: Vec<u8>,
    scaler: Scaler,
}

// SAFETY: the presenter lives and dies on its capture thread; D3D11 devices are free-threaded.
unsafe impl Send for Panel {}

fn hr(context: &str) -> impl Fn(windows::core::Error) -> String + '_ {
    move |error| format!("{context}: {}", error.message())
}

fn device() -> Result<(ID3D11Device, ID3D11DeviceContext, bool), String> {
    let create = |flags: D3D11_CREATE_DEVICE_FLAG| {
        let mut device = None;
        let mut context = None;
        // SAFETY: out pointers for a new hardware device.
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                flags,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )
        }
        .ok()
        .and_then(|()| Some((device?, context?)))
    };
    if let Some((device, context)) =
        create(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
    {
        return Ok((device, context, true));
    }
    // No video processor on this adapter: the CPU draws every frame.
    create(D3D11_CREATE_DEVICE_BGRA_SUPPORT)
        .map(|(device, context)| (device, context, false))
        .ok_or_else(|| "D3D11CreateDevice failed".into())
}

impl Panel {
    pub fn new(spec: &TargetSpec, keep: Keep) -> Result<Panel, String> {
        let keep =
            keep.ok_or("no panel: the Tarve runtime has no tarve_surface_target (camera_init)")?;
        let panel = keep
            .downcast::<PanelRef>()
            .map_err(|_| "the surface's hold is not a panel")?;
        let (device, context, has_video) = device()?;
        let video = has_video
            .then(|| -> Option<Video> {
                Some(Video {
                    device: device.cast().ok()?,
                    context: context.cast().ok()?,
                    mirror: context.cast().ok(),
                })
            })
            .flatten();
        let (width, height) = (spec.width.max(1), spec.height.max(1));
        // SAFETY: DXGI calls on live objects.
        let chain = unsafe {
            let dxgi: IDXGIDevice = device.cast().map_err(hr("IDXGIDevice"))?;
            let factory: IDXGIFactory2 = dxgi
                .GetAdapter()
                .and_then(|adapter| adapter.GetParent())
                .map_err(hr("DXGI factory"))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width,
                Height: height,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            factory
                .CreateSwapChainForComposition(&device, &desc, None)
                .map_err(hr("CreateSwapChainForComposition"))?
        };
        // SAFETY: the panel `panel` holds.
        unsafe { set_swap_chain(panel.panel, chain.as_raw()) }
            .ok()
            .map_err(|error| format!("SetSwapChain: {}", error.message()))?;
        Ok(Panel {
            panel,
            device,
            context,
            video,
            chain,
            width,
            height,
            processor: None,
            input: None,
            output: None,
            staging: Vec::new(),
            scaler: Scaler::default(),
        })
    }

    /// The upload texture of `width`×`height` `format`, and its input view once the processor exists.
    fn input(
        &mut self,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
    ) -> Result<&mut Input, String> {
        if self
            .input
            .as_ref()
            .is_none_or(|input| input.key != (width, height, format))
        {
            self.input = None;
            // Only the video processor reads it: no bind flags, which every driver takes for an input
            // view (AMD and NVIDIA refuse one of a texture bound only as a shader resource).
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                ..Default::default()
            };
            let mut texture = None;
            // SAFETY: a new texture of this device.
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }
                .map_err(hr("camera texture"))?;
            self.input = Some(Input {
                key: (width, height, format),
                texture: texture.ok_or("no camera texture")?,
                view: None,
            });
        }
        Ok(self.input.as_mut().unwrap())
    }

    fn processor(&mut self, width: u32, height: u32, format: DXGI_FORMAT) -> Result<(), String> {
        let key = (width, height, format, self.width, self.height);
        if self
            .processor
            .as_ref()
            .is_some_and(|processor| processor.key == key)
        {
            return Ok(());
        }
        self.processor = None;
        self.output = None;
        if let Some(input) = self.input.as_mut() {
            input.view = None;
        }
        let video = self.video.as_ref().ok_or("no video processor")?;
        let desc = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: DXGI_RATIONAL {
                Numerator: 30,
                Denominator: 1,
            },
            InputWidth: width,
            InputHeight: height,
            OutputFrameRate: DXGI_RATIONAL {
                Numerator: 30,
                Denominator: 1,
            },
            OutputWidth: self.width,
            OutputHeight: self.height,
            Usage: D3D11_VIDEO_USAGE_OPTIMAL_SPEED,
        };
        // SAFETY: video processor objects of this device.
        unsafe {
            let enumerator = video
                .device
                .CreateVideoProcessorEnumerator(&desc)
                .map_err(hr("video processor"))?;
            let input = enumerator
                .CheckVideoProcessorFormat(format)
                .map_err(hr("video processor input"))?;
            let output = enumerator
                .CheckVideoProcessorFormat(DXGI_FORMAT_B8G8R8A8_UNORM)
                .map_err(hr("video processor output"))?;
            if input as i32 & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_INPUT.0 == 0
                || output as i32 & D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT_OUTPUT.0 == 0
            {
                return Err("the video processor does not convert this format".into());
            }
            let mut caps = D3D11_VIDEO_PROCESSOR_CAPS::default();
            enumerator
                .GetVideoProcessorCaps(&mut caps)
                .map_err(hr("video processor caps"))?;
            let processor = video
                .device
                .CreateVideoProcessor(&enumerator, 0)
                .map_err(hr("video processor"))?;
            self.processor = Some(Processor {
                key,
                enumerator,
                processor,
                rotation: caps.FeatureCaps & D3D11_VIDEO_PROCESSOR_FEATURE_CAPS_ROTATION.0 as u32
                    != 0,
            });
        }
        Ok(())
    }

    /// The frame's bytes as one NV12 or YUY2 block for `UpdateSubresource`: the camera's own buffer
    /// when its planes already are one, else packed into `staging`.
    fn upload(&mut self, image: &Image<'_>) -> Option<(DXGI_FORMAT, *const u8, u32)> {
        let rows = image.height as usize;
        match image.planes {
            Planes::Yuyv { data, stride } => Some((DXGI_FORMAT_YUY2, data.as_ptr(), stride as u32)),
            Planes::Nv12 {
                y,
                y_stride,
                uv,
                uv_stride,
            } => {
                // SAFETY: only compares addresses.
                let joined = y_stride == uv_stride
                    && unsafe { y.as_ptr().add(y_stride * rows) } == uv.as_ptr();
                if joined {
                    return Some((DXGI_FORMAT_NV12, y.as_ptr(), y_stride as u32));
                }
                let width = image.width as usize;
                let chroma_rows = rows.div_ceil(2);
                let row = width.next_multiple_of(2);
                self.staging.resize(row * (rows + chroma_rows), 0);
                for line in 0..rows {
                    self.staging[line * row..line * row + width]
                        .copy_from_slice(&y[line * y_stride..line * y_stride + width]);
                }
                for line in 0..chroma_rows {
                    let at = (rows + line) * row;
                    self.staging[at..at + row]
                        .copy_from_slice(&uv[line * uv_stride..line * uv_stride + row]);
                }
                Some((DXGI_FORMAT_NV12, self.staging.as_ptr(), row as u32))
            }
            _ => None,
        }
    }

    fn back_buffer(&self) -> Result<ID3D11Texture2D, String> {
        // SAFETY: buffer 0 of a flip-model chain is its current back buffer.
        unsafe { self.chain.GetBuffer::<ID3D11Texture2D>(0) }.map_err(hr("back buffer"))
    }

    fn gpu(&mut self, image: &Image<'_>, placement: Placement) -> Result<bool, String> {
        // A mirror with a quarter turn: whether the video processor flips before or after turning
        // is the driver's, so the CPU draws it.
        if self.video.is_none() || (placement.rotation != 0 && placement.mirror) {
            return Ok(false);
        }
        let (width, height) = (image.width, image.height);
        let format = match image.planes {
            Planes::Nv12 { .. } => DXGI_FORMAT_NV12,
            Planes::Yuyv { .. } => DXGI_FORMAT_YUY2,
            _ => return Ok(false),
        };
        if self.processor(width, height, format).is_err() {
            // This adapter's video processor does not take it: the CPU draws from now on.
            self.video = None;
            return Ok(false);
        }
        let processor = self.processor.as_ref().unwrap();
        if placement.rotation != 0 && !processor.rotation {
            return Ok(false);
        }
        let (processor, enumerator) = (processor.processor.clone(), processor.enumerator.clone());
        let Some((_, bytes, pitch)) = self.upload(image) else {
            return Ok(false);
        };
        let video = self.video.as_ref().unwrap();
        let (video_device, video_context, mirror_context) = (
            video.device.clone(),
            video.context.clone(),
            video.mirror.clone(),
        );
        let context = self.context.clone();
        let input = self.input(width, height, format)?;
        // SAFETY: `bytes` holds the frame's rows at `pitch` (both planes for NV12, one block).
        unsafe { context.UpdateSubresource(&input.texture, 0, None, bytes.cast(), pitch, 0) };
        if input.view.is_none() {
            let desc = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: 0,
                    },
                },
            };
            let mut view = None;
            // SAFETY: a view of this device's texture.
            unsafe {
                video_device.CreateVideoProcessorInputView(
                    &input.texture,
                    &enumerator,
                    &desc,
                    Some(&mut view),
                )
            }
            .map_err(hr("input view"))?;
            input.view = view;
        }
        let input_view = input.view.clone().ok_or("no input view")?;
        if self.output.is_none() {
            let desc = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
                ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPOV { MipSlice: 0 },
                },
            };
            let back = self.back_buffer()?;
            let mut view = None;
            // SAFETY: a view of the chain's back buffer.
            unsafe {
                video_device.CreateVideoProcessorOutputView(
                    &back,
                    &enumerator,
                    &desc,
                    Some(&mut view),
                )
            }
            .map_err(hr("output view"))?;
            self.output = view;
        }
        let output = self.output.clone().ok_or("no output view")?;
        let (source, dest) = rects(width, height, self.width, self.height, placement);
        let rotation = D3D11_VIDEO_PROCESSOR_ROTATION((placement.rotation / 90) as i32);
        let nominal = if image.range == Range::Full { 2 } else { 1 };
        // SAFETY: video processing on this device's objects.
        unsafe {
            video_context.VideoProcessorSetStreamFrameFormat(
                &processor,
                0,
                D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            );
            // BT.601, the camera's nominal range (bits 4-5); the output is full-range RGB.
            video_context.VideoProcessorSetStreamColorSpace(
                &processor,
                0,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE {
                    _bitfield: nominal << 4,
                },
            );
            video_context.VideoProcessorSetOutputColorSpace(
                &processor,
                &D3D11_VIDEO_PROCESSOR_COLOR_SPACE { _bitfield: 0 },
            );
            video_context.VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&source));
            video_context.VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&dest));
            video_context.VideoProcessorSetOutputTargetRect(&processor, false, None);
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
            video_context.VideoProcessorSetOutputBackgroundColor(&processor, false, &black);
            video_context.VideoProcessorSetStreamRotation(
                &processor,
                0,
                placement.rotation != 0,
                rotation,
            );
            if let Some(mirror) = &mirror_context {
                mirror.VideoProcessorSetStreamMirror(
                    &processor,
                    0,
                    placement.mirror,
                    placement.mirror,
                    false,
                );
            } else if placement.mirror {
                return Ok(false);
            }
            let stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(Some(input_view)),
                ..Default::default()
            };
            let mut streams = [stream];
            let result = video_context.VideoProcessorBlt(&processor, &output, 0, &streams);
            ManuallyDrop::drop(&mut streams[0].pInputSurface);
            result.map_err(hr("VideoProcessorBlt"))?;
        }
        Ok(true)
    }

    fn cpu(&mut self, image: &Image<'_>, placement: Placement) -> Result<(), String> {
        let stride = self.width as usize * 4;
        self.staging.resize(stride * self.height as usize, 0);
        let mut target = Target {
            data: &mut self.staging,
            width: self.width,
            height: self.height,
            stride,
            order: Order::Bgra,
        };
        self.scaler.draw(image, placement, &mut target);
        let back = self.back_buffer()?;
        // SAFETY: `staging` holds the back buffer's rows at `stride`.
        unsafe {
            self.context.UpdateSubresource(
                &back,
                0,
                None,
                self.staging.as_ptr().cast(),
                stride as u32,
                0,
            )
        };
        Ok(())
    }
}

/// The video processor's source rect (in the camera's picture) and dest rect (in the swap chain)
/// that place a `width`×`height` picture turned `placement.rotation` in `out_w`×`out_h`.
fn rects(width: u32, height: u32, out_w: u32, out_h: u32, placement: Placement) -> (RECT, RECT) {
    let turned = placement.rotation % 180 == 90;
    let (shown_w, shown_h) = if turned {
        (f64::from(height), f64::from(width))
    } else {
        (f64::from(width), f64::from(height))
    };
    let (ow, oh) = (f64::from(out_w), f64::from(out_h));
    let full = |w: f64, h: f64| RECT {
        left: 0,
        top: 0,
        right: w as i32,
        bottom: h as i32,
    };
    let centered = |w: f64, h: f64, inner_w: f64, inner_h: f64| {
        let (x, y) = (((w - inner_w) / 2.0).round(), ((h - inner_h) / 2.0).round());
        RECT {
            left: x as i32,
            top: y as i32,
            right: (x + inner_w.round()) as i32,
            bottom: (y + inner_h.round()) as i32,
        }
    };
    match placement.fit {
        Fit::Fill => (full(f64::from(width), f64::from(height)), full(ow, oh)),
        Fit::Contain => {
            let scale = (ow / shown_w).min(oh / shown_h);
            (
                full(f64::from(width), f64::from(height)),
                centered(ow, oh, shown_w * scale, shown_h * scale),
            )
        }
        Fit::Cover => {
            let scale = (ow / shown_w).max(oh / shown_h);
            let (visible_w, visible_h) = (ow / scale, oh / scale);
            let (source_w, source_h) = if turned {
                (visible_h, visible_w)
            } else {
                (visible_w, visible_h)
            };
            (
                centered(f64::from(width), f64::from(height), source_w, source_h),
                full(ow, oh),
            )
        }
    }
}

impl Presenter for Panel {
    fn present(&mut self, image: &Image<'_>, placement: Placement) -> Status {
        if !self.panel.live() {
            return Status::Gone;
        }
        let drawn = match self.gpu(image, placement) {
            Ok(true) => Ok(()),
            Ok(false) => self.cpu(image, placement),
            Err(message) => Err(message),
        };
        if let Err(message) = drawn {
            return Status::Failed(message);
        }
        // SAFETY: presenting this library's own chain; no wait for vsync (lowest latency).
        match unsafe { self.chain.Present(0, DXGI_PRESENT(0)) }.ok() {
            Ok(()) => Status::Shown,
            Err(error) => Status::Failed(format!("Present: {}", error.message())),
        }
    }

    fn resize(&mut self, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        if (width, height) == (self.width, self.height) {
            return;
        }
        self.output = None;
        self.processor = None;
        if let Some(input) = self.input.as_mut() {
            input.view = None;
        }
        // SAFETY: no view of the old buffers is left.
        if unsafe {
            self.chain.ResizeBuffers(
                0,
                width,
                height,
                DXGI_FORMAT_UNKNOWN,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        }
        .is_ok()
        {
            self.width = width;
            self.height = height;
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        // SAFETY: the panel `self.panel` holds until after this.
        let _ = unsafe { set_swap_chain(self.panel.panel, std::ptr::null_mut()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(rect: RECT) -> [i32; 4] {
        [rect.left, rect.top, rect.right, rect.bottom]
    }

    #[test]
    fn rects_cover_contain_and_fill() {
        let place = |fit, rotation| Placement {
            rotation,
            mirror: false,
            fit,
        };
        // 1280x720 into a 720x720 square: cover crops the middle, contain letterboxes.
        let (source, dest) = rects(1280, 720, 720, 720, place(Fit::Cover, 0));
        assert_eq!(
            (r(source), r(dest)),
            ([280, 0, 1000, 720], [0, 0, 720, 720])
        );
        let (source, dest) = rects(1280, 720, 720, 720, place(Fit::Contain, 0));
        assert_eq!(
            (r(source), r(dest)),
            ([0, 0, 1280, 720], [0, 158, 720, 563])
        );
        let (source, dest) = rects(1280, 720, 640, 480, place(Fit::Fill, 0));
        assert_eq!((r(source), r(dest)), ([0, 0, 1280, 720], [0, 0, 640, 480]));
        // Turned a quarter, a 1280x720 picture is 720 wide: covering 720x1280 takes all of it.
        let (source, dest) = rects(1280, 720, 720, 1280, place(Fit::Cover, 90));
        assert_eq!((r(source), r(dest)), ([0, 0, 1280, 720], [0, 0, 720, 1280]));
    }

    /// A window that closes takes its surfaces without `destroyed` events: the preview's next
    /// frame finds the surface gone instead of drawing into a swap chain nobody shows.
    #[test]
    fn a_preview_whose_window_closed_is_gone_at_its_next_frame() {
        use crate::session::TargetKind;
        use std::sync::atomic::{AtomicBool, AtomicI32, AtomicUsize, Ordering};
        // An `ISwapChainPanelNative` whose references are counted; the core holds one until the
        // window closes.
        static REFERENCES: AtomicI32 = AtomicI32::new(1);
        static PANEL: AtomicUsize = AtomicUsize::new(0);
        static CLOSED: AtomicBool = AtomicBool::new(false);
        unsafe extern "system" fn add_ref(_this: usize) -> u32 {
            (REFERENCES.fetch_add(1, Ordering::SeqCst) + 1) as u32
        }
        unsafe extern "system" fn release(_this: usize) -> u32 {
            (REFERENCES.fetch_sub(1, Ordering::SeqCst) - 1) as u32
        }
        unsafe extern "system" fn uncalled(_this: usize) -> u32 {
            0
        }
        unsafe extern "system" fn accept(_this: usize, _chain: *mut c_void) -> HRESULT {
            HRESULT(0)
        }
        /// The core's `tarve_surface_target`: a reference of the caller's own, null once the window closed.
        unsafe extern "C" fn target(_handle: u64) -> *mut c_void {
            if CLOSED.load(Ordering::SeqCst) {
                return std::ptr::null_mut();
            }
            let panel = PANEL.load(Ordering::SeqCst);
            // SAFETY: AddRef of the test's panel.
            unsafe { add_ref(panel) };
            panel as *mut c_void
        }
        let vtable = [
            uncalled as *const () as usize,
            add_ref as *const () as usize,
            release as *const () as usize,
            accept as *const () as usize,
        ];
        let panel = [vtable.as_ptr() as usize];
        PANEL.store(panel.as_ptr() as usize, Ordering::SeqCst);

        let spec = TargetSpec {
            kind: TargetKind::Panel,
            handle: 7,
            width: 64,
            height: 48,
            fit: Fit::Cover,
            mirror: Some(false),
        };
        let held = PanelRef::of_surface(target, 7).unwrap();
        let mut preview = Panel::new(&spec, Some(Arc::new(held))).unwrap();
        let pixels = vec![128u8; 64 * 48 * 4];
        let image = Image {
            width: 64,
            height: 48,
            planes: Planes::Bgrx {
                data: &pixels,
                stride: 64 * 4,
            },
            range: Range::Full,
        };
        let placement = Placement {
            rotation: 0,
            mirror: false,
            fit: Fit::Cover,
        };
        assert!(matches!(preview.present(&image, placement), Status::Shown));
        CLOSED.store(true, Ordering::SeqCst);
        assert!(matches!(preview.present(&image, placement), Status::Gone));
        drop(preview);
        assert_eq!(
            REFERENCES.load(Ordering::SeqCst),
            1,
            "every reference the preview took is released"
        );
    }
}

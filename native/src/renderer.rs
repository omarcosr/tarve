#[cfg(target_os = "windows")]
use crate::d3d11::{D3d11Error, D3d11Graphics};
use crate::{
    cpu_display::{
        CpuRecorder, DisplayList, ScrollBlit, ShadowCache, damage, merge_regions, scroll_damage,
    },
    paint::CpuCachedImage,
    protocol::RendererPreference,
};
#[cfg(not(target_os = "android"))]
use softbuffer::{Context as SoftContext, Surface as SoftSurface};
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::{Arc, Mutex},
};
use vello::Scene;
#[cfg(feature = "vello-gpu")]
use vello::{AaConfig, RenderParams, Renderer, wgpu};
use vello_cpu::{PixmapMut, RenderContext as CpuRenderContext, Resources as CpuResources};
use winit::window::Window;
#[cfg(test)]
mod cells_probe;
mod cpu_raster;
mod cpu_worker;
#[cfg(all(test, target_os = "windows"))]
pub(crate) use cpu_worker::{CHECKED_REDRAWS, NEW_FRAMES, PANIC_BACKGROUND, PANICS_LEFT};
#[cfg(feature = "vello-gpu")]
mod glass_gpu;
#[cfg(test)]
mod glass_probe;
#[cfg(feature = "vello-gpu")]
mod gpu_report;
#[cfg(all(test, feature = "vello-gpu"))]
pub(crate) mod occlusion_tests;
#[cfg(feature = "vello-gpu")]
mod pipeline_cache;
mod pixels;
#[cfg(feature = "vello-gpu")]
mod readback;
mod resolution;
#[cfg(test)]
mod scroll_tests;
use cpu_raster::{
    CpuFrame, check_partial_redraw, cpu_damage_check, cpu_redraw_region, rasterize_cpu_region,
};
use pixels::{flatten_rgba_bytes, flatten_rgba_for_softbuffer, pack_premultiplied_for_softbuffer};
use resolution::cpu_render_settings;
pub(crate) use resolution::{render_scale, scaled_size};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PresentResult {
    Presented,
    /// A frame already counted as presented reached the window (the CPU renderer's raster
    /// thread finished it).
    Shown,
    RetryNow,
    RetryLater,
    Occluded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceIssue {
    Timeout,
    Occluded,
    Outdated,
    Lost,
    Validation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceRecoveryAction {
    RetryLater,
    SuspendPresentation,
    Reconfigure,
    RecreateSurface,
    Fatal,
}

pub(crate) fn surface_recovery_action(issue: SurfaceIssue) -> SurfaceRecoveryAction {
    match issue {
        SurfaceIssue::Timeout => SurfaceRecoveryAction::RetryLater,
        SurfaceIssue::Occluded => SurfaceRecoveryAction::SuspendPresentation,
        SurfaceIssue::Outdated => SurfaceRecoveryAction::Reconfigure,
        SurfaceIssue::Lost => SurfaceRecoveryAction::RecreateSurface,
        SurfaceIssue::Validation => SurfaceRecoveryAction::Fatal,
    }
}

pub(crate) fn surface_failure_threshold(issue: SurfaceIssue) -> Option<u16> {
    match issue {
        SurfaceIssue::Lost => Some(2),
        SurfaceIssue::Outdated => Some(8),
        SurfaceIssue::Timeout => Some(120),
        SurfaceIssue::Occluded | SurfaceIssue::Validation => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GraphicsFaultKind {
    DeviceLost,
    OutOfMemory,
    Internal,
    Validation,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GraphicsFault {
    pub kind: GraphicsFaultKind,
    pub message: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RenderError {
    RecoverDevice(String),
    Fatal(String),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum CaptureError {
    RecoverDevice(String),
    FatalGpu(String),
    Request(String),
}

impl CaptureError {
    pub(crate) fn message(&self) -> &str {
        match self {
            Self::RecoverDevice(message) | Self::FatalGpu(message) | Self::Request(message) => {
                message
            }
        }
    }
}

#[cfg(feature = "vello-gpu")]
fn classify_vello_error(error: vello::Error) -> RenderError {
    match error {
        vello::Error::WgpuErrorFromScope(wgpu::Error::Internal { .. }) => {
            RenderError::RecoverDevice(error.to_string())
        }
        vello::Error::WgpuErrorFromScope(wgpu::Error::OutOfMemory { .. })
        | vello::Error::WgpuErrorFromScope(wgpu::Error::Validation { .. }) => {
            RenderError::Fatal(error.to_string())
        }
        _ => RenderError::Fatal(error.to_string()),
    }
}

#[cfg(target_os = "windows")]
fn classify_d3d11_render_error(error: D3d11Error) -> RenderError {
    match error {
        D3d11Error::RecoverDevice(message) => RenderError::RecoverDevice(message),
        D3d11Error::FatalGpu(message) | D3d11Error::Request(message) => RenderError::Fatal(message),
    }
}

#[cfg(target_os = "windows")]
fn classify_d3d11_capture_error(error: D3d11Error) -> CaptureError {
    match error {
        D3d11Error::RecoverDevice(message) => CaptureError::RecoverDevice(message),
        D3d11Error::FatalGpu(message) => CaptureError::FatalGpu(message),
        D3d11Error::Request(message) => CaptureError::Request(message),
    }
}

#[derive(Default)]
struct GraphicsSignals {
    fault: Mutex<Option<GraphicsFault>>,
}

impl GraphicsSignals {
    fn priority(kind: GraphicsFaultKind) -> u8 {
        match kind {
            GraphicsFaultKind::OutOfMemory => 5,
            GraphicsFaultKind::Validation => 4,
            GraphicsFaultKind::DeviceLost => 3,
            GraphicsFaultKind::Internal => 2,
        }
    }

    fn record(&self, fault: GraphicsFault) {
        let mut slot = self
            .fault
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let replace = slot
            .as_ref()
            .is_none_or(|current| Self::priority(fault.kind) > Self::priority(current.kind));
        if replace {
            *slot = Some(fault);
        }
    }

    fn take(&self) -> Option<GraphicsFault> {
        self.fault
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .take()
    }
}

#[cfg(feature = "vello-gpu")]
struct GpuGraphics {
    // Keep surface before instance so it is dropped first.
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    target_texture: wgpu::Texture,
    target_view: wgpu::TextureView,
    blitter: wgpu::util::TextureBlitter,
    renderer: Renderer,
    device: wgpu::Device,
    queue: wgpu::Queue,
    _instance: wgpu::Instance,
    /// `<scene>`s render on this adapter's device too (src/scene3d.rs).
    #[cfg_attr(not(feature = "scene3d"), allow(dead_code))]
    adapter: wgpu::Adapter,
    window: Arc<Window>,
    /// Owned only here: the device's fault callbacks hold them weakly (`watch_faults`).
    signals: Arc<GraphicsSignals>,
    backend: wgpu::Backend,
    surface_failure_streak: u16,
    /// The surface composes alpha: the window shows what is behind it.
    transparent: bool,
    glass: glass_gpu::GlassGpu,
}

#[cfg(feature = "vello-gpu")]
fn supports_vello_float16_packing(
    features: wgpu::Features,
    downlevel: wgpu::DownlevelFlags,
) -> bool {
    features.contains(wgpu::Features::SHADER_F16)
        || downlevel.contains(wgpu::DownlevelFlags::SHADER_F16_IN_F32)
}

#[cfg(feature = "vello-gpu")]
impl GpuGraphics {
    fn new_with_backends(
        window: Arc<Window>,
        backends: Option<wgpu::Backends>,
        transparent: bool,
    ) -> Result<Self, String> {
        let backends = backends.unwrap_or_else(|| wgpu::Backends::from_env().unwrap_or_default());
        #[cfg(target_os = "windows")]
        let _system_libraries = crate::system_dll::WgpuLibraries::hold(backends);
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            display: None,
            backends,
            flags: wgpu::InstanceFlags::from_build_config().with_env(),
            memory_budget_thresholds: wgpu::MemoryBudgetThresholds::default(),
            backend_options: wgpu::BackendOptions::from_env_or_default(),
        });
        let size = window.inner_size();
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| e.to_string())?;
        let adapter = pollster::block_on(wgpu::util::initialize_adapter_from_env_or_default(
            &instance,
            Some(&surface),
        ))
        .map_err(|e| e.to_string())?;
        let adapter_features = adapter.features();
        let downlevel = adapter.get_downlevel_capabilities();
        if !supports_vello_float16_packing(adapter_features, downlevel.flags) {
            let info = adapter.get_info();
            return Err(format!(
                "Vello GPU renderer is unsupported by {} ({:?}): the adapter exposes neither SHADER_F16 nor SHADER_F16_IN_F32",
                info.name, info.backend
            ));
        }
        let optional_features = wgpu::Features::CLEAR_TEXTURE
            | wgpu::Features::PIPELINE_CACHE
            | wgpu::Features::SHADER_F16;
        #[cfg(feature = "scene3d")]
        let optional_features = optional_features | crate::scene3d::SCENE_FEATURES;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: None,
            required_features: adapter_features & optional_features,
            required_limits: wgpu::Limits::default(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let signals = Arc::new(GraphicsSignals::default());
        watch_faults(&device, &signals, &window);
        let capabilities = surface.get_capabilities(&adapter);
        let (alpha_mode, premultiply) = surface_alpha(&capabilities.alpha_modes, transparent);
        let backend = adapter.get_info().backend;
        let format = capabilities
            .formats
            .into_iter()
            .find(|format| {
                matches!(
                    format,
                    wgpu::TextureFormat::Rgba8Unorm | wgpu::TextureFormat::Bgra8Unorm
                )
            })
            .ok_or("No supported surface format")?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: scaled_size(size.width, size.height, window.scale_factor())
                .0
                .max(1),
            height: scaled_size(size.width, size.height, window.scale_factor())
                .1
                .max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
            color_space: wgpu::SurfaceColorSpace::Auto,
        };
        let (target_texture, target_view) = create_targets(config.width, config.height, &device);
        let blitter = if premultiply {
            // Vello stores straight alpha; the copy premultiplies it for the compositor.
            wgpu::util::TextureBlitterBuilder::new(&device, format)
                .blend_state(wgpu::BlendState {
                    color: wgpu::BlendComponent {
                        src_factor: wgpu::BlendFactor::SrcAlpha,
                        dst_factor: wgpu::BlendFactor::Zero,
                        operation: wgpu::BlendOperation::Add,
                    },
                    alpha: wgpu::BlendComponent::REPLACE,
                })
                .build()
        } else {
            wgpu::util::TextureBlitter::new(&device, format)
        };
        surface.configure(&device, &config);
        let renderer = pipeline_cache::vello_renderer(&device, &adapter.get_info())?;
        Ok(Self {
            surface,
            config,
            target_texture,
            target_view,
            blitter,
            renderer,
            device,
            queue,
            _instance: instance,
            adapter,
            window,
            signals,
            backend,
            surface_failure_streak: 0,
            transparent: alpha_mode != wgpu::CompositeAlphaMode::Auto,
            glass: Default::default(),
        })
    }
}

/// What a graphics fault wakes to be handled.
#[cfg(feature = "vello-gpu")]
trait Wake: Send + Sync + 'static {
    fn wake(&self);
}

#[cfg(feature = "vello-gpu")]
impl Wake for Window {
    fn wake(&self) {
        self.request_redraw();
    }
}

/// Device losses and uncaptured errors become the window's graphics faults (`take_fault`).
/// Installed again after another user of the device (a `<scene>`'s Bevy) put in its own.
/// They hold `signals` weakly: once the renderer lets go of them (it is dropped), the device's
/// end is tarve's own teardown, not a fault.
#[cfg(feature = "vello-gpu")]
fn watch_faults(device: &wgpu::Device, signals: &Arc<GraphicsSignals>, window: &Arc<impl Wake>) {
    let lost_signals = Arc::downgrade(signals);
    let lost_window = window.clone();
    // Whatever the reason: a loss the callback in before this one heard is told again here
    // as `Destroyed`.
    device.set_device_lost_callback(move |reason, message| {
        let Some(signals) = lost_signals.upgrade() else {
            return;
        };
        signals.record(GraphicsFault {
            kind: GraphicsFaultKind::DeviceLost,
            message: if message.is_empty() {
                format!("GPU device lost: {reason:?}")
            } else {
                format!("GPU device lost ({reason:?}): {message}")
            },
        });
        lost_window.wake();
    });
    let error_signals = Arc::downgrade(signals);
    let error_window = window.clone();
    device.on_uncaptured_error(Arc::new(move |error| {
        let Some(signals) = error_signals.upgrade() else {
            return;
        };
        let kind = match &error {
            wgpu::Error::OutOfMemory { .. } => GraphicsFaultKind::OutOfMemory,
            wgpu::Error::Internal { .. } => GraphicsFaultKind::Internal,
            wgpu::Error::Validation { .. } => GraphicsFaultKind::Validation,
        };
        signals.record(GraphicsFault {
            kind,
            message: format!("Uncaptured GPU error: {error}"),
        });
        error_window.wake();
    }));
}

#[cfg(feature = "vello-gpu")]
impl GpuGraphics {
    pub(crate) fn take_fault(&self) -> Option<GraphicsFault> {
        self.signals.take()
    }
    pub(crate) fn backend(&self) -> wgpu::Backend {
        self.backend
    }
    fn reconfigure_surface(&mut self) {
        self.surface.configure(&self.device, &self.config);
    }
    fn recreate_surface(&mut self) -> Result<(), String> {
        let surface = self
            ._instance
            .create_surface(self.window.clone())
            .map_err(|error| error.to_string())?;
        // On DX12 flip-model swapchains, only one configured swapchain may target an HWND.
        // Replace first so the old surface/swapchain is dropped before configuring the new one.
        self.surface = surface;
        self.surface.configure(&self.device, &self.config);
        Ok(())
    }
    fn recover_surface_issue(&mut self, issue: SurfaceIssue) -> Result<PresentResult, RenderError> {
        if let Some(threshold) = surface_failure_threshold(issue) {
            self.surface_failure_streak = self.surface_failure_streak.saturating_add(1);
            if self.surface_failure_streak >= threshold {
                return Err(RenderError::RecoverDevice(format!(
                    "Surface remained unhealthy after {} consecutive presentation failures ({issue:?})",
                    self.surface_failure_streak
                )));
            }
        }
        match surface_recovery_action(issue) {
            SurfaceRecoveryAction::RetryLater => Ok(PresentResult::RetryLater),
            SurfaceRecoveryAction::SuspendPresentation => Ok(PresentResult::Occluded),
            SurfaceRecoveryAction::Reconfigure => {
                self.reconfigure_surface();
                Ok(PresentResult::RetryNow)
            }
            SurfaceRecoveryAction::RecreateSurface => {
                self.recreate_surface().map_err(|error| {
                    RenderError::RecoverDevice(format!("Could not recreate surface: {error}"))
                })?;
                Ok(PresentResult::RetryNow)
            }
            SurfaceRecoveryAction::Fatal => Err(RenderError::Fatal(
                "Surface acquisition failed validation".into(),
            )),
        }
    }
    pub fn resize(&mut self, width: u32, height: u32) -> bool {
        let (width, height) = scaled_size(width, height, self.window.scale_factor());
        if width > 0 && height > 0 && (self.config.width != width || self.config.height != height) {
            (self.target_texture, self.target_view) = create_targets(width, height, &self.device);
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
            return true;
        }
        false
    }
    pub fn render(
        &mut self,
        scene: &Scene,
        glass: Option<&crate::glass::GlassFrame>,
        background: vello::peniko::Color,
    ) -> Result<PresentResult, RenderError> {
        let (frame, suboptimal) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => (frame, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
            wgpu::CurrentSurfaceTexture::Outdated => {
                return self.recover_surface_issue(SurfaceIssue::Outdated);
            }
            wgpu::CurrentSurfaceTexture::Timeout => {
                return self.recover_surface_issue(SurfaceIssue::Timeout);
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                return self.recover_surface_issue(SurfaceIssue::Occluded);
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                return self.recover_surface_issue(SurfaceIssue::Lost);
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return self.recover_surface_issue(SurfaceIssue::Validation);
            }
        };
        if let Err(error) = self
            .glass
            .prepare(
                &self.device,
                &self.queue,
                &mut self.renderer,
                glass,
                background,
            )
            .and_then(|()| {
                self.renderer.render_to_texture(
                    &self.device,
                    &self.queue,
                    scene,
                    &self.target_view,
                    &RenderParams {
                        base_color: background,
                        width: self.config.width,
                        height: self.config.height,
                        antialiasing_method: AaConfig::Area,
                    },
                )
            })
        {
            return Err(classify_vello_error(error));
        }
        let view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());
        self.blitter
            .copy(&self.device, &mut encoder, &self.target_view, &view);
        self.queue.submit([encoder.finish()]);
        self.queue.present(frame);
        self.surface_failure_streak = 0;
        gpu_report::log(&self.device);
        if suboptimal {
            self.reconfigure_surface();
        }
        Ok(PresentResult::Presented)
    }
    /// Render the same display list to a readable GPU texture for reproducible visual QA.
    pub fn capture(
        &mut self,
        scene: &Scene,
        glass: Option<&crate::glass::GlassFrame>,
        background: vello::peniko::Color,
        path: &str,
    ) -> Result<(), CaptureError> {
        self.glass
            .prepare(
                &self.device,
                &self.queue,
                &mut self.renderer,
                glass,
                background,
            )
            .map_err(|error| CaptureError::Request(error.to_string()))?;
        let (width, height) = (self.config.width, self.config.height);
        let pixels = readback::render(
            &self.device,
            &self.queue,
            &mut self.renderer,
            scene,
            &RenderParams {
                base_color: background,
                width,
                height,
                antialiasing_method: AaConfig::Area,
            },
        )?;
        crate::image_codecs::save_capture(path, &pixels, width, height)
            .map_err(CaptureError::Request)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RendererBackend {
    #[cfg(target_os = "windows")]
    D3d11,
    #[cfg(feature = "vello-gpu")]
    Gpu(wgpu::Backend),
    Cpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResolvedRenderer {
    Gpu,
    Cpu,
}

fn renderer_from_env(value: Option<&std::ffi::OsStr>) -> Result<ResolvedRenderer, String> {
    let Some(value) = value else {
        return Ok(ResolvedRenderer::Gpu);
    };
    match value.to_string_lossy().trim().to_ascii_lowercase().as_str() {
        "" | "gpu" | "vello" => Ok(ResolvedRenderer::Gpu),
        "cpu" | "software" | "softbuffer" => Ok(ResolvedRenderer::Cpu),
        other => Err(format!(
            "Unsupported TARVE_RENDERER '{other}'; expected 'gpu' or 'cpu'"
        )),
    }
}

/// Starts GPU device creation early when the app will use the default
/// Windows GPU path.
pub(crate) fn prewarm(preference: RendererPreference) {
    #[cfg(target_os = "windows")]
    if std::env::var_os("WGPU_BACKEND").is_none()
        && matches!(
            resolve_renderer(preference, std::env::var_os("TARVE_RENDERER").as_deref()),
            Ok(ResolvedRenderer::Gpu)
        )
    {
        crate::d3d11::prewarm_device();
    }
    #[cfg(not(target_os = "windows"))]
    let _ = preference;
}
fn resolve_renderer(
    preference: RendererPreference,
    env: Option<&std::ffi::OsStr>,
) -> Result<ResolvedRenderer, String> {
    match preference {
        RendererPreference::Gpu => Ok(ResolvedRenderer::Gpu),
        RendererPreference::Cpu => Ok(ResolvedRenderer::Cpu),
        RendererPreference::Auto => renderer_from_env(env),
    }
}

const VELLO_UNSUPPORTED_ADAPTER_ERROR: &str = "Vello GPU renderer is unsupported by";

fn should_fallback_to_cpu(
    preference: RendererPreference,
    renderer_env: Option<&std::ffi::OsStr>,
    wgpu_backend_explicit: bool,
    gpu_error: &str,
) -> bool {
    if preference == RendererPreference::Auto && renderer_env.is_none() {
        return true;
    }

    // `renderer: "gpu"` is a GPU preference for applications, but an adapter that
    // cannot compile Vello's required shaders must not make the whole application
    // unusable when the CPU renderer is available. Keep an explicit WGPU backend
    // strict so diagnostics and backend-specific smoke tests still fail loudly.
    preference == RendererPreference::Gpu
        && !wgpu_backend_explicit
        && gpu_error.contains(VELLO_UNSUPPORTED_ADAPTER_ERROR)
}

/// The surface alpha mode for a window, and whether Vello's straight-alpha output
/// must be premultiplied on its way there. Opaque unless the window is transparent
/// and the compositor takes alpha (wgpu's DX12 window swap chains never do).
#[cfg(feature = "vello-gpu")]
fn surface_alpha(
    modes: &[wgpu::CompositeAlphaMode],
    transparent: bool,
) -> (wgpu::CompositeAlphaMode, bool) {
    use wgpu::CompositeAlphaMode::{Auto, Inherit, PostMultiplied, PreMultiplied};
    if !transparent {
        (Auto, false)
    } else if modes.contains(&PreMultiplied) {
        (PreMultiplied, true)
    } else if modes.contains(&PostMultiplied) {
        // Core Animation composes a layer as premultiplied, whatever wgpu calls it.
        (PostMultiplied, cfg!(target_os = "macos"))
    } else if modes.contains(&Inherit) {
        (Inherit, true)
    } else {
        (Auto, false)
    }
}

/// Whether softbuffer's pixels reach the compositor with their alpha byte: GDI
/// into a DWM window that blurs nothing behind (Windows) and 32-bit X11 visuals.
/// Elsewhere (Wayland, macOS) softbuffer presents opaque pixels.
fn softbuffer_alpha(window: &Window) -> bool {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    cfg!(target_os = "windows")
        || window.window_handle().is_ok_and(|handle| {
            matches!(
                handle.as_raw(),
                RawWindowHandle::Xlib(_) | RawWindowHandle::Xcb(_)
            )
        })
}

struct CpuGraphics {
    /// The raster thread, with the rasterizer and the retained frame. Dropped first: on Windows it
    /// may be drawing into the surface's bitmap.
    worker: cpu_worker::CpuWorker,
    #[cfg(not(target_os = "android"))]
    _soft_context: SoftContext<Arc<Window>>,
    #[cfg(not(target_os = "android"))]
    surface: SoftSurface<Arc<Window>, Arc<Window>>,
    #[cfg(target_os = "android")]
    surface: crate::android::cpu_surface::CpuSurface,
    images: HashMap<String, CpuCachedImage>,
    width: u32,
    height: u32,
    prepared: bool,
    /// The recorded frame, and the region that differs from what the raster thread drew.
    list: Option<Arc<DisplayList>>,
    damage: CpuDamage,
    /// Scrolled containers' pixels to move in the retained frame before `damage` is drawn.
    blits: Vec<ScrollBlit>,
    /// What the retained frame was drawn for.
    frame_background: Option<[u8; 4]>,
    frame_size: (u16, u16),
    /// The part of the retained frame drawn since it was last presented.
    unshown: Option<vello::kurbo::Rect>,
    /// Frames shown so far: the first one is rasterized before it is presented.
    shown: u64,
    /// Pixels carry premultiplied alpha for a transparent window.
    alpha: bool,
    /// Device pixels per CSS px of the prepared frame (for the glass backdrop's resolution).
    scale: f64,
}

/// What of the retained frame must be rasterized again.
#[derive(Clone, Debug, PartialEq)]
enum CpuDamage {
    None,
    Regions(Vec<vello::kurbo::Rect>),
    Full,
}

impl CpuDamage {
    fn add(self, other: CpuDamage) -> CpuDamage {
        match (self, other) {
            (CpuDamage::Full, _) | (_, CpuDamage::Full) => CpuDamage::Full,
            (CpuDamage::None, other) | (other, CpuDamage::None) => other,
            (CpuDamage::Regions(mut a), CpuDamage::Regions(b)) => {
                a.extend(b);
                CpuDamage::Regions(a)
            }
        }
    }
}

/// Windows: the surface's bitmap at `width` × `height` (made anew when the size changed), which
/// the raster thread draws the frame into.
#[cfg(target_os = "windows")]
fn frame_target(
    surface: &mut SoftSurface<Arc<Window>, Arc<Window>>,
    (width, height): (u16, u16),
) -> Result<cpu_worker::FrameTarget, String> {
    surface
        .resize(
            NonZeroU32::new(u32::from(width)).unwrap(),
            NonZeroU32::new(u32::from(height)).unwrap(),
        )
        .map_err(|error| format!("Softbuffer resize failed: {error}"))?;
    let mut buffer = surface
        .buffer_mut()
        .map_err(|error| format!("Softbuffer buffer failed: {error}"))?;
    Ok(cpu_worker::FrameTarget {
        pixels: buffer.as_mut_ptr(),
        len: buffer.len(),
    })
}

impl CpuGraphics {
    fn dimensions(width: u32, height: u32) -> Result<(u16, u16), String> {
        let width = u16::try_from(width.max(1))
            .map_err(|_| format!("CPU renderer width {width} exceeds vello_cpu limit"))?;
        let height = u16::try_from(height.max(1))
            .map_err(|_| format!("CPU renderer height {height} exceeds vello_cpu limit"))?;
        Ok((width, height))
    }

    fn new(window: Arc<Window>, transparent: bool) -> Result<Self, String> {
        let size = window.inner_size();
        let (width, height) = Self::dimensions(size.width, size.height)?;
        let alpha = transparent && softbuffer_alpha(&window);
        #[cfg(not(target_os = "android"))]
        let soft_context = SoftContext::new(window.clone()).map_err(|error| error.to_string())?;
        #[cfg(not(target_os = "android"))]
        let surface =
            SoftSurface::new(&soft_context, window.clone()).map_err(|error| error.to_string())?;
        #[cfg(target_os = "android")]
        let surface = crate::android::cpu_surface::CpuSurface::new(&window)?;
        // Made as the window opens, so that its pages are committed (on the raster thread) before
        // the first frame draws into it.
        #[cfg(target_os = "windows")]
        let mut surface = surface;
        #[cfg(target_os = "windows")]
        let target = frame_target(&mut surface, (width, height))?;
        // A finished frame asks for a redraw, which presents it.
        let wake = Arc::downgrade(&window);
        let worker = cpu_worker::CpuWorker::new(
            (width, height),
            #[cfg(target_os = "windows")]
            target,
            move || {
                crate::window_ext::request_redraw(&wake);
            },
        )?;
        Ok(Self {
            worker,
            #[cfg(not(target_os = "android"))]
            _soft_context: soft_context,
            surface,
            images: HashMap::new(),
            width: u32::from(width),
            height: u32::from(height),
            prepared: false,
            list: None,
            damage: CpuDamage::Full,
            blits: Vec::new(),
            frame_background: None,
            frame_size: (0, 0),
            unshown: None,
            shown: 0,
            alpha,
            scale: 1.0,
        })
    }

    fn prepare(
        &mut self,
        width: u32,
        height: u32,
        scale: f64,
        paint: impl FnOnce(&mut CpuRecorder<'_>),
    ) -> Result<(), String> {
        self.scale = scale;
        let (cpu_width, cpu_height) = Self::dimensions(width, height)?;
        let resized = self.width != u32::from(cpu_width) || self.height != u32::from(cpu_height);
        self.width = u32::from(cpu_width);
        self.height = u32::from(cpu_height);
        let list = {
            let mut recorder = CpuRecorder::after(&mut self.images, self.list.as_deref());
            paint(&mut recorder);
            recorder.finish()
        };
        #[expect(clippy::print_stderr, reason = "the display-list dump goes to stderr")]
        if crate::paint::display_list::dump_requested() {
            eprintln!(
                "[display-list] frame {width}x{height} @{scale}\n{}",
                list.snapshot()
            );
        }
        let changed = match &self.list {
            Some(previous) if !resized => match scroll_damage(previous, &list) {
                // Scrolled containers move the pixels drawn before; what an earlier prepare
                // left to draw there moves along.
                Some((blits, regions)) if self.damage != CpuDamage::Full => {
                    if let CpuDamage::Regions(pending) = &mut self.damage {
                        for blit in &blits {
                            let carried: Vec<_> = pending
                                .iter()
                                .filter_map(|rect| blit.carry(*rect))
                                .collect();
                            pending.extend(carried);
                        }
                    }
                    self.blits.extend(blits);
                    CpuDamage::Regions(regions)
                }
                Some(_) => CpuDamage::Full,
                None => {
                    let rects = damage(previous, &list);
                    if rects.is_empty() {
                        CpuDamage::None
                    } else {
                        CpuDamage::Regions(rects)
                    }
                }
            },
            _ => CpuDamage::Full,
        };
        self.damage = std::mem::replace(&mut self.damage, CpuDamage::None).add(changed);
        if self.damage == CpuDamage::Full {
            self.blits.clear();
        }
        self.list = Some(Arc::new(list));
        self.prepared = true;
        Ok(())
    }

    fn resize(&mut self, width: u32, height: u32) -> bool {
        if width == 0 || height == 0 || (self.width == width && self.height == height) {
            return false;
        }
        self.width = width;
        self.height = height;
        self.prepared = false;
        self.damage = CpuDamage::Full;
        self.blits.clear();
        true
    }

    /// Waits for the frame on the raster thread, if any, and notes what it drew.
    fn settle(&mut self) -> Result<(), RenderError> {
        if let Some(region) = self.worker.settle()? {
            self.unshown = Some(self.unshown.map_or(region, |shown| shown.union(region)));
        }
        Ok(())
    }

    /// Presents what the raster thread drew since the last time (`all`: the whole frame); on all
    /// but Windows, where it drew into the surface's bitmap, it copies that to the surface first.
    /// False when there was nothing to show.
    fn show(&mut self, all: bool) -> Result<bool, RenderError> {
        let Some(unshown) = self
            .unshown
            .take()
            .or_else(|| all.then_some(vello::kurbo::Rect::ZERO))
        else {
            return Ok(false);
        };
        let raster = self
            .worker
            .raster
            .lock()
            .map_err(|_| RenderError::Fatal("CPU raster state poisoned".into()))?;
        let (width, height) = raster.size;
        if width == 0 || height == 0 {
            return Ok(false);
        }
        let full = vello::kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        #[cfg(target_os = "windows")]
        let (buffer, copied) = {
            drop(raster);
            let buffer = self.surface.buffer_mut().map_err(|error| {
                RenderError::Fatal(format!("Softbuffer buffer failed: {error}"))
            })?;
            (buffer, unshown.intersect(full))
        };
        #[cfg(not(target_os = "windows"))]
        let (buffer, copied) = {
            self.surface
                .resize(
                    NonZeroU32::new(u32::from(width)).unwrap(),
                    NonZeroU32::new(u32::from(height)).unwrap(),
                )
                .map_err(|error| {
                    RenderError::Fatal(format!("Softbuffer resize failed: {error}"))
                })?;
            let mut buffer = self.surface.buffer_mut().map_err(|error| {
                RenderError::Fatal(format!("Softbuffer buffer failed: {error}"))
            })?;
            let frame_width = usize::from(width);
            let frame_height = usize::from(height);
            // At age 1 the back buffer holds the last presented frame: only what changed is copied.
            let copied = if buffer.age() != 1 || buffer.len() != raster.pixels.len() {
                full
            } else {
                unshown.intersect(full)
            };
            let (x0, x1) = (copied.x0 as usize, (copied.x1 as usize).min(frame_width));
            for row in copied.y0 as usize..(copied.y1 as usize).min(frame_height) {
                let range = row * frame_width + x0..row * frame_width + x1;
                buffer[range.clone()].copy_from_slice(&raster.pixels[range]);
            }
            drop(raster);
            (buffer, copied)
        };
        let region = if all { full } else { copied };
        let presented = if region == full {
            buffer.present()
        } else {
            buffer.present_with_damage(&[softbuffer::Rect {
                x: region.x0 as u32,
                y: region.y0 as u32,
                width: NonZeroU32::new((region.x1 - region.x0) as u32).unwrap_or(NonZeroU32::MIN),
                height: NonZeroU32::new((region.y1 - region.y0) as u32).unwrap_or(NonZeroU32::MIN),
            }])
        };
        presented
            .map_err(|error| RenderError::Fatal(format!("Softbuffer present failed: {error}")))?;
        // The raster thread draws into the bitmap next: GDI's copy of it must be done by then.
        // SAFETY: no arguments; flushes this thread's GDI batch.
        #[cfg(target_os = "windows")]
        unsafe {
            windows_sys::Win32::Graphics::Gdi::GdiFlush();
        }
        self.shown += 1;
        Ok(true)
    }

    /// Hands what the last prepare changed to the raster thread, and presents the frame it
    /// drew before (`Shown`: a frame already counted reached the window). A redraw with
    /// nothing new presents the retained frame again. The first frame, and every frame under
    /// TARVE_CPU_PIPELINE=0, is rasterized and presented before this returns.
    fn render(&mut self, background: vello::peniko::Color) -> Result<PresentResult, RenderError> {
        if !self.prepared {
            return Err(RenderError::Fatal(
                "CPU renderer frame was not prepared before presentation".into(),
            ));
        }
        let (width, height) =
            Self::dimensions(self.width, self.height).map_err(RenderError::Fatal)?;
        let background_bytes = background.to_rgba8().to_u8_array();
        let full = vello::kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
        self.settle()?;
        let mut damage = std::mem::replace(&mut self.damage, CpuDamage::None);
        let mut blits = std::mem::take(&mut self.blits);
        // A frame with glass redraws only its damage when its backdrop is unchanged; the
        // raster thread, which holds that backdrop, draws it whole otherwise (cpu_worker.rs).
        if self.frame_background != Some(background_bytes) || self.frame_size != (width, height) {
            damage = CpuDamage::Full;
        }
        let mut regions = match damage {
            CpuDamage::None => Vec::new(),
            CpuDamage::Full => vec![full],
            CpuDamage::Regions(rects) => merge_regions(rects)
                .into_iter()
                .map(|rect| cpu_redraw_region(rect, self.width, self.height))
                .collect(),
        };
        // Several passes over most of the frame cost more than one over all of it.
        let area: f64 = regions.iter().map(|rect| rect.area()).sum();
        if regions.contains(&full) || area >= full.area() * 0.6 {
            regions = vec![full];
        }
        if regions == [full] {
            blits.clear();
        }
        let showed = self.show(false)?;
        let job = match self.list.clone() {
            Some(list) if !regions.is_empty() || !blits.is_empty() => Some(cpu_worker::CpuJob {
                list,
                regions,
                blits,
                size: (width, height),
                background,
                alpha: self.alpha,
                scale: self.scale,
                // After the frame before it was presented: a new size makes a new bitmap.
                #[cfg(target_os = "windows")]
                target: frame_target(&mut self.surface, (width, height))
                    .map_err(RenderError::Fatal)?,
            }),
            _ => None,
        };
        self.frame_background = Some(background_bytes);
        self.frame_size = (width, height);
        let Some(job) = job else {
            if showed {
                return Ok(PresentResult::Shown);
            }
            self.show(true)?;
            return Ok(PresentResult::Presented);
        };
        self.worker.submit(job)?;
        if !self.worker.pipelined || self.shown == 0 {
            self.settle()?;
            self.show(false)?;
        }
        Ok(PresentResult::Presented)
    }

    #[expect(
        clippy::significant_drop_tightening,
        reason = "false positive: `raster` borrows the guard through the whole capture"
    )]
    fn capture(
        &mut self,
        background: vello::peniko::Color,
        path: &str,
    ) -> Result<(), CaptureError> {
        if !self.prepared {
            return Err(CaptureError::Request(
                "CPU renderer frame was not prepared before capture".into(),
            ));
        }
        self.settle().map_err(|error| match error {
            RenderError::RecoverDevice(message) => CaptureError::RecoverDevice(message),
            error => CaptureError::Request(format!("{error:?}")),
        })?;
        let (width, height) =
            Self::dimensions(self.width, self.height).map_err(CaptureError::Request)?;
        let mut pixels = vec![0_u8; usize::from(width) * usize::from(height) * 4];
        if let Some(list) = &self.list {
            let mut guard = self
                .worker
                .raster
                .lock()
                .map_err(|_| CaptureError::Request("CPU raster state poisoned".into()))?;
            let raster = &mut *guard;
            if !crate::glass::cpu::rasterize(
                &mut raster.context,
                &mut raster.resources,
                list,
                &mut pixels,
                (width, height),
                Some(&mut raster.shadows),
                background,
                false,
                self.scale,
                &mut raster.scratch,
            ) {
                raster.context.reset_and_resize(width, height);
                list.replay(
                    &mut raster.context,
                    &mut raster.resources,
                    vello::kurbo::Rect::new(0.0, 0.0, f64::from(width), f64::from(height)),
                    Some(&mut raster.shadows),
                );
                raster.context.flush();
                let pixmap = PixmapMut::new(width, height, &mut pixels)
                    .ok_or_else(|| CaptureError::Request("Invalid CPU capture size".into()))?;
                raster.context.render(pixmap, &mut raster.resources);
            }
        }
        // The next presented frame cannot reuse the rasterizer's state.
        self.damage = CpuDamage::Full;
        self.blits.clear();
        flatten_rgba_bytes(&mut pixels, background);
        crate::image_codecs::save_capture(path, &pixels, u32::from(width), u32::from(height))
            .map_err(CaptureError::Request)
    }
}

enum GraphicsImpl {
    #[cfg(target_os = "windows")]
    D3d11(Box<D3d11Graphics>),
    #[cfg(feature = "vello-gpu")]
    Gpu(Box<GpuGraphics>),
    Cpu(Box<CpuGraphics>),
}

/// Whether a frame the renderer did not paint itself is painted into a Vello scene. Only Vello over
/// wgpu (`GraphicsImpl::Gpu`) presents one: Windows without it draws on D3D11 or the CPU, which
/// paint the tree themselves, so its builds link no scene painting.
pub(crate) const PAINTS_VELLO_SCENE: bool =
    cfg!(any(feature = "vello-gpu", not(target_os = "windows")));

pub struct Graphics {
    backend: GraphicsImpl,
    frames: u64,
    generation: u64,
}

impl Graphics {
    /// `transparent`: the window shows what is behind it where the frame is
    /// translucent (`WindowOptions.backdrop`); renderers that cannot stay opaque.
    pub fn new(
        window: Arc<Window>,
        preference: RendererPreference,
        transparent: bool,
    ) -> Result<Self, String> {
        Self::new_for(window, preference, transparent, false)
    }

    /// `scene`: the window shows a `<scene>`, which renders in the same frame on Vello's GPU.
    pub fn new_for(
        window: Arc<Window>,
        preference: RendererPreference,
        transparent: bool,
        scene: bool,
    ) -> Result<Self, String> {
        let renderer_env = std::env::var_os("TARVE_RENDERER");
        let wgpu_backend_explicit = std::env::var_os("WGPU_BACKEND").is_some();
        let resolved = resolve_renderer(preference, renderer_env.as_deref())?;
        let backend = open_first(
            &window,
            &scene_attempts(startup_attempts(resolved, wgpu_backend_explicit), scene),
            transparent,
        )
        .or_else(|error| {
            cpu_fallback(
                &window,
                transparent,
                resolved == ResolvedRenderer::Gpu
                    && should_fallback_to_cpu(
                        preference,
                        renderer_env.as_deref(),
                        wgpu_backend_explicit,
                        &error,
                    ),
                error,
            )
        })?;
        Ok(Self {
            backend,
            frames: 0,
            generation: 1,
        })
    }

    pub fn recover(
        window: Arc<Window>,
        previous_backend: RendererBackend,
        preference: RendererPreference,
        transparent: bool,
    ) -> Result<Self, String> {
        let renderer_env = std::env::var_os("TARVE_RENDERER");
        let wgpu_backend_explicit = std::env::var_os("WGPU_BACKEND").is_some();
        let backend = open_first(
            &window,
            &recovery_attempts(previous_backend, wgpu_backend_explicit),
            transparent,
        )
        .or_else(|error| {
            cpu_fallback(
                &window,
                transparent,
                previous_backend != RendererBackend::Cpu
                    && should_fallback_to_cpu(
                        preference,
                        renderer_env.as_deref(),
                        wgpu_backend_explicit,
                        &error,
                    ),
                error,
            )
        })?;
        Ok(Self {
            backend,
            frames: 0,
            generation: 1,
        })
    }

    pub fn restore_counters(&mut self, frames: u64, generation: u64) {
        self.frames = frames;
        self.generation = generation.max(1);
    }

    pub(crate) fn frames(&self) -> u64 {
        self.frames
    }

    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }

    /// Glyph rasterizations on renderers that keep their own glyph atlas
    /// (D3D11); `None` where the backend caches glyphs internally.
    pub(crate) fn glyph_rasterizations(&self) -> Option<u64> {
        match &self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => Some(graphics.glyph_rasterizations()),
            _ => None,
        }
    }

    /// GPU milliseconds per frame, where the backend can time them (D3D11).
    pub(crate) fn take_gpu_times(&mut self) -> Vec<f64> {
        match &mut self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics.take_gpu_times(),
            _ => Vec::new(),
        }
    }

    pub(crate) fn backend(&self) -> RendererBackend {
        match &self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(_) => RendererBackend::D3d11,
            #[cfg(feature = "vello-gpu")]
            GraphicsImpl::Gpu(graphics) => RendererBackend::Gpu(graphics.backend()),
            GraphicsImpl::Cpu(_) => RendererBackend::Cpu,
        }
    }

    /// D3D11 keeps uploaded images only as textures: releases their CPU pixels in
    /// the document, brings back the ones a lost texture needs, and pins the rest.
    /// Returns (pixels were released, pixels came back and another frame must be painted).
    #[cfg(target_os = "windows")]
    pub(crate) fn sync_d3d11_images(&mut self, tree: &mut crate::tree::Tree) -> (bool, bool) {
        let GraphicsImpl::D3d11(graphics) = &mut self.backend else {
            return (false, false);
        };
        let (uploaded, missing) = graphics.take_image_residency();
        tree.release_image_pixels(&uploaded);
        let restored = tree.restore_image_pixels(&missing);
        graphics.pin_images(tree.released_image_keys());
        (!uploaded.is_empty(), restored)
    }

    /// The D3D11 renderer's device: `<video>` pictures are decoded onto it.
    #[cfg(target_os = "windows")]
    pub(crate) fn d3d11_device(
        &self,
    ) -> Option<windows::Win32::Graphics::Direct3D11::ID3D11Device> {
        match &self.backend {
            GraphicsImpl::D3d11(graphics) => Some(graphics.device().clone()),
            _ => None,
        }
    }

    /// The Vulkan device and queue `<surface>` GL interop exports images from (Linux).
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    pub(crate) fn vulkan(&self) -> Option<(wgpu::Device, wgpu::Queue)> {
        match &self.backend {
            GraphicsImpl::Gpu(graphics) if graphics.backend == wgpu::Backend::Vulkan => {
                Some((graphics.device.clone(), graphics.queue.clone()))
            }
            _ => None,
        }
    }

    /// Draws `texture` wherever `image` is drawn (Vello copies it into its atlas on the GPU).
    #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
    pub(crate) fn override_image(
        &mut self,
        image: &vello::peniko::ImageData,
        texture: Option<wgpu::Texture>,
    ) {
        if let GraphicsImpl::Gpu(graphics) = &mut self.backend {
            graphics.renderer.override_image(
                image,
                texture.map(|texture| wgpu::TexelCopyTextureInfoBase {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                }),
            );
        }
    }

    /// Vello's GPU, for `<scene>`s to render on and Vello to draw in the same frame
    /// (src/scene3d.rs): on Vulkan, DX12 and Metal, the backends Bevy runs on.
    #[cfg(feature = "scene3d")]
    pub(crate) fn scene_gpu(&self) -> Option<crate::scene3d::Gpu> {
        let GraphicsImpl::Gpu(graphics) = &self.backend else {
            return None;
        };
        matches!(
            graphics.backend,
            wgpu::Backend::Vulkan | wgpu::Backend::Dx12 | wgpu::Backend::Metal
        )
        .then(|| crate::scene3d::Gpu {
            instance: graphics._instance.clone(),
            adapter: graphics.adapter.clone(),
            device: graphics.device.clone(),
            queue: graphics.queue.clone(),
        })
    }

    /// Draws a scene's `texture` wherever `image` is drawn (`None`: no longer).
    #[cfg(feature = "scene3d")]
    pub(crate) fn set_scene_texture(
        &mut self,
        image: &vello::peniko::ImageData,
        texture: Option<wgpu::Texture>,
    ) {
        if let GraphicsImpl::Gpu(graphics) = &mut self.backend {
            graphics.renderer.override_image(
                image,
                texture.map(|texture| wgpu::TexelCopyTextureInfoBase {
                    texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                }),
            );
        }
    }

    /// A scene rendered into its texture again: the next frame copies it anew.
    #[cfg(feature = "scene3d")]
    pub(crate) fn scene_texture_drawn(&mut self, image: &vello::peniko::ImageData) {
        if let GraphicsImpl::Gpu(graphics) = &mut self.backend {
            graphics.renderer.mark_override_image_dirty(image);
        }
    }

    /// Puts the renderer's device-lost and error callbacks back on its device after a scene's
    /// Bevy, which shares it, set its own: faults keep reaching `take_fault`.
    #[cfg(feature = "scene3d")]
    pub(crate) fn restore_fault_handlers(&self) {
        if let GraphicsImpl::Gpu(graphics) = &self.backend {
            watch_faults(&graphics.device, &graphics.signals, &graphics.window);
        }
    }

    /// Whether video `id` shows in its own composition layer (D3D11 only).
    #[cfg(target_os = "windows")]
    pub(crate) fn video_layered(&self, id: &str) -> bool {
        matches!(&self.backend, GraphicsImpl::D3d11(graphics) if graphics.video_layered(id))
    }

    /// A new picture of a layered video, shown without a UI frame.
    #[cfg(target_os = "windows")]
    pub(crate) fn present_video(
        &mut self,
        id: &str,
        view: &crate::d3d11::VideoView,
        bt709: bool,
    ) -> Result<bool, RenderError> {
        match &mut self.backend {
            GraphicsImpl::D3d11(graphics) => graphics
                .present_video(id, view, bt709)
                .map_err(classify_d3d11_render_error),
            _ => Ok(false),
        }
    }

    /// Videos in their own layers, and why one could not be.
    pub(crate) fn video_layers(&self) -> (usize, Option<String>) {
        match &self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => {
                let (count, error) = graphics.video_layers();
                (count, error.map(str::to_string))
            }
            _ => (0, None),
        }
    }

    /// Windows "Transparency effects" changed (see-through windows).
    pub(crate) fn set_transparency_effects(&mut self, enabled: bool) {
        #[cfg(target_os = "windows")]
        if let GraphicsImpl::D3d11(graphics) = &mut self.backend {
            graphics.set_transparency_effects(enabled);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = enabled;
    }

    /// Whether anchored overlays show past the window (Windows' D3D11 renderer).
    pub(crate) fn draws_beyond_root(&self) -> bool {
        match &self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics.draws_beyond_root(),
            _ => false,
        }
    }

    /// Whether the renderer holds the work area its popups are cut to.
    pub(crate) fn has_beyond_area(&self) -> bool {
        match &self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics.has_beyond_area(),
            _ => false,
        }
    }

    /// The monitor's work area in the window's client device pixels while overlays show past
    /// the window, else `None`.
    pub(crate) fn set_beyond_area(&mut self, area: Option<[f32; 4]>) {
        #[cfg(target_os = "windows")]
        if let GraphicsImpl::D3d11(graphics) = &mut self.backend {
            graphics.set_beyond_area(area);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = area;
    }

    /// The window moved: the popups of overlays shown past it follow.
    pub(crate) fn follow_popups(&self) {
        #[cfg(target_os = "windows")]
        if let GraphicsImpl::D3d11(graphics) = &self.backend {
            graphics.follow_popups();
        }
    }

    /// Why overlays stopped showing past the window, once.
    pub(crate) fn take_popup_error(&mut self) -> Option<String> {
        match &mut self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics.take_popup_error(),
            _ => None,
        }
    }

    /// Spinner layers could not be made for the frame just prepared: paint them in the next.
    #[cfg(target_os = "windows")]
    pub(crate) fn take_spin_fallback(&mut self) -> bool {
        match &mut self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics.take_spin_fallback(),
            _ => false,
        }
    }

    /// Holds the spinners DWM turns still while the window is not seen, or turns them again.
    pub(crate) fn pause_spins(&mut self, paused: bool) {
        #[cfg(target_os = "windows")]
        if let GraphicsImpl::D3d11(graphics) = &mut self.backend {
            graphics.pause_spins(paused);
        }
        #[cfg(not(target_os = "windows"))]
        let _ = paused;
    }

    /// Spinners the system compositor is turning now.
    pub(crate) fn turning_spins(&self) -> usize {
        match &self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics.turning_spins(),
            _ => 0,
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn set_video_views(&mut self, views: Vec<(String, crate::d3d11::VideoView)>) {
        if let GraphicsImpl::D3d11(graphics) = &mut self.backend {
            graphics.set_video_views(views);
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn set_surface_chains(
        &mut self,
        chains: Vec<(String, windows::Win32::Graphics::Dxgi::IDXGISwapChain1)>,
    ) {
        if let GraphicsImpl::D3d11(graphics) = &mut self.backend {
            graphics.set_surface_chains(chains);
        }
    }

    #[cfg(target_os = "windows")]
    pub(crate) fn prepare_d3d11_frame(
        &mut self,
        width: u32,
        height: u32,
        paint: impl FnOnce(&mut crate::d3d11::D3d11Items<'_, '_>),
    ) -> Result<bool, RenderError> {
        let GraphicsImpl::D3d11(graphics) = &mut self.backend else {
            return Ok(false);
        };
        graphics
            .prepare(width, height, paint)
            .map_err(classify_d3d11_render_error)?;
        Ok(true)
    }

    pub(crate) fn prepare_cpu_frame(
        &mut self,
        width: u32,
        height: u32,
        scale: f64,
        paint: impl FnOnce(&mut CpuRecorder<'_>),
    ) -> Result<bool, String> {
        let GraphicsImpl::Cpu(graphics) = &mut self.backend else {
            return Ok(false);
        };
        graphics.prepare(width, height, scale, paint)?;
        Ok(true)
    }

    /// GPU frames are checked against Vello's buffer sizes a frame late: `Some(true)` when the
    /// last one must be drawn again, `Some(false)` while a check is still on the GPU.
    pub(crate) fn poll_gpu_check(&mut self) -> Option<bool> {
        match &mut self.backend {
            #[cfg(feature = "vello-gpu")]
            GraphicsImpl::Gpu(graphics) => match graphics.renderer.poll_bump(&graphics.device) {
                vello::BumpStatus::Redraw => Some(true),
                vello::BumpStatus::Pending => Some(false),
                vello::BumpStatus::Settled => None,
            },
            _ => None,
        }
    }

    #[cfg(target_os = "android")]
    pub(crate) fn is_cpu(&self) -> bool {
        matches!(self.backend, GraphicsImpl::Cpu(_))
    }

    pub(crate) fn take_fault(&self) -> Option<GraphicsFault> {
        match &self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(_) => None,
            #[cfg(feature = "vello-gpu")]
            GraphicsImpl::Gpu(graphics) => graphics.take_fault(),
            GraphicsImpl::Cpu(_) => None,
        }
    }

    /// Whether presented alpha reaches the compositor. A transparent window whose
    /// renderer cannot show alpha paints its background opaque instead of black.
    pub fn shows_alpha(&self) -> bool {
        match &self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics.shows_alpha(),
            #[cfg(feature = "vello-gpu")]
            GraphicsImpl::Gpu(graphics) => graphics.transparent,
            GraphicsImpl::Cpu(graphics) => graphics.alpha,
        }
    }

    fn present_background(&self, background: vello::peniko::Color) -> vello::peniko::Color {
        if self.shows_alpha() {
            background
        } else {
            background.with_alpha(1.0)
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<bool, RenderError> {
        match &mut self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics
                .resize(width, height)
                .map_err(classify_d3d11_render_error),
            #[cfg(feature = "vello-gpu")]
            GraphicsImpl::Gpu(graphics) => Ok(graphics.resize(width, height)),
            GraphicsImpl::Cpu(graphics) => Ok(graphics.resize(width, height)),
        }
    }

    pub fn render(
        &mut self,
        scene: &Scene,
        glass: Option<&crate::glass::GlassFrame>,
        background: vello::peniko::Color,
        content_changed: bool,
    ) -> Result<PresentResult, RenderError> {
        let background = self.present_background(background);
        let result = match &mut self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics
                .render(background)
                .map(|()| PresentResult::Presented)
                .map_err(classify_d3d11_render_error),
            #[cfg(feature = "vello-gpu")]
            GraphicsImpl::Gpu(graphics) => graphics.render(scene, glass, background),
            GraphicsImpl::Cpu(graphics) => {
                let _ = content_changed;
                graphics.render(background)
            }
        }?;
        if result == PresentResult::Presented {
            self.frames = self.frames.saturating_add(1);
        }
        Ok(result)
    }

    pub fn capture(
        &mut self,
        scene: &Scene,
        glass: Option<&crate::glass::GlassFrame>,
        background: vello::peniko::Color,
        path: &str,
    ) -> Result<(), CaptureError> {
        let background = self.present_background(background);
        match &mut self.backend {
            #[cfg(target_os = "windows")]
            GraphicsImpl::D3d11(graphics) => graphics
                .capture(background, path)
                .map_err(classify_d3d11_capture_error),
            #[cfg(feature = "vello-gpu")]
            GraphicsImpl::Gpu(graphics) => graphics.capture(scene, glass, background, path),
            GraphicsImpl::Cpu(graphics) => graphics.capture(background, path),
        }
    }
}

/// One way to open the window's graphics. Startup and device-loss recovery
/// both walk an ordered list of these (see `startup_attempts` and
/// `recovery_attempts`), so the fallback order lives in one place:
///
/// - Windows, `auto`/`gpu`: D3D11 → Vello/Vulkan → Vello/DX12 → CPU (CPU only for `auto`
///   without `TARVE_RENDERER`, or `gpu` on an adapter Vello cannot run).
/// - Windows with `WGPU_BACKEND`: that Vello backend only (diagnostics).
/// - Linux: Vello over wgpu's default backends → CPU (same CPU rule).
/// - `cpu`: CPU only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BackendAttempt {
    #[cfg(target_os = "windows")]
    D3d11,
    /// Vello over the given wgpu backends; `None` defers to `WGPU_BACKEND`
    /// or wgpu's defaults.
    #[cfg(feature = "vello-gpu")]
    Vello(Option<wgpu::Backends>),
    Cpu,
}

impl BackendAttempt {
    fn name(self) -> &'static str {
        match self {
            #[cfg(target_os = "windows")]
            Self::D3d11 => "D3D11",
            #[cfg(feature = "vello-gpu")]
            Self::Vello(Some(backends)) if backends == wgpu::Backends::DX12 => "Vello/DX12",
            #[cfg(feature = "vello-gpu")]
            Self::Vello(Some(backends)) if backends == wgpu::Backends::VULKAN => "Vello/Vulkan",
            #[cfg(feature = "vello-gpu")]
            Self::Vello(Some(backends)) if backends == wgpu::Backends::GL => "Vello/GL",
            #[cfg(feature = "vello-gpu")]
            Self::Vello(_) => "Vello/WGPU",
            Self::Cpu => "CPU",
        }
    }

    fn open(self, window: &Arc<Window>, transparent: bool) -> Result<GraphicsImpl, String> {
        match self {
            #[cfg(target_os = "windows")]
            Self::D3d11 => D3d11Graphics::new(window.clone(), transparent)
                .map(|graphics| GraphicsImpl::D3d11(Box::new(graphics))),
            #[cfg(feature = "vello-gpu")]
            Self::Vello(backends) => {
                GpuGraphics::new_with_backends(window.clone(), backends, transparent)
                    .map(|graphics| GraphicsImpl::Gpu(Box::new(graphics)))
            }
            Self::Cpu => CpuGraphics::new(window.clone(), transparent)
                .map(|graphics| GraphicsImpl::Cpu(Box::new(graphics))),
        }
    }
}

fn startup_attempts(
    resolved: ResolvedRenderer,
    wgpu_backend_explicit: bool,
) -> Vec<BackendAttempt> {
    let _ = wgpu_backend_explicit;
    match resolved {
        ResolvedRenderer::Cpu => vec![BackendAttempt::Cpu],
        #[cfg(feature = "vello-gpu")]
        ResolvedRenderer::Gpu if wgpu_backend_explicit => vec![BackendAttempt::Vello(None)],
        // Vulkan before DX12: wgpu caches pipelines on disk only for Vulkan
        // (renderer/pipeline_cache.rs), so Vello/DX12 recompiles its shaders on
        // every launch (~2.5 s and ~280 MB more against ~0.2 s cached on Vulkan).
        #[cfg(all(target_os = "windows", feature = "vello-gpu"))]
        ResolvedRenderer::Gpu => vec![
            BackendAttempt::D3d11,
            BackendAttempt::Vello(Some(wgpu::Backends::VULKAN)),
            BackendAttempt::Vello(Some(wgpu::Backends::DX12)),
        ],
        #[cfg(all(target_os = "windows", not(feature = "vello-gpu")))]
        ResolvedRenderer::Gpu => vec![BackendAttempt::D3d11],
        // Linux: Vulkan alone first. An instance with every backend also starts wgpu's EGL one,
        // whose teardown leaves libglvnd without vendors when another library (libmpv) holds
        // libEGL, which breaks GL for `<surface>` producers; GL stays the fallback.
        #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
        ResolvedRenderer::Gpu => vec![
            BackendAttempt::Vello(Some(wgpu::Backends::VULKAN)),
            BackendAttempt::Vello(Some(wgpu::Backends::GL)),
        ],
        #[cfg(all(
            not(any(target_os = "windows", target_os = "linux")),
            feature = "vello-gpu"
        ))]
        ResolvedRenderer::Gpu => vec![BackendAttempt::Vello(None)],
        // Without Vello the only GPU renderer is D3D11; elsewhere GPU requests paint on the CPU.
        #[cfg(all(not(target_os = "windows"), not(feature = "vello-gpu")))]
        ResolvedRenderer::Gpu => vec![BackendAttempt::Cpu],
    }
}

/// A window showing a `<scene>` tries Vello before D3D11 (Windows): the scene then renders on
/// Vello's GPU and is drawn in the same frame, where on D3D11 it renders on a device of its own
/// and is read back. An explicit renderer (`cpu`, `WGPU_BACKEND`) has no D3D11 to move.
fn scene_attempts(attempts: Vec<BackendAttempt>, scene: bool) -> Vec<BackendAttempt> {
    #[cfg(all(target_os = "windows", feature = "vello-gpu"))]
    if scene {
        let mut attempts = attempts;
        attempts.sort_by_key(|attempt| *attempt == BackendAttempt::D3d11);
        return attempts;
    }
    let _ = scene;
    attempts
}

/// Recovery retries the backend that was lost first, then its alternatives.
fn recovery_attempts(
    previous: RendererBackend,
    wgpu_backend_explicit: bool,
) -> Vec<BackendAttempt> {
    let _ = wgpu_backend_explicit;
    match previous {
        RendererBackend::Cpu => vec![BackendAttempt::Cpu],
        #[cfg(target_os = "windows")]
        RendererBackend::D3d11 => startup_attempts(ResolvedRenderer::Gpu, false),
        #[cfg(feature = "vello-gpu")]
        RendererBackend::Gpu(_) if wgpu_backend_explicit => vec![BackendAttempt::Vello(None)],
        #[cfg(all(target_os = "windows", feature = "vello-gpu"))]
        RendererBackend::Gpu(lost) => {
            let (first, second) = if lost == wgpu::Backend::Vulkan {
                (wgpu::Backends::VULKAN, wgpu::Backends::DX12)
            } else {
                (wgpu::Backends::DX12, wgpu::Backends::VULKAN)
            };
            vec![
                BackendAttempt::Vello(Some(first)),
                BackendAttempt::Vello(Some(second)),
            ]
        }
        #[cfg(all(target_os = "linux", feature = "vello-gpu"))]
        RendererBackend::Gpu(_) => startup_attempts(ResolvedRenderer::Gpu, false),
        #[cfg(all(
            not(any(target_os = "windows", target_os = "linux")),
            feature = "vello-gpu"
        ))]
        RendererBackend::Gpu(_) => vec![BackendAttempt::Vello(None)],
    }
}

/// Opens the first attempt that succeeds; the error names every failure in order.
fn open_first(
    window: &Arc<Window>,
    attempts: &[BackendAttempt],
    transparent: bool,
) -> Result<GraphicsImpl, String> {
    let mut failures = Vec::new();
    for attempt in attempts {
        match attempt.open(window, transparent) {
            Ok(graphics) => return Ok(graphics),
            Err(error) => failures.push(format!("{} renderer failed: {error}", attempt.name())),
        }
    }
    Err(failures.join("; "))
}

fn cpu_fallback(
    window: &Arc<Window>,
    transparent: bool,
    allowed: bool,
    gpu_error: String,
) -> Result<GraphicsImpl, String> {
    if !allowed {
        return Err(gpu_error);
    }
    BackendAttempt::Cpu
        .open(window, transparent)
        .map_err(|cpu_error| format!("{gpu_error}; CPU fallback failed: {cpu_error}"))
}

#[cfg(feature = "vello-gpu")]
fn create_targets(
    width: u32,
    height: u32,
    device: &wgpu::Device,
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
        format: wgpu::TextureFormat::Rgba8Unorm,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

#[cfg(test)]
mod tests {
    use super::{
        CpuFrame, CpuGraphics, CpuRenderContext, CpuResources, DisplayList, GraphicsFault,
        GraphicsFaultKind, GraphicsSignals, HashMap, ResolvedRenderer, SurfaceIssue,
        cpu_redraw_region, damage, flatten_rgba_bytes, flatten_rgba_for_softbuffer,
        pack_premultiplied_for_softbuffer, rasterize_cpu_region, resolve_renderer,
        should_fallback_to_cpu, supports_vello_float16_packing, surface_alpha,
        surface_failure_threshold, wgpu,
    };
    use crate::protocol::RendererPreference;
    use std::ffi::OsStr;
    use vello::kurbo::Affine;
    use vello::peniko::Color;

    #[test]
    fn vello_requires_float16_packing_capability() {
        assert!(supports_vello_float16_packing(
            vello::wgpu::Features::SHADER_F16,
            vello::wgpu::DownlevelFlags::empty()
        ));
        assert!(supports_vello_float16_packing(
            vello::wgpu::Features::empty(),
            vello::wgpu::DownlevelFlags::SHADER_F16_IN_F32
        ));
        assert!(!supports_vello_float16_packing(
            vello::wgpu::Features::empty(),
            vello::wgpu::DownlevelFlags::empty()
        ));
    }

    #[test]
    fn fallback_order_is_one_list_for_startup_and_recovery() {
        use super::{
            BackendAttempt::*, RendererBackend, ResolvedRenderer, recovery_attempts,
            startup_attempts, wgpu,
        };
        assert_eq!(startup_attempts(ResolvedRenderer::Cpu, false), [Cpu]);
        assert_eq!(startup_attempts(ResolvedRenderer::Cpu, true), [Cpu]);
        assert_eq!(startup_attempts(ResolvedRenderer::Gpu, true), [Vello(None)]);
        assert_eq!(recovery_attempts(RendererBackend::Cpu, false), [Cpu]);
        assert_eq!(
            recovery_attempts(RendererBackend::Gpu(wgpu::Backend::Dx12), true),
            [Vello(None)]
        );
        #[cfg(target_os = "windows")]
        {
            let default_gpu = [
                D3d11,
                Vello(Some(wgpu::Backends::VULKAN)),
                Vello(Some(wgpu::Backends::DX12)),
            ];
            assert_eq!(startup_attempts(ResolvedRenderer::Gpu, false), default_gpu);
            assert_eq!(
                recovery_attempts(RendererBackend::D3d11, false),
                default_gpu
            );
            assert_eq!(
                recovery_attempts(RendererBackend::Gpu(wgpu::Backend::Vulkan), false),
                [
                    Vello(Some(wgpu::Backends::VULKAN)),
                    Vello(Some(wgpu::Backends::DX12))
                ]
            );
            assert_eq!(
                recovery_attempts(RendererBackend::Gpu(wgpu::Backend::Dx12), false),
                [
                    Vello(Some(wgpu::Backends::DX12)),
                    Vello(Some(wgpu::Backends::VULKAN))
                ]
            );
        }
        #[cfg(target_os = "linux")]
        {
            let linux = [
                Vello(Some(wgpu::Backends::VULKAN)),
                Vello(Some(wgpu::Backends::GL)),
            ];
            assert_eq!(startup_attempts(ResolvedRenderer::Gpu, false), linux);
            assert_eq!(
                recovery_attempts(RendererBackend::Gpu(wgpu::Backend::Vulkan), false),
                linux
            );
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            assert_eq!(
                startup_attempts(ResolvedRenderer::Gpu, false),
                [Vello(None)]
            );
            assert_eq!(
                recovery_attempts(RendererBackend::Gpu(wgpu::Backend::Vulkan), false),
                [Vello(None)]
            );
        }
    }

    #[test]
    fn a_window_with_a_scene_starts_on_vello_before_d3d11() {
        use super::{BackendAttempt::*, ResolvedRenderer, scene_attempts, startup_attempts};
        let gpu = startup_attempts(ResolvedRenderer::Gpu, false);
        assert_eq!(
            scene_attempts(gpu.clone(), false),
            gpu,
            "no scene: as before"
        );
        #[cfg(target_os = "windows")]
        assert_eq!(
            scene_attempts(gpu, true),
            [
                Vello(Some(wgpu::Backends::VULKAN)),
                Vello(Some(wgpu::Backends::DX12)),
                D3d11,
            ],
            "D3D11 stays the fallback"
        );
        // A renderer the app or the environment chose explicitly stays the one tried.
        assert_eq!(
            scene_attempts(startup_attempts(ResolvedRenderer::Cpu, false), true),
            [Cpu]
        );
        assert_eq!(
            scene_attempts(startup_attempts(ResolvedRenderer::Gpu, true), true),
            [Vello(None)]
        );
    }

    #[test]
    fn renderer_preference_honors_app_config_before_environment() {
        assert_eq!(
            resolve_renderer(RendererPreference::Auto, None).unwrap(),
            ResolvedRenderer::Gpu
        );
        assert_eq!(
            resolve_renderer(RendererPreference::Auto, Some(OsStr::new("gpu"))).unwrap(),
            ResolvedRenderer::Gpu
        );
        assert_eq!(
            resolve_renderer(RendererPreference::Auto, Some(OsStr::new("cpu"))).unwrap(),
            ResolvedRenderer::Cpu
        );
        assert_eq!(
            resolve_renderer(RendererPreference::Auto, Some(OsStr::new("softbuffer"))).unwrap(),
            ResolvedRenderer::Cpu
        );
        assert!(resolve_renderer(RendererPreference::Auto, Some(OsStr::new("unknown"))).is_err());
        assert_eq!(
            resolve_renderer(RendererPreference::Cpu, Some(OsStr::new("gpu"))).unwrap(),
            ResolvedRenderer::Cpu
        );
        assert_eq!(
            resolve_renderer(RendererPreference::Gpu, Some(OsStr::new("cpu"))).unwrap(),
            ResolvedRenderer::Gpu
        );
        assert_eq!(
            resolve_renderer(RendererPreference::Cpu, Some(OsStr::new("unknown"))).unwrap(),
            ResolvedRenderer::Cpu
        );
    }

    #[test]
    fn unsupported_vello_adapter_falls_back_without_masking_explicit_backend_failures() {
        let unsupported = "Vello GPU renderer is unsupported by llvmpipe (Vulkan): the adapter exposes neither SHADER_F16 nor SHADER_F16_IN_F32";
        let other_failure = "GPU device request failed";

        assert!(should_fallback_to_cpu(
            RendererPreference::Auto,
            None,
            false,
            other_failure,
        ));
        assert!(!should_fallback_to_cpu(
            RendererPreference::Auto,
            Some(OsStr::new("gpu")),
            false,
            other_failure,
        ));
        assert!(should_fallback_to_cpu(
            RendererPreference::Gpu,
            None,
            false,
            unsupported,
        ));
        assert!(!should_fallback_to_cpu(
            RendererPreference::Gpu,
            None,
            true,
            unsupported,
        ));
        assert!(!should_fallback_to_cpu(
            RendererPreference::Gpu,
            None,
            false,
            other_failure,
        ));
    }

    #[test]
    fn cpu_dimensions_reject_only_sizes_outside_vello_cpu_range() {
        assert_eq!(CpuGraphics::dimensions(0, 0).unwrap(), (1, 1));
        assert_eq!(CpuGraphics::dimensions(1920, 1080).unwrap(), (1920, 1080));
        assert!(CpuGraphics::dimensions(u32::from(u16::MAX) + 1, 1080).is_err());
    }

    use crate::cpu_display::{CpuRecorder, merge_regions};
    use crate::paint::{GradientGeometry, PaintGradient, PaintTarget};
    use vello::kurbo::{Circle, Rect, RoundedRect, Stroke};
    use vello::peniko::Fill;

    fn record(paint: impl FnOnce(&mut CpuRecorder<'_>)) -> DisplayList {
        let mut images = HashMap::new();
        let mut recorder = CpuRecorder::new(&mut images);
        paint(&mut recorder);
        recorder.finish()
    }

    const W: usize = 256;
    const H: usize = 192;

    fn full_frame(list: &DisplayList) -> Vec<u32> {
        let mut context = CpuRenderContext::new(W as u16, H as u16);
        let mut resources = CpuResources::new();
        let mut frame = vec![0_u32; W * H];
        rasterize_cpu_region(
            &mut context,
            &mut resources,
            list,
            CpuFrame {
                pixels: &mut frame,
                width: W,
                height: H,
                alpha: false,
            },
            &mut Vec::new(),
            None,
            Rect::new(0.0, 0.0, W as f64, H as f64),
            Color::from_rgb8(250, 250, 250),
            None,
            Some(&mut crate::cpu_display::GlyphMasks::new()),
        );
        frame
    }

    /// Redraws only what changed from `before` to `after` and checks the result is the full redraw.
    fn assert_partial_matches(before: &DisplayList, after: &DisplayList) -> Option<Rect> {
        let mut frame = full_frame(before);
        let rects = damage(before, after);
        let damage = rects.iter().copied().reduce(|all, rect| all.union(rect));
        for rect in merge_regions(rects) {
            let region = cpu_redraw_region(rect, W as u32, H as u32);
            let mut context = CpuRenderContext::new(W as u16, H as u16);
            let mut resources = CpuResources::new();
            rasterize_cpu_region(
                &mut context,
                &mut resources,
                after,
                CpuFrame {
                    pixels: &mut frame,
                    width: W,
                    height: H,
                    alpha: false,
                },
                &mut Vec::new(),
                None,
                region,
                Color::from_rgb8(250, 250, 250),
                None,
                Some(&mut crate::cpu_display::GlyphMasks::new()),
            );
        }
        let expected = full_frame(after);
        let wrong = frame.iter().zip(&expected).filter(|(a, b)| a != b).count();
        #[expect(clippy::print_stderr, reason = "a failing test's diagnostic")]
        if wrong > 0 {
            let (mut x0, mut y0, mut x1, mut y1, mut worst) = (usize::MAX, usize::MAX, 0, 0, 0i32);
            for (index, (a, b)) in frame.iter().zip(&expected).enumerate() {
                if a != b {
                    let (x, y) = (index % W, index / W);
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                    for shift in [0, 8, 16] {
                        worst = worst
                            .max((((a >> shift) & 255) as i32 - ((b >> shift) & 255) as i32).abs());
                    }
                }
            }
            eprintln!("DIFF box {x0},{y0}..{x1},{y1} worst {worst}");
        }
        assert_eq!(
            wrong, 0,
            "partial redraw differs from a full redraw in {wrong} pixels (damage {damage:?})"
        );
        damage
    }

    fn scene(dot: (f64, f64), clip: bool, alpha: f32, order_swapped: bool) -> DisplayList {
        record(|target| {
            let gradient = PaintGradient {
                geometry: GradientGeometry::Linear {
                    start: (0.0, 0.0).into(),
                    end: (256.0, 192.0).into(),
                },
                stops: vec![
                    (0.0, Color::from_rgb8(40, 10, 90)),
                    (1.0, Color::from_rgb8(230, 70, 120)),
                ],
                repeat: false,
            };
            target.fill_gradient(
                Affine::IDENTITY,
                &gradient,
                &Rect::new(0.0, 0.0, 256.0, 192.0),
            );
            target.box_shadow(
                Affine::IDENTITY,
                Rect::new(10.0, 10.0, 130.0, 110.0),
                Rect::new(30.0, 30.0, 110.0, 90.0),
                Color::from_rgba8(0, 0, 0, 120),
                12.0,
                8.0,
                false,
            );
            target.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(255, 255, 255),
                &RoundedRect::new(30.0, 30.0, 110.0, 90.0, 12.0),
            );
            if clip {
                target.push_clip(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    &Rect::new(140.0, 20.0, 230.0, 100.0),
                );
            }
            target.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(30, 200, 120),
                &Circle::new((185.0, 60.0), 55.0),
            );
            if clip {
                target.pop_layer();
            }
            target.push_opacity(
                alpha,
                Affine::IDENTITY,
                &Rect::new(20.0, 120.0, 240.0, 180.0),
            );
            let (first, second) = (Color::from_rgb8(255, 180, 0), Color::from_rgb8(0, 120, 255));
            let (a, b) = if order_swapped {
                (second, first)
            } else {
                (first, second)
            };
            target.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                a,
                &Rect::new(30.0, 125.0, 120.0, 175.0),
            );
            target.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                b,
                &Rect::new(90.0, 130.0, 200.0, 170.0),
            );
            target.pop_layer();
            target.stroke(
                &Stroke::new(3.0),
                Affine::IDENTITY,
                Color::from_rgb8(20, 20, 20),
                &Circle::new(dot, 9.0),
            );
            target.fill(
                Fill::NonZero,
                Affine::translate(dot),
                Color::from_rgba8(255, 255, 255, 200),
                &Circle::new((0.0, 0.0), 6.5),
            );
        })
    }

    #[test]
    fn cpu_unchanged_frames_have_no_damage() {
        assert_eq!(
            damage(
                &scene((60.0, 150.0), true, 0.8, false),
                &scene((60.0, 150.0), true, 0.8, false)
            ),
            Vec::new()
        );
    }

    /// Ops that paint alike are matched first to first: of two equal boxes around another, the
    /// box between them is what changed its place in the stacking order.
    #[test]
    fn cpu_alike_ops_match_in_paint_order() {
        let alike = Rect::new(10.0, 10.0, 40.0, 40.0);
        let other = Rect::new(100.0, 10.0, 140.0, 40.0);
        let frame = |order: [Rect; 3]| {
            record(|target| {
                for rect in order {
                    target.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgb8(200, 30, 30),
                        &rect,
                    );
                }
            })
        };
        let restacked = other.inflate(1.0, 1.0);
        assert_eq!(
            damage(&frame([alike, other, alike]), &frame([alike, alike, other])),
            vec![restacked, restacked]
        );
    }

    /// Ops are matched across frames by their hashes alone: a stroke, gradient or glass box that
    /// differs from the last frame's in any one field it is drawn by must damage. (The glass
    /// opacity comes from an opacity layer, whose own change damages.)
    #[test]
    fn cpu_ops_differing_in_any_one_field_damage() {
        use crate::paint::GlassParams;
        use vello::kurbo::{Cap, Join, Point};
        let differ = |before: DisplayList, after: DisplayList| !damage(&before, &after).is_empty();
        let shape = Rect::new(40.0, 40.0, 120.0, 100.0);

        let dashed = Stroke::new(3.0).with_dashes(0.0, [6.0, 2.0]);
        let stroked = |stroke: &Stroke| {
            record(|target| target.stroke(stroke, Affine::IDENTITY, Color::BLACK, &shape))
        };
        for stroke in [
            Stroke {
                width: 4.0,
                ..dashed.clone()
            },
            dashed.clone().with_join(Join::Bevel),
            Stroke {
                miter_limit: 2.0,
                ..dashed.clone()
            },
            dashed.clone().with_start_cap(Cap::Square),
            dashed.clone().with_end_cap(Cap::Square),
            dashed.clone().with_dashes(0.0, [6.0, 3.0]),
            dashed.clone().with_dashes(0.0, [6.0, 2.0, 1.0, 2.0]),
            dashed.clone().with_dashes(1.0, [6.0, 2.0]),
        ] {
            assert!(differ(stroked(&dashed), stroked(&stroke)), "{stroke:?}");
        }

        let (red, blue) = (Color::from_rgb8(200, 30, 30), Color::from_rgb8(30, 30, 200));
        let gradient = |geometry| PaintGradient {
            geometry,
            stops: vec![(0.0, red), (1.0, blue)],
            repeat: false,
        };
        let filled = |gradient: &PaintGradient| {
            record(|target| target.fill_gradient(Affine::IDENTITY, gradient, &shape))
        };
        let linear = |v: &[f64]| {
            gradient(GradientGeometry::Linear {
                start: Point::new(v[0], v[1]),
                end: Point::new(v[2], v[3]),
            })
        };
        let radial = |v: &[f64]| {
            gradient(GradientGeometry::Radial {
                center: Point::new(v[0], v[1]),
                radius_x: v[2],
                radius_y: v[3],
                start: v[4],
                end: v[5],
            })
        };
        let conic = |v: &[f64]| {
            gradient(GradientGeometry::Conic {
                center: Point::new(v[0], v[1]),
                from: v[2],
                start: v[3],
                end: v[4],
            })
        };
        let each_field_moved = |make: &dyn Fn(&[f64]) -> PaintGradient, values: &[f64]| {
            for field in 0..values.len() {
                let mut moved = values.to_vec();
                moved[field] += 0.25;
                assert!(
                    differ(filled(&make(values)), filled(&make(&moved))),
                    "{:?}",
                    make(&moved).geometry
                );
            }
        };
        each_field_moved(&linear, &[40.0, 40.0, 120.0, 100.0]);
        each_field_moved(&radial, &[80.0, 70.0, 40.0, 30.0, 0.0, 1.0]);
        each_field_moved(&conic, &[80.0, 70.0, 0.0, 0.0, 1.0]);
        let base = linear(&[40.0, 40.0, 120.0, 100.0]);
        for other in [
            PaintGradient {
                stops: vec![(0.25, red), (1.0, blue)],
                ..base.clone()
            },
            PaintGradient {
                stops: vec![(0.0, red), (1.0, red)],
                ..base.clone()
            },
            PaintGradient {
                stops: vec![(0.0, red), (0.5, red), (1.0, blue)],
                ..base.clone()
            },
            PaintGradient {
                repeat: true,
                ..base.clone()
            },
        ] {
            assert!(differ(filled(&base), filled(&other)), "{other:?}");
        }

        let tint = Color::from_rgba8(255, 255, 255, 40);
        let params = GlassParams {
            blur: 8.0,
            saturate: 1.2,
            refraction: 4.0,
            highlight: 0.5,
            magnify: 0.1,
            merge: 1,
            blend: 6.0,
            backdrop: Default::default(),
        };
        let glassed = |rect: Rect, radius: f64, tint: Color, glass: GlassParams| {
            record(|target| target.glass(Affine::IDENTITY, rect, radius, tint, &glass))
        };
        let rect = Rect::new(60.0, 50.0, 140.0, 110.0);
        for (field, other) in [
            (
                "center x",
                glassed(
                    Rect::new(62.0, 50.0, 142.0, 110.0),
                    12.0,
                    tint,
                    params.clone(),
                ),
            ),
            (
                "center y",
                glassed(
                    Rect::new(60.0, 52.0, 140.0, 112.0),
                    12.0,
                    tint,
                    params.clone(),
                ),
            ),
            (
                "half width",
                glassed(
                    Rect::new(58.0, 50.0, 142.0, 110.0),
                    12.0,
                    tint,
                    params.clone(),
                ),
            ),
            (
                "half height",
                glassed(
                    Rect::new(60.0, 48.0, 140.0, 112.0),
                    12.0,
                    tint,
                    params.clone(),
                ),
            ),
            ("radius", glassed(rect, 14.0, tint, params.clone())),
            (
                "tint",
                glassed(
                    rect,
                    12.0,
                    Color::from_rgba8(255, 200, 255, 40),
                    params.clone(),
                ),
            ),
            (
                "blur",
                glassed(
                    rect,
                    12.0,
                    tint,
                    GlassParams {
                        blur: 10.0,
                        ..params.clone()
                    },
                ),
            ),
            (
                "saturate",
                glassed(
                    rect,
                    12.0,
                    tint,
                    GlassParams {
                        saturate: 1.5,
                        ..params.clone()
                    },
                ),
            ),
            (
                "refraction",
                glassed(
                    rect,
                    12.0,
                    tint,
                    GlassParams {
                        refraction: 6.0,
                        ..params.clone()
                    },
                ),
            ),
            (
                "highlight",
                glassed(
                    rect,
                    12.0,
                    tint,
                    GlassParams {
                        highlight: 0.7,
                        ..params.clone()
                    },
                ),
            ),
            (
                "magnify",
                glassed(
                    rect,
                    12.0,
                    tint,
                    GlassParams {
                        magnify: 0.2,
                        ..params.clone()
                    },
                ),
            ),
            (
                "merge",
                glassed(
                    rect,
                    12.0,
                    tint,
                    GlassParams {
                        merge: 2,
                        ..params.clone()
                    },
                ),
            ),
            (
                "blend",
                glassed(
                    rect,
                    12.0,
                    tint,
                    GlassParams {
                        blend: 8.0,
                        ..params.clone()
                    },
                ),
            ),
            (
                "backdrop filter",
                glassed(
                    rect,
                    12.0,
                    tint,
                    GlassParams {
                        backdrop: crate::paint::BackdropFilter::new(
                            [(crate::paint::ColorFunction::Grayscale, 1.0)],
                            0,
                        ),
                        ..params.clone()
                    },
                ),
            ),
        ] {
            assert!(
                differ(glassed(rect, 12.0, tint, params.clone()), other),
                "{field}"
            );
        }
    }

    /// A region redrawn through a scratch buffer left from a bigger one (the raster thread keeps
    /// one) paints what a fresh buffer paints: no stale byte shows.
    #[test]
    fn cpu_regions_drawn_through_a_reused_scratch_match_a_fresh_one() {
        let list = scene((60.0, 150.0), true, 0.8, false);
        let region = cpu_redraw_region(Rect::new(40.0, 40.0, 150.0, 120.0), W as u32, H as u32);
        assert!(
            region.width() < W as f64,
            "a region, not the frame: {region:?}"
        );
        let draw = |scratch: &mut Vec<u8>| {
            let mut frame = vec![0_u32; W * H];
            let mut context = CpuRenderContext::new(W as u16, H as u16);
            let mut resources = CpuResources::new();
            rasterize_cpu_region(
                &mut context,
                &mut resources,
                &list,
                CpuFrame {
                    pixels: &mut frame,
                    width: W,
                    height: H,
                    alpha: true,
                },
                scratch,
                None,
                region,
                Color::from_rgba8(250, 250, 250, 0),
                None,
                Some(&mut crate::cpu_display::GlyphMasks::new()),
            );
            frame
        };
        let mut stale = vec![0xa5_u8; W * H * 4 + 64];
        assert!(draw(&mut stale) == draw(&mut Vec::new()));
    }

    #[test]
    fn cpu_partial_redraw_matches_a_full_redraw() {
        let base = scene((60.0, 150.0), true, 0.8, false);
        // A small move redraws a small region.
        let moved = assert_partial_matches(&base, &scene((64.5, 151.25), true, 0.8, false))
            .expect("a move damages");
        assert!(
            moved.area() < 40.0 * 40.0,
            "a moved dot damages only around it: {moved:?}"
        );
        // Removing a clip uncovers what it hid, outside its own rectangle.
        let unclipped = assert_partial_matches(&base, &scene((60.0, 150.0), false, 0.8, false))
            .expect("a clip damages");
        assert!(
            unclipped.x0 <= 131.0 && unclipped.y0 <= 6.0,
            "the whole circle is damaged: {unclipped:?}"
        );
        // A layer's opacity and a change of stacking order.
        assert_partial_matches(&base, &scene((60.0, 150.0), true, 0.5, false))
            .expect("opacity damages");
        assert_partial_matches(&base, &scene((60.0, 150.0), true, 0.8, true))
            .expect("order damages");
    }

    #[test]
    fn cpu_distant_changes_redraw_as_separate_small_regions() {
        let dots = |shift: f64| {
            record(|target| {
                target.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgb8(250, 250, 250),
                    &Rect::new(0.0, 0.0, 256.0, 192.0),
                );
                for center in [(20.0 + shift, 20.0), (236.0 - shift, 172.0)] {
                    target.fill(
                        Fill::NonZero,
                        Affine::IDENTITY,
                        Color::from_rgb8(200, 40, 40),
                        &Circle::new(center, 6.0),
                    );
                }
            })
        };
        let (before, after) = (dots(0.0), dots(3.0));
        assert_partial_matches(&before, &after);
        let regions: Vec<Rect> = merge_regions(damage(&before, &after))
            .into_iter()
            .map(|rect| cpu_redraw_region(rect, W as u32, H as u32))
            .collect();
        let area: f64 = regions.iter().map(|rect| rect.area()).sum();
        assert_eq!(regions.len(), 2, "one region per dot: {regions:?}");
        assert!(
            area < (W * H) as f64 * 0.1,
            "corner to corner, not the frame between: {regions:?}"
        );
    }

    /// A box that clips a text growing in it (a streamed answer): the clips grow, what they
    /// hold stays the same.
    #[test]
    fn cpu_a_clip_that_grows_redraws_only_what_it_uncovers() {
        let clipped = |height: f64| {
            record(|target| {
                target.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgb8(250, 250, 250),
                    &Rect::new(0.0, 0.0, 256.0, 192.0),
                );
                let scale = Affine::scale(1.25);
                target.push_clip(
                    Fill::NonZero,
                    scale,
                    &RoundedRect::new(8.0, 8.0, 160.0, 8.0 + height, 0.0),
                );
                target.push_clip(
                    Fill::NonZero,
                    scale,
                    &Rect::new(10.0, 10.0, 158.0, 6.0 + height),
                );
                for row in 0..12 {
                    let y = 12.0 + f64::from(row) * 12.0;
                    target.fill(
                        Fill::NonZero,
                        scale,
                        Color::from_rgb8(40, 40, 200),
                        &Rect::new(12.0, y, 150.0, y + 8.0),
                    );
                }
                target.pop_layer();
                target.pop_layer();
            })
        };
        let grown = assert_partial_matches(&clipped(100.0), &clipped(400.0))
            .expect("the rows it uncovered redraw");
        assert!(
            grown.y0 >= 1.25 * 100.0,
            "the rows it showed before redraw: {grown:?}"
        );
        assert_partial_matches(&clipped(400.0), &clipped(60.0)).expect("the rows it hides redraw");
        assert!(
            damage(&clipped(400.0), &clipped(800.0))
                .iter()
                .all(|rect| rect.y0 >= H as f64),
            "grown out of the frame, nothing in it changes"
        );
    }

    /// Text in a clip that grows from whole device pixels to a fraction of one (125%): blended
    /// from cached masks in the one, rasterized in the other, so it all redraws.
    #[test]
    fn cpu_text_in_a_clip_that_grows_to_a_fractional_edge_redraws() {
        let bytes = include_bytes!("../../packages/headless/fonts/InterVariable.ttf").to_vec();
        let charmap = swash::FontRef::from_index(&bytes, 0)
            .expect("font")
            .charmap();
        let ids: Vec<u32> = "Hamburgefonstiv"
            .chars()
            .map(|c| u32::from(charmap.map(c)))
            .collect();
        let font =
            vello::peniko::FontData::new(vello::peniko::Blob::new(std::sync::Arc::new(bytes)), 0);
        let clipped = |bottom: f64| {
            record(|target| {
                target.fill(
                    Fill::NonZero,
                    Affine::IDENTITY,
                    Color::from_rgb8(250, 250, 250),
                    &Rect::new(0.0, 0.0, 256.0, 192.0),
                );
                let scale = Affine::scale(1.25);
                target.push_clip(Fill::NonZero, scale, &Rect::new(8.0, 8.0, 160.0, bottom));
                for row in 0..4 {
                    let glyphs: Vec<crate::paint::PaintGlyph> = ids
                        .iter()
                        .enumerate()
                        .map(|(index, &id)| crate::paint::PaintGlyph {
                            id,
                            x: 10.3 + 9.1 * index as f32,
                            y: 24.35 + 22.0 * row as f32,
                        })
                        .collect();
                    target.draw_glyphs(
                        &font,
                        14.0,
                        &[],
                        scale,
                        Color::from_rgb8(20, 20, 20),
                        &glyphs,
                    );
                }
                target.pop_layer();
            })
        };
        // 128 and 136 end on whole pixels at 125%, 129 and 137 a quarter into one.
        assert_partial_matches(&clipped(128.0), &clipped(129.0)).expect("the text redraws");
        assert_partial_matches(&clipped(129.0), &clipped(136.0)).expect("the text redraws");
        assert_partial_matches(&clipped(129.0), &clipped(137.0)).expect("the edge redraws");
    }

    /// A glyph run crossing two damage regions, covered by a later box in one of them only:
    /// each region draws it as the whole frame does (blended from masks or rasterized).
    #[test]
    fn cpu_regions_across_one_glyph_run_draw_it_as_the_full_frame() {
        let bytes = include_bytes!("../../packages/headless/fonts/InterVariable.ttf").to_vec();
        let charmap = swash::FontRef::from_index(&bytes, 0)
            .expect("font")
            .charmap();
        let glyphs: Vec<crate::paint::PaintGlyph> = "Hamburgefonstiv"
            .chars()
            .enumerate()
            .map(|(index, c)| crate::paint::PaintGlyph {
                id: u32::from(charmap.map(c)),
                x: 8.3 + 13.1 * index as f32,
                y: 40.25,
            })
            .collect();
        let font =
            vello::peniko::FontData::new(vello::peniko::Blob::new(std::sync::Arc::new(bytes)), 0);
        let list = record(|target| {
            target.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgb8(250, 250, 250),
                &Rect::new(0.0, 0.0, 256.0, 192.0),
            );
            target.draw_glyphs(
                &font,
                20.0,
                &[],
                Affine::IDENTITY,
                Color::from_rgb8(20, 20, 20),
                &glyphs,
            );
            target.fill(
                Fill::NonZero,
                Affine::IDENTITY,
                Color::from_rgba8(40, 120, 255, 90),
                &Rect::new(180.0, 20.0, 200.0, 50.0),
            );
        });
        let expected = full_frame(&list);
        let mut frame = expected.clone();
        for region in [
            Rect::new(0.0, 16.0, 64.0, 64.0),
            Rect::new(160.0, 0.0, 224.0, 64.0),
        ] {
            let mut context = CpuRenderContext::new(W as u16, H as u16);
            let mut resources = CpuResources::new();
            rasterize_cpu_region(
                &mut context,
                &mut resources,
                &list,
                CpuFrame {
                    pixels: &mut frame,
                    width: W,
                    height: H,
                    alpha: false,
                },
                &mut Vec::new(),
                None,
                region,
                Color::from_rgb8(250, 250, 250),
                None,
                Some(&mut crate::cpu_display::GlyphMasks::new()),
            );
        }
        let wrong = frame.iter().zip(&expected).filter(|(a, b)| a != b).count();
        assert_eq!(wrong, 0, "{wrong} pixels differ from the full frame");
    }

    #[test]
    fn cpu_cached_shadows_match_direct_ones_and_wait_for_a_second_frame() {
        use crate::cpu_display::ShadowCache;
        let list = scene((60.0, 150.0), true, 0.8, false);
        let direct = full_frame(&list);
        let mut cache = ShadowCache::new();
        let mut context = CpuRenderContext::new(W as u16, H as u16);
        let mut resources = CpuResources::new();
        for frame_index in 0..3 {
            let mut frame = vec![0_u32; W * H];
            rasterize_cpu_region(
                &mut context,
                &mut resources,
                &list,
                CpuFrame {
                    pixels: &mut frame,
                    width: W,
                    height: H,
                    alpha: false,
                },
                &mut Vec::new(),
                Some(&mut cache),
                Rect::new(0.0, 0.0, W as f64, H as f64),
                Color::from_rgb8(250, 250, 250),
                None,
                None,
            );
            cache.next_frame();
            let worst = frame
                .iter()
                .zip(&direct)
                .map(|(a, b)| {
                    [0, 8, 16]
                        .iter()
                        .map(|shift| {
                            (((a >> shift) & 255) as i32 - ((b >> shift) & 255) as i32).abs()
                        })
                        .max()
                        .unwrap_or(0)
                })
                .max()
                .unwrap_or(0);
            assert!(
                worst <= 1,
                "frame {frame_index}: a cached shadow differs by {worst}"
            );
        }
    }

    #[test]
    fn cpu_redraw_regions_are_tile_aligned_and_fall_back_to_full_frames() {
        let region = cpu_redraw_region(Rect::new(17.5, 3.0, 40.2, 20.0), 256, 192);
        assert_eq!(region, Rect::new(16.0, 0.0, 48.0, 32.0));
        assert_eq!(
            cpu_redraw_region(Rect::new(-50.0, -50.0, 300.0, 300.0), 256, 192),
            Rect::new(0.0, 0.0, 256.0, 192.0)
        );
        assert_eq!(
            cpu_redraw_region(Rect::new(0.0, 0.0, 200.0, 150.0), 256, 192),
            Rect::new(0.0, 0.0, 256.0, 192.0),
            "most of the frame redraws whole"
        );
    }

    #[test]
    fn cpu_pixels_are_composited_and_packed_for_softbuffer() {
        let background = Color::from_rgb8(10, 20, 30);
        let mut rgba = [100, 50, 25, 128];
        flatten_rgba_bytes(&mut rgba, background);
        assert_eq!(rgba, [105, 60, 40, 255]);

        let mut pixel = [u32::from_ne_bytes([100, 50, 25, 128])];
        flatten_rgba_for_softbuffer(&mut pixel, background);
        assert_eq!(pixel[0], 40 | (60 << 8) | (105 << 16));
    }

    #[test]
    fn transparent_cpu_pixels_keep_premultiplied_alpha_over_a_translucent_background() {
        // 50% background (premultiplied 5, 10, 15, 128) under a 50% premultiplied pixel.
        let background = Color::from_rgba8(10, 20, 30, 128);
        let mut pixel = [u32::from_ne_bytes([100, 50, 25, 128])];
        pack_premultiplied_for_softbuffer(&mut pixel, background);
        assert_eq!(pixel[0], 32 | (55 << 8) | (102 << 16) | (192 << 24));
        // Nothing drawn over a clear background stays fully transparent.
        let mut clear = [0_u32];
        pack_premultiplied_for_softbuffer(&mut clear, Color::from_rgba8(0, 0, 0, 0));
        assert_eq!(clear[0], 0);
    }

    #[test]
    fn transparent_surfaces_pick_a_composited_alpha_mode_and_premultiply_for_it() {
        use wgpu::CompositeAlphaMode::*;
        assert_eq!(
            surface_alpha(&[Opaque, PreMultiplied], false),
            (Auto, false)
        );
        assert_eq!(
            surface_alpha(&[Opaque, PreMultiplied, PostMultiplied], true),
            (PreMultiplied, true)
        );
        assert_eq!(
            surface_alpha(&[Opaque, PostMultiplied], true),
            (PostMultiplied, cfg!(target_os = "macos"))
        );
        assert_eq!(surface_alpha(&[Opaque, Inherit], true), (Inherit, true));
        // DX12 window swap chains: opaque, the window shows no alpha.
        assert_eq!(surface_alpha(&[Opaque], true), (Auto, false));
    }

    #[test]
    fn graphics_fault_signal_coalesces_to_the_most_severe_pending_fault() {
        let signals = GraphicsSignals::default();
        signals.record(GraphicsFault {
            kind: GraphicsFaultKind::Validation,
            message: "validation".into(),
        });
        signals.record(GraphicsFault {
            kind: GraphicsFaultKind::Internal,
            message: "internal".into(),
        });
        signals.record(GraphicsFault {
            kind: GraphicsFaultKind::DeviceLost,
            message: "lost".into(),
        });
        signals.record(GraphicsFault {
            kind: GraphicsFaultKind::OutOfMemory,
            message: "oom".into(),
        });

        let fault = signals.take().unwrap();
        assert_eq!(fault.kind, GraphicsFaultKind::OutOfMemory);
        assert_eq!(fault.message, "oom");
        assert!(signals.take().is_none());
    }

    #[cfg(feature = "vello-gpu")]
    #[test]
    fn a_loss_told_again_to_the_windows_restored_callback_is_recovered_unless_the_renderer_let_go()
    {
        use super::{Wake, watch_faults};
        use crate::runtime::{GraphicsFaultAction, graphics_fault_action};
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };

        /// The window: how many times a fault woke it.
        #[derive(Default)]
        struct Woken(AtomicUsize);
        impl Wake for Woken {
            fn wake(&self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let _turn = super::occlusion_tests::gpu_turn();
        let device = || {
            let instance =
                wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
            let adapter = pollster::block_on(instance.request_adapter(&Default::default()))
                .expect("a GPU adapter");
            // The queue too: a device whose queue is gone tells no end.
            pollster::block_on(adapter.request_device(&Default::default())).expect("a GPU device")
        };
        // A destroyed device's end is told at its next maintenance, to the callback it has then.
        let maintain = |device: &wgpu::Device| {
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
        };

        let (gpu, _queue) = device();
        let signals = Arc::new(GraphicsSignals::default());
        let window = Arc::new(Woken::default());
        watch_faults(&gpu, &signals, &window);
        // A scene's Bevy has the callback while its world starts: it hears of the loss first.
        gpu.set_device_lost_callback(|_, _| {});
        gpu.destroy();
        maintain(&gpu);
        // The window's callback put back hears of it next, as `Destroyed`.
        watch_faults(&gpu, &signals, &window);
        maintain(&gpu);
        let fault = signals.take().expect("the loss is the window's fault");
        assert_eq!(
            graphics_fault_action(fault.kind),
            GraphicsFaultAction::RecoverDevice
        );
        assert_eq!(window.0.load(Ordering::SeqCst), 1, "woken to recover");

        // The renderer dropped (released, switched or recovered) while a scene still holds its
        // device, which then ends.
        let (gpu, _queue) = device();
        let signals = Arc::new(GraphicsSignals::default());
        let window = Arc::new(Woken::default());
        watch_faults(&gpu, &signals, &window);
        drop(signals);
        gpu.destroy();
        maintain(&gpu);
        assert_eq!(
            window.0.load(Ordering::SeqCst),
            0,
            "the teardown wakes nothing"
        );
    }

    #[test]
    fn persistent_surface_failures_have_bounded_escalation_thresholds() {
        assert_eq!(surface_failure_threshold(SurfaceIssue::Lost), Some(2));
        assert_eq!(surface_failure_threshold(SurfaceIssue::Outdated), Some(8));
        assert_eq!(surface_failure_threshold(SurfaceIssue::Timeout), Some(120));
        assert_eq!(surface_failure_threshold(SurfaceIssue::Occluded), None);
        assert_eq!(surface_failure_threshold(SurfaceIssue::Validation), None);
    }
}

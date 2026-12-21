// Glyph, span and image lookups run per glyph and per box of every frame: Fx, not SipHash.
#[cfg(feature = "fxhash")]
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
#[cfg(not(feature = "fxhash"))]
use std::collections::{HashMap, HashSet};
use std::{ffi::c_void, mem::size_of, ptr, sync::Arc};

use crate::d3d11_backdrop::{BackdropBox, HostBackdrop};
use crate::d3d11_overlay::{Composition, LayerFormat, LayerTarget, OverlayPlacement};
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, LineCap, LineJoin,
    StrokeOptions, StrokeTessellator, StrokeVertex, VertexBuffers,
    math::{Point as LyonPoint, point},
    path::Path as LyonPath,
};
use swash::{
    FontRef, GlyphId,
    scale::{Render as SwashRender, ScaleContext, Source, StrikeWith, image::Content},
    zeno::{Format as SwashFormat, Vector as SwashVector},
};
use vello::{
    kurbo::{Affine, BezPath, Cap, Join, PathEl, Point, RoundedRect, Shape, Stroke, dash},
    peniko::{Color, Fill, FontData, ImageAlphaType, ImageData, ImageFormat},
};
use windows::{
    Win32::{
        Foundation::{HMODULE, HWND},
        Graphics::{
            Direct3D::{D3D_FEATURE_LEVEL_11_0, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST},
            Direct3D11::{
                D3D11_BIND_DEPTH_STENCIL, D3D11_BIND_INDEX_BUFFER, D3D11_BIND_SHADER_RESOURCE,
                D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA,
                D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA, D3D11_BUFFER_DESC,
                D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_EQUAL, D3D11_CPU_ACCESS_WRITE,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CREATE_DEVICE_VIDEO_SUPPORT,
                D3D11_CULL_NONE, D3D11_DEPTH_STENCIL_DESC, D3D11_DEPTH_WRITE_MASK_ZERO,
                D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_FILTER_MIN_MAG_MIP_POINT,
                D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA, D3D11_MAP_WRITE_DISCARD,
                D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC,
                D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
                D3D11_STENCIL_OP_DECR_SAT, D3D11_STENCIL_OP_INCR_SAT, D3D11_STENCIL_OP_KEEP,
                D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_TEXTURE2D_DESC,
                D3D11_USAGE_DEFAULT, D3D11_USAGE_DYNAMIC, D3D11_USAGE_IMMUTABLE, D3D11_VIEWPORT,
                D3D11CreateDevice, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilState,
                ID3D11DepthStencilView, ID3D11Device, ID3D11DeviceContext, ID3D11InputLayout,
                ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView,
                ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
            },
            Dxgi::{
                Common::DXGI_ALPHA_MODE_PREMULTIPLIED,
                Common::{
                    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_FORMAT_D24_UNORM_S8_UINT, DXGI_FORMAT_R8_UNORM,
                    DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R32_UINT,
                    DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R32G32B32A32_FLOAT, DXGI_SAMPLE_DESC,
                },
                CreateDXGIFactory1, DXGI_PRESENT, DXGI_PRESENT_PARAMETERS, DXGI_SCALING_STRETCH,
                DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD,
                DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIFactory2,
                IDXGISwapChain1,
            },
        },
    },
    core::PCSTR,
};
use winit::{
    raw_window_handle::{HasWindowHandle, RawWindowHandle},
    window::Window,
};

use crate::paint::{
    FauxBold, GlassParams, GradientGeometry, PaintGlyph, PaintGradient, PaintTarget,
};

/// Glyph caches are pages of these edges up to these counts, made as glyphs need them
/// (coverage: 4 MiB, ClearType's RGBA 16 MiB; colour: 16 MiB, ~780 emoji of 64 device
/// pixels, an emoji picker at 200 %, in 1 MiB steps); a full cache empties its least
/// recently used page that the frame does not draw.
const GLYPH_ATLAS_SIZE: u32 = 1024;
const MAX_GLYPH_ATLASES: usize = 4;
const COLOR_GLYPH_ATLAS_SIZE: u32 = 512;
const MAX_COLOR_GLYPH_ATLASES: usize = 16;
/// Path fills' edge coverage (`D3d11Graphics::path_mask`) has pages of its own, as many of
/// `GLYPH_ATLAS_SIZE` (4 MiB), emptied the same way. With two, one held by static icons and
/// the other by this frame's paths, paths drawn anew every frame found no page to empty.
const MAX_PATH_ATLASES: usize = 4;

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum D3d11Error {
    RecoverDevice(String),
    FatalGpu(String),
    Request(String),
}

/// What a painter hands `push_vertex`, with the index of its draw's state (`vertex_state`).
#[derive(Clone, Copy, Default)]
struct VertexIn {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    mode: f32,
    /// Blurred rounded-rect shadow: half width, half height, corner radius,
    /// gaussian sigma, all in device pixels. Zero for every other mode.
    params: [f32; 4],
}

/// A vertex as the GPU reads it (64 bytes): the per-vertex fields and the index of its
/// draw's `VertexState` (nine float4 the vertex shader loads from `states`).
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Vertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
    mode: f32,
    params: [f32; 4],
    dev: [f32; 2],
    state: u32,
}

/// A draw's clip, shape and mask, in the order the shader loads them. `clip`: antialiased
/// rounded clip in device pixels (x0, y0, x1, y1; x0 > x1: none), `clip_radii` its corner
/// radii, `clip_m0`/`clip_m1` device pixels to the clip's own space (x' = a x + c y + e,
/// y' = b x + d y + f as (a, b, c, d) and (e, f, pixels per clip unit, 0)). `mask`: CSS
/// `mask-image` start and axis (or centre and inverse radii, or centre and start angle),
/// `mask_stops` t0, t1 and their alphas, `mask_mode`.x 0 none, 1 linear, 2 radial, 3 conic.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct VertexState {
    clip: [f32; 4],
    clip_radii: [f32; 4],
    clip_m0: [f32; 4],
    clip_m1: [f32; 4],
    shape: [f32; 4],
    inner: [f32; 4],
    mask: [f32; 4],
    mask_stops: [f32; 4],
    mask_mode: [f32; 4],
}

impl VertexState {
    /// No clip, mask or shape: entry 0 of every frame's states.
    const PLAIN: VertexState = VertexState {
        clip: NO_CLIP.rect,
        clip_radii: NO_CLIP.radii,
        clip_m0: NO_CLIP.m0,
        clip_m1: NO_CLIP.m1,
        shape: [0.0; 4],
        inner: [0.0; 4],
        mask: [0.0; 4],
        mask_stops: [0.0; 4],
        mask_mode: [0.0; 4],
    };

    fn key(&self) -> [u32; 36] {
        let mut key = [0_u32; 36];
        let values: &[f32] = bytemuck::cast_slice(std::slice::from_ref(self));
        for (slot, value) in key.iter_mut().zip(values) {
            *slot = value.to_bits();
        }
        key
    }
}

unsafe impl bytemuck::Zeroable for VertexState {}
unsafe impl bytemuck::Pod for VertexState {}

/// A linear alpha ramp the pixel shader applies to every draw (`mask-image`).
#[derive(Clone, Copy, PartialEq, Debug)]
struct ShaderMask {
    axis: [f32; 4],
    stops: [f32; 4],
    mode: f32,
}

const NO_MASK: ShaderMask = ShaderMask {
    axis: [0.0; 4],
    stops: [0.0; 4],
    mode: 0.0,
};

impl ShaderMask {
    /// A linear gradient's alpha as a ramp between its first and last stop, in device
    /// pixels through `transform`; None for other gradients (left unmasked).
    fn of(gradient: &PaintGradient, transform: Affine) -> Option<Self> {
        let (first, last) = (gradient.stops.first()?, gradient.stops.last()?);
        // Linear: t along the axis. Radial: t in ray units, mapped to the 0..1 offsets
        // below by the ray's start and end (an axis-aligned transform scales the radii).
        let (axis, mode, ray) = match gradient.geometry {
            GradientGeometry::Linear { start, end } => {
                let (start, end) = (transform * start, transform * end);
                let axis = end - start;
                let length2 = axis.hypot2();
                if length2 < 1e-9 {
                    return None;
                }
                (
                    [
                        start.x as f32,
                        start.y as f32,
                        (axis.x / length2) as f32,
                        (axis.y / length2) as f32,
                    ],
                    1.0,
                    (0.0, 1.0),
                )
            }
            GradientGeometry::Radial {
                center,
                radius_x,
                radius_y,
                start,
                end,
            } => {
                let coeffs = transform.as_coeffs();
                let (sx, sy) = (coeffs[0].hypot(coeffs[1]), coeffs[2].hypot(coeffs[3]));
                let (rx, ry) = (radius_x * sx, radius_y * sy);
                if rx < 1e-6 || ry < 1e-6 || end <= start {
                    return None;
                }
                let centre = transform * center;
                (
                    [
                        centre.x as f32,
                        centre.y as f32,
                        (1.0 / rx) as f32,
                        (1.0 / ry) as f32,
                    ],
                    2.0,
                    (start, end),
                )
            }
            GradientGeometry::Conic {
                center,
                from,
                start,
                end,
            } => {
                if end <= start {
                    return None;
                }
                let centre = transform * center;
                (
                    [centre.x as f32, centre.y as f32, from as f32, 0.0],
                    3.0,
                    (start, end),
                )
            }
        };
        let in_ray = |offset: f32| (ray.0 + f64::from(offset) * (ray.1 - ray.0)) as f32;
        // The ramp runs between the last stop still at the first alpha and the first
        // stop already at the last one (`black 60%, transparent` fades over 60–100 %).
        let alpha = |stop: &(f32, Color)| stop.1.components[3];
        let t0 = gradient
            .stops
            .iter()
            .take_while(|stop| (alpha(stop) - alpha(first)).abs() < 1e-4)
            .last()
            .map_or(first.0, |stop| stop.0);
        let t1 = gradient
            .stops
            .iter()
            .rev()
            .take_while(|stop| (alpha(stop) - alpha(last)).abs() < 1e-4)
            .last()
            .map_or(last.0, |stop| stop.0);
        let t1 = if t1 > t0 { t1 } else { t0 + 1e-4 };
        Some(Self {
            axis,
            stops: [
                in_ray(t0),
                in_ray(t1),
                first.1.components[3],
                last.1.components[3],
            ],
            mode,
        })
    }
}

/// A clip the pixel shader applies: rectangle and radii in its own space, and
/// the map from device pixels into that space.
#[derive(Clone, Copy, PartialEq, Debug)]
struct ShaderClip {
    rect: [f32; 4],
    radii: [f32; 4],
    m0: [f32; 4],
    m1: [f32; 4],
}

impl ShaderClip {
    const IDENTITY_M0: [f32; 4] = [1.0, 0.0, 0.0, 1.0];
    const IDENTITY_M1: [f32; 4] = [0.0, 0.0, 1.0, 0.0];

    fn device(rect: [f32; 4], radii: [f32; 4]) -> Self {
        Self {
            rect,
            radii,
            m0: Self::IDENTITY_M0,
            m1: Self::IDENTITY_M1,
        }
    }

    fn axis_aligned(&self) -> bool {
        self.m0 == Self::IDENTITY_M0 && self.m1 == Self::IDENTITY_M1
    }
}

/// No analytic clip.
const NO_CLIP: ShaderClip = ShaderClip {
    rect: [1.0, 1.0, -1.0, -1.0],
    radii: [0.0; 4],
    m0: ShaderClip::IDENTITY_M0,
    m1: ShaderClip::IDENTITY_M1,
};

unsafe impl bytemuck::Zeroable for Vertex {}
unsafe impl bytemuck::Pod for Vertex {}

/// A texture's view and a number no other texture gets: tile hashes and popups know textures
/// by it, as a freed texture's address may go to a new one.
#[derive(Clone)]
pub(crate) struct TextureView {
    view: ID3D11ShaderResourceView,
    id: u64,
}

impl TextureView {
    pub(crate) fn new(view: ID3D11ShaderResourceView) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self {
            view,
            id: NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        }
    }
}

#[derive(Clone)]
enum TextureRef {
    Solid,
    Glyph(TextureView),
    /// An RGBA ClearType atlas page, drawn with `ps_cleartype` (see `cleartype`).
    ClearType(TextureView),
    Image(TextureView),
    /// A `<video>` picture: the same texture shows a new picture each generation.
    /// Its node id: a video in its own composition layer is drawn as a hole.
    Video(VideoView, u64, Arc<str>),
    /// A `<surface>` by node id: clears the UI's alpha over its composition layer
    /// (draws nothing while it has none).
    Hole(Arc<str>),
}

/// How long a composition must have held no layer before the window leaves it: a switch
/// builds a swap chain and presents the whole window, and a spinner shown once per request or
/// a video scrolled out and back would otherwise switch on every appearance.
pub(crate) const LEAVE_COMPOSITION_AFTER: std::time::Duration = std::time::Duration::from_secs(2);

/// Whether a window in composition goes back to its own swap chain (whose presents name the
/// rectangles that changed): it is opaque, has no system backdrop and has composed no layer
/// for `LEAVE_COMPOSITION_AFTER` (`empty_for` is None while a layer shows).
pub(crate) fn leaves_composition(
    transparent: bool,
    backdrop: bool,
    empty_for: Option<std::time::Duration>,
) -> bool {
    !transparent && !backdrop && empty_for.is_some_and(|empty| empty >= LEAVE_COMPOSITION_AFTER)
}

/// A spinner this frame hands to DWM: its pixels and how it shows and turns.
struct SpinRequest {
    id: String,
    key: u64,
    image: ImageData,
    shown: crate::d3d11_overlay::SpinPlacement,
    /// Degrees it is at now.
    angle: f32,
}

/// A `<surface>` this frame shows: where its producer's swap chain goes.
struct SurfaceRequest {
    id: String,
    placement: OverlayPlacement,
}

/// What a `<video>` texture holds: RGBA, or the decoder's NV12 planes converted while drawn.
#[derive(Clone)]
pub(crate) enum VideoView {
    Rgba(TextureView),
    Nv12 {
        /// Its id stands for the texture both planes are of.
        luma: TextureView,
        chroma: ID3D11ShaderResourceView,
        /// The picture's share of the texture (a decoder pads 1080 to 1088).
        uv: [f32; 2],
        /// The texture and array slice holding the picture, to copy it into a
        /// composition layer as is.
        source: Option<(ID3D11Texture2D, u32)>,
    },
}

impl VideoView {
    fn first(&self) -> &TextureView {
        match self {
            Self::Rgba(view) | Self::Nv12 { luma: view, .. } => view,
        }
    }
}

/// An overlay this frame draws past the window (`PaintTarget::begin_beyond_root`): its commands
/// and where it takes the pointer (device pixels of the window's client area).
struct BeyondRequest {
    id: String,
    region: Vec<vello::kurbo::Rect>,
    commands: std::ops::Range<usize>,
}

/// A video this frame could show in its own layer.
struct OverlayRequest {
    id: String,
    size: (u32, u32),
    bt709: bool,
    placement: OverlayPlacement,
    view: VideoView,
}

const PUNCH_HASH: u64 = 0x7075_6e63_685f_6c61;

fn hash_str(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
    })
}

/// Where a video picture can go as a composition layer: axis-aligned, opaque,
/// clipped at most by one axis-aligned rounded rectangle and no stencil clip.
/// `None` keeps it in the UI frame (rotated, translucent, clipped by a path).
fn overlay_placement(
    transform: Affine,
    width: f64,
    height: f64,
    clip: &ShaderClip,
    opacity: f32,
    stencil: bool,
) -> Option<OverlayPlacement> {
    if stencil || opacity < 0.999 || width <= 0.0 || height <= 0.0 {
        return None;
    }
    let [a, b, c, d, e, f] = transform.as_coeffs();
    if b.abs() > 1e-6 || c.abs() > 1e-6 || a <= 0.0 || d <= 0.0 {
        return None;
    }
    let dest = [
        e as f32,
        f as f32,
        (e + a * width) as f32,
        (f + d * height) as f32,
    ];
    let clip = if clip.rect[0] > clip.rect[2] {
        None
    } else if clip.axis_aligned() {
        Some((clip.rect, clip.radii))
    } else {
        return None;
    };
    Some(OverlayPlacement { dest, clip })
}

/// A frame's geometry kept for the next one to reuse.
#[derive(Default)]
struct RecordedFrame {
    vertices: Vec<Vertex>,
    states: Vec<VertexState>,
    indices: Vec<u32>,
    commands: Vec<DrawCommand>,
    spans: HashMap<u64, RecordedSpan>,
    /// Per command: its damage hash and unclipped window bounds, as that frame computed them.
    hashes: Vec<u64>,
    raw_bounds: Vec<[f32; 4]>,
}

/// Where a recorded subtree's geometry sits: its commands, indices and vertices.
#[derive(Clone, Copy)]
struct RecordedSpan {
    commands: (usize, usize),
    indices: (usize, usize),
    vertices: (usize, usize),
    /// The shader clip and the stencil clips open where the span starts. Its geometry
    /// assumes them: a nested clip can move an enclosing rounded clip from the shader
    /// to the stencil for the rest of its layer (`push_clip`), and the same subtree
    /// then paints different vertices and clip commands.
    clip: ShaderClip,
    stencil: usize,
    /// Painted for a popup past the window: its glyphs are grayscale (ClearType needs an
    /// opaque target), so it is reused only there.
    beyond: bool,
}

#[derive(Clone)]
enum DrawCommand {
    Draw {
        first: u32,
        count: u32,
        texture: TextureRef,
    },
    PushClip {
        first: u32,
        count: u32,
    },
    PopClip {
        first: u32,
        count: u32,
    },
    /// Liquid glass: two blur passes over the backdrop copy, then the glass quad.
    Glass {
        blur_h: (u32, u32),
        blur_v: (u32, u32),
        quad: (u32, u32),
        /// Window pixels the blur reads and writes (`glass_region`): the box plus six
        /// sigmas, the refraction and two pixels (and the blend when merged); a plain
        /// blur's lies inside the box, its straddled edge pixels left out.
        region: [u32; 4],
        /// sigma, saturate, refraction, highlight, magnify (sigma and refraction in device pixels).
        params: [f32; 5],
        /// `backdrop-filter` colour functions (`BackdropFilter::stages`).
        colors: crate::paint::BackdropStages,
        /// Device pixels between the backdrop samples the stages before the blur run on: one
        /// per CSS px, as on Vello (`glass::gpu_scale`).
        spacing: f32,
        /// Glass commands of one frame with the same non-zero key are drawn as one
        /// surface whose shapes join smoothly (`merge_glass`).
        merge: u64,
        /// Device pixels over which two merged shapes bridge.
        blend: f32,
        /// The shapes of the surface: centre x, y, half width, height, corner radius (device
        /// pixels), opacity. The first is the box this command was appended for.
        shapes: Vec<[f32; 6]>,
    },
}

/// Shapes one glass surface can fuse (the pixel shader's `glassShapes`).
const MAX_GLASS_SHAPES: usize = 8;

/// `ps_glass_filtered` and the buffer it reads a glass's colour stages from (`glassFilter`):
/// `capacity` float4s.
struct GlassFilter {
    shader: ID3D11PixelShader,
    buffer: ID3D11Buffer,
    view: ID3D11ShaderResourceView,
    capacity: usize,
}

/// What one glass draw uploads: the material, the backdrop region and the shapes.
struct GlassSurface<'a> {
    params: [f32; 5],
    region: [u32; 4],
    blend: f32,
    shapes: &'a [[f32; 6]],
}

/// Two window-sized textures the glass passes ping-pong through: the backdrop
/// copy, blurred horizontally into the second and back vertically into the first.
struct Backdrop {
    textures: [ID3D11Texture2D; 2],
    views: [ID3D11ShaderResourceView; 2],
    targets: [ID3D11RenderTargetView; 2],
}

struct CachedImage {
    _texture: ID3D11Texture2D,
    view: TextureView,
    signature: (u64, u32, u32, ImageFormat, ImageAlphaType),
}

/// A texture written again with each new picture of its key, kept while its size is.
struct Picture {
    texture: ID3D11Texture2D,
    view: TextureView,
    size: (u32, u32),
    generation: u64,
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
struct GlyphKey {
    font_id: u64,
    font_index: u32,
    font_size_64: u32,
    glyph_id: u32,
    subpixel_x: u8,
    subpixel_y: u8,
    /// The variable-font instance (`D3d11Graphics::glyph_coords`); 0 for none.
    coords: u32,
    /// `GlyphSynthesis` as bits (0: none).
    skew: u32,
    bold: u32,
}

/// Glyph-cache entries holding no atlas space (blank glyphs, glyphs in textures of their own,
/// ones a rasterizer declined), with the last frame each was looked up. An entry goes once a
/// frame that added entries passes without its lookup: keys that change every frame (an
/// animated skew or scale) would otherwise pile up, as no page eviction ever reaches them.
/// A frame adding none keeps them all: one reusing spans draws their glyphs without looking
/// them up. A reused span's draw holds the texture it samples.
struct UnpagedGlyphs<V> {
    entries: HashMap<GlyphKey, (V, u64)>,
    added: bool,
}

impl<V> Default for UnpagedGlyphs<V> {
    fn default() -> Self {
        Self {
            entries: HashMap::default(),
            added: false,
        }
    }
}

impl<V: Clone> UnpagedGlyphs<V> {
    fn get(&mut self, key: &GlyphKey, frame: u64) -> Option<V> {
        let (value, used) = self.entries.get_mut(key)?;
        *used = frame;
        Some(value.clone())
    }

    fn insert(&mut self, key: GlyphKey, value: V, frame: u64) {
        self.added = true;
        self.entries.insert(key, (value, frame));
    }

    /// At the start of `frame`: drops what the frame before did not look up, if it added any.
    fn prune(&mut self, frame: u64) {
        if std::mem::take(&mut self.added) {
            self.entries.retain(|_, (_, used)| *used + 1 >= frame);
        }
    }
}

/// How a glyph of a face its family lacks is drawn: slanted by `skew` (device x per device
/// y, down; faux italic or a CSS skew) and emboldened by a second pass `bold` device pixels to
/// the right (faux bold, `PaintTarget::draw_bold_glyphs`), both into the one bitmap.
#[derive(Clone, Copy, Default, PartialEq)]
struct GlyphSynthesis {
    skew: f32,
    bold: f32,
}

impl GlyphSynthesis {
    /// swash's transform for the slant: its outlines run y up.
    fn transform(self) -> Option<swash::zeno::Transform> {
        (self.skew != 0.0).then(|| swash::zeno::Transform::new(1.0, 0.0, -self.skew, 1.0, 0.0, 0.0))
    }
}

/// What the two passes of a faux bold leave of two masks of `texel` bytes per pixel, placed
/// as swash places images (left, top above the baseline, width, height): each pixel the
/// source-over of both, as drawing one over the other does.
fn union_masks(
    a: (i32, i32, u32, u32, &[u8]),
    b: (i32, i32, u32, u32, &[u8]),
    texel: usize,
) -> (i32, i32, u32, u32, Vec<u8>) {
    let empty = |mask: &(i32, i32, u32, u32, &[u8])| mask.2 == 0 || mask.3 == 0;
    if empty(&b) {
        return (a.0, a.1, a.2, a.3, a.4.to_vec());
    }
    if empty(&a) {
        return (b.0, b.1, b.2, b.3, b.4.to_vec());
    }
    let left = a.0.min(b.0);
    let top = a.1.max(b.1);
    let right = (a.0 + a.2 as i32).max(b.0 + b.2 as i32);
    let bottom = (a.3 as i32 - a.1).max(b.3 as i32 - b.1);
    let (width, height) = ((right - left) as usize, (bottom + top) as usize);
    let mut out = vec![0_u8; width * height * texel];
    for (mask_left, mask_top, mask_width, mask_height, data) in [a, b] {
        let (dx, dy) = ((mask_left - left) as usize, (top - mask_top) as usize);
        let row = mask_width as usize * texel;
        for y in 0..mask_height as usize {
            let source = &data[y * row..(y + 1) * row];
            let start = ((dy + y) * width + dx) * texel;
            for (to, from) in out[start..start + row].iter_mut().zip(source) {
                let (o, s) = (u32::from(*to), u32::from(*from));
                *to = (o + s - (o * s + 127) / 255) as u8;
            }
        }
    }
    (left, top, width as u32, height as u32, out)
}

#[derive(Clone)]
struct GlyphEntry {
    view: Option<TextureView>,
    /// The atlas page holding it; None for a blank glyph or a texture of its own.
    page: Option<usize>,
    /// RGBA (a colour emoji) instead of coverage.
    color: bool,
    uv: [f32; 4],
    left: i32,
    top: i32,
    width: u32,
    height: u32,
}

/// A path fill's coverage as `D3d11PaintTarget::fill_coverage` draws it, relative to the
/// pixel its box starts on: the rects it covers whole, and its edge pixels with where they
/// sit in `view`: on `page` of `D3d11Graphics::path_atlases`, or in a texture of their own
/// (larger than a page, or no page had room) (None: it has no edge pixels).
struct PathMask {
    page: Option<usize>,
    view: Option<TextureView>,
    solid: Vec<[u16; 4]>,
    edges: Vec<([u16; 4], [f32; 4])>,
}

/// A mask whose edges are larger than a path page, with the bytes it holds (texels, key and
/// runs) and the last frame it was drawn (`D3d11Graphics::glyph_frame`).
struct OwnMask {
    mask: Arc<PathMask>,
    bytes: usize,
    drawn: u64,
}

/// Path fills' coverage by `path_mask_key`: on a path page while the page keeps it, in a
/// texture of its own while `OWN_BYTES` holds it with the ones drawn since.
#[derive(Default)]
struct PathMasks {
    masks: HashMap<Box<[u64]>, Arc<PathMask>>,
    /// Per path page, the bytes of the keys of the masks on it.
    key_bytes: [usize; MAX_PATH_ATLASES],
    own: HashMap<Box<[u64]>, OwnMask>,
    own_bytes: usize,
}

impl PathMasks {
    /// The bytes of keys a page's masks may hold. Texels alone bound how many masks a page
    /// keeps, not how long their outlines are: a 10 000-point chart line stroked anew each
    /// frame keys ~1 MB for a few thousand texels.
    const PAGE_KEY_BYTES: usize = 4 << 20;
    /// The bytes masks in textures of their own may hold: a hairline crosshatch over a
    /// 1280×1000 window holds ~4 MB.
    const OWN_BYTES: usize = 16 << 20;

    /// The mask kept under `key`, drawn in `frame`.
    fn get(&mut self, key: &[u64], frame: u64) -> Option<Arc<PathMask>> {
        if let Some(mask) = self.masks.get(key) {
            return Some(mask.clone());
        }
        let own = self.own.get_mut(key)?;
        own.drawn = frame;
        Some(own.mask.clone())
    }

    /// Keeps `mask`, in a texture of its own and holding `bytes` besides its key, under `key`,
    /// drawn in `frame`: the masks drawn longest ago go to make room. One larger than all of
    /// them together is not kept.
    fn insert_own(&mut self, key: Box<[u64]>, mask: Arc<PathMask>, bytes: usize, frame: u64) {
        let bytes = bytes + size_of_val(&*key);
        if bytes > Self::OWN_BYTES {
            return;
        }
        if self.own_bytes + bytes > Self::OWN_BYTES {
            let mut drawn: Vec<(u64, usize)> = self
                .own
                .values()
                .map(|own| (own.drawn, own.bytes))
                .collect();
            drawn.sort_unstable();
            let (mut freed, mut last) = (0, 0);
            for (frame, held) in drawn {
                if self.own_bytes - freed + bytes <= Self::OWN_BYTES {
                    break;
                }
                (freed, last) = (freed + held, frame);
            }
            self.own.retain(|_, own| own.drawn > last);
            self.own_bytes = self.own.values().map(|own| own.bytes).sum();
        }
        self.own_bytes += bytes;
        self.own.insert(
            key,
            OwnMask {
                mask,
                bytes,
                drawn: frame,
            },
        );
    }

    /// Whether masks may still go on `page`.
    fn page_open(&self, page: usize) -> bool {
        self.key_bytes[page] < Self::PAGE_KEY_BYTES
    }

    /// Keeps `mask`, on `page`, under `key`, unless that key alone is more than a page holds.
    fn insert(&mut self, page: usize, key: Box<[u64]>, mask: Arc<PathMask>) {
        let bytes = size_of_val(&*key);
        if bytes <= Self::PAGE_KEY_BYTES {
            self.key_bytes[page] += bytes;
            self.masks.insert(key, mask);
        }
    }

    /// Forgets the masks on `page`, emptied for others.
    fn evict(&mut self, page: usize) {
        self.masks.retain(|_, mask| mask.page != Some(page));
        self.key_bytes[page] = 0;
    }
}

/// The widest run of edge pixels a path mask packs, and the width of the rows it packs them
/// in on a path page.
const PATH_ROW: u16 = 256;

/// Where the runs of a path mask's edge pixels (`columns` wide, four rows tall, in order) go:
/// in rows `PATH_ROW` wide on a path page when they fit one (true), else in rows as wide as
/// a texture of their own can be. Each run's top-left, and the width and height they take.
fn pack_edge_runs(columns: &[u16]) -> (bool, Vec<(u32, u32)>, u32, u32) {
    let pack = |row: u32| {
        let (mut x, mut y, mut width) = (0, 0, 0);
        let places: Vec<(u32, u32)> = columns
            .iter()
            .map(|&columns| {
                let columns = u32::from(columns);
                if x + columns > row {
                    (x, y) = (0, y + 4);
                }
                let place = (x, y);
                x += columns;
                width = width.max(x);
                place
            })
            .collect();
        (places, width, y + 4)
    };
    // A page leaves a texel of gap after each allocation.
    let (places, width, height) = pack(u32::from(PATH_ROW));
    if width < GLYPH_ATLAS_SIZE && height < GLYPH_ATLAS_SIZE {
        return (true, places, width, height);
    }
    let (places, width, height) = pack(D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION);
    (false, places, width, height)
}

/// What tells path fills' coverage apart, exactly: the fill rule, the size of the box it is
/// cut to, and each element of the outline with its points from `origin`, bit for bit.
fn path_mask_key(fill: Fill, path: &BezPath, origin: Point, size: (u16, u16)) -> Box<[u64]> {
    use vello::kurbo::PathEl;
    let mut key = vec![
        u64::from(fill == Fill::EvenOdd),
        u64::from(size.0) << 16 | u64::from(size.1),
    ];
    for element in path.elements() {
        let (tag, points): (u64, &[Point]) = match element {
            PathEl::MoveTo(a) => (0, std::slice::from_ref(a)),
            PathEl::LineTo(a) => (1, std::slice::from_ref(a)),
            PathEl::QuadTo(a, b) => (2, &[*a, *b]),
            PathEl::CurveTo(a, b, c) => (3, &[*a, *b, *c]),
            PathEl::ClosePath => (4, &[]),
        };
        key.push(tag);
        for point in points {
            key.push((point.x - origin.x).to_bits());
            key.push((point.y - origin.y).to_bits());
        }
    }
    key.into_boxed_slice()
}

/// The strips of `path` (device pixels) cut to the `size` box from `origin`, from the CPU
/// renderer's rasterizer: each pixel's coverage by area.
fn path_strips(
    fill: Fill,
    path: &BezPath,
    origin: Point,
    size: (u16, u16),
) -> vello_common::strip_generator::StripStorage {
    use vello_common::fearless_simd::Level;
    use vello_common::strip_generator::{StripGenerator, StripStorage};
    let level = Level::try_detect().unwrap_or(Level::baseline());
    let mut strips = StripStorage::default();
    StripGenerator::new(size.0, size.1, level).generate_filled_path(
        path.iter(),
        fill,
        Affine::translate(-origin.to_vec2()),
        None,
        &mut strips,
        None,
    );
    strips
}

/// The pages an allocation goes on: glyphs' coverage, colour glyphs, paths' coverage.
#[derive(Clone, Copy, PartialEq)]
enum Pages {
    Coverage,
    Color,
    Paths,
}

struct GlyphAtlas {
    _texture: ID3D11Texture2D,
    view: TextureView,
    /// Edge in texels, and bytes per texel (1: coverage, 4: RGBA).
    size: u32,
    texel_bytes: u32,
    x: u32,
    y: u32,
    row_height: u32,
    /// The last frame a glyph of it was looked up (`D3d11Graphics::glyph_frame`).
    last_used: u64,
}

impl GlyphAtlas {
    fn fits(&self, width: u32, height: u32) -> bool {
        width.max(1) <= self.size && height.max(1) <= self.size
    }

    fn allocate(&mut self, width: u32, height: u32) -> Option<(u32, u32)> {
        let width = width.max(1);
        let height = height.max(1);
        if !self.fits(width, height) {
            return None;
        }
        if self.x + width > self.size {
            self.x = 0;
            self.y = self.y.saturating_add(self.row_height);
            self.row_height = 0;
        }
        if self.y + height > self.size {
            return None;
        }
        let pos = (self.x, self.y);
        self.x += width;
        self.row_height = self.row_height.max(height);
        Some(pos)
    }

    fn upload(
        &self,
        context: &ID3D11DeviceContext,
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        data: &[u8],
    ) {
        let region = windows::Win32::Graphics::Direct3D11::D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right: x + width,
            bottom: y + height,
            back: 1,
        };
        unsafe {
            context.UpdateSubresource(
                &self._texture,
                0,
                Some(&region),
                data.as_ptr().cast(),
                width * self.texel_bytes,
                0,
            )
        };
    }

    /// Empties it for other glyphs; the texels go back to zero, as the gaps between glyphs
    /// are on a new page.
    fn reset(&mut self, context: &ID3D11DeviceContext) {
        (self.x, self.y, self.row_height) = (0, 0, 0);
        let zeros = vec![0_u8; (self.size * self.size * self.texel_bytes) as usize];
        self.upload(context, 0, 0, self.size, self.size, &zeros);
    }
}

/// Per page, whether a draw of `commands` samples it.
fn sampled_pages(atlases: &[GlyphAtlas], commands: &[DrawCommand]) -> Vec<bool> {
    let mut sampled = vec![false; atlases.len()];
    for command in commands {
        if let DrawCommand::Draw {
            texture: TextureRef::Glyph(view) | TextureRef::ClearType(view),
            ..
        } = command
            && let Some(page) = atlases.iter().position(|atlas| atlas.view.id == view.id)
        {
            sampled[page] = true;
        }
    }
    sampled
}

/// Which of `pages` (index, last use) a full glyph cache empties: never one this frame
/// draws (`now`; its draws run after every upload), rather one last frame did not
/// (`before`: spans of it this frame may still reuse), then the least recently used.
fn page_to_evict(
    pages: impl IntoIterator<Item = (usize, u64)>,
    now: &[bool],
    before: &[bool],
) -> Option<usize> {
    pages
        .into_iter()
        .filter(|&(page, _)| !now[page])
        .min_by_key(|&(page, last_used)| (before[page], last_used))
        .map(|(page, _)| page)
}

/// Empties the page `page_to_evict` picks among the `atlases` that `kind` accepts; last
/// frame's spans go when they draw it. None: this frame draws every one.
fn evict_glyph_page(
    context: &ID3D11DeviceContext,
    atlases: &mut [GlyphAtlas],
    kind: impl Fn(&GlyphAtlas) -> bool,
    commands: &[DrawCommand],
    previous: &mut RecordedFrame,
) -> Option<usize> {
    let now = sampled_pages(atlases, commands);
    let before = sampled_pages(atlases, &previous.commands);
    let page = page_to_evict(
        atlases
            .iter()
            .enumerate()
            .filter(|(_, atlas)| kind(atlas))
            .map(|(page, atlas)| (page, atlas.last_used)),
        &now,
        &before,
    )?;
    if before[page] {
        previous.spans.clear();
    }
    atlases[page].reset(context);
    Some(page)
}

/// Edge of the square MSAA tile. 8x MSAA stores 8 colour and 8 depth-stencil
/// samples per pixel (64 bytes); a window-sized target took ~240 MB at 2560×1400.
/// Rendering through one 256px tile (~4 MB) and resolving each into a cached
/// frame keeps 8x quality at a fixed cost, and lets an unchanged tile be skipped.
/// 256 measured ~40% less GPU time than 512 on hover redraws; 128 saved no more
/// GPU time and doubled the CPU cost of hashing and replaying.
const MSAA_TILE: u32 = 256;

struct MsaaTile {
    color: ID3D11Texture2D,
    color_view: ID3D11RenderTargetView,
    resolved: ID3D11Texture2D,
    depth_view: ID3D11DepthStencilView,
}

pub(crate) struct D3d11Graphics {
    /// The innermost antialiased (shader-computed) rounded clip, stamped on vertices.
    clip: ShaderClip,
    /// The innermost `mask-image` ramp, stamped on vertices.
    mask: ShaderMask,
    /// No MSAA (the default, `msaa: 0`): shapes get a one-pixel coverage fringe
    /// instead, without multisampled targets (~30 MB less on Intel).
    analytic_aa: bool,
    /// The window shows what is behind it where the UI is translucent.
    transparent: bool,
    _window: Arc<Window>,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    swap_chain: IDXGISwapChain1,
    /// The swapchain's back buffer.
    render_target: Option<ID3D11RenderTargetView>,
    /// With MSAA, frames render tile by tile through this fixed-size target.
    tile: Option<MsaaTile>,
    /// Last resolved frame. Tiles whose commands hash the same as last frame
    /// are not redrawn; a hover or a caret blink repaints only its own tiles.
    frame_cache: Option<ID3D11Texture2D>,
    tile_hashes: Vec<u64>,
    /// Single-sample path: the retained frame. Only tiles whose commands changed
    /// are redrawn into it (scissored); it is then copied to the back buffer.
    canvas: Option<Canvas>,
    /// What the frame drawn last changed, for Present1: `None` the whole window,
    /// empty nothing (no present), else these dirty rectangles.
    present_rects: Option<Vec<windows::Win32::Foundation::RECT>>,
    /// Per back buffer of the flip-sequential chain (indexed by `back_buffer`): what the
    /// canvas changed since that buffer last received it. `None`: all of it. A partial
    /// frame copies only these into the buffer instead of the whole canvas.
    back_damage: [Option<Vec<[f32; 4]>>; 2],
    /// Which of the two back buffers `GetBuffer(0)` returns now; flips on each present.
    back_buffer: usize,
    /// Where the commands being replayed draw (the canvas or the back buffer);
    /// glass copies its backdrop from it.
    current_target: Option<(ID3D11RenderTargetView, ID3D11Texture2D)>,
    scissor_rasterizer: ID3D11RasterizerState,
    /// GPU time of presented frames (`app.stats().native.phases.gpu`).
    gpu_timer: Option<crate::gpu_timer::GpuTimer>,
    /// Window-sized stencil, single-sample path only.
    depth_view: Option<ID3D11DepthStencilView>,
    /// Scratch for liquid glass; created on the first glass frame, dropped after one without.
    backdrop: Option<Backdrop>,
    vertex_shader: ID3D11VertexShader,
    pixel_shader: ID3D11PixelShader,
    input_layout: ID3D11InputLayout,
    image_sampler: ID3D11SamplerState,
    glyph_sampler: ID3D11SamplerState,
    rasterizer: ID3D11RasterizerState,
    blend: ID3D11BlendState,
    clip_blend: ID3D11BlendState,
    stencil_draw: ID3D11DepthStencilState,
    stencil_push: ID3D11DepthStencilState,
    stencil_pop: ID3D11DepthStencilState,
    /// Vertex-shader `scale.xy, offset.zw` that maps window NDC into the
    /// current render target (identity, or one MSAA tile).
    target_transform: ID3D11Buffer,
    /// Pixel-shader glass parameters (`cbuffer Glass`), uploaded before each glass draw.
    glass_params: ID3D11Buffer,
    /// The shapes of a merged glass surface (`cbuffer GlassShapes`).
    glass_shapes: ID3D11Buffer,
    /// What glass with `backdrop-filter` colour functions draws with, made for the first one.
    glass_filter: Option<GlassFilter>,
    vertex_buffer: ID3D11Buffer,
    vertex_capacity: usize,
    /// The frame's `VertexState`s (`Buffer<float4> states` of the vertex shader), with
    /// their content hashes and an index to find one again.
    state_buffer: ID3D11Buffer,
    state_view: ID3D11ShaderResourceView,
    state_capacity: usize,
    states: Vec<VertexState>,
    state_hashes: Vec<u64>,
    state_index: HashMap<[u32; 36], u32>,
    last_state: Option<(VertexState, u32)>,
    prev_state: Option<(VertexState, u32)>,
    index_buffer: ID3D11Buffer,
    index_capacity: usize,
    sample_desc: DXGI_SAMPLE_DESC,
    width: u32,
    height: u32,
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    commands: Vec<DrawCommand>,
    /// Retained painting (`PaintTarget::cache_begin`): the last frame's geometry, and the
    /// spans of it painters recorded under keys (commands, indices, vertices). A subtree
    /// whose key comes again copies its span instead of painting it.
    previous: RecordedFrame,
    spans: HashMap<u64, RecordedSpan>,
    /// Spans being recorded: key, where they start, how many layers were open, and
    /// whether they can be kept at all (no clip suppression).
    recording: Vec<(u64, RecordedSpan, usize, bool)>,
    /// One past the last command that cannot be reused (an image, a video, glass).
    tainted: usize,
    /// Commands from here on may take the next glyph quad (`append_quad_points`); a
    /// retained span starts or ends above it, so a merged draw never crosses one.
    merge_floor: usize,
    /// Per command of this frame: the hash and unclipped bounds a reused span brought along
    /// (the same commands with the same vertices), so they are not computed again.
    known: Vec<Option<(u64, [f32; 4])>>,
    /// Commands of this frame copied from reused spans.
    reused_commands: usize,
    /// What this frame computed, kept for the next one's reused spans.
    frame_hashes: Vec<u64>,
    frame_raw_bounds: Vec<[f32; 4]>,
    images: HashMap<String, CachedImage>,
    /// Pictures the CPU replaces as a whole (a canvas's bitmap, a video frame read back).
    pictures: HashMap<String, Picture>,
    /// Current `<video>` pictures by node id: textures the video decoder writes.
    video_views: HashMap<String, VideoView>,
    hwnd: HWND,
    factory: IDXGIFactory2,
    /// Videos in their own composition layers (the UI then has alpha).
    composition: Option<Composition>,
    /// DirectComposition is unavailable here: videos stay in the UI frame.
    composition_failed: bool,
    /// Since when the composition has held no layer (`LEAVE_COMPOSITION_AFTER`).
    composition_empty_since: Option<std::time::Instant>,
    /// Leaving composition failed here: the window stays in it.
    leave_failed: bool,
    /// What showed the window before a switch of swap chain, kept until the new one has been
    /// composed once, so no frame shows neither.
    retired_composition: Option<Composition>,
    retired_chain: Option<IDXGISwapChain1>,
    /// `windowBackdrop` boxes of this frame, and the system blur placed under them.
    backdrop_requests: Vec<BackdropBox>,
    host_backdrop: Option<HostBackdrop>,
    host_backdrop_failed: bool,
    /// Windows "Transparency effects": while off, DWM draws the host backdrop solid black,
    /// so the boxes show their background alone.
    transparency_effects: bool,
    /// Videos this frame could show as layers, and the ones drawn as holes for them.
    overlay_requests: Vec<OverlayRequest>,
    punched: HashSet<String>,
    /// `<surface>` swap chains by node id (their producers present them), and the
    /// surfaces this frame shows.
    surface_chains: HashMap<String, IDXGISwapChain1>,
    surface_requests: Vec<SurfaceRequest>,
    /// `spin` subtrees this frame hands to DWM to turn (`PaintTarget::spin_layer`).
    spin_requests: Vec<SpinRequest>,
    /// The window is minimized or hidden: spinner layers hold still.
    spins_paused: bool,
    /// Spinner layers could not be made after this frame left its spinners out: the tree
    /// paints them again in the next one (`take_spin_fallback`).
    spin_fallback: bool,
    /// Spinner layers failed here: spinners paint in the frame from now on (video and
    /// `<surface>` layers, which `composition_failed` stands for, are left to try).
    spin_layers_failed: bool,
    /// The monitor's work area in the window's client device pixels, given while the window
    /// shows overlays past itself (`set_beyond_area`): popups are cut to it.
    beyond_area: Option<[f32; 4]>,
    /// The overlay being painted past the window: id, region, first command.
    beyond_open: Option<(String, Vec<vello::kurbo::Rect>, usize)>,
    /// This frame's overlays past the window, bottom to top, and the command ranges popups draw
    /// instead of the window (ascending; the window's passes skip them).
    beyond_requests: Vec<BeyondRequest>,
    detached: Vec<std::ops::Range<usize>>,
    /// The popup windows, while any shows.
    popups: Option<popups::Popups>,
    /// A popup window could not be made here: overlays stay in the window from now on.
    popups_failed: bool,
    /// Why, until the runtime reports it (`take_popup_error`).
    popup_error: Option<String>,
    /// A frame was prepared since the popups were last drawn.
    popups_fresh: bool,
    /// Bumped as a texture's content may now stand for something else (the same moments the
    /// tile hashes are forgotten for it): popups drawn before draw again.
    texture_epoch: u64,
    /// Videos whose layer could not be made (no YUV swap chains): drawn in the frame.
    overlay_blocked: HashSet<String>,
    /// Clears the UI's alpha under a video layer (antialiased at clipped edges).
    punch_blend: ID3D11BlendState,
    /// Why a video is drawn in the frame instead of its own layer (`app.inspect()`).
    overlay_error: Option<String>,
    /// Layers hold the decoder's NV12 as is; off when this GPU composes no YUV
    /// swap chains (layers are then BGRA, converted by one quad at the shown size).
    layer_nv12: bool,
    /// The four corners of that quad.
    layer_vertices: ID3D11Buffer,
    /// `VertexState::PLAIN` alone, for the video layer pictures drawn outside a frame.
    layer_state: (ID3D11Buffer, ID3D11ShaderResourceView),
    used_images: HashSet<String>,
    /// Textures whose CPU pixels were released: kept even when off screen.
    pinned_images: HashSet<String>,
    uploaded_images: Vec<String>,
    missing_images: Vec<String>,
    glyphs: HashMap<GlyphKey, GlyphEntry>,
    path_masks: PathMasks,
    /// Pages of path fills' edge coverage, apart from the glyphs' so that paths drawn anew
    /// every frame cannot push text out.
    path_atlases: Vec<GlyphAtlas>,
    /// This frame draws from every full path page, so no page can be emptied.
    path_pages_full: bool,
    glyph_outlines: HashMap<GlyphKey, vello::kurbo::BezPath>,
    /// Variable-font instances by their normalized coordinates, numbered from 1 for glyph
    /// keys (an instance is looked up once per run, not copied into every glyph's key).
    glyph_coords: HashMap<Vec<i16>, u32>,
    /// Coverage and colour pages together; `GlyphEntry::page` indexes them.
    glyph_atlases: Vec<GlyphAtlas>,
    glyph_atlas_exhausted: bool,
    /// Frames prepared, to know which glyph page was used least recently.
    glyph_frame: u64,
    /// Per kind (coverage, colour): this frame draws from every full page, so no page can be
    /// emptied until the next one.
    glyph_pages_full: [bool; 2],
    /// Glyphs holding no page: blank ones and ones in textures of their own.
    unpaged_glyphs: UnpagedGlyphs<GlyphEntry>,
    /// vello_cpu's font caches, once a colour glyph was drawn (`cpu_color_glyph`).
    color_glyph_resources: Option<vello_cpu::Resources>,
    /// Glyphs rasterized since the device was created; steady redraws of
    /// already-seen text must not move it.
    glyph_rasterizations: u64,
    scale_context: ScaleContext,
    /// `textRendering: "cleartype"`: DirectWrite glyphs and their own atlas pages.
    cleartype: cleartype::ClearType,
    prepared: bool,
    /// The background `render` drew and presented the prepared frame over; `None` until then.
    drawn: Option<[f32; 4]>,
    /// The prepared frame's vertices, indices and states are in their GPU buffers.
    uploaded: std::cell::Cell<bool>,
}

/// What the painter paints a D3D11 frame into: display items, each encoded by the batcher.
pub(crate) type D3d11Items<'t, 'g> = crate::paint::display_list::ItemWriter<
    crate::paint::display_list::Encoder<'t, D3d11PaintTarget<'g>>,
>;

pub(crate) struct D3d11PaintTarget<'a> {
    graphics: &'a mut D3d11Graphics,
    layers: Vec<D3d11PaintLayer>,
    suppressed_clips: usize,
    opacity: f32,
}

enum D3d11PaintLayer {
    /// A rounded clip the pixel shader applies; holds the clip it replaced.
    /// A clip the pixel shader applies; holds the clip it replaced and, when
    /// that one moved to the stencil to make room, its stencil geometry.
    AnalyticClip(ShaderClip, Option<(u32, u32)>),
    Clip(Option<(u32, u32)>),
    Opacity(f32),
    /// A `mask-image` ramp; holds the one it replaced and the commands recorded before it.
    Mask(ShaderMask, usize),
}

impl D3d11Graphics {
    /// `transparent`: the window composes the UI's alpha over what is behind it
    /// (a transparent or system-material backdrop), through DirectComposition.
    pub(crate) fn new(window: Arc<Window>, transparent: bool) -> Result<Self, String> {
        let size = window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);

        // Claim the prewarmed device first so an early error cannot strand it.
        let (device, context) = create_device()?;
        let hwnd = hwnd(&window)?;

        let factory: IDXGIFactory2 = unsafe { CreateDXGIFactory1() }.map_err(win_error)?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width,
            Height: height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            // Sequential, not discard: only it lets Present1 hand DWM dirty rectangles.
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        let swap_chain =
            unsafe { factory.CreateSwapChainForHwnd(&device, hwnd, &desc, None, None) }
                .map_err(win_error)?;

        let samples = msaa_samples();
        let analytic_aa = samples <= 1;
        let sample_desc = if analytic_aa {
            DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            }
        } else {
            choose_sample_desc(&device, samples)
        };
        let render_target = create_render_target(&device, &swap_chain)?;
        let (tile, depth_view) = if sample_desc.Count > 1 {
            (Some(create_msaa_tile(&device, sample_desc)?), None)
        } else {
            let (_, view) = create_depth_target(&device, width, height, sample_desc)?;
            (None, Some(view))
        };

        let (vertex_shader, pixel_shader, input_layout) = create_shaders(&device)?;

        let image_sampler = create_sampler(&device, D3D11_FILTER_MIN_MAG_MIP_LINEAR)?;
        let glyph_sampler = create_sampler(&device, D3D11_FILTER_MIN_MAG_MIP_POINT)?;
        let rasterizer = create_rasterizer(&device, sample_desc.Count > 1)?;
        let blend = create_blend(&device, true)?;
        let clip_blend = create_blend(&device, false)?;
        let punch_blend = create_punch_blend(&device)?;
        let stencil_draw = create_stencil(&device, D3D11_STENCIL_OP_KEEP)?;
        let stencil_push = create_stencil(&device, D3D11_STENCIL_OP_INCR_SAT)?;
        let stencil_pop = create_stencil(&device, D3D11_STENCIL_OP_DECR_SAT)?;
        let target_transform = create_dynamic_buffer(
            &device,
            16,
            windows::Win32::Graphics::Direct3D11::D3D11_BIND_CONSTANT_BUFFER,
        )?;
        let glass_params = create_dynamic_buffer(
            &device,
            16 * 3,
            windows::Win32::Graphics::Direct3D11::D3D11_BIND_CONSTANT_BUFFER,
        )?;
        let glass_shapes = create_dynamic_buffer(
            &device,
            16 * (1 + 2 * MAX_GLASS_SHAPES),
            windows::Win32::Graphics::Direct3D11::D3D11_BIND_CONSTANT_BUFFER,
        )?;
        let vertex_capacity = 4096;
        let index_capacity = 8192;
        let vertex_buffer = create_dynamic_buffer(
            &device,
            vertex_capacity * size_of::<Vertex>(),
            D3D11_BIND_VERTEX_BUFFER,
        )?;
        let index_buffer = create_dynamic_buffer(
            &device,
            index_capacity * size_of::<u32>(),
            D3D11_BIND_INDEX_BUFFER,
        )?;
        let state_capacity = 256;
        let (state_buffer, state_view) = create_state_buffer(&device, state_capacity)?;
        let layer_state = create_state_buffer(&device, 1)?;
        let first_atlas = create_glyph_atlas(&device, GLYPH_ATLAS_SIZE, false)?;
        let layer_vertices =
            create_dynamic_buffer(&device, 4 * size_of::<Vertex>(), D3D11_BIND_VERTEX_BUFFER)?;

        let gpu_timer = crate::gpu_timer::GpuTimer::new(&device);
        let scissor_rasterizer = create_scissor_rasterizer(&device, &rasterizer)?;
        let mut graphics = Self {
            clip: NO_CLIP,
            mask: NO_MASK,
            analytic_aa,
            transparent,
            _window: window,
            device,
            context,
            swap_chain,
            render_target: Some(render_target),
            tile,
            frame_cache: None,
            tile_hashes: Vec::new(),
            canvas: None,
            present_rects: None,
            back_damage: [None, None],
            back_buffer: 0,
            current_target: None,
            scissor_rasterizer,
            gpu_timer,
            depth_view,
            backdrop: None,
            vertex_shader,
            pixel_shader,
            input_layout,
            image_sampler,
            glyph_sampler,
            rasterizer,
            blend,
            clip_blend,
            stencil_draw,
            stencil_push,
            stencil_pop,
            target_transform,
            glass_params,
            glass_shapes,
            glass_filter: None,
            vertex_buffer,
            vertex_capacity,
            state_buffer,
            state_view,
            state_capacity,
            states: Vec::new(),
            state_hashes: Vec::new(),
            state_index: HashMap::default(),
            last_state: None,
            prev_state: None,
            index_buffer,
            index_capacity,
            sample_desc,
            width,
            height,
            vertices: Vec::with_capacity(2048),
            indices: Vec::with_capacity(4096),
            commands: Vec::with_capacity(256),
            previous: RecordedFrame::default(),
            spans: HashMap::default(),
            recording: Vec::new(),
            tainted: 0,
            merge_floor: 0,
            known: Vec::new(),
            reused_commands: 0,
            frame_hashes: Vec::new(),
            frame_raw_bounds: Vec::new(),
            images: HashMap::default(),
            pictures: HashMap::default(),
            video_views: HashMap::default(),
            hwnd,
            factory,
            composition: None,
            composition_failed: false,
            composition_empty_since: None,
            leave_failed: false,
            retired_composition: None,
            retired_chain: None,
            backdrop_requests: Vec::new(),
            host_backdrop: None,
            host_backdrop_failed: false,
            transparency_effects: crate::runtime::transparency_effects_enabled(),
            overlay_requests: Vec::new(),
            punched: HashSet::default(),
            surface_chains: HashMap::default(),
            surface_requests: Vec::new(),
            spin_requests: Vec::new(),
            spins_paused: false,
            spin_fallback: false,
            spin_layers_failed: false,
            beyond_area: None,
            beyond_open: None,
            beyond_requests: Vec::new(),
            detached: Vec::new(),
            popups: None,
            popups_failed: false,
            popup_error: None,
            popups_fresh: false,
            texture_epoch: 0,
            overlay_blocked: HashSet::default(),
            punch_blend,
            overlay_error: None,
            layer_nv12: true,
            layer_vertices,
            layer_state,
            used_images: HashSet::default(),
            pinned_images: HashSet::default(),
            uploaded_images: Vec::new(),
            missing_images: Vec::new(),
            glyphs: HashMap::default(),
            path_masks: PathMasks::default(),
            path_atlases: Vec::new(),
            path_pages_full: false,
            glyph_outlines: HashMap::default(),
            glyph_coords: HashMap::default(),
            glyph_atlases: vec![first_atlas],
            glyph_atlas_exhausted: false,
            glyph_frame: 0,
            glyph_pages_full: [false; 2],
            unpaged_glyphs: UnpagedGlyphs::default(),
            color_glyph_resources: None,
            glyph_rasterizations: 0,
            scale_context: ScaleContext::new(),
            cleartype: cleartype::ClearType::default(),
            prepared: false,
            drawn: None,
            uploaded: std::cell::Cell::new(false),
        };
        // A window swap chain has no alpha: a transparent window starts in composition.
        if transparent && graphics.enter_composition().is_err() {
            graphics.transparent = false;
            graphics.composition_failed = true;
        }
        Ok(graphics)
    }

    pub(crate) fn prepare(
        &mut self,
        width: u32,
        height: u32,
        paint: impl FnOnce(&mut D3d11Items<'_, '_>),
    ) -> Result<(), D3d11Error> {
        if width == 0 || height == 0 {
            return Err(D3d11Error::FatalGpu(
                "D3D11 renderer cannot prepare a zero-sized frame".into(),
            ));
        }
        let same_size = self.width == width && self.height == height;
        if (self.width != width || self.height != height)
            && let Err(error) = self.resize_targets(width, height)
        {
            self.prepared = false;
            return Err(self.classify_gpu_error("D3D11 resize during frame preparation", error));
        }
        // Keep this frame's geometry for the next one: its unchanged subtrees reuse it.
        // Positions are in this size's device coordinates, and glyph quads point into
        // the atlas pages: a new size or atlas makes the old spans unusable.
        let reusable = same_size && !self.glyph_atlas_exhausted && !span_reuse_disabled();
        self.drawn = None;
        self.uploaded.set(false);
        std::mem::swap(&mut self.vertices, &mut self.previous.vertices);
        std::mem::swap(&mut self.states, &mut self.previous.states);
        self.reset_states();
        std::mem::swap(&mut self.indices, &mut self.previous.indices);
        std::mem::swap(&mut self.commands, &mut self.previous.commands);
        std::mem::swap(&mut self.spans, &mut self.previous.spans);
        self.spans.clear();
        std::mem::swap(&mut self.frame_hashes, &mut self.previous.hashes);
        std::mem::swap(&mut self.frame_raw_bounds, &mut self.previous.raw_bounds);
        self.frame_hashes.clear();
        self.frame_raw_bounds.clear();
        self.known.clear();
        self.reused_commands = 0;
        if !reusable {
            self.previous.spans.clear();
        }
        self.recording.clear();
        self.tainted = 0;
        self.merge_floor = 0;
        self.vertices.clear();
        self.clip = NO_CLIP;
        self.mask = NO_MASK;
        self.indices.clear();
        self.commands.clear();
        self.used_images.clear();
        self.overlay_requests.clear();
        self.surface_requests.clear();
        self.backdrop_requests.clear();
        self.beyond_requests.clear();
        self.beyond_open = None;
        self.glyph_frame += 1;
        self.glyph_pages_full = [false; 2];
        self.path_pages_full = false;
        self.unpaged_glyphs.prune(self.glyph_frame);
        // Last frame drew more glyphs than the pages hold (or one larger than a page), in
        // textures of their own: start the cache over.
        if self.glyph_atlas_exhausted {
            self.tile_hashes.clear();
            self.texture_epoch += 1;
            self.glyphs.clear();
            self.glyph_atlases.clear();
            let atlas = match create_glyph_atlas(&self.device, GLYPH_ATLAS_SIZE, false) {
                Ok(atlas) => atlas,
                Err(error) => {
                    self.prepared = false;
                    return Err(self.classify_gpu_error("D3D11 glyph-atlas reset", error));
                }
            };
            self.glyph_atlases.push(atlas);
            self.glyph_atlas_exhausted = false;
        }
        if self
            .cleartype
            .begin_frame(&self.device, self.transparent, self.glyph_frame)
        {
            self.tile_hashes.clear();
            self.texture_epoch += 1;
            self.previous.spans.clear();
        }
        let mut target = D3d11PaintTarget {
            graphics: self,
            layers: Vec::with_capacity(8),
            suppressed_clips: 0,
            opacity: 1.0,
        };
        // The painter's calls become display items, and the batcher paints each as it comes.
        // It keeps last frame's geometry itself: the painter skips the subtrees it holds.
        paint(&mut crate::paint::display_list::stream(&mut target));
        // Before the vertices go to the GPU: a draw of this frame must see the fused quads.
        self.merge_glass();
        self.sync_overlays();
        self.sync_spin_layers();
        self.sync_window_backdrops();
        self.images
            .retain(|key, _| self.used_images.contains(key) || self.pinned_images.contains(key));
        self.pictures
            .retain(|key, _| self.used_images.contains(key));
        self.prepared = true;
        self.popups_fresh = true;
        Ok(())
    }

    /// The device, for the video decoder to write pictures the frame samples.
    pub(crate) fn device(&self) -> &ID3D11Device {
        &self.device
    }

    /// Video and `<surface>` layers for this frame's requests (when the window can
    /// show them), and the holes the UI draws for them.
    fn sync_overlays(&mut self) {
        let requests = std::mem::take(&mut self.overlay_requests);
        let surfaces = std::mem::take(&mut self.surface_requests);
        let previous = std::mem::take(&mut self.punched);
        let shown = self._window.is_visible().unwrap_or(false)
            && !self._window.is_minimized().unwrap_or(false);
        let glass = self
            .commands
            .iter()
            .any(|command| matches!(command, DrawCommand::Glass { .. }));
        let enabled = std::env::var_os("TARVE_VIDEO_LAYERS").is_none_or(|value| value != "0");
        // Glass samples the UI behind it, which would not hold the video: draw it in the frame.
        // A surface has no other way to show: it keeps its layer (glass over it misses it).
        let requests = if glass || !enabled {
            Vec::new()
        } else {
            requests
        };
        if (requests.is_empty() && surfaces.is_empty())
            || !shown
            || self.tile.is_some()
            || self.composition_failed
        {
            if let Some(composition) = &mut self.composition {
                composition.retain(&HashSet::<String>::default());
            }
            if !previous.is_empty() {
                self.tile_hashes.clear();
            }
            return;
        }
        if self.composition.is_none()
            && let Err(error) = self.enter_composition()
        {
            self.overlay_error = Some(format!("video layers unavailable: {error}"));
            self.composition_failed = true;
            return;
        }
        let Some(composition) = self.composition.as_mut() else {
            return;
        };
        let mut kept: HashSet<String> = HashSet::default();
        for surface in surfaces {
            let Some(chain) = self.surface_chains.get(&surface.id) else {
                continue;
            };
            if kept.contains(&surface.id) {
                continue;
            }
            match composition.set_surface(&surface.id, chain, surface.placement) {
                Ok(()) => {
                    self.punched.insert(surface.id.clone());
                    kept.insert(surface.id);
                }
                Err(error) => {
                    self.overlay_error = Some(format!("surface '{}': {error}", surface.id));
                }
            }
        }
        let mut fresh_layers = Vec::new();
        for request in requests {
            if self.overlay_blocked.contains(&request.id) || kept.contains(&request.id) {
                continue;
            }
            let mut result = Err(String::new());
            for nv12 in [true, false] {
                if nv12 && !self.layer_nv12 {
                    continue;
                }
                let (format, size) = if nv12 {
                    (LayerFormat::Nv12, request.size)
                } else {
                    // Drawn at the size it is shown (never above its own).
                    let [x0, y0, x1, y1] = request.placement.dest;
                    (
                        LayerFormat::Bgra,
                        (
                            ((x1 - x0).round() as u32).clamp(1, request.size.0.max(1)),
                            ((y1 - y0).round() as u32).clamp(1, request.size.1.max(1)),
                        ),
                    )
                };
                result = composition.set_layer(
                    &self.device,
                    &self.factory,
                    &request.id,
                    size,
                    format,
                    request.bt709,
                    request.placement,
                );
                if result.is_ok() {
                    break;
                }
                if nv12 {
                    // No YUV composition swap chains on this GPU: BGRA layers from now on.
                    self.layer_nv12 = false;
                }
            }
            match result {
                Ok(fresh) => {
                    if fresh {
                        fresh_layers.push((
                            request.id.clone(),
                            request.view.clone(),
                            request.bt709,
                        ));
                    }
                    self.punched.insert(request.id.clone());
                    kept.insert(request.id);
                }
                Err(error) => {
                    self.overlay_error = Some(format!("video layer for '{}': {error}", request.id));
                    self.overlay_blocked.insert(request.id);
                }
            }
        }
        composition.retain(&kept);
        // Their first picture, so a hole never shows an empty layer.
        for (id, view, bt709) in fresh_layers {
            if let Err(error) = self.fill_layer(&id, &view, bt709) {
                self.overlay_error = Some(format!("video layer for '{id}': {error}"));
            }
        }
        // Holes hash the same whatever picture shows through them: only a change of
        // which videos are layers redraws the UI around them.
        if self.punched != previous {
            self.tile_hashes.clear();
        }
    }

    /// Whether spinners can go to DWM: composition works here and is not turned off
    /// (TARVE_SPIN_LAYERS=0), and the frame is not drawn in tiles.
    fn spin_layers_enabled(&self) -> bool {
        static ENABLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        !self.composition_failed
            && !self.spin_layers_failed
            && self.tile.is_none()
            && *ENABLED.get_or_init(|| {
                std::env::var_os("TARVE_SPIN_LAYERS").is_none_or(|value| value != "0")
            })
    }

    /// The spinner layers of this frame's requests; the others go. A window that cannot
    /// compose them asks for a frame that paints them (`take_spin_fallback`). An opaque
    /// window left with no layer at all goes back to its own swap chain, whose presents name
    /// the rectangles that changed (a composition one presents the whole window).
    fn sync_spin_layers(&mut self) {
        let requests = std::mem::take(&mut self.spin_requests);
        if requests.is_empty() {
            if let Some(composition) = &mut self.composition {
                composition.retain_spins(&HashSet::<String>::default());
            }
            self.leave_composition_if_unused();
            return;
        }
        if self.composition.is_none()
            && let Err(error) = self.enter_composition()
        {
            self.overlay_error = Some(format!("spinner layers unavailable: {error}"));
            self.spin_layers_failed = true;
            self.spin_fallback = true;
            return;
        }
        let paused = self.spins_paused;
        let Some(composition) = self.composition.as_mut() else {
            return;
        };
        // A composition made while the window is not seen starts with its spinners still.
        if let Err(error) = composition.pause_spins(paused) {
            self.overlay_error = Some(format!("spinner layers: {error}"));
        }
        let mut kept: HashSet<String> = HashSet::default();
        for request in requests {
            let size = (request.image.width, request.image.height);
            match composition.set_spin(
                &self.context,
                &request.id,
                request.key,
                size,
                request.image.data.data(),
                &request.shown,
                request.angle,
            ) {
                Ok(()) => {
                    kept.insert(request.id);
                }
                Err(error) => {
                    self.overlay_error = Some(format!("spinner layer '{}': {error}", request.id));
                    self.spin_layers_failed = true;
                    self.spin_fallback = true;
                }
            }
        }
        if self.spin_layers_failed {
            // All of them paint in the frame from now on.
            kept.clear();
        }
        composition.retain_spins(&kept);
        self.leave_composition_if_unused();
    }

    /// Back to the window's own swap chain once an opaque window has composed nothing for a
    /// while.
    fn leave_composition_if_unused(&mut self) {
        let Some(composition) = &self.composition else {
            self.composition_empty_since = None;
            return;
        };
        let empty_for = if composition.is_empty() {
            Some(
                self.composition_empty_since
                    .get_or_insert_with(std::time::Instant::now)
                    .elapsed(),
            )
        } else {
            self.composition_empty_since = None;
            None
        };
        if self.leave_failed
            || !leaves_composition(self.transparent, self.host_backdrop.is_some(), empty_for)
        {
            return;
        }
        if let Err(error) = self.leave_composition() {
            self.overlay_error = Some(format!("leaving composition: {error}"));
            self.leave_failed = true;
        }
    }

    /// The window's own flip-sequential swap chain again, as `new` makes it. Nothing changes
    /// unless it is made; the composition then keeps showing the last frame above it until it
    /// has presented (`present`).
    fn leave_composition(&mut self) -> Result<(), String> {
        // A window holds one flip swap chain: an earlier one not yet let go (a frame prepared,
        // never presented) goes first.
        self.retired_chain = None;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: self.width,
            Height: self.height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };
        let swap_chain = unsafe {
            self.factory
                .CreateSwapChainForHwnd(&self.device, self.hwnd, &desc, None, None)
        }
        .map_err(win_error)?;
        let render_target = create_render_target(&self.device, &swap_chain)?;
        unsafe {
            self.context.OMSetRenderTargets(None, None);
            self.context.Flush();
        }
        self.current_target = None;
        self.render_target = Some(render_target);
        self.swap_chain = swap_chain;
        self.retired_composition = self.composition.take();
        self.composition_empty_since = None;
        self.canvas = None;
        self.frame_cache = None;
        self.backdrop = None;
        self.tile_hashes.clear();
        self.back_damage = Default::default();
        self.present_rects = None;
        Ok(())
    }

    /// Spinner layers were not made: the next frame paints the spinners (once).
    pub(crate) fn take_spin_fallback(&mut self) -> bool {
        std::mem::take(&mut self.spin_fallback)
    }

    /// Holds spinner layers still while nobody sees them (minimized, hidden or occluded),
    /// and turns them again after.
    pub(crate) fn pause_spins(&mut self, paused: bool) {
        self.spins_paused = paused;
        if let Some(composition) = &mut self.composition
            && let Err(error) = composition.pause_spins(paused)
        {
            self.overlay_error = Some(format!("spinner layers: {error}"));
        }
    }

    /// Spinners DWM is turning now.
    pub(crate) fn turning_spins(&self) -> usize {
        self.composition
            .as_ref()
            .map_or(0, crate::d3d11_overlay::Composition::turning_spins)
    }

    /// The system blur under this frame's `windowBackdrop` boxes. A see-through window is
    /// already in composition: its UI target sits above the one the blur goes in.
    fn sync_window_backdrops(&mut self) {
        let mut boxes = std::mem::take(&mut self.backdrop_requests);
        if !self.transparency_effects {
            boxes.clear();
        }
        if self.host_backdrop.is_none() {
            if boxes.is_empty() || self.host_backdrop_failed || self.composition.is_none() {
                return;
            }
            match HostBackdrop::new(self.hwnd) {
                Ok(host) => self.host_backdrop = Some(host),
                Err(error) => {
                    self.overlay_error = Some(format!("window backdrop unavailable: {error}"));
                    self.host_backdrop_failed = true;
                    return;
                }
            }
        }
        if let Some(host) = &mut self.host_backdrop
            && let Err(error) = host.update(&boxes)
        {
            self.overlay_error = Some(format!("window backdrop: {error}"));
        }
    }

    pub(crate) fn set_transparency_effects(&mut self, enabled: bool) {
        self.transparency_effects = enabled;
    }

    /// From the window's own swap chain to a composition one (with alpha), shown
    /// by a DirectComposition tree that video layers join.
    fn enter_composition(&mut self) -> Result<(), String> {
        unsafe {
            self.context.OMSetRenderTargets(None, None);
            self.context.Flush();
        }
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: self.width,
            Height: self.height,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
            Flags: 0,
        };
        let swap_chain = unsafe {
            self.factory
                .CreateSwapChainForComposition(&self.device, &desc, None)
        }
        .map_err(win_error)?;
        // A window holds one composition target: an earlier one not yet let go (a frame
        // prepared, never presented) goes first.
        self.retired_composition = None;
        let composition = Composition::new(&self.device, self.hwnd, &swap_chain)?;
        let render_target = create_render_target(&self.device, &swap_chain)?;
        // The composition tree shows the UI from its first commit; the window's own swap chain
        // shows the last frame until then (`present`).
        self.retired_chain = Some(std::mem::replace(&mut self.swap_chain, swap_chain));
        self.render_target = Some(render_target);
        self.canvas = None;
        self.frame_cache = None;
        self.backdrop = None;
        self.tile_hashes.clear();
        self.composition = Some(composition);
        Ok(())
    }

    /// Whether the window composes the UI's alpha (false when composition failed).
    pub(crate) fn shows_alpha(&self) -> bool {
        self.transparent
    }

    /// Videos shown in their own layers, and why one could not be.
    pub(crate) fn video_layers(&self) -> (usize, Option<&str>) {
        (self.punched.len(), self.overlay_error.as_deref())
    }

    /// Whether video `id` is in its own layer: new pictures go there, without a UI frame.
    pub(crate) fn video_layered(&self, id: &str) -> bool {
        self.punched.contains(id) && self.composition.as_ref().is_some_and(|c| c.has(id))
    }

    /// Shows a new picture of a layered video. False when it is not layered.
    pub(crate) fn present_video(
        &mut self,
        id: &str,
        view: &VideoView,
        bt709: bool,
    ) -> Result<bool, D3d11Error> {
        if !self.video_layered(id) {
            return Ok(false);
        }
        self.fill_layer(id, view, bt709)
            .map(|()| true)
            .map_err(|error| self.classify_gpu_error("video layer present", error))
    }

    /// Puts a picture into video `id`'s layer: copied as is (NV12), or drawn as one
    /// converting quad (BGRA), then presented.
    fn fill_layer(&mut self, id: &str, view: &VideoView, bt709: bool) -> Result<(), String> {
        let Some(composition) = &self.composition else {
            return Ok(());
        };
        let Some(target) = composition.target(id)? else {
            return Ok(());
        };
        match (target.format, view) {
            (
                LayerFormat::Nv12,
                VideoView::Nv12 {
                    source: Some((texture, slice)),
                    ..
                },
            ) => Composition::copy_picture(&self.context, &target, texture, *slice),
            (LayerFormat::Bgra, VideoView::Nv12 { .. }) => {
                self.draw_layer_picture(&target, view, bt709)?
            }
            _ => return Ok(()),
        }
        composition.present(id)
    }

    /// One quad over a BGRA layer's back buffer, NV12 converted in the pixel shader.
    fn draw_layer_picture(
        &self,
        target: &LayerTarget,
        view: &VideoView,
        bt709: bool,
    ) -> Result<(), String> {
        let VideoView::Nv12 {
            luma, chroma, uv, ..
        } = view
        else {
            return Ok(());
        };
        let Some(render_target) = &target.view else {
            return Ok(());
        };
        let mode = if bt709 { 11.0 } else { 10.0 };
        // State 0 of its own one-state buffer: the frame's states may not be uploaded yet.
        let corner = |x: f32, y: f32, u: f32, v: f32| Vertex {
            pos: [x, y],
            uv: [u, v],
            color: [1.0; 4],
            mode,
            ..Default::default()
        };
        // A strip: top-left, top-right, bottom-left, bottom-right.
        let vertices = [
            corner(-1.0, 1.0, 0.0, 0.0),
            corner(1.0, 1.0, uv[0], 0.0),
            corner(-1.0, -1.0, 0.0, uv[1]),
            corner(1.0, -1.0, uv[0], uv[1]),
        ];
        upload_dynamic(
            &self.context,
            &self.layer_vertices,
            bytemuck::cast_slice(&vertices),
        )?;
        upload_dynamic(
            &self.context,
            &self.layer_state.0,
            bytemuck::cast_slice(&[VertexState::PLAIN]),
        )?;
        upload_dynamic(
            &self.context,
            &self.target_transform,
            bytemuck::cast_slice(&[1.0_f32, 1.0, 0.0, 0.0]),
        )?;
        unsafe {
            self.context
                .OMSetRenderTargets(Some(&[Some(render_target.clone())]), None);
            self.set_viewport(target.size.0, target.size.1);
            self.context.RSSetState(&self.rasterizer);
            self.context.IASetInputLayout(&self.input_layout);
            self.context.IASetPrimitiveTopology(
                windows::Win32::Graphics::Direct3D::D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            );
            let buffers = [Some(self.layer_vertices.clone())];
            let strides = [size_of::<Vertex>() as u32];
            let offsets = [0_u32];
            self.context.IASetVertexBuffers(
                0,
                1,
                Some(buffers.as_ptr()),
                Some(strides.as_ptr()),
                Some(offsets.as_ptr()),
            );
            self.context.VSSetShader(&self.vertex_shader, None);
            self.context
                .VSSetConstantBuffers(0, Some(&[Some(self.target_transform.clone())]));
            self.context
                .VSSetShaderResources(2, Some(&[Some(self.layer_state.1.clone())]));
            self.context.PSSetShader(&self.pixel_shader, None);
            self.context
                .PSSetSamplers(0, Some(&[Some(self.image_sampler.clone())]));
            self.context
                .PSSetShaderResources(0, Some(&[Some(luma.view.clone()), Some(chroma.clone())]));
            self.context.OMSetBlendState(None, None, u32::MAX);
            self.context.OMSetDepthStencilState(None, 0);
            self.context.Draw(4, 0);
            self.context.PSSetShaderResources(0, Some(&[None, None]));
            self.context.OMSetRenderTargets(None, None);
        }
        Ok(())
    }

    /// The `<video>` textures the next frame draws, by node id.
    pub(crate) fn set_video_views(&mut self, views: Vec<(String, VideoView)>) {
        self.video_views = views.into_iter().collect();
    }

    /// The `<surface>` swap chains the next frame shows, by node id.
    pub(crate) fn set_surface_chains(&mut self, chains: Vec<(String, IDXGISwapChain1)>) {
        self.surface_chains = chains.into_iter().collect();
    }

    /// Images uploaded and images missing their pixels since the last call.
    pub(crate) fn take_image_residency(&mut self) -> (Vec<String>, Vec<String>) {
        (
            std::mem::take(&mut self.uploaded_images),
            std::mem::take(&mut self.missing_images),
        )
    }

    pub(crate) fn pin_images<S: std::hash::BuildHasher>(
        &mut self,
        keys: &std::collections::HashSet<String, S>,
    ) {
        Self::repin(&mut self.pinned_images, keys);
    }

    /// `pinned` made the same set as `keys`, rebuilt only when it is not.
    fn repin<S: std::hash::BuildHasher>(
        pinned: &mut HashSet<String>,
        keys: &std::collections::HashSet<String, S>,
    ) {
        if keys.len() != pinned.len() || !keys.iter().all(|key| pinned.contains(key)) {
            *pinned = keys.iter().cloned().collect();
        }
    }

    /// GPU milliseconds of the frames whose timings arrived since the last call.
    pub(crate) fn take_gpu_times(&mut self) -> Vec<f64> {
        self.gpu_timer
            .as_mut()
            .map(|timer| timer.take())
            .unwrap_or_default()
    }

    pub(crate) fn glyph_rasterizations(&self) -> u64 {
        self.glyph_rasterizations
    }

    pub(crate) fn resize(&mut self, width: u32, height: u32) -> Result<bool, D3d11Error> {
        if width == 0 || height == 0 || (self.width == width && self.height == height) {
            return Ok(false);
        }
        if let Err(error) = self.resize_targets(width, height) {
            self.prepared = false;
            return Err(self.classify_gpu_error("D3D11 ResizeBuffers", error));
        }
        self.prepared = false;
        Ok(true)
    }

    fn resize_targets(&mut self, width: u32, height: u32) -> Result<(), String> {
        unsafe {
            self.context.OMSetRenderTargets(None, None);
            self.context.Flush();
        }
        self.render_target.take();
        self.depth_view.take();
        self.frame_cache.take();
        self.canvas = None;
        self.backdrop.take();
        self.tile_hashes.clear();
        unsafe {
            self.swap_chain.ResizeBuffers(
                2,
                width,
                height,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )
        }
        .map_err(win_error)?;
        self.render_target = Some(create_render_target(&self.device, &self.swap_chain)?);
        if self.tile.is_none() {
            let (_, view) = create_depth_target(&self.device, width, height, self.sample_desc)?;
            self.depth_view = Some(view);
        }
        self.width = width;
        self.height = height;
        Ok(())
    }

    pub(crate) fn render(&mut self, background: Color) -> Result<(), D3d11Error> {
        if !self.prepared {
            return Err(D3d11Error::FatalGpu(
                "D3D11 frame was not prepared before presentation".into(),
            ));
        }
        // Nothing prepared since this frame was presented over this background: the window
        // and its popups show it already, and drawing it again would find no damage and so
        // not present (a composition chain, or a frame without tile hashes, presents every
        // time, which also paces frames on vsync). Drawing it is what finds a removed device.
        if self.drawn == Some(background.components)
            && self.composition.is_none()
            && !self.tile_hashes.is_empty()
            && !partial_redraw_disabled()
            && unsafe { self.device.GetDeviceRemovedReason() }.is_ok()
        {
            return Ok(());
        }
        // Popups show with the frame that prepared them: placed (and their commands left out
        // of the window's passes) before it draws, drawn after it presents.
        if self.popups_fresh {
            self.sync_popups();
        }
        if let Some(timer) = &mut self.gpu_timer {
            timer.begin(&self.context);
        }
        let trace_started = std::time::Instant::now();
        let drawn = self.draw_frame(background);
        let trace_drawn = trace_started.elapsed();
        if let Some(timer) = &mut self.gpu_timer {
            timer.end(&self.context);
        }
        if let Err(error) = drawn {
            return Err(self.classify_gpu_error("D3D11 draw", error));
        }
        // The composition swap chain is flip-discard: it always presents whole frames.
        let rects = if self.composition.is_none() {
            self.present_rects.take()
        } else {
            None
        };
        let presented = match &rects {
            // Nothing changed: the window already shows this frame.
            Some(rects) if rects.is_empty() => Ok(()),
            Some(rects) => {
                let mut rects = rects.clone();
                let parameters = DXGI_PRESENT_PARAMETERS {
                    DirtyRectsCount: rects.len() as u32,
                    pDirtyRects: rects.as_mut_ptr(),
                    pScrollRect: std::ptr::null_mut(),
                    pScrollOffset: std::ptr::null_mut(),
                };
                unsafe {
                    self.swap_chain
                        .Present1(1, DXGI_PRESENT(0), &parameters)
                        .ok()
                }
            }
            None => unsafe { self.swap_chain.Present(1, DXGI_PRESENT(0)).ok() },
        };
        #[expect(
            clippy::print_stderr,
            reason = "TARVE_TRACE_GPU timing trace to stderr"
        )]
        if std::env::var_os("TARVE_TRACE_GPU").is_some() {
            eprintln!(
                "gpu draw_frame={:.2} present={:.2}",
                trace_drawn.as_secs_f64() * 1e3,
                (trace_started.elapsed() - trace_drawn).as_secs_f64() * 1e3
            );
        }
        if let Err(error) = presented {
            return Err(self.classify_windows_gpu_error("DXGI Present", error));
        }
        if !rects.as_ref().is_some_and(Vec::is_empty) {
            self.back_buffer ^= 1;
        }
        if std::mem::take(&mut self.popups_fresh)
            && let Err(error) = self.draw_popups()
        {
            return Err(self.classify_gpu_error("D3D11 popup draw", error));
        }
        // Layer moves and holes show with the frame that drew them.
        if let Some(composition) = &mut self.composition
            && let Err(error) = composition.commit()
        {
            return Err(D3d11Error::RecoverDevice(format!(
                "DirectComposition commit: {error}"
            )));
        }
        if self.retired_composition.is_some() || self.retired_chain.is_some() {
            // The new swap chain is composed once before the old one goes.
            unsafe { windows_sys::Win32::Graphics::Dwm::DwmFlush() };
            self.retired_composition = None;
            self.retired_chain = None;
        }
        self.drawn = Some(background.components);
        Ok(())
    }

    /// Whether this renderer draws overlays past the window: frames drawn whole into the swap
    /// chain (not MSAA tiles, whose geometry has no edge coverage for a popup's target), and
    /// popup windows not failed here.
    pub(crate) fn draws_beyond_root(&self) -> bool {
        self.tile.is_none() && !self.popups_failed
    }

    /// The monitor's work area in the window's client device pixels while the window shows
    /// overlays past itself; `None` keeps them in the window. Popups are cut to it joined with
    /// the client area, where the tree places them.
    pub(crate) fn set_beyond_area(&mut self, area: Option<[f32; 4]>) {
        self.beyond_area = area;
    }

    pub(crate) fn has_beyond_area(&self) -> bool {
        self.beyond_area.is_some()
    }

    /// Where path fills are rasterized (device pixels): the window, or, while an overlay is
    /// painted past it into a popup, where the tree places overlays.
    fn coverage_area(&self) -> [f32; 4] {
        let client = [0.0, 0.0, self.width as f32, self.height as f32];
        match self.beyond_area {
            Some(work) if self.beyond_open.is_some() && self.draws_beyond_root() => {
                placement_area(client, work)
            }
            _ => client,
        }
    }

    /// Why popup windows stopped, once.
    pub(crate) fn take_popup_error(&mut self) -> Option<String> {
        self.popup_error.take()
    }

    /// The window moved: its popups go with it.
    pub(crate) fn follow_popups(&self) {
        if let Some(popups) = &self.popups {
            popups.follow();
        }
    }

    /// The device pixels a popup covers: what its commands draw (each cut by the stencil and
    /// shader clips it draws in) and where it takes the pointer, within `area`, rounded out;
    /// empty when that is nothing.
    fn popup_rect(&self, request: &BeyondRequest, area: [f32; 4]) -> [i32; 4] {
        let (width, height) = (self.width as f32, self.height as f32);
        let mut clips: Vec<[f32; 4]> = Vec::new();
        let mut covered = request.region.iter().fold(
            [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
            |covered, rect| {
                [
                    covered[0].min(rect.x0 as f32),
                    covered[1].min(rect.y0 as f32),
                    covered[2].max(rect.x1 as f32),
                    covered[3].max(rect.y1 as f32),
                ]
            },
        );
        let range = request.commands.clone();
        for index in range {
            // Held to the shader clips too: rows a scroll area cuts off must not grow the
            // popup, or each scrolled frame moves its window.
            let mut bounds = match &self.commands[index] {
                DrawCommand::Draw { first, count, .. } => shader_clipped_bounds(
                    &self.vertices,
                    &self.states,
                    &self.indices[*first as usize..(*first + *count) as usize],
                    width,
                    height,
                ),
                _ => self.command_raw_bounds(index, width, height),
            };
            if let Some(clip) = clips.last() {
                bounds = [
                    bounds[0].max(clip[0]),
                    bounds[1].max(clip[1]),
                    bounds[2].min(clip[2]),
                    bounds[3].min(clip[3]),
                ];
            }
            match &self.commands[index] {
                DrawCommand::PushClip { .. } => clips.push(bounds),
                DrawCommand::PopClip { .. } => {
                    clips.pop();
                }
                DrawCommand::Draw { .. } | DrawCommand::Glass { .. } => {
                    if bounds[0] < bounds[2] && bounds[1] < bounds[3] {
                        covered = [
                            covered[0].min(bounds[0]),
                            covered[1].min(bounds[1]),
                            covered[2].max(bounds[2]),
                            covered[3].max(bounds[3]),
                        ];
                    }
                }
            }
        }
        let rect = [
            covered[0].max(area[0]).floor() as i32,
            covered[1].max(area[1]).floor() as i32,
            covered[2].min(area[2]).ceil() as i32,
            covered[3].min(area[3]).ceil() as i32,
        ];
        if rect[0] < rect[2] && rect[1] < rect[3] {
            rect
        } else {
            [0; 4]
        }
    }

    /// The popups of the frame just prepared: made for overlays new to it, placed over what
    /// they draw, closed with their overlays; their commands leave the window's passes. An
    /// overlay whose popup cannot be made stays in the window.
    fn sync_popups(&mut self) {
        self.detached.clear();
        // Where the tree places overlays: the work area joined with the window's own client area
        // (`Tree::placement_area`).
        let client = [0.0, 0.0, self.width as f32, self.height as f32];
        let area = self
            .beyond_area
            .filter(|_| self.draws_beyond_root())
            .map(|work| placement_area(client, work));
        let requests = std::mem::take(&mut self.beyond_requests);
        if let Some(popups) = &mut self.popups {
            popups
                .shown
                .retain(|id, _| area.is_some() && requests.iter().any(|request| request.id == *id));
        }
        if let Some(area) = area {
            for request in &requests {
                if let Err(error) = self.show_popup(request, area) {
                    // Drawn in the window, this frame and from now on.
                    self.popups_failed = true;
                    self.popup_error = Some(format!(
                        "Overlays stay inside the window: a popup window failed ({error})"
                    ));
                    self.popups = None;
                    self.detached.clear();
                    break;
                }
                if !request.commands.is_empty() {
                    self.detached.push(request.commands.clone());
                }
            }
        }
        if let Some(popups) = &mut self.popups {
            if popups.shown.is_empty() {
                self.popups = None;
            } else {
                // As the tree stacks the layers, for what shows and what takes the pointer.
                popups.stack(requests.iter().map(|request| request.id.clone()).collect());
            }
        }
        self.beyond_requests = requests;
    }

    fn show_popup(&mut self, request: &BeyondRequest, area: [f32; 4]) -> Result<(), String> {
        let rect = self.popup_rect(request, area);
        let size = ((rect[2] - rect[0]) as u32, (rect[3] - rect[1]) as u32);
        if self.popups.is_none() {
            self.popups = Some(popups::Popups::new(&self.device)?);
        }
        let popups = self.popups.as_mut().expect("made above");
        if !popups.shown.contains_key(&request.id) {
            popups.open(&self.device, &self.factory, self.hwnd.0, &request.id, size)?;
        }
        popups.fit(&self.device, &request.id, size)?;
        let popup = popups.shown.get_mut(&request.id).expect("opened above");
        popup.origin = (rect[0], rect[1]);
        popup.commands = if size.0 > 0 {
            request.commands.clone()
        } else {
            0..0
        };
        popup.window.place(
            rect,
            request
                .region
                .iter()
                .map(|rect| {
                    [
                        rect.x0.floor() as i32,
                        rect.y0.floor() as i32,
                        rect.x1.ceil() as i32,
                        rect.y1.ceil() as i32,
                    ]
                })
                .collect(),
        );
        Ok(())
    }

    /// Draws each popup's commands into its swap chain, from where it sits in the window's
    /// device pixels, over a clear (see-through) target, and shows them.
    fn draw_popups(&self) -> Result<(), String> {
        let Some(popups) = &self.popups else {
            return Ok(());
        };
        let clear_stencil = windows::Win32::Graphics::Direct3D11::D3D11_CLEAR_STENCIL.0;
        let (width, height) = (self.width as f32, self.height as f32);
        for popup in popups.shown.values() {
            let (Some(view), Some(depth)) = (&popup.view, &popup.depth) else {
                continue;
            };
            // A frame of the window that leaves the popup as it was: it keeps what it shows. One
            // that draws nothing now (faded out, still mounted) is cleared once.
            let signature = self.popup_signature(popup);
            if popup.drawn.get() == Some(signature) {
                continue;
            }
            let (w, h) = (popup.size.0 as f32, popup.size.1 as f32);
            let (x, y) = (popup.origin.0 as f32, popup.origin.1 as f32);
            // Window NDC onto the popup's target, as `tile_transform` does for a tile.
            upload_dynamic(
                &self.context,
                &self.target_transform,
                bytemuck::cast_slice(&[
                    width / w,
                    height / h,
                    (width - 2.0 * x) / w - 1.0,
                    1.0 - (height - 2.0 * y) / h,
                ]),
            )?;
            self.set_viewport(popup.size.0, popup.size.1);
            unsafe {
                self.context.RSSetState(&self.rasterizer);
                self.context
                    .OMSetRenderTargets(Some(&[Some(view.clone())]), Some(depth));
                self.context.ClearRenderTargetView(view, &[0.0; 4]);
                self.context
                    .ClearDepthStencilView(depth, clear_stencil, 1.0, 0);
            }
            self.replay_commands(None, &[], popup.commands.clone(), &[], false);
            unsafe {
                self.context.PSSetShaderResources(0, Some(&[None]));
                self.context.OMSetRenderTargets(None, None);
            }
            popup.present()?;
            popup.drawn.set(Some(signature));
        }
        popups.commit()
    }

    fn draw_frame(&mut self, background: Color) -> Result<(), String> {
        self.present_rects = None;
        self.ensure_gpu_buffers()?;
        // The buffers go up before the first draw that reads them, but first thing when a
        // removed device must fail the upload (even with them up since a capture), or when
        // popups, drawn after the present, may read them.
        let popups_shown = self.popups_fresh
            && self
                .popups
                .as_ref()
                .is_some_and(|popups| !popups.shown.is_empty());
        if unsafe { self.device.GetDeviceRemovedReason() }.is_err() {
            self.uploaded.set(false);
            self.upload_frame_buffers()?;
        } else if popups_shown {
            self.upload_frame_buffers()?;
        }
        let mut bg = rgba(background);
        if self.transparent {
            // Premultiplied, as the composition swap chain is.
            bg = [bg[0] * bg[3], bg[1] * bg[3], bg[2] * bg[3], bg[3]];
        } else if self.composition.is_some() {
            // The UI swap chain has alpha now; the window itself stays opaque.
            bg[3] = 1.0;
        }
        self.bind_pipeline();
        let has_glass = self
            .commands
            .iter()
            .any(|command| matches!(command, DrawCommand::Glass { .. }));
        if has_glass && self.tile.is_none() {
            if self.backdrop.is_none() {
                self.backdrop = Some(create_backdrop(&self.device, self.width, self.height)?);
            }
        } else {
            self.backdrop = None;
        }
        let clear_stencil = windows::Win32::Graphics::Direct3D11::D3D11_CLEAR_STENCIL.0;
        if self.tile.is_none() {
            return self.draw_retained(bg, clear_stencil);
        }
        // Each tile replays the commands that touch it. The vertex shader maps window
        // NDC onto the tile (scale W/T, H/T plus an offset) so the viewport stays the
        // tile itself; a negative viewport origin hung Intel's driver on some scenes.
        let mut bounds = self.command_bounds();
        // What is painted apart is no part of the window's frame, nor of its damage.
        for range in &self.detached {
            bounds[range.clone()].fill([0.0; 4]);
        }
        let command_hashes = self.command_hashes();
        let backbuffer: ID3D11Texture2D =
            unsafe { self.swap_chain.GetBuffer(0) }.map_err(win_error)?;
        if self.frame_cache.is_none() {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { backbuffer.GetDesc(&mut desc) };
            desc.BindFlags = 0;
            desc.MiscFlags = 0;
            let mut cache = None;
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut cache)) }
                .map_err(win_error)?;
            self.frame_cache = Some(cache.ok_or("D3D11 frame cache was not created")?);
            self.tile_hashes.clear();
        }
        let columns = self.width.div_ceil(MSAA_TILE) as usize;
        let tiles = columns * self.height.div_ceil(MSAA_TILE) as usize;
        let hashes_fresh = self.tile_hashes.len() != tiles;
        if hashes_fresh {
            self.tile_hashes = vec![0; tiles];
        }
        let size = MSAA_TILE as f32;
        let mut hashes = std::mem::take(&mut self.tile_hashes);
        let tile_hashes = Self::tile_hashes_of(
            &self.commands,
            (self.width, self.height),
            &bounds,
            &command_hashes,
            bg,
            MSAA_TILE,
        );
        let mut changed = Vec::new();
        let (Some(tile), Some(cache)) = (&self.tile, &self.frame_cache) else {
            return Err("D3D11 MSAA tile is unavailable".into());
        };
        self.set_viewport(MSAA_TILE, MSAA_TILE);
        for y in (0..self.height).step_by(MSAA_TILE as usize) {
            for x in (0..self.width).step_by(MSAA_TILE as usize) {
                let (left, top) = (x as f32, y as f32);
                let slot = (y / MSAA_TILE) as usize * columns + (x / MSAA_TILE) as usize;
                let hash = tile_hashes[slot];
                if hashes[slot] == hash {
                    continue;
                }
                hashes[slot] = hash;
                changed.push([
                    left,
                    top,
                    (left + size).min(self.width as f32),
                    (top + size).min(self.height as f32),
                ]);
                self.draw_msaa_tile(tile, cache, (x, y), bg, clear_stencil, &bounds)?;
            }
        }
        if !hashes_fresh && gpu_damage_check() {
            self.check_msaa_tiles(tile, cache, bg, clear_stencil, &bounds)?;
        }
        unsafe {
            self.context.PSSetShaderResources(0, Some(&[None]));
            self.context.CopyResource(&backbuffer, cache);
        }
        // This path writes whole buffers outside the retained canvas: resync it after.
        self.back_damage = [None, None];
        self.tile_hashes = hashes;
        if !hashes_fresh && !partial_redraw_disabled() {
            self.present_rects = Some(merge_rects(changed).into_iter().map(to_rect).collect());
        }
        Ok(())
    }

    /// Draws the MSAA tile whose corner is `at` (window pixels) and copies it, resolved, to the
    /// same place in `target`.
    fn draw_msaa_tile(
        &self,
        tile: &MsaaTile,
        target: &ID3D11Texture2D,
        at: (u32, u32),
        bg: [f32; 4],
        clear_stencil: u32,
        bounds: &[[f32; 4]],
    ) -> Result<(), String> {
        let (x, y) = at;
        let (left, top, size) = (x as f32, y as f32, MSAA_TILE as f32);
        self.upload_frame_buffers()?;
        let transform = tile_transform(self.width, self.height, x, y);
        upload_dynamic(
            &self.context,
            &self.target_transform,
            bytemuck::cast_slice(&transform),
        )?;
        unsafe {
            self.context.OMSetRenderTargets(
                Some(&[Some(tile.color_view.clone())]),
                Some(&tile.depth_view),
            );
            self.context.ClearRenderTargetView(&tile.color_view, &bg);
            self.context
                .ClearDepthStencilView(&tile.depth_view, clear_stencil, 1.0, 0);
        }
        self.replay(Some([left, top, left + size, top + size]), bounds);
        let region = windows::Win32::Graphics::Direct3D11::D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: MSAA_TILE.min(self.width - x),
            bottom: MSAA_TILE.min(self.height - y),
            back: 1,
        };
        unsafe {
            self.context.OMSetRenderTargets(None, None);
            self.context.ResolveSubresource(
                &tile.resolved,
                0,
                &tile.color,
                0,
                DXGI_FORMAT_B8G8R8A8_UNORM,
            );
            self.context.CopySubresourceRegion(
                target,
                0,
                x,
                y,
                0,
                &tile.resolved,
                0,
                Some(&region),
            );
        }
        Ok(())
    }

    /// TARVE_GPU_DAMAGE_CHECK=1: after an MSAA frame kept tiles from earlier frames, draws every
    /// tile afresh into another texture and fails if it differs from the frame. For tests.
    fn check_msaa_tiles(
        &self,
        tile: &MsaaTile,
        frame: &ID3D11Texture2D,
        bg: [f32; 4],
        clear_stencil: u32,
        bounds: &[[f32; 4]],
    ) -> Result<(), String> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { frame.GetDesc(&mut desc) };
        let mut fresh = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut fresh)) }.map_err(win_error)?;
        let fresh = fresh.ok_or("D3D11 MSAA check texture was not created")?;
        for y in (0..self.height).step_by(MSAA_TILE as usize) {
            for x in (0..self.width).step_by(MSAA_TILE as usize) {
                self.draw_msaa_tile(tile, &fresh, (x, y), bg, clear_stencil, bounds)?;
            }
        }
        let expected = self.read_pixels(&fresh)?;
        let actual = self.read_pixels(frame)?;
        match frame_mismatch(&expected, &actual, self.width as usize) {
            Some(mismatch) => Err(format!(
                "D3D11 MSAA tiles kept from earlier frames differ from a full redraw in {mismatch}"
            )),
            None => Ok(()),
        }
    }

    /// Single-sample frame: redraws the changed tiles of the retained canvas (all of
    /// it on the first frame, after a resize or when most of it changed), then
    /// copies the canvas to the back buffer.
    fn draw_retained(&mut self, bg: [f32; 4], clear_stencil: u32) -> Result<(), String> {
        let depth_view = self
            .depth_view
            .clone()
            .ok_or("D3D11 stencil target is unavailable")?;
        upload_dynamic(
            &self.context,
            &self.target_transform,
            bytemuck::cast_slice(&[1.0_f32, 1.0, 0.0, 0.0]),
        )?;
        self.set_viewport(self.width, self.height);
        let backbuffer: ID3D11Texture2D =
            unsafe { self.swap_chain.GetBuffer(0) }.map_err(win_error)?;
        if self.canvas.is_none() {
            self.canvas = Some(create_canvas(&self.device, &backbuffer)?);
            self.tile_hashes.clear();
            self.back_damage = [None, None];
        }
        let canvas = self.canvas.clone().ok_or("D3D11 canvas is unavailable")?;
        let trace_started = std::time::Instant::now();
        let mut bounds = self.command_bounds();
        // What popups draw is no part of the window's frame, nor of its damage.
        for range in &self.detached {
            bounds[range.clone()].fill([0.0; 4]);
        }
        let trace_bounds = trace_started.elapsed();
        let damage = self.damage_rects(&bounds, bg);
        let trace_damage = trace_started.elapsed();
        self.present_rects = damage
            .as_ref()
            .map(|rects| rects.iter().map(|rect| to_rect(*rect)).collect());
        // Nothing changed and nothing to present: the back buffer is not touched either.
        if damage.as_ref().is_some_and(Vec::is_empty) && self.composition.is_none() {
            return Ok(());
        }
        if damage.as_ref().is_none_or(|rects| !rects.is_empty()) {
            self.upload_frame_buffers()?;
        }
        self.current_target = Some((canvas.view.clone(), canvas.texture.clone()));
        unsafe {
            self.context
                .OMSetRenderTargets(Some(&[Some(canvas.view.clone())]), Some(&depth_view));
        }
        let partial = match &damage {
            None => {
                unsafe {
                    self.context.ClearRenderTargetView(&canvas.view, &bg);
                    self.context
                        .ClearDepthStencilView(&depth_view, clear_stencil, 1.0, 0);
                }
                self.replay(None, &[]);
                false
            }
            Some(rects) => {
                unsafe { self.context.RSSetState(&self.scissor_rasterizer) };
                for rect in rects {
                    let scissor = windows::Win32::Foundation::RECT {
                        left: rect[0] as i32,
                        top: rect[1] as i32,
                        right: rect[2] as i32,
                        bottom: rect[3] as i32,
                    };
                    unsafe {
                        self.context.RSSetScissorRects(Some(&[scissor]));
                        canvas
                            .context1
                            .ClearView(&canvas.view, &bg, Some(&[scissor]));
                        self.context
                            .ClearDepthStencilView(&depth_view, clear_stencil, 1.0, 0);
                        self.context.OMSetRenderTargets(
                            Some(&[Some(canvas.view.clone())]),
                            Some(&depth_view),
                        );
                    }
                    self.replay(Some(*rect), &bounds);
                }
                unsafe { self.context.RSSetState(&self.rasterizer) };
                !rects.is_empty()
            }
        };
        // The back buffer holds the canvas as of the last frame it was given: only what
        // changed since goes over (the whole canvas each frame cost a full-window copy,
        // ~32 MB of traffic per hovered frame at 2560×1600).
        for slot in &mut self.back_damage {
            match (slot.as_mut(), &damage) {
                (Some(pending), Some(rects)) => pending.extend_from_slice(rects),
                _ => *slot = None,
            }
        }
        let index = self.back_buffer;
        let pending = if self.composition.is_none() {
            self.back_damage[index].replace(Vec::new())
        } else {
            self.back_damage[index] = None;
            None
        };
        unsafe {
            self.context.PSSetShaderResources(0, Some(&[None]));
            self.context.OMSetRenderTargets(None, None);
            match pending {
                Some(rects) => {
                    for rect in merge_rects(rects) {
                        let area = windows::Win32::Graphics::Direct3D11::D3D11_BOX {
                            left: rect[0] as u32,
                            top: rect[1] as u32,
                            front: 0,
                            right: (rect[2] as u32).min(self.width),
                            bottom: (rect[3] as u32).min(self.height),
                            back: 1,
                        };
                        if area.right > area.left && area.bottom > area.top {
                            self.context.CopySubresourceRegion(
                                &backbuffer,
                                0,
                                area.left,
                                area.top,
                                0,
                                &canvas.texture,
                                0,
                                Some(&area),
                            );
                        }
                    }
                }
                None => self.context.CopyResource(&backbuffer, &canvas.texture),
            }
        }
        self.current_target = None;
        #[expect(
            clippy::print_stderr,
            reason = "TARVE_TRACE_GPU timing trace to stderr"
        )]
        if std::env::var_os("TARVE_TRACE_GPU").is_some() {
            let redrawn = damage.as_ref().map_or(1.0, |rects| {
                rects
                    .iter()
                    .map(|r| (r[2] - r[0]) * (r[3] - r[1]))
                    .sum::<f32>()
                    / (self.width as f32 * self.height as f32)
            });
            eprintln!(
                "gpu bounds={:.2} damage={:.2} draw+copy={:.2} commands={} partial={partial} redrawn={redrawn:.4}",
                trace_bounds.as_secs_f64() * 1e3,
                (trace_damage - trace_bounds).as_secs_f64() * 1e3,
                (trace_started.elapsed() - trace_damage).as_secs_f64() * 1e3,
                self.commands.len()
            );
        }
        if partial && gpu_damage_check() {
            self.check_partial_redraw(bg, clear_stencil, &canvas, &backbuffer, &depth_view)?;
        }
        Ok(())
    }

    /// The window areas to redraw this frame: the changed tiles merged into
    /// disjoint rectangles, each grown to hold the whole backdrop region of every
    /// glass that draws inside it (glass blurs what lies under it, so its backdrop
    /// must be redrawn in the same pass). Passes may then overlap: each one
    /// redraws its rectangle from scratch. `None`: redraw everything.
    fn damage_rects(&mut self, bounds: &[[f32; 4]], bg: [f32; 4]) -> Option<Vec<[f32; 4]>> {
        let (width, height) = (self.width, self.height);
        let edge = damage_tile();
        let columns = width.div_ceil(edge) as usize;
        let tiles = columns * height.div_ceil(edge) as usize;
        // Most of the frame painted anew (an animation of everything): the damage would cover
        // it anyway, so hashing every command's vertices (~4 ms for 12,000) buys nothing.
        if self.reused_commands * 2 < self.commands.len() && !gpu_damage_check() {
            self.tile_hashes.clear();
            self.frame_hashes.clear();
            return None;
        }
        let fresh = self.tile_hashes.len() != tiles;
        if fresh {
            self.tile_hashes = vec![0; tiles];
        }
        let command_hashes = self.command_hashes();
        let mut hashes = std::mem::take(&mut self.tile_hashes);
        let tile_hashes = Self::tile_hashes_of(
            &self.commands,
            (width, height),
            bounds,
            &command_hashes,
            bg,
            edge,
        );
        // TARVE_GPU_DAMAGE_CHECK=1 also checks the one-pass tile hashes against a pass per tile.
        if gpu_damage_check() {
            for y in (0..height).step_by(edge as usize) {
                for x in (0..width).step_by(edge as usize) {
                    let area = [
                        x as f32,
                        y as f32,
                        (x + edge).min(width) as f32,
                        (y + edge).min(height) as f32,
                    ];
                    let slot = (y / edge) as usize * columns + (x / edge) as usize;
                    assert_eq!(
                        tile_hashes[slot],
                        Self::tile_hash(&self.commands, area, bounds, &command_hashes, bg),
                        "tile hash at {x},{y}"
                    );
                }
            }
        }
        let mut rects = Vec::new();
        for y in (0..height).step_by(edge as usize) {
            for x in (0..width).step_by(edge as usize) {
                let area = [
                    x as f32,
                    y as f32,
                    (x + edge).min(width) as f32,
                    (y + edge).min(height) as f32,
                ];
                let slot = (y / edge) as usize * columns + (x / edge) as usize;
                let hash = tile_hashes[slot];
                if hashes[slot] != hash {
                    hashes[slot] = hash;
                    rects.push(area);
                }
            }
        }
        self.tile_hashes = hashes;
        if fresh || partial_redraw_disabled() {
            return None;
        }
        let glass: Vec<([f32; 4], [f32; 4])> = self
            .commands
            .iter()
            .enumerate()
            .filter_map(|(index, command)| match command {
                DrawCommand::Glass { region, .. } => {
                    Some((bounds[index], region.map(|value| value as f32)))
                }
                _ => None,
            })
            .collect();
        let rects = grow_damage_over_glass(merge_rects(rects), &glass);
        let damaged: f32 = rects.iter().map(|r| (r[2] - r[0]) * (r[3] - r[1])).sum();
        (damaged <= 0.6 * width as f32 * height as f32).then_some(rects)
    }

    /// TARVE_GPU_DAMAGE_CHECK=1: after a partial redraw, draws the whole frame into
    /// the back buffer and fails if it differs from the canvas. For tests.
    fn check_partial_redraw(
        &mut self,
        bg: [f32; 4],
        clear_stencil: u32,
        canvas: &Canvas,
        backbuffer: &ID3D11Texture2D,
        depth_view: &ID3D11DepthStencilView,
    ) -> Result<(), String> {
        let render_target = self
            .render_target
            .clone()
            .ok_or("D3D11 render target is unavailable")?;
        self.upload_frame_buffers()?;
        self.current_target = Some((render_target.clone(), backbuffer.clone()));
        unsafe {
            self.context.ClearRenderTargetView(&render_target, &bg);
            self.context
                .ClearDepthStencilView(depth_view, clear_stencil, 1.0, 0);
            self.context
                .OMSetRenderTargets(Some(&[Some(render_target)]), Some(depth_view));
        }
        self.replay(None, &[]);
        self.current_target = None;
        unsafe {
            self.context.PSSetShaderResources(0, Some(&[None]));
            self.context.OMSetRenderTargets(None, None);
        }
        let expected = self.read_pixels(backbuffer)?;
        let actual = self.read_pixels(&canvas.texture)?;
        // Present what the full redraw produced either way.
        unsafe { self.context.CopyResource(backbuffer, &canvas.texture) };
        if let Some(mismatch) = frame_mismatch(&expected, &actual, self.width as usize) {
            return Err(format!(
                "D3D11 partial redraw differs from a full redraw in {mismatch}"
            ));
        }
        Ok(())
    }

    /// Tightly packed BGRA rows of a window-sized texture.
    fn read_pixels(&self, texture: &ID3D11Texture2D) -> Result<Vec<u8>, String> {
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.Usage = windows::Win32::Graphics::Direct3D11::D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = windows::Win32::Graphics::Direct3D11::D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut staging)) }
            .map_err(win_error)?;
        let staging = staging.ok_or("D3D11 staging texture was not created")?;
        unsafe { self.context.CopyResource(&staging, texture) };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context.Map(
                &staging,
                0,
                windows::Win32::Graphics::Direct3D11::D3D11_MAP_READ,
                0,
                Some(&mut mapped),
            )
        }
        .map_err(win_error)?;
        let (width, height) = (desc.Width as usize, desc.Height as usize);
        let mut pixels = Vec::with_capacity(width * height * 4);
        for row in 0..height {
            let start = unsafe { (mapped.pData as *const u8).add(row * mapped.RowPitch as usize) };
            pixels.extend_from_slice(unsafe { std::slice::from_raw_parts(start, width * 4) });
        }
        unsafe { self.context.Unmap(&staging, 0) };
        Ok(pixels)
    }

    /// One hash per command over what it draws (kind, texture, vertices),
    /// computed once per frame; tiles then combine only the visible ones.
    fn command_hashes(&mut self) -> Vec<u64> {
        let hashes: Vec<u64> = (0..self.commands.len())
            .map(|index| self.command_hash(index))
            .collect();
        self.frame_hashes = hashes.clone();
        hashes
    }

    /// What popup `popup` shows, by its commands and where it sits in the window.
    fn popup_signature(&self, popup: &popups::PopupSurface) -> u64 {
        let seed = [
            popup.origin.0 as u32,
            popup.origin.1 as u32,
            popup.size.0,
            popup.size.1,
            self.width,
            self.height,
        ]
        .into_iter()
        .fold(self.texture_epoch, |hash, word| {
            mix_hash(hash, u64::from(word))
        });
        popup
            .commands
            .clone()
            .fold(seed, |hash, index| mix_hash(hash, self.command_hash(index)))
    }

    /// Command `index`'s hash over what it draws: what a reused span brought along, else
    /// computed.
    fn command_hash(&self, index: usize) -> u64 {
        if let Some(Some((hash, _))) = self.known.get(index) {
            return *hash;
        }
        let (tag, first, count, texture) = match &self.commands[index] {
            DrawCommand::Draw {
                first,
                count,
                texture,
            } => (
                0_u64,
                *first,
                *count,
                match texture {
                    TextureRef::Solid => 0,
                    TextureRef::Glyph(view)
                    | TextureRef::ClearType(view)
                    | TextureRef::Image(view) => view.id,
                    // A new picture in the same texture must repaint its tiles.
                    // A hole for a composition layer stays the same as pictures change.
                    TextureRef::Video(_, _, id) if self.punched.contains(&**id) => {
                        mix_hash(PUNCH_HASH, hash_str(id))
                    }
                    TextureRef::Hole(id) if self.punched.contains(&**id) => {
                        mix_hash(PUNCH_HASH, hash_str(id))
                    }
                    TextureRef::Hole(_) => 0,
                    TextureRef::Video(view, generation, _) => {
                        mix_hash(view.first().id, *generation)
                    }
                },
            ),
            DrawCommand::PushClip { first, count } => (1, *first, *count, 0),
            DrawCommand::PopClip { first, count } => (2, *first, *count, 0),
            DrawCommand::Glass {
                quad,
                params,
                colors,
                spacing,
                blend,
                shapes,
                ..
            } => {
                let mut seed = mix_hash(0, u64::from(blend.to_bits()));
                for value in params
                    .iter()
                    .chain(colors.rows.iter().flatten())
                    .chain([&colors.shown, spacing])
                    .chain(shapes.iter().flatten())
                {
                    seed = mix_hash(seed, u64::from(value.to_bits()));
                }
                seed = mix_hash(seed, colors.pre as u64);
                (3, quad.0, quad.1, seed)
            }
        };
        Self::hash_triangles(
            mix_hash(mix_hash(mix_hash(0, tag), texture), u64::from(count)),
            &self.indices[first as usize..(first + count) as usize],
            &self.vertices,
            &self.state_hashes,
        )
    }

    /// `hash` folded with the triangles `indices` make of `vertices`: each vertex of the range
    /// the indices span once (a quad's shared corners are not hashed again), then the indices
    /// into it.
    fn hash_triangles(
        mut hash: u64,
        indices: &[u32],
        vertices: &[Vertex],
        state_hashes: &[u64],
    ) -> u64 {
        let (low, high) = indices.iter().fold((u32::MAX, 0), |(low, high), &index| {
            (low.min(index), high.max(index))
        });
        if low > high {
            return hash;
        }
        for vertex in &vertices[low as usize..=high as usize] {
            let words: &[u32] = bytemuck::cast_slice(bytemuck::bytes_of(vertex));
            // The state by what it holds: its index differs from frame to frame.
            for word in &words[..words.len() - 1] {
                hash = mix_hash(hash, u64::from(*word));
            }
            hash = mix_hash(hash, state_hashes[vertex.state as usize]);
        }
        for &index in indices {
            hash = mix_hash(hash, u64::from(index - low));
        }
        hash
    }

    /// `tile_hash` of every `edge`-sided tile inside the `width` × `height` window, in one pass
    /// over the commands: each command folds into the tiles its bounds touch only (a pass per
    /// tile over every command cost ~5 ms for a frame of 3,000 boxes).
    fn tile_hashes_of(
        commands: &[DrawCommand],
        (width, height): (u32, u32),
        bounds: &[[f32; 4]],
        command_hashes: &[u64],
        background: [f32; 4],
        edge: u32,
    ) -> Vec<u64> {
        let columns = width.div_ceil(edge) as usize;
        let rows = height.div_ceil(edge) as usize;
        let mut start = 0_u64;
        for channel in background {
            start = mix_hash(start, u64::from(channel.to_bits()));
        }
        let mut hashes = vec![start; columns * rows];
        let tile = edge as f32;
        let mut clip_depth = 0_u64;
        for (index, command) in commands.iter().enumerate() {
            let b = bounds[index];
            if b[0] < width as f32
                && b[2] > 0.0
                && b[1] < height as f32
                && b[3] > 0.0
                && b[0] < b[2]
                && b[1] < b[3]
            {
                let column0 = (b[0].max(0.0) / tile).floor() as usize;
                let column1 = (((b[2] / tile).ceil() as usize).max(1) - 1).min(columns - 1);
                let row0 = (b[1].max(0.0) / tile).floor() as usize;
                let row1 = (((b[3] / tile).ceil() as usize).max(1) - 1).min(rows - 1);
                for row in row0..=row1 {
                    let (y0, y1) = (
                        row as f32 * tile,
                        ((row as u32 + 1) * edge).min(height) as f32,
                    );
                    if !(b[1] < y1 && b[3] > y0) {
                        continue;
                    }
                    for column in column0..=column1.min(columns - 1) {
                        let (x0, x1) = (
                            column as f32 * tile,
                            ((column as u32 + 1) * edge).min(width) as f32,
                        );
                        if b[0] < x1 && b[2] > x0 {
                            let slot = row * columns + column;
                            hashes[slot] =
                                mix_hash(mix_hash(hashes[slot], clip_depth), command_hashes[index]);
                        }
                    }
                }
            }
            match command {
                DrawCommand::PushClip { .. } => clip_depth += 1,
                DrawCommand::PopClip { .. } => clip_depth = clip_depth.saturating_sub(1),
                DrawCommand::Draw { .. } | DrawCommand::Glass { .. } => {}
            }
        }
        for hash in &mut hashes {
            *hash = (*hash).max(1);
        }
        hashes
    }

    /// What one tile would draw: the visible commands in order with their
    /// stencil depth, plus the clear colour. Equal hashes mean equal pixels, so
    /// the cached tile is reused. Never zero, so a fresh cache entry misses.
    fn tile_hash(
        commands: &[DrawCommand],
        area: [f32; 4],
        bounds: &[[f32; 4]],
        command_hashes: &[u64],
        background: [f32; 4],
    ) -> u64 {
        let mut hash = 0_u64;
        for channel in background {
            hash = mix_hash(hash, u64::from(channel.to_bits()));
        }
        let mut clip_depth = 0_u64;
        for (index, command) in commands.iter().enumerate() {
            let b = bounds[index];
            // An empty box draws nothing (`tile_hashes_of` skips it too).
            let drawn = b[0] < b[2] && b[1] < b[3];
            if drawn && b[0] < area[2] && b[2] > area[0] && b[1] < area[3] && b[3] > area[1] {
                hash = mix_hash(mix_hash(hash, clip_depth), command_hashes[index]);
            }
            match command {
                DrawCommand::PushClip { .. } => clip_depth += 1,
                DrawCommand::PopClip { .. } => clip_depth = clip_depth.saturating_sub(1),
                DrawCommand::Draw { .. } | DrawCommand::Glass { .. } => {}
            }
        }
        hash.max(1)
    }

    fn set_viewport(&self, width: u32, height: u32) {
        unsafe {
            self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
        }
    }

    /// The rasterizer, shaders, buffers and layout the frame's commands draw with.
    fn bind_pipeline(&self) {
        unsafe {
            self.context.RSSetState(&self.rasterizer);
            self.context.IASetInputLayout(&self.input_layout);
            self.context
                .IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            let stride = size_of::<Vertex>() as u32;
            let offset = 0_u32;
            let buffers = [Some(self.vertex_buffer.clone())];
            let strides = [stride];
            let offsets = [offset];
            self.context.IASetVertexBuffers(
                0,
                1,
                Some(buffers.as_ptr()),
                Some(strides.as_ptr()),
                Some(offsets.as_ptr()),
            );
            self.context
                .IASetIndexBuffer(&self.index_buffer, DXGI_FORMAT_R32_UINT, 0);
            self.context.VSSetShader(&self.vertex_shader, None);
            self.context
                .VSSetConstantBuffers(0, Some(&[Some(self.target_transform.clone())]));
            self.context
                .VSSetShaderResources(2, Some(&[Some(self.state_view.clone())]));
            self.context.PSSetShader(&self.pixel_shader, None);
            self.context.PSSetConstantBuffers(
                1,
                Some(&[
                    Some(self.glass_params.clone()),
                    Some(self.glass_shapes.clone()),
                ]),
            );
        }
    }

    /// Window-pixel bounds of command `index`'s triangles, one pixel wider for antialiased
    /// edges, unclipped: what a reused span brought along, else measured.
    fn command_raw_bounds(&self, index: usize, width: f32, height: f32) -> [f32; 4] {
        if let Some((_, raw)) = self.known.get(index).copied().flatten() {
            return raw;
        }
        let (first, count) = match &self.commands[index] {
            DrawCommand::Draw { first, count, .. }
            | DrawCommand::PushClip { first, count }
            | DrawCommand::PopClip { first, count } => (*first, *count),
            DrawCommand::Glass { quad, .. } => *quad,
        };
        let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for &vertex in &self.indices[first as usize..(first + count) as usize] {
            let [nx, ny] = self.vertices[vertex as usize].pos;
            let x = (nx + 1.0) * 0.5 * width;
            let y = (1.0 - ny) * 0.5 * height;
            bounds = [
                bounds[0].min(x),
                bounds[1].min(y),
                bounds[2].max(x),
                bounds[3].max(y),
            ];
        }
        [
            bounds[0] - 1.0,
            bounds[1] - 1.0,
            bounds[2] + 1.0,
            bounds[3] + 1.0,
        ]
    }

    /// Window-pixel bounds of each command's triangles, one pixel wider for
    /// antialiased edges.
    fn command_bounds(&mut self) -> Vec<[f32; 4]> {
        let (width, height) = (self.width as f32, self.height as f32);
        // A draw inside a stencil clip can only touch the clip's pixels.
        let mut clips: Vec<[f32; 4]> = Vec::new();
        let mut raw_bounds = Vec::with_capacity(self.commands.len());
        let bounds = self
            .commands
            .iter()
            .enumerate()
            .map(|(command_index, command)| {
                let raw = self.command_raw_bounds(command_index, width, height);
                raw_bounds.push(raw);
                let mut bounds = raw;
                if let Some(clip) = clips.last() {
                    bounds = [
                        bounds[0].max(clip[0]),
                        bounds[1].max(clip[1]),
                        bounds[2].min(clip[2]),
                        bounds[3].min(clip[3]),
                    ];
                }
                match command {
                    DrawCommand::PushClip { .. } => clips.push(bounds),
                    DrawCommand::PopClip { .. } => {
                        clips.pop();
                    }
                    DrawCommand::Draw { .. } | DrawCommand::Glass { .. } => {}
                }
                bounds
            })
            .collect();
        self.frame_raw_bounds = raw_bounds;
        bounds
    }

    /// Issues the window's commands: the frame's, but those popups draw. With an `area`,
    /// commands whose bounds miss it are skipped; a skipped clip still moves the stencil
    /// depth, so whatever it would have clipped stays hidden in this tile.
    fn replay(&self, area: Option<[f32; 4]>, bounds: &[[f32; 4]]) {
        self.replay_commands(area, bounds, 0..self.commands.len(), &self.detached, true);
    }

    /// Issues `commands` but the ranges in `skip` (ascending). Without a `backdrop` (a popup's
    /// target holds nothing of what is behind it), liquid glass draws its tint alone.
    fn replay_commands(
        &self,
        area: Option<[f32; 4]>,
        bounds: &[[f32; 4]],
        commands: std::ops::Range<usize>,
        skip: &[std::ops::Range<usize>],
        backdrop: bool,
    ) {
        debug_assert!(self.uploaded.get(), "D3D11 commands replayed before upload");
        let mut skips = skip.iter();
        let mut next_skip = skips.next();
        let visible = |index: usize| {
            area.is_none_or(|area| {
                let b = bounds[index];
                b[0] < area[2] && b[2] > area[0] && b[1] < area[3] && b[3] > area[1]
            })
        };
        // Consecutive draws with the same texture occupy contiguous index
        // ranges, so a run of them is one DrawIndexed. Solid draws sample no
        // texture: they join a run of any other but ClearType's (its own shader),
        // so a box and its label are one call. Draws outside this tile inside a
        // run are harmless: the viewport clips them. State is only set when it
        // changes; a UI frame drops from hundreds of calls to a few.
        #[derive(Clone, Copy, PartialEq)]
        enum State {
            Draw(u32),
            ClearType(u32),
            Push(u32),
            Pop(u32),
            Punch(u32),
        }
        let mut state: Option<State> = None;
        let mut bound_texture: Option<usize> = None;
        // First index, count, texture key (0: solid draws alone so far), ClearType.
        let mut batch: Option<(u32, u32, usize, bool)> = None;
        let flush = |batch: &mut Option<(u32, u32, usize, bool)>| {
            if let Some((first, count, _, _)) = batch.take() {
                unsafe { self.context.DrawIndexed(count, first, 0) };
            }
        };
        let bind = |texture: &TextureRef, key: usize, bound: &mut Option<usize>| {
            if *bound == Some(key) {
                return;
            }
            unsafe {
                match texture {
                    TextureRef::Solid | TextureRef::Hole(_) => return,
                    TextureRef::Glyph(view) | TextureRef::ClearType(view) => {
                        self.context
                            .PSSetSamplers(0, Some(&[Some(self.glyph_sampler.clone())]));
                        self.context
                            .PSSetShaderResources(0, Some(&[Some(view.view.clone())]));
                    }
                    TextureRef::Video(view, _, _) => {
                        self.context
                            .PSSetSamplers(0, Some(&[Some(self.image_sampler.clone())]));
                        match view {
                            VideoView::Rgba(rgba) => self
                                .context
                                .PSSetShaderResources(0, Some(&[Some(rgba.view.clone())])),
                            VideoView::Nv12 { luma, chroma, .. } => {
                                self.context.PSSetShaderResources(
                                    0,
                                    Some(&[Some(luma.view.clone()), Some(chroma.clone())]),
                                )
                            }
                        }
                    }
                    TextureRef::Image(view) => {
                        self.context
                            .PSSetSamplers(0, Some(&[Some(self.image_sampler.clone())]));
                        self.context
                            .PSSetShaderResources(0, Some(&[Some(view.view.clone())]));
                    }
                }
            }
            *bound = Some(key);
        };
        let set_state = |next: State, state: &mut Option<State>| {
            if *state == Some(next) {
                return;
            }
            let (blend, stencil, depth) = match next {
                State::Draw(depth) => (&self.blend, &self.stencil_draw, depth),
                State::ClearType(depth) => (
                    self.cleartype
                        .pipeline()
                        .map_or(&self.blend, |(_, blend)| blend),
                    &self.stencil_draw,
                    depth,
                ),
                State::Punch(depth) => (&self.punch_blend, &self.stencil_draw, depth),
                State::Push(depth) => (&self.clip_blend, &self.stencil_push, depth),
                State::Pop(depth) => (&self.clip_blend, &self.stencil_pop, depth),
            };
            unsafe {
                self.context
                    .OMSetBlendState(Some(blend), Some(&[0.0, 0.0, 0.0, 0.0]), u32::MAX);
                self.context.OMSetDepthStencilState(Some(stencil), depth);
            }
            *state = Some(next);
        };
        // ClearType draws swap in their own pixel shader; everything else uses the main one.
        let mut cleartype_shader = false;
        let use_cleartype = |on: bool, current: &mut bool| {
            if *current == on {
                return;
            }
            let shader = match self.cleartype.pipeline() {
                Some((shader, _)) if on => shader,
                _ => &self.pixel_shader,
            };
            unsafe { self.context.PSSetShader(shader, None) };
            *current = on;
        };
        let mut clip_depth = 0_u32;
        for index in commands {
            while next_skip.is_some_and(|range| index >= range.end) {
                next_skip = skips.next();
            }
            if next_skip.is_some_and(|range| index >= range.start) {
                flush(&mut batch);
                continue;
            }
            match &self.commands[index] {
                DrawCommand::Draw {
                    first,
                    count,
                    texture,
                } => {
                    let key = match texture {
                        TextureRef::Solid => 0,
                        TextureRef::Glyph(view)
                        | TextureRef::ClearType(view)
                        | TextureRef::Image(view) => {
                            windows::core::Interface::as_raw(&view.view) as usize
                        }
                        TextureRef::Hole(id) => {
                            // The surface's layer shows through (none yet: nothing to draw).
                            flush(&mut batch);
                            if self.punched.contains(&**id) && visible(index) {
                                use_cleartype(false, &mut cleartype_shader);
                                set_state(State::Punch(clip_depth), &mut state);
                                unsafe { self.context.DrawIndexed(*count, *first, 0) };
                            }
                            continue;
                        }
                        TextureRef::Video(_, _, id) if self.punched.contains(&**id) => {
                            // The video shows through: clear the UI's alpha under it.
                            flush(&mut batch);
                            if visible(index) {
                                use_cleartype(false, &mut cleartype_shader);
                                set_state(State::Punch(clip_depth), &mut state);
                                unsafe { self.context.DrawIndexed(*count, *first, 0) };
                            }
                            continue;
                        }
                        TextureRef::Video(view, _, _) => {
                            windows::core::Interface::as_raw(&view.first().view) as usize
                        }
                    };
                    let cleartype = matches!(texture, TextureRef::ClearType(_));
                    if let Some((batch_first, batch_count, batch_key, batch_cleartype)) = &mut batch
                        && *batch_first + *batch_count == *first
                        && (*batch_key == key
                            || (!cleartype && !*batch_cleartype && (key == 0 || *batch_key == 0)))
                    {
                        if *batch_key == 0 && key != 0 {
                            bind(texture, key, &mut bound_texture);
                            *batch_key = key;
                        }
                        *batch_count += *count;
                        continue;
                    }
                    if !visible(index) {
                        continue;
                    }
                    flush(&mut batch);
                    use_cleartype(cleartype, &mut cleartype_shader);
                    set_state(
                        if cleartype {
                            State::ClearType(clip_depth)
                        } else {
                            State::Draw(clip_depth)
                        },
                        &mut state,
                    );
                    bind(texture, key, &mut bound_texture);
                    batch = Some((*first, *count, key, cleartype));
                }
                DrawCommand::PushClip { first, count } => {
                    flush(&mut batch);
                    if visible(index) {
                        use_cleartype(false, &mut cleartype_shader);
                        set_state(State::Push(clip_depth), &mut state);
                        unsafe { self.context.DrawIndexed(*count, *first, 0) };
                    }
                    clip_depth = clip_depth.saturating_add(1);
                }
                DrawCommand::PopClip { first, count } => {
                    flush(&mut batch);
                    if visible(index) {
                        use_cleartype(false, &mut cleartype_shader);
                        set_state(State::Pop(clip_depth), &mut state);
                        unsafe { self.context.DrawIndexed(*count, *first, 0) };
                    }
                    clip_depth = clip_depth.saturating_sub(1);
                }
                DrawCommand::Glass {
                    blur_h,
                    blur_v,
                    quad,
                    region,
                    params,
                    colors,
                    spacing,
                    blend,
                    shapes,
                    ..
                } => {
                    flush(&mut batch);
                    if !visible(index) {
                        continue;
                    }
                    use_cleartype(false, &mut cleartype_shader);
                    let surface = GlassSurface {
                        params: *params,
                        region: *region,
                        blend: *blend,
                        shapes,
                    };
                    // Colour functions: every pass with the filtered shader, which reads them.
                    let filtered = self.bind_glass_filter(colors, *spacing);
                    let blurred = if backdrop {
                        self.blur_backdrop(*blur_h, *blur_v, &surface)
                    } else {
                        let _ = self.upload_glass_params(&surface, 0.0);
                        false
                    };
                    // The blur passes changed the render target and pipeline state.
                    state = None;
                    bound_texture = None;
                    set_state(State::Draw(clip_depth), &mut state);
                    unsafe { self.context.DrawIndexed(quad.1, quad.0, 0) };
                    if blurred {
                        unsafe { self.context.PSSetShaderResources(0, Some(&[None])) };
                    }
                    if filtered {
                        unsafe { self.context.PSSetShader(&self.pixel_shader, None) };
                    }
                }
            }
        }
        flush(&mut batch);
        use_cleartype(false, &mut cleartype_shader);
    }

    /// Copies the backdrop under a glass box, blurs it in place and leaves it bound
    /// as `tex0` for the glass quad. False (tint only) without a usable backdrop.
    fn blur_backdrop(
        &self,
        blur_h: (u32, u32),
        blur_v: (u32, u32),
        surface: &GlassSurface,
    ) -> bool {
        let region = surface.region;
        let (Some(backdrop), Some(render_target), Some(depth_view), None) = (
            &self.backdrop,
            &self.render_target,
            &self.depth_view,
            &self.tile,
        ) else {
            let _ = self.upload_glass_params(surface, 0.0);
            return false;
        };
        let (render_target, backbuffer) = match &self.current_target {
            Some((view, texture)) => (view, texture.clone()),
            None => match unsafe { self.swap_chain.GetBuffer::<ID3D11Texture2D>(0) } {
                Ok(backbuffer) => (render_target, backbuffer),
                Err(_) => {
                    let _ = self.upload_glass_params(surface, 0.0);
                    return false;
                }
            },
        };
        // Wide blurs run at half resolution: a quarter of the pixels, half the taps,
        // and nothing a blur that wide would show is lost.
        let half = surface.params[0] >= HALF_RES_BLUR_SIGMA;
        if self
            .upload_glass_params(surface, if half { 2.0 } else { 1.0 })
            .is_err()
        {
            return false;
        }
        let area = windows::Win32::Graphics::Direct3D11::D3D11_BOX {
            left: region[0],
            top: region[1],
            front: 0,
            right: region[2],
            bottom: region[3],
            back: 1,
        };
        unsafe {
            self.context.OMSetRenderTargets(None, None);
            self.context.CopySubresourceRegion(
                &backdrop.textures[0],
                0,
                region[0],
                region[1],
                0,
                &backbuffer,
                0,
                Some(&area),
            );
            self.context
                .OMSetBlendState(Some(&self.blend), Some(&[0.0, 0.0, 0.0, 0.0]), u32::MAX);
            self.context.OMSetDepthStencilState(None, 0);
            self.context
                .PSSetSamplers(0, Some(&[Some(self.image_sampler.clone())]));
            // The passes write only the backdrop textures, inside the region: no
            // scissor (a partial redraw's is in window pixels, not half ones).
            let rasterizer = self.context.RSGetState().ok();
            self.context.RSSetState(&self.rasterizer);
            if half {
                self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: self.width as f32 / 2.0,
                    Height: self.height as f32 / 2.0,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                }]));
            }
            self.context
                .OMSetRenderTargets(Some(&[Some(backdrop.targets[1].clone())]), None);
            self.context
                .PSSetShaderResources(0, Some(&[Some(backdrop.views[0].clone())]));
            self.context.DrawIndexed(blur_h.1, blur_h.0, 0);
            self.context.PSSetShaderResources(0, Some(&[None]));
            self.context
                .OMSetRenderTargets(Some(&[Some(backdrop.targets[0].clone())]), None);
            self.context
                .PSSetShaderResources(0, Some(&[Some(backdrop.views[1].clone())]));
            self.context.DrawIndexed(blur_v.1, blur_v.0, 0);
            self.context.PSSetShaderResources(0, Some(&[None]));
            if half {
                self.set_viewport(self.width, self.height);
            }
            if let Some(rasterizer) = rasterizer {
                self.context.RSSetState(&rasterizer);
            }
            self.context
                .OMSetRenderTargets(Some(&[Some(render_target.clone())]), Some(depth_view));
            self.context
                .PSSetShaderResources(0, Some(&[Some(backdrop.views[0].clone())]));
        }
        true
    }

    /// For a glass with `backdrop-filter` colour functions: uploads them (`glassFilter`) and binds
    /// the shader that runs them. False, binding nothing, for one without (or no such shader).
    fn bind_glass_filter(&self, colors: &crate::paint::BackdropStages, spacing: f32) -> bool {
        let Some(filter) = &self.glass_filter else {
            return false;
        };
        if colors.is_empty() || filter.capacity <= colors.rows.len() {
            return false;
        }
        let mut data = vec![
            colors.pre as f32,
            (colors.rows.len() / 3 - colors.pre) as f32,
            colors.shown,
            spacing,
        ];
        data.extend(colors.rows.iter().flatten());
        if upload_dynamic(&self.context, &filter.buffer, bytemuck::cast_slice(&data)).is_err() {
            return false;
        }
        unsafe {
            self.context
                .PSSetShaderResources(3, Some(&[Some(filter.view.clone())]));
            self.context.PSSetShader(&filter.shader, None);
        }
        true
    }

    fn upload_glass_params(&self, surface: &GlassSurface, available: f32) -> Result<(), String> {
        let (params, mut region) = (surface.params, surface.region);
        // The half-resolution passes draw only the half pixels whose centre lies inside the
        // region: at an odd right or bottom edge the one straddling it keeps what an earlier
        // glass left in the scratch texture, so reads end at the last pair of pixels inside.
        if available > 1.5 {
            region[2] &= !1;
            region[3] &= !1;
        }
        let data = vec![
            params[0],
            params[1],
            params[2],
            params[3],
            self.width as f32,
            self.height as f32,
            available,
            params[4],
            region[0] as f32,
            region[1] as f32,
            region[2] as f32,
            region[3] as f32,
        ];
        upload_dynamic(
            &self.context,
            &self.glass_params,
            bytemuck::cast_slice(&data),
        )?;
        // The shapes relative to the first one's centre, which the quad's uv is measured from.
        let count = surface.shapes.len().min(MAX_GLASS_SHAPES);
        let mut data = vec![0.0_f32; 4 * (1 + 2 * MAX_GLASS_SHAPES)];
        data[0] = count as f32;
        data[1] = surface.blend;
        let origin = surface
            .shapes
            .first()
            .map_or([0.0, 0.0], |shape| [shape[0], shape[1]]);
        for (index, shape) in surface.shapes.iter().take(count).enumerate() {
            let at = 4 + index * 8;
            data[at..at + 8].copy_from_slice(&[
                shape[0] - origin[0],
                shape[1] - origin[1],
                shape[2],
                shape[3],
                shape[4],
                shape[5],
                0.0,
                0.0,
            ]);
        }
        upload_dynamic(
            &self.context,
            &self.glass_shapes,
            bytemuck::cast_slice(&data),
        )
    }

    /// Fuses the glass commands that share a `merge` key and a surface into the first of
    /// them: its shape list grows, its quad and blur passes widen to the union, the others
    /// are dropped. Later members therefore paint where the first one does, under what
    /// was painted between them. Runs once per prepared frame, before the vertex
    /// upload (every draw of the frame, presented or captured, replays the result).
    fn merge_glass(&mut self) {
        let mut index = 0;
        while index < self.commands.len() {
            let key = match &self.commands[index] {
                DrawCommand::Glass { merge, .. } if *merge != 0 => *merge,
                _ => {
                    index += 1;
                    continue;
                }
            };
            let absorbed = Self::glass_to_merge(&self.commands, &self.beyond_requests, index, key);
            if absorbed.is_empty() {
                index += 1;
                continue;
            }
            let (width, height) = (self.width, self.height);
            let DrawCommand::Glass {
                blur_h,
                blur_v,
                quad,
                region,
                blend,
                shapes,
                ..
            } = &mut self.commands[index]
            else {
                unreachable!()
            };
            for (_, shape, more) in &absorbed {
                shapes.push(*shape);
                region[0] = region[0].min(more[0]);
                region[1] = region[1].min(more[1]);
                region[2] = region[2].max(more[2]);
                region[3] = region[3].max(more[3]);
            }
            let origin = shapes[0];
            let reach = *blend + 1.0;
            let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
            for shape in shapes.iter() {
                bounds[0] = bounds[0].min(shape[0] - shape[2] - reach);
                bounds[1] = bounds[1].min(shape[1] - shape[3] - reach);
                bounds[2] = bounds[2].max(shape[0] + shape[2] + reach);
                bounds[3] = bounds[3].max(shape[1] + shape[3] + reach);
            }
            let area = [
                region[0] as f32,
                region[1] as f32,
                region[2] as f32,
                region[3] as f32,
            ];
            let passes = [
                (blur_h.0, area, false),
                (blur_v.0, area, false),
                (quad.0, bounds, true),
            ];
            for (first, b, own_uv) in passes {
                let base = self.indices[first as usize] as usize;
                Self::place_quad(
                    &mut self.vertices[base..base + 4],
                    b,
                    (width, height),
                    own_uv.then_some([origin[0], origin[1]]),
                );
            }
            for (later, _, _) in absorbed.iter().rev() {
                Self::remove_command(
                    &mut self.commands,
                    &mut self.known,
                    &mut self.beyond_requests,
                    &mut self.spans,
                    *later,
                );
            }
            index += 1;
        }
    }

    /// Moves a quad (four vertices from its top left, clockwise) onto device rect `b` in a
    /// frame of `width` × `height`: where it is drawn and where its clip and mask are read
    /// (`dev`), and with `origin` its uv, relative to that point.
    fn place_quad(
        vertices: &mut [Vertex],
        b: [f32; 4],
        (width, height): (u32, u32),
        origin: Option<[f32; 2]>,
    ) {
        let corners = [[b[0], b[1]], [b[2], b[1]], [b[2], b[3]], [b[0], b[3]]];
        for (vertex, [x, y]) in vertices.iter_mut().zip(corners) {
            vertex.pos = [
                x * 2.0 / width.max(1) as f32 - 1.0,
                1.0 - y * 2.0 / height.max(1) as f32,
            ];
            vertex.dev = [x, y];
            if let Some(origin) = origin {
                vertex.uv = [x - origin[0], y - origin[1]];
            }
        }
    }

    /// The later glass commands `merge_glass` fuses into glass command `first`, with their
    /// first shape and blur region: those with its `merge` key drawn to its surface (the
    /// window or one popup), as many as one surface holds shapes.
    fn glass_to_merge(
        commands: &[DrawCommand],
        beyond: &[BeyondRequest],
        first: usize,
        key: u64,
    ) -> Vec<(usize, [f32; 6], [u32; 4])> {
        let surface = |at: usize| {
            beyond
                .iter()
                .position(|request| request.commands.contains(&at))
        };
        let own = surface(first);
        let mut absorbed = Vec::new();
        for (later, command) in commands.iter().enumerate().skip(first + 1) {
            if let DrawCommand::Glass {
                merge,
                shapes,
                region,
                ..
            } = command
                && *merge == key
                && surface(later) == own
                && absorbed.len() + 1 < MAX_GLASS_SHAPES
            {
                absorbed.push((later, shapes[0], *region));
            }
        }
        absorbed
    }

    /// Removes the frame's command `at` (`merge_glass` fuses glass): what the frame recorded of
    /// its commands by index (reused spans' hashes and bounds, overlays past the window and
    /// spans) keeps naming the same ones.
    fn remove_command(
        commands: &mut Vec<DrawCommand>,
        known: &mut Vec<Option<(u64, [f32; 4])>>,
        beyond: &mut [BeyondRequest],
        spans: &mut HashMap<u64, RecordedSpan>,
        at: usize,
    ) {
        commands.remove(at);
        if at < known.len() {
            known.remove(at);
        }
        let shift = |index: &mut usize| {
            if *index > at {
                *index -= 1;
            }
        };
        for range in beyond.iter_mut().map(|request| &mut request.commands) {
            shift(&mut range.start);
            shift(&mut range.end);
        }
        for span in spans.values_mut() {
            shift(&mut span.commands.0);
            shift(&mut span.commands.1);
        }
    }

    pub(crate) fn capture(&mut self, background: Color, path: &str) -> Result<(), D3d11Error> {
        if !self.prepared {
            return Err(D3d11Error::Request(
                "D3D11 frame was not prepared before capture".into(),
            ));
        }
        // Flip-model swap chain buffers are not retained frames: draw this one first.
        // Videos in layers are drawn into the capture (a capture has no layers), and overlays
        // shown past the window as far as the window reaches.
        // An unchanged frame skips the back buffer: forget the tiles so all of it is drawn.
        self.tile_hashes.clear();
        self.drawn = None;
        let punched = std::mem::take(&mut self.punched);
        let detached = std::mem::take(&mut self.detached);
        let drawn = self.draw_frame(background);
        self.punched = punched;
        self.detached = detached;
        if let Err(error) = drawn {
            return Err(self.classify_gpu_error("D3D11 capture draw", error));
        }
        let backbuffer: ID3D11Texture2D = match unsafe { self.swap_chain.GetBuffer(0) } {
            Ok(backbuffer) => backbuffer,
            Err(error) => return Err(self.classify_windows_gpu_error("DXGI GetBuffer", error)),
        };
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { backbuffer.GetDesc(&mut desc) };
        desc.BindFlags = 0;
        desc.MiscFlags = 0;
        desc.Usage = windows::Win32::Graphics::Direct3D11::D3D11_USAGE_STAGING;
        desc.CPUAccessFlags = windows::Win32::Graphics::Direct3D11::D3D11_CPU_ACCESS_READ.0 as u32;
        let mut staging = None;
        if let Err(error) = unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut staging)) }
        {
            return Err(
                self.classify_windows_gpu_error("D3D11 capture staging texture creation", error)
            );
        }
        let staging = staging.ok_or_else(|| {
            D3d11Error::FatalGpu("D3D11 capture staging texture was not created".into())
        })?;
        unsafe { self.context.CopyResource(&staging, &backbuffer) };
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        if let Err(error) = unsafe {
            self.context.Map(
                &staging,
                0,
                windows::Win32::Graphics::Direct3D11::D3D11_MAP_READ,
                0,
                Some(&mut mapped),
            )
        } {
            return Err(self.classify_windows_gpu_error("D3D11 capture Map", error));
        }
        let mut rgba = vec![0_u8; self.width as usize * self.height as usize * 4];
        for y in 0..self.height as usize {
            let src = unsafe {
                std::slice::from_raw_parts(
                    (mapped.pData as *const u8).add(y * mapped.RowPitch as usize),
                    self.width as usize * 4,
                )
            };
            let dst = &mut rgba[y * self.width as usize * 4..(y + 1) * self.width as usize * 4];
            for (source, target) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst.as_chunks_mut::<4>().0)
            {
                target.copy_from_slice(&[source[2], source[1], source[0], source[3]]);
            }
        }
        unsafe { self.context.Unmap(&staging, 0) };
        image::save_buffer(
            path,
            &rgba,
            self.width,
            self.height,
            image::ColorType::Rgba8,
        )
        .map_err(|error| D3d11Error::Request(error.to_string()))
    }

    fn classify_windows_gpu_error(
        &self,
        operation: &str,
        error: windows::core::Error,
    ) -> D3d11Error {
        self.classify_gpu_error(operation, error.to_string())
    }

    fn classify_gpu_error(&self, operation: &str, error: String) -> D3d11Error {
        let message = format!("{operation} failed: {error}");
        match unsafe { self.device.GetDeviceRemovedReason() } {
            Ok(()) => D3d11Error::FatalGpu(message),
            Err(reason) => {
                D3d11Error::RecoverDevice(format!("{message}; device removal reason: {reason}"))
            }
        }
    }

    fn ensure_gpu_buffers(&mut self) -> Result<(), String> {
        if self.vertices.len() > self.vertex_capacity {
            self.uploaded.set(false);
            self.vertex_capacity = self.vertices.len().next_power_of_two().max(4096);
            self.vertex_buffer = create_dynamic_buffer(
                &self.device,
                self.vertex_capacity * size_of::<Vertex>(),
                D3D11_BIND_VERTEX_BUFFER,
            )?;
        }
        if self.states.len() > self.state_capacity {
            self.uploaded.set(false);
            self.state_capacity = self.states.len().next_power_of_two().max(256);
            (self.state_buffer, self.state_view) =
                create_state_buffer(&self.device, self.state_capacity)?;
        }
        if self.indices.len() > self.index_capacity {
            self.uploaded.set(false);
            self.index_capacity = self.indices.len().next_power_of_two().max(8192);
            self.index_buffer = create_dynamic_buffer(
                &self.device,
                self.index_capacity * size_of::<u32>(),
                D3D11_BIND_INDEX_BUFFER,
            )?;
        }
        Ok(())
    }

    /// Puts the prepared frame's states, vertices and indices in their GPU buffers, once.
    fn upload_frame_buffers(&self) -> Result<(), String> {
        if self.uploaded.get() {
            return Ok(());
        }
        upload_dynamic(
            &self.context,
            &self.state_buffer,
            bytemuck::cast_slice(&self.states),
        )?;
        upload_dynamic(
            &self.context,
            &self.vertex_buffer,
            bytemuck::cast_slice(&self.vertices),
        )?;
        upload_dynamic(
            &self.context,
            &self.index_buffer,
            bytemuck::cast_slice(&self.indices),
        )?;
        self.uploaded.set(true);
        Ok(())
    }

    fn append_geometry(
        &mut self,
        points: &[LyonPoint],
        indices: &[u32],
        transform: Affine,
        color: Color,
        mode: f32,
        uv: impl Fn(LyonPoint) -> [f32; 2],
    ) -> (u32, u32) {
        let vertex_base = self.vertices.len() as u32;
        let first = self.indices.len() as u32;
        let rgba = rgba(color);
        let state = if points.is_empty() {
            0
        } else {
            self.vertex_state([0.0; 4], [0.0; 4])
        };
        for source in points {
            let texcoord = uv(*source);
            let p = transform * Point::new(f64::from(source.x), f64::from(source.y));
            self.push_vertex(
                VertexIn {
                    pos: self.ndc(p.x as f32, p.y as f32),
                    uv: texcoord,
                    color: rgba,
                    mode,
                    params: [0.0; 4],
                },
                state,
            );
        }
        self.indices
            .extend(indices.iter().map(|index| vertex_base + *index));
        (first, indices.len() as u32)
    }

    /// One quad over `area` whose pixels evaluate an analytic gaussian-blurred
    /// rounded rectangle (mode 3), or its inverse for inset shadows (mode 4).
    /// `uv` carries each corner's offset from the shadow centre in pixels.
    /// `exclude`: a rounded box (rect relative to that centre, corner radii) the
    /// shadow is cut out of with coverage, instead of a stencil clip per shadow.
    fn append_shadow_quad(
        &mut self,
        area: [[f32; 2]; 2],
        center: [f32; 2],
        color: Color,
        invert: bool,
        params: [f32; 4],
        exclude: Option<([f32; 4], [f32; 4])>,
    ) {
        let first = self.indices.len() as u32;
        let base = self.vertices.len() as u32;
        let rgba = rgba(color);
        let [[x0, y0], [x1, y1]] = area;
        // x0 > x1: nothing cut out.
        let (inner, shape) = exclude.unwrap_or(([1.0, 1.0, -1.0, -1.0], [0.0; 4]));
        let state = self.vertex_state(shape, inner);
        for [x, y] in [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] {
            self.push_vertex(
                VertexIn {
                    pos: self.ndc(x, y),
                    uv: [x - center[0], y - center[1]],
                    color: rgba,
                    mode: if invert { 4.0 } else { 3.0 },
                    params,
                },
                state,
            );
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        self.commands.push(DrawCommand::Draw {
            first,
            count: 6,
            texture: TextureRef::Solid,
        });
    }

    /// One quad whose pixels evaluate a solid rounded rectangle (mode 5): with
    /// square corners each pixel's share of its area, otherwise from its distance
    /// field, full inside, fading over the pixel that straddles the edge. Circles
    /// and pills this way cost four vertices instead of a rasterized outline.
    fn append_round_rect_quad(
        &mut self,
        center: [f32; 2],
        half: [f32; 2],
        radii: [f32; 4],
        color: Color,
    ) {
        self.append_sdf_quad(center, half, radii, [0.0; 4], 5.0, color);
    }

    /// The ring between a rounded box and the same box inset by `widths` (top,
    /// right, bottom, left): a border whose sides differ, from its distance
    /// fields, so the corner arcs stay exact.
    fn append_round_rect_ring(
        &mut self,
        center: [f32; 2],
        half: [f32; 2],
        radii: [f32; 4],
        widths: [f32; 4],
        color: Color,
    ) {
        self.append_sdf_quad(center, half, radii, widths, 9.0, color);
    }

    fn append_sdf_quad(
        &mut self,
        center: [f32; 2],
        half: [f32; 2],
        radii: [f32; 4],
        widths: [f32; 4],
        mode: f32,
        color: Color,
    ) {
        let first = self.indices.len() as u32;
        let base = self.vertices.len() as u32;
        let rgba = rgba(color);
        let (x0, y0, x1, y1) = (
            center[0] - half[0] - 1.0,
            center[1] - half[1] - 1.0,
            center[0] + half[0] + 1.0,
            center[1] + half[1] + 1.0,
        );
        let state = self.vertex_state(radii, widths);
        for [x, y] in [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] {
            self.push_vertex(
                VertexIn {
                    pos: self.ndc(x, y),
                    uv: [x - center[0], y - center[1]],
                    color: rgba,
                    mode,
                    params: [half[0], half[1], radii[0], 0.0],
                },
                state,
            );
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        self.commands.push(DrawCommand::Draw {
            first,
            count: 6,
            texture: TextureRef::Solid,
        });
    }

    /// Liquid glass over a rounded box: `center`/`half`/`radius` in device pixels,
    /// `params` = sigma, saturate, refraction, highlight, magnify (sigma and refraction in
    /// pixels); `spacing` as in `DrawCommand::Glass`; `merge`/`blend` fuse it with the other
    /// boxes of the same key.
    #[allow(clippy::too_many_arguments)]
    fn append_glass(
        &mut self,
        center: [f32; 2],
        half: [f32; 2],
        radius: f32,
        tint: Color,
        opacity: f32,
        params: [f32; 5],
        colors: crate::paint::BackdropStages,
        spacing: f32,
        merge: u64,
        blend: f32,
    ) {
        let size = [self.width.max(1) as f32, self.height.max(1) as f32];
        let [x0, y0, x1, y1] = glass_region(center, half, params, merge, blend, size);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        // Without its filter shader (not made), the glass draws unfiltered.
        if !colors.is_empty() {
            let _ = self.ensure_glass_filter(colors.rows.len() + 1);
        }
        // The blur passes cover the region unclipped: the glass quad applies the clip.
        let clip = std::mem::replace(&mut self.clip, NO_CLIP);
        let mask = std::mem::replace(&mut self.mask, NO_MASK);
        let mut pass = |mode: f32| {
            let first = self.indices.len() as u32;
            let base = self.vertices.len() as u32;
            let state = self.vertex_state([0.0; 4], [0.0; 4]);
            for [x, y] in [[x0, y0], [x1, y0], [x1, y1], [x0, y1]] {
                self.push_vertex(
                    VertexIn {
                        pos: self.ndc(x, y),
                        uv: [0.0, 0.0],
                        color: [1.0; 4],
                        mode,
                        params: [0.0; 4],
                    },
                    state,
                );
            }
            self.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
            (first, 6)
        };
        let blur_h = pass(6.0);
        let blur_v = pass(7.0);
        self.clip = clip;
        self.mask = mask;
        let first = self.indices.len() as u32;
        let base = self.vertices.len() as u32;
        let rgba = rgba(tint);
        let (qx0, qy0, qx1, qy1) = (
            center[0] - half[0] - 1.0,
            center[1] - half[1] - 1.0,
            center[0] + half[0] + 1.0,
            center[1] + half[1] + 1.0,
        );
        let state = self.vertex_state([radius; 4], [0.0; 4]);
        for [x, y] in [[qx0, qy0], [qx1, qy0], [qx1, qy1], [qx0, qy1]] {
            self.push_vertex(
                VertexIn {
                    pos: self.ndc(x, y),
                    uv: [x - center[0], y - center[1]],
                    color: rgba,
                    mode: 8.0,
                    params: [half[0], half[1], radius, opacity],
                },
                state,
            );
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        self.commands.push(DrawCommand::Glass {
            blur_h,
            blur_v,
            quad: (first, 6),
            region: [x0 as u32, y0 as u32, x1 as u32, y1 as u32],
            params,
            colors,
            spacing,
            merge,
            blend,
            shapes: vec![[center[0], center[1], half[0], half[1], radius, opacity]],
        });
    }

    /// Makes `ps_glass_filtered` and a `glassFilter` buffer of at least `float4s` elements.
    fn ensure_glass_filter(&mut self, float4s: usize) -> Result<(), String> {
        if self
            .glass_filter
            .as_ref()
            .is_some_and(|filter| filter.capacity >= float4s)
        {
            return Ok(());
        }
        let shader = match self.glass_filter.take() {
            Some(filter) => filter.shader,
            None => {
                let mut shader = None;
                unsafe {
                    self.device
                        .CreatePixelShader(GLASS_FILTERED_SHADER, None, Some(&mut shader))
                }
                .map_err(win_error)?;
                shader.ok_or("D3D11 glass filter shader was not created")?
            }
        };
        let capacity = float4s.next_power_of_two().max(64);
        let (buffer, view) = create_float4_buffer(&self.device, capacity)?;
        self.glass_filter = Some(GlassFilter {
            shader,
            buffer,
            view,
            capacity,
        });
        Ok(())
    }

    /// Plain triangles with per-vertex colours (three entries per triangle).
    fn append_colored_triangles(
        &mut self,
        points: &[(Point, Color)],
        transform: Affine,
        opacity: f32,
    ) {
        if points.is_empty() {
            return;
        }
        let first = self.indices.len() as u32;
        let base = self.vertices.len() as u32;
        let state = self.vertex_state([0.0; 4], [0.0; 4]);
        for (index, (point, color)) in points.iter().enumerate() {
            let p = transform * *point;
            self.push_vertex(
                VertexIn {
                    pos: self.ndc(p.x as f32, p.y as f32),
                    uv: [0.0, 0.0],
                    color: rgba(color.multiply_alpha(opacity)),
                    mode: 0.0,
                    params: [0.0; 4],
                },
                state,
            );
            self.indices.push(base + index as u32);
        }
        self.commands.push(DrawCommand::Draw {
            first,
            count: points.len() as u32,
            texture: TextureRef::Solid,
        });
    }

    /// The index of the state of a draw under the current clip and mask: `shape` the corner
    /// radii of the rounded-rect modes (5, 9, glass) in device pixels, top-left first; `inner`
    /// the ring's (9) border widths, top, right, bottom, left (the ring is the box minus the
    /// box inset by them).
    fn vertex_state(&mut self, shape: [f32; 4], inner: [f32; 4]) -> u32 {
        self.intern_state(VertexState {
            clip: self.clip.rect,
            clip_radii: self.clip.radii,
            clip_m0: self.clip.m0,
            clip_m1: self.clip.m1,
            shape,
            inner,
            mask: self.mask.axis,
            mask_stops: self.mask.stops,
            mask_mode: [self.mask.mode, 0.0, 0.0, 0.0],
        })
    }

    fn push_vertex(&mut self, vertex: VertexIn, state: u32) {
        self.vertices.push(Vertex {
            pos: vertex.pos,
            uv: vertex.uv,
            color: vertex.color,
            mode: vertex.mode,
            params: vertex.params,
            dev: [
                (vertex.pos[0] + 1.0) * 0.5 * self.width.max(1) as f32,
                (1.0 - vertex.pos[1]) * 0.5 * self.height.max(1) as f32,
            ],
            state,
        });
    }

    /// The index of `state` in this frame's states, added on first use (consecutive draws
    /// nearly always share the last one).
    fn intern_state(&mut self, state: VertexState) -> u32 {
        if let Some((last, index)) = self.last_state
            && last == state
        {
            return index;
        }
        // Boxes and their labels alternate between two states.
        if let Some((before, index)) = self.prev_state
            && before == state
        {
            self.prev_state = self.last_state;
            self.last_state = Some((before, index));
            return index;
        }
        let key = state.key();
        let index = match self.state_index.get(&key) {
            Some(&index) => index,
            None => {
                let index = self.states.len() as u32;
                self.states.push(state);
                self.state_hashes.push(
                    key.iter()
                        .fold(0, |hash, word| mix_hash(hash, u64::from(*word))),
                );
                self.state_index.insert(key, index);
                index
            }
        };
        self.prev_state = self.last_state;
        self.last_state = Some((state, index));
        index
    }

    /// Starts this frame's states with `VertexState::PLAIN` at 0.
    fn reset_states(&mut self) {
        self.states.clear();
        self.state_hashes.clear();
        self.state_index.clear();
        self.last_state = None;
        self.prev_state = None;
        self.intern_state(VertexState::PLAIN);
    }

    fn ndc(&self, x: f32, y: f32) -> [f32; 2] {
        [
            x * 2.0 / self.width.max(1) as f32 - 1.0,
            1.0 - y * 2.0 / self.height.max(1) as f32,
        ]
    }

    fn append_quad_points(
        &mut self,
        points: [[f32; 2]; 4],
        uv: [f32; 4],
        color: Color,
        mode: f32,
        texture: TextureRef,
    ) {
        let first = self.indices.len() as u32;
        let base = self.vertices.len() as u32;
        let rgba = rgba(color);
        let [u0, v0, u1, v1] = uv;
        // The glyphs of a run go to one atlas page: one draw for all of them (a frame of
        // thousands of labels records, bounds and hashes half the commands).
        let merge = self.commands.len() > self.merge_floor
            && matches!(
                (self.commands.last(), &texture),
                (Some(DrawCommand::Draw { first: last_first, count, texture: TextureRef::Glyph(last) }), TextureRef::Glyph(view))
                    | (Some(DrawCommand::Draw { first: last_first, count, texture: TextureRef::ClearType(last) }), TextureRef::ClearType(view))
                    if last_first + count == first && last.id == view.id
            );
        let state = self.vertex_state([0.0; 4], [0.0; 4]);
        for ([x, y], [u, v]) in points
            .into_iter()
            .zip([[u0, v0], [u1, v0], [u1, v1], [u0, v1]])
        {
            self.push_vertex(
                VertexIn {
                    pos: self.ndc(x, y),
                    uv: [u, v],
                    color: rgba,
                    mode,
                    params: [0.0; 4],
                },
                state,
            );
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        if merge && let Some(DrawCommand::Draw { count, .. }) = self.commands.last_mut() {
            *count += 6;
            return;
        }
        self.commands.push(DrawCommand::Draw {
            first,
            count: 6,
            texture,
        });
    }

    fn image_view(&mut self, key: &str, image: &ImageData) -> Option<TextureView> {
        if !self.used_images.contains(key) {
            self.used_images.insert(key.to_string());
        }
        let signature = (
            image.data.id(),
            image.width,
            image.height,
            image.format,
            image.alpha_type,
        );
        let released = image.data.data().is_empty();
        if let Some(cached) = self.images.get_mut(key) {
            if cached.signature == signature {
                return Some(cached.view.clone());
            }
            // The same image after its CPU pixels were released: the texture is the copy.
            if released && cached.signature.1 == image.width && cached.signature.2 == image.height {
                cached.signature = signature;
                return Some(cached.view.clone());
            }
        }
        if released {
            // The texture is gone (device lost): the document decodes it again.
            self.missing_images.push(key.to_string());
            return None;
        }
        let pixels = image_rgba(image)?;
        let cached =
            create_rgba_texture(&self.device, image.width, image.height, &pixels, signature)
                .ok()?;
        let view = cached.view.clone();
        self.images.insert(key.to_string(), cached);
        self.uploaded_images.push(key.to_string());
        Some(view)
    }

    /// The texture showing `image`, picture `generation` of `key`: one per key and size, written
    /// again when a new picture comes (a canvas's bitmap after each change, a video read back).
    fn picture_view(
        &mut self,
        key: &str,
        generation: u64,
        image: &ImageData,
    ) -> Option<TextureView> {
        if !self.used_images.contains(key) {
            self.used_images.insert(key.to_string());
        }
        let size = (image.width, image.height);
        if let Some(picture) = self.pictures.get(key)
            && picture.size == size
            && picture.generation == generation
        {
            return Some(picture.view.clone());
        }
        let pixels = premultiplied_rgba(image)?;
        if let Some(picture) = self.pictures.get_mut(key)
            && picture.size == size
        {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                self.context.Map(
                    &picture.texture,
                    0,
                    D3D11_MAP_WRITE_DISCARD,
                    0,
                    Some(&mut mapped),
                )
            }
            .ok()?;
            let row = image.width as usize * 4;
            for (index, from) in pixels.chunks_exact(row).enumerate() {
                unsafe {
                    ptr::copy_nonoverlapping(
                        from.as_ptr(),
                        (mapped.pData as *mut u8).add(index * mapped.RowPitch as usize),
                        row,
                    )
                };
            }
            unsafe { self.context.Unmap(&picture.texture, 0) };
            picture.generation = generation;
            return Some(picture.view.clone());
        }
        let (texture, view) =
            create_picture_texture(&self.device, image.width, image.height, &pixels).ok()?;
        let view = TextureView::new(view);
        self.pictures.insert(
            key.to_string(),
            Picture {
                texture,
                view: view.clone(),
                size,
                generation,
            },
        );
        Some(view)
    }

    /// The number glyph keys give the variable-font instance at `normalized_coords`.
    fn glyph_coords(&mut self, normalized_coords: &[i16]) -> u32 {
        if normalized_coords.is_empty() {
            return 0;
        }
        if let Some(&id) = self.glyph_coords.get(normalized_coords) {
            return id;
        }
        let id = self.glyph_coords.len() as u32 + 1;
        self.glyph_coords.insert(normalized_coords.to_vec(), id);
        id
    }

    #[allow(clippy::too_many_arguments)]
    fn glyph_entry(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        coords: u32,
        glyph_id: u32,
        subpixel_x: u8,
        subpixel_y: u8,
        scale: f32,
        synthesis: GlyphSynthesis,
    ) -> Option<GlyphEntry> {
        let physical_size = (font_size * scale).max(1.0);
        let key = GlyphKey {
            font_id: font.data.id(),
            font_index: font.index,
            font_size_64: (physical_size * 64.0).round() as u32,
            glyph_id,
            subpixel_x,
            subpixel_y,
            coords,
            skew: synthesis.skew.to_bits(),
            bold: synthesis.bold.to_bits(),
        };
        if let Some(entry) = self.glyphs.get(&key) {
            if let Some(page) = entry.page {
                self.glyph_atlases[page].last_used = self.glyph_frame;
            }
            return Some(entry.clone());
        }
        if let Some(entry) = self.unpaged_glyphs.get(&key, self.glyph_frame) {
            return Some(entry);
        }
        self.glyph_rasterizations += 1;
        let font_ref = FontRef::from_index(font.data.data(), font.index as usize)?;
        let mut scaler = self
            .scale_context
            .builder(font_ref)
            .size(physical_size)
            .hint(true)
            .normalized_coords(normalized_coords)
            .build();
        // Colour layers (COLR) or a colour bitmap (CBDT) first, as emoji fonts draw them.
        let mut render = |offset_x: f32| {
            SwashRender::new(&[
                Source::ColorOutline(0),
                Source::ColorBitmap(StrikeWith::BestFit),
                Source::Outline,
            ])
            .format(SwashFormat::Alpha)
            .offset(SwashVector::new(offset_x, f32::from(subpixel_y) / 4.0))
            .transform(synthesis.transform())
            .render(&mut scaler, glyph_id as GlyphId)
        };
        let pen = f32::from(subpixel_x) / 4.0;
        let mut image = render(pen)?;
        let color = image.content == Content::Color;
        if synthesis.bold > 0.0
            && image.content == Content::Mask
            && let Some(second) = render(pen + synthesis.bold)
        {
            let (a, b) = (image.placement, second.placement);
            let (left, top, width, height, data) = union_masks(
                (a.left, a.top, a.width, a.height, &image.data),
                (b.left, b.top, b.width, b.height, &second.data),
                1,
            );
            image.placement.left = left;
            image.placement.top = top;
            image.placement.width = width;
            image.placement.height = height;
            image.data = data;
        }
        if image.placement.width == 0 || image.placement.height == 0 {
            // Blank glyphs (spaces) are cached too; otherwise every frame
            // rebuilds a scaler and rasterizes them again.
            let entry = GlyphEntry {
                view: None,
                page: None,
                color,
                uv: [0.0; 4],
                left: image.placement.left,
                top: image.placement.top,
                width: 0,
                height: 0,
            };
            self.unpaged_glyphs
                .insert(key, entry.clone(), self.glyph_frame);
            return Some(entry);
        }
        if matches!(image.source, Source::ColorOutline(_)) {
            let resources = self
                .color_glyph_resources
                .get_or_insert_with(vello_cpu::Resources::new);
            match cpu_color_glyph(
                resources,
                font,
                physical_size,
                normalized_coords,
                glyph_id,
                pen,
                synthesis.skew,
            ) {
                Some((left, top, width, height, rgba)) => {
                    image.placement.left = left;
                    image.placement.top = top;
                    image.placement.width = width;
                    image.placement.height = height;
                    image.data = rgba;
                }
                None => unpremultiply(&mut image.data),
            }
        }
        let (width, height) = (image.placement.width, image.placement.height);
        let entry = if let Some((page, ax, ay)) = self.allocate_atlas(
            width,
            height,
            if color { Pages::Color } else { Pages::Coverage },
        ) {
            let atlas = &mut self.glyph_atlases[page];
            atlas.upload(&self.context, ax, ay, width, height, &image.data);
            atlas.last_used = self.glyph_frame;
            let size = atlas.size as f32;
            GlyphEntry {
                view: Some(atlas.view.clone()),
                page: Some(page),
                color,
                uv: [
                    ax as f32 / size,
                    ay as f32 / size,
                    (ax + width) as f32 / size,
                    (ay + height) as f32 / size,
                ],
                left: image.placement.left,
                top: image.placement.top,
                width,
                height,
            }
        } else {
            let entry = GlyphEntry {
                view: Some(
                    create_glyph_texture(&self.device, width, height, color, &image.data).ok()?,
                ),
                page: None,
                color,
                uv: [0.0, 0.0, 1.0, 1.0],
                left: image.placement.left,
                top: image.placement.top,
                width,
                height,
            };
            // Colour glyphs no page takes keep their own textures while drawn: emptying the
            // cache would drop the coverage glyphs and retained spans with them. Coverage
            // overflow starts the cache over next frame.
            if !color {
                self.glyph_atlas_exhausted = true;
            }
            self.unpaged_glyphs
                .insert(key, entry.clone(), self.glyph_frame);
            return Some(entry);
        };
        self.glyphs.insert(key, entry.clone());
        Some(entry)
    }

    /// A glyph's outline in font-size units, y down, for transforms a bitmap
    /// atlas cannot follow (rotation, skew, non-uniform scale).
    fn glyph_outline(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        coords: u32,
        glyph_id: u32,
    ) -> Option<vello::kurbo::BezPath> {
        use swash::zeno::{Command, PathData};
        let key = GlyphKey {
            font_id: font.data.id(),
            font_index: font.index,
            font_size_64: (font_size * 64.0).round() as u32,
            glyph_id,
            subpixel_x: 255,
            subpixel_y: 255,
            coords,
            skew: 0,
            bold: 0,
        };
        if let Some(path) = self.glyph_outlines.get(&key) {
            return Some(path.clone());
        }
        let font_ref = FontRef::from_index(font.data.data(), font.index as usize)?;
        let mut scaler = self
            .scale_context
            .builder(font_ref)
            .size(font_size)
            .normalized_coords(normalized_coords)
            .build();
        let outline = scaler.scale_outline(glyph_id as GlyphId)?;
        let mut path = vello::kurbo::BezPath::new();
        let p = |v: swash::zeno::Vector| (f64::from(v.x), -f64::from(v.y));
        for command in outline.path().commands() {
            match command {
                Command::MoveTo(a) => path.move_to(p(a)),
                Command::LineTo(a) => path.line_to(p(a)),
                Command::QuadTo(a, b) => path.quad_to(p(a), p(b)),
                Command::CurveTo(a, b, c) => path.curve_to(p(a), p(b), p(c)),
                Command::Close => path.close_path(),
            }
        }
        self.glyph_outlines.insert(key, path.clone());
        Some(path)
    }

    /// Room for a glyph or a path's edges (and a texel of gap) on one of `pages` (a path page
    /// whose masks' keys fill it, `PathMasks::page_open`, has none): a new page while the
    /// budget allows, then the page `evict_glyph_page` empties. None: it is larger than a
    /// page, or this frame draws from every page.
    fn allocate_atlas(
        &mut self,
        width: u32,
        height: u32,
        pages: Pages,
    ) -> Option<(usize, u32, u32)> {
        let (width, height) = (width + 1, height + 1);
        let color = pages == Pages::Color;
        let (size, max) = match pages {
            Pages::Coverage => (GLYPH_ATLAS_SIZE, MAX_GLYPH_ATLASES),
            Pages::Color => (COLOR_GLYPH_ATLAS_SIZE, MAX_COLOR_GLYPH_ATLASES),
            Pages::Paths => (GLYPH_ATLAS_SIZE, MAX_PATH_ATLASES),
        };
        if width > size || height > size {
            return None;
        }
        let (atlases, full) = if pages == Pages::Paths {
            (&mut self.path_atlases, &mut self.path_pages_full)
        } else {
            (
                &mut self.glyph_atlases,
                &mut self.glyph_pages_full[usize::from(color)],
            )
        };
        let kind = |atlas: &GlyphAtlas| (atlas.texel_bytes == 4) == color;
        let mut count = 0;
        for (page, atlas) in atlases.iter_mut().enumerate() {
            if !kind(atlas) {
                continue;
            }
            count += 1;
            if pages == Pages::Paths && !self.path_masks.page_open(page) {
                continue;
            }
            if let Some((x, y)) = atlas.allocate(width, height) {
                return Some((page, x, y));
            }
        }
        if count < max {
            let mut atlas = create_glyph_atlas(&self.device, size, color).ok()?;
            let (x, y) = atlas.allocate(width, height)?;
            atlases.push(atlas);
            return Some((atlases.len() - 1, x, y));
        }
        if *full {
            return None;
        }
        let Some(page) = evict_glyph_page(
            &self.context,
            atlases,
            kind,
            &self.commands,
            &mut self.previous,
        ) else {
            *full = true;
            return None;
        };
        if pages == Pages::Paths {
            self.path_masks.evict(page);
        } else {
            self.glyphs.retain(|_, entry| entry.page != Some(page));
        }
        // Tile hashes and popups know glyphs by page and place: those now hold others.
        self.tile_hashes.clear();
        self.texture_epoch += 1;
        let (x, y) = atlases[page].allocate(width, height)?;
        Some((page, x, y))
    }

    /// The coverage of `path` (device pixels) cut to the `size` box from `origin`: kept from
    /// an earlier fill of the same outline, or rasterized as the CPU renderer rasterizes it,
    /// with its edge pixels packed in the rows of four the rasterizer makes
    /// (`pack_edge_runs`) onto a path page, or a texture of their own when larger than one
    /// or no page has room this frame. None: that texture could not be made.
    fn path_mask(
        &mut self,
        fill: Fill,
        path: &BezPath,
        origin: Point,
        size: (u16, u16),
    ) -> Option<Arc<PathMask>> {
        use vello_common::{geometry::RectU16, strip::visit_strip_fill_segments};
        let key = path_mask_key(fill, path, origin, size);
        if let Some(mask) = self.path_masks.get(&key, self.glyph_frame) {
            if let Some(page) = mask.page {
                self.path_atlases[page].last_used = self.glyph_frame;
            }
            return Some(mask);
        }
        let strips = path_strips(fill, path, origin, size);
        let mut solid = vec![];
        // Runs of edge pixels: x, y, columns, and their first alpha (four per column).
        let mut runs: Vec<(u16, u16, u16, usize)> = vec![];
        visit_strip_fill_segments(
            &strips.strips,
            RectU16::new(0, 0, size.0.div_ceil(4), size.1.div_ceil(4)),
            &mut (&mut solid, &mut runs),
            |(_, runs), segment| {
                let (mut x, mut alpha) = (segment.x0(), segment.alpha_idx as usize);
                while x < segment.x1() {
                    let columns = (segment.x1() - x).min(PATH_ROW);
                    runs.push((x, segment.y(), columns, alpha));
                    x += columns;
                    alpha += usize::from(columns) * 4;
                }
            },
            |(solid, _), segment| {
                solid.push([segment.x0(), segment.y(), segment.x1(), segment.y() + 4]);
            },
        );
        if runs.is_empty() {
            return Some(Arc::new(PathMask {
                page: None,
                view: None,
                solid,
                edges: vec![],
            }));
        }
        let columns: Vec<u16> = runs.iter().map(|&(_, _, columns, _)| columns).collect();
        let (paged, places, width, height) = pack_edge_runs(&columns);
        let place = if paged {
            self.allocate_atlas(width, height, Pages::Paths)
        } else {
            None
        };
        let mut texels = vec![0_u8; (width * height) as usize];
        for (&(_, _, columns, alpha), &(px, py)) in runs.iter().zip(&places) {
            for column in 0..usize::from(columns) {
                for row in 0..4 {
                    let texel = (py as usize + row) * width as usize + px as usize + column;
                    texels[texel] = strips.alphas[alpha + column * 4 + row];
                }
            }
        }
        let (page, view, at, texture) = if let Some((page, ax, ay)) = place {
            let atlas = &mut self.path_atlases[page];
            atlas.upload(&self.context, ax, ay, width, height, &texels);
            atlas.last_used = self.glyph_frame;
            let size = atlas.size as f32;
            (Some(page), atlas.view.clone(), (ax, ay), (size, size))
        } else {
            // A texture of its own, as a glyph no page takes gets: a quad per run of equally
            // covered pixels instead took ~600 000 vertices for a frame of 40 moving waves, and
            // the vertex buffers keep the size of the largest frame.
            let view = create_glyph_texture(&self.device, width, height, false, &texels).ok()?;
            (None, view, (0, 0), (width as f32, height as f32))
        };
        let edges = runs
            .iter()
            .zip(&places)
            .map(|(&(x, y, columns, _), &(px, py))| {
                let (u, v) = (at.0 + px, at.1 + py);
                (
                    [x, y, x + columns, y + 4],
                    [
                        u as f32 / texture.0,
                        v as f32 / texture.1,
                        (u + u32::from(columns)) as f32 / texture.0,
                        (v + 4) as f32 / texture.1,
                    ],
                )
            })
            .collect();
        let mask = Arc::new(PathMask {
            page,
            view: Some(view),
            solid,
            edges,
        });
        if let Some(page) = page {
            self.path_masks.insert(page, key, mask.clone());
        } else if !paged {
            // One that fits a page is not kept here: a page takes it when it is drawn again.
            let bytes = texels.len() + size_of_val(&*mask.solid) + size_of_val(&*mask.edges);
            self.path_masks
                .insert_own(key, mask.clone(), bytes, self.glyph_frame);
        }
        Some(mask)
    }
}

impl D3d11PaintTarget<'_> {
    /// Pushes `clip` onto the stencil instead of the shader.
    fn stencil_shader_clip(&mut self, clip: ShaderClip) -> Option<(u32, u32)> {
        let [r0, r1, r2, r3] = clip.radii.map(f64::from);
        let rect = vello::kurbo::Rect::new(
            f64::from(clip.rect[0]),
            f64::from(clip.rect[1]),
            f64::from(clip.rect[2]),
            f64::from(clip.rect[3]),
        );
        let shape = vello::kurbo::RoundedRect::from_rect(rect, (r0, r1, r2, r3));
        let to_device = Affine::new([
            f64::from(clip.m0[0]),
            f64::from(clip.m0[1]),
            f64::from(clip.m0[2]),
            f64::from(clip.m0[3]),
            f64::from(clip.m1[0]),
            f64::from(clip.m1[1]),
        ])
        .inverse();
        let path = lyon_path(shape.to_path(0.1).elements().iter().copied());
        let mut tess = FillTessellator::new();
        let mut geometry: VertexBuffers<LyonPoint, u32> = VertexBuffers::new();
        tess.tessellate_path(
            &path,
            &FillOptions::default(),
            &mut BuffersBuilder::new(&mut geometry, |vertex: FillVertex| vertex.position()),
        )
        .ok()?;
        // The stencil geometry itself must not be cut by the clip it replaces.
        let current = self.graphics.clip;
        self.graphics.clip = NO_CLIP;
        let (first, count) = self.graphics.append_geometry(
            &geometry.vertices,
            &geometry.indices,
            to_device,
            Color::WHITE,
            0.0,
            |_| [0.0, 0.0],
        );
        self.graphics.clip = current;
        if count == 0 {
            return None;
        }
        self.graphics
            .commands
            .push(DrawCommand::PushClip { first, count });
        Some((first, count))
    }

    /// Fills `path`, in device pixels, with the coverage the CPU renderer's rasterizer gives
    /// each pixel (`D3d11Graphics::path_mask`): a quad per run of whole tiles, and one per run
    /// of edge pixels sampling their coverage from a path page (or the mask's own texture).
    fn fill_coverage(&mut self, fill: Fill, path: &BezPath, color: Color) {
        let Some((origin, size)) = path_box(path.bounding_box(), self.graphics.coverage_area())
        else {
            return;
        };
        let Some(mask) = self.graphics.path_mask(fill, path, origin, size) else {
            return;
        };
        let solid: Vec<(Point, Color)> = mask
            .solid
            .iter()
            .flat_map(|&[x0, y0, x1, y1]| {
                let [a, b, c, d] = [
                    Point::new(f64::from(x0), f64::from(y0)),
                    Point::new(f64::from(x1), f64::from(y0)),
                    Point::new(f64::from(x1), f64::from(y1)),
                    Point::new(f64::from(x0), f64::from(y1)),
                ];
                [a, b, c, a, c, d].map(|point| (point, color))
            })
            .collect();
        self.graphics
            .append_colored_triangles(&solid, Affine::translate(origin.to_vec2()), 1.0);
        if let Some(view) = &mask.view {
            let (left, top) = (origin.x as f32, origin.y as f32);
            for &([x0, y0, x1, y1], uv) in &mask.edges {
                let (x0, x1) = (left + f32::from(x0), left + f32::from(x1));
                let (y0, y1) = (top + f32::from(y0), top + f32::from(y1));
                self.graphics.append_quad_points(
                    [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
                    uv,
                    color,
                    2.0,
                    TextureRef::Glyph(view.clone()),
                );
            }
        }
    }
}

/// The intersection of two shader clips when it is still one rounded rectangle:
/// either has square corners and holds the other, or both are square. Scroll
/// areas inside rounded cards, rounded cards inside scroll areas.
/// Stencil clips open in `layers` (see `RecordedSpan::stencil`).
fn stencil_clips(layers: &[D3d11PaintLayer]) -> usize {
    layers
        .iter()
        .filter(|layer| {
            matches!(
                layer,
                D3d11PaintLayer::Clip(Some(_)) | D3d11PaintLayer::AnalyticClip(_, Some(_))
            )
        })
        .count()
}

fn combine_clips(current: ShaderClip, next: ShaderClip) -> Option<ShaderClip> {
    if current == NO_CLIP {
        return Some(next);
    }
    // Rotated clips have no rectangle intersection: the stencil takes the inner one.
    if !current.axis_aligned() || !next.axis_aligned() {
        return None;
    }
    let square = |radii: [f32; 4]| radii.iter().all(|r| *r <= 0.0);
    let contains = |outer: [f32; 4], inner: [f32; 4]| {
        outer[0] <= inner[0] + 0.01
            && outer[1] <= inner[1] + 0.01
            && outer[2] >= inner[2] - 0.01
            && outer[3] >= inner[3] - 0.01
    };
    let (a, ar) = (current.rect, current.radii);
    let (b, br) = (next.rect, next.radii);
    // The same box twice (a card's overflow clip, then its image's own rounded clip):
    // the intersection keeps each corner's larger radius.
    if contains(a, b) && contains(b, a) {
        return Some(ShaderClip::device(
            a,
            [0, 1, 2, 3].map(|corner| ar[corner].max(br[corner])),
        ));
    }
    if contains(a, b) && square(ar) {
        return Some(next);
    }
    if contains(b, a) && square(br) {
        return Some(current);
    }
    if square(ar) && square(br) {
        let rect = [
            a[0].max(b[0]),
            a[1].max(b[1]),
            a[2].min(b[2]),
            a[3].min(b[3]),
        ];
        // An empty intersection still clips everything: a zero-size rectangle.
        let rect = if rect[0] > rect[2] || rect[1] > rect[3] {
            [rect[0], rect[1], rect[0], rect[1]]
        } else {
            rect
        };
        return Some(ShaderClip::device(rect, [0.0; 4]));
    }
    None
}

/// Window-pixel bounds of a draw's triangles where its shader clips let it show: each vertex
/// held inside its own axis-aligned clip, one pixel wider for antialiased edges.
fn shader_clipped_bounds(
    vertices: &[Vertex],
    states: &[VertexState],
    indices: &[u32],
    width: f32,
    height: f32,
) -> [f32; 4] {
    let mut bounds = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    for &index in indices {
        let vertex = &vertices[index as usize];
        let [nx, ny] = vertex.pos;
        let (mut x, mut y) = ((nx + 1.0) * 0.5 * width, (1.0 - ny) * 0.5 * height);
        if let Some(state) = states.get(vertex.state as usize)
            && state.clip[0] <= state.clip[2]
            && state.clip[1] <= state.clip[3]
            && state.clip_m0 == ShaderClip::IDENTITY_M0
            && state.clip_m1 == ShaderClip::IDENTITY_M1
        {
            x = x.clamp(state.clip[0], state.clip[2]);
            y = y.clamp(state.clip[1], state.clip[3]);
        }
        bounds = [
            bounds[0].min(x),
            bounds[1].min(y),
            bounds[2].max(x),
            bounds[3].max(y),
        ];
    }
    [
        bounds[0] - 1.0,
        bounds[1] - 1.0,
        bounds[2] + 1.0,
        bounds[3] + 1.0,
    ]
}

/// A (rounded) rectangle or circle as a shader clip. Translate/scale keeps it
/// in device pixels; a rotation (with uniform scale) maps pixels into its space.
fn analytic_clip<S: Shape>(shape: &S, transform: Affine) -> Option<ShaderClip> {
    let [a, b, c, d, e, f] = transform.as_coeffs();
    let (rect, radii) = if let Some(rounded) = shape.as_rounded_rect() {
        let r = rounded.radii();
        (
            rounded.rect(),
            [r.top_left, r.top_right, r.bottom_right, r.bottom_left],
        )
    } else if let Some(circle) = shape.as_circle() {
        // A circle is a square with fully rounded corners.
        (circle.bounding_box(), [circle.radius; 4])
    } else {
        (shape.as_rect()?, [0.0; 4])
    };
    if b.abs() < 1e-6 && c.abs() < 1e-6 && a > 0.0 && d > 0.0 {
        // Uniform enough for the radii: a circle needs a == d.
        let scale = (a * d).sqrt();
        return Some(ShaderClip::device(
            [
                (rect.x0 * a + e) as f32,
                (rect.y0 * d + f) as f32,
                (rect.x1 * a + e) as f32,
                (rect.y1 * d + f) as f32,
            ],
            radii.map(|radius| (radius * scale) as f32),
        ));
    }
    // Rotation and uniform scale only: the columns are orthogonal, equally long.
    let (sx, sy) = ((a * a + b * b).sqrt(), (c * c + d * d).sqrt());
    if (sx - sy).abs() > 1e-4 * sx.max(1.0) || (a * c + b * d).abs() > 1e-4 * sx * sy || sx <= 0.0 {
        return None;
    }
    let inverse = transform.inverse().as_coeffs();
    Some(ShaderClip {
        rect: [
            rect.x0 as f32,
            rect.y0 as f32,
            rect.x1 as f32,
            rect.y1 as f32,
        ],
        radii: radii.map(|radius| radius as f32),
        m0: [
            inverse[0] as f32,
            inverse[1] as f32,
            inverse[2] as f32,
            inverse[3] as f32,
        ],
        m1: [inverse[4] as f32, inverse[5] as f32, sx as f32, 0.0],
    })
}

fn quantize_glyph_position(value: f32) -> (f32, u8) {
    let quarter = (value * 4.0).round();
    let base = (quarter / 4.0).floor();
    let subpixel = (quarter as i64).rem_euclid(4) as u8;
    (base, subpixel)
}

impl PaintTarget for D3d11PaintTarget<'_> {
    // The window's compositor layers would not show in a popup: what an overlay past the window
    // holds (spinners, videos, surfaces, backdrops) paints in its frame or not at all.
    fn composes_spin(&self) -> bool {
        self.suppressed_clips == 0
            && self.graphics.beyond_open.is_none()
            && self.graphics.spin_layers_enabled()
    }

    fn begin_beyond_root(&mut self, id: &str, region: &[vello::kurbo::Rect]) {
        let graphics = &mut *self.graphics;
        // No glyph quad merges across the edges of a popup's commands.
        graphics.merge_floor = graphics.commands.len();
        graphics.beyond_open = Some((id.to_string(), region.to_vec(), graphics.commands.len()));
    }

    fn end_beyond_root(&mut self) {
        let graphics = &mut *self.graphics;
        graphics.merge_floor = graphics.commands.len();
        if let Some((id, region, start)) = graphics.beyond_open.take() {
            graphics.beyond_requests.push(BeyondRequest {
                id,
                region,
                commands: start..graphics.commands.len(),
            });
        }
    }

    fn spin_layer(&mut self, id: &str, layer: &crate::paint::SpinLayer<'_>) -> bool {
        if !self.composes_spin() {
            return false;
        }
        let stencil = self.layers.iter().any(|layer| {
            matches!(
                layer,
                D3d11PaintLayer::Clip(Some(_)) | D3d11PaintLayer::AnalyticClip(_, Some(_))
            )
        });
        // A `mask-image` fades what it holds: the compositor would show the spinner unmasked.
        if self
            .layers
            .iter()
            .any(|layer| matches!(layer, D3d11PaintLayer::Mask(..)))
        {
            return false;
        }
        // A layer is clipped by at most one axis-aligned rounded rectangle and is opaque to
        // the UI's own fades: anything else paints in the frame.
        let Some(placement) = overlay_placement(
            Affine::translate((layer.origin.x, layer.origin.y)),
            f64::from(layer.image.width),
            f64::from(layer.image.height),
            &self.graphics.clip,
            self.opacity,
            stencil,
        ) else {
            return false;
        };
        self.graphics.spin_requests.push(SpinRequest {
            id: id.to_string(),
            key: layer.key,
            image: layer.image.clone(),
            shown: crate::d3d11_overlay::SpinPlacement {
                placement,
                pivot: [layer.pivot.x as f32, layer.pivot.y as f32],
                period_ms: layer.period_ms,
            },
            angle: layer.angle.to_degrees() as f32,
        });
        true
    }

    fn cache_begin(&mut self, key: u64, reuse: bool) -> bool {
        let graphics = &mut *self.graphics;
        graphics.merge_floor = graphics.commands.len();
        let start = RecordedSpan {
            commands: (graphics.commands.len(), graphics.commands.len()),
            indices: (graphics.indices.len(), graphics.indices.len()),
            vertices: (graphics.vertices.len(), graphics.vertices.len()),
            clip: graphics.clip,
            stencil: stencil_clips(&self.layers),
            beyond: graphics.beyond_open.is_some(),
        };
        if reuse
            && self.suppressed_clips == 0
            && let Some(span) = graphics.previous.spans.get(&key).copied()
            && span.clip == start.clip
            && span.stencil == start.stencil
            && span.beyond == start.beyond
        {
            // The span's vertices carry the clip, mask and opacity they were painted
            // under: the same, as nothing above this subtree changed (the key and the
            // painter's `reuse` say so).
            let vertex_shift = start.vertices.0 as i64 - span.vertices.0 as i64;
            let index_shift = start.indices.0 as i64 - span.indices.0 as i64;
            let previous = std::mem::take(&mut graphics.previous);
            graphics
                .vertices
                .extend_from_slice(&previous.vertices[span.vertices.0..span.vertices.1]);
            // Their states, by what they hold, among this frame's.
            let mut remapped: Option<(u32, u32)> = None;
            for index in start.vertices.0..graphics.vertices.len() {
                let old = graphics.vertices[index].state;
                let new = match remapped {
                    Some((from, to)) if from == old => to,
                    _ => {
                        let to = graphics.intern_state(previous.states[old as usize]);
                        remapped = Some((old, to));
                        to
                    }
                };
                graphics.vertices[index].state = new;
            }
            graphics.indices.extend(
                previous.indices[span.indices.0..span.indices.1]
                    .iter()
                    .map(|index| (i64::from(*index) + vertex_shift) as u32),
            );
            let measured = previous.hashes.len() == previous.commands.len()
                && previous.raw_bounds.len() == previous.commands.len();
            graphics.known.resize(start.commands.0, None);
            graphics
                .known
                .extend((span.commands.0..span.commands.1).map(|index| {
                    measured.then(|| (previous.hashes[index], previous.raw_bounds[index]))
                }));
            graphics.reused_commands += span.commands.1 - span.commands.0;
            let shift = |first: u32| (i64::from(first) + index_shift) as u32;
            graphics.commands.extend(
                previous.commands[span.commands.0..span.commands.1]
                    .iter()
                    .map(|command| match command {
                        DrawCommand::Draw {
                            first,
                            count,
                            texture,
                        } => DrawCommand::Draw {
                            first: shift(*first),
                            count: *count,
                            texture: texture.clone(),
                        },
                        DrawCommand::PushClip { first, count } => DrawCommand::PushClip {
                            first: shift(*first),
                            count: *count,
                        },
                        DrawCommand::PopClip { first, count } => DrawCommand::PopClip {
                            first: shift(*first),
                            count: *count,
                        },
                        // Unmerged glass only (merged glass taints its span): its
                        // passes point into the copied indices.
                        DrawCommand::Glass {
                            blur_h,
                            blur_v,
                            quad,
                            region,
                            params,
                            colors,
                            spacing,
                            merge,
                            blend,
                            shapes,
                        } => DrawCommand::Glass {
                            blur_h: (shift(blur_h.0), blur_h.1),
                            blur_v: (shift(blur_v.0), blur_v.1),
                            quad: (shift(quad.0), quad.1),
                            region: *region,
                            params: *params,
                            colors: colors.clone(),
                            spacing: *spacing,
                            merge: *merge,
                            blend: *blend,
                            shapes: shapes.clone(),
                        },
                    }),
            );
            graphics.spans.insert(
                key,
                RecordedSpan {
                    commands: (start.commands.0, graphics.commands.len()),
                    indices: (start.indices.0, graphics.indices.len()),
                    vertices: (start.vertices.0, graphics.vertices.len()),
                    ..start
                },
            );
            graphics.previous = previous;
            graphics.merge_floor = graphics.commands.len();
            return true;
        }
        let keep = self.suppressed_clips == 0;
        graphics
            .recording
            .push((key, start, self.layers.len(), keep));
        false
    }

    fn cache_end(&mut self) {
        let graphics = &mut *self.graphics;
        graphics.merge_floor = graphics.commands.len();
        let Some((key, start, layers, keep)) = graphics.recording.pop() else {
            return;
        };
        // Only a span whose layers close inside it, with nothing that cannot be reused.
        if keep && self.layers.len() == layers && graphics.tainted <= start.commands.0 {
            graphics.spans.insert(
                key,
                RecordedSpan {
                    commands: (start.commands.0, graphics.commands.len()),
                    indices: (start.indices.0, graphics.indices.len()),
                    vertices: (start.vertices.0, graphics.vertices.len()),
                    ..start
                },
            );
        }
    }

    fn cache_taint(&mut self) {
        self.graphics.tainted = self.graphics.commands.len() + 1;
    }

    fn fill<S: Shape>(&mut self, fill: Fill, transform: Affine, color: Color, shape: &S) {
        if self.suppressed_clips > 0 {
            return;
        }
        if self.graphics.analytic_aa {
            if let Some((center, half, radii)) = sdf_round_rect(shape, transform) {
                self.graphics.append_round_rect_quad(
                    center,
                    half,
                    radii,
                    color.multiply_alpha(self.opacity),
                );
                return;
            }
            if let Some(pieces) = shape
                .as_rect()
                .and_then(|rect| rect_pixel_coverage(rect, transform))
            {
                let color = color.multiply_alpha(self.opacity);
                let triangles: Vec<(Point, Color)> = pieces
                    .into_iter()
                    .flat_map(|(piece, coverage)| {
                        let color = color.multiply_alpha(coverage as f32);
                        let [a, b, c, d] = [
                            Point::new(piece.x0, piece.y0),
                            Point::new(piece.x1, piece.y0),
                            Point::new(piece.x1, piece.y1),
                            Point::new(piece.x0, piece.y1),
                        ];
                        [a, b, c, a, c, d].map(|point| (point, color))
                    })
                    .collect();
                self.graphics
                    .append_colored_triangles(&triangles, Affine::IDENTITY, 1.0);
                return;
            }
            let mut path = shape.to_path(0.1);
            path.apply_affine(transform);
            self.fill_coverage(fill, &path, color.multiply_alpha(self.opacity));
            return;
        }
        let path = lyon_path(shape.to_path(0.1).elements().iter().copied());
        let mut tess = FillTessellator::new();
        let mut geometry: VertexBuffers<LyonPoint, u32> = VertexBuffers::new();
        let options = FillOptions::default().with_fill_rule(match fill {
            Fill::EvenOdd => FillRule::EvenOdd,
            Fill::NonZero => FillRule::NonZero,
        });
        if tess
            .tessellate_path(
                &path,
                &options,
                &mut BuffersBuilder::new(&mut geometry, |vertex: FillVertex| vertex.position()),
            )
            .is_err()
        {
            return;
        }
        let (first, count) = self.graphics.append_geometry(
            &geometry.vertices,
            &geometry.indices,
            transform,
            color.multiply_alpha(self.opacity),
            0.0,
            |_| [0.0, 0.0],
        );
        if count > 0 {
            self.graphics.commands.push(DrawCommand::Draw {
                first,
                count,
                texture: TextureRef::Solid,
            });
        }
    }

    /// Clips to `shape` and paints vertex-coloured bands between stops: the
    /// colour is linear between two stops, so the bands are exact for linear
    /// gradients and exact along each of 96 slices for radial ones.
    fn fill_gradient<S: Shape>(&mut self, transform: Affine, gradient: &PaintGradient, shape: &S) {
        if self.suppressed_clips > 0 || gradient.stops.is_empty() {
            return;
        }
        // The colour reaches a device pixel past the shape, which the clip cuts with coverage:
        // cut at a fractional edge, the half-covered pixel (centre outside) would get none.
        let pad = 1.0 / transform.determinant().abs().sqrt().max(1e-6);
        let bounds = shape.bounding_box().inflate(pad, pad);
        let corners = [
            Point::new(bounds.x0, bounds.y0),
            Point::new(bounds.x1, bounds.y0),
            Point::new(bounds.x1, bounds.y1),
            Point::new(bounds.x0, bounds.y1),
        ];
        let stops: Vec<(f64, Color)> = gradient
            .stops
            .iter()
            .map(|(offset, color)| (f64::from(*offset), *color))
            .collect();
        let first = stops[0].1;
        let last = stops[stops.len() - 1].1;
        // Range of the gradient parameter t the shape covers.
        let (low, high) = match gradient.geometry {
            GradientGeometry::Linear { start, end } => {
                let axis = end - start;
                let length2 = axis.hypot2().max(1e-12);
                let project = |point: &Point| (*point - start).dot(axis) / length2;
                (
                    corners.iter().map(project).fold(f64::INFINITY, f64::min),
                    corners
                        .iter()
                        .map(project)
                        .fold(f64::NEG_INFINITY, f64::max),
                )
            }
            GradientGeometry::Radial {
                center,
                radius_x,
                radius_y,
                start,
                end,
            } => {
                let (rx, ry) = (radius_x.max(1e-6), radius_y.max(1e-6));
                let span = (end - start).max(1e-9);
                let reach = corners
                    .iter()
                    .map(|p| ((p.x - center.x) / rx).hypot((p.y - center.y) / ry))
                    .fold(0.0, f64::max)
                    + 0.01;
                (-start / span, (reach - start) / span)
            }
            // The shape covers every angle: t spans one full turn.
            GradientGeometry::Conic { start, end, .. } => {
                let span = (end - start).max(1e-9);
                (-start / span, (1.0 - start) / span)
            }
        };
        let mut bands: Vec<(f64, Color, f64, Color)> = Vec::new();
        if gradient.repeat {
            let (from, to) = (low.floor() as i64, high.ceil() as i64);
            if (to - from).unsigned_abs() as usize * stops.len() > 20_000 {
                // Finer than a pixel: CSS paints the average colour.
                let mut sum = [0.0_f32; 4];
                for pair in stops.windows(2) {
                    let weight = (pair[1].0 - pair[0].0) as f32;
                    for (channel, total) in sum.iter_mut().enumerate() {
                        *total += weight
                            * (pair[0].1.components[channel] + pair[1].1.components[channel])
                            / 2.0;
                    }
                }
                self.fill(Fill::NonZero, transform, Color::new(sum), shape);
                return;
            }
            for period in from..to {
                let base = period as f64;
                for pair in stops.windows(2) {
                    bands.push((base + pair[0].0, pair[0].1, base + pair[1].0, pair[1].1));
                }
            }
        } else {
            let mut list = vec![(low.min(0.0), first)];
            list.extend(stops.iter().copied());
            list.push((high.max(1.0), last));
            for pair in list.windows(2) {
                bands.push((pair[0].0, pair[0].1, pair[1].0, pair[1].1));
            }
        }
        let mix = |a: Color, b: Color, amount: f64| {
            let amount = amount.clamp(0.0, 1.0) as f32;
            let mut out = [0.0_f32; 4];
            for (channel, value) in out.iter_mut().enumerate() {
                *value = a.components[channel]
                    + (b.components[channel] - a.components[channel]) * amount;
            }
            Color::new(out)
        };
        let mut wedges: Vec<(Point, Color)> = Vec::new();
        let mut linear: Vec<(Point, Color)> = Vec::new();
        let mut triangles: Vec<(Point, Color)> = Vec::new();
        let mut quad = |a: Point, b: Point, c: Point, d: Point, from: Color, to: Color| {
            triangles.extend([(a, from), (b, from), (c, to), (a, from), (c, to), (d, to)]);
        };
        for (t0, c0, t1, c1) in bands {
            if t1 <= t0 || t1 < low || t0 > high {
                continue;
            }
            match gradient.geometry {
                GradientGeometry::Linear { start, end } => {
                    let axis = end - start;
                    let along = axis / axis.hypot().max(1e-12);
                    let across = vello::kurbo::Vec2::new(-along.y, along.x)
                        * (bounds.width().hypot(bounds.height()) + axis.hypot());
                    let p0 = start + axis * t0;
                    let p1 = start + axis * t1;
                    // Cut the band to the shape's box: colour is linear in t, so
                    // the clipped corners keep exact colours, and the stencil
                    // and every MSAA tile see a few pixels, not a 7x larger quad.
                    let band = clip_polygon_to_rect(
                        &[p0 - across, p0 + across, p1 + across, p1 - across],
                        bounds,
                    );
                    let length2 = axis.hypot2().max(1e-12);
                    let colour = |point: Point| {
                        let t = (point - start).dot(axis) / length2;
                        mix(c0, c1, (t - t0) / (t1 - t0).max(1e-12))
                    };
                    for k in 1..band.len().saturating_sub(1) {
                        linear.extend([
                            (band[0], colour(band[0])),
                            (band[k], colour(band[k])),
                            (band[k + 1], colour(band[k + 1])),
                        ]);
                    }
                }
                GradientGeometry::Radial {
                    center,
                    radius_x,
                    radius_y,
                    start,
                    end,
                } => {
                    let radius = |t: f64| start + (end - start) * t;
                    let (mut r0, r1) = (radius(t0), radius(t1));
                    if r1 <= 0.0 {
                        continue;
                    }
                    let mut c0 = c0;
                    if r0 < 0.0 {
                        c0 = mix(c0, c1, -r0 / (r1 - r0));
                        r0 = 0.0;
                    }
                    const SLICES: usize = 96;
                    let at = |r: f64, k: usize| {
                        let angle = std::f64::consts::TAU * k as f64 / SLICES as f64;
                        Point::new(
                            center.x + radius_x * r * angle.cos(),
                            center.y + radius_y * r * angle.sin(),
                        )
                    };
                    for k in 0..SLICES {
                        quad(at(r0, k), at(r0, k + 1), at(r1, k + 1), at(r1, k), c0, c1);
                    }
                }
                // Colour varies with the angle only: wedges of at most 1° from
                // the centre, split at every stop so hard stops stay exact.
                GradientGeometry::Conic {
                    center,
                    from,
                    start,
                    end,
                } => {
                    let (a, b) = (t0.max(low), t1.min(high));
                    if b <= a {
                        continue;
                    }
                    let ca = mix(c0, c1, (a - t0) / (t1 - t0));
                    let cb = mix(c0, c1, (b - t0) / (t1 - t0));
                    let turn = |t: f64| from + (start + (end - start) * t) * std::f64::consts::TAU;
                    let (angle0, angle1) = (turn(a), turn(b));
                    let reach = corners
                        .iter()
                        .map(|p| (p.x - center.x).hypot(p.y - center.y))
                        .fold(0.0, f64::max)
                        + 1.0;
                    let point = |angle: f64| {
                        Point::new(
                            center.x + reach * angle.sin(),
                            center.y - reach * angle.cos(),
                        )
                    };
                    let count = ((angle1 - angle0) / 1f64.to_radians()).ceil().max(1.0) as usize;
                    for k in 0..count {
                        let (f0, f1) = (k as f64 / count as f64, (k + 1) as f64 / count as f64);
                        let (w0, w1) = (mix(ca, cb, f0), mix(ca, cb, f1));
                        wedges.extend([
                            (center, mix(w0, w1, 0.5)),
                            (point(angle0 + (angle1 - angle0) * f0), w0),
                            (point(angle0 + (angle1 - angle0) * f1), w1),
                        ]);
                    }
                }
            }
        }
        triangles.append(&mut wedges);
        triangles.append(&mut linear);
        self.push_clip(Fill::NonZero, transform, shape);
        // A shape the clip could not take (one with no area) shows none of the bands.
        if self.suppressed_clips == 0 {
            let opacity = self.opacity;
            self.graphics
                .append_colored_triangles(&triangles, transform, opacity);
        }
        self.pop_layer();
    }

    fn fill_ring(
        &mut self,
        transform: Affine,
        outer: &RoundedRect,
        widths: [f64; 4],
        color: Color,
    ) {
        if self.suppressed_clips > 0 {
            return;
        }
        if self.graphics.analytic_aa
            && let Some(scale) = uniform_scale(transform)
            && let Some((center, half, radii)) = sdf_round_rect(outer, transform)
        {
            self.graphics.append_round_rect_ring(
                center,
                half,
                radii,
                widths.map(|width| (width.max(0.0) * scale) as f32),
                color.multiply_alpha(self.opacity),
            );
            return;
        }
        crate::paint::fill_ring_path(self, transform, outer, widths, color);
    }

    fn stroke<S: Shape>(&mut self, stroke: &Stroke, transform: Affine, color: Color, shape: &S) {
        if self.suppressed_clips > 0 {
            return;
        }
        if self.graphics.analytic_aa {
            // A circle's outline: one ring quad.
            if stroke.dash_pattern.is_empty()
                && let Some(circle) = shape.as_circle()
                && stroke.width > 0.0
                && stroke.width < circle.radius * 2.0
                && let Some(scale) = uniform_scale(transform)
                && let Some((center, half, radii)) = sdf_round_rect(
                    &vello::kurbo::Circle::new(circle.center, circle.radius + stroke.width / 2.0),
                    transform,
                )
            {
                let width = (stroke.width * scale) as f32;
                self.graphics.append_round_rect_ring(
                    center,
                    half,
                    radii,
                    [width; 4],
                    color.multiply_alpha(self.opacity),
                );
                return;
            }
            if let Some((center, half, radii, width)) = outline_ring(stroke, shape, transform) {
                self.graphics.append_round_rect_ring(
                    center,
                    half,
                    radii,
                    [width; 4],
                    color.multiply_alpha(self.opacity),
                );
                return;
            }
            // Round dots (zero-length round-capped segments, as a dot-matrix
            // chart draws hundreds of): each one a circle quad.
            if stroke.dash_pattern.is_empty()
                && stroke.start_cap == vello::kurbo::Cap::Round
                && stroke.end_cap == vello::kurbo::Cap::Round
                && let Some(scale) = uniform_scale(transform)
                && let Some(dots) = dot_centers(shape, stroke.width)
            {
                let radius = (stroke.width * scale / 2.0) as f32;
                let color = color.multiply_alpha(self.opacity);
                for dot in dots {
                    let p = transform * dot;
                    self.graphics.append_round_rect_quad(
                        [p.x as f32, p.y as f32],
                        [radius, radius],
                        [radius; 4],
                        color,
                    );
                }
                return;
            }
            // The outline the CPU renderer fills for the stroke, expanded as vello_common
            // expands it (its tolerance, `flatten::TOL`, over the transform's scale), by area.
            let [a, _, _, d, ..] = transform.as_coeffs();
            let tolerance = 0.25 / a.abs().max(d.abs()).max(1.0);
            let mut outline = vello::kurbo::stroke(
                shape.path_elements(0.1),
                stroke,
                &vello::kurbo::StrokeOpts::default(),
                tolerance,
            );
            outline.apply_affine(transform);
            self.fill_coverage(Fill::NonZero, &outline, color.multiply_alpha(self.opacity));
            return;
        }
        let source: BezPath = if stroke.dash_pattern.is_empty() {
            shape.to_path(0.1)
        } else {
            dash(
                shape.path_elements(0.1),
                stroke.dash_offset,
                &stroke.dash_pattern,
            )
            .collect()
        };
        let path = lyon_path(source.elements().iter().copied());
        let mut tess = StrokeTessellator::new();
        let mut geometry: VertexBuffers<LyonPoint, u32> = VertexBuffers::new();
        let options = StrokeOptions::default()
            .with_line_width(stroke.width as f32)
            .with_start_cap(lyon_cap(stroke.start_cap))
            .with_end_cap(lyon_cap(stroke.end_cap))
            .with_line_join(lyon_join(stroke.join));
        if tess
            .tessellate_path(
                &path,
                &options,
                &mut BuffersBuilder::new(&mut geometry, |vertex: StrokeVertex| vertex.position()),
            )
            .is_err()
        {
            return;
        }
        let (first, count) = self.graphics.append_geometry(
            &geometry.vertices,
            &geometry.indices,
            transform,
            color.multiply_alpha(self.opacity),
            0.0,
            |_| [0.0, 0.0],
        );
        if count > 0 {
            self.graphics.commands.push(DrawCommand::Draw {
                first,
                count,
                texture: TextureRef::Solid,
            });
        }
    }

    fn box_shadow(
        &mut self,
        transform: Affine,
        area: vello::kurbo::Rect,
        rect: vello::kurbo::Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
        invert: bool,
    ) {
        if self.suppressed_clips > 0 {
            return;
        }
        // Node transforms are translate/scale only, so the axes stay aligned.
        let coeffs = transform.as_coeffs();
        let (scale_x, scale_y) = (coeffs[0].abs(), coeffs[3].abs());
        let scale = (scale_x * scale_y).sqrt();
        let corner = |point: Point| {
            let point = transform * point;
            [point.x as f32, point.y as f32]
        };
        let half = [
            (rect.width() * scale_x / 2.0) as f32,
            (rect.height() * scale_y / 2.0) as f32,
        ];
        self.graphics.append_shadow_quad(
            [
                corner(Point::new(area.x0, area.y0)),
                corner(Point::new(area.x1, area.y1)),
            ],
            corner(rect.center()),
            color.multiply_alpha(self.opacity),
            invert,
            [
                half[0],
                half[1],
                ((radius * scale) as f32).min(half[0].min(half[1])).max(0.0),
                ((std_dev * scale) as f32).max(SHARP_SHADOW_SIGMA),
            ],
            None,
        );
    }

    /// The hole's edge from the shadow shader at the least sigma, antialiased like a
    /// fill's: the feathered even-odd ring left a hard step along the hole's corners.
    fn sharp_inset_shadow(
        &mut self,
        transform: Affine,
        area: vello::kurbo::Rect,
        hole: vello::kurbo::Rect,
        color: Color,
        radius: f64,
    ) {
        self.box_shadow(transform, area, hole, color, radius, 0.0, true);
    }

    fn outer_box_shadow(
        &mut self,
        transform: Affine,
        area: vello::kurbo::Rect,
        rect: vello::kurbo::Rect,
        color: Color,
        radius: f64,
        std_dev: f64,
        shape: &RoundedRect,
    ) {
        let [a, b, c, d, ..] = transform.as_coeffs();
        // The cut-out is axis-aligned in device pixels: other transforms clip as before.
        if self.suppressed_clips > 0 || b.abs() > 1e-6 || c.abs() > 1e-6 || a <= 0.0 || d <= 0.0 {
            crate::paint::clipped_outer_box_shadow(
                self, transform, area, rect, color, radius, std_dev, shape,
            );
            return;
        }
        let (scale_x, scale_y) = (a, d);
        let scale = (scale_x * scale_y).sqrt();
        let device = |point: Point| transform * point;
        let center = device(rect.center());
        let (top_left, bottom_right) = (
            device(Point::new(shape.rect().x0, shape.rect().y0)),
            device(Point::new(shape.rect().x1, shape.rect().y1)),
        );
        let radii = shape.radii();
        let half = [
            (rect.width() * scale_x / 2.0) as f32,
            (rect.height() * scale_y / 2.0) as f32,
        ];
        self.graphics.append_shadow_quad(
            [
                [
                    device(Point::new(area.x0, area.y0)).x as f32,
                    device(Point::new(area.x0, area.y0)).y as f32,
                ],
                [
                    device(Point::new(area.x1, area.y1)).x as f32,
                    device(Point::new(area.x1, area.y1)).y as f32,
                ],
            ],
            [center.x as f32, center.y as f32],
            color.multiply_alpha(self.opacity),
            false,
            [
                half[0],
                half[1],
                ((radius * scale) as f32).min(half[0].min(half[1])).max(0.0),
                ((std_dev * scale) as f32).max(SHARP_SHADOW_SIGMA),
            ],
            Some((
                [
                    (top_left.x - center.x) as f32,
                    (top_left.y - center.y) as f32,
                    (bottom_right.x - center.x) as f32,
                    (bottom_right.y - center.y) as f32,
                ],
                [
                    radii.top_left,
                    radii.top_right,
                    radii.bottom_right,
                    radii.bottom_left,
                ]
                .map(|radius| (radius * scale) as f32),
            )),
        );
    }

    fn glass(
        &mut self,
        transform: Affine,
        rect: vello::kurbo::Rect,
        radius: f64,
        tint: Color,
        glass: &GlassParams,
    ) {
        // A glass command holds only its quads and parameters (the GPU blurs what lies
        // under it when the frame draws), so a span holding one can be copied like any
        // other. Merged glass cannot: `merge_glass` folds later commands into the first
        // once the frame is recorded, and a copy would bring back the fused result.
        if glass.merge != 0 {
            self.cache_taint();
        }
        if self.suppressed_clips > 0 {
            return;
        }
        let coeffs = transform.as_coeffs();
        let (scale_x, scale_y) = (coeffs[0].abs(), coeffs[3].abs());
        let scale = (scale_x * scale_y).sqrt();
        let center = transform * rect.center();
        let half = [
            (rect.width() * scale_x / 2.0) as f32,
            (rect.height() * scale_y / 2.0) as f32,
        ];
        if half[0] <= 0.0 || half[1] <= 0.0 {
            return;
        }
        // Boxes under different masks do not merge, as on Vello and the CPU
        // (`glass::isolate_masked`): the masks open are told apart by where they began.
        let mut merge = glass.merge;
        if merge != 0 {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::hash::DefaultHasher::new();
            let mut masked = false;
            for layer in &self.layers {
                if let D3d11PaintLayer::Mask(_, start) = layer {
                    start.hash(&mut hasher);
                    masked = true;
                }
            }
            if masked {
                merge.hash(&mut hasher);
                merge = hasher.finish().max(1);
            }
        }
        self.graphics.append_glass(
            [center.x as f32, center.y as f32],
            half,
            ((radius * scale) as f32).min(half[0].min(half[1])).max(0.0),
            tint,
            self.opacity,
            [
                (glass.blur * scale as f32 / 2.0).clamp(0.0, 32.0).max(0.01),
                glass.saturate.clamp(0.0, 4.0),
                (glass.refraction * scale as f32).clamp(0.0, 48.0),
                glass.highlight.clamp(0.0, 1.0),
                glass.magnify.clamp(0.0, 0.3),
            ],
            glass.backdrop.stages(),
            (1.0 / crate::glass::gpu_scale(scale)) as f32,
            merge,
            (glass.blend * scale as f32).clamp(0.0, 256.0),
        );
    }

    fn push_clip<S: Shape>(&mut self, fill: Fill, transform: Affine, shape: &S) {
        if self.suppressed_clips > 0 || self.layers.len() >= u8::MAX as usize {
            self.layers.push(D3d11PaintLayer::Clip(None));
            self.suppressed_clips = self.suppressed_clips.saturating_add(1);
            return;
        }
        // Without MSAA a stencil clip has hard edges. A (rounded) rectangle on
        // axis-aligned transforms is clipped in the pixel shader instead, with
        // coverage, as the innermost clip; others fall back to the stencil.
        if self.graphics.analytic_aa
            && let Some(clip) = analytic_clip(shape, transform)
        {
            let previous = self.graphics.clip;
            if let Some(combined) = combine_clips(previous, clip) {
                self.layers
                    .push(D3d11PaintLayer::AnalyticClip(previous, None));
                self.graphics.clip = combined;
                return;
            }
            // Two clips that are not one rounded rectangle together: the inner
            // (what this content touches) keeps its smooth edge in the shader,
            // the outer moves to the stencil, as MyGo makes outer ones scissors.
            // It moves once, for the rest of its layer: a panel of 600 rounded
            // children costs one stencil draw, not one per child.
            if let Some(layer) = self
                .layers
                .iter()
                .rposition(|layer| matches!(layer, D3d11PaintLayer::AnalyticClip(_, None)))
                && let Some(stencil) = self.stencil_shader_clip(previous)
            {
                if let D3d11PaintLayer::AnalyticClip(_, slot) = &mut self.layers[layer] {
                    *slot = Some(stencil);
                }
                // The stencil is pushed inside the spans recording since that layer opened
                // and popped outside them: they cannot be reused (their copy would push
                // a clip that nothing pops, hiding everything painted after it).
                for (_, _, layers, keep) in &mut self.graphics.recording {
                    if *layers > layer {
                        *keep = false;
                    }
                }
                self.layers
                    .push(D3d11PaintLayer::AnalyticClip(NO_CLIP, None));
                self.graphics.clip = clip;
                return;
            }
        }
        let path = lyon_path(shape.to_path(0.1).elements().iter().copied());
        let mut tess = FillTessellator::new();
        let mut geometry: VertexBuffers<LyonPoint, u32> = VertexBuffers::new();
        let options = FillOptions::default().with_fill_rule(match fill {
            Fill::EvenOdd => FillRule::EvenOdd,
            Fill::NonZero => FillRule::NonZero,
        });
        if tess
            .tessellate_path(
                &path,
                &options,
                &mut BuffersBuilder::new(&mut geometry, |vertex: FillVertex| vertex.position()),
            )
            .is_err()
        {
            self.layers.push(D3d11PaintLayer::Clip(None));
            self.suppressed_clips = self.suppressed_clips.saturating_add(1);
            return;
        }
        let (first, count) = self.graphics.append_geometry(
            &geometry.vertices,
            &geometry.indices,
            transform,
            Color::WHITE,
            0.0,
            |_| [0.0, 0.0],
        );
        if count == 0 {
            self.layers.push(D3d11PaintLayer::Clip(None));
            self.suppressed_clips = self.suppressed_clips.saturating_add(1);
            return;
        }
        self.graphics
            .commands
            .push(DrawCommand::PushClip { first, count });
        self.layers
            .push(D3d11PaintLayer::Clip(Some((first, count))));
    }

    /// Without layers the mask applies per draw: a linear ramp in the pixel shader (the
    /// innermost mask wins), with `rect` as a clip.
    fn push_mask(&mut self, transform: Affine, rect: vello::kurbo::Rect, mask: &PaintGradient) {
        self.push_clip(Fill::NonZero, transform, &rect);
        let previous = self.graphics.mask;
        self.layers.push(D3d11PaintLayer::Mask(
            previous,
            self.graphics.commands.len(),
        ));
        if let Some(mask) = ShaderMask::of(mask, transform) {
            self.graphics.mask = mask;
        }
    }

    fn pop_mask(&mut self, _transform: Affine, _rect: vello::kurbo::Rect, _mask: &PaintGradient) {
        self.pop_layer();
        self.pop_layer();
    }

    fn push_opacity<S: Shape>(&mut self, alpha: f32, _transform: Affine, _shape: &S) {
        let previous = self.opacity;
        self.layers.push(D3d11PaintLayer::Opacity(previous));
        self.opacity = (previous * alpha.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    }

    fn pop_layer(&mut self) {
        let Some(layer) = self.layers.pop() else {
            return;
        };
        match layer {
            D3d11PaintLayer::Clip(Some((first, count))) => {
                self.graphics
                    .commands
                    .push(DrawCommand::PopClip { first, count });
            }
            D3d11PaintLayer::Clip(None) => {
                self.suppressed_clips = self.suppressed_clips.saturating_sub(1);
            }
            D3d11PaintLayer::Opacity(previous) => self.opacity = previous,
            D3d11PaintLayer::Mask(previous, _) => self.graphics.mask = previous,
            D3d11PaintLayer::AnalyticClip(previous, stencil) => {
                if let Some((first, count)) = stencil {
                    self.graphics
                        .commands
                        .push(DrawCommand::PopClip { first, count });
                }
                self.graphics.clip = previous;
            }
        }
    }

    fn draw_image(&mut self, key: &str, image: &ImageData, transform: Affine) {
        self.cache_taint();
        if self.suppressed_clips > 0 {
            return;
        }
        let transform = crate::paint::snap_unit_image(transform);
        let Some(view) = self.graphics.image_view(key, image) else {
            return;
        };
        let width = f64::from(image.width);
        let height = f64::from(image.height);
        // Without MSAA a quad covers only the pixels whose centres it contains,
        // so an image on fractional pixels lost its edge column. Draw it one
        // device pixel larger (the sampler clamps to the edge texels) and clip
        // it to its own rectangle in the shader, which gives the edge pixels
        // their coverage.
        if self.graphics.analytic_aa
            && let Some(edge) =
                analytic_clip(&vello::kurbo::Rect::new(0.0, 0.0, width, height), transform)
            && let Some(combined) = combine_clips(self.graphics.clip, edge)
        {
            let [a, b, c, d, ..] = transform.as_coeffs();
            let (sx, sy) = ((a * a + b * b).sqrt(), (c * c + d * d).sqrt());
            if sx > 0.0 && sy > 0.0 {
                let (ex, ey) = (1.0 / sx, 1.0 / sy);
                let corners = [
                    transform * Point::new(-ex, -ey),
                    transform * Point::new(width + ex, -ey),
                    transform * Point::new(width + ex, height + ey),
                    transform * Point::new(-ex, height + ey),
                ];
                let previous = self.graphics.clip;
                self.graphics.clip = combined;
                self.graphics.append_quad_points(
                    corners.map(|point| [point.x as f32, point.y as f32]),
                    [
                        (-ex / width) as f32,
                        (-ey / height) as f32,
                        (1.0 + ex / width) as f32,
                        (1.0 + ey / height) as f32,
                    ],
                    Color::WHITE.multiply_alpha(self.opacity),
                    1.0,
                    TextureRef::Image(view),
                );
                self.graphics.clip = previous;
                return;
            }
        }
        let corners = [
            transform * Point::new(0.0, 0.0),
            transform * Point::new(width, 0.0),
            transform * Point::new(width, height),
            transform * Point::new(0.0, height),
        ];
        self.graphics.append_quad_points(
            corners.map(|point| [point.x as f32, point.y as f32]),
            [0.0, 0.0, 1.0, 1.0],
            Color::WHITE.multiply_alpha(self.opacity),
            1.0,
            TextureRef::Image(view),
        );
    }

    fn draw_video(&mut self, id: &str, frame: &crate::video::VideoFrame, transform: Affine) {
        self.cache_taint();
        if self.suppressed_clips > 0 {
            return;
        }
        let Some(view) = self.graphics.video_views.get(id).cloned() else {
            // No texture on this device (a canvas's bitmap, a decoder reading back): the picture
            // in memory, through a texture it writes again.
            let Some(pixels) = &frame.pixels else { return };
            let Some(view) =
                self.graphics
                    .picture_view(&format!("video:{id}"), frame.generation, pixels)
            else {
                return;
            };
            let transform = crate::paint::snap_unit_image(frame.pixel_transform(transform));
            let (width, height) = (f64::from(pixels.width), f64::from(pixels.height));
            let corners = [
                transform * Point::new(0.0, 0.0),
                transform * Point::new(width, 0.0),
                transform * Point::new(width, height),
                transform * Point::new(0.0, height),
            ];
            self.graphics.append_quad_points(
                corners.map(|point| [point.x as f32, point.y as f32]),
                [0.0, 0.0, 1.0, 1.0],
                Color::WHITE.multiply_alpha(self.opacity),
                12.0,
                TextureRef::Video(VideoView::Rgba(view), frame.generation, Arc::from(id)),
            );
            return;
        };
        let (width, height) = (f64::from(frame.width), f64::from(frame.height));
        let corners = [
            transform * Point::new(0.0, 0.0),
            transform * Point::new(width, 0.0),
            transform * Point::new(width, height),
            transform * Point::new(0.0, height),
        ];
        // NV12 converts in the pixel shader: BT.709 for HD pictures, BT.601 below.
        let mode = match &view {
            VideoView::Rgba(_) => 1.0,
            VideoView::Nv12 { .. } if frame.height >= 720 => 11.0,
            VideoView::Nv12 { .. } => 10.0,
        };
        let uv = match &view {
            VideoView::Nv12 { uv, .. } => [0.0, 0.0, uv[0], uv[1]],
            VideoView::Rgba(_) => [0.0, 0.0, 1.0, 1.0],
        };
        let stencil = self.layers.iter().any(|layer| {
            matches!(
                layer,
                D3d11PaintLayer::Clip(Some(_)) | D3d11PaintLayer::AnalyticClip(_, Some(_))
            )
        });
        if let VideoView::Nv12 {
            source: Some(_), ..
        } = &view
            && self.graphics.beyond_open.is_none()
            && let Some(placement) = overlay_placement(
                transform,
                width,
                height,
                &self.graphics.clip,
                self.opacity,
                stencil,
            )
        {
            self.graphics.overlay_requests.push(OverlayRequest {
                id: id.to_string(),
                size: (frame.width, frame.height),
                bt709: frame.height >= 720,
                placement,
                view: view.clone(),
            });
        }
        self.graphics.append_quad_points(
            corners.map(|point| [point.x as f32, point.y as f32]),
            uv,
            Color::WHITE.multiply_alpha(self.opacity),
            mode,
            TextureRef::Video(view, frame.generation, Arc::from(id)),
        );
    }

    fn window_backdrop(&mut self, transform: Affine, rect: vello::kurbo::Rect, radius: f64) {
        // Painted every frame (not from a retained span): the boxes are this frame's list.
        self.cache_taint();
        if self.suppressed_clips > 0
            || !self.graphics.transparent
            || self.graphics.beyond_open.is_some()
        {
            return;
        }
        let stencil = self.layers.iter().any(|layer| {
            matches!(
                layer,
                D3d11PaintLayer::Clip(Some(_)) | D3d11PaintLayer::AnalyticClip(_, Some(_))
            )
        });
        // Axis-aligned, under at most a rounded rectangle clip, as composition layers are; the
        // box's opacity goes to its sprite.
        let Some(placement) = overlay_placement(
            transform * Affine::translate((rect.x0, rect.y0)),
            rect.width(),
            rect.height(),
            &self.graphics.clip,
            1.0,
            stencil,
        ) else {
            return;
        };
        let scale = transform.as_coeffs()[0];
        self.graphics.backdrop_requests.push(BackdropBox {
            placement,
            radius: (radius * scale) as f32,
            opacity: self.opacity,
        });
    }

    fn draw_surface(&mut self, id: &str, transform: Affine, size: (f64, f64)) {
        self.cache_taint();
        if self.suppressed_clips > 0
            || !self.graphics.surface_chains.contains_key(id)
            || self.graphics.beyond_open.is_some()
        {
            return;
        }
        let stencil = self.layers.iter().any(|layer| {
            matches!(
                layer,
                D3d11PaintLayer::Clip(Some(_)) | D3d11PaintLayer::AnalyticClip(_, Some(_))
            )
        });
        // A composition layer is axis-aligned and opaque: a rotated, translucent or
        // path-clipped surface shows nothing.
        let Some(placement) = overlay_placement(
            transform,
            size.0,
            size.1,
            &self.graphics.clip,
            self.opacity,
            stencil,
        ) else {
            return;
        };
        self.graphics.surface_requests.push(SurfaceRequest {
            id: id.to_string(),
            placement,
        });
        let corners = [
            transform * Point::new(0.0, 0.0),
            transform * Point::new(size.0, 0.0),
            transform * Point::new(size.0, size.1),
            transform * Point::new(0.0, size.1),
        ];
        self.graphics.append_quad_points(
            corners.map(|point| [point.x as f32, point.y as f32]),
            [0.0, 0.0, 1.0, 1.0],
            Color::WHITE,
            0.0,
            TextureRef::Hole(Arc::from(id)),
        );
    }

    fn draw_glyphs(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        transform: Affine,
        color: Color,
        glyphs: &[PaintGlyph],
    ) {
        self.glyph_run(
            font,
            font_size,
            normalized_coords,
            transform,
            color,
            glyphs,
            0.0,
        );
    }

    /// Each glyph once, its bitmap or outline holding both passes: a translucent run blends once.
    fn draw_bold_glyphs(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        transform: Affine,
        color: Color,
        glyphs: &[PaintGlyph],
        bold: &FauxBold,
    ) {
        self.glyph_run(
            font,
            font_size,
            normalized_coords,
            transform,
            color,
            glyphs,
            bold.offset,
        );
    }
}

impl D3d11PaintTarget<'_> {
    /// A glyph run, emboldened by a second pass `bold` to the right in glyph space (0: none).
    #[allow(clippy::too_many_arguments)]
    fn glyph_run(
        &mut self,
        font: &FontData,
        font_size: f32,
        normalized_coords: &[i16],
        transform: Affine,
        color: Color,
        glyphs: &[PaintGlyph],
        bold: f64,
    ) {
        if self.suppressed_clips > 0 {
            return;
        }
        let coords = self.graphics.glyph_coords(normalized_coords);
        let [a, b, c, d, ..] = transform.as_coeffs();
        // Atlas bitmaps are upright and uniformly scaled, slanted at most (faux italic, a CSS
        // skew); any other transform (a rotated canvas, a squashed axis) fills the glyph
        // outlines instead, both passes of a faux bold as one path.
        if b.abs() > 1e-6 || a <= 0.0 || d <= 0.0 || (a - d).abs() > 1e-3 * a.max(d) {
            for glyph in glyphs {
                if let Some(mut path) = self.graphics.glyph_outline(
                    font,
                    font_size,
                    normalized_coords,
                    coords,
                    glyph.id,
                ) {
                    if bold != 0.0 {
                        let second = Affine::translate((bold, 0.0)) * path.clone();
                        path.extend(second);
                    }
                    let at =
                        transform * Affine::translate((f64::from(glyph.x), f64::from(glyph.y)));
                    self.fill(Fill::NonZero, at, color, &path);
                }
            }
            return;
        }
        let scale = (a.max(d) as f32).max(0.01);
        let skew = c / d;
        let synthesis = GlyphSynthesis {
            skew: if skew.abs() > 1e-6 { skew as f32 } else { 0.0 },
            bold: (bold * a) as f32,
        };
        // DirectWrite gets static faces only; variable-font instances stay with swash. A popup's
        // see-through target has no opaque pixels for ClearType to blend against.
        let cleartype = self.graphics.cleartype.active()
            && normalized_coords.is_empty()
            && self.graphics.beyond_open.is_none();
        for glyph in glyphs {
            let baseline = transform * Point::new(f64::from(glyph.x), f64::from(glyph.y));
            let (base_x, subpixel_x) = quantize_glyph_position(baseline.x as f32);
            // Whole pixels vertically (as the CPU blit): fractional scrolls reuse the glyphs.
            let base_y = (baseline.y as f32).round();
            let subpixel_y = 0u8;
            let cleartype_entry = if cleartype {
                self.graphics.cleartype_entry(
                    font, font_size, glyph.id, subpixel_x, subpixel_y, scale, synthesis,
                )
            } else {
                None
            };
            let subpixel = cleartype_entry.is_some();
            let Some(entry) = cleartype_entry.or_else(|| {
                self.graphics.glyph_entry(
                    font,
                    font_size,
                    normalized_coords,
                    coords,
                    glyph.id,
                    subpixel_x,
                    subpixel_y,
                    scale,
                    synthesis,
                )
            }) else {
                continue;
            };
            if entry.width == 0 || entry.height == 0 {
                continue;
            }
            let Some(view) = entry.view else {
                continue;
            };
            // Swash already rasterized the requested quarter-pixel offset into the
            // coverage mask. Place that bitmap on whole physical pixels so the GPU
            // does not resample the glyph a second time and soften text.
            let x0 = base_x + entry.left as f32;
            let y0 = base_y - entry.top as f32;
            let x1 = x0 + entry.width as f32;
            let y1 = y0 + entry.height as f32;
            // A colour glyph shows its own colours, as the CPU renderer draws it.
            let (paint, mode) = if entry.color {
                (Color::WHITE, 1.0)
            } else {
                (color, 2.0)
            };
            self.graphics.append_quad_points(
                [[x0, y0], [x1, y0], [x1, y1], [x0, y1]],
                entry.uv,
                paint.multiply_alpha(self.opacity),
                mode,
                if subpixel {
                    TextureRef::ClearType(view)
                } else {
                    TextureRef::Glyph(view)
                },
            );
        }
    }
}

fn hwnd(window: &Window) -> Result<HWND, String> {
    let handle = window.window_handle().map_err(|error| error.to_string())?;
    match handle.as_raw() {
        RawWindowHandle::Win32(handle) => Ok(HWND(handle.hwnd.get() as *mut c_void)),
        _ => Err("D3D11 renderer requires a Win32 window".into()),
    }
}

mod cleartype;
mod dwrite_glyphs;
pub(crate) mod popups;
mod prewarm;
mod resources;
mod text_rendering;
use prewarm::{create_device, driver_type};
pub(crate) use prewarm::{prewarm_device, prewarm_pending, when_prewarmed};
#[allow(unused_imports)]
pub(crate) use resources::*;
pub(crate) use text_rendering::set_text_rendering;
fn create_device_now() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    // Video support lets `<video>` decode on this device (no copy to draw it);
    // a driver without video falls back to a device without it.
    create_device_with(D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
        .or_else(|_| create_device_with(D3D11_CREATE_DEVICE_BGRA_SUPPORT))
}
fn create_device_with(
    flags: windows::Win32::Graphics::Direct3D11::D3D11_CREATE_DEVICE_FLAG,
) -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            None,
            driver_type(),
            HMODULE::default(),
            flags,
            Some(&[D3D_FEATURE_LEVEL_11_0]),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
    }
    .map_err(win_error)?;
    Ok((
        device.ok_or("D3D11 device was not created")?,
        context.ok_or("D3D11 immediate context was not created")?,
    ))
}

fn create_render_target(
    device: &ID3D11Device,
    swap_chain: &IDXGISwapChain1,
) -> Result<ID3D11RenderTargetView, String> {
    let backbuffer: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0) }.map_err(win_error)?;
    let mut view = None;
    unsafe { device.CreateRenderTargetView(&backbuffer, None, Some(&mut view)) }
        .map_err(win_error)?;
    view.ok_or_else(|| "D3D11 render-target view was not created".into())
}

/// Requested MSAA sample count, from the app (`msaa`); `TARVE_MSAA` overrides it.
static MSAA: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) fn set_msaa(samples: Option<u32>) {
    MSAA.store(samples.unwrap_or(0), std::sync::atomic::Ordering::Relaxed);
}

/// 0: no MSAA, edges get a coverage fringe. Otherwise 2, 4 or 8.
fn msaa_samples() -> u32 {
    let requested = std::env::var("TARVE_MSAA")
        .ok()
        .and_then(|value| value.trim().parse::<u32>().ok())
        .unwrap_or_else(|| MSAA.load(std::sync::atomic::Ordering::Relaxed));
    match requested {
        0 | 1 => 0,
        2 | 3 => 2,
        4..=7 => 4,
        _ => 8,
    }
}

fn choose_sample_desc(device: &ID3D11Device, requested: u32) -> DXGI_SAMPLE_DESC {
    for count in [8_u32, 4, 2]
        .into_iter()
        .filter(|count| *count <= requested)
    {
        if unsafe { device.CheckMultisampleQualityLevels(DXGI_FORMAT_B8G8R8A8_UNORM, count) }
            .is_ok_and(|levels| levels > 0)
        {
            return DXGI_SAMPLE_DESC {
                Count: count,
                Quality: 0,
            };
        }
    }
    DXGI_SAMPLE_DESC {
        Count: 1,
        Quality: 0,
    }
}

/// `scale.xy, offset.zw` taking window NDC to the NDC of the MSAA tile whose
/// top-left corner is window pixel (x, y).
fn tile_transform(width: u32, height: u32, x: u32, y: u32) -> [f32; 4] {
    let size = MSAA_TILE as f32;
    let (width, height) = (width as f32, height as f32);
    [
        width / size,
        height / size,
        (width - 2.0 * x as f32) / size - 1.0,
        1.0 - (height - 2.0 * y as f32) / size,
    ]
}

/// Word-at-a-time multiplicative hash step (FxHash's constant).
fn mix_hash(hash: u64, word: u64) -> u64 {
    (hash.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95)
}

/// Sutherland–Hodgman: the part of a convex polygon inside `rect`.
fn clip_polygon_to_rect(polygon: &[Point], rect: vello::kurbo::Rect) -> Vec<Point> {
    let mut points = polygon.to_vec();
    type Edge = (fn(Point) -> f64, f64, bool);
    let edges: [Edge; 4] = [
        (|p| p.x, rect.x0, true),
        (|p| p.x, rect.x1, false),
        (|p| p.y, rect.y0, true),
        (|p| p.y, rect.y1, false),
    ];
    for (axis, limit, lower) in edges {
        let inside = |p: Point| {
            if lower {
                axis(p) >= limit
            } else {
                axis(p) <= limit
            }
        };
        let mut next = Vec::with_capacity(points.len() + 2);
        for (index, &current) in points.iter().enumerate() {
            let previous = points[(index + points.len() - 1) % points.len()];
            let (a, b) = (inside(previous), inside(current));
            if a != b {
                let t = (limit - axis(previous)) / (axis(current) - axis(previous));
                next.push(previous.lerp(current, t));
            }
            if b {
                next.push(current);
            }
        }
        points = next;
        if points.is_empty() {
            break;
        }
    }
    points
}

fn create_msaa_tile(
    device: &ID3D11Device,
    sample_desc: DXGI_SAMPLE_DESC,
) -> Result<MsaaTile, String> {
    let texture = |samples: DXGI_SAMPLE_DESC, bind: u32| -> Result<ID3D11Texture2D, String> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: MSAA_TILE,
            Height: MSAA_TILE,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: samples,
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: bind,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut texture = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }.map_err(win_error)?;
        texture.ok_or_else(|| "D3D11 MSAA tile texture was not created".to_string())
    };
    let color = texture(
        sample_desc,
        windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET.0 as u32,
    )?;
    let resolved = texture(
        DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        0,
    )?;
    let mut color_view = None;
    unsafe { device.CreateRenderTargetView(&color, None, Some(&mut color_view)) }
        .map_err(win_error)?;
    let (_, depth_view) = create_depth_target(device, MSAA_TILE, MSAA_TILE, sample_desc)?;
    Ok(MsaaTile {
        color,
        color_view: color_view.ok_or("D3D11 MSAA tile render-target view was not created")?,
        resolved,
        depth_view,
    })
}

fn create_depth_target(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    sample_desc: DXGI_SAMPLE_DESC,
) -> Result<(ID3D11Texture2D, ID3D11DepthStencilView), String> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_D24_UNORM_S8_UINT,
        SampleDesc: sample_desc,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_DEPTH_STENCIL.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }.map_err(win_error)?;
    let texture = texture.ok_or("D3D11 stencil texture was not created")?;
    let mut view = None;
    unsafe { device.CreateDepthStencilView(&texture, None, Some(&mut view)) }.map_err(win_error)?;
    Ok((texture, view.ok_or("D3D11 stencil view was not created")?))
}

fn create_dynamic_buffer(
    device: &ID3D11Device,
    bytes: usize,
    bind: windows::Win32::Graphics::Direct3D11::D3D11_BIND_FLAG,
) -> Result<ID3D11Buffer, String> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: u32::try_from(bytes.max(16)).map_err(|_| "D3D11 buffer is too large")?,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: bind.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) }.map_err(win_error)?;
    buffer.ok_or_else(|| "D3D11 dynamic buffer was not created".into())
}

/// The `states` buffer of the vertex shader: `capacity` `VertexState`s as float4s.
fn create_state_buffer(
    device: &ID3D11Device,
    capacity: usize,
) -> Result<(ID3D11Buffer, ID3D11ShaderResourceView), String> {
    create_float4_buffer(device, capacity * 9)
}

/// A dynamic `Buffer<float4>` of `count` elements and its view.
fn create_float4_buffer(
    device: &ID3D11Device,
    count: usize,
) -> Result<(ID3D11Buffer, ID3D11ShaderResourceView), String> {
    let buffer = create_dynamic_buffer(
        device,
        count * 16,
        windows::Win32::Graphics::Direct3D11::D3D11_BIND_SHADER_RESOURCE,
    )?;
    let desc = windows::Win32::Graphics::Direct3D11::D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
        ViewDimension: windows::Win32::Graphics::Direct3D::D3D11_SRV_DIMENSION_BUFFER,
        Anonymous: windows::Win32::Graphics::Direct3D11::D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Buffer: windows::Win32::Graphics::Direct3D11::D3D11_BUFFER_SRV {
                Anonymous1: windows::Win32::Graphics::Direct3D11::D3D11_BUFFER_SRV_0 {
                    FirstElement: 0,
                },
                Anonymous2: windows::Win32::Graphics::Direct3D11::D3D11_BUFFER_SRV_1 {
                    NumElements: count as u32,
                },
            },
        },
    };
    let mut view = None;
    unsafe { device.CreateShaderResourceView(&buffer, Some(&desc), Some(&mut view)) }
        .map_err(win_error)?;
    Ok((buffer, view.ok_or("D3D11 state view was not created")?))
}

fn upload_dynamic(
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    bytes: &[u8],
) -> Result<(), String> {
    if bytes.is_empty() {
        return Ok(());
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe { context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped)) }
        .map_err(win_error)?;
    unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), mapped.pData as *mut u8, bytes.len()) };
    unsafe { context.Unmap(buffer, 0) };
    Ok(())
}

/// DXBC compiled from `shaders/ui.hlsl` by the ignored test
/// `regenerate_d3d11_shaders`. DXBC is hardware-independent (the driver
/// translates it when the shader is created), so shipping it skips loading
/// `d3dcompiler_47.dll` and ~20 ms of compilation on every start.
const VERTEX_SHADER: &[u8] = include_bytes!("shaders/ui.vs.dxbc");
const PIXEL_SHADER: &[u8] = include_bytes!("shaders/ui.ps.dxbc");
/// `ps_glass_filtered` in `shaders/ui.hlsl`, regenerated with the other shaders.
const GLASS_FILTERED_SHADER: &[u8] = include_bytes!("shaders/glass.ps.dxbc");

#[allow(clippy::manual_c_str_literals)]
fn create_shaders(
    device: &ID3D11Device,
) -> Result<(ID3D11VertexShader, ID3D11PixelShader, ID3D11InputLayout), String> {
    let vs_bytes = VERTEX_SHADER;
    let ps_bytes = PIXEL_SHADER;
    let mut vertex_shader = None;
    unsafe { device.CreateVertexShader(vs_bytes, None, Some(&mut vertex_shader)) }
        .map_err(win_error)?;
    let mut pixel_shader = None;
    unsafe { device.CreatePixelShader(ps_bytes, None, Some(&mut pixel_shader)) }
        .map_err(win_error)?;
    // `Vertex`: position, uv, colour, mode, params, device position and state index.
    let elements = [
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(b"POSITION\0".as_ptr()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 0,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(b"TEXCOORD\0".as_ptr()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 8,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(b"COLOR\0".as_ptr()),
            SemanticIndex: 0,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 16,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(b"TEXCOORD\0".as_ptr()),
            SemanticIndex: 1,
            Format: DXGI_FORMAT_R32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 32,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(b"TEXCOORD\0".as_ptr()),
            SemanticIndex: 2,
            Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 36,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(b"TEXCOORD\0".as_ptr()),
            SemanticIndex: 3,
            Format: DXGI_FORMAT_R32G32_FLOAT,
            InputSlot: 0,
            AlignedByteOffset: 52,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
        D3D11_INPUT_ELEMENT_DESC {
            SemanticName: PCSTR(b"TEXCOORD\0".as_ptr()),
            SemanticIndex: 4,
            Format: DXGI_FORMAT_R32_UINT,
            InputSlot: 0,
            AlignedByteOffset: 60,
            InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
            InstanceDataStepRate: 0,
        },
    ];
    let mut layout = None;
    unsafe { device.CreateInputLayout(&elements, vs_bytes, Some(&mut layout)) }
        .map_err(win_error)?;
    Ok((
        vertex_shader.ok_or("D3D11 vertex shader was not created")?,
        pixel_shader.ok_or("D3D11 pixel shader was not created")?,
        layout.ok_or("D3D11 input layout was not created")?,
    ))
}

#[cfg(test)]
fn compile_shader(
    source: &str,
    entry: &[u8],
    target: &[u8],
) -> Result<windows::Win32::Graphics::Direct3D::ID3DBlob, String> {
    let mut code = None;
    let mut errors = None;
    let result = unsafe {
        windows::Win32::Graphics::Direct3D::Fxc::D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr()),
            PCSTR(target.as_ptr()),
            0,
            0,
            &mut code,
            Some(&mut errors),
        )
    };
    result.map_err(|error| {
        errors.map_or_else(
            || error.to_string(),
            |blob| String::from_utf8_lossy(blob_bytes(&blob)).into_owned(),
        )
    })?;
    code.ok_or_else(|| "D3D shader compiler returned no bytecode".into())
}

#[cfg(test)]
fn blob_bytes(blob: &windows::Win32::Graphics::Direct3D::ID3DBlob) -> &[u8] {
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
    }
}

/// `image` as premultiplied RGBA rows, as the picture shader mode samples them.
fn premultiplied_rgba(image: &ImageData) -> Option<std::borrow::Cow<'_, [u8]>> {
    let source = image.data.data();
    if image.format == ImageFormat::Rgba8
        && image.alpha_type == ImageAlphaType::AlphaPremultiplied
        && source.len() == image.width as usize * image.height as usize * 4
    {
        return Some(std::borrow::Cow::Borrowed(source));
    }
    let mut pixels = image_rgba(image)?;
    vello_common::pixmap::premultiply_rgba8(&mut pixels);
    Some(std::borrow::Cow::Owned(pixels))
}

fn image_rgba(image: &ImageData) -> Option<Vec<u8>> {
    let source = image.data.data();
    if source.len() != image.width as usize * image.height as usize * 4 {
        return None;
    }
    let mut pixels = Vec::with_capacity(source.len());
    for px in source.as_chunks::<4>().0 {
        let (mut r, mut g, mut b, a) = match image.format {
            ImageFormat::Rgba8 => (px[0], px[1], px[2], px[3]),
            ImageFormat::Bgra8 => (px[2], px[1], px[0], px[3]),
            _ => return None,
        };
        if image.alpha_type == ImageAlphaType::AlphaPremultiplied && a > 0 {
            let unpremul = |channel: u8| -> u8 {
                ((u32::from(channel) * 255 + u32::from(a) / 2) / u32::from(a)).min(255) as u8
            };
            r = unpremul(r);
            g = unpremul(g);
            b = unpremul(b);
        }
        pixels.extend_from_slice(&[r, g, b, a]);
    }
    Some(pixels)
}

/// The scale of a transform that only scales evenly and translates.
fn uniform_scale(transform: Affine) -> Option<f64> {
    let [a, b, c, d, ..] = transform.as_coeffs();
    (b == 0.0 && c == 0.0 && a > 0.0 && (a - d).abs() <= a * 1e-6).then_some(a)
}

/// Centre, half size and corner radii (top-left, top-right, bottom-right,
/// bottom-left) in device pixels of a circle or a rounded rectangle, under a
/// transform that keeps it one.
fn sdf_round_rect<S: Shape>(
    shape: &S,
    transform: Affine,
) -> Option<([f32; 2], [f32; 2], [f32; 4])> {
    let scale = uniform_scale(transform)?;
    let (rect, radii) = if let Some(circle) = shape.as_circle() {
        (
            vello::kurbo::Rect::from_center_size(
                circle.center,
                (circle.radius * 2.0, circle.radius * 2.0),
            ),
            [circle.radius; 4],
        )
    } else {
        let rounded = shape.as_rounded_rect()?;
        let radii = rounded.radii();
        (
            rounded.rect(),
            [
                radii.top_left,
                radii.top_right,
                radii.bottom_right,
                radii.bottom_left,
            ],
        )
    };
    let center = transform * rect.center();
    let half = [
        (rect.width() * scale / 2.0) as f32,
        (rect.height() * scale / 2.0) as f32,
    ];
    if !(half[0] > 0.0 && half[1] > 0.0) {
        return None;
    }
    Some((
        [center.x as f32, center.y as f32],
        half,
        radii.map(|radius| ((radius * scale) as f32).clamp(0.0, half[0].min(half[1]))),
    ))
}

/// Where the tree places overlays past the window (`Tree::placement_area`): the monitor's
/// work area joined with the window's client area, in its device pixels.
fn placement_area(client: [f32; 4], work: [f32; 4]) -> [f32; 4] {
    [
        work[0].min(client[0]),
        work[1].min(client[1]),
        work[2].max(client[2]),
        work[3].max(client[3]),
    ]
}

/// The pixel box `D3d11PaintTarget::fill_coverage` rasterizes a path in: its device `bounds`
/// cut to `area` and rounded out to whole pixels, as its first pixel and its size. None:
/// nothing of it is in `area`.
fn path_box(bounds: vello::kurbo::Rect, area: [f32; 4]) -> Option<(Point, (u16, u16))> {
    let [x0, y0, x1, y1] = area.map(f64::from);
    let bounds = bounds.intersect(vello::kurbo::Rect::new(x0, y0, x1, y1));
    if !(bounds.width() > 0.0 && bounds.height() > 0.0) {
        return None;
    }
    let origin = Point::new(bounds.x0.floor(), bounds.y0.floor());
    Some((
        origin,
        (
            (bounds.x1 - origin.x).ceil() as u16,
            (bounds.y1 - origin.y).ceil() as u16,
        ),
    ))
}

/// A rect under a transform that keeps it axis-aligned, as the whole device pixels it touches in
/// at most nine pieces (partial first and last rows and columns, the full ones between), each
/// with the share of its pixels' area the rect covers, as the CPU renderer covers them: what
/// `fill_coverage` gives any other path, in fewer quads.
fn rect_pixel_coverage(
    rect: vello::kurbo::Rect,
    transform: Affine,
) -> Option<Vec<(vello::kurbo::Rect, f64)>> {
    let [_, b, c, ..] = transform.as_coeffs();
    if b != 0.0 || c != 0.0 {
        return None;
    }
    let device = transform.transform_rect_bbox(rect);
    let columns = pixel_spans(device.x0, device.x1);
    let rows = pixel_spans(device.y0, device.y1);
    Some(
        rows.iter()
            .flat_map(|&(y0, y1, down)| {
                columns.iter().map(move |&(x0, x1, across)| {
                    (vello::kurbo::Rect::new(x0, y0, x1, y1), across * down)
                })
            })
            .filter(|&(_, coverage)| coverage > 0.0)
            .collect(),
    )
}

/// `from..to` along one axis as whole-pixel spans and the share of each of their pixels it
/// covers.
fn pixel_spans(from: f64, to: f64) -> Vec<(f64, f64, f64)> {
    let (first, last) = (from.floor(), to.ceil());
    if last - first <= 1.0 {
        return vec![(first, last, to - from)];
    }
    let (inner_from, inner_to) = (from.ceil(), to.floor());
    let mut spans = Vec::with_capacity(3);
    if inner_from > from {
        spans.push((first, inner_from, inner_from - from));
    }
    if inner_to > inner_from {
        spans.push((inner_from, inner_to, 1.0));
    }
    if to > inner_to {
        spans.push((inner_to, last, to - inner_to));
    }
    spans
}

type RingQuad = ([f32; 2], [f32; 2], [f32; 4], f32);

/// A (rounded) box's outline, as a uniform CSS border is, as one ring quad: centre, half
/// size and corner radii of its outer edge and its width, in device pixels. The outer edge is
/// the box grown by half the width, a corner's arc by as much; a sharp corner stays sharp
/// with a miter join. Only where the ring's coverage matches the CPU renderer's: a hairline
/// (under a device pixel, which the filled path paints a pixel wide) or sharp corners. None:
/// the outline is filled as a path.
fn outline_ring<S: Shape>(stroke: &Stroke, shape: &S, transform: Affine) -> Option<RingQuad> {
    if !stroke.dash_pattern.is_empty() || stroke.width <= 0.0 {
        return None;
    }
    let rounded = shape.as_rounded_rect().or_else(|| {
        shape
            .as_rect()
            .map(|rect| RoundedRect::from_rect(rect, 0.0))
    })?;
    if rounded.width() <= 0.0 || rounded.height() <= 0.0 {
        return None;
    }
    let scale = uniform_scale(transform)?;
    let width = stroke.width * scale;
    let grow = stroke.width / 2.0;
    let corner = |radius: f64| {
        if radius > 0.0 {
            Some(radius + grow)
        } else {
            match stroke.join {
                Join::Miter if stroke.miter_limit > std::f64::consts::SQRT_2 => Some(0.0),
                Join::Round => Some(grow),
                Join::Miter | Join::Bevel => None,
            }
        }
    };
    let radii = rounded.radii();
    let grown = [
        corner(radii.top_left)?,
        corner(radii.top_right)?,
        corner(radii.bottom_right)?,
        corner(radii.bottom_left)?,
    ];
    if width >= 1.0 && grown.iter().any(|radius| *radius > 0.0) {
        return None;
    }
    let (center, half, radii) = sdf_round_rect(
        &RoundedRect::from_rect(
            rounded.rect().inflate(grow, grow),
            (grown[0], grown[1], grown[2], grown[3]),
        ),
        transform,
    )?;
    Some((center, half, radii, width as f32))
}

/// The dots of a path made only of zero-length segments (`M x y h.01`, at
/// most a twentieth of the stroke width long): where each round cap pair
/// draws a circle. None for any other path.
fn dot_centers<S: Shape>(shape: &S, width: f64) -> Option<Vec<Point>> {
    let mut dots = vec![];
    let mut start: Option<Point> = None;
    for element in shape.path_elements(0.1) {
        match element {
            PathEl::MoveTo(point) => start = Some(point),
            PathEl::LineTo(point) => {
                let from = start.take()?;
                if from.distance(point) > width * 0.05 {
                    return None;
                }
                dots.push(from.midpoint(point));
            }
            _ => return None,
        }
    }
    (!dots.is_empty()).then_some(dots)
}

fn lyon_path(elements: impl IntoIterator<Item = PathEl>) -> LyonPath {
    let mut builder = LyonPath::builder();
    let mut open = false;
    for element in elements {
        match element {
            PathEl::MoveTo(p) => {
                if open {
                    builder.end(false);
                }
                builder.begin(point(p.x as f32, p.y as f32));
                open = true;
            }
            PathEl::LineTo(p) => {
                builder.line_to(point(p.x as f32, p.y as f32));
            }
            PathEl::QuadTo(p1, p2) => {
                builder.quadratic_bezier_to(
                    point(p1.x as f32, p1.y as f32),
                    point(p2.x as f32, p2.y as f32),
                );
            }
            PathEl::CurveTo(p1, p2, p3) => {
                builder.cubic_bezier_to(
                    point(p1.x as f32, p1.y as f32),
                    point(p2.x as f32, p2.y as f32),
                    point(p3.x as f32, p3.y as f32),
                );
            }
            PathEl::ClosePath => {
                if open {
                    builder.end(true);
                    open = false;
                }
            }
        }
    }
    if open {
        builder.end(false);
    }
    builder.build()
}

fn lyon_cap(cap: Cap) -> LineCap {
    match cap {
        Cap::Butt => LineCap::Butt,
        Cap::Square => LineCap::Square,
        Cap::Round => LineCap::Round,
    }
}

fn lyon_join(join: Join) -> LineJoin {
    match join {
        Join::Bevel => LineJoin::Bevel,
        Join::Miter => LineJoin::Miter,
        Join::Round => LineJoin::Round,
    }
}

/// The least gaussian a shadow is drawn with, in device pixels: a `blur: 0` shadow (a
/// CSS hairline highlight, `inset 0 1px 0`) gets the edge of a one-pixel box filter
/// (σ = 1/√12) instead of a step, so its curved corners are antialiased like a fill's.
const SHARP_SHADOW_SIGMA: f32 = 0.29;

fn rgba(color: Color) -> [f32; 4] {
    let c = color.to_rgba8();
    [
        f32::from(c.r) / 255.0,
        f32::from(c.g) / 255.0,
        f32::from(c.b) / 255.0,
        f32::from(c.a) / 255.0,
    ]
}

/// A colour glyph at `size` device pixels, its pen moved by `offset_x` and slanted by `skew`
/// (`GlyphSynthesis`), as the CPU renderer draws it (swash draws no COLRv1 gradients):
/// straight-alpha RGBA cropped to its ink, with swash's placement (left of the pen, top above
/// the baseline, width, height). None when it is larger than 256 pixels or reaches the
/// canvas edge.
fn cpu_color_glyph(
    resources: &mut vello_cpu::Resources,
    font: &FontData,
    size: f32,
    coords: &[i16],
    glyph: u32,
    offset_x: f32,
    skew: f32,
) -> Option<(i32, i32, u32, u32, Vec<u8>)> {
    let pixels = f64::from(size);
    if !pixels.is_finite() || pixels > 256.0 {
        return None;
    }
    // The canvas the CPU renderer's glyph masks use (cpu_display/glyph_blit.rs).
    let pad = (pixels * 1.5).ceil() + 8.0;
    let (width, height) = (
        ((pixels * 4.0).ceil() + 2.0 * pad) as u16,
        ((pixels * 3.0).ceil() + 2.0 * pad) as u16,
    );
    let baseline = (pixels * 2.0).ceil() + pad;
    let settings = vello_cpu::RenderSettings {
        num_threads: 0,
        ..Default::default()
    };
    let mut context = vello_cpu::RenderContext::new_with(width, height, settings);
    context.set_transform(
        Affine::translate((pad + f64::from(offset_x), baseline))
            * Affine::skew(f64::from(skew), 0.0),
    );
    context.set_paint(Color::BLACK);
    let _ = context
        .glyph_run(resources, font)
        .font_size(size)
        .normalized_coords(coords)
        .fill_glyphs(std::iter::once(vello_cpu::Glyph {
            id: glyph,
            x: 0.0,
            y: 0.0,
        }));
    context.flush();
    let (w, h) = (usize::from(width), usize::from(height));
    let mut pixels = vec![0_u8; w * h * 4];
    let pixmap = vello_cpu::PixmapMut::new(width, height, &mut pixels)?;
    context.render(pixmap, resources);
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (index, pixel) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if pixel[3] != 0 {
            let (x, y) = (index % w, index / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
    }
    if x0 >= x1 || x0 == 0 || y0 == 0 || x1 == w || y1 == h {
        return None;
    }
    let mut rgba = Vec::with_capacity((x1 - x0) * (y1 - y0) * 4);
    for y in y0..y1 {
        rgba.extend_from_slice(&pixels[(y * w + x0) * 4..(y * w + x1) * 4]);
    }
    unpremultiply(&mut rgba);
    Some((
        x0 as i32 - pad as i32,
        baseline as i32 - y0 as i32,
        (x1 - x0) as u32,
        (y1 - y0) as u32,
        rgba,
    ))
}

/// Straight alpha from premultiplied RGBA: swash composes colour glyph layers premultiplied,
/// the blend takes straight alpha.
fn unpremultiply(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        if alpha != 0 && alpha != 255 {
            for channel in &mut pixel[..3] {
                *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
            }
        }
    }
}

fn win_error(error: windows::core::Error) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    #[test]
    fn path_masks_are_known_again_by_their_exact_outline_only() {
        use super::{Fill, Point, path_mask_key};
        let outline = |x: f64, y: f64| {
            let mut path = vello::kurbo::BezPath::new();
            path.move_to((x, y));
            path.line_to((x + 3.75, y + 1.5));
            path.quad_to((x + 2.0, y + 4.0), (x, y + 3.0));
            path.close_path();
            path
        };
        let key = |path: &vello::kurbo::BezPath, origin: (f64, f64), fill: Fill| {
            path_mask_key(fill, path, Point::new(origin.0, origin.1), (8, 8))
        };
        let shape = outline(10.25, 4.5);
        // A whole pixel further from a pixel further: the same coverage, found again.
        assert_eq!(
            key(&shape, (10.0, 4.0), Fill::NonZero),
            key(&outline(11.25, 4.5), (11.0, 4.0), Fill::NonZero)
        );
        // A bit off in one coordinate, another element at the same points, the other fill rule:
        // other coverage.
        let nudged = outline(f64::from_bits(10.25_f64.to_bits() + 1), 4.5);
        assert_ne!(
            key(&shape, (10.0, 4.0), Fill::NonZero),
            key(&nudged, (10.0, 4.0), Fill::NonZero)
        );
        let mut lines = vello::kurbo::BezPath::new();
        lines.move_to((10.25, 4.5));
        lines.line_to((14.0, 6.0));
        lines.line_to((12.25, 8.5));
        lines.line_to((10.25, 7.5));
        lines.close_path();
        assert_ne!(
            key(&shape, (10.0, 4.0), Fill::NonZero),
            key(&lines, (10.0, 4.0), Fill::NonZero)
        );
        assert_ne!(
            key(&shape, (10.0, 4.0), Fill::NonZero),
            key(&shape, (10.0, 4.0), Fill::EvenOdd)
        );
    }

    #[test]
    fn a_path_page_takes_masks_only_while_their_keys_fit_its_share() {
        use super::{PathMask, PathMasks};
        use std::sync::Arc;
        let mask = |page| {
            Arc::new(PathMask {
                page: Some(page),
                view: None,
                solid: vec![],
                edges: vec![],
            })
        };
        // 1 MiB keys: a long chart line stroked anew each frame.
        let key = |n: u64| vec![n; 1 << 17].into_boxed_slice();
        let mut masks = PathMasks::default();
        let mut kept = 0;
        while masks.page_open(0) {
            masks.insert(0, key(kept), mask(0));
            kept += 1;
        }
        assert_eq!(kept as usize, PathMasks::PAGE_KEY_BYTES >> 20);
        masks.insert(1, key(100), mask(1));
        // A key longer than a page's share alone is not kept.
        let long = vec![7_u64; PathMasks::PAGE_KEY_BYTES / 8 + 1].into_boxed_slice();
        masks.insert(1, long.clone(), mask(1));
        assert!(masks.get(&long, 0).is_none() && masks.page_open(1));
        // Emptying the page forgets its masks and opens it again; the other page's stay.
        masks.evict(0);
        assert!(masks.page_open(0) && masks.get(&key(0), 0).is_none());
        assert!(masks.get(&key(100), 0).is_some());
    }

    #[test]
    fn masks_too_large_for_a_page_are_kept_by_outline_while_their_budget_holds_them() {
        use super::{PathMask, PathMasks};
        use std::sync::Arc;
        let mask = || {
            Arc::new(PathMask {
                page: None,
                view: None,
                solid: vec![],
                edges: vec![],
            })
        };
        let key = |n: u64| vec![n; 4].into_boxed_slice();
        // Each holds a quarter of the budget with its 32-byte key.
        let quarter = PathMasks::OWN_BYTES / 4 - 32;
        let mut masks = PathMasks::default();
        for (n, frame) in [(1, 1), (2, 2), (3, 3), (4, 4)] {
            masks.insert_own(key(n), mask(), quarter, frame);
        }
        // Drawn again: the same outline finds its mask, and that counts as drawn now.
        assert!(masks.get(&key(1), 5).is_some());
        assert!(masks.get(&[1, 1, 1, 2], 5).is_none());
        // A fifth makes room by dropping the one drawn longest ago, outline 2.
        masks.insert_own(key(5), mask(), quarter, 6);
        assert!(masks.get(&key(2), 6).is_none());
        for n in [1, 3, 4, 5] {
            assert!(masks.get(&key(n), 6).is_some(), "outline {n}");
        }
        // One larger than the whole budget is not kept, and drops none.
        masks.insert_own(key(6), mask(), PathMasks::OWN_BYTES, 7);
        assert!(masks.get(&key(6), 7).is_none());
        assert!(masks.get(&key(5), 7).is_some());
    }

    #[test]
    fn edges_larger_than_a_path_page_fit_a_texture_of_their_own() {
        use super::{GLYPH_ATLAS_SIZE, PATH_ROW, pack_edge_runs};
        // An icon's edges: a path page.
        let (paged, _, width, height) = pack_edge_runs(&[4_u16; 24]);
        assert!(paged && width < GLYPH_ATLAS_SIZE && height < GLYPH_ATLAS_SIZE);
        // One stroked path with edges in every tile of a 4K window (a full-window hatch).
        let columns: Vec<u16> = (0..2160 / 4)
            .flat_map(|_| std::iter::repeat_n(PATH_ROW, 3840 / usize::from(PATH_ROW)))
            .collect();
        let (paged, places, width, height) = pack_edge_runs(&columns);
        // D3D11's largest texture edge at feature level 11_0.
        assert!(!paged && width <= 16384 && height <= 16384);
        for (index, (&(x, y), &run)) in places.iter().zip(&columns).enumerate() {
            let right = x + u32::from(run);
            assert!(right <= width && y + 4 <= height);
            if let Some(&(next_x, next_y)) = places.get(index + 1) {
                assert!(next_y >= y + 4 || (next_y == y && next_x >= right));
            }
        }
    }

    #[test]
    fn paths_in_an_overlay_past_the_window_keep_what_lies_past_it() {
        use super::{path_box, placement_area};
        use vello::kurbo::{Point, Rect};
        // A 100x100 window on a work area reaching 300 px past it on every side.
        let client = [0.0, 0.0, 100.0, 100.0];
        let area = placement_area(client, [-300.0, -300.0, 400.0, 400.0]);
        // A menu's icon hanging past the window's bottom, one above and left of it.
        let icon = Rect::new(40.0, 90.5, 60.0, 130.25);
        assert_eq!(
            path_box(icon, area),
            Some((Point::new(40.0, 90.0), (20, 41)))
        );
        assert_eq!(
            path_box(Rect::new(-20.5, -10.0, -5.0, 2.0), area),
            Some((Point::new(-21.0, -10.0), (16, 12)))
        );
        // In the window, its part inside; outside both, nothing.
        assert_eq!(
            path_box(icon, client),
            Some((Point::new(40.0, 90.0), (20, 10)))
        );
        assert_eq!(path_box(Rect::new(500.0, 0.0, 510.0, 5.0), area), None);
    }

    #[test]
    fn blank_glyphs_outlive_frames_that_reuse_their_spans() {
        use super::{GlyphKey, UnpagedGlyphs};
        let key = |glyph_id| GlyphKey {
            font_id: 1,
            font_index: 0,
            font_size_64: 896,
            glyph_id,
            subpixel_x: 0,
            subpixel_y: 0,
            coords: 0,
            skew: 0,
            bold: 0,
        };
        let mut glyphs = UnpagedGlyphs::<()>::default();
        glyphs.prune(1);
        glyphs.insert(key(3), (), 1);
        // Frame 2 reuses the span drawing glyph 3: nothing looked up, nothing added.
        glyphs.prune(2);
        glyphs.prune(3);
        assert!(glyphs.get(&key(3), 3).is_some());
        // A key added every frame (an animated scale) goes once a frame passes without it.
        glyphs.insert(key(4), (), 3);
        glyphs.prune(4);
        glyphs.insert(key(5), (), 4);
        glyphs.prune(5);
        assert!(glyphs.get(&key(4), 5).is_none());
        assert!(glyphs.get(&key(5), 5).is_some());
    }

    #[test]
    fn round_dots_and_rounded_rects_take_the_quad_path() {
        use super::{dot_centers, sdf_round_rect, uniform_scale};
        use vello::kurbo::{Affine, BezPath, Circle, Point, Rect, RoundedRect};
        let dots = BezPath::from_svg("M10 20h.01M16.5 20h.01").unwrap();
        let found = dots_of(&dots, 3.0).unwrap();
        assert_eq!(found.len(), 2);
        assert!(
            found[0].distance(Point::new(10.005, 20.0)) < 1e-9
                && found[1].distance(Point::new(16.505, 20.0)) < 1e-9
        );
        let line = BezPath::from_svg("M0 0h4").unwrap();
        assert_eq!(dots_of(&line, 3.0), None, "a real segment is not a dot");
        let curve = BezPath::from_svg("M0 0q1 1 2 0").unwrap();
        assert_eq!(dots_of(&curve, 3.0), None);
        fn dots_of(path: &BezPath, width: f64) -> Option<Vec<Point>> {
            dot_centers(path, width)
        }

        let at = Affine::translate((5.0, 7.0)) * Affine::scale(2.0);
        assert_eq!(uniform_scale(at), Some(2.0));
        assert_eq!(uniform_scale(Affine::scale_non_uniform(2.0, 3.0)), None);
        assert_eq!(uniform_scale(Affine::rotate(0.3)), None);
        assert_eq!(
            sdf_round_rect(&RoundedRect::new(0.0, 0.0, 20.0, 10.0, 4.0), at),
            Some(([25.0, 17.0], [20.0, 10.0], [8.0; 4]))
        );
        assert_eq!(
            sdf_round_rect(&Circle::new((1.0, 1.0), 3.0), Affine::IDENTITY),
            Some(([1.0, 1.0], [3.0, 3.0], [3.0; 4]))
        );
        assert_eq!(
            sdf_round_rect(
                &RoundedRect::new(0.0, 0.0, 20.0, 10.0, (4.0, 0.0, 12.0, 0.0)),
                Affine::IDENTITY
            ),
            Some(([10.0, 5.0], [10.0, 5.0], [4.0, 0.0, 5.0, 0.0])),
            "mixed corner radii take the quad too, each clamped to the half size"
        );
        assert_eq!(
            sdf_round_rect(&Rect::new(0.0, 0.0, 4.0, 4.0), Affine::IDENTITY),
            None
        );
    }

    #[test]
    fn rect_edges_inside_a_device_pixel_cover_it_by_area() {
        use super::rect_pixel_coverage;
        use vello::kurbo::{Affine, Point, Rect};
        // The share of device pixel (x, y) a rect drawn at 1.25 covers, over all its pieces.
        let coverage = |rect: Rect, x: f64, y: f64| {
            rect_pixel_coverage(rect, Affine::scale(1.25))
                .unwrap()
                .iter()
                .filter(|(piece, _)| piece.contains(Point::new(x + 0.5, y + 0.5)))
                .map(|&(_, share)| share)
                .sum::<f64>()
        };
        // Canvas y 38..39 is device 47.5..48.75; x 0..60 is 0..75.
        let row = Rect::new(0.0, 38.0, 60.0, 39.0);
        assert_eq!(coverage(row, 30.0, 47.0), 0.5);
        assert_eq!(coverage(row, 30.0, 48.0), 0.75);
        assert_eq!(coverage(row, 30.0, 49.0), 0.0);
        assert_eq!(coverage(row, 74.0, 48.0), 0.75);
        assert_eq!(coverage(row, 75.0, 48.0), 0.0);
        // Half-canvas-pixel rows, 0.625 device px each: neither swallows the other's share.
        let red = Rect::new(0.0, 0.0, 60.0, 0.5);
        let blue = Rect::new(0.0, 0.5, 60.0, 1.0);
        assert_eq!(coverage(red, 30.0, 0.0), 0.625);
        assert_eq!(coverage(blue, 30.0, 0.0), 0.375);
        assert_eq!(coverage(blue, 30.0, 1.0), 0.25);
        // Inside one pixel on both axes (device 0.25..0.75): a quarter of it.
        assert_eq!(coverage(Rect::new(0.2, 0.2, 0.6, 0.6), 0.0, 0.0), 0.25);
        assert_eq!(rect_pixel_coverage(row, Affine::rotate(0.3)), None);
    }

    #[test]
    fn a_row_its_scroll_area_cuts_off_does_not_reach_past_it() {
        use super::{ShaderClip, Vertex, VertexState, shader_clipped_bounds};
        // A 100x100 window; a list clipped to 0..100 whose last row (y 80..120) is half out.
        let at = |x: f32, y: f32, state: u32| Vertex {
            pos: [x / 50.0 - 1.0, 1.0 - y / 50.0],
            state,
            ..Vertex::default()
        };
        let list = ShaderClip::device([0.0, 0.0, 100.0, 100.0], [0.0; 4]);
        let states = [
            VertexState::PLAIN,
            VertexState {
                clip: list.rect,
                ..VertexState::PLAIN
            },
        ];
        let row = |state| {
            [
                at(10.0, 80.0, state),
                at(90.0, 80.0, state),
                at(10.0, 120.0, state),
                at(90.0, 120.0, state),
            ]
        };
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-3);
        let clipped = shader_clipped_bounds(&row(1), &states, &[0, 1, 2, 1, 3, 2], 100.0, 100.0);
        assert!(
            near(clipped, [9.0, 79.0, 91.0, 101.0]),
            "only what shows, one antialiasing pixel wide: {clipped:?}"
        );
        let unclipped = shader_clipped_bounds(&row(0), &states, &[0, 1, 2, 1, 3, 2], 100.0, 100.0);
        assert!(near(unclipped, [9.0, 79.0, 91.0, 121.0]), "{unclipped:?}");
    }

    #[test]
    fn shader_clips_combine_when_still_one_rounded_rectangle() {
        use super::{NO_CLIP, ShaderClip, analytic_clip, combine_clips};
        let scroll = ShaderClip::device([0.0, 0.0, 100.0, 100.0], [0.0; 4]);
        let card = ShaderClip::device([10.0, 10.0, 50.0, 50.0], [8.0; 4]);
        assert_eq!(combine_clips(NO_CLIP, card), Some(card));
        assert_eq!(
            combine_clips(scroll, card),
            Some(card),
            "card inside a scroll area"
        );
        assert_eq!(
            combine_clips(card, scroll),
            Some(card),
            "scroll area around a card"
        );
        let overlap = ShaderClip::device([40.0, 40.0, 200.0, 200.0], [0.0; 4]);
        assert_eq!(
            combine_clips(scroll, overlap),
            Some(ShaderClip::device([40.0, 40.0, 100.0, 100.0], [0.0; 4]))
        );
        assert_eq!(
            combine_clips(card, overlap),
            None,
            "a cut rounded corner needs the stencil"
        );
        let image = ShaderClip::device([10.0, 10.0, 50.0, 50.0], [6.0, 9.0, 6.0, 6.0]);
        assert_eq!(
            combine_clips(card, image),
            Some(ShaderClip::device(
                [10.0, 10.0, 50.0, 50.0],
                [8.0, 9.0, 8.0, 8.0]
            )),
            "the same box twice keeps the larger radius of each corner, still in the shader"
        );
        // A spinning card: rotated clips map pixels into the card's own space.
        let spin = vello::kurbo::Affine::rotate(0.5).then_translate((100.0, 100.0).into());
        let rotated = analytic_clip(
            &vello::kurbo::RoundedRect::new(0.0, 0.0, 28.0, 28.0, 6.0),
            spin,
        )
        .unwrap();
        assert!(!rotated.axis_aligned());
        assert_eq!(rotated.radii, [6.0; 4]);
        assert_eq!(combine_clips(scroll, rotated), None);
        assert!(
            analytic_clip(
                &vello::kurbo::Rect::new(0.0, 0.0, 1.0, 1.0),
                vello::kurbo::Affine::new([2.0, 0.0, 0.5, 1.0, 0.0, 0.0])
            )
            .is_none(),
            "skew falls back"
        );
    }

    #[test]
    fn a_full_glyph_cache_never_empties_a_page_this_frame_draws() {
        use super::page_to_evict;
        let pages = [(0, 7), (1, 3), (2, 9), (3, 5)];
        // Page 1 is the oldest but drawn this frame (its texels are read after every upload).
        assert_eq!(
            page_to_evict(pages, &[false, true, false, false], &[false; 4]),
            Some(3)
        );
        // Last frame's spans draw page 3: a page neither frame draws goes first.
        assert_eq!(
            page_to_evict(
                pages,
                &[false, true, false, false],
                &[false, false, false, true]
            ),
            Some(0)
        );
        assert_eq!(page_to_evict(pages, &[true; 4], &[false; 4]), None);
    }

    #[test]
    fn only_hairline_and_sharp_cornered_outlines_draw_as_one_ring() {
        use super::outline_ring;
        use vello::kurbo::{Affine, Join, Rect, RoundedRect, Stroke};
        let css = |width: f64| Stroke::new(width).with_join(Join::Miter);
        let rounded = RoundedRect::new(10.0, 10.0, 90.0, 66.0, 11.5);
        // A curved border a pixel or wider is filled as a path, as the CPU renderer draws it.
        assert!(outline_ring(&css(1.0), &rounded, Affine::IDENTITY).is_none());
        assert!(outline_ring(&css(4.0), &rounded, Affine::scale(1.25)).is_none());
        // A hairline: the ring, its outer edge half the width outside the path.
        let (center, half, radii, width) =
            outline_ring(&css(0.5), &rounded, Affine::scale(1.5)).expect("hairline ring");
        assert_eq!(
            (center, half, width),
            ([75.0, 57.0], [60.375, 42.375], 0.75)
        );
        assert_eq!(radii, [17.625; 4]);
        assert!(outline_ring(&css(0.5), &rounded, Affine::scale(2.0)).is_none());
        // Sharp corners with a miter join stay sharp at any width.
        let sharp = Rect::new(10.0, 10.0, 90.0, 66.0);
        let (center, half, radii, width) =
            outline_ring(&css(4.0), &sharp, Affine::IDENTITY).expect("sharp ring");
        assert_eq!(
            (center, half, radii, width),
            ([50.0, 38.0], [42.0, 30.0], [0.0; 4], 4.0)
        );
        // A round join rounds them: a path again.
        let round = Stroke::new(4.0).with_join(Join::Round);
        assert!(outline_ring(&round, &sharp, Affine::IDENTITY).is_none());
    }

    #[test]
    fn a_faux_bold_glyph_covers_where_its_passes_overlap_once() {
        // Masks placed as swash places them: left of the pen, top above the baseline.
        let first = (0, 2, 2, 1, &[255_u8, 128][..]);
        let second = (1, 3, 2, 2, &[128_u8, 64, 128, 20][..]);
        let (left, top, width, height, mask) = super::union_masks(first, second, 1);
        assert_eq!((left, top, width, height), (0, 3, 3, 2));
        // Where both cover: one over the other, 128 over 128 is 192 (not 255, twice blended).
        assert_eq!(mask, [0, 128, 64, 255, 192, 20]);
    }

    #[test]
    fn glyphs_holding_no_page_stay_bounded_under_a_changing_skew() {
        use super::{GlyphKey, UnpagedGlyphs};
        let space = |skew: f32| GlyphKey {
            font_id: 1,
            font_index: 0,
            font_size_64: 20 * 64,
            glyph_id: 3,
            subpixel_x: 0,
            subpixel_y: 0,
            coords: 0,
            skew: skew.to_bits(),
            bold: 0,
        };
        let mut cache = UnpagedGlyphs::default();
        let (upright, mut rasterized) = (space(0.0), 0);
        for frame in 1..=1000_u64 {
            cache.prune(frame);
            // An animated slant: a space under a skew no frame drew before.
            cache.insert(space(-(frame as f32) / 4000.0), (), frame);
            // A space drawn every frame is kept, rasterized once.
            if cache.get(&upright, frame).is_none() {
                rasterized += 1;
                cache.insert(upright, (), frame);
            }
            assert!(
                cache.entries.len() <= 3,
                "frame {frame}: {} entries",
                cache.entries.len()
            );
        }
        assert_eq!(rasterized, 1);
        // Not looked up for a frame: gone.
        cache.prune(1002);
        assert!(cache.get(&upright, 1002).is_none());
    }

    #[test]
    fn a_faux_italic_glyph_leans_right() {
        // `synthetic_glyph_transform` slants by a negative skew; swash outlines run y up.
        let slant = super::GlyphSynthesis {
            skew: -0.25,
            bold: 0.0,
        }
        .transform()
        .unwrap();
        let top = slant.transform_point(swash::zeno::Point::new(0.0, 10.0));
        assert_eq!((top.x, top.y), (2.5, 10.0));
        assert!(super::GlyphSynthesis::default().transform().is_none());
    }

    #[test]
    fn colour_glyph_layers_are_blended_with_straight_alpha() {
        // swash composes colour layers premultiplied: half-covered red is (128, 0, 0, 128).
        let mut pixels = [128, 0, 0, 128, 0, 0, 0, 0, 10, 20, 30, 255];
        super::unpremultiply(&mut pixels);
        assert_eq!(pixels, [255, 0, 0, 128, 0, 0, 0, 0, 10, 20, 30, 255]);
    }

    use super::quantize_glyph_position;

    #[test]
    fn glyph_subpixel_quantization_carries_into_the_next_pixel() {
        assert_eq!(quantize_glyph_position(10.10), (10.0, 0));
        assert_eq!(quantize_glyph_position(10.24), (10.0, 1));
        assert_eq!(quantize_glyph_position(10.51), (10.0, 2));
        assert_eq!(quantize_glyph_position(10.74), (10.0, 3));
        assert_eq!(quantize_glyph_position(10.90), (11.0, 0));
    }

    #[test]
    fn glyph_subpixel_quantization_handles_negative_positions() {
        assert_eq!(quantize_glyph_position(-0.10), (0.0, 0));
        assert_eq!(quantize_glyph_position(-0.24), (-1.0, 3));
        assert_eq!(quantize_glyph_position(-0.51), (-1.0, 2));
        assert_eq!(quantize_glyph_position(-0.90), (-1.0, 0));
    }

    /// The MSAA tiles' hashes come from the one pass over the commands: for what lies in the
    /// window, each is what a pass over every command for that tile alone finds.
    #[test]
    fn msaa_tile_hashes_in_one_pass_match_a_pass_per_tile() {
        use super::{D3d11Graphics, DrawCommand, MSAA_TILE, TextureRef};
        let (width, height) = (2 * MSAA_TILE + 40, MSAA_TILE + 90);
        let (edge, w, h) = (MSAA_TILE as f32, width as f32, height as f32);
        let draw = |first| DrawCommand::Draw {
            first,
            count: 6,
            texture: TextureRef::Solid,
        };
        let commands = [
            draw(0),
            DrawCommand::PushClip { first: 6, count: 6 },
            draw(12),
            draw(18),
            DrawCommand::PopClip {
                first: 24,
                count: 6,
            },
            draw(30),
            draw(36),
            draw(42),
        ];
        let bounds = [
            [0.0, 0.0, w, h],
            [10.0, 10.0, edge + 30.0, edge + 20.0],
            [20.0, 20.0, 60.0, 60.0],
            // Ends on a tile's edge, then starts on one.
            [edge - 5.0, 100.0, edge, 140.0],
            [10.0, 10.0, edge + 30.0, edge + 20.0],
            // In the last, partial column and row.
            [2.0 * edge + 5.0, edge + 10.0, w, h],
            // Empty: draws nothing.
            [50.0, 50.0, 50.0, 90.0],
            [edge, edge, edge + 1.0, edge + 1.0],
        ];
        let command_hashes: Vec<u64> = (1..=commands.len() as u64)
            .map(|n| n.wrapping_mul(0x9e37_79b9_7f4a_7c15))
            .collect();
        let background = [0.1, 0.2, 0.3, 1.0];
        let hashes = D3d11Graphics::tile_hashes_of(
            &commands,
            (width, height),
            &bounds,
            &command_hashes,
            background,
            MSAA_TILE,
        );
        let columns = width.div_ceil(MSAA_TILE) as usize;
        for y in (0..height).step_by(MSAA_TILE as usize) {
            for x in (0..width).step_by(MSAA_TILE as usize) {
                let (left, top) = (x as f32, y as f32);
                let slot = (y / MSAA_TILE) as usize * columns + (x / MSAA_TILE) as usize;
                assert_eq!(
                    hashes[slot],
                    D3d11Graphics::tile_hash(
                        &commands,
                        [left, top, left + edge, top + edge],
                        &bounds,
                        &command_hashes,
                        background,
                    ),
                    "tile at {x},{y}"
                );
            }
        }
    }

    /// A draw hashes by the triangles it makes: alike wherever it sits in the buffers, apart
    /// when its corners make other triangles or a corner or its state differs.
    #[test]
    fn draws_hash_by_the_triangles_they_make() {
        use super::{D3d11Graphics, Vertex};
        let quad = |state| {
            [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]].map(|pos| Vertex {
                pos,
                state,
                ..Vertex::default()
            })
        };
        // States 1 and 2 hold the same.
        let state_hashes = [11, 22, 22, 33];
        let hash = |indices: &[u32], vertices: &[Vertex]| {
            D3d11Graphics::hash_triangles(7, indices, vertices, &state_hashes)
        };
        let buffer = [quad(1), quad(2)].concat();
        let drawn = hash(&[0, 1, 2, 0, 2, 3], &buffer);
        assert_eq!(
            drawn,
            hash(&[4, 5, 6, 4, 6, 7], &buffer),
            "the same draw later on"
        );
        assert_ne!(
            drawn,
            hash(&[0, 1, 3, 1, 2, 3], &buffer),
            "other triangles over the same corners"
        );
        let mut moved = buffer;
        moved[2].pos = [1.0, 2.0];
        assert_ne!(drawn, hash(&[0, 1, 2, 0, 2, 3], &moved), "a corner moved");
        assert_ne!(
            drawn,
            hash(&[0, 1, 2, 0, 2, 3], &quad(3)),
            "another clip, shape or mask"
        );
    }

    #[test]
    fn pinned_images_are_the_released_set() {
        use super::{D3d11Graphics, HashSet};
        let set =
            |keys: &[&str]| -> HashSet<String> { keys.iter().map(|key| key.to_string()).collect() };
        let mut pinned = set(&["a", "b"]);
        for keys in [
            set(&["a", "c"]),
            set(&["a"]),
            set(&["a", "b", "c"]),
            set(&[]),
        ] {
            D3d11Graphics::repin(&mut pinned, &keys);
            assert_eq!(pinned, keys);
        }
    }

    /// `count` draws, each told apart by its first index (three per draw).
    fn numbered_draws(count: u32) -> Vec<super::DrawCommand> {
        (0..count)
            .map(|index| super::DrawCommand::Draw {
                first: index * 3,
                count: 3,
                texture: super::TextureRef::Solid,
            })
            .collect()
    }

    fn firsts(commands: &[super::DrawCommand]) -> Vec<u32> {
        commands
            .iter()
            .map(|command| match command {
                super::DrawCommand::Draw { first, .. } => *first,
                _ => unreachable!(),
            })
            .collect()
    }

    /// Merged glass drops the window's later glass commands after the frame painted an overlay
    /// past the window: its popup must still draw its own commands, not later ones or past the
    /// frame's.
    #[test]
    fn a_popup_keeps_its_commands_when_merged_glass_before_it_drops_some() {
        use super::{BeyondRequest, D3d11Graphics, HashMap};
        let mut commands = numbered_draws(6);
        let mut beyond = [BeyondRequest {
            id: "menu".into(),
            region: Vec::new(),
            commands: 4..6,
        }];
        for at in [2, 1] {
            D3d11Graphics::remove_command(
                &mut commands,
                &mut Vec::new(),
                &mut beyond,
                &mut HashMap::default(),
                at,
            );
        }
        assert_eq!(firsts(&commands[beyond[0].commands.clone()]), [12, 15]);
    }

    /// A span recorded after merged glass that drops some commands before it must still name
    /// the commands it painted: the next frame copies them by that range.
    #[test]
    fn a_span_keeps_its_commands_when_merged_glass_before_it_drops_some() {
        use super::{D3d11Graphics, HashMap, NO_CLIP, RecordedSpan};
        let mut commands = numbered_draws(6);
        let mut spans = HashMap::default();
        spans.insert(
            7,
            RecordedSpan {
                commands: (4, 6),
                indices: (12, 18),
                vertices: (0, 0),
                clip: NO_CLIP,
                stencil: 0,
                beyond: false,
            },
        );
        for at in [2, 1] {
            D3d11Graphics::remove_command(&mut commands, &mut Vec::new(), &mut [], &mut spans, at);
        }
        let (start, end) = spans[&7].commands;
        assert_eq!(firsts(&commands[start..end]), [12, 15]);
    }

    /// Commands copied from a reused span bring their hashes and bounds along by index: merged
    /// glass before them that drops some must leave each its own, or the damage of the frame
    /// misses what they draw.
    #[test]
    fn reused_commands_keep_their_hashes_when_merged_glass_before_them_drops_some() {
        use super::{D3d11Graphics, HashMap};
        let mut commands = numbered_draws(6);
        // Commands 4 and 5 came from a reused span, hashed by their first index.
        let mut known: Vec<_> = (0..6u32)
            .map(|index| (index >= 4).then(|| (u64::from(index * 3), [0.0; 4])))
            .collect();
        for at in [2, 1] {
            D3d11Graphics::remove_command(
                &mut commands,
                &mut known,
                &mut [],
                &mut HashMap::default(),
                at,
            );
        }
        let hashes: Vec<_> = known
            .iter()
            .map(|known| known.map(|(hash, _)| hash))
            .collect();
        assert_eq!(
            firsts(&commands)
                .into_iter()
                .zip(hashes)
                .collect::<Vec<_>>(),
            [(0, None), (9, None), (12, Some(12)), (15, Some(15))]
        );
    }

    /// Glass with one `merge` key in the window and in a popup past it are drawn to different
    /// surfaces: fused, the popup's glass would be drawn in the window. Each merges only with
    /// glass on its own surface.
    #[test]
    fn glass_in_a_popup_merges_only_with_glass_in_that_popup() {
        use super::{BeyondRequest, D3d11Graphics, DrawCommand};
        let glass = || DrawCommand::Glass {
            blur_h: (0, 6),
            blur_v: (6, 6),
            quad: (12, 6),
            region: [0; 4],
            params: [0.0; 5],
            colors: Default::default(),
            spacing: 1.0,
            merge: 5,
            blend: 0.0,
            shapes: vec![[0.0; 6]],
        };
        // Window glass, the popup's two glass around a draw, window glass again.
        let mut commands = vec![glass(), glass()];
        commands.extend(numbered_draws(1));
        commands.extend([glass(), glass()]);
        let beyond = [BeyondRequest {
            id: "menu".into(),
            region: Vec::new(),
            commands: 1..4,
        }];
        let merged = |first| -> Vec<usize> {
            D3d11Graphics::glass_to_merge(&commands, &beyond, first, 5)
                .into_iter()
                .map(|(later, _, _)| later)
                .collect()
        };
        assert_eq!(merged(0), [4]);
        assert_eq!(merged(1), [3]);
    }

    /// Fused glass widens its first box's quad to the union of its shapes. The shader reads
    /// the clip and the mask at each vertex's `dev`: left at the first box's corners, both
    /// would be squeezed toward that box over the whole surface.
    #[test]
    fn a_widened_glass_quad_reads_its_clip_and_mask_where_it_is_drawn() {
        use super::{D3d11Graphics, Vertex};
        let (width, height) = (400_u32, 200_u32);
        let at = |[x, y]: [f32; 2]| Vertex {
            pos: [x * 2.0 / width as f32 - 1.0, 1.0 - y * 2.0 / height as f32],
            dev: [x, y],
            ..Vertex::default()
        };
        let mut quad = [[39.0, 59.0], [141.0, 59.0], [141.0, 141.0], [39.0, 141.0]].map(at);
        D3d11Graphics::place_quad(
            &mut quad,
            [18.0, 38.0, 382.0, 162.0],
            (width, height),
            Some([90.0, 100.0]),
        );
        for vertex in quad {
            let drawn = [
                (vertex.pos[0] + 1.0) / 2.0 * width as f32,
                (1.0 - vertex.pos[1]) / 2.0 * height as f32,
            ];
            assert!(
                (vertex.dev[0] - drawn[0]).abs() < 1e-3 && (vertex.dev[1] - drawn[1]).abs() < 1e-3,
                "drawn at {drawn:?}, clipped and masked at {:?}",
                vertex.dev
            );
        }
    }
}

#[cfg(test)]
mod shader_tests {
    use super::*;

    const SOURCE: &str = include_str!("shaders/ui.hlsl");
    const SOURCE_HASH: &str = include_str!("shaders/ui.hlsl.fnv");

    /// FNV-1a over the HLSL with line endings normalized, so a CRLF checkout
    /// hashes the same as an LF one.
    fn source_hash() -> String {
        let hash = SOURCE
            .replace("\r\n", "\n")
            .bytes()
            .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
                (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3)
            });
        format!("{hash:016x}")
    }

    #[test]
    fn d3d11_shader_bytecode_matches_hlsl_source() {
        assert_eq!(
            SOURCE_HASH.trim(),
            source_hash(),
            "shaders/ui.hlsl changed without regenerating its bytecode; run \
             `cargo test --lib regenerate_d3d11_shaders -- --ignored`"
        );
        for (name, bytes) in [
            ("vertex", VERTEX_SHADER),
            ("pixel", PIXEL_SHADER),
            ("ClearType pixel", cleartype::PIXEL_SHADER),
            ("glass filter pixel", GLASS_FILTERED_SHADER),
        ] {
            assert!(
                bytes.starts_with(b"DXBC"),
                "{name} shader is not DXBC bytecode"
            );
        }
    }

    #[test]
    fn polygon_clipping_keeps_the_part_inside_the_rect() {
        let rect = vello::kurbo::Rect::new(0.0, 0.0, 10.0, 10.0);
        let big = [
            Point::new(-5.0, -5.0),
            Point::new(15.0, -5.0),
            Point::new(15.0, 15.0),
            Point::new(-5.0, 15.0),
        ];
        let clipped = clip_polygon_to_rect(&big, rect);
        let area = |p: &[Point]| {
            (0..p.len())
                .map(|i| {
                    let (a, b) = (p[i], p[(i + 1) % p.len()]);
                    a.x * b.y - b.x * a.y
                })
                .sum::<f64>()
                .abs()
                / 2.0
        };
        assert!((area(&clipped) - 100.0).abs() < 1e-9);
        let diamond = [
            Point::new(5.0, -5.0),
            Point::new(15.0, 5.0),
            Point::new(5.0, 15.0),
            Point::new(-5.0, 5.0),
        ];
        // The 10x10 square minus four corner triangles of area 0 (they touch).
        assert!((area(&clip_polygon_to_rect(&diamond, rect)) - 100.0).abs() < 1e-9);
        let outside = [
            Point::new(20.0, 20.0),
            Point::new(30.0, 20.0),
            Point::new(30.0, 30.0),
        ];
        assert!(clip_polygon_to_rect(&outside, rect).is_empty());
    }

    #[test]
    fn damage_rects_merge_when_they_overlap_or_touch() {
        let merged = merge_rects(vec![
            [0.0, 0.0, 128.0, 128.0],
            [128.0, 0.0, 256.0, 128.0],
            [512.0, 512.0, 640.0, 640.0],
            [600.0, 600.0, 700.0, 700.0],
            [900.0, 0.0, 1000.0, 50.0],
        ]);
        let mut merged: Vec<[i32; 4]> = merged.iter().map(|r| r.map(|v| v as i32)).collect();
        merged.sort();
        assert_eq!(
            merged,
            vec![[0, 0, 256, 128], [512, 512, 700, 700], [900, 0, 1000, 50]]
        );
        // A chain merges into one box even when only its ends were listed apart.
        let chain = merge_rects(vec![
            [0.0, 0.0, 10.0, 10.0],
            [20.0, 0.0, 30.0, 10.0],
            [10.0, 0.0, 20.0, 10.0],
        ]);
        assert_eq!(chain, vec![[0.0, 0.0, 30.0, 10.0]]);
    }

    #[test]
    fn damage_beside_a_glass_quad_but_under_its_blur_redraws_the_glass() {
        let size = [1000.0, 800.0];
        // Liquid glass over 100..200: its quad reaches a pixel past the box, its blur far more.
        let params = [10.0, 1.5, 12.0, 0.8, 0.0];
        let region = glass_region([150.0; 2], [50.0; 2], params, 0, 0.0, size);
        let glass = [([99.0, 99.0, 201.0, 201.0], region)];
        let beside = [210.0, 120.0, 220.0, 130.0];
        assert!(!overlaps(beside, glass[0].0) && overlaps(beside, region));
        let grown = grow_damage_over_glass(vec![beside], &glass);
        assert!(
            grown.iter().any(|rect| contains(*rect, region)),
            "{grown:?}"
        );
        let apart = [region[2] + 10.0, 120.0, region[2] + 20.0, 130.0];
        assert_eq!(grow_damage_over_glass(vec![apart], &glass), vec![apart]);
    }

    #[test]
    fn a_damage_tile_over_a_plain_blur_s_edge_pixel_redraws_its_backdrop() {
        // `backdrop-filter: blur()` over 27.6..127.6: it reads the whole pixels 28..127, its
        // quad draws to 128.6, into the next 128-pixel tile.
        let params = [8.0, 1.0, 0.0, 0.0, 0.0];
        let region = glass_region([77.6, 60.0], [50.0, 30.0], params, 0, 0.0, [1000.0, 800.0]);
        let glass = [([26.6, 29.0, 128.6, 91.0], region)];
        let tile = [128.0, 0.0, 256.0, 128.0];
        assert!(overlaps(tile, glass[0].0) && !overlaps(tile, region));
        let grown = grow_damage_over_glass(vec![tile], &glass);
        assert!(
            grown.iter().any(|rect| contains(*rect, region)),
            "{grown:?}"
        );
        let apart = [256.0, 0.0, 384.0, 128.0];
        assert_eq!(grow_damage_over_glass(vec![apart], &glass), vec![apart]);
    }

    #[test]
    fn tile_transform_maps_window_pixels_onto_the_tile() {
        let (width, height) = (1300_u32, 900_u32);
        let ndc = |x: f32, y: f32| [x * 2.0 / width as f32 - 1.0, 1.0 - y * 2.0 / height as f32];
        for (tx, ty) in [(0, 0), (512, 0), (1024, 512)] {
            let [sx, sy, ox, oy] = tile_transform(width, height, tx, ty);
            for (px, py) in [(tx, ty), (tx + 512, ty + 512), (tx + 100, ty + 37)] {
                let [nx, ny] = ndc(px as f32, py as f32);
                let (mx, my) = (nx * sx + ox, ny * sy + oy);
                // Tile NDC back to tile pixels.
                let qx = (mx + 1.0) * 0.5 * MSAA_TILE as f32;
                let qy = (1.0 - my) * 0.5 * MSAA_TILE as f32;
                assert!((qx - (px - tx) as f32).abs() < 1e-3, "x {px} -> {qx}");
                assert!((qy - (py - ty) as f32).abs() < 1e-3, "y {py} -> {qy}");
            }
        }
    }

    #[test]
    fn a_video_layer_takes_axis_aligned_opaque_pictures_only() {
        let at = Affine::translate((10.0, 20.0)) * Affine::scale(0.5);
        // Unclipped: the picture's rectangle on screen.
        let placement = overlay_placement(at, 640.0, 360.0, &NO_CLIP, 1.0, false).unwrap();
        assert_eq!(placement.dest, [10.0, 20.0, 330.0, 200.0]);
        assert_eq!(placement.visible(), ([10.0, 20.0, 330.0, 200.0], [0.0; 4]));
        // A rounded clip (object-fit: cover, border-radius) clips the layer with its corners.
        let clip = ShaderClip::device([50.0, 20.0, 290.0, 200.0], [8.0, 8.0, 8.0, 8.0]);
        let clipped = overlay_placement(at, 640.0, 360.0, &clip, 1.0, false).unwrap();
        assert_eq!(clipped.visible(), ([50.0, 20.0, 290.0, 200.0], [8.0; 4]));
        // Rotated, mirrored, translucent, a rotated clip or a path clip: drawn in the frame.
        assert!(
            overlay_placement(Affine::rotate(0.3), 640.0, 360.0, &NO_CLIP, 1.0, false).is_none()
        );
        assert!(
            overlay_placement(
                Affine::scale_non_uniform(-1.0, 1.0),
                640.0,
                360.0,
                &NO_CLIP,
                1.0,
                false
            )
            .is_none()
        );
        assert!(overlay_placement(at, 640.0, 360.0, &NO_CLIP, 0.5, false).is_none());
        let mut rotated = clip;
        rotated.m0 = [0.0, 1.0, -1.0, 0.0];
        assert!(overlay_placement(at, 640.0, 360.0, &rotated, 1.0, false).is_none());
        assert!(overlay_placement(at, 640.0, 360.0, &NO_CLIP, 1.0, true).is_none());
        assert!(overlay_placement(at, 0.0, 360.0, &NO_CLIP, 1.0, false).is_none());
    }

    #[test]
    fn a_hole_for_a_video_layer_hashes_the_same_for_every_picture() {
        // The hole's hash leaves out the picture: new pictures redraw no UI tile.
        assert_eq!(hash_str("clip"), hash_str("clip"));
        assert_ne!(hash_str("clip"), hash_str("clip2"));
        assert_ne!(
            mix_hash(PUNCH_HASH, hash_str("clip")),
            mix_hash(PUNCH_HASH, hash_str("other"))
        );
    }

    #[test]
    #[ignore = "writes shaders/*.dxbc; run after editing shaders/ui.hlsl"]
    fn regenerate_d3d11_shaders() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shaders");
        for (entry, target, file) in [
            (&b"vs_main\0"[..], &b"vs_5_0\0"[..], "ui.vs.dxbc"),
            (&b"ps_main\0"[..], &b"ps_5_0\0"[..], "ui.ps.dxbc"),
            (
                &b"ps_cleartype\0"[..],
                &b"ps_5_0\0"[..],
                "cleartype.ps.dxbc",
            ),
            (
                &b"ps_glass_filtered\0"[..],
                &b"ps_5_0\0"[..],
                "glass.ps.dxbc",
            ),
        ] {
            let blob = compile_shader(SOURCE, entry, target).unwrap();
            std::fs::write(dir.join(file), blob_bytes(&blob)).unwrap();
        }
        std::fs::write(dir.join("ui.hlsl.fnv"), format!("{}\n", source_hash())).unwrap();
    }
}

/// Gaussian sigma (device pixels) from which liquid glass blurs at half resolution.
const HALF_RES_BLUR_SIGMA: f32 = 3.0;

/// Edge of the square tiles whose command hashes decide what the single-sample
/// path redraws; TARVE_GPU_DAMAGE_TILE overrides it (for A/B measurements).
fn damage_tile() -> u32 {
    static EDGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *EDGE.get_or_init(|| {
        std::env::var("TARVE_GPU_DAMAGE_TILE")
            .ok()
            .and_then(|value| value.parse().ok())
            .filter(|edge| *edge > 0)
            .unwrap_or(128)
    })
}

/// The retained single-sample frame.
#[derive(Clone)]
struct Canvas {
    texture: ID3D11Texture2D,
    view: ID3D11RenderTargetView,
    /// For `ClearView`, which clears a rectangle.
    context1: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext1,
}

fn create_canvas(device: &ID3D11Device, backbuffer: &ID3D11Texture2D) -> Result<Canvas, String> {
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { backbuffer.GetDesc(&mut desc) };
    desc.BindFlags = windows::Win32::Graphics::Direct3D11::D3D11_BIND_RENDER_TARGET.0 as u32;
    desc.MiscFlags = 0;
    desc.CPUAccessFlags = 0;
    desc.Usage = D3D11_USAGE_DEFAULT;
    let mut texture = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut texture)) }.map_err(win_error)?;
    let texture = texture.ok_or("D3D11 canvas was not created")?;
    let mut view = None;
    unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut view)) }.map_err(win_error)?;
    use windows::core::Interface;
    let context1 = unsafe { device.GetImmediateContext() }
        .map_err(win_error)?
        .cast::<windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext1>()
        .map_err(win_error)?;
    Ok(Canvas {
        texture,
        view: view.ok_or("D3D11 canvas view was not created")?,
        context1,
    })
}

fn create_scissor_rasterizer(
    device: &ID3D11Device,
    base: &ID3D11RasterizerState,
) -> Result<ID3D11RasterizerState, String> {
    let mut desc = D3D11_RASTERIZER_DESC::default();
    unsafe { base.GetDesc(&mut desc) };
    desc.ScissorEnable = true.into();
    let mut state = None;
    unsafe { device.CreateRasterizerState(&desc, Some(&mut state)) }.map_err(win_error)?;
    state.ok_or_else(|| "D3D11 scissor rasterizer state was not created".into())
}

/// A damage rectangle as a whole-pixel Win32 RECT (damage is tile-aligned already).
fn to_rect(rect: [f32; 4]) -> windows::Win32::Foundation::RECT {
    windows::Win32::Foundation::RECT {
        left: rect[0].floor() as i32,
        top: rect[1].floor() as i32,
        right: rect[2].ceil() as i32,
        bottom: rect[3].ceil() as i32,
    }
}

fn overlaps(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn contains(outer: [f32; 4], inner: [f32; 4]) -> bool {
    outer[0] <= inner[0] && outer[1] <= inner[1] && outer[2] >= inner[2] && outer[3] >= inner[3]
}

fn union(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// The window pixels a glass's blur passes read and write (`DrawCommand::Glass::region`),
/// clamped to the window `size`.
fn glass_region(
    center: [f32; 2],
    half: [f32; 2],
    params: [f32; 5],
    merge: u64,
    blend: f32,
    size: [f32; 2],
) -> [f32; 4] {
    // The copy must hold what the lens reaches past the edge, plus the blur taps around
    // that, plus the bridge to a merged neighbour.
    // A plain backdrop blur (CSS `backdrop-filter: blur()`: no lens, rim or bridge)
    // blurs only what lies under the box, its edges repeated as CSS does: reading
    // past them pulled the page around the box in, a dark fringe inside its border.
    let plain = params[2] <= 0.0 && params[3] <= 0.0 && params[4] <= 0.0 && merge == 0;
    let reach = if plain {
        0.0
    } else {
        params[2].ceil()
            + (params[0] * 6.0).ceil()
            + 2.0
            + if merge == 0 { 0.0 } else { blend.ceil() }
    };
    // A plain blur reads whole pixels inside the box only: a pixel it straddles holds
    // the antialiased border around it.
    let round = |value: f32, up: bool| if up { value.ceil() } else { value.floor() };
    let low = |value: f32| round(value, plain);
    let high = |value: f32| round(value, !plain);
    [
        low(center[0] - half[0] - reach).clamp(0.0, size[0]),
        low(center[1] - half[1] - reach).clamp(0.0, size[1]),
        high(center[0] + half[0] + reach).clamp(0.0, size[0]),
        high(center[1] + half[1] + reach).clamp(0.0, size[1]),
    ]
}

/// Damage reaching a glass changes it wherever it draws, so the damage grows over the
/// whole region its blur reads: damage over that region (`glass`: draw bounds, region)
/// changes what it blurs, and damage over its draw bounds alone (the rim around a plain
/// blur's region, which lies inside the box) redraws it from a backdrop copy that must
/// not be last frame's glass.
fn grow_damage_over_glass(
    mut rects: Vec<[f32; 4]>,
    glass: &[([f32; 4], [f32; 4])],
) -> Vec<[f32; 4]> {
    loop {
        let mut grown = false;
        for rect in &mut rects {
            for &(bounds, region) in glass {
                if (overlaps(*rect, bounds) || overlaps(*rect, region)) && !contains(*rect, region)
                {
                    *rect = union(*rect, region);
                    grown = true;
                }
            }
        }
        if !grown {
            return rects;
        }
        rects = merge_rects(rects);
    }
}

/// Merges rectangles that overlap or share an edge into their bounding boxes
/// until none do: few, disjoint scissor passes.
pub(crate) fn merge_rects(mut rects: Vec<[f32; 4]>) -> Vec<[f32; 4]> {
    let touches =
        |a: [f32; 4], b: [f32; 4]| a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3];
    let mut merged = true;
    while merged {
        merged = false;
        let mut index = 0;
        while index < rects.len() {
            let mut other = index + 1;
            while other < rects.len() {
                if touches(rects[index], rects[other]) {
                    let absorbed = rects.swap_remove(other);
                    rects[index] = union(rects[index], absorbed);
                    merged = true;
                } else {
                    other += 1;
                }
            }
            index += 1;
        }
    }
    rects
}

/// TARVE_GPU_NO_REUSE=1: record every subtree anew each frame (A/B of reused spans).
fn span_reuse_disabled() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var_os("TARVE_GPU_NO_REUSE").is_some_and(|value| value == "1"))
}

/// TARVE_GPU_DAMAGE_CHECK=1: compare every partial redraw with a full one.
fn gpu_damage_check() -> bool {
    static CHECK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CHECK.get_or_init(|| {
        std::env::var_os("TARVE_GPU_DAMAGE_CHECK").is_some_and(|value| value == "1")
    })
}

/// Where two window-sized BGRA frames differ by more than rounding (a channel off by over 2):
/// how many pixels, their bounding box and the largest difference. None when they match.
fn frame_mismatch(expected: &[u8], actual: &[u8], width: usize) -> Option<String> {
    let (mut wrong, mut worst) = (0_usize, 0_i32);
    let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
    for (index, (a, b)) in expected
        .as_chunks::<4>()
        .0
        .iter()
        .zip(actual.as_chunks::<4>().0)
        .enumerate()
    {
        let delta = a
            .iter()
            .zip(b)
            .map(|(a, b)| (*a as i32 - *b as i32).abs())
            .max()
            .unwrap_or(0);
        if delta > 2 {
            wrong += 1;
            worst = worst.max(delta);
            let (x, y) = (index % width, index / width);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    (wrong > 0).then(|| format!("{wrong} pixels within {x0},{y0}..{x1},{y1} (by up to {worst})"))
}

/// TARVE_GPU_FULL_REDRAW=1: redraw every frame whole (for A/B measurements).
fn partial_redraw_disabled() -> bool {
    static FULL: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FULL
        .get_or_init(|| std::env::var_os("TARVE_GPU_FULL_REDRAW").is_some_and(|value| value == "1"))
}

//! `<video>` pictures as their own composition layers. Once a window shows a
//! video, its UI is presented through DirectComposition with alpha, and each
//! video gets a swap chain under it: NV12, the decoder's picture copied in as
//! is, where the GPU composes YUV (and a hardware overlay plane may scan it
//! out); else BGRA, converted by one quad at the size it is shown. The
//! compositor places, clips and blends it. A new picture then costs that copy
//! or quad and a present: the UI frame is not drawn again.

use std::collections::HashMap;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView, ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectComposition::{
    DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR, IDCompositionDevice, IDCompositionRectangleClip,
    IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601,
    DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_NV12,
    DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG_YUV_VIDEO,
    DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIDevice, IDXGIFactory2,
    IDXGISwapChain1, IDXGISwapChain3,
};
use windows::core::Interface;

/// Where a video picture goes on screen, in window device pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct OverlayPlacement {
    /// The picture's rectangle (x0, y0, x1, y1).
    pub dest: [f32; 4],
    /// The rounded clip around it: rectangle and radii (top-left, top-right,
    /// bottom-right, bottom-left), if any.
    pub clip: Option<([f32; 4], [f32; 4])>,
}

impl OverlayPlacement {
    /// Its clip (rectangle and corners), or the whole plane when it has none: what turns
    /// reaches past its own rectangle.
    pub(crate) fn visible_or_window(&self) -> ([f32; 4], [f32; 4]) {
        self.clip
            .unwrap_or(([-1.0e6, -1.0e6, 1.0e6, 1.0e6], [0.0; 4]))
    }

    /// The visible part: the picture inside its clip, with the clip's corners.
    pub(crate) fn visible(&self) -> ([f32; 4], [f32; 4]) {
        match self.clip {
            Some((clip, radii)) => (
                [
                    self.dest[0].max(clip[0]),
                    self.dest[1].max(clip[1]),
                    self.dest[2].min(clip[2]),
                    self.dest[3].min(clip[3]),
                ],
                radii,
            ),
            None => (self.dest, [0.0; 4]),
        }
    }
}

/// What a layer's swap chain holds: the decoder's NV12 as is (copied), or BGRA
/// drawn by the renderer (GPUs without YUV composition swap chains).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum LayerFormat {
    Nv12,
    Bgra,
}

struct Layer {
    /// A `<surface>`: the producer's swap chain (its raw pointer, to notice a new one),
    /// shown at its own pixel size. Videos: 0, stretched over their rectangle.
    external: usize,
    parent: IDCompositionVisual,
    child: IDCompositionVisual,
    clip: IDCompositionRectangleClip,
    swap_chain: IDXGISwapChain1,
    /// BGRA layers: the render target over the current back buffer.
    target: Option<ID3D11RenderTargetView>,
    format: LayerFormat,
    size: (u32, u32),
    placement: Option<OverlayPlacement>,
}

/// Where a layer's next picture goes.
pub(crate) struct LayerTarget {
    pub format: LayerFormat,
    pub size: (u32, u32),
    pub back: ID3D11Texture2D,
    pub view: Option<ID3D11RenderTargetView>,
}

pub(crate) struct Composition {
    device: IDCompositionDevice,
    _target: IDCompositionTarget,
    root: IDCompositionVisual,
    ui: IDCompositionVisual,
    layers: HashMap<String, Layer>,
    /// `spin` subtrees turned by DWM, above the UI (`set_spin`).
    spins: HashMap<String, Spin>,
    /// Spinners hold still (the window is minimized or hidden): DWM turns nothing.
    spins_paused: bool,
    dirty: bool,
}

/// What a spinner's layer shows and how it turns (`Composition::set_spin`).
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct SpinPlacement {
    /// The picture's rectangle in window device pixels, and the clip around it.
    pub placement: OverlayPlacement,
    /// The point it turns about, in window device pixels.
    pub pivot: [f32; 2],
    /// Milliseconds per turn.
    pub period_ms: f64,
}

struct Spin {
    parent: IDCompositionVisual,
    clip: IDCompositionRectangleClip,
    surface: windows::Win32::Graphics::DirectComposition::IDCompositionSurface,
    rotate: windows::Win32::Graphics::DirectComposition::IDCompositionRotateTransform,
    translate: windows::Win32::Graphics::DirectComposition::IDCompositionTranslateTransform,
    size: (u32, u32),
    key: u64,
    shown: Option<SpinPlacement>,
    turning: bool,
}

fn win(error: windows::core::Error) -> String {
    error.message().trim().to_string()
}

impl Composition {
    /// The window's composition tree, with the UI swap chain on top.
    pub(crate) fn new(
        device: &ID3D11Device,
        hwnd: HWND,
        ui_swap_chain: &IDXGISwapChain1,
    ) -> Result<Self, String> {
        unsafe {
            let dxgi: IDXGIDevice = device.cast().map_err(win)?;
            let composition: IDCompositionDevice =
                crate::system_dll::create_composition_device(&dxgi)?.map_err(win)?;
            let target = composition.CreateTargetForHwnd(hwnd, true).map_err(win)?;
            let root = composition.CreateVisual().map_err(win)?;
            let ui = composition.CreateVisual().map_err(win)?;
            ui.SetContent(ui_swap_chain).map_err(win)?;
            root.AddVisual(&ui, true, None::<&IDCompositionVisual>)
                .map_err(win)?;
            target.SetRoot(&root).map_err(win)?;
            Ok(Self {
                device: composition,
                _target: target,
                root,
                ui,
                layers: HashMap::new(),
                spins: HashMap::new(),
                spins_paused: false,
                dirty: true,
            })
        }
    }

    pub(crate) fn has(&self, id: &str) -> bool {
        self.layers.contains_key(id)
    }

    /// The layer for video `id`: created (or remade) for pictures of `size` in
    /// `format`, placed. Returns whether it is new (and needs its first picture).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn set_layer(
        &mut self,
        device: &ID3D11Device,
        factory: &IDXGIFactory2,
        id: &str,
        size: (u32, u32),
        format: LayerFormat,
        bt709: bool,
        placement: OverlayPlacement,
    ) -> Result<bool, String> {
        // NV12 subsamples chroma two by two: even sizes.
        let size = match format {
            LayerFormat::Nv12 => ((size.0 & !1).max(2), (size.1 & !1).max(2)),
            LayerFormat::Bgra => (size.0.max(1), size.1.max(1)),
        };
        let fresh = self
            .layers
            .get(id)
            .is_none_or(|layer| layer.size != size || layer.format != format);
        let fresh = fresh || self.layers.get(id).is_some_and(|layer| layer.external != 0);
        if fresh {
            if let Some(old) = self.layers.remove(id) {
                unsafe {
                    let _ = self.root.RemoveVisual(&old.parent);
                }
            }
            let layer = unsafe { self.create_layer(device, factory, size, format, bt709)? };
            self.layers.insert(id.to_string(), layer);
            self.dirty = true;
        }
        let layer = self.layers.get_mut(id).unwrap();
        if layer.placement != Some(placement) {
            unsafe { place(layer, placement) }
                .map_err(|error| format!("layer placement: {error}"))?;
            layer.placement = Some(placement);
            self.dirty = true;
        }
        Ok(fresh)
    }

    unsafe fn create_layer(
        &self,
        device: &ID3D11Device,
        factory: &IDXGIFactory2,
        size: (u32, u32),
        format: LayerFormat,
        bt709: bool,
    ) -> Result<Layer, String> {
        let nv12 = format == LayerFormat::Nv12;
        let mut desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: size.0,
            Height: size.1,
            Format: if nv12 {
                DXGI_FORMAT_NV12
            } else {
                DXGI_FORMAT_B8G8R8A8_UNORM
            },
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
            // A candidate for a hardware overlay plane.
            Flags: if nv12 {
                DXGI_SWAP_CHAIN_FLAG_YUV_VIDEO.0 as u32
            } else {
                0
            },
        };
        let swap_chain = unsafe {
            factory
                .CreateSwapChainForComposition(device, &desc, None)
                .or_else(|_| {
                    desc.Flags = 0;
                    factory.CreateSwapChainForComposition(device, &desc, None)
                })
        }
        .map_err(|error| format!("{format:?} swap chain: {}", win(error)))?;
        let target = if nv12 {
            None
        } else {
            let back: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0) }.map_err(win)?;
            let mut view = None;
            unsafe { device.CreateRenderTargetView(&back, None, Some(&mut view)) }.map_err(win)?;
            view
        };
        if nv12 && let Ok(swap_chain) = swap_chain.cast::<IDXGISwapChain3>() {
            let space = if bt709 {
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P709
            } else {
                DXGI_COLOR_SPACE_YCBCR_STUDIO_G22_LEFT_P601
            };
            unsafe {
                let _ = swap_chain.SetColorSpace1(space);
            }
        }
        let (parent, child, clip) = unsafe { self.visuals(&swap_chain)? };
        Ok(Layer {
            external: 0,
            parent,
            child,
            clip,
            swap_chain,
            target,
            format,
            size,
            placement: None,
        })
    }

    /// A clipped visual showing `content`, under the UI: what the UI draws over it
    /// shows on top.
    unsafe fn visuals(
        &self,
        content: &IDXGISwapChain1,
    ) -> Result<
        (
            IDCompositionVisual,
            IDCompositionVisual,
            IDCompositionRectangleClip,
        ),
        String,
    > {
        unsafe {
            let parent = self.device.CreateVisual().map_err(win)?;
            let child = self.device.CreateVisual().map_err(win)?;
            child
                .SetContent(content)
                .map_err(|error| format!("layer content: {}", win(error)))?;
            child
                .SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)
                .map_err(win)?;
            parent
                .AddVisual(&child, true, None::<&IDCompositionVisual>)
                .map_err(win)?;
            let clip = self.device.CreateRectangleClip().map_err(win)?;
            parent.SetClip(&clip).map_err(win)?;
            self.root
                .AddVisual(&parent, false, &self.ui)
                .map_err(|error| format!("layer order: {}", win(error)))?;
            Ok((parent, child, clip))
        }
    }

    /// The layer of `<surface>` `id`: `chain` (a composition swap chain its producer
    /// presents on its own) at its own pixel size from the box's corner, clipped to it.
    pub(crate) fn set_surface(
        &mut self,
        id: &str,
        chain: &IDXGISwapChain1,
        placement: OverlayPlacement,
    ) -> Result<(), String> {
        let raw = chain.as_raw() as usize;
        if self
            .layers
            .get(id)
            .is_none_or(|layer| layer.external != raw)
        {
            if let Some(old) = self.layers.remove(id) {
                unsafe {
                    let _ = self.root.RemoveVisual(&old.parent);
                }
            }
            let (parent, child, clip) = unsafe { self.visuals(chain)? };
            self.layers.insert(
                id.to_string(),
                Layer {
                    external: raw,
                    parent,
                    child,
                    clip,
                    swap_chain: chain.clone(),
                    target: None,
                    format: LayerFormat::Bgra,
                    size: (1, 1),
                    placement: None,
                },
            );
            self.dirty = true;
        }
        let layer = self.layers.get_mut(id).unwrap();
        if layer.placement != Some(placement) {
            unsafe { place(layer, placement) }
                .map_err(|error| format!("surface placement: {error}"))?;
            layer.placement = Some(placement);
            self.dirty = true;
        }
        Ok(())
    }

    /// The layer of spinner `id`, above the UI: `pixels` (premultiplied RGBA, `size`) in a
    /// composition surface, uploaded when `key` changes, turned by a DirectComposition
    /// animation of its rotation (one turn per `period_ms`, from `angle` degrees now) that DWM
    /// runs at the display's rate: the app presents nothing while it turns.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn set_spin(
        &mut self,
        context: &ID3D11DeviceContext,
        id: &str,
        key: u64,
        size: (u32, u32),
        pixels: &[u8],
        shown: &SpinPlacement,
        angle: f32,
    ) -> Result<(), String> {
        if self.spins.get(id).is_some_and(|spin| spin.size != size) {
            self.remove_spin(id);
        }
        if !self.spins.contains_key(id) {
            let spin = unsafe { self.create_spin(size)? };
            self.spins.insert(id.to_string(), spin);
            self.dirty = true;
        }
        let paused = self.spins_paused;
        let spin = self.spins.get_mut(id).unwrap();
        if spin.key != key {
            unsafe { upload_spin(context, &spin.surface, size, pixels)? };
            spin.key = key;
            self.dirty = true;
        }
        if spin.shown.as_ref() != Some(shown) {
            let [x0, y0, ..] = shown.placement.dest;
            let (rect, radii) = shown.placement.visible_or_window();
            unsafe {
                spin.translate.SetOffsetX2(x0).map_err(win)?;
                spin.translate.SetOffsetY2(y0).map_err(win)?;
                spin.rotate.SetCenterX2(shown.pivot[0] - x0).map_err(win)?;
                spin.rotate.SetCenterY2(shown.pivot[1] - y0).map_err(win)?;
                set_clip(&spin.clip, rect, radii)?;
            }
            // A new period starts the turn again from where it is.
            if spin
                .shown
                .as_ref()
                .is_some_and(|last| last.period_ms != shown.period_ms)
            {
                spin.turning = false;
            }
            spin.shown = Some(shown.clone());
            self.dirty = true;
        }
        if !paused && !spin.turning {
            unsafe { turn(&self.device, spin, angle, shown.period_ms)? };
            spin.turning = true;
            self.dirty = true;
        }
        Ok(())
    }

    unsafe fn create_spin(&self, size: (u32, u32)) -> Result<Spin, String> {
        use windows::Win32::Graphics::DirectComposition::IDCompositionTransform;
        use windows::Win32::Graphics::Dxgi::Common::DXGI_ALPHA_MODE_PREMULTIPLIED;
        unsafe {
            let device = &self.device;
            let surface = device
                .CreateSurface(
                    size.0,
                    size.1,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                )
                .map_err(|error| format!("spin surface: {}", win(error)))?;
            let rotate = device.CreateRotateTransform().map_err(win)?;
            let translate = device.CreateTranslateTransform().map_err(win)?;
            // Turned about its pivot in its own pixels, then put where it shows.
            let group = device
                .CreateTransformGroup(&[
                    Some(rotate.cast::<IDCompositionTransform>().map_err(win)?),
                    Some(translate.cast::<IDCompositionTransform>().map_err(win)?),
                ])
                .map_err(win)?;
            let parent = device.CreateVisual().map_err(win)?;
            let child = device.CreateVisual().map_err(win)?;
            child.SetContent(&surface).map_err(win)?;
            child
                .SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)
                .map_err(win)?;
            child.SetTransform(&group).map_err(win)?;
            parent
                .AddVisual(&child, true, None::<&IDCompositionVisual>)
                .map_err(win)?;
            let clip = device.CreateRectangleClip().map_err(win)?;
            parent.SetClip(&clip).map_err(win)?;
            self.root
                .AddVisual(&parent, true, &self.ui)
                .map_err(|error| format!("spin order: {}", win(error)))?;
            Ok(Spin {
                parent,
                clip,
                surface,
                rotate,
                translate,
                size,
                key: 0,
                shown: None,
                turning: false,
            })
        }
    }

    fn remove_spin(&mut self, id: &str) {
        if let Some(spin) = self.spins.remove(id) {
            unsafe {
                let _ = self.root.RemoveVisual(&spin.parent);
            }
            self.dirty = true;
        }
    }

    /// Drops the spinners this frame does not show (gone, hidden, scrolled out, or painted
    /// in the frame again): DWM stops turning them with the next commit.
    pub(crate) fn retain_spins<S: std::hash::BuildHasher>(
        &mut self,
        ids: &std::collections::HashSet<String, S>,
    ) {
        let gone: Vec<String> = self
            .spins
            .keys()
            .filter(|id| !ids.contains(*id))
            .cloned()
            .collect();
        for id in gone {
            self.remove_spin(&id);
        }
    }

    /// Holds every spinner still (`paused`: a minimized or hidden window, where nobody sees
    /// it turn) or turns them again, and commits at once: no UI frame comes for it.
    pub(crate) fn pause_spins(&mut self, paused: bool) -> Result<(), String> {
        if self.spins_paused == paused {
            return Ok(());
        }
        self.spins_paused = paused;
        // Layer changes a frame made wait for that frame's present: the pause goes with them.
        let pending = self.dirty;
        for spin in self.spins.values_mut() {
            if paused {
                unsafe { spin.rotate.SetAngle2(0.0) }.map_err(win)?;
                spin.turning = false;
            } else if let Some(period) = spin.shown.as_ref().map(|shown| shown.period_ms) {
                unsafe { turn(&self.device, spin, 0.0, period)? };
                spin.turning = true;
            }
        }
        if self.spins.is_empty() {
            return Ok(());
        }
        if pending {
            self.dirty = true;
            return Ok(());
        }
        unsafe { self.device.Commit() }.map_err(win)
    }

    /// Nothing composes here any more: no video, surface or spinner layer.
    pub(crate) fn is_empty(&self) -> bool {
        self.layers.is_empty() && self.spins.is_empty()
    }

    /// Spinners turning now (tests and `inspect`).
    pub(crate) fn turning_spins(&self) -> usize {
        self.spins.values().filter(|spin| spin.turning).count()
    }

    /// Drops the layers of videos not shown any more.
    pub(crate) fn retain<S: std::hash::BuildHasher>(
        &mut self,
        ids: &std::collections::HashSet<String, S>,
    ) {
        let gone: Vec<String> = self
            .layers
            .keys()
            .filter(|id| !ids.contains(*id))
            .cloned()
            .collect();
        for id in gone {
            if let Some(layer) = self.layers.remove(&id) {
                unsafe {
                    let _ = self.root.RemoveVisual(&layer.parent);
                }
                self.dirty = true;
            }
        }
    }

    /// Where video `id`'s next picture goes, if it has a layer.
    pub(crate) fn target(&self, id: &str) -> Result<Option<LayerTarget>, String> {
        let Some(layer) = self.layers.get(id) else {
            return Ok(None);
        };
        let back: ID3D11Texture2D = unsafe { layer.swap_chain.GetBuffer(0) }.map_err(win)?;
        Ok(Some(LayerTarget {
            format: layer.format,
            size: layer.size,
            back,
            view: layer.target.clone(),
        }))
    }

    /// Copies slice `slice` of an NV12 `texture` into the back buffer of an NV12 layer.
    pub(crate) fn copy_picture(
        context: &ID3D11DeviceContext,
        target: &LayerTarget,
        texture: &ID3D11Texture2D,
        slice: u32,
    ) {
        let region = D3D11_BOX {
            left: 0,
            top: 0,
            front: 0,
            right: target.size.0,
            bottom: target.size.1,
            back: 1,
        };
        unsafe {
            context.CopySubresourceRegion(&target.back, 0, 0, 0, 0, texture, slice, Some(&region))
        };
    }

    /// Shows the picture drawn or copied into video `id`'s back buffer.
    pub(crate) fn present(&self, id: &str) -> Result<(), String> {
        let Some(layer) = self.layers.get(id) else {
            return Ok(());
        };
        unsafe { layer.swap_chain.Present(0, DXGI_PRESENT(0)).ok() }.map_err(win)
    }

    /// Applies layer changes; called right after the UI frame is presented so both show together.
    pub(crate) fn commit(&mut self) -> Result<(), String> {
        if !self.dirty {
            return Ok(());
        }
        self.dirty = false;
        unsafe { self.device.Commit() }.map_err(win)
    }
}

/// Starts `spin`'s rotation at `angle` degrees, one turn per `period_ms`, repeating.
unsafe fn turn(
    device: &IDCompositionDevice,
    spin: &Spin,
    angle: f32,
    period_ms: f64,
) -> Result<(), String> {
    let period = (period_ms / 1000.0).max(0.001);
    unsafe {
        let animation = device.CreateAnimation().map_err(win)?;
        animation
            .AddCubic(0.0, angle, (360.0 / period) as f32, 0.0, 0.0)
            .map_err(win)?;
        animation.AddRepeat(period, period).map_err(win)?;
        spin.rotate.SetAngle(&animation).map_err(win)
    }
}

/// Copies premultiplied RGBA `pixels` into a BGRA composition surface.
unsafe fn upload_spin(
    context: &ID3D11DeviceContext,
    surface: &windows::Win32::Graphics::DirectComposition::IDCompositionSurface,
    size: (u32, u32),
    pixels: &[u8],
) -> Result<(), String> {
    let mut bgra = pixels.to_vec();
    for pixel in bgra.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let mut offset = windows::Win32::Foundation::POINT::default();
    unsafe {
        let texture: ID3D11Texture2D = surface
            .BeginDraw(None, &mut offset)
            .map_err(|error| format!("spin draw: {}", win(error)))?;
        let region = D3D11_BOX {
            left: offset.x as u32,
            top: offset.y as u32,
            front: 0,
            right: offset.x as u32 + size.0,
            bottom: offset.y as u32 + size.1,
            back: 1,
        };
        context.UpdateSubresource(
            &texture,
            0,
            Some(&region),
            bgra.as_ptr().cast(),
            size.0 * 4,
            0,
        );
        surface.EndDraw().map_err(win)
    }
}

unsafe fn set_clip(
    clip: &IDCompositionRectangleClip,
    rect: [f32; 4],
    radii: [f32; 4],
) -> Result<(), String> {
    unsafe {
        clip.SetLeft2(rect[0]).map_err(win)?;
        clip.SetTop2(rect[1]).map_err(win)?;
        clip.SetRight2(rect[2].max(rect[0])).map_err(win)?;
        clip.SetBottom2(rect[3].max(rect[1])).map_err(win)?;
        clip.SetTopLeftRadiusX2(radii[0]).map_err(win)?;
        clip.SetTopLeftRadiusY2(radii[0]).map_err(win)?;
        clip.SetTopRightRadiusX2(radii[1]).map_err(win)?;
        clip.SetTopRightRadiusY2(radii[1]).map_err(win)?;
        clip.SetBottomRightRadiusX2(radii[2]).map_err(win)?;
        clip.SetBottomRightRadiusY2(radii[2]).map_err(win)?;
        clip.SetBottomLeftRadiusX2(radii[3]).map_err(win)?;
        clip.SetBottomLeftRadiusY2(radii[3]).map_err(win)
    }
}

unsafe fn place(layer: &Layer, placement: OverlayPlacement) -> Result<(), String> {
    let (w, h) = (layer.size.0 as f32, layer.size.1 as f32);
    let [x0, y0, x1, y1] = placement.dest;
    // A surface's swap chain shows pixel for pixel, as in a SwapChainPanel.
    let (sx, sy) = if layer.external != 0 {
        (1.0, 1.0)
    } else {
        ((x1 - x0) / w, (y1 - y0) / h)
    };
    let matrix = windows_numerics::Matrix3x2 {
        M11: sx,
        M12: 0.0,
        M21: 0.0,
        M22: sy,
        M31: x0,
        M32: y0,
    };
    let (rect, radii) = placement.visible();
    unsafe {
        layer.child.SetTransform2(&matrix).map_err(win)?;
        let clip = &layer.clip;
        clip.SetLeft2(rect[0]).map_err(win)?;
        clip.SetTop2(rect[1]).map_err(win)?;
        clip.SetRight2(rect[2].max(rect[0])).map_err(win)?;
        clip.SetBottom2(rect[3].max(rect[1])).map_err(win)?;
        clip.SetTopLeftRadiusX2(radii[0]).map_err(win)?;
        clip.SetTopLeftRadiusY2(radii[0]).map_err(win)?;
        clip.SetTopRightRadiusX2(radii[1]).map_err(win)?;
        clip.SetTopRightRadiusY2(radii[1]).map_err(win)?;
        clip.SetBottomRightRadiusX2(radii[2]).map_err(win)?;
        clip.SetBottomRightRadiusY2(radii[2]).map_err(win)?;
        clip.SetBottomLeftRadiusX2(radii[3]).map_err(win)?;
        clip.SetBottomLeftRadiusY2(radii[3]).map_err(win)?;
    }
    Ok(())
}

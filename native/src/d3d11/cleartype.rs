//! ClearType text for the D3D11 renderer (`textRendering: "cleartype"`).
//!
//! DirectWrite rasterizes each glyph with Windows' own hinting and subpixel
//! filtering into RGBA atlas pages; `ps_cleartype` then blends every colour
//! channel with its own coverage (dual-source blending). Subpixel coverage needs an
//! opaque destination, so a transparent window keeps the grayscale path.

use std::collections::HashMap;

use vello::peniko::FontData;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC1_ALPHA, D3D11_BLEND_INV_SRC1_COLOR, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_RENDER_TARGET_BLEND_DESC,
    ID3D11BlendState, ID3D11Device, ID3D11PixelShader,
};

use super::{
    D3d11Graphics, GLYPH_ATLAS_SIZE, GlyphAtlas, GlyphEntry, GlyphKey, GlyphSynthesis,
    MAX_GLYPH_ATLASES, UnpagedGlyphs, create_glyph_atlas,
    dwrite_glyphs::{DWriteGlyphs, Mask},
    evict_glyph_page,
    text_rendering::cleartype_requested,
    union_masks, win_error,
};

/// DXBC of `ps_cleartype` in `shaders/ui.hlsl`, regenerated with the other shaders.
pub(super) const PIXEL_SHADER: &[u8] = include_bytes!("../shaders/cleartype.ps.dxbc");

struct Pipeline {
    shader: ID3D11PixelShader,
    blend: ID3D11BlendState,
    rasterizer: DWriteGlyphs,
    atlases: Vec<GlyphAtlas>,
    /// Glyphs on the pages.
    glyphs: HashMap<GlyphKey, GlyphEntry>,
    /// Blank glyphs, and `None` for ones DirectWrite could not draw (the grayscale path does).
    unpaged: UnpagedGlyphs<Option<GlyphEntry>>,
    exhausted: bool,
}

impl Pipeline {
    fn new(device: &ID3D11Device) -> Result<Self, String> {
        let mut shader = None;
        unsafe { device.CreatePixelShader(PIXEL_SHADER, None, Some(&mut shader)) }
            .map_err(win_error)?;
        Ok(Self {
            shader: shader.ok_or("ClearType pixel shader was not created")?,
            blend: create_blend(device)?,
            rasterizer: DWriteGlyphs::new()?,
            atlases: Vec::new(),
            glyphs: HashMap::new(),
            unpaged: UnpagedGlyphs::default(),
            exhausted: false,
        })
    }

    /// Room on a page, a new one while the budget allows. None when every page is full.
    fn allocate(
        &mut self,
        device: &ID3D11Device,
        width: u32,
        height: u32,
    ) -> Option<(usize, u32, u32)> {
        for (page, atlas) in self.atlases.iter_mut().enumerate() {
            if let Some((x, y)) = atlas.allocate(width + 1, height + 1) {
                return Some((page, x, y));
            }
        }
        if self.atlases.len() >= MAX_GLYPH_ATLASES {
            return None;
        }
        let mut atlas = create_glyph_atlas(device, GLYPH_ATLAS_SIZE, true).ok()?;
        let (x, y) = atlas.allocate(width + 1, height + 1)?;
        self.atlases.push(atlas);
        Some((self.atlases.len() - 1, x, y))
    }
}

#[derive(Default)]
pub(super) struct ClearType {
    pipeline: Option<Pipeline>,
    /// DirectWrite or the shader failed once: grayscale from then on.
    unavailable: bool,
    active: bool,
}

impl ClearType {
    /// Decides whether this frame (`frame`, `D3d11Graphics::glyph_frame`) draws ClearType.
    /// True when cached glyphs were dropped, so retained tiles must redraw.
    pub(super) fn begin_frame(
        &mut self,
        device: &ID3D11Device,
        transparent: bool,
        frame: u64,
    ) -> bool {
        self.active = !transparent && !self.unavailable && cleartype_requested();
        if self.active && self.pipeline.is_none() {
            match Pipeline::new(device) {
                Ok(pipeline) => self.pipeline = Some(pipeline),
                #[expect(clippy::print_stderr, reason = "fallback notice to the app's console")]
                Err(error) => {
                    eprintln!("Tarve: ClearType text unavailable, using grayscale: {error}");
                    self.unavailable = true;
                    self.active = false;
                }
            }
        }
        if let Some(pipeline) = &mut self.pipeline {
            pipeline.unpaged.prune(frame);
        }
        match &mut self.pipeline {
            Some(pipeline) if pipeline.exhausted => {
                pipeline.glyphs.clear();
                pipeline.atlases.clear();
                pipeline.exhausted = false;
                true
            }
            _ => false,
        }
    }

    pub(super) fn active(&self) -> bool {
        self.active
    }

    /// The shader and blend state ClearType draws use.
    pub(super) fn pipeline(&self) -> Option<(&ID3D11PixelShader, &ID3D11BlendState)> {
        self.pipeline
            .as_ref()
            .map(|pipeline| (&pipeline.shader, &pipeline.blend))
    }
}

impl D3d11Graphics {
    /// A glyph's ClearType mask in an atlas page. `None`: draw it in grayscale.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn cleartype_entry(
        &mut self,
        font: &FontData,
        font_size: f32,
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
            coords: 0,
            skew: synthesis.skew.to_bits(),
            bold: synthesis.bold.to_bits(),
        };
        let pipeline = self.cleartype.pipeline.as_mut()?;
        if let Some(entry) = pipeline.glyphs.get(&key) {
            if let Some(page) = entry.page {
                pipeline.atlases[page].last_used = self.glyph_frame;
            }
            return Some(entry.clone());
        }
        if let Some(entry) = pipeline.unpaged.get(&key, self.glyph_frame) {
            return entry;
        }
        self.glyph_rasterizations += 1;
        let (pen_x, pen_y) = (f32::from(subpixel_x) / 4.0, f32::from(subpixel_y) / 4.0);
        let Some(mut mask) = pipeline.rasterizer.rasterize(
            font,
            physical_size,
            glyph_id,
            pen_x,
            pen_y,
            synthesis.skew,
        ) else {
            pipeline.unpaged.insert(key, None, self.glyph_frame);
            return None;
        };
        // Faux bold: the second pass in the same mask, each colour channel covered once.
        if synthesis.bold > 0.0
            && let Some(second) = pipeline.rasterizer.rasterize(
                font,
                physical_size,
                glyph_id,
                pen_x + synthesis.bold,
                pen_y,
                synthesis.skew,
            )
        {
            let (left, top, width, height, rgba) = union_masks(
                (mask.left, mask.top, mask.width, mask.height, &mask.rgba),
                (
                    second.left,
                    second.top,
                    second.width,
                    second.height,
                    &second.rgba,
                ),
                4,
            );
            mask = Mask {
                left,
                top,
                width,
                height,
                rgba,
            };
        }
        if mask.width == 0 || mask.height == 0 {
            let entry = GlyphEntry {
                view: None,
                page: None,
                color: false,
                uv: [0.0; 4],
                left: mask.left,
                top: mask.top,
                width: 0,
                height: 0,
            };
            pipeline
                .unpaged
                .insert(key, Some(entry.clone()), self.glyph_frame);
            return Some(entry);
        }
        // Larger than a page: grayscale.
        if mask.width >= GLYPH_ATLAS_SIZE || mask.height >= GLYPH_ATLAS_SIZE {
            return None;
        }
        let mut placed = pipeline.allocate(&self.device, mask.width, mask.height);
        // Full: empty the page the frame can spare (as `allocate_glyph` does), unless one
        // try this frame found none.
        if placed.is_none()
            && !pipeline.exhausted
            && let Some(page) = evict_glyph_page(
                &self.context,
                &mut pipeline.atlases,
                |_| true,
                &self.commands,
                &mut self.previous,
            )
        {
            pipeline.glyphs.retain(|_, entry| entry.page != Some(page));
            self.tile_hashes.clear();
            self.texture_epoch += 1;
            placed = pipeline.atlases[page]
                .allocate(mask.width + 1, mask.height + 1)
                .map(|(x, y)| (page, x, y));
        }
        let Some((page, x, y)) = placed else {
            // Grayscale for the rest of the frame, a fresh atlas next frame.
            pipeline.exhausted = true;
            return None;
        };
        let atlas = &mut pipeline.atlases[page];
        atlas.upload(&self.context, x, y, mask.width, mask.height, &mask.rgba);
        atlas.last_used = self.glyph_frame;
        let size = GLYPH_ATLAS_SIZE as f32;
        let entry = GlyphEntry {
            view: Some(atlas.view.clone()),
            page: Some(page),
            color: false,
            uv: [
                x as f32 / size,
                y as f32 / size,
                (x + mask.width) as f32 / size,
                (y + mask.height) as f32 / size,
            ],
            left: mask.left,
            top: mask.top,
            width: mask.width,
            height: mask.height,
        };
        pipeline.glyphs.insert(key, entry.clone());
        Some(entry)
    }
}

/// result = text × coverage + destination × (1 − coverage), per colour channel:
/// the pixel shader's second output carries the coverage.
fn create_blend(device: &ID3D11Device) -> Result<ID3D11BlendState, String> {
    let mut targets = [D3D11_RENDER_TARGET_BLEND_DESC::default(); 8];
    targets[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(),
        SrcBlend: D3D11_BLEND_ONE,
        DestBlend: D3D11_BLEND_INV_SRC1_COLOR,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: D3D11_BLEND_INV_SRC1_ALPHA,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let desc = D3D11_BLEND_DESC {
        AlphaToCoverageEnable: false.into(),
        IndependentBlendEnable: false.into(),
        RenderTarget: targets,
    };
    let mut state = None;
    unsafe { device.CreateBlendState(&desc, Some(&mut state)) }.map_err(win_error)?;
    state.ok_or_else(|| "ClearType blend state was not created".into())
}

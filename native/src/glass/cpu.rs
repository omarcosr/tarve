//! Glass on the CPU renderer, composited straight into the frame: what lies before the first
//! glass box is rasterized, each surface shaded from those pixels (read at the plan's lower
//! resolution, blurred, bent, tinted, lit) is blended in at the device's resolution, and what
//! comes after is rasterized on its own and laid over. A surface the frame is captured again
//! for (`DisplayList::glass_captures`) is shaded from the frame as painted up to that capture,
//! earlier glass included, and drawn with what is laid over, where its first box is painted:
//! inside the layers around it, which composite what they hold as one group.
use super::{GlassPlan, GlassSurface, rim_light, shade};
use crate::cpu_display::{DisplayList, GlassImage, ShadowCache};
use crate::paint::PaintGradient;
use rayon::prelude::*;
use std::ops::Range;
use std::sync::Arc;
use vello::kurbo::{Affine, Point, Rect};
use vello::peniko::{Color, ImageAlphaType};
use vello_common::pixmap::PixelMetadata;
use vello_cpu::{Pixmap, PixmapMut, RenderContext, Resources};

/// A CSS `mask-image` open around a glass box (`PaintTarget::push_mask`). The glass is
/// composited outside the layers the mask is painted in, so it applies the mask itself: the
/// gradient's alpha inside the mask's rect, as the mask keeps the box's other paint.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GlassMask {
    /// Device pixels to the mask's coordinates.
    to_local: Affine,
    /// Device pixels per unit along the mask's x and y axes.
    scale: [f64; 2],
    rect: Rect,
    gradient: PaintGradient,
}

impl GlassMask {
    pub(crate) fn new(transform: Affine, rect: Rect, gradient: &PaintGradient) -> Self {
        let [a, b, c, d, _, _] = transform.as_coeffs();
        Self {
            to_local: transform.inverse(),
            scale: [a.hypot(b), c.hypot(d)],
            rect,
            gradient: gradient.clone(),
        }
    }

    /// Its alpha at device point `p`, the rect's edge antialiased.
    fn alpha(&self, p: [f32; 2]) -> f32 {
        let local = self.to_local * Point::new(f64::from(p[0]), f64::from(p[1]));
        let centre = self.rect.center();
        let outside = (((local.x - centre.x).abs() - self.rect.width() / 2.0) * self.scale[0])
            .max(((local.y - centre.y).abs() - self.rect.height() / 2.0) * self.scale[1]);
        let coverage = (0.5 - outside).clamp(0.0, 1.0) as f32;
        // Not a number where the transform has no inverse: nothing shows, as in a layer.
        if coverage.is_nan() || coverage <= 0.0 {
            return 0.0;
        }
        coverage * self.gradient.sample(local).components[3]
    }
}

/// The masks around surface `surface` (`masks`: each with the glass calls it holds). Boxes
/// under different masks do not merge (`isolate_masked`): those around its first box.
fn surface_masks<'a>(
    masks: &'a [(Range<usize>, GlassMask)],
    plan: &GlassPlan,
    surface: usize,
) -> Vec<&'a GlassMask> {
    if masks.is_empty() {
        return Vec::new();
    }
    let Some(call) = plan.first_of.iter().position(|of| *of == Some(surface)) else {
        return Vec::new();
    };
    masks
        .iter()
        .filter(|(calls, _)| calls.contains(&call))
        .map(|(_, mask)| mask)
        .collect()
}

/// The last frame's glass, and what it was drawn from: the frame up to its first glass box with
/// the surfaces shaded from there composited, and the images of the surfaces after later
/// captures. A frame whose glass is shaded from the same paint (`DisplayList::backdrop_ops`),
/// with the same glass and background, gets the same pixels: they are copied instead of drawn
/// and shaded again (a slider dragged on a glass card changes only what is painted over the
/// glass). Per raster thread.
struct GlassBackdrop {
    ops: Vec<(u64, Rect)>,
    plan: GlassPlan,
    masks: Vec<(Range<usize>, GlassMask)>,
    size: (u32, u32),
    under: [u8; 4],
    opaque: bool,
    pixels: Vec<u8>,
    images: Vec<GlassImage>,
}

thread_local! {
    static BACKDROP: std::cell::RefCell<Option<GlassBackdrop>> = const { std::cell::RefCell::new(None) };
}

/// Forgets the cached backdrop (tests and the probe measure the uncached path with it).
#[cfg(test)]
pub(crate) fn forget_backdrop() {
    BACKDROP.with(|cell| cell.borrow_mut().take());
}

#[cfg(test)]
thread_local! {
    static REUSED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Frames on this thread that reused the cached backdrop.
#[cfg(test)]
pub(crate) fn reused_backdrops() -> usize {
    REUSED.with(std::cell::Cell::get)
}

/// Rasterizes a whole frame with glass into `bytes` (premultiplied RGBA, `width` Ã— `height`).
/// False, with nothing drawn, when the frame has no glass on screen.
#[allow(clippy::too_many_arguments)]
pub(crate) fn rasterize(
    context: &mut RenderContext,
    resources: &mut Resources,
    list: &DisplayList,
    bytes: &mut [u8],
    (width, height): (u16, u16),
    mut shadows: Option<&mut ShadowCache>,
    background: Color,
    opaque: bool,
    device_scale: f64,
    scratch: &mut Vec<u8>,
) -> bool {
    if !list.has_glass() {
        BACKDROP.with(|cell| cell.borrow_mut().take());
        return false;
    }
    let size = (u32::from(width), u32::from(height));
    let Some(plan) = list.glass_plan(size, super::cpu_scale(device_scale)) else {
        BACKDROP.with(|cell| cell.borrow_mut().take());
        return false;
    };
    let frame = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let rgba = background.to_rgba8();
    let under8 = [rgba.r, rgba.g, rgba.b, rgba.a];
    let mut ops = Vec::new();
    list.backdrop_ops(&plan, &mut ops);
    let masks = list.glass_masks();
    let reused = BACKDROP.with(|cell| {
        let cached = cell.borrow();
        let Some(cached) = cached.as_ref().filter(|cached| {
            cached.size == size
                && cached.opaque == opaque
                && cached.under == under8
                && cached.pixels.len() == bytes.len()
                && cached.ops == ops
                && cached.plan == plan
                && cached.masks == masks
        }) else {
            return false;
        };
        bytes.copy_from_slice(&cached.pixels);
        #[cfg(test)]
        REUSED.with(|count| count.set(count.get() + 1));
        true
    });
    if !reused {
        let captures = list.glass_captures();
        context.reset_and_resize(width, height);
        if opaque {
            context.set_transform(vello::kurbo::Affine::IDENTITY);
            context.set_paint(background.with_alpha(1.0));
            context.fill_rect(&frame);
        }
        let first = captures.first().map_or(0, |&(_, op)| op);
        list.replay_around_glass(
            context,
            resources,
            frame,
            shadows.as_deref_mut(),
            0..first,
            &[],
        );
        context.flush();
        if let Some(pixmap) = PixmapMut::new(width, height, bytes) {
            context.render(pixmap, resources);
        }
        let under = [rgba.r, rgba.g, rgba.b].map(|c| f32::from(c) / 255.0);
        // The surfaces shaded from the first capture are blended straight in.
        let later = captures
            .get(1)
            .map_or(plan.first_of.len(), |&(call, _)| call);
        let mut clip = Vec::new();
        for (call, surface) in plan.first_of[..later].iter().enumerate() {
            let Some(index) = *surface else {
                continue;
            };
            let surface = &plan.surfaces[index];
            match kept(
                context, resources, list, &plan, call, index, frame, &mut clip,
            ) {
                None => composite_surface(&plan, surface, bytes, size, under, |_| 1.0),
                Some(kept) => {
                    composite_surface(&plan, surface, bytes, size, under, |p| kept.alpha(p));
                }
            }
        }
        BACKDROP.with(|cell| {
            let mut cell = cell.borrow_mut();
            let (mut pixels, mut images) = cell
                .take()
                .map(|old| (old.pixels, old.images))
                .unwrap_or_default();
            pixels.clear();
            pixels.extend_from_slice(bytes);
            images.clear();
            if captures.len() > 1 {
                let changed = later_surfaces(
                    context,
                    resources,
                    list,
                    &plan,
                    bytes,
                    (width, height),
                    shadows.as_deref_mut(),
                    under,
                    scratch,
                    &mut images,
                );
                // The frame is drawn over the first capture's pixels.
                restore(bytes, &pixels, usize::from(width) * 4, changed);
            }
            *cell = Some(GlassBackdrop {
                ops,
                plan,
                masks: masks.to_vec(),
                size,
                under: under8,
                opaque,
                pixels,
                images,
            });
        });
    }
    context.reset_and_resize(width, height);
    let over = list.first_glass()..list.len();
    let drawn = BACKDROP.with(|cell| {
        let cached = cell.borrow();
        let images = cached.as_ref().map_or(&[][..], |cached| &cached.images[..]);
        list.replay_around_glass(context, resources, frame, shadows, over, images)
    });
    if !drawn {
        return true;
    }
    context.flush();
    scratch.clear();
    scratch.resize(bytes.len(), 0);
    if let Some(pixmap) = PixmapMut::new(width, height, scratch) {
        context.render(pixmap, resources);
    }
    blend_over(bytes, scratch, usize::from(width) * 4);
    true
}

/// Whether the cached backdrop is this frame's: the paint its glass is shaded from
/// (`DisplayList::backdrop_ops`), its glass, size and background are those it was drawn from.
/// Then a region of the frame can be drawn alone (`rasterize_region`): what changed reaches no
/// glass shaded after it.
pub(crate) fn backdrop_reusable(
    list: &DisplayList,
    size: (u32, u32),
    background: Color,
    opaque: bool,
    device_scale: f64,
) -> bool {
    if !list.has_glass() {
        return false;
    }
    let Some(plan) = list.glass_plan(size, super::cpu_scale(device_scale)) else {
        return false;
    };
    let rgba = background.to_rgba8();
    let mut ops = Vec::new();
    list.backdrop_ops(&plan, &mut ops);
    BACKDROP.with(|cell| {
        cell.borrow().as_ref().is_some_and(|cached| {
            cached.size == size
                && cached.opaque == opaque
                && cached.under == [rgba.r, rgba.g, rgba.b, rgba.a]
                && cached.ops == ops
                && cached.plan == plan
                && cached.masks == list.glass_masks()
        })
    })
}

/// Draws `raster` (device pixels inside the frame) of a frame whose backdrop is cached
/// (`backdrop_reusable`) into `out` (premultiplied RGBA, the raster's size): the cached
/// backdrop's pixels there with what is painted from the first glass box on laid on them, the
/// cached images of later surfaces with it, as `rasterize` draws them for the whole frame.
/// False, with nothing drawn, without a cached backdrop.
pub(crate) fn rasterize_region(
    context: &mut RenderContext,
    resources: &mut Resources,
    list: &DisplayList,
    out: &mut Vec<u8>,
    raster: Rect,
    shadows: Option<&mut ShadowCache>,
) -> bool {
    let (x0, y0) = (raster.x0 as usize, raster.y0 as usize);
    let (width, height) = (raster.width() as usize, raster.height() as usize);
    let copied = BACKDROP.with(|cell| {
        let cached = cell.borrow();
        let Some(cached) = cached.as_ref() else {
            return false;
        };
        let frame_row = cached.size.0 as usize * 4;
        if x0 + width > cached.size.0 as usize || y0 + height > cached.size.1 as usize {
            return false;
        }
        out.clear();
        out.reserve(width * height * 4);
        for y in y0..y0 + height {
            out.extend_from_slice(
                &cached.pixels[y * frame_row + x0 * 4..y * frame_row + (x0 + width) * 4],
            );
        }
        true
    });
    if !copied {
        return false;
    }
    context.reset_and_resize(width as u16, height as u16);
    let over = list.first_glass()..list.len();
    let drawn = BACKDROP.with(|cell| {
        let cached = cell.borrow();
        let images = cached.as_ref().map_or(&[][..], |cached| &cached.images[..]);
        list.replay_around_glass(context, resources, raster, shadows, over, images)
    });
    if !drawn {
        return true;
    }
    context.flush();
    OVER.with(|scratch| {
        let mut scratch = scratch.borrow_mut();
        scratch.clear();
        scratch.resize(out.len(), 0);
        if let Some(pixmap) = PixmapMut::new(width as u16, height as u16, &mut scratch) {
            context.render(pixmap, resources);
        }
        blend_over(out, &scratch, width * 4);
    });
    true
}

thread_local! {
    /// What `rasterize_region` paints over the glass, before it is blended in.
    static OVER: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Lays premultiplied `over` on `bytes` (same size, `row` bytes a row).
fn blend_over(bytes: &mut [u8], over: &[u8], row: usize) {
    par_rows(bytes, row, |y, line| {
        blend_line(line, &over[y * row..(y + 1) * row]);
    });
}

/// Lays premultiplied `over` on `line` (as many pixels).
fn blend_line(line: &mut [u8], over: &[u8]) {
    for (dst, src) in line
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(over.as_chunks::<4>().0)
    {
        match src[3] {
            0 => {}
            255 => dst.copy_from_slice(src),
            a => {
                let keep = u16::from(255 - a);
                for c in 0..4 {
                    dst[c] =
                        (u16::from(src[c]) + (u16::from(dst[c]) * keep + 127) / 255).min(255) as u8;
                }
            }
        }
    }
}

/// Lays what the ops of `range` paint over `bytes` (the whole frame, premultiplied RGBA),
/// rasterized only where they paint: the whole device pixels drawn, if any.
#[allow(clippy::too_many_arguments)]
fn draw_over(
    context: &mut RenderContext,
    resources: &mut Resources,
    list: &DisplayList,
    bytes: &mut [u8],
    (width, height): (u16, u16),
    shadows: Option<&mut ShadowCache>,
    range: Range<usize>,
    scratch: &mut Vec<u8>,
) -> Option<Rect> {
    let frame = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let region = frame_pixels(list.painted_bounds(range.clone())?, frame);
    if region.area() <= 0.0 {
        return None;
    }
    // As for a region of a frame (cpu_raster.rs): what enters from the left accumulates its
    // coverage as in the whole frame only with a margin there, left out after.
    let margin = region.x0.min(16.0);
    let raster = Rect::new(region.x0 - margin, region.y0, region.x1, region.y1);
    let (raster_width, rows) = (raster.width() as usize, raster.height() as usize);
    context.reset_and_resize(raster_width as u16, rows as u16);
    if !list.replay_around_glass(context, resources, raster, shadows, range, &[]) {
        return None;
    }
    context.flush();
    scratch.clear();
    scratch.resize(raster_width * rows * 4, 0);
    if let Some(pixmap) = PixmapMut::new(raster_width as u16, rows as u16, scratch) {
        context.render(pixmap, resources);
    }
    let (x0, y0, margin) = (region.x0 as usize, region.y0 as usize, margin as usize);
    let frame_row = usize::from(width) * 4;
    let span = (raster_width - margin) * 4;
    let over: &[u8] = scratch;
    par_rows(
        &mut bytes[y0 * frame_row..(y0 + rows) * frame_row],
        frame_row,
        |y, line| {
            let start = (y * raster_width + margin) * 4;
            blend_line(&mut line[x0 * 4..x0 * 4 + span], &over[start..start + span]);
        },
    );
    Some(region)
}

/// The whole device pixels `rect` touches inside `frame` (empty when it lies outside it).
fn frame_pixels(rect: Rect, frame: Rect) -> Rect {
    Rect::new(
        rect.x0.floor(),
        rect.y0.floor(),
        rect.x1.ceil(),
        rect.y1.ceil(),
    )
    .intersect(frame)
}

/// Copies whole device pixels `rect` of `from` back into `bytes` (frames of `row` bytes a row).
fn restore(bytes: &mut [u8], from: &[u8], row: usize, rect: Option<Rect>) {
    let Some(rect) = rect else {
        return;
    };
    let (x0, x1) = (rect.x0 as usize * 4, rect.x1 as usize * 4);
    for y in rect.y0 as usize..rect.y1 as usize {
        bytes[y * row + x0..y * row + x1].copy_from_slice(&from[y * row + x0..y * row + x1]);
    }
}

/// What a surface composited outside the layers around its first box keeps of them: the
/// clips' coverage over the device pixels it paints, and the masks' alpha.
struct Kept<'a> {
    masks: Vec<&'a GlassMask>,
    /// The clips' coverage over whole device pixels, as premultiplied RGBA rows.
    clip: Option<(Rect, &'a [u8])>,
}

impl Kept<'_> {
    /// What is kept at device point `p`, inside the pixels the surface paints.
    fn alpha(&self, p: [f32; 2]) -> f32 {
        let clipped = self.clip.map_or(1.0, |(region, clip)| {
            let (x, y) = (p[0] as usize, p[1] as usize);
            let (x, y) = (x - region.x0 as usize, y - region.y0 as usize);
            f32::from(clip[(y * region.width() as usize + x) * 4 + 3]) / 255.0
        });
        clipped * self.masks.iter().map(|mask| mask.alpha(p)).product::<f32>()
    }
}

/// What surface `surface` of `plan`, started by glass call `call`, keeps of the layers around
/// that box (`clip` holds the clips' coverage). None when no clip or mask holds it.
#[allow(clippy::too_many_arguments)]
fn kept<'a>(
    context: &mut RenderContext,
    resources: &mut Resources,
    list: &'a DisplayList,
    plan: &GlassPlan,
    call: usize,
    surface: usize,
    frame: Rect,
    clip: &'a mut Vec<u8>,
) -> Option<Kept<'a>> {
    let masks = surface_masks(list.glass_masks(), plan, surface);
    let region = frame_pixels(plan.surfaces[surface].bounds, frame);
    let clipped = region.area() > 0.0 && list.glass_clip(context, resources, call, region, clip);
    if masks.is_empty() && !clipped {
        return None;
    }
    let clip: &'a [u8] = clip;
    Some(Kept {
        masks,
        clip: clipped.then_some((region, clip)),
    })
}

/// Shades the surfaces of `plan` after the frame's later captures (`DisplayList::glass_captures`)
/// into `images`. `bytes` holds the frame up to its first glass box with the surfaces shaded
/// from there: before each later capture what was painted since the one before is laid over it,
/// as is each surface once shaded, so a later one shows it. The device pixels of `bytes`
/// changed, if any.
#[allow(clippy::too_many_arguments)]
fn later_surfaces(
    context: &mut RenderContext,
    resources: &mut Resources,
    list: &DisplayList,
    plan: &GlassPlan,
    bytes: &mut [u8],
    (width, height): (u16, u16),
    mut shadows: Option<&mut ShadowCache>,
    under: [f32; 3],
    scratch: &mut Vec<u8>,
    images: &mut Vec<GlassImage>,
) -> Option<Rect> {
    let captures = list.glass_captures();
    let size = (u32::from(width), u32::from(height));
    let frame = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));
    let mut changed: Option<Rect> = None;
    let mut grow = |rect: Rect| changed = Some(changed.map_or(rect, |all| all.union(rect)));
    let mut clip = Vec::new();
    let mut stage = 0;
    for (call, surface) in plan.first_of.iter().enumerate().skip(captures[1].0) {
        let Some(index) = *surface else {
            continue;
        };
        while captures.get(stage + 1).is_some_and(|&(at, _)| at <= call) {
            stage += 1;
            if let Some(drawn) = draw_over(
                context,
                resources,
                list,
                bytes,
                (width, height),
                shadows.as_deref_mut(),
                captures[stage - 1].1..captures[stage].1,
                scratch,
            ) {
                grow(drawn);
            }
        }
        let surface = &plan.surfaces[index];
        let Some((rect, pixels)) = surface_image(plan, surface, bytes, size, under) else {
            continue;
        };
        let opacity = surface.opacity;
        match kept(
            context, resources, list, plan, call, index, frame, &mut clip,
        ) {
            None => blend_image(bytes, size, rect, &pixels, |_| opacity),
            Some(kept) => blend_image(bytes, size, rect, &pixels, |p| opacity * kept.alpha(p)),
        }
        grow(rect);
        let metadata = PixelMetadata::new(ImageAlphaType::AlphaPremultiplied, true);
        let (columns, rows) = (rect.width() as u16, rect.height() as u16);
        images.push(GlassImage {
            call,
            rect,
            pixmap: Arc::new(Pixmap::from_parts(pixels, columns, rows, metadata)),
        });
    }
    changed
}

/// Lays premultiplied `image` (over whole device pixels `rect` of a frame of `size`) on
/// `bytes`, by `alpha` at each device pixel's centre.
fn blend_image(
    bytes: &mut [u8],
    size: (u32, u32),
    rect: Rect,
    image: &[u8],
    alpha: impl Fn([f32; 2]) -> f32 + Sync,
) {
    let (x0, y0) = (rect.x0 as usize, rect.y0 as usize);
    let (columns, rows) = (rect.width() as usize, rect.height() as usize);
    let row = size.0 as usize * 4;
    par_rows(&mut bytes[y0 * row..(y0 + rows) * row], row, |y, line| {
        let py = (y0 + y) as f32 + 0.5;
        let source = &image[y * columns * 4..(y + 1) * columns * 4];
        let pixels = line[x0 * 4..(x0 + columns) * 4]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(source.as_chunks::<4>().0);
        for (x, (dst, src)) in pixels.enumerate() {
            if src[3] == 0 {
                continue;
            }
            let a = alpha([(x0 + x) as f32 + 0.5, py]);
            if a <= 0.0 {
                continue;
            }
            let keep = 1.0 - a * f32::from(src[3]) / 255.0;
            for c in 0..4 {
                dst[c] = (f32::from(src[c]) * a + f32::from(dst[c]) * keep + 0.5) as u8;
            }
        }
    });
}

/// Runs `row` for every row of `out` (`width` items each) on rayon's pool: its threads
/// are kept, where starting threads for every stage of every surface cost more than a small
/// surface's rows. Each row is computed alone, so the result does not depend on the split.
fn par_rows<T: Send>(out: &mut [T], width: usize, row: impl Fn(usize, &mut [T]) + Sync) {
    if width == 0 || out.is_empty() {
        return;
    }
    out.par_chunks_mut(width)
        .enumerate()
        .for_each(|(y, line)| row(y, line));
}

/// Pixels at a plan's resolution over a surface's reach.
#[derive(Clone, Copy)]
struct Grid {
    w: usize,
    h: usize,
    origin: [f32; 2],
    k: f32,
}

impl Grid {
    /// `buffer` (on this grid) at device point `q`, bilinearly.
    fn sample(&self, buffer: &[[f32; 3]], q: [f32; 2]) -> [f32; 3] {
        let (w, h) = (self.w, self.h);
        let fx = ((q[0] - self.origin[0]) * self.k - 0.5).clamp(0.0, (w - 1) as f32);
        let fy = ((q[1] - self.origin[1]) * self.k - 0.5).clamp(0.0, (h - 1) as f32);
        let (x0, y0) = (fx as usize, fy as usize);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
        [0, 1, 2].map(|c| {
            let top = buffer[y0 * w + x0][c] * (1.0 - tx) + buffer[y0 * w + x1][c] * tx;
            let bottom = buffer[y1 * w + x0][c] * (1.0 - tx) + buffer[y1 * w + x1][c] * tx;
            top * (1.0 - ty) + bottom * ty
        })
    }
}

/// A surface's glass colour at the plan's resolution.
struct Shaded {
    colours: Vec<[f32; 3]>,
    grid: Grid,
}

impl Shaded {
    /// The glass's colour at device pixel `p`, its rim lit outside the middle of its box.
    fn colour(&self, surface: &GlassSurface, p: [f32; 2], inside: bool) -> [f32; 3] {
        let color = self.grid.sample(&self.colours, p);
        if inside {
            return color;
        }
        let rim = rim_light(surface, p);
        color.map(|c| c + rim)
    }
}

/// The middle of `surface`'s first box: where it covers whole pixels and shows no rim.
fn inner_box(surface: &GlassSurface) -> [f32; 4] {
    let s0 = surface.shapes[0];
    [
        s0[0] - s0[2] + s0[4] + 1.0,
        s0[1] - s0[3] + s0[4] + 1.0,
        s0[0] + s0[2] - s0[4] - 1.0,
        s0[1] + s0[3] - s0[4] - 1.0,
    ]
}

/// How much of device pixel `p` `surface` covers, and whether `p` lies in the middle of its
/// box (`inner`, `inner_box`).
fn coverage(surface: &GlassSurface, inner: &[f32; 4], p: [f32; 2]) -> (f32, bool) {
    let s0 = surface.shapes[0];
    let inside = !surface.merged
        && (p[0] > inner[0] && p[0] < inner[2] || p[1] > inner[1] && p[1] < inner[3])
        && (p[0] - s0[0]).abs() < s0[2] - 1.0
        && (p[1] - s0[1]).abs() < s0[3] - 1.0;
    let coverage = if inside {
        1.0
    } else if surface.merged {
        (0.5 - super::sd_glass(surface, [p[0] - s0[0], p[1] - s0[1]])).clamp(0.0, 1.0)
    } else {
        (0.5 - super::sd_round_rect([p[0] - s0[0], p[1] - s0[1]], [s0[2], s0[3]], s0[4]))
            .clamp(0.0, 1.0)
    };
    (coverage, inside)
}

/// Shades `surface` from the pixels already in `bytes` and blends it in, by `mask`'s alpha at
/// each device pixel's centre.
fn composite_surface(
    plan: &GlassPlan,
    surface: &GlassSurface,
    bytes: &mut [u8],
    size: (u32, u32),
    under: [f32; 3],
    mask: impl Fn([f32; 2]) -> f32 + Sync,
) {
    let shaded = shade_surface(plan, surface, bytes, size, under);
    // Blended in at the device's resolution, with an exact edge.
    let (fw, fh) = (size.0 as usize, size.1 as usize);
    let bounds = surface
        .bounds
        .intersect(Rect::new(0.0, 0.0, fw as f64, fh as f64));
    if bounds.area() <= 0.0 {
        return;
    }
    let (x0, y0) = (bounds.x0.floor() as usize, bounds.y0.floor() as usize);
    let (x1, y1) = (
        (bounds.x1.ceil() as usize).min(fw),
        (bounds.y1.ceil() as usize).min(fh),
    );
    let inner = inner_box(surface);
    let opacity = surface.opacity * surface.cover();
    let row = fw * 4;
    let rows = &mut bytes[y0 * row..y1 * row];
    par_rows(rows, row, |y, line| {
        let py = (y0 + y) as f32 + 0.5;
        for x in x0..x1 {
            let p = [x as f32 + 0.5, py];
            let (coverage, inside) = coverage(surface, &inner, p);
            let a = coverage * opacity;
            if a <= 0.0 {
                continue;
            }
            let a = a * mask(p);
            if a <= 0.0 {
                continue;
            }
            let color = shaded.colour(surface, p, inside);
            let dst = &mut line[x * 4..x * 4 + 4];
            for c in 0..3 {
                let value = color[c].clamp(0.0, 1.0) * 255.0 * a + f32::from(dst[c]) * (1.0 - a);
                dst[c] = (value + 0.5) as u8;
            }
            dst[3] = (255.0 * a + f32::from(dst[3]) * (1.0 - a) + 0.5) as u8;
        }
    });
}

/// `surface` shaded from the pixels in `bytes` (a frame of `size`), as premultiplied pixels
/// over the whole device pixels it paints in the frame, by its coverage and `cover` alone: drawn
/// inside the layers around its first box, they apply their clips, masks and opacity.
fn surface_image(
    plan: &GlassPlan,
    surface: &GlassSurface,
    bytes: &[u8],
    size: (u32, u32),
    under: [f32; 3],
) -> Option<(Rect, Vec<u8>)> {
    let frame = Rect::new(0.0, 0.0, f64::from(size.0), f64::from(size.1));
    let region = frame_pixels(surface.bounds, frame);
    if region.area() <= 0.0 {
        return None;
    }
    let shaded = shade_surface(plan, surface, bytes, size, under);
    let inner = inner_box(surface);
    let cover = surface.cover();
    let (x0, y0) = (region.x0 as usize, region.y0 as usize);
    let columns = region.width() as usize;
    let mut pixels = vec![0_u8; columns * region.height() as usize * 4];
    par_rows(&mut pixels, columns * 4, |y, line| {
        let py = (y0 + y) as f32 + 0.5;
        for (x, dst) in line.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let p = [(x0 + x) as f32 + 0.5, py];
            let (coverage, inside) = coverage(surface, &inner, p);
            let coverage = coverage * cover;
            if coverage <= 0.0 {
                continue;
            }
            let color = shaded.colour(surface, p, inside);
            for c in 0..3 {
                dst[c] = (color[c].clamp(0.0, 1.0) * 255.0 * coverage + 0.5) as u8;
            }
            dst[3] = (255.0 * coverage + 0.5) as u8;
        }
    });
    Some((region, pixels))
}

/// `surface`'s glass shaded from the pixels in `bytes` (a frame of `size`, over `under`) at
/// the plan's resolution: blurred, bent, tinted and lit.
fn shade_surface(
    plan: &GlassPlan,
    surface: &GlassSurface,
    bytes: &[u8],
    size: (u32, u32),
    under: [f32; 3],
) -> Shaded {
    let k = plan.k as f32;
    let (fw, fh) = (size.0 as usize, size.1 as usize);
    let w = (surface.slot[2] - surface.slot[0]) as usize;
    let h = (surface.slot[3] - surface.slot[1]) as usize;
    let (rx, ry) = (surface.reach.x0 as f32, surface.reach.y0 as f32);
    let grid = Grid {
        w,
        h,
        origin: [rx, ry],
        k,
    };
    // The backdrop at the plan's resolution: each low pixel averages four device pixels.
    let mut low = vec![[0.0_f32; 3]; w * h];
    {
        let source: &[u8] = bytes;
        let read = |x: f32, y: f32| {
            let (x, y) = ((x as usize).min(fw - 1), (y as usize).min(fh - 1));
            let p = &source[(y * fw + x) * 4..][..4];
            let keep = 1.0 - f32::from(p[3]) / 255.0;
            [0, 1, 2].map(|c| f32::from(p[c]) / 255.0 + under[c] * keep)
        };
        let step = 0.25 / k;
        // `backdrop-filter` colour functions written before its blur recolour the pixels it blurs.
        let before = surface.colors.before_blur();
        par_rows(&mut low, w, |y, line| {
            for (x, out) in line.iter_mut().enumerate() {
                let (cx, cy) = (rx + (x as f32 + 0.5) / k, ry + (y as f32 + 0.5) / k);
                let mut sum = [0.0; 3];
                for (dx, dy) in [(-step, -step), (step, -step), (-step, step), (step, step)] {
                    let p = read((cx + dx).max(0.0), (cy + dy).max(0.0));
                    let p = super::backdrop_colors(before, p);
                    for c in 0..3 {
                        sum[c] += p[c] * 0.25;
                    }
                }
                *out = sum;
            }
        });
    }
    blur(&mut low, w, h, surface.params[0] * k);
    let mut colours = vec![[0.0_f32; 3]; w * h];
    par_rows(&mut colours, w, |y, line| {
        for (x, out) in line.iter_mut().enumerate() {
            let device = [rx + (x as f32 + 0.5) / k, ry + (y as f32 + 0.5) / k];
            let [r, g, b, _] = shade(surface, device, k, |q| grid.sample(&low, q));
            *out = [r, g, b];
        }
    });
    Shaded { colours, grid }
}

/// A gaussian of `sigma` pixels, as three box blurs (horizontal and vertical each).
fn blur(pixels: &mut [[f32; 3]], w: usize, h: usize, sigma: f32) {
    if sigma < 0.5 || w == 0 || h == 0 {
        return;
    }
    let radius = ((((12.0 * sigma * sigma / 3.0) + 1.0).sqrt() - 1.0) / 2.0)
        .round()
        .max(1.0) as usize;
    // Rows and columns on the pool; a column is blurred as a row of the transposed buffer.
    // Each line goes through `box_line` as before, so the pixels are the same.
    let mut columns = vec![[0.0_f32; 3]; w * h];
    for _ in 0..3 {
        pixels.par_chunks_mut(w).for_each_init(
            || vec![[0.0_f32; 3]; w],
            |scratch, line| box_line(line, scratch, radius),
        );
        let source: &[[f32; 3]] = pixels;
        columns.par_chunks_mut(h).enumerate().for_each_init(
            || vec![[0.0_f32; 3]; h],
            |scratch, (x, column)| {
                for (y, value) in column.iter_mut().enumerate() {
                    *value = source[y * w + x];
                }
                box_line(column, scratch, radius);
            },
        );
        let columns: &[[f32; 3]] = &columns;
        pixels.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, value) in row.iter_mut().enumerate() {
                *value = columns[x * h + y];
            }
        });
    }
}

/// A box blur of one line, its ends repeated past the edge.
fn box_line(line: &mut [[f32; 3]], scratch: &mut [[f32; 3]], radius: usize) {
    let n = line.len();
    let at = |i: isize| line[i.clamp(0, n as isize - 1) as usize];
    let mut sum = [0.0_f32; 3];
    for i in -(radius as isize)..=radius as isize {
        let p = at(i);
        for c in 0..3 {
            sum[c] += p[c];
        }
    }
    let scale = 1.0 / (2 * radius + 1) as f32;
    for (i, out) in scratch.iter_mut().enumerate().take(n) {
        *out = sum.map(|v| v * scale);
        let (add, drop) = (
            at(i as isize + radius as isize + 1),
            at(i as isize - radius as isize),
        );
        for c in 0..3 {
            sum[c] += add[c] - drop[c];
        }
    }
    line.copy_from_slice(scratch);
}

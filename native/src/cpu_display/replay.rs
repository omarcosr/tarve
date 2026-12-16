//! Rasterizing a recorded frame, or the part of it between its glass captures.
use super::*;

impl DisplayList {
    /// Rasterizes the part of the frame inside `region` (device pixels, integer
    /// origin) into `context`, which must already be sized to the region.
    pub(crate) fn replay(
        &self,
        context: &mut RenderContext,
        resources: &mut Resources,
        region: Rect,
        shadows: Option<&mut ShadowCache>,
    ) {
        self.replay_skipping(context, resources, region, shadows, None);
    }

    /// `replay`, leaving out the ops `skip` marks (glyph runs blended in afterwards).
    pub(crate) fn replay_skipping(
        &self,
        context: &mut RenderContext,
        resources: &mut Resources,
        region: Rect,
        shadows: Option<&mut ShadowCache>,
        skip: Option<&[bool]>,
    ) {
        let origin = Affine::translate((-region.x0, -region.y0));
        self.replay_ops(
            context,
            resources,
            region,
            origin,
            0..self.ops.len(),
            shadows,
            false,
            skip,
            &[],
        );
    }

    /// Rasterizes the ops of `range` (around the frame's glass captures, `glass_captures`) into
    /// a context the size of `frame` (the whole frame, or a region of it drawn at the context's
    /// origin); glass ops paint nothing (glass/cpu.rs composites the glass) but the `images` of
    /// the surfaces they start. False, with nothing drawn, when none of them paints inside
    /// `frame`.
    pub(crate) fn replay_around_glass(
        &self,
        context: &mut RenderContext,
        resources: &mut Resources,
        frame: Rect,
        shadows: Option<&mut ShadowCache>,
        range: std::ops::Range<usize>,
        images: &[GlassImage],
    ) -> bool {
        // Nothing to draw (glass boxes only, or nothing on screen): no layers to open either.
        let paints = self
            .painting(range.clone())
            .any(|op| op.bounds.intersect(frame).area() > 0.0)
            || images
                .iter()
                .any(|image| image.rect.intersect(frame).area() > 0.0);
        if !paints {
            return false;
        }
        // A region of the frame (`glass::cpu::rasterize_region`) is drawn at the context's origin.
        self.replay_ops(
            context,
            resources,
            frame,
            Affine::translate((-frame.x0, -frame.y0)),
            range,
            shadows,
            true,
            None,
            images,
        );
        true
    }

    /// What the frame's glass is shaded from, for `plan`: what the ops before its first glass
    /// box paint, in order, and the clips around glass opened after it; then per later capture
    /// what is painted from the first box on inside the reach of the surfaces shaded from it.
    /// Two frames with equal lists composite the same glass (op hashes are what `damage`
    /// compares too).
    pub(crate) fn backdrop_ops(&self, plan: &GlassPlan, out: &mut Vec<(u64, Rect)>) {
        out.clear();
        let first = self.first_glass;
        out.extend(self.ops[..first].iter().map(|op| (op.hash, op.bounds)));
        out.extend(
            self.glass_clips
                .iter()
                .flat_map(|(_, clips)| clips)
                .filter(|&&index| index >= first)
                .map(|&index| (self.ops[index].hash, self.ops[index].bounds)),
        );
        for (stage, &(call, end)) in self.glass_captures.iter().enumerate().skip(1) {
            let until = self
                .glass_captures
                .get(stage + 1)
                .map_or(plan.first_of.len(), |&(next, _)| next);
            let Some(reach) = plan.first_of[call..until]
                .iter()
                .flatten()
                .map(|&surface| plan.surfaces[surface].reach)
                .reduce(|all, reach| all.union(reach))
            else {
                continue;
            };
            out.push((stage as u64, reach));
            // Layers outside the reach are left out with all they hold.
            let mut index = first;
            while index < end {
                let op = &self.ops[index];
                let inside = op.bounds.intersect(reach).area() > 0.0;
                match &op.op {
                    DisplayItem::PushClip { close, .. }
                    | DisplayItem::PushOpacity { close, .. }
                    | DisplayItem::PushMask { close, .. }
                        if !inside =>
                    {
                        index += close + 1;
                        continue;
                    }
                    DisplayItem::Pop => out.push((op.hash, op.bounds)),
                    _ if inside => out.push((op.hash, op.bounds)),
                    _ => {}
                }
                index += 1;
            }
        }
    }

    /// The coverage of the clips around glass call `call` over `region` (whole device pixels)
    /// as the alpha of premultiplied RGBA rows in `out`, rasterized with `context`. False, with
    /// nothing drawn, when no clip holds the call.
    pub(crate) fn glass_clip(
        &self,
        context: &mut RenderContext,
        resources: &mut Resources,
        call: usize,
        region: Rect,
        out: &mut Vec<u8>,
    ) -> bool {
        let Ok(at) = self.glass_clips.binary_search_by_key(&call, |&(of, _)| of) else {
            return false;
        };
        let (width, height) = (region.width() as u16, region.height() as u16);
        context.reset_and_resize(width, height);
        let origin = Affine::translate((-region.x0, -region.y0));
        let opened: Vec<Opened> = self.glass_clips[at]
            .1
            .iter()
            .map(|&index| self.open(context, origin, index))
            .collect();
        context.set_transform(Affine::IDENTITY);
        context.set_fill_rule(Fill::NonZero);
        context.set_paint(Color::WHITE);
        context.fill_rect(&Rect::new(0.0, 0.0, f64::from(width), f64::from(height)));
        for push in opened.into_iter().rev() {
            push.close(context);
        }
        context.flush();
        out.clear();
        out.resize(usize::from(width) * usize::from(height) * 4, 0);
        if let Some(pixmap) = vello_cpu::PixmapMut::new(width, height, out) {
            context.render(pixmap, resources);
        }
        true
    }

    pub(crate) fn has_glass(&self) -> bool {
        !self.glass.is_empty()
    }

    /// The glass boxes the frame is captured again before, in paint order, each as its index
    /// among the frame's glass calls and its op: a surface is shaded from the frame as painted
    /// up to the last of them at or before its first box (`glass::captures`).
    pub(crate) fn glass_captures(&self) -> &[(usize, usize)] {
        &self.glass_captures
    }

    /// The op of the frame's first glass box: what follows is painted over the glass shaded
    /// from its first capture (the end of the list without glass).
    pub(crate) fn first_glass(&self) -> usize {
        self.first_glass
    }

    /// The op of the capture glass call `call` is shaded from at the latest: the last one at
    /// or before it.
    pub(super) fn capture_before(&self, call: usize) -> usize {
        self.glass_captures
            .iter()
            .rev()
            .find(|&&(at, _)| at <= call)
            .map_or(self.first_glass, |&(_, op)| op)
    }

    /// The device pixels the ops of `range` paint, if any.
    pub(crate) fn painted_bounds(&self, range: std::ops::Range<usize>) -> Option<Rect> {
        self.painting(range)
            .map(|op| op.bounds)
            .reduce(|all, bounds| all.union(bounds))
    }

    /// The ops of `range` that paint pixels themselves: not layers' pushes and pops, nor glass
    /// boxes (glass/cpu.rs composites the glass), nor the gradient a mask is made of.
    fn painting(&self, range: std::ops::Range<usize>) -> impl Iterator<Item = &Recorded> {
        let end = range.end.min(self.ops.len());
        let mut index = range.start;
        std::iter::from_fn(move || {
            while index < end {
                let op = &self.ops[index];
                index += 1;
                match &op.op {
                    DisplayItem::PushMask { close, .. } => index += close,
                    DisplayItem::PushClip { .. }
                    | DisplayItem::PushOpacity { .. }
                    | DisplayItem::Pop
                    | DisplayItem::Glass { .. } => {}
                    _ => return Some(&**op),
                }
            }
            None
        })
    }

    /// The image of the surface glass op `index` starts, among `images`.
    fn glass_image<'a>(&self, index: usize, images: &'a [GlassImage]) -> Option<&'a GlassImage> {
        let call = self.glass_ops.binary_search(&index).ok()?;
        let at = images
            .binary_search_by_key(&call, |image| image.call)
            .ok()?;
        images.get(at)
    }

    /// The masks that hold glass boxes, each with the indices among the frame's glass calls of
    /// those it holds.
    pub(crate) fn glass_masks(&self) -> &[(std::ops::Range<usize>, GlassMask)] {
        &self.glass_masks
    }

    /// The frame's glass laid out for a frame of `size` at `k` backdrop pixels per pixel.
    pub(crate) fn glass_plan(&self, size: (u32, u32), k: f64) -> Option<GlassPlan> {
        crate::glass::plan(&self.glass, size, k)
    }

    #[allow(clippy::too_many_arguments)]
    fn replay_ops(
        &self,
        context: &mut RenderContext,
        resources: &mut Resources,
        region: Rect,
        origin: Affine,
        range: std::ops::Range<usize>,
        mut shadows: Option<&mut ShadowCache>,
        glass_composited: bool,
        skip: Option<&[bool]>,
        images: &[GlassImage],
    ) {
        let end = range.end.min(self.ops.len());
        // Painted over by a later opaque box: left out. Whole-pixel origins only, where the
        // frame's pixels are the context's.
        let [_, _, _, _, x, y] = origin.as_coeffs();
        let culled = (x.fract() == 0.0 && y.fract() == 0.0)
            .then(|| self.occluded(region, range.start..end))
            .flatten();
        let mut opened = Vec::new();
        // Starting inside layers: open the ones that hold the start.
        let mut index = 0;
        while index < range.start.min(self.ops.len()) {
            let recorded = &self.ops[index];
            match &recorded.op {
                DisplayItem::PushClip { close, .. }
                | DisplayItem::PushOpacity { close, .. }
                | DisplayItem::PushMask { close, .. } => {
                    if index + *close < range.start {
                        index += close + 1;
                        continue;
                    }
                    // One the region misses still pairs with its pop in the range.
                    opened.push(if recorded.bounds.intersect(region).area() > 0.0 {
                        self.open(context, origin, index)
                    } else {
                        Opened::Nothing
                    });
                }
                _ => {}
            }
            index += 1;
        }
        let mut index = range.start;
        while index < end {
            let recorded = &self.ops[index];
            if skip.is_some_and(|skip| skip.get(index) == Some(&true))
                || culled.as_ref().is_some_and(|culled| culled[index])
            {
                index += 1;
                continue;
            }
            let visible = recorded.bounds.intersect(region).area() > 0.0;
            match &recorded.op {
                DisplayItem::PushClip { close, .. }
                | DisplayItem::PushOpacity { close, .. }
                | DisplayItem::PushMask { close, .. } => {
                    if !visible {
                        index += close + 1;
                        continue;
                    }
                    opened.push(self.open(context, origin, index));
                }
                DisplayItem::Pop => {
                    if let Some(push) = opened.pop() {
                        push.close(context);
                    }
                }
                DisplayItem::Glass { call, .. } => {
                    if !glass_composited {
                        draw_glass_tint(context, origin, call);
                    } else if !images.is_empty()
                        && let Some(image) = self.glass_image(index, images)
                        && image.rect.intersect(region).area() > 0.0
                    {
                        // Whole-pixel placement: the shaded pixels land unchanged.
                        let (width, height) = (
                            f64::from(image.pixmap.width()),
                            f64::from(image.pixmap.height()),
                        );
                        context.set_transform(
                            origin * Affine::translate((image.rect.x0, image.rect.y0)),
                        );
                        context.set_paint(CpuImage {
                            image: CpuImageSource::Pixmap(image.pixmap.clone()),
                            sampler: vello_cpu::peniko::ImageSampler::default(),
                        });
                        context.fill_rect(&Rect::new(0.0, 0.0, width, height));
                    }
                }
                _ if !visible => {}
                DisplayItem::Fill {
                    rule,
                    transform,
                    paint,
                    path,
                } => {
                    context.set_fill_rule(*rule);
                    context.set_transform(origin * *transform);
                    match paint {
                        ItemPaint::Solid(color) => context.set_paint(*color),
                        ItemPaint::Gradient(gradient, brush) => {
                            context.set_paint(gradient.clone());
                            context.set_paint_transform(*brush);
                        }
                        ItemPaint::Css(gradient) => {
                            let (gradient, brush) = gradient.brush();
                            context.set_paint(gradient);
                            context.set_paint_transform(brush);
                        }
                    }
                    match path {
                        ItemShape::Rect(rect) => context.fill_rect(rect),
                        ItemShape::RoundedRect(rounded) => context.fill_path(&rounded.to_path(0.1)),
                        ItemShape::Path(path) => context.fill_path(path),
                        shape @ (ItemShape::Circle(_) | ItemShape::Line(_)) => {
                            context.fill_path(&shape.to_path(0.1));
                        }
                    }
                    context.set_paint_transform(Affine::IDENTITY);
                }
                DisplayItem::Stroke {
                    stroke,
                    transform,
                    color,
                    path,
                } => {
                    context.set_stroke(stroke.clone());
                    context.set_transform(origin * *transform);
                    context.set_paint(*color);
                    context.stroke_path(&path.bez());
                }
                DisplayItem::Shadow {
                    transform,
                    area,
                    rect,
                    color,
                    radius,
                    std_dev,
                    invert,
                } => {
                    if let Some(cache) = shadows.as_deref_mut()
                        && cache.draw_sliced(
                            context, resources, region, *transform, *area, *rect, *color, *radius,
                            *std_dev, *invert,
                        )
                    {
                        index += 1;
                        continue;
                    }
                    // Inset shadows draw only their edges (below): cheaper than a cached image.
                    let cached = shadows
                        .as_deref_mut()
                        .filter(|_| !*invert)
                        .and_then(|cache| {
                            cache.get(
                                recorded.hash,
                                resources,
                                *transform,
                                *area,
                                *rect,
                                *color,
                                *radius,
                                *std_dev,
                                *invert,
                            )
                        });
                    if let Some((pixmap, x, y)) = cached {
                        // Whole-pixel placement: the cached pixels land unchanged.
                        let (width, height) =
                            (f64::from(pixmap.width()), f64::from(pixmap.height()));
                        context.set_transform(Affine::translate((x - region.x0, y - region.y0)));
                        context.set_paint(CpuImage {
                            image: CpuImageSource::Pixmap(pixmap),
                            sampler: vello_cpu::peniko::ImageSampler::default(),
                        });
                        context.fill_rect(&Rect::new(0.0, 0.0, width, height));
                        index += 1;
                        continue;
                    }
                    context.set_transform(origin * *transform);
                    // An inset shadow shows only along the edges: deeper than 3.5 sigma
                    // inside its rectangle the clip leaves a hole the rasterizer skips.
                    let reach = std_dev * 3.5;
                    let hole = rect.inflate(-reach, -reach).intersect(*area);
                    let mut clip = area.to_path(0.1);
                    if *invert && hole.width() > 0.0 && hole.height() > 0.0 {
                        let corner = (radius - reach).max(0.0);
                        clip.extend(
                            vello::kurbo::RoundedRect::from_rect(hole, corner).path_elements(0.1),
                        );
                        context.set_fill_rule(Fill::EvenOdd);
                    } else {
                        context.set_fill_rule(Fill::NonZero);
                    }
                    context.push_clip_layer(&clip);
                    context.set_fill_rule(Fill::NonZero);
                    context.set_paint(*color);
                    crate::paint::fill_box_shadow(
                        context,
                        area,
                        rect,
                        *radius as f32,
                        *std_dev as f32,
                        *invert,
                    );
                    context.pop_layer();
                }
                DisplayItem::Image {
                    transform,
                    pixmap,
                    width,
                    height,
                } => {
                    context.set_transform(origin * *transform);
                    context.set_paint(CpuImage {
                        image: CpuImageSource::Pixmap(pixmap.clone()),
                        sampler: vello_cpu::peniko::ImageSampler::default(),
                    });
                    context.fill_rect(&Rect::new(0.0, 0.0, f64::from(*width), f64::from(*height)));
                }
                DisplayItem::Glyphs {
                    font,
                    size,
                    coords,
                    transform,
                    color,
                    glyphs,
                } => {
                    context.set_transform(origin * *transform);
                    context.set_paint(*color);
                    // A glyph that fails to render is skipped; the rest of the run still draws.
                    let _ = context
                        .glyph_run(resources, font)
                        .font_size(*size)
                        .normalized_coords(coords)
                        .fill_glyphs(glyphs.iter().map(|glyph| vello_cpu::Glyph {
                            id: glyph.id,
                            x: glyph.x,
                            y: hinted_baseline(*transform, glyph.y),
                        }));
                }
                // GPU lists only (`GpuRecorder`); the CPU recorder lowers or converts these.
                DisplayItem::Ring { .. }
                | DisplayItem::SharpInset { .. }
                | DisplayItem::OuterShadow { .. }
                | DisplayItem::PushGradientMask { .. }
                | DisplayItem::DrawImage { .. }
                | DisplayItem::Video { .. }
                | DisplayItem::Surface { .. }
                | DisplayItem::WindowBackdrop { .. }
                | DisplayItem::GlassBox { .. }
                | DisplayItem::CacheBegin { .. }
                | DisplayItem::CacheEnd
                | DisplayItem::CacheTaint => {}
            }
            index += 1;
        }
        // A replay that stops inside a layer (the backdrop) still closes it.
        for push in opened.into_iter().rev() {
            push.close(context);
        }
    }

    /// Opens the push at `index`. Clips stay layers: vello_cpu's clip paths and rects
    /// (`push_clip_path`, `push_clip_rect`) can panic intersecting a rect fill that crosses
    /// the context's edge (vello_common `clip.rs` `RowIterator`).
    fn open(&self, context: &mut RenderContext, origin: Affine, index: usize) -> Opened {
        match &self.ops[index].op {
            DisplayItem::PushClip {
                rule,
                transform,
                path,
                ..
            } => {
                context.set_fill_rule(*rule);
                context.set_transform(origin * *transform);
                context.push_clip_layer(&path.bez());
                Opened::Layer
            }
            DisplayItem::PushOpacity {
                alpha,
                transform,
                path,
                ..
            } => {
                context.set_fill_rule(Fill::NonZero);
                context.set_transform(origin * *transform);
                context.push_layer(Some(&path.bez()), None, Some(*alpha), None, None);
                Opened::Layer
            }
            DisplayItem::PushMask {
                transform, path, ..
            } => {
                context.set_fill_rule(Fill::NonZero);
                context.set_transform(origin * *transform);
                context.push_layer(Some(path), Some(mask_blend()), None, None, None);
                Opened::Layer
            }
            _ => Opened::Nothing,
        }
    }
}

/// How the replay opened a push, to close it the same way at its pop.
#[derive(Clone, Copy)]
enum Opened {
    Layer,
    Nothing,
}

impl Opened {
    fn close(self, context: &mut RenderContext) {
        match self {
            Opened::Layer => context.pop_layer(),
            Opened::Nothing => {}
        }
    }
}

/// A glyph's `y` with its baseline snapped to a whole frame pixel when the run is hinted.
/// Hinting (vello_cpu's default, for a translated uniform scale) snaps the baseline in the
/// context's coordinates with `f64::round`, which takes a half-pixel tie away from zero: a
/// baseline above a redrawn region is negative there and lands a pixel higher than in a
/// full redraw, moving its descenders. Snapped in frame coordinates, every region agrees.
fn hinted_baseline(transform: Affine, y: f32) -> f32 {
    let [a, b, _, d, _, f] = transform.as_coeffs();
    if b != 0.0 || a != d || d <= 0.0 {
        return y;
    }
    let snapped = ((d * f64::from(y) + f).round() - f) / d;
    if snapped.is_finite() {
        snapped as f32
    } else {
        y
    }
}

/// A glass box where the frame's glass is not composited: its tint.
fn draw_glass_tint(context: &mut RenderContext, origin: Affine, call: &GlassCall) {
    let [r, g, b, a] = call.tint;
    if a > 0.0 {
        let [cx, cy] = call.center.map(f64::from);
        let [hx, hy] = call.half.map(f64::from);
        let shape = vello::kurbo::RoundedRect::new(
            cx - hx,
            cy - hy,
            cx + hx,
            cy + hy,
            f64::from(call.radius),
        );
        context.set_transform(origin);
        context.set_paint(Color::new([r, g, b, a]));
        context.set_fill_rule(Fill::NonZero);
        context.fill_path(&shape.to_path(0.1));
    }
}

/// DestIn: a mask layer keeps what lies under it by the alpha it draws.
fn mask_blend() -> vello_cpu::peniko::BlendMode {
    vello_cpu::peniko::BlendMode::new(
        vello_cpu::peniko::Mix::Normal,
        vello_cpu::peniko::Compose::DestIn,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paint::PaintGlyph;

    fn draw(list: &DisplayList, region: Rect) -> Vec<u8> {
        let (width, height) = (region.width() as u16, region.height() as u16);
        let mut context = crate::paint::single_threaded_context(width, height);
        let mut resources = Resources::new();
        list.replay(&mut context, &mut resources, region, None);
        context.flush();
        let mut bytes = vec![0_u8; usize::from(width) * usize::from(height) * 4];
        if let Some(pixmap) = vello_cpu::PixmapMut::new(width, height, &mut bytes) {
            context.render(pixmap, &mut resources);
        }
        bytes
    }

    /// A baseline on a half pixel above a redrawn region (fractional display scales put
    /// text there) must not move a pixel: its descenders show in the region.
    #[test]
    fn descenders_below_a_half_pixel_baseline_match_a_full_redraw() {
        let bytes = include_bytes!("../../../packages/headless/fonts/InterVariable.ttf").to_vec();
        let charmap = swash::FontRef::from_index(&bytes, 0)
            .expect("font")
            .charmap();
        let glyphs: Vec<PaintGlyph> = "gjpqy"
            .chars()
            .enumerate()
            .map(|(index, c)| PaintGlyph {
                id: u32::from(charmap.map(c)),
                x: 4.0 + 14.0 * index as f32,
                y: 30.5,
            })
            .collect();
        let font = FontData::new(vello::peniko::Blob::new(Arc::new(bytes)), 0);
        let list = DisplayList {
            ops: vec![Arc::new(Recorded {
                op: DisplayItem::Glyphs {
                    font: std::borrow::Cow::Owned(font),
                    size: 20.0,
                    coords: std::borrow::Cow::Owned(Vec::new()),
                    transform: Affine::IDENTITY,
                    color: Color::BLACK,
                    glyphs: std::borrow::Cow::Owned(glyphs),
                },
                hash: 0,
                content: 0,
                bounds: EVERYWHERE,
            })],
            ..Default::default()
        };
        let full = draw(&list, Rect::new(0.0, 0.0, 80.0, 64.0));
        let part = draw(&list, Rect::new(0.0, 32.0, 80.0, 64.0));
        assert!(
            part.iter().any(|&byte| byte != 0),
            "descenders reach the region"
        );
        assert!(
            full[32 * 80 * 4..] == part[..],
            "the region matches a full redraw"
        );
    }

    /// Pixels vello_cpu draws for `region` from direct calls.
    fn render(region: Rect, paint: impl FnOnce(&mut RenderContext)) -> Vec<u8> {
        let (width, height) = (region.width() as u16, region.height() as u16);
        let mut context = crate::paint::single_threaded_context(width, height);
        context.set_transform(Affine::translate((-region.x0, -region.y0)));
        paint(&mut context);
        context.flush();
        let mut bytes = vec![0_u8; usize::from(width) * usize::from(height) * 4];
        if let Some(pixmap) = vello_cpu::PixmapMut::new(width, height, &mut bytes) {
            context.render(pixmap, &mut Resources::new());
        }
        bytes
    }

    fn worst(a: &[u8], b: &[u8]) -> u8 {
        a.iter()
            .zip(b)
            .map(|(a, b)| a.abs_diff(*b))
            .max()
            .unwrap_or(0)
    }

    fn record(paint: impl FnOnce(&mut CpuRecorder<'_>)) -> DisplayList {
        let mut images = HashMap::new();
        let mut recorder = CpuRecorder::new(&mut images);
        paint(&mut recorder);
        recorder.finish()
    }

    #[test]
    fn a_rounded_clip_around_one_box_crossing_the_region_edge_redraws_it() {
        use crate::paint::PaintTarget;
        use vello::kurbo::RoundedRect;
        let scale = Affine::scale(1.5);
        let clip = RoundedRect::from_rect(Rect::new(152.0, 104.5, 170.0, 137.5), 8.0);
        let card = Rect::new(147.0, 99.5, 175.0, 142.5);
        let list = record(|target| {
            target.push_clip(Fill::NonZero, scale, &clip);
            target.fill(Fill::NonZero, scale, Color::from_rgb8(30, 30, 200), &card);
            target.pop_layer();
        });
        let full = draw(&list, Rect::new(0.0, 0.0, 272.0, 224.0));
        let part = draw(&list, Rect::new(208.0, 128.0, 240.0, 224.0));
        assert!(
            part.iter().any(|&byte| byte != 0),
            "the box shows in the region"
        );
        let crop: Vec<u8> = (128..224)
            .flat_map(|y| {
                full[(y * 272 + 208) * 4..(y * 272 + 240) * 4]
                    .iter()
                    .copied()
            })
            .collect();
        let off = worst(&part, &crop);
        assert!(off <= 1, "the region matches a full redraw, off by {off}");
    }

    #[test]
    fn ops_under_a_later_opaque_box_are_left_out_and_change_no_pixel() {
        use crate::paint::PaintTarget;
        use vello::kurbo::{Circle, RoundedRect};
        let background = Rect::new(0.0, 0.0, 180.0, 100.0);
        let dot = Circle::new((90.0, 50.0), 20.0);
        let faded = Rect::new(40.0, 20.0, 140.0, 80.0);
        let under = Rect::new(50.0, 30.0, 120.0, 70.0);
        let edge = Rect::new(10.0, 40.0, 60.0, 60.0);
        let ring = Circle::new((150.2, 50.0), 6.0);
        let card = RoundedRect::new(30.4, 10.6, 150.2, 90.3, 8.0);
        let glaze = Rect::new(60.0, 40.0, 170.0, 60.0);
        let (grey, red, blue, green, black, white, tint) = (
            Color::from_rgb8(240, 240, 240),
            Color::from_rgb8(200, 30, 30),
            Color::from_rgb8(30, 30, 200),
            Color::from_rgb8(20, 160, 60),
            Color::from_rgb8(10, 10, 10),
            Color::from_rgb8(255, 255, 255),
            Color::from_rgba8(255, 0, 0, 90),
        );
        let list = record(|target| {
            target.fill(Fill::NonZero, Affine::IDENTITY, grey, &background);
            target.fill(Fill::NonZero, Affine::IDENTITY, red, &dot);
            target.push_opacity(0.5, Affine::IDENTITY, &faded);
            target.fill(Fill::NonZero, Affine::IDENTITY, blue, &under);
            target.pop_layer();
            target.fill(Fill::NonZero, Affine::IDENTITY, green, &edge);
            target.stroke(&Stroke::new(2.0), Affine::IDENTITY, black, &ring);
            target.fill(Fill::NonZero, Affine::IDENTITY, white, &card);
            target.fill(Fill::NonZero, Affine::IDENTITY, tint, &glaze);
        });
        let region = Rect::new(0.0, 0.0, 192.0, 112.0);
        let expected = render(region, |context| {
            context.set_paint(grey);
            context.fill_rect(&background);
            context.set_paint(red);
            context.fill_path(&dot.to_path(0.1));
            context.push_layer(Some(&faded.to_path(0.1)), None, Some(0.5), None, None);
            context.set_paint(blue);
            context.fill_rect(&under);
            context.pop_layer();
            context.set_paint(green);
            context.fill_rect(&edge);
            context.set_stroke(Stroke::new(2.0));
            context.set_paint(black);
            context.stroke_path(&ring.to_path(0.1));
            context.set_paint(white);
            context.fill_path(&card.to_path(0.1));
            context.set_paint(tint);
            context.fill_rect(&glaze);
        });
        assert!(
            draw(&list, region) == expected,
            "leaving them out changes no pixel"
        );
    }

    #[test]
    fn glyph_runs_under_a_whole_pixel_clip_blend_from_masks_inside_it() {
        use crate::paint::PaintTarget;
        let bytes = include_bytes!("../../../packages/headless/fonts/InterVariable.ttf").to_vec();
        let charmap = swash::FontRef::from_index(&bytes, 0)
            .expect("font")
            .charmap();
        let glyphs: Vec<PaintGlyph> = "Hello"
            .chars()
            .enumerate()
            .map(|(index, c)| PaintGlyph {
                id: u32::from(charmap.map(c)),
                x: 4.0 + 11.0 * index as f32,
                y: 30.0,
            })
            .collect();
        let font = FontData::new(vello::peniko::Blob::new(Arc::new(bytes)), 0);
        let background = Rect::new(0.0, 0.0, 80.0, 48.0);
        let clip = Rect::new(12.0, 10.0, 50.0, 40.0);
        let grey = Color::from_rgb8(240, 240, 240);
        let list = record(|target| {
            target.fill(Fill::NonZero, Affine::IDENTITY, grey, &background);
            target.push_clip(Fill::NonZero, Affine::IDENTITY, &clip);
            target.draw_glyphs(&font, 20.0, &[], Affine::IDENTITY, Color::BLACK, &glyphs);
            target.pop_layer();
        });
        let region = background;
        let blits = list.plan_glyph_blits(region, region, &mut GlyphMasks::new());
        let mut pixels = draw_skipping(&list, region, blits.skip());
        blits.blend(&mut pixels, region);
        let plain = render(region, |context| {
            context.set_paint(grey);
            context.fill_rect(&background);
        });
        let width = region.width() as usize;
        let (mut inside, mut outside) = (0, 0);
        for (index, (got, bare)) in pixels.chunks(4).zip(plain.chunks(4)).enumerate() {
            let (x, y) = ((index % width) as f64, (index / width) as f64);
            let within = x >= clip.x0 && x < clip.x1 && y >= clip.y0 && y < clip.y1;
            if got != bare {
                if within {
                    inside += 1;
                } else {
                    outside += 1;
                }
            }
        }
        assert!(inside > 0, "the run shows inside the clip");
        assert_eq!(outside, 0, "nothing of the run shows outside the clip");
    }

    /// The ops from the first glass box on, drawn in a region away from a clip that holds the
    /// box: the clip is not opened there, and its pop must not close anything.
    #[test]
    fn a_replay_starting_inside_a_clip_the_region_misses_draws_the_rest() {
        let op = |op: DisplayItem<'static>, bounds: Rect| {
            Arc::new(Recorded {
                op,
                hash: 0,
                content: 0,
                bounds,
            })
        };
        let fill = |rect: Rect, color: Color| DisplayItem::Fill {
            rule: Fill::NonZero,
            transform: Affine::IDENTITY,
            paint: ItemPaint::Solid(color),
            path: ItemShape::Rect(rect),
        };
        let red = Color::from_rgb8(200, 30, 30);
        let square = Rect::new(40.0, 40.0, 60.0, 60.0);
        let list = DisplayList {
            ops: vec![
                op(
                    DisplayItem::PushClip {
                        rule: Fill::NonZero,
                        transform: Affine::IDENTITY,
                        path: ItemShape::Path(Rect::new(0.0, 0.0, 10.0, 10.0).to_path(0.1)),
                        close: 2,
                    },
                    Rect::new(-1.0, -1.0, 11.0, 11.0),
                ),
                op(
                    fill(Rect::new(2.0, 2.0, 8.0, 8.0), Color::BLACK),
                    Rect::new(1.0, 1.0, 9.0, 9.0),
                ),
                op(DisplayItem::Pop, Rect::ZERO),
                op(fill(square, red), square.inflate(1.0, 1.0)),
            ],
            ..Default::default()
        };
        let frame = Rect::new(32.0, 32.0, 64.0, 64.0);
        let mut context = crate::paint::single_threaded_context(32, 32);
        let mut resources = Resources::new();
        assert!(list.replay_around_glass(&mut context, &mut resources, frame, None, 1..4, &[]));
        context.flush();
        let mut got = vec![0_u8; 32 * 32 * 4];
        if let Some(pixmap) = vello_cpu::PixmapMut::new(32, 32, &mut got) {
            context.render(pixmap, &mut resources);
        }
        let expected = render(frame, |context| {
            context.set_paint(red);
            context.fill_rect(&square);
        });
        assert!(got == expected, "the square drawn, nothing else");
    }

    fn draw_skipping(list: &DisplayList, region: Rect, skip: &[bool]) -> Vec<u8> {
        let (width, height) = (region.width() as u16, region.height() as u16);
        let mut context = crate::paint::single_threaded_context(width, height);
        let mut resources = Resources::new();
        list.replay_skipping(&mut context, &mut resources, region, None, Some(skip));
        context.flush();
        let mut bytes = vec![0_u8; usize::from(width) * usize::from(height) * 4];
        if let Some(pixmap) = vello_cpu::PixmapMut::new(width, height, &mut bytes) {
            context.render(pixmap, &mut resources);
        }
        bytes
    }
}

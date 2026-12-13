//! Text shaping for TextEngine: one text's layout, and many texts shaped ahead on worker threads.
use super::*;

/// Content hash, style hash and whether the text is a button's.
pub(super) type ShapeKey = (u64, u64, bool);
/// A layout shaped ahead, broken into unwrapped lines, with its min-content size.
pub(super) type Preshaped = (Layout<TextBrush>, Option<(f32, f32)>);

/// Fewer texts to shape than this are shaped one by one by `prepare`.
const PRESHAPE_MIN: usize = 256;

/// A text `preshape` may shape ahead.
fn preshapeable(node: &Node) -> bool {
    matches!(node.kind.as_str(), "text" | "button") && node.rich.is_none()
}

/// Shapes `part` of `preshape`'s texts with one thread's contexts.
fn preshape_part(
    fonts: &mut FontContext,
    context: &mut LayoutContext<TextBrush>,
    part: &[(ShapeKey, &Node, std::borrow::Cow<'_, str>)],
) -> Vec<(ShapeKey, Preshaped)> {
    part.iter()
        .map(|(key, node, content)| {
            let mut layout = shape_text(fonts, context, node, content, content.len(), None, None);
            // Layout asks a text for its min-content size (wrapped at 0) first.
            let min_content =
                (node.kind == "text" && !text_nowrap(node) && text_line_clamp(node).is_none())
                    .then(|| {
                        layout.break_all_lines(Some(0.0));
                        let mut height = layout.height();
                        if let Some(extents) = shifted_line_extents(&layout) {
                            height += shifted_line_offsets(&extents).1;
                        }
                        (layout.width().ceil(), height.ceil())
                    });
            layout.break_all_lines(None);
            (*key, (layout, min_content))
        })
        .collect()
}

impl TextEngine {
    /// Shapes the plain texts among `nodes` that `prepare` would shape, on several threads:
    /// a first frame with thousands of texts spends most of its layout here.
    pub fn preshape<'a>(&mut self, nodes: impl Iterator<Item = &'a Node>) {
        let mut pending: Vec<(ShapeKey, &Node, std::borrow::Cow<'_, str>)> = Vec::new();
        let mut seen: HashSet<ShapeKey> = HashSet::default();
        for node in nodes {
            if !preshapeable(node) {
                continue;
            }
            let content = display_text(node);
            if content.contains(['\t', INLINE_OBJECT]) || self.chunkable(node, &content) {
                continue;
            }
            let signature = (hash_text(&content), self.style_hash(node));
            if self.layouts.contains_key(&node.key)
                && self.prepared_with(node.key, &content, signature.0, signature.1)
            {
                continue;
            }
            let key = (signature.0, signature.1, node.kind == "button");
            let shared = self.shaped_by.get(&key).is_some_and(|id| {
                self.signatures.get(id) == Some(&signature) && self.layouts.contains_key(id)
            });
            if shared
                || self.preshaped.contains_key(&key)
                || (content.len() <= RECENT_SHAPE_BYTES && self.recent.contains(&key))
                || !seen.insert(key)
            {
                continue;
            }
            pending.push((key, node, content));
        }
        if pending.len() < PRESHAPE_MIN {
            return;
        }
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(8);
        if threads < 2 {
            return;
        }
        let threads = threads.min(pending.len() / 64).max(2);
        // This thread shapes one share itself rather than wait for the others.
        while self.workers.len() < threads - 1 {
            self.workers
                .push((self.fonts.clone(), LayoutContext::new()));
        }
        let chunk = pending.len().div_ceil(threads);
        let mut parts = pending.chunks(chunk);
        let own = parts.next().unwrap_or_default();
        let (fonts, context) = (&mut self.fonts, &mut self.context);
        let results: Vec<Vec<(ShapeKey, Preshaped)>> = std::thread::scope(|scope| {
            let handles: Vec<_> = self
                .workers
                .iter_mut()
                .zip(parts)
                .map(|((fonts, context), part)| {
                    scope.spawn(move || preshape_part(fonts, context, part))
                })
                .collect();
            let own = preshape_part(fonts, context, own);
            handles
                .into_iter()
                .map(|handle| handle.join().unwrap_or_default())
                .chain(std::iter::once(own))
                .collect()
        });
        for (key, layout) in results.into_iter().flatten() {
            self.preshaped.insert(key, layout);
        }
        // A worker's shaping buffers are allocated on its own thread, which ends here: kept,
        // they held ~4.5 MB that no thread would reuse or give back until the next batch.
        // Fresh ones cost nothing measurable (layout_bench: within noise).
        for worker in &mut self.workers {
            worker.1 = LayoutContext::new();
        }
    }
    /// `text_style_hash` of the node, kept per node while its style is the same object (a text
    /// whose content changes every frame keeps its style). The kept style holds the object, so
    /// a new one is never at the same address.
    pub(super) fn style_hash(&mut self, node: &Node) -> u64 {
        if !node.extra().syntax_theme.is_null()
            || !node.extra().runs.is_null()
            || node.extra().show_line_numbers
        {
            return text_style_hash(node);
        }
        if let Some((style, hash)) = self.style_hashes.get(&node.key)
            && std::ptr::eq::<serde_json::Value>(&**style, &*node.style)
        {
            return *hash;
        }
        let hash = match self.batch_style_hashes.as_mut() {
            Some(batch) => *batch
                .entry((
                    std::ptr::from_ref::<serde_json::Value>(&*node.style) as usize,
                    crate::environment::text_scale().to_bits(),
                ))
                .or_insert_with(|| text_style_hash(node)),
            None => text_style_hash(node),
        };
        self.style_hashes
            .insert(node.key, (node.style.clone(), hash));
        hash
    }

    /// Memory probe: frees each part in turn and reports the live bytes it held.
    #[cfg(all(test, not(feature = "mimalloc")))]
    pub(crate) fn memory_report(&mut self) -> Vec<(&'static str, isize)> {
        use crate::counting_alloc::LIVE;
        use std::sync::atomic::Ordering;
        let mut out = Vec::new();
        let mut step = |name: &'static str, free: &mut dyn FnMut(&mut Self), this: &mut Self| {
            let before = LIVE.load(Ordering::Relaxed);
            free(this);
            out.push((name, before - LIVE.load(Ordering::Relaxed)));
        };
        step("recent", &mut |t| t.recent.clear(), self);
        step("measure_cache", &mut |t| t.measure_cache.clear(), self);
        step(
            "signatures+shaped_by",
            &mut |t| {
                t.signatures.clear();
                t.shaped_by.clear();
                t.style_hashes.clear();
                t.alignments.clear();
                t.drawn.clear();
                t.unwrapped.clear();
            },
            self,
        );
        step("layouts", &mut |t| t.layouts.clear(), self);
        step("workers", &mut |t| t.workers.clear(), self);
        out
    }

    pub(crate) fn forget_style_hashes(&mut self) {
        self.style_hashes.clear();
    }

    pub fn clear_preshaped(&mut self) {
        self.preshaped.clear();
    }
    /// Prepares the texts that need it, shaping long lists of them in parallel first.
    pub fn prepare_dirty<'a>(&mut self, nodes: impl Iterator<Item = &'a Node> + Clone) {
        /// Ends the batch's style hashes however `prepare_dirty` ends, a caught panic included:
        /// after it, a new style may take the address of one hashed.
        struct Batch<'e>(&'e mut TextEngine);
        impl Drop for Batch<'_> {
            fn drop(&mut self) {
                self.0.batch_style_hashes = None;
            }
        }
        // Every node here outlives the batch: no other style takes the address of one hashed.
        self.batch_style_hashes = Some(HashMap::default());
        let batch = Batch(self);
        let engine = &mut *batch.0;
        if nodes
            .clone()
            .filter(|node| preshapeable(node))
            .nth(PRESHAPE_MIN - 1)
            .is_some()
        {
            engine.preshape(nodes.clone());
        }
        for node in nodes {
            engine.prepare(node);
        }
        engine.clear_preshaped();
    }
    /// Shapes `content` with the node's text style, its rich spans and the runs
    /// that start before `run_limit` (a truncated copy keeps its prefix runs).
    pub(super) fn build_text_layout(
        &mut self,
        node: &Node,
        content: &str,
        run_limit: usize,
    ) -> Layout<TextBrush> {
        self.build_text_layout_at(node, content, run_limit, None)
    }
    /// `build_text_layout` of the part of the node's text starting at byte `offset` (a
    /// chunk): only the rich spans over that part, moved to its start. With it, whether
    /// the spans are sorted by position (`spans_sorted`).
    pub(super) fn build_text_layout_at(
        &mut self,
        node: &Node,
        content: &str,
        run_limit: usize,
        offset: Option<(usize, bool)>,
    ) -> Layout<TextBrush> {
        // A tab has no glyph (fonts draw it as a missing-glyph box): shape it as a
        // space, one byte as well so offsets stay those of `content`, widened to
        // `tabSize` spaces (CSS `tab-size`, default 8).
        let tab_spacing = content
            .contains('\t')
            .then(|| self.space_advance(node) * (node.number("tabSize", 8.0).max(1.0) - 1.0));
        let tabs: Vec<usize> = if tab_spacing.is_some() {
            content
                .match_indices('\t')
                .map(|(index, _)| index)
                .collect()
        } else {
            Vec::new()
        };
        let shaped = if tab_spacing.is_some() {
            std::borrow::Cow::Owned(content.replace('\t', " "))
        } else {
            std::borrow::Cow::Borrowed(content)
        };
        let content = shaped.as_ref();
        shape_text(
            &mut self.fonts,
            &mut self.context,
            node,
            content,
            run_limit,
            tab_spacing.map(|spacing| (spacing, tabs)),
            offset,
        )
    }
    /// The advance of a space in the node's font, for tab widths.
    pub(super) fn space_advance(&mut self, node: &Node) -> f32 {
        let size = node.font_size(14.0);
        let family = node.optional_string("fontFamily");
        if let Some((bits, last_family, advance)) = &self.space_advance
            && *bits == size.to_bits()
            && last_family.as_deref() == family
        {
            return *advance;
        }
        let advance = self.shape_space_advance(node, size);
        self.space_advance = Some((size.to_bits(), family.map(str::to_owned), advance));
        advance
    }
    fn shape_space_advance(&mut self, node: &Node, size: f32) -> f32 {
        let mut builder = self.context.ranged_builder(&mut self.fonts, " ", 1.0, true);
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(StyleProperty::FontFamily(node_font_family(
            node,
            default_ui_generic_family(),
        )));
        let mut layout: Layout<TextBrush> = builder.build(" ");
        layout.break_all_lines(None);
        let width = layout.full_width();
        if width > 0.0 { width } else { size * 0.5 }
    }
}

/// Shapes `content` (tabs already spaces; their indices and extra spacing in `tabs`) with the
/// node's text style, rich spans and runs. A free function so worker threads shape with their own contexts.
pub(super) fn shape_text(
    fonts: &mut FontContext,
    context: &mut LayoutContext<TextBrush>,
    node: &Node,
    content: &str,
    run_limit: usize,
    tabs: Option<(f32, Vec<usize>)>,
    offset: Option<(usize, bool)>,
) -> Layout<TextBrush> {
    let mut builder = context.ranged_builder(fonts, content, 1.0, true);
    builder.push_default(StyleProperty::FontSize(node.font_size(14.0)));
    // CSS `font-optical-sizing: auto`: a variable font's `opsz` axis follows
    // the font size. Fonts without the axis ignore it.
    builder.push_default(optical_size(node.font_size(14.0)));
    builder.push_default(StyleProperty::FontWeight(FontWeight::new(
        node.number("fontWeight", 400.0),
    )));
    builder.push_default(StyleProperty::FontFamily(node_font_family(
        node,
        default_ui_generic_family(),
    )));
    builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
        node.number("lineHeight", 1.5),
    )));
    // A single-line `Input` breaks at its content box (so `textAlign` has a line box to
    // align in) but never wraps: an overflowing line scrolls sideways instead.
    if node.kind == "input" {
        builder.push_default(StyleProperty::TextWrapMode(parley::TextWrapMode::NoWrap));
    }
    if matches!(node.string("fontStyle", "normal"), "italic" | "oblique") {
        builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
    }
    if let Some(spacing) = node.style["letterSpacing"].as_f64() {
        builder.push_default(StyleProperty::LetterSpacing(spacing as f32));
    }
    if let Some(spacing) = node.style["wordSpacing"].as_f64() {
        builder.push_default(StyleProperty::WordSpacing(spacing as f32));
    }
    if let Some(features) = font_features(&node.style) {
        builder.push_default(StyleProperty::FontFeatures(parley::FontFeatures::Source(
            std::borrow::Cow::Owned(features),
        )));
    }
    if let Some(rich) = &node.rich
        && let RichContent::Text { spans, .. } = rich.as_ref()
    {
        match offset {
            None => {
                for span in spans {
                    push_span(&mut builder, span, node, node.font_size(14.0));
                }
            }
            Some((offset, sorted)) => {
                let end = offset + content.len();
                for span in spans_over(spans, offset..end, sorted) {
                    let mut local = span.clone();
                    local.range =
                        span.range.start.max(offset) - offset..span.range.end.min(end) - offset;
                    push_span(&mut builder, &local, node, node.font_size(14.0));
                }
            }
        }
    }
    for run in text_runs(node, run_limit.min(content.len()), content) {
        push_text_style(
            &mut builder,
            run.style,
            run.start..run.end,
            (node.font_size(14.0), node.number("lineHeight", 1.5)),
        );
    }
    if let Some((spacing, tabs)) = tabs {
        let base = node.style["letterSpacing"].as_f64().unwrap_or(0.0) as f32;
        for index in tabs {
            builder.push(
                StyleProperty::LetterSpacing(base + spacing),
                index..index + 1,
            );
        }
    }
    // A text's U+FFFC holds one of its children (a control in its lines), sized as the layout
    // places it (`TextEngine::measure_inline`); none is shaped as a glyph.
    if node.kind == "text" && offset.is_none() {
        for (id, (index, _)) in content.match_indices(INLINE_OBJECT).enumerate() {
            builder.push_inline_box(parley::InlineBox {
                id: id as u64,
                kind: parley::InlineBoxKind::InFlow,
                index,
                width: 0.0,
                height: 0.0,
                baseline: None,
                vertical_align: parley::VerticalAlign::BASELINE,
            });
        }
    }
    compact(builder.build(content))
}

/// U+FFFC OBJECT REPLACEMENT CHARACTER: where a text's child lies in its lines.
pub(crate) const INLINE_OBJECT: char = '\u{FFFC}';

/// Whether spans are sorted by start and end: code highlights are.
pub(super) fn spans_sorted(spans: &[Span]) -> bool {
    spans.is_sorted_by_key(|span| span.range.start) && spans.is_sorted_by_key(|span| span.range.end)
}

/// The spans over `range` (non-empty overlap), in order: found by search when `sorted`
/// (`spans_sorted`), by a scan otherwise.
pub(super) fn spans_over(
    spans: &[Span],
    range: Range<usize>,
    sorted: bool,
) -> impl Iterator<Item = &Span> {
    let first = if sorted {
        spans.partition_point(|span| span.range.end <= range.start)
    } else {
        0
    };
    spans[first..]
        .iter()
        .take_while(move |span| !sorted || span.range.start < range.end)
        .filter(move |span| span.range.start.max(range.start) < span.range.end.min(range.end))
}

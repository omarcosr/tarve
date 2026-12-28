//! Text shaping for TextEngine: one text's layout, and many texts shaped ahead on worker threads.
use super::*;

/// Content hash, style hash and whether the text is a button's.
pub(super) type ShapeKey = (u64, u64, bool);
/// The node's runs a shaped string carries: those within its first `.0` bytes and, with `.1`
/// `(from, at)`, those over the node's text from byte `from`, moved to byte `at` (a truncated
/// copy keeps the text's start and end around its ellipsis).
pub(super) type RunWindow = (usize, Option<(usize, usize)>);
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
            let mut layout = shape_text(
                fonts,
                context,
                node,
                content,
                (content.len(), None),
                None,
                None,
            );
            // Layout asks a text for its min-content size (wrapped at 0) first.
            let min_content =
                (node.kind == "text" && !text_nowrap(node) && text_line_clamp(node).is_none())
                    .then(|| {
                        let at = min_content_break(&layout, overflow_wrap_break_word(node));
                        layout.break_all_lines(Some(at));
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
        if node.extra().syntax_theme.is_set()
            || node.extra().runs.is_some()
            || node.extra().show_line_numbers
        {
            return text_style_hash(node);
        }
        if let Some((style, hash)) = self.style_hashes.get(&node.key)
            && crate::protocol::NodeStyle::ptr_eq(style, &node.style)
        {
            return *hash;
        }
        let hash = match self.batch_style_hashes.as_mut() {
            Some(batch) => *batch
                .entry((
                    node.style.as_ptr() as usize,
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
        self.shape_window(node, content, (run_limit, None), None)
    }
    /// `build_text_layout` of a truncated copy whose end, from byte `tail.1`, is the node's
    /// text from byte `tail.0`: its runs there move with it.
    pub(super) fn build_spliced_layout(
        &mut self,
        node: &Node,
        content: &str,
        head: usize,
        tail: (usize, usize),
    ) -> Layout<TextBrush> {
        self.shape_window(node, content, (head, Some(tail)), None)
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
        self.shape_window(node, content, (run_limit, None), offset)
    }
    fn shape_window(
        &mut self,
        node: &Node,
        content: &str,
        runs: RunWindow,
        offset: Option<(usize, bool)>,
    ) -> Layout<TextBrush> {
        // A tab has no glyph (fonts draw it as a missing-glyph box): shape it as a
        // space, one byte as well so offsets stay those of `content`, widened to the
        // next tab stop, every `tabSize` spaces from its line's start (CSS `tab-size`,
        // default 8).
        let tab_spacing = content.contains('\t').then(|| {
            let space = self.space_advance(node);
            (space * node.number(StyleKey::TabSize, 8.0).max(1.0), space)
        });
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
            runs,
            tab_spacing.map(|spacing| (spacing, tabs)),
            offset,
        )
    }
    /// The advance of a space in the node's font, for tab widths.
    pub(super) fn space_advance(&mut self, node: &Node) -> f32 {
        let size = node.font_size(14.0);
        let family = node.optional_string(StyleKey::FontFamily);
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
        // At the optical size the text is shaped at (`build_layout`): a variable font's default
        // one can space far narrower (macOS's system font defaults to its Display design).
        builder.push_default(optical_size(size));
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

/// Shapes `content` (tabs already spaces; the distance between tab stops, a space's advance and
/// their indices in `tabs`) with the node's text style, rich spans and runs. A free function so
/// worker threads shape with their own contexts.
pub(super) fn shape_text(
    fonts: &mut FontContext,
    context: &mut LayoutContext<TextBrush>,
    node: &Node,
    content: &str,
    window: RunWindow,
    tabs: Option<((f32, f32), Vec<usize>)>,
    offset: Option<(usize, bool)>,
) -> Layout<TextBrush> {
    let runs = window_runs(node, content, window);
    let chips = text_chips(&runs);
    let mut tab_spacing: Vec<(usize, f32)> = Vec::new();
    let shape = |fonts: &mut FontContext,
                 context: &mut LayoutContext<TextBrush>,
                 tab_spacing: &[(usize, f32)],
                 padding: &[(Range<usize>, ChipSpacing)]| {
        build_layout(
            fonts,
            context,
            node,
            (content, &runs),
            tab_spacing,
            offset,
            padding,
        )
    };
    let mut layout = shape(fonts, context, &[], &[]);
    if let Some((stops, tabs)) = &tabs {
        // Where each tab starts on its line decides how far it reaches: measured as plain
        // spaces, then shaped again widened to their stops.
        layout.break_all_lines(None);
        tab_spacing = tab_stops(&layout, tabs, *stops);
        layout = shape(fonts, context, &tab_spacing, &[]);
    }
    if chips.is_empty() {
        return layout;
    }
    // Where its lines place a box's sides and the clusters beside them (right-to-left text puts
    // them elsewhere than its logical ends), and which clusters shape as one there.
    layout.break_all_lines(None);
    let padding = chip_padding(&chips, |chip, edge| {
        visual_chip_edges(&layout, content, chip, &chips, edge);
    });
    if padding.is_empty() {
        return layout;
    }
    shape(fonts, context, &tab_spacing, &padding)
}

/// CSS tab stops: the extra spacing that takes each tab (index in `tabs`, a space in `layout`,
/// broken only at its line breaks) to the next multiple of `interval` from its line's start, or
/// the one after when that is less than half a `space` away.
fn tab_stops(
    layout: &Layout<TextBrush>,
    tabs: &[usize],
    (interval, space): (f32, f32),
) -> Vec<(usize, f32)> {
    let mut spacing = Vec::with_capacity(tabs.len());
    let half_space = space / 2.0;
    for line in layout.lines() {
        let range = line.text_range();
        let first = tabs.partition_point(|&tab| tab < range.start);
        if tabs.get(first).is_none_or(|&tab| tab >= range.end) {
            continue;
        }
        // The line's clusters in text order: how far each tab is from the line's start.
        let mut clusters: Vec<(usize, f32)> = line
            .runs()
            .flat_map(|run| run.clusters())
            .map(|cluster| (cluster.text_range().start, cluster.advance()))
            .collect();
        clusters.sort_unstable_by_key(|(start, _)| *start);
        let mut pen = 0.0f32;
        let mut next = first;
        for (start, advance) in clusters {
            if tabs.get(next) == Some(&start) {
                let stop = (((pen + half_space) / interval).floor() + 1.0) * interval;
                spacing.push((start, stop - pen - advance));
                pen = stop;
                next += 1;
            } else {
                pen += advance;
            }
        }
    }
    spacing
}

/// `shape_text` with the extra letter spacing that keeps padded run boxes clear (`chip_padding`).
fn build_layout(
    fonts: &mut FontContext,
    context: &mut LayoutContext<TextBrush>,
    node: &Node,
    (content, runs): (&str, &[TextRun<'_>]),
    tabs: &[(usize, f32)],
    offset: Option<(usize, bool)>,
    padding: &[(Range<usize>, ChipSpacing)],
) -> Layout<TextBrush> {
    let mut builder = context.ranged_builder(fonts, content, 1.0, true);
    // CSS `direction: rtl` sets the paragraph's base direction (`start` is its right edge);
    // otherwise the text's first strong character decides, as before.
    if node.rtl() {
        builder.set_base_direction(parley::BaseDirection::Rtl);
    }
    builder.push_default(StyleProperty::FontSize(node.font_size(14.0)));
    // CSS `font-optical-sizing: auto`: a variable font's `opsz` axis follows
    // the font size. Fonts without the axis ignore it.
    builder.push_default(optical_size(node.font_size(14.0)));
    builder.push_default(StyleProperty::FontWeight(FontWeight::new(
        node.number(StyleKey::FontWeight, 400.0),
    )));
    builder.push_default(StyleProperty::FontFamily(node_font_family(
        node,
        default_ui_generic_family(),
    )));
    let line_height = node.line_height(1.5);
    builder.push_default(StyleProperty::LineHeight(line_height));
    // A single-line `Input` (and a `TextArea` that keeps its lines) breaks at its content box
    // (so `textAlign` has a line box to align in) but never wraps: an overflowing line scrolls
    // sideways instead.
    if node.kind == "input" || field_nowrap(node) {
        builder.push_default(StyleProperty::TextWrapMode(parley::TextWrapMode::NoWrap));
    }
    push_wrap_style(&mut builder, node);
    if matches!(
        node.string(StyleKey::FontStyle, "normal"),
        "italic" | "oblique"
    ) {
        builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
    }
    if let Some(spacing) = node.style.at(StyleKey::LetterSpacing).as_f64() {
        builder.push_default(StyleProperty::LetterSpacing(spacing as f32));
    }
    if let Some(spacing) = node.style.at(StyleKey::WordSpacing).as_f64() {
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
    for run in runs {
        push_text_style(
            &mut builder,
            run.style,
            run.start..run.end,
            (node.font_size(14.0), line_height),
        );
    }
    for &(index, spacing) in tabs {
        let base = letter_spacing_at(node, runs, index);
        builder.push(
            StyleProperty::LetterSpacing(base + spacing),
            index..index + 1,
        );
    }
    for (range, amount) in padding {
        let base = letter_spacing_at(node, runs, range.start);
        builder.push(
            StyleProperty::LetterSpacing(base + amount.px()),
            range.clone(),
        );
        // Letter spacing turns optional ligatures off; a ligature spaced whole (`spaced_range`)
        // stays one where the text's own spacing kept it.
        if base == 0.0 && content[range.clone()].graphemes(true).nth(1).is_some() {
            let features = match features_at(node, runs, range.start) {
                Some(features) => format!("\"liga\" 1, \"clig\" 1, {features}"),
                None => "\"liga\" 1, \"clig\" 1".to_string(),
            };
            builder.push(
                StyleProperty::FontFeatures(parley::FontFeatures::Source(std::borrow::Cow::Owned(
                    features,
                ))),
                range.clone(),
            );
        }
        // Its brush as the runs set it, with the same steps: paint finds a box's side there.
        let mut brush = runs
            .iter()
            .rev()
            .filter(|run| run.start <= range.start && range.start < run.end)
            .find_map(|run| run_brush(run.style, (node.font_size(14.0), line_height)))
            .unwrap_or_default();
        brush.4 = *amount;
        builder.push(StyleProperty::Brush(brush), range.clone());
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
    let mut layout = compact(builder.build(content));
    // CSS `text-indent`: the text's first line, not each chunk's.
    if let Some(indent) = node
        .style
        .at(StyleKey::TextIndent)
        .as_f64()
        .filter(|indent| indent.is_finite() && *indent != 0.0)
        && offset.is_none_or(|(at, _)| at == 0)
    {
        layout.set_text_indent(indent as f32, parley::IndentOptions::default());
    }
    layout
}

/// The node's runs over `content` as `window` places them (`RunWindow`). `content` is the
/// shaped string or, for its head, the node's own text: the two agree there.
pub(super) fn window_runs<'a>(
    node: &'a Node,
    content: &str,
    (run_limit, tail): RunWindow,
) -> Vec<TextRun<'a>> {
    let mut runs = text_runs(node, run_limit.min(content.len()), content);
    if let Some((from, at)) = tail {
        let source = display_text(node);
        runs.extend(
            text_runs(node, source.len(), &source)
                .into_iter()
                .filter(|run| run.end > from)
                .map(|run| TextRun {
                    start: run.start.max(from) - from + at,
                    end: run.end - from + at,
                    ..run
                }),
        );
    }
    runs
}

/// The letter spacing the node's runs give the character at `index`, else the node's own.
fn letter_spacing_at(node: &Node, runs: &[TextRun<'_>], index: usize) -> f32 {
    runs.iter()
        .rev()
        .find(|run| run.start <= index && index < run.end)
        .and_then(|run| run.style.at(StyleKey::LetterSpacing).as_f64())
        .or_else(|| node.style.at(StyleKey::LetterSpacing).as_f64())
        .unwrap_or(0.0) as f32
}

/// The font features the node's runs give the character at `index`, else the node's own.
fn features_at(node: &Node, runs: &[TextRun<'_>], index: usize) -> Option<String> {
    runs.iter()
        .rev()
        .filter(|run| run.start <= index && index < run.end)
        .find_map(|run| font_features(run.style))
        .or_else(|| font_features(&node.style))
}

/// The side of a padded run box a cluster's extra letter spacing keeps clear. Letter spacing
/// lies right of a cluster, so the right padding goes on the box's rightmost cluster and the
/// left padding on the cluster left of the box.
#[derive(Clone, Copy)]
enum ChipEdge {
    Right,
    Left,
}

/// Each cluster's extra letter spacing that keeps padded run boxes' sides clear (`text_chips`),
/// in text order: `edges` names, for a box, those clusters on each line it spans. A box's right
/// padding meets the next box's left one.
fn chip_padding(
    chips: &[TextChip<'_>],
    mut edges: impl FnMut(&TextChip<'_>, &mut dyn FnMut(Range<usize>, ChipEdge)),
) -> Vec<(Range<usize>, ChipSpacing)> {
    let mut extra: Vec<(Range<usize>, ChipSpacing)> = Vec::new();
    for chip in chips {
        edges(chip, &mut |range, edge| {
            let amount = ChipSpacing::from_px(match edge {
                ChipEdge::Right => chip.padding[1],
                ChipEdge::Left => chip.padding[3],
            });
            if amount.0 == 0 {
                return;
            }
            match extra.iter_mut().find(|(at, _)| *at == range) {
                Some((_, total)) => *total = total.saturating_add(amount),
                None => extra.push((range, amount)),
            }
        });
    }
    extra.sort_unstable_by_key(|(range, _)| range.start);
    extra
}

/// `chip_padding`'s clusters as the unpadded `layout`'s lines (broken where the text breaks)
/// order them: on each line of the box, its rightmost cluster and the one left of it. A line
/// that wraps elsewhere keeps no room for a side its spacing went to another line for
/// (`draw_chip` paints none there).
fn visual_chip_edges(
    layout: &Layout<TextBrush>,
    content: &str,
    chip: &TextChip<'_>,
    chips: &[TextChip<'_>],
    edge: &mut dyn FnMut(Range<usize>, ChipEdge),
) {
    let ink =
        |cluster: &parley::Cluster<'_, TextBrush>| !content[cluster.text_range()].contains('\n');
    for line in layout.lines() {
        let range = line.text_range();
        if range.end <= chip.range.start || chip.range.end <= range.start {
            continue;
        }
        let clusters: Vec<parley::Cluster<'_, TextBrush>> =
            line.runs().flat_map(|run| run.visual_clusters()).collect();
        let inside = |cluster: &parley::Cluster<'_, TextBrush>| {
            chip.range.contains(&cluster.text_range().start) && ink(cluster)
        };
        let Some(left) = clusters.iter().position(inside) else {
            continue;
        };
        let right = clusters.iter().rposition(inside).unwrap_or(left);
        edge(
            spaced_range(&clusters[right], &chip.range, true, chips),
            ChipEdge::Right,
        );
        if let Some(before) = left.checked_sub(1).map(|index| &clusters[index])
            && ink(before)
        {
            edge(
                spaced_range(before, &chip.range, false, chips),
                ChipEdge::Left,
            );
        }
    }
}

/// The text whose letter spacing keeps a box's side clear beside `cluster` (`inside` the box
/// or out of it): all of the atom it shapes in (a ligature, which spacing a part of would break)
/// when that lies on its side of the box and no box of `chips` has a side inside it, else the
/// cluster alone, as CSS breaks shaping at a padded box's side.
fn spaced_range(
    cluster: &parley::Cluster<'_, TextBrush>,
    chip: &Range<usize>,
    inside: bool,
    chips: &[TextChip<'_>],
) -> Range<usize> {
    let mut first = *cluster;
    while first.is_ligature_continuation()
        && let Some(previous) = first.previous_logical()
    {
        first = previous;
    }
    let mut last = *cluster;
    while let Some(next) = last
        .next_logical()
        .filter(parley::Cluster::is_ligature_continuation)
    {
        last = next;
    }
    let atom = first.text_range().start..last.text_range().end;
    let own_side = if inside {
        chip.start <= atom.start && atom.end <= chip.end
    } else {
        atom.end <= chip.start || chip.end <= atom.start
    };
    let splits = |at: usize| atom.start < at && at < atom.end;
    let whole = own_side
        && !chips
            .iter()
            .any(|other| splits(other.range.start) || splits(other.range.end));
    if whole { atom } else { cluster.text_range() }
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

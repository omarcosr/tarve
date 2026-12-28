use crate::{
    paint::{FauxBold, PaintGlyph, PaintTarget},
    protocol::{Node, NodeKey, NodeKind, NodeStyle, StyleKey, StyleRead},
    rich::{
        DiffRow, DiffRowKind, FirstChange, MarkdownBlock, MarkdownBlockKind, RichContent, Span,
        TaskMarker, ToneRole,
    },
    syntax::HighlightKind,
};
use parley::{
    FontContext, FontFamily, FontStyle, FontWeight, GenericFamily, Layout, LayoutContext,
    LineHeight, PositionedLayoutItem, StyleProperty,
    fontique::{FallbackKey, Language, Script},
    layout::{Affinity, Cursor, Selection},
};
#[cfg(feature = "fxhash")]
use rustc_hash::{FxHashMap as HashMap, FxHashSet as HashSet};
#[cfg(not(feature = "fxhash"))]
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use unicode_segmentation::UnicodeSegmentation;
use vello::{
    kurbo::{Affine, BezPath, Rect, RoundedRect, Stroke},
    peniko::{Color, Fill},
};

/// Run colour, plus CSS `vertical-align: super | sub`: `.1` is the baseline
/// shift (px, up) and `.2` the run's own line box height (px). `.4` is the part of the
/// characters' letter spacing that keeps padded run boxes' sides clear (`shape::chip_padding`);
/// `draw_chip` paints a side only in it or past a line's end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextBrush(
    pub Option<String>,
    pub f32,
    pub f32,
    pub DecorationStyle,
    pub ChipSpacing,
);

// Each style of every layout holds three brushes (its own, underline's and strikethrough's):
// `.4` fits in what was alignment padding, so no text pays for padded run boxes.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    std::mem::size_of::<TextBrush>() == 40
        && std::mem::size_of::<parley::Style<TextBrush>>() == 200
);
#[cfg(target_pointer_width = "32")]
const _: () = assert!(
    std::mem::size_of::<TextBrush>() == 24
        && std::mem::size_of::<parley::Style<TextBrush>>() == 148
);

impl TextBrush {
    pub fn color(color: String) -> Self {
        Self(
            Some(color),
            0.0,
            0.0,
            DecorationStyle::Solid,
            ChipSpacing(0),
        )
    }
}

/// A padded run box's side kept clear, in sixteenths of a pixel: two bytes keep `TextBrush` its
/// size, and a sixteenth is finer than a device pixel at any scale a screen uses. Up to
/// `u16::MAX` sixteenths (4095.9375px); a wider side clamps.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ChipSpacing(pub u16);

impl ChipSpacing {
    const STEPS_PER_PX: f32 = 16.0;

    /// The nearest step to `px`, clamped to `[0, u16::MAX]` steps.
    pub fn from_px(px: f32) -> Self {
        Self(
            (px * Self::STEPS_PER_PX)
                .round()
                .clamp(0.0, f32::from(u16::MAX)) as u16,
        )
    }

    pub fn px(self) -> f32 {
        f32::from(self.0) / Self::STEPS_PER_PX
    }

    /// Both sides' steps together, clamped as `from_px` clamps.
    pub fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }
}

/// CSS `text-decoration-style`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum DecorationStyle {
    #[default]
    Solid,
    Double,
    Dotted,
    Dashed,
    Wavy,
}

impl DecorationStyle {
    pub fn parse(value: &str) -> Self {
        match value {
            "double" => Self::Double,
            "dotted" => Self::Dotted,
            "dashed" => Self::Dashed,
            "wavy" => Self::Wavy,
            _ => Self::Solid,
        }
    }
}

/// One decoration line from x0 to x1 whose top edge is y, drawn like Chromium:
/// dotted is round dots one thickness wide with equal gaps, dashed is 3:1, double
/// is two lines a thickness apart, wavy a sine of amplitude ~thickness.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_decoration<P: PaintTarget>(
    target: &mut P,
    transform: Affine,
    color: Color,
    x0: f64,
    x1: f64,
    y: f64,
    thickness: f64,
    style: DecorationStyle,
) {
    if x1 <= x0 {
        return;
    }
    match style {
        DecorationStyle::Solid => target.fill(
            Fill::NonZero,
            transform,
            color,
            &Rect::new(x0, y, x1, y + thickness),
        ),
        DecorationStyle::Double => {
            target.fill(
                Fill::NonZero,
                transform,
                color,
                &Rect::new(x0, y, x1, y + thickness),
            );
            let y2 = y + thickness * 2.0;
            target.fill(
                Fill::NonZero,
                transform,
                color,
                &Rect::new(x0, y2, x1, y2 + thickness),
            );
        }
        DecorationStyle::Dotted | DecorationStyle::Dashed => {
            let (dash, gap) = if style == DecorationStyle::Dotted {
                (thickness, thickness)
            } else {
                (thickness * 3.0, thickness)
            };
            let mut x = x0;
            while x < x1 {
                let end = (x + dash).min(x1);
                // Browsers draw thin dotted lines as square dots: a round dot a pixel
                // wide antialiases into a grey smear (and does, on the CPU renderer).
                if style == DecorationStyle::Dotted && thickness >= 3.0 {
                    let r = thickness / 2.0;
                    target.fill(
                        Fill::NonZero,
                        transform,
                        color,
                        &vello::kurbo::Circle::new((x + r, y + r), r),
                    );
                } else if style == DecorationStyle::Dotted {
                    // Snap square dots to whole device pixels: at fractional scales an
                    // unsnapped 1px dot straddles two pixels and antialiases to grey.
                    target.cache_pin();
                    let [sx, _, _, sy, tx, ty] = transform.as_coeffs();
                    let snap = |v: f64, s: f64, t: f64| ((v * s + t).round() - t) / s;
                    let (sx, sy) = (sx.abs().max(1e-6), sy.abs().max(1e-6));
                    let x0 = snap(x, sx, tx);
                    let y0 = snap(y, sy, ty);
                    let side_x = ((thickness * sx).round().max(1.0)) / sx;
                    let side_y = ((thickness * sy).round().max(1.0)) / sy;
                    target.fill(
                        Fill::NonZero,
                        transform,
                        color,
                        &Rect::new(x0, y0, x0 + side_x, y0 + side_y),
                    );
                } else {
                    target.fill(
                        Fill::NonZero,
                        transform,
                        color,
                        &Rect::new(x, y, end, y + thickness),
                    );
                }
                x += dash + gap;
            }
        }
        DecorationStyle::Wavy => {
            let amplitude = thickness.max(1.0);
            let wavelength = amplitude * 4.0;
            let mut path = vello::kurbo::BezPath::new();
            let mid = y + thickness / 2.0;
            path.move_to((x0, mid));
            let mut x = x0;
            let mut up = true;
            while x < x1 {
                let next = (x + wavelength / 2.0).min(x1);
                let peak = if up { mid - amplitude } else { mid + amplitude };
                path.quad_to(((x + next) / 2.0, peak), (next, mid));
                x = next;
                up = !up;
            }
            target.stroke(
                &vello::kurbo::Stroke::new(thickness),
                transform,
                color,
                &path,
            );
        }
    }
}

/// Extra space a line needs above and below for raised and lowered runs, as
/// CSS grows a line box to contain shifted inline boxes. Per line: (top, bottom).
pub(crate) fn shifted_line_extents(layout: &Layout<TextBrush>) -> Option<Vec<(f32, f32)>> {
    // Nearly every text has no shifted run: the layout's few styles say so without walking
    // its lines and runs.
    if layout.styles().iter().all(|style| style.brush.1 == 0.0) {
        return None;
    }
    let mut any = false;
    let extents = layout
        .lines()
        .map(|line| {
            let metrics = line.metrics();
            let above = metrics.baseline - metrics.block_min_coord;
            let below = metrics.block_max_coord - metrics.baseline;
            let (mut top, mut bottom) = (0.0f32, 0.0f32);
            for item in line.items() {
                let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let TextBrush(_, shift, line_box, ..) = &glyph_run.style().brush;
                if *shift == 0.0 {
                    continue;
                }
                any = true;
                let run = glyph_run.run().font_metrics();
                let half = (line_box - (run.ascent + run.descent)) / 2.0;
                top = top.max(run.ascent + half + shift - above);
                bottom = bottom.max(run.descent + half - shift - below);
            }
            (top.max(0.0), bottom.max(0.0))
        })
        .collect();
    any.then_some(extents)
}

/// Moves a layout-space y (selection, caret) onto the line it belongs to once
/// shifted runs have grown the lines above it.
pub(crate) fn shifted_y(layout: &Layout<TextBrush>, y: f64) -> f64 {
    let Some(extents) = shifted_line_extents(layout) else {
        return y;
    };
    let (offsets, _) = shifted_line_offsets(&extents);
    for (index, line) in layout.lines().enumerate() {
        if y < f64::from(line.metrics().block_max_coord) || index + 1 == offsets.len() {
            return y + f64::from(offsets[index]);
        }
    }
    y
}

/// Where `layout`'s lines reach sideways, from the left of the leftmost to the right of the
/// rightmost, as a selection of them all covers (`(f32::MAX, f32::MIN)` with none).
fn layout_line_extent(layout: &Layout<TextBrush>) -> (f32, f32) {
    layout
        .lines()
        .fold((f32::MAX, f32::MIN), |(low, high), line| {
            let metrics = line.metrics();
            let left = metrics.offset + metrics.inline_min_coord;
            (low.min(left), high.max(left + metrics.advance))
        })
}

/// The boxes covering bytes `start..end` of `layout`, one per line part, on their lines.
fn layout_range_rects(
    layout: &Layout<TextBrush>,
    start: usize,
    end: usize,
) -> Vec<parley::BoundingBox> {
    let anchor = Cursor::from_byte_index(layout, start, Affinity::Downstream);
    let focus = Cursor::from_byte_index(layout, end, Affinity::Upstream);
    Selection::new(anchor, focus)
        .geometry(layout)
        .into_iter()
        .map(|(mut rect, _)| {
            let dy = shifted_y(layout, rect.y0) - rect.y0;
            rect.y0 += dy;
            rect.y1 += dy;
            rect
        })
        .collect()
}

/// Cumulative offset of each line once shifted runs have grown the lines above it.
pub(crate) fn shifted_line_offsets(extents: &[(f32, f32)]) -> (Vec<f32>, f32) {
    let mut offsets = Vec::with_capacity(extents.len());
    let mut total = 0.0;
    for (top, bottom) in extents {
        offsets.push(total + top);
        total += top + bottom;
    }
    (offsets, total)
}

pub struct DiffPaintArea {
    pub rect: Rect,
    pub clip: Rect,
    pub origin: (f64, f64),
}

pub struct TextDrawArea {
    pub origin: (f64, f64),
    pub width: f32,
    pub visible_y: (f64, f64),
    pub scroll_x: f64,
    /// An `Input` being edited shows its whole line (it scrolls): `textOverflow` cuts it at rest.
    pub editing: bool,
}

#[derive(Clone, Debug)]
pub struct TextPaintHighlight {
    pub range: Range<usize>,
    pub color: Color,
}

pub struct DiffPaintDecorations<'a> {
    pub selection: Option<(usize, usize)>,
    pub selection_color: Color,
    pub highlights: &'a [TextPaintHighlight],
}

#[derive(Clone, Copy)]
struct TaskMarkerPaintStyle {
    font_size: f32,
    marker_color: Color,
    check_color: Color,
}

mod chunks;
mod retained;
mod shape;
use chunks::{CHUNKED_TEXT_AREA_BYTES, ChunkedText};
#[cfg(test)]
pub(crate) const CHUNKED_TEXT_AREA_BYTES_FOR_TESTS: usize = CHUNKED_TEXT_AREA_BYTES;
pub(crate) use shape::INLINE_OBJECT;
use shape::{Preshaped, ShapeKey};

fn draw_task_markers<P: PaintTarget>(
    target: &mut P,
    layout: &Layout<TextBrush>,
    markers: &[TaskMarker],
    origin: (f64, f64),
    style: TaskMarkerPaintStyle,
    scale: f64,
) {
    let transform = Affine::scale(scale);
    let size = f64::from((style.font_size * 0.86).clamp(10.0, 18.0));
    let border = (size * 0.105).clamp(1.25, 1.8);
    for marker in markers {
        let anchor = Cursor::from_byte_index(layout, marker.range.start, Affinity::Downstream);
        let focus = Cursor::from_byte_index(layout, marker.range.end, Affinity::Upstream);
        let Some((geometry, _)) = Selection::new(anchor, focus)
            .geometry(layout)
            .into_iter()
            .next()
        else {
            continue;
        };
        let x = origin.0 + geometry.x0 + (geometry.width() - size) * 0.5;
        let y = origin.1 + geometry.y0 + (geometry.height() - size) * 0.5;
        let rect = Rect::new(x, y, x + size, y + size);
        let rounded = RoundedRect::from_rect(rect, (size * 0.2).clamp(2.0, 3.5));
        if marker.checked {
            target.fill(Fill::NonZero, transform, style.marker_color, &rounded);
            let mut check = BezPath::new();
            check.move_to((x + size * 0.23, y + size * 0.52));
            check.line_to((x + size * 0.43, y + size * 0.70));
            check.line_to((x + size * 0.78, y + size * 0.31));
            target.stroke(
                &Stroke::new((size * 0.12).clamp(1.5, 2.2)),
                transform,
                style.check_color,
                &check,
            );
        } else {
            target.stroke(
                &Stroke::new(border),
                transform,
                style.marker_color,
                &rounded,
            );
        }
    }
}

fn block_vertical_extent(layout: &Layout<TextBrush>, range: &Range<usize>) -> Option<(f64, f64)> {
    if range.start >= range.end {
        return None;
    }
    let anchor = Cursor::from_byte_index(layout, range.start, Affinity::Downstream);
    let focus = Cursor::from_byte_index(layout, range.end, Affinity::Upstream);
    let geometry = Selection::new(anchor, focus).geometry(layout);
    Some((
        geometry.iter().map(|(rect, _)| rect.y0).reduce(f64::min)?,
        geometry.iter().map(|(rect, _)| rect.y1).reduce(f64::max)?,
    ))
}

fn markdown_block_extent(lines: &[MarkdownLine], range: &Range<usize>) -> Option<(f64, f64)> {
    let first = lines.get(lines.partition_point(|line| line.range.end <= range.start))?;
    if first.range.start >= range.end {
        return None;
    }
    let last_index = lines
        .partition_point(|line| line.range.start < range.end)
        .saturating_sub(1);
    let last = lines.get(last_index)?;
    Some((f64::from(first.y), f64::from(last.y + last.height)))
}

fn draw_markdown_blocks<P: PaintTarget>(
    target: &mut P,
    layout: &Layout<TextBrush>,
    blocks: &[MarkdownBlock],
    node: &Node,
    origin: (f64, f64),
    width: f32,
    scale: f64,
) {
    let transform = Affine::scale(scale);
    let right = origin.0 + f64::from(width);
    for block in blocks {
        let Some((top, bottom)) = block_vertical_extent(layout, &block.range) else {
            continue;
        };
        match &block.kind {
            MarkdownBlockKind::Code { .. } => target.fill(
                Fill::NonZero,
                transform,
                crate::tree::node_color(node, StyleKey::MarkdownCodeBackground, "#f6f8fa"),
                &Rect::new(
                    origin.0 - 4.0,
                    origin.1 + top - 3.0,
                    right,
                    origin.1 + bottom + 3.0,
                ),
            ),
            MarkdownBlockKind::Quote => {
                target.fill(
                    Fill::NonZero,
                    transform,
                    crate::tree::node_color(node, StyleKey::MarkdownQuoteBackground, "#f6f8fa"),
                    &Rect::new(
                        origin.0 - 4.0,
                        origin.1 + top - 2.0,
                        right,
                        origin.1 + bottom + 2.0,
                    ),
                );
                target.fill(
                    Fill::NonZero,
                    transform,
                    crate::tree::node_color(node, StyleKey::MarkdownQuoteAccent, "#64748b"),
                    &Rect::new(
                        origin.0 - 4.0,
                        origin.1 + top - 2.0,
                        origin.0 - 1.0,
                        origin.1 + bottom + 2.0,
                    ),
                );
            }
            MarkdownBlockKind::Table { rows, header } => {
                for (index, row) in rows.iter().enumerate() {
                    if let Some((row_top, row_bottom)) = block_vertical_extent(layout, row) {
                        if *header == Some(index) {
                            target.fill(
                                Fill::NonZero,
                                transform,
                                crate::tree::node_color(
                                    node,
                                    StyleKey::MarkdownTableHeaderBackground,
                                    "#f6f8fa",
                                ),
                                &Rect::new(
                                    origin.0 - 4.0,
                                    origin.1 + row_top - 2.0,
                                    right,
                                    origin.1 + row_bottom + 2.0,
                                ),
                            );
                        }
                        target.fill(
                            Fill::NonZero,
                            transform,
                            crate::tree::node_color(node, StyleKey::MarkdownTableRule, "#d0d7de"),
                            &Rect::new(
                                origin.0 - 4.0,
                                origin.1 + row_bottom + 1.0,
                                right,
                                origin.1 + row_bottom + 2.0,
                            ),
                        );
                    }
                }
            }
        }
    }
}

pub const TEXT_KEYS: &[StyleKey] = &[
    StyleKey::FontSize,
    StyleKey::FontWeight,
    StyleKey::FontFamily,
    StyleKey::LineHeight,
    StyleKey::TextAlign,
    StyleKey::FontStyle,
    StyleKey::LetterSpacing,
    StyleKey::WordSpacing,
    StyleKey::TabSize,
    StyleKey::FontVariantNumeric,
    StyleKey::FontFeatureSettings,
    StyleKey::WhiteSpace,
    StyleKey::WordBreak,
    StyleKey::OverflowWrap,
    StyleKey::TextIndent,
    StyleKey::TextOverflow,
    StyleKey::TextDecorationStyle,
    StyleKey::LineClamp,
    StyleKey::Overflow,
    StyleKey::TextDirection,
];

/// CSS `word-break` and `overflow-wrap`; nothing is pushed for their defaults.
fn push_wrap_style(builder: &mut parley::RangedBuilder<'_, TextBrush>, node: &Node) {
    match node.style.at(StyleKey::WordBreak).as_str() {
        Some("break-all") => {
            builder.push_default(StyleProperty::WordBreak(parley::WordBreak::BreakAll))
        }
        Some("keep-all") => {
            builder.push_default(StyleProperty::WordBreak(parley::WordBreak::KeepAll))
        }
        _ => {}
    }
    match node.style.at(StyleKey::OverflowWrap).as_str() {
        Some("anywhere") => {
            builder.push_default(StyleProperty::OverflowWrap(parley::OverflowWrap::Anywhere))
        }
        Some("break-word") => {
            builder.push_default(StyleProperty::OverflowWrap(parley::OverflowWrap::BreakWord))
        }
        _ => {}
    }
}

fn overflow_wrap_break_word(node: &Node) -> bool {
    node.style.at(StyleKey::OverflowWrap).is_str("break-word")
}

/// Where a text breaks for its min-content size, which layout asks as a wrap at 0: CSS
/// `overflow-wrap: break-word` breaks inside a word only where it overflows its line, so its
/// min-content width is still its longest word's (`anywhere` narrows it to a character).
fn min_content_break(layout: &Layout<TextBrush>, break_word: bool) -> f32 {
    if break_word {
        layout.calculate_content_widths().min
    } else {
        0.0
    }
}

/// CSS `white-space: nowrap | pre` keep a text node on its source lines.
pub(crate) fn text_nowrap(node: &Node) -> bool {
    node.kind == "text"
        && matches!(
            node.string(StyleKey::WhiteSpace, "normal"),
            "nowrap" | "pre"
        )
}

/// A `TextArea` with `white-space: nowrap | pre` (HTML `wrap="off"`) keeps its lines whole and
/// scrolls sideways.
pub(crate) fn field_nowrap(node: &Node) -> bool {
    node.kind == "textarea"
        && matches!(
            node.string(StyleKey::WhiteSpace, "pre-wrap"),
            "nowrap" | "pre"
        )
}

/// A run's `background` with `padding` or `radius`: a box of its own on each line it spans (CSS
/// `box-decoration-break: clone`). Adjacent runs with the same three values (a box's nested
/// runs) are one box.
pub(crate) struct TextChip<'a> {
    pub range: Range<usize>,
    pub background: Color,
    /// Top, right, bottom, left. Right and left in `ChipSpacing` steps, as the text keeps them
    /// clear.
    pub padding: [f32; 4],
    /// Top-left, top-right, bottom-right, bottom-left.
    pub radii: [f32; 4],
    style: &'a NodeStyle,
}

/// A run's background as a chip or a highlight paints it: a colour string, not a gradient.
fn run_background(style: &NodeStyle) -> Option<Color> {
    let background = style.at(StyleKey::Background);
    if background.is_string() {
        crate::tree::string_color(background)
    } else {
        None
    }
}

pub(crate) fn text_chips<'a>(runs: &[TextRun<'a>]) -> Vec<TextChip<'a>> {
    let mut chips: Vec<TextChip<'a>> = Vec::new();
    for run in runs {
        let style = run.style;
        let Some(background) = run_background(style) else {
            continue;
        };
        if style.at(StyleKey::Padding).is_null() && style.at(StyleKey::Radius).is_null() {
            continue;
        }
        if let Some(last) = chips.last_mut()
            && last.range.end == run.start
            && [StyleKey::Background, StyleKey::Padding, StyleKey::Radius]
                .iter()
                .all(|key| last.style.get(*key) == style.get(*key))
        {
            last.range.end = run.end;
            continue;
        }
        let [top, right, bottom, left] =
            crate::protocol::insets(style.at(StyleKey::Padding)).map(|side| side.max(0.0));
        let step = |side: f32| ChipSpacing::from_px(side).px();
        chips.push(TextChip {
            range: run.start..run.end,
            background,
            padding: [top, step(right), bottom, step(left)],
            radii: crate::tree::corner_radii(style.at(StyleKey::Radius)).unwrap_or([0.0; 4]),
            style,
        });
    }
    chips
}

/// Paints `chip` on each line it spans: from its glyphs' ascent to their descent, grown by its
/// padding, on the outer sides of the parts of it a line shows (bidi text splits it). A side
/// lies in the room the text keeps clear there (`shape::chip_padding`: the extra letter spacing
/// of the box's rightmost cluster, or of the cluster left of it), or past the line's end; with
/// neither (an inner side, or a line wrapped away from the room) it has none.
fn draw_chip<P: PaintTarget>(
    target: &mut P,
    layout: &Layout<TextBrush>,
    chip: &TextChip<'_>,
    origin: (f64, f64),
    scale: f64,
) {
    let [top, right, bottom, left] = chip.padding.map(f64::from);
    let [top_left, top_right, bottom_right, bottom_left] = chip.radii.map(f64::from);
    let color = chip.background;
    let offsets = shifted_line_extents(layout).map(|extents| shifted_line_offsets(&extents).0);
    let anchor = Cursor::from_byte_index(layout, chip.range.start, Affinity::Downstream);
    let focus = Cursor::from_byte_index(layout, chip.range.end, Affinity::Upstream);
    Selection::new(anchor, focus).geometry_with(layout, |rect, index| {
        let Some(line) = layout.get(index) else {
            return;
        };
        let metrics = line.metrics();
        let (mut ascent, mut descent) = (0.0_f32, 0.0_f32);
        for item in line.items() {
            if let PositionedLayoutItem::GlyphRun(glyph_run) = item {
                let range = glyph_run.run().text_range();
                if range.start < chip.range.end && chip.range.start < range.end {
                    let font = glyph_run.run().font_metrics();
                    ascent = ascent.max(font.ascent);
                    descent = descent.max(font.descent);
                }
            }
        }
        if ascent + descent <= 0.0 {
            (ascent, descent) = (
                metrics.baseline - metrics.content_block_min_coord,
                metrics.content_block_max_coord - metrics.baseline,
            );
        }
        let baseline = f64::from(metrics.baseline)
            + offsets
                .as_ref()
                .map_or(0.0, |offsets| f64::from(offsets[index]));
        let middle = ((rect.y0 + rect.y1) / 2.0) as f32;
        let at = |x: f64| {
            parley::Cluster::from_point_exact(layout, x as f32, middle).map(|(cluster, _)| cluster)
        };
        let kept =
            |cluster: parley::Cluster<'_, TextBrush>| f64::from(cluster.style().brush.4.px());
        // The spacing of its rightmost cluster (with a box right of it's left padding) lies inside
        // the line's geometry.
        let (ink_right, right) = match at(rect.x1 - 0.01)
            .filter(|cluster| chip.range.contains(&cluster.text_range().start))
            .map(kept)
        {
            Some(room) if room > 0.0 => (rect.x1 - room, right.min(room)),
            _ if at(rect.x1 + 0.01).is_none() => (rect.x1, right),
            _ => (rect.x1, 0.0),
        };
        let left = at(rect.x0 - 0.01).map_or(left, |before| left.min(kept(before)));
        let rect = Rect::new(
            origin.0 + rect.x0 - left,
            origin.1 + baseline - f64::from(ascent) - top,
            origin.0 + ink_right + right,
            origin.1 + baseline + f64::from(descent) + bottom,
        );
        target.fill(
            Fill::NonZero,
            Affine::scale(scale),
            color,
            &RoundedRect::from_rect(rect, (top_left, top_right, bottom_right, bottom_left)),
        );
    });
}

/// Lines a text node may show: `lineClamp`, or one for a single-line ellipsis.
fn text_line_clamp(node: &Node) -> Option<usize> {
    if node.kind != "text" {
        return None;
    }
    node.style
        .at(StyleKey::LineClamp)
        .as_f64()
        .filter(|n| *n >= 1.0)
        .map(|n| n as usize)
}

/// Which part of a line `text-overflow` cuts.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Elide {
    End,
    Start,
    Middle,
}

fn text_overflow(node: &Node) -> Option<Elide> {
    match node.style.at(StyleKey::TextOverflow).as_str()? {
        "ellipsis" => Some(Elide::End),
        "ellipsis-start" => Some(Elide::Start),
        "ellipsis-middle" => Some(Elide::Middle),
        _ => None,
    }
}

/// CSS `text-overflow` applies to a text box that clips its overflow, and to an `Input`'s line.
fn text_ellipsis(node: &Node) -> bool {
    match node.kind.as_str() {
        "text" => {
            text_line_clamp(node).is_some()
                || (text_overflow(node).is_some()
                    && matches!(
                        node.string(StyleKey::Overflow, "visible"),
                        "hidden" | "clip"
                    ))
        }
        "input" => text_overflow(node).is_some(),
        _ => false,
    }
}

/// A run of a text node within its text: byte offsets, its style and link id.
pub(crate) struct TextRun<'a> {
    pub start: usize,
    pub end: usize,
    pub style: &'a NodeStyle,
    pub id: Option<&'a str>,
}

/// `Node::display_text`, borrowed unless it is a password field's mask.
fn display_text(node: &Node) -> std::borrow::Cow<'_, str> {
    if node.kind == NodeKind::Input && node.input_type == crate::protocol::InputType::Password {
        std::borrow::Cow::Owned(node.display_text())
    } else {
        std::borrow::Cow::Borrowed(node.text_value())
    }
}

/// Whether a run's style hides it (CSS `visibility: hidden` on a span): laid out, but neither
/// painted nor copied.
pub(crate) fn run_hidden(style: &(impl StyleRead + ?Sized)) -> bool {
    style.at(StyleKey::Visibility).is_str("hidden")
}

/// The colour a hidden run's glyphs and lines take.
const HIDDEN_RUN: &str = "#00000000";

/// The text of `range` of `node` but what its hidden runs hold; None off character boundaries.
pub(crate) fn visible_text(node: &Node, range: Range<usize>) -> Option<String> {
    let text = node.text.get(range.clone())?;
    let runs = text_runs(node, node.text.len(), &node.text);
    if !runs.iter().any(|run| run_hidden(run.style)) {
        return Some(text.to_string());
    }
    let mut out = String::new();
    let mut at = range.start;
    for run in runs.iter().filter(|run| run_hidden(run.style)) {
        let start = run.start.clamp(at, range.end);
        out.push_str(&node.text[at..start]);
        at = at.max(run.end.min(range.end));
    }
    out.push_str(&node.text[at..range.end]);
    Some(out)
}

pub(crate) fn text_runs<'a>(node: &'a Node, len: usize, text: &str) -> Vec<TextRun<'a>> {
    let Some(runs) = &node.extra().runs else {
        return vec![];
    };
    runs.iter()
        .filter_map(|run| {
            let (start, end) = (run.start, run.end.min(len));
            (start < end && text.is_char_boundary(start) && text.is_char_boundary(end)).then_some(
                TextRun {
                    start,
                    end,
                    style: &run.style,
                    id: run.id.as_deref(),
                },
            )
        })
        .collect()
}

pub(crate) fn optical_size(size: f32) -> StyleProperty<'static, TextBrush> {
    StyleProperty::FontVariations(parley::FontVariations::Source(std::borrow::Cow::Owned(
        format!("\"opsz\" {size}"),
    )))
}

/// CSS `font-variant-numeric` and `font-feature-settings` as OpenType features
/// (`tabular-nums` → `"tnum" 1`), or None when neither asks for any.
pub(crate) fn font_features(style: &(impl StyleRead + ?Sized)) -> Option<String> {
    let mut features: Vec<String> = vec![];
    if let Some(numeric) = style.at(StyleKey::FontVariantNumeric).as_str() {
        for token in numeric.split_whitespace() {
            let tag = match token {
                "tabular-nums" => "tnum",
                "proportional-nums" => "pnum",
                "lining-nums" => "lnum",
                "oldstyle-nums" => "onum",
                "slashed-zero" => "zero",
                "diagonal-fractions" => "frac",
                "stacked-fractions" => "afrc",
                "ordinal" => "ordn",
                _ => continue,
            };
            features.push(format!("\"{tag}\" 1"));
        }
    }
    if let Some(settings) = style.at(StyleKey::FontFeatureSettings).as_str()
        && settings.trim() != "normal"
    {
        features.extend(
            settings
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty()),
        );
    }
    (!features.is_empty()).then(|| features.join(", "))
}

/// The brush a run's `style` gives its text over the text's `base` font size and line height:
/// `None` when it sets none of colour, baseline shift and decoration style.
pub(crate) fn run_brush(
    style: &(impl StyleRead + ?Sized),
    base: (f32, LineHeight),
) -> Option<TextBrush> {
    let shift = style.at(StyleKey::BaselineShift).as_f64().unwrap_or(0.0) as f32;
    let decoration = style
        .at(StyleKey::TextDecorationStyle)
        .as_str()
        .map_or(DecorationStyle::Solid, DecorationStyle::parse);
    let hidden = run_hidden(style);
    let foreground = style.at(StyleKey::Foreground);
    if !foreground.is_string() && shift == 0.0 && decoration == DecorationStyle::Solid && !hidden {
        return None;
    }
    let size = crate::environment::scaled(style.at(StyleKey::FontSize).as_f64()).unwrap_or(base.0);
    let foreground = if hidden {
        Some(HIDDEN_RUN.to_string())
    } else {
        foreground.text().map(std::borrow::Cow::into_owned)
    };
    Some(TextBrush(
        foreground,
        shift,
        crate::environment::line_box(base.1, size),
        decoration,
        ChipSpacing(0),
    ))
}

fn push_text_style(
    builder: &mut parley::RangedBuilder<'_, TextBrush>,
    style: &(impl StyleRead + ?Sized),
    range: std::ops::Range<usize>,
    base: (f32, LineHeight),
) {
    if let Some(size) = crate::environment::scaled(style.at(StyleKey::FontSize).as_f64()) {
        builder.push(StyleProperty::FontSize(size), range.clone());
        builder.push(optical_size(size), range.clone());
    }
    if let Some(weight) = style.at(StyleKey::FontWeight).as_f64() {
        builder.push(
            StyleProperty::FontWeight(FontWeight::new(weight as f32)),
            range.clone(),
        );
    }
    match style.at(StyleKey::FontStyle).as_str() {
        Some("italic" | "oblique") => {
            builder.push(StyleProperty::FontStyle(FontStyle::Italic), range.clone())
        }
        Some("normal") => builder.push(StyleProperty::FontStyle(FontStyle::Normal), range.clone()),
        _ => {}
    }
    if let Some(family) = style.at(StyleKey::FontFamily).as_str() {
        builder.push(
            StyleProperty::FontFamily(font_family_from_name(family)),
            range.clone(),
        );
    }
    if let Some(brush) = run_brush(style, base) {
        builder.push(StyleProperty::Brush(brush), range.clone());
    }
    if let Some(spacing) = style.at(StyleKey::LetterSpacing).as_f64() {
        builder.push(StyleProperty::LetterSpacing(spacing as f32), range.clone());
    }
    if let Some(spacing) = style.at(StyleKey::WordSpacing).as_f64() {
        builder.push(StyleProperty::WordSpacing(spacing as f32), range.clone());
    }
    if let Some(features) = font_features(style) {
        builder.push(
            StyleProperty::FontFeatures(parley::FontFeatures::Source(std::borrow::Cow::Owned(
                features,
            ))),
            range.clone(),
        );
    }
    if let Some(value) = style.at(StyleKey::TextDecoration).as_str() {
        builder.push(
            StyleProperty::Underline(value.contains("underline")),
            range.clone(),
        );
        builder.push(
            StyleProperty::Strikethrough(value.contains("line-through")),
            range.clone(),
        );
    }
    // Read back by `draw_layout_with`: a brush colours the line, a size is its thickness and an
    // offset puts the underline's top edge that far below the baseline.
    let decoration_color = if run_hidden(style) {
        Some(std::borrow::Cow::Borrowed(HIDDEN_RUN))
    } else {
        style.at(StyleKey::TextDecorationColor).text()
    };
    if let Some(color) = decoration_color {
        let brush = TextBrush::color(color.into_owned());
        builder.push(
            StyleProperty::UnderlineBrush(Some(brush.clone())),
            range.clone(),
        );
        builder.push(
            StyleProperty::StrikethroughBrush(Some(brush)),
            range.clone(),
        );
    }
    if let Some(thickness) = style
        .at(StyleKey::TextDecorationThickness)
        .as_f64()
        .filter(|thickness| thickness.is_finite() && *thickness >= 0.0)
    {
        builder.push(
            StyleProperty::UnderlineSize(Some(thickness as f32)),
            range.clone(),
        );
        builder.push(
            StyleProperty::StrikethroughSize(Some(thickness as f32)),
            range.clone(),
        );
    }
    if let Some(offset) = style
        .at(StyleKey::TextUnderlineOffset)
        .as_f64()
        .filter(|offset| offset.is_finite())
    {
        builder.push(StyleProperty::UnderlineOffset(Some(offset as f32)), range);
    }
}

fn node_font_family(node: &Node, fallback: GenericFamily) -> FontFamily<'_> {
    node.optional_string(StyleKey::FontFamily)
        .map(font_family_from_name)
        .unwrap_or_else(|| fallback.into())
}

pub(crate) fn font_family_from_name(family: &str) -> FontFamily<'_> {
    match GenericFamily::parse(family) {
        // Fontconfig's `system-ui` mapping is not equally reliable across
        // Linux distributions. Preserve the native UI family elsewhere while
        // using the portable sans-serif generic on Linux.
        Some(GenericFamily::SystemUi) => default_ui_generic_family().into(),
        Some(generic) => generic.into(),
        // Android: a missing family falls back per character (digits too); sans-serif first.
        #[cfg(target_os = "android")]
        None => FontFamily::Source(format!("{family}, sans-serif").into()),
        #[cfg(not(target_os = "android"))]
        None => FontFamily::Source(family.into()),
    }
}

fn default_ui_generic_family() -> GenericFamily {
    // Fontconfig maps `system-ui` inconsistently across Linux distributions (a bad match
    // splits basic characters into per-glyph fallback faces): `sans-serif` there. Elsewhere
    // the OS font backend maps it directly (Segoe UI on Windows).
    if cfg!(target_os = "linux") {
        GenericFamily::SansSerif
    } else {
        GenericFamily::SystemUi
    }
}

fn hash_text(text: &str) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

/// Everything besides the content that shapes a text: its text style keys,
/// syntax theme, inline runs and the code gutter (a node field, not a style
/// key; without it a node that turns line numbers on keeps the geometry of the
/// unnumbered block and paints the code underneath its own numbers).
fn text_style_hash(node: &Node) -> u64 {
    let mut hasher = crate::environment::scaled_hasher();
    for key in TEXT_KEYS {
        node.style.get(*key).hash(&mut hasher);
    }
    node.extra().syntax_theme.hash(&mut hasher);
    node.extra().runs.hash(&mut hasher);
    node.extra().show_line_numbers.hash(&mut hasher);
    hasher.finish()
}

/// The shaped layout with exactly sized buffers. Parley grows its glyph,
/// cluster and run vectors while shaping and keeps the slack, more than half
/// of a retained layout; one copy right after shaping gives it back.
#[expect(
    clippy::redundant_clone,
    reason = "the clone is the point: it drops the slack capacity the shaped original keeps"
)]
fn compact(layout: Layout<TextBrush>) -> Layout<TextBrush> {
    layout.clone()
}

/// Shapes a short text on a thread of its own, once: the system font collection, the default
/// UI font and the shaper's tables load there while the window is being created, not in the
/// first layout (about half of it). The system's contrast settings, which the first view
/// compiles against, are read there first (`system_appearance::prewarm`).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn prewarm() {
    static STARTED: std::sync::Once = std::sync::Once::new();
    if std::env::var_os("TARVE_TEXT_PREWARM").is_some_and(|value| value == "0") {
        return;
    }
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("tarve-text-prewarm".into())
            .spawn(|| {
                crate::system_appearance::prewarm();
                let mut node = Node::blank("prewarm".into(), "text", Default::default());
                node.text = "Ag 0123456789".into();
                let mut engine = TextEngine::new();
                engine.prepare(&node);
                let _ = engine.measure(node.key, Some(120.0));
            });
    });
}

/// The visual lines of a broken layout of `value`, per run, for AccessKit.
fn layout_accessibility_lines(
    layout: &Layout<TextBrush>,
    value: &str,
) -> Vec<AccessibilityTextLine> {
    let lines: Vec<_> = layout
        .lines()
        .enumerate()
        .map(|(line_index, line)| {
            let line_range = line.text_range();
            let mut runs: Vec<_> = line
                .runs()
                .map(|run| (run.text_range(), run.is_rtl()))
                .collect();
            runs.sort_by_key(|(range, _)| range.start);
            if runs.is_empty() {
                runs.push((line_range.clone(), layout.is_rtl()));
            } else if let Some((range, _)) = runs.iter_mut().max_by_key(|(range, _)| range.end)
                && range.end < line_range.end
            {
                // Parley may keep a hard line break outside the shaped glyph run. AccessKit
                // requires that break to live on the final TextRun for the visual line.
                range.end = line_range.end;
            }
            (line_index, line_range, *line.metrics(), runs)
        })
        .collect();
    let mut result = Vec::with_capacity(lines.len().max(1));

    for (line_index, line_range, metrics, runs) in lines {
        let y0 = f64::from(metrics.block_min_coord);
        let y1 = f64::from(metrics.block_max_coord);
        for (mut range, right_to_left) in runs {
            range.start = range.start.max(line_range.start).min(value.len());
            range.end = range
                .end
                .min(line_range.end)
                .min(value.len())
                .max(range.start);
            let Some(run_value) = value.get(range.clone()) else {
                continue;
            };
            let mut geometry = Vec::new();

            for (local_start, grapheme) in run_value.grapheme_indices(true) {
                let start = range.start + local_start;
                let end = start + grapheme.len();
                let start_cursor = Cursor::from_byte_index(layout, start, Affinity::Downstream)
                    .geometry(layout, 1.0);
                let is_line_break = matches!(grapheme, "\n" | "\r" | "\r\n");
                let selection = if is_line_break {
                    None
                } else {
                    let anchor = Cursor::from_byte_index(layout, start, Affinity::Downstream);
                    let focus = Cursor::from_byte_index(layout, end, Affinity::Upstream);
                    Selection::new(anchor, focus)
                        .geometry(layout)
                        .into_iter()
                        .map(|(rect, _)| rect)
                        .find(|rect| rect.y1 >= y0 && rect.y0 <= y1)
                };
                let (character_x0, character_x1) = selection
                    .map(|rect| (rect.x0.min(rect.x1), rect.x0.max(rect.x1)))
                    .unwrap_or((start_cursor.x0, start_cursor.x0));
                geometry.push((character_x0, character_x1));
            }

            let fallback_x = f64::from(metrics.offset + metrics.inline_min_coord);
            let x0 = geometry
                .iter()
                .map(|(x0, _)| *x0)
                .fold(f64::INFINITY, f64::min);
            let x1 = geometry
                .iter()
                .map(|(_, x1)| *x1)
                .fold(f64::NEG_INFINITY, f64::max);
            let (x0, x1) = if x0.is_finite() && x1.is_finite() {
                (x0.min(x1), x0.max(x1))
            } else {
                (fallback_x, fallback_x)
            };
            let character_positions = geometry
                .iter()
                .map(|(character_x0, character_x1)| {
                    if right_to_left {
                        (x1 - character_x1).max(0.0) as f32
                    } else {
                        (character_x0 - x0).max(0.0) as f32
                    }
                })
                .collect();
            let character_widths = geometry
                .iter()
                .map(|(character_x0, character_x1)| (character_x1 - character_x0).max(0.0) as f32)
                .collect();

            result.push(AccessibilityTextLine {
                line_index,
                byte_range: range,
                x0,
                y0,
                x1,
                y1,
                character_positions,
                character_widths,
                right_to_left,
            });
        }
    }
    result.sort_by_key(|run| (run.byte_range.start, run.byte_range.end));
    result
}

/// What shapes a markdown line besides the node's style: its text, wrapping and spans.
fn markdown_line_key(value: &str, nowrap: bool, spans: &[Span]) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    value.hash(&mut hasher);
    nowrap.hash(&mut hasher);
    for span in spans {
        span.range.hash(&mut hasher);
        span.size.map(f32::to_bits).hash(&mut hasher);
        span.weight.map(f32::to_bits).hash(&mut hasher);
        (span.italic, span.mono, span.underline, span.strike).hash(&mut hasher);
        span.font_family.hash(&mut hasher);
        span.role.map(|role| role.key()).hash(&mut hasher);
        span.syntax.map(|kind| kind.key()).hash(&mut hasher);
        span.href.hash(&mut hasher);
    }
    hasher.finish()
}

/// Short plain texts `TextEngine::recent` keeps shaped, and the longest it keeps.
const RECENT_SHAPES: usize = 1024;
const RECENT_SHAPE_BYTES: usize = 32;
/// Sizes `TextEngine::shared_sizes` keeps before it starts over.
const SHARED_SIZES: usize = 4096;

/// Sizes a text measured to, by wrap width; reset when its layout is rebuilt.
#[derive(Default)]
struct MeasureCache {
    sizes: Vec<(Option<u32>, (f32, f32))>,
    /// Unwrapped line width and size: every wider wrap measures the same.
    natural: Option<(f32, (f32, f32))>,
    /// A text holding controls: the controls' sizes its boxes hold (`measure_inline`), and what
    /// it measured to around them, most recent last.
    inline_items: Vec<taffy::InlineItem>,
    inline: Vec<InlineMeasured>,
}

/// A text holding controls as `measure_inline` broke it at a wrap width: its size, where each
/// control lies and its first baseline.
struct InlineMeasured {
    wrap: Option<u32>,
    size: (f32, f32),
    positions: Vec<taffy::geometry::Point<f32>>,
    baseline: Option<f32>,
}

/// A paint width's ellipsized layout (`None` when the text fits), with the ellipsis advance,
/// the length of the text before its ellipsis and, when the text's end follows the ellipsis,
/// where that end starts in the text and in the layout.
type Truncated = (
    u32,
    Option<f32>,
    Option<Layout<TextBrush>>,
    usize,
    Option<(usize, usize)>,
);

/// A width a markdown was measured at (`None`: unbounded), and its size there.
type MarkdownSizeAt = (Option<f32>, (f32, f32));

pub struct TextEngine {
    measure_cache: HashMap<NodeKey, MeasureCache>,
    fonts: FontContext,
    context: LayoutContext<TextBrush>,
    /// Shaped layouts by node, shared (`Arc`): an equal text elsewhere, the recent cache and
    /// the node hold one copy; mutating one (`Arc::make_mut`) copies it only while shared.
    pub layouts: HashMap<NodeKey, Arc<Layout<TextBrush>>>,
    /// Layouts of texts set in place (`Tree::set_node_in_place`), freed after the next frame
    /// is presented (`Tree::retire_frame`): freeing a list's worth of them held up the
    /// update that replaced them.
    pub(crate) retired: Vec<Arc<Layout<TextBrush>>>,
    /// Renderings markdown lines were shaped from before, freed with `retired`: the last hold
    /// on a large one would otherwise free it in the layout that replaced it.
    pub(crate) retired_rich: Vec<Arc<RichContent>>,
    /// Texts whose layout was dropped while far offscreen (`evict`), with their first
    /// baseline: their sizes stay in `measure_cache`, and `prepare` shapes them again when
    /// they are needed (`Tree::ensure_text`).
    pub(crate) evicted: HashMap<NodeKey, Option<f32>>,
    /// New plain texts not shaped yet (`Tree::prepare_dirty_texts`): `prepare` shapes them when
    /// a layout reaches them or they paint, as `evicted` ones.
    pub(crate) unshaped: HashSet<NodeKey>,
    markdown_lines: HashMap<NodeKey, Vec<MarkdownLine>>,
    /// What each markdown's lines were shaped from.
    markdown_shaped: HashMap<NodeKey, MarkdownShaped>,
    /// The rendering each markdown's worker result landed with, not shaped yet.
    markdown_changes: HashMap<NodeKey, MarkdownChange>,
    markdown_scroll: HashMap<(NodeKey, usize), f32>,
    markdown_metrics: HashMap<NodeKey, MarkdownSizeAt>,
    /// The widths each markdown's lines were measured at since they were shaped, the last
    /// first, with their size there: its first baseline is the one at the last.
    markdown_measured: HashMap<NodeKey, Vec<MarkdownSizeAt>>,
    markdown_block_widths: HashMap<NodeKey, HashMap<usize, f32>>,
    pub(crate) diff_layouts: HashMap<NodeKey, HashMap<usize, DiffRowLayouts>>,
    pub(crate) code_gutter_layouts: HashMap<NodeKey, Vec<Layout<TextBrush>>>,
    code_gutter_widths: HashMap<NodeKey, f32>,
    /// The style hash each code gutter's numbers were shaped with.
    code_gutter_styles: HashMap<NodeKey, u64>,
    /// `Code` blocks, which are measured unwrapped and scroll sideways.
    unwrapped_code: HashSet<NodeKey>,
    diff_column_widths: HashMap<NodeKey, (String, f32, f32)>,
    pub shapes: u64,
    #[cfg(test)]
    pub markdown_painted_lines: usize,
    /// Texts left unshaped that a layout measured after all, each shaped on its own.
    #[cfg(test)]
    pub shaped_when_measured: usize,
    /// Hashes of the content and of the style a layout was shaped from:
    /// a retained copy of every text would double its memory. A markdown's or chunked text's
    /// content, kept anyway, is known by a number instead (`kept_content`): an update compares
    /// its bytes with the kept ones rather than hashing them all.
    signatures: HashMap<NodeKey, (u64, u64)>,
    /// The last number given a kept content.
    content_ids: u64,
    /// A node last shaped with each signature: an equal text (a list's 2,000 "Open"
    /// buttons) copies that layout instead of shaping again.
    shaped_by: HashMap<ShapeKey, NodeKey>,
    /// Layouts shaped ahead on worker threads (`preshape`), taken by `prepare`.
    preshaped: HashMap<ShapeKey, Preshaped>,
    /// Sizes measured from a layout equal texts share, by its address, the wrap width and the
    /// line clamp, with its unwrapped width there: a list's equal labels break their lines once
    /// per width (`measure`). Gone layouts' entries go after each frame (`prune_shared_sizes`).
    shared_sizes: HashMap<(usize, Option<u32>, Option<usize>), SharedSize>,
    /// Short plain texts shaped lately, by content and style: an animated label (a counter,
    /// a clock, a list of changing numbers) shows strings that another node shaped a frame
    /// before, when `shaped_by` no longer names a node showing them.
    recent: lru::LruCache<ShapeKey, Arc<Layout<TextBrush>>>,
    /// Font and layout contexts of the shaping workers, kept between frames.
    workers: Vec<(FontContext, LayoutContext<TextBrush>)>,
    alignments: HashMap<NodeKey, parley::Alignment>,
    /// Blurred text-shadow images by node id, with their signature and
    /// device-pixel offset from the recorder base.
    pub(crate) shadow_images: HashMap<NodeKey, (u64, vello::peniko::ImageData, (f64, f64))>,
    /// Gradient-filled text images by node id, cached like `shadow_images`.
    ink_images: HashMap<NodeKey, (u64, vello::peniko::ImageData, (f64, f64))>,
    scale_context: swash::scale::ScaleContext,
    /// Text nodes laid out on their source lines (`white-space: nowrap | pre`).
    nowrap: HashSet<NodeKey>,
    /// Text nodes with `overflow-wrap: break-word` (`measure` at min-content).
    break_word: HashSet<NodeKey>,
    /// `lineClamp` per text node.
    pub(crate) clamps: HashMap<NodeKey, usize>,
    /// How `draw` last broke and aligned each layout (wrap width bits, alignment). Anything
    /// else that breaks or replaces a layout forgets it here.
    drawn: HashMap<NodeKey, (u32, parley::Alignment)>,
    /// Layouts last broken into their unwrapped lines (shaped, or measured unwrapped).
    unwrapped: HashSet<NodeKey>,
    /// Of those, the ones aligned too (by `prepare`): a start-aligned one that fits is drawn as is.
    prealigned: HashSet<NodeKey>,
    /// `style_hash`: each text's style and its hash.
    style_hashes: HashMap<NodeKey, (crate::protocol::NodeStyle, u64)>,
    /// During `prepare_dirty`, the hash of each style by its address and the text scale: texts
    /// sharing one interned style hash it once.
    batch_style_hashes: Option<HashMap<(usize, u32), u64>>,
    /// The last `space_advance`: its font size's bits, font family and advance.
    space_advance: Option<(u32, Option<String>, f32)>,
    /// Ellipsized layout per text node and paint width (`None` when it fits), with the
    /// advance of the ellipsis in the node's style once measured.
    pub(crate) truncated: HashMap<NodeKey, Truncated>,
    /// Per text, the index a hit test (`index_at`: End, a click past a line) placed at the end
    /// of a softly wrapped line, which the next line starts with too: a caret there is drawn
    /// at the end of the line. Dropped once that text's caret is asked for at another index.
    upstream_hits: HashMap<NodeKey, usize>,
    /// A copy of a layout equal texts share, broken for measures (`measure`), with the shared
    /// one's address: measuring them never breaks (and so copies) the shared one.
    measure_scratch: Option<(std::sync::Weak<Layout<TextBrush>>, Layout<TextBrush>)>,
    /// Long text areas shaped in chunks of whole lines (`chunks.rs`); their `layouts` entry is empty.
    chunked: HashMap<NodeKey, ChunkedText>,
    /// The length from which a text area is chunked (tests compare with one layout).
    pub(crate) chunked_text_area_bytes: usize,
}

/// A shared layout's size at a width (`TextEngine::shared_sizes`), with its line width there.
type SharedSize = (std::sync::Weak<Layout<TextBrush>>, f32, (f32, f32));

/// A markdown line's size broken at a wrap width (`None`: unwrapped), and its first baseline.
type LineSize = (Option<u32>, (f32, f32), f32);

/// A markdown line's layout, the width it is broken at and its sizes, kept for reuse.
type ReusedLine = (Layout<TextBrush>, Option<Option<u32>>, Vec<LineSize>);

struct MarkdownLine {
    /// Hash of what shaped `layout` (its text, spans and wrapping): an equal line of the
    /// next content reuses it instead of shaping again.
    key: u64,
    /// The wrap width `layout` is broken at (`None` inside: unwrapped).
    broken: Option<Option<u32>>,
    range: Range<usize>,
    content_end: usize,
    nowrap: bool,
    block_start: Option<usize>,
    layout: Layout<TextBrush>,
    /// Its sizes at the last few widths it was broken at: measuring the lines at another width
    /// breaks only those not measured there before, and leaves the rest broken where they paint.
    sizes: Vec<LineSize>,
    y: f32,
    height: f32,
}

impl MarkdownLine {
    fn break_at(&mut self, wrap: Option<f32>) {
        let key = wrap.map(f32::to_bits);
        if self.broken != Some(key) {
            self.layout.break_all_lines(wrap);
            self.broken = Some(key);
        }
    }
    /// Its width and height broken at `wrap`.
    fn size(&mut self, wrap: Option<f32>) -> (f32, f32) {
        let key = wrap.map(f32::to_bits);
        if let Some((_, size, _)) = self.sizes.iter().find(|(width, ..)| *width == key) {
            return *size;
        }
        self.break_at(wrap);
        let size = (self.layout.width(), self.layout.height().max(1.0));
        let baseline = self
            .layout
            .lines()
            .next()
            .map_or(0.0, |line| line.metrics().baseline);
        if self.sizes.len() >= 4 {
            self.sizes.remove(0);
        }
        self.sizes.push((key, size, baseline));
        size
    }
    /// Its first line's baseline broken at `wrap`, if it was measured there.
    fn baseline(&self, wrap: Option<f32>) -> Option<f32> {
        let key = wrap.map(f32::to_bits);
        self.sizes
            .iter()
            .find(|(width, ..)| *width == key)
            .map(|(.., baseline)| *baseline)
    }
}

/// What a markdown's lines were shaped from: the next content compares with it directly.
struct MarkdownShaped {
    /// The node's style hash.
    style: u64,
    /// The content's number in `signatures`.
    id: u64,
    content: String,
    rich: Arc<RichContent>,
}

/// A rendering of a markdown landed from the worker, with where it first differs from the one
/// it grew from (`TextEngine::note_markdown_change`).
struct MarkdownChange {
    from: Weak<RichContent>,
    to: Weak<RichContent>,
    first: FirstChange,
}

pub(crate) struct DiffRowLayouts {
    content: Layout<TextBrush>,
    old: Option<Layout<TextBrush>>,
    new: Option<Layout<TextBrush>>,
    marker: Option<Layout<TextBrush>>,
}

/// A line of a text (`TextEngine::line_boxes`): its bytes (with the break that ends it), where
/// it starts and how far it advances, its box and baseline, and the ascent and descent of what
/// it holds.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct LineBox {
    pub range: Range<usize>,
    pub left: f32,
    pub advance: f32,
    pub top: f32,
    pub bottom: f32,
    pub baseline: f32,
    pub ascent: f32,
    pub descent: f32,
}

fn affinity(upstream: bool) -> Affinity {
    if upstream {
        Affinity::Upstream
    } else {
        Affinity::Downstream
    }
}

#[derive(Clone, Debug)]
pub(crate) struct AccessibilityTextLine {
    pub line_index: usize,
    pub byte_range: Range<usize>,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub character_positions: Vec<f32>,
    pub character_widths: Vec<f32>,
    pub right_to_left: bool,
}

fn markdown_accessibility_lines(
    line: &MarkdownLine,
    value: &str,
    first_line_index: usize,
) -> Vec<AccessibilityTextLine> {
    let layout = &line.layout;
    let mut result = Vec::new();
    for (visual_index, visual) in layout.lines().enumerate() {
        let visual_range = visual.text_range();
        let metrics = visual.metrics();
        let y0 = f64::from(line.y + metrics.block_min_coord);
        let y1 = f64::from(line.y + metrics.block_max_coord);
        let mut runs: Vec<_> = visual
            .runs()
            .map(|run| (run.text_range(), run.is_rtl()))
            .collect();
        runs.sort_by_key(|(range, _)| range.start);
        if runs.is_empty() {
            runs.push((visual_range.clone(), layout.is_rtl()));
        } else if let Some((range, _)) = runs.iter_mut().max_by_key(|(range, _)| range.end) {
            range.end = range.end.max(visual_range.end);
        }
        for (mut range, right_to_left) in runs {
            range.start = range.start.max(visual_range.start).min(value.len());
            range.end = range
                .end
                .min(visual_range.end)
                .min(value.len())
                .max(range.start);
            let Some(run_value) = value.get(range.clone()) else {
                continue;
            };
            let mut geometry = Vec::new();
            for (local_start, grapheme) in run_value.grapheme_indices(true) {
                let start = range.start + local_start;
                let end = start + grapheme.len();
                let cursor = Cursor::from_byte_index(layout, start, Affinity::Downstream)
                    .geometry(layout, 1.0);
                let selected = Selection::new(
                    Cursor::from_byte_index(layout, start, Affinity::Downstream),
                    Cursor::from_byte_index(layout, end, Affinity::Upstream),
                )
                .geometry(layout)
                .into_iter()
                .map(|(rect, _)| rect)
                .find(|rect| {
                    rect.y1 >= f64::from(metrics.block_min_coord)
                        && rect.y0 <= f64::from(metrics.block_max_coord)
                });
                let (x0, x1) = selected
                    .map(|rect| (rect.x0.min(rect.x1), rect.x0.max(rect.x1)))
                    .unwrap_or((cursor.x0, cursor.x0));
                geometry.push((x0, x1));
            }
            let fallback = f64::from(metrics.offset + metrics.inline_min_coord);
            let x0 = geometry
                .iter()
                .map(|(x0, _)| *x0)
                .fold(f64::INFINITY, f64::min);
            let x1 = geometry
                .iter()
                .map(|(_, x1)| *x1)
                .fold(f64::NEG_INFINITY, f64::max);
            let (x0, x1) = if x0.is_finite() && x1.is_finite() {
                (x0.min(x1), x0.max(x1))
            } else {
                (fallback, fallback)
            };
            let positions = geometry
                .iter()
                .map(|(left, right)| {
                    if right_to_left {
                        (x1 - right).max(0.0) as f32
                    } else {
                        (left - x0).max(0.0) as f32
                    }
                })
                .collect();
            let widths = geometry
                .iter()
                .map(|(left, right)| (right - left).max(0.0) as f32)
                .collect();
            result.push(AccessibilityTextLine {
                line_index: first_line_index + visual_index,
                byte_range: line.range.start + range.start..line.range.start + range.end,
                x0,
                y0,
                x1,
                y1,
                character_positions: positions,
                character_widths: widths,
                right_to_left,
            });
        }
    }
    result
}

fn alignment_for_node(node: &Node) -> parley::Alignment {
    // `direction: rtl` makes every paragraph right-to-left, so its start is the right edge
    // (an empty field's caret goes there too, `empty_caret_x`).
    let rtl = node.rtl();
    match node.string(StyleKey::TextAlign, "start") {
        "center" => parley::Alignment::Center,
        "end" if rtl => parley::Alignment::Left,
        "end" => parley::Alignment::End,
        "justify" => parley::Alignment::Justify,
        // Physical edges: they do not flip for right-to-left text.
        "left" => parley::Alignment::Left,
        "right" => parley::Alignment::Right,
        // The front ends resolve `match-parent` to the parent's value; one that reaches the
        // tree unresolved has no parent value, so it is the initial `start` against the
        // node's direction.
        _ if rtl => parley::Alignment::Right,
        "match-parent" => parley::Alignment::Left,
        _ => parley::Alignment::Start,
    }
}

/// Breaks `layout` at `width` with `align`: parley aligns lines while it breaks them.
pub(super) fn break_aligned<B: parley::Brush>(
    layout: &mut parley::Layout<B>,
    width: Option<f32>,
    align: parley::Alignment,
) {
    layout.set_alignment(align, parley::AlignmentOptions::default());
    layout.break_all_lines(width);
}

/// Whether `break_aligned(layout, width, align)` would leave the lines and their positions as they
/// are: broken so already, or start-aligned left to right with no line wrapped and every line
/// within `width` (lines that did not wrap stay whole at any width they fit).
fn breaks_as_is<B: parley::Brush>(
    layout: &parley::Layout<B>,
    width: Option<f32>,
    align: parley::Alignment,
) -> bool {
    if layout.alignment() != Some(align) {
        return false;
    }
    if layout.layout_max_advance().to_bits() == width.unwrap_or(f32::MAX).to_bits() {
        return true;
    }
    matches!(align, parley::Alignment::Start | parley::Alignment::Left)
        && !layout.is_rtl()
        && width.is_none_or(|width| width >= layout.width())
        && layout.lines().all(|line| {
            !matches!(
                line.break_reason(),
                parley::BreakReason::Regular | parley::BreakReason::Emergency
            )
        })
}

/// Applies `align` to an already broken `layout`, breaking it again at the width it was last
/// broken at only when its lines carry another alignment.
fn realign<B: parley::Brush>(layout: &mut parley::Layout<B>, align: parley::Alignment) {
    if layout.alignment() == Some(align) {
        return;
    }
    let width = layout.alignment().map(|_| layout.layout_max_advance());
    break_aligned(layout, width, align);
}

fn default_syntax_color(kind: HighlightKind) -> &'static str {
    match kind {
        HighlightKind::Comment => "#6e7781",
        HighlightKind::Keyword => "#cf222e",
        HighlightKind::String => "#0a3069",
        HighlightKind::StringSpecial => "#0550ae",
        HighlightKind::Escape => "#953800",
        HighlightKind::Number | HighlightKind::Boolean | HighlightKind::Constant => "#0550ae",
        HighlightKind::Type
        | HighlightKind::TypeBuiltin
        | HighlightKind::Constructor
        | HighlightKind::Function
        | HighlightKind::Macro => "#8250df",
        HighlightKind::FunctionBuiltin => "#6639ba",
        HighlightKind::Property | HighlightKind::VariableSpecial | HighlightKind::Label => {
            "#953800"
        }
        HighlightKind::Variable | HighlightKind::Parameter | HighlightKind::Embedded => "#24292f",
        HighlightKind::Operator | HighlightKind::Invalid => "#cf222e",
        HighlightKind::Punctuation => "#57606a",
        HighlightKind::Tag => "#116329",
        HighlightKind::Attribute => "#0550ae",
    }
}

fn syntax_color(node: &Node, kind: HighlightKind) -> &str {
    node.extra()
        .syntax_theme
        .color(kind)
        .unwrap_or_else(|| default_syntax_color(kind))
}

/// Colour for a semantic markdown role.
///
/// The parser emits a role, never a hex literal, so one document stays correct
/// under a light and a dark theme. A style key overrides the fallback.
fn role_color(node: &Node, role: ToneRole) -> String {
    let text = |key: StyleKey| node.style.at(key).text();
    let fallback = || match role {
        ToneRole::Code => text(StyleKey::Foreground).unwrap_or_else(|| "#24292f".into()),
        ToneRole::InlineCode => "#0a3069".into(),
        ToneRole::Link => "#0969da".into(),
        ToneRole::Quote | ToneRole::Muted => {
            text(StyleKey::MutedForeground).unwrap_or_else(|| "#57606a".into())
        }
    };
    StyleKey::from_name(role.key())
        .and_then(text)
        .unwrap_or_else(fallback)
        .into_owned()
}

/// A task list marker's colour: `taskMarkerColor`, else the text's `foreground`.
fn task_marker_color(node: &Node) -> Color {
    crate::tree::string_color(node.style.at(StyleKey::TaskMarkerColor))
        .unwrap_or_else(|| crate::tree::node_color(node, StyleKey::Foreground, "#18181b"))
}

/// Background and foreground for a diff row kind, both overridable per style.
fn diff_row_colors(node: &Node, kind: DiffRowKind) -> (Option<Color>, Option<Color>) {
    use StyleKey::*;
    let (background, foreground) = match kind {
        DiffRowKind::Header => (DiffHeaderBackground, DiffHeaderForeground),
        DiffRowKind::Notice => (DiffNoticeBackground, DiffNoticeForeground),
        DiffRowKind::Hunk => (DiffHunkBackground, DiffHunkForeground),
        DiffRowKind::Added => (DiffAddedBackground, DiffAddedForeground),
        DiffRowKind::Removed => (DiffRemovedBackground, DiffRemovedForeground),
        DiffRowKind::Context | DiffRowKind::Meta | DiffRowKind::ShowMore => return (None, None),
    };
    (
        crate::tree::optional_color(node, background),
        crate::tree::optional_color(node, foreground),
    )
}

/// Accent bar colour for a changed row. Context rows keep an invisible spacer so
/// the columns always line up.
fn diff_accent_color(node: &Node, kind: DiffRowKind) -> Option<Color> {
    match kind {
        DiffRowKind::Added => Some(crate::tree::node_color(
            node,
            StyleKey::DiffAddedAccent,
            "#2da44e",
        )),
        DiffRowKind::Removed => Some(crate::tree::node_color(
            node,
            StyleKey::DiffRemovedAccent,
            "#cf222e",
        )),
        _ => None,
    }
}

fn push_span(
    builder: &mut parley::RangedBuilder<'_, TextBrush>,
    span: &Span,
    node: &Node,
    base_size: f32,
) {
    let range = span.range.clone();
    if let Some(scale) = span.size {
        builder.push(StyleProperty::FontSize(base_size * scale), range.clone());
    }
    if let Some(weight) = span.weight {
        builder.push(
            StyleProperty::FontWeight(FontWeight::new(weight)),
            range.clone(),
        );
    }
    if span.italic {
        builder.push(StyleProperty::FontStyle(FontStyle::Italic), range.clone());
    }
    if span.mono {
        builder.push(
            StyleProperty::FontFamily(GenericFamily::Monospace.into()),
            range.clone(),
        );
    }
    if let Some(font_family) = &span.font_family {
        builder.push(
            StyleProperty::FontFamily(font_family_from_name(font_family)),
            range.clone(),
        );
    }
    if let Some(kind) = span.syntax {
        builder.push(
            StyleProperty::Brush(TextBrush::color(syntax_color(node, kind).to_string())),
            range.clone(),
        );
    } else if let Some(role) = span.role {
        builder.push(
            StyleProperty::Brush(TextBrush::color(role_color(node, role))),
            range.clone(),
        );
    }
    if span.underline {
        builder.push(StyleProperty::Underline(true), range.clone());
    }
    if span.strike {
        builder.push(StyleProperty::Strikethrough(true), range);
    }
}

pub(crate) fn draw_layout<P: PaintTarget>(
    target: &mut P,
    layout: &Layout<TextBrush>,
    origin: (f64, f64),
    fallback: Color,
    scale: f64,
) {
    draw_layout_with(target, layout, origin, fallback, scale, false);
}

/// The transform of a run's glyphs. A run in a face its family lacks slants for italic
/// (`synthesis`) about its baseline: the slant rides in the transform every target receives,
/// including the shadow and gradient rasterizer (`shadow::rasterize`).
pub(crate) fn synthetic_glyph_transform(
    transform: Affine,
    synthesis: parley::fontique::Synthesis,
    baseline: f32,
) -> Affine {
    match synthesis.skew() {
        Some(degrees) => {
            let baseline = f64::from(baseline);
            transform
                * Affine::translate((0.0, baseline))
                * Affine::skew(-f64::from(degrees).to_radians().tan(), 0.0)
                * Affine::translate((0.0, -baseline))
        }
        None => transform,
    }
}

/// How far sideways a faux bold run is drawn a second time: Chrome's (Skia's) faux bold
/// widens a glyph by 1/24 of its size up to 9px, easing to 1/32 from 36px.
pub(crate) fn synthetic_bold_offset(font_size: f32) -> f64 {
    let t = ((font_size - 9.0) / 27.0).clamp(0.0, 1.0);
    f64::from(font_size * (1.0 / 24.0 + (1.0 / 32.0 - 1.0 / 24.0) * t))
}

/// Whether `font` draws colour glyphs (emoji): a faux bold second pass would smear them.
pub(crate) fn is_color_font(font: &parley::FontData) -> bool {
    swash::FontRef::from_index(font.data.data(), font.index as usize).is_some_and(|font| {
        [b"COLR", b"CBDT", b"sbix", b"SVG "]
            .into_iter()
            .any(|tag| font.table(swash::tag_from_bytes(tag)).is_some())
    })
}

/// `solid` paints every run in `fallback`, ignoring per-span brushes; used
/// for text shadows so rich spans keep one shadow colour.
fn draw_layout_with<P: PaintTarget>(
    target: &mut P,
    layout: &Layout<TextBrush>,
    origin: (f64, f64),
    fallback: Color,
    scale: f64,
    solid: bool,
) {
    let offsets = shifted_line_extents(layout).map(|extents| shifted_line_offsets(&extents).0);
    let mut glyphs: Vec<PaintGlyph> = Vec::new();
    let mut coords: Vec<i16> = Vec::new();
    for (index, line) in layout.lines().enumerate() {
        let line_offset = offsets.as_ref().map_or(0.0, |offsets| offsets[index]);
        for item in line.items() {
            if let PositionedLayoutItem::GlyphRun(glyph_run) = item {
                let run = glyph_run.run();
                let dy = line_offset - glyph_run.style().brush.1;
                let origin = (origin.0, origin.1 + f64::from(dy));
                glyphs.clear();
                glyphs.extend(glyph_run.positioned_glyphs().map(|glyph| PaintGlyph {
                    id: glyph.id,
                    x: glyph.x,
                    y: glyph.y,
                }));
                let color = if solid {
                    fallback
                } else {
                    glyph_run
                        .style()
                        .brush
                        .0
                        .as_deref()
                        .map(crate::tree::color)
                        .unwrap_or(fallback)
                };
                coords.clear();
                coords.extend(run.normalized_coords().iter().map(|coord| coord.to_bits()));
                let transform = synthetic_glyph_transform(
                    Affine::scale(scale) * Affine::translate(origin),
                    run.synthesis(),
                    glyph_run.baseline(),
                );
                let embolden = run.synthesis().embolden() && !is_color_font(run.font());
                let x0 = origin.0 + f64::from(glyph_run.offset());
                let x1 = x0 + f64::from(glyph_run.advance());
                if embolden {
                    let size = f64::from(run.font_size());
                    let metrics = run.font_metrics();
                    let baseline = origin.1 + f64::from(glyph_run.baseline());
                    target.draw_bold_glyphs(
                        run.font(),
                        run.font_size(),
                        &coords,
                        transform,
                        color,
                        &glyphs,
                        &FauxBold {
                            offset: synthetic_bold_offset(run.font_size()),
                            bounds: Rect::new(
                                x0 - size,
                                baseline - f64::from(metrics.ascent.abs()) - size,
                                x1 + size,
                                baseline + f64::from(metrics.descent.abs()) + size,
                            ),
                            bounds_transform: Affine::scale(scale),
                        },
                    );
                } else {
                    target.draw_glyphs(
                        run.font(),
                        run.font_size(),
                        &coords,
                        transform,
                        color,
                        &glyphs,
                    );
                }
                if x1 > x0 {
                    let baseline = origin.1 + f64::from(glyph_run.baseline());
                    // `auto` thickness, and the underline's `auto` place below the baseline.
                    let auto = f64::from((run.font_size() * 0.07).clamp(1.0, 2.0));
                    let style = glyph_run.style().brush.3;
                    // `textDecorationColor`, `textDecorationThickness` and `textUnderlineOffset`
                    // ride in the decoration (`push_text_style`).
                    let paint = |decoration: &parley::Decoration<TextBrush>| {
                        let decoration_color = match &decoration.brush.0 {
                            Some(brush) if !solid => crate::tree::color(brush),
                            _ => color,
                        };
                        (decoration_color, decoration.size.map_or(auto, f64::from))
                    };
                    if let Some(underline) = &glyph_run.style().underline {
                        let (color, thickness) = paint(underline);
                        let y = baseline + underline.offset.map_or(auto, f64::from);
                        draw_decoration(
                            target,
                            Affine::scale(scale),
                            color,
                            x0,
                            x1,
                            y,
                            thickness,
                            style,
                        );
                    }
                    if let Some(strikethrough) = &glyph_run.style().strikethrough {
                        let (color, thickness) = paint(strikethrough);
                        let y = baseline - f64::from(run.font_size() * 0.3);
                        draw_decoration(
                            target,
                            Affine::scale(scale),
                            color,
                            x0,
                            x1,
                            y,
                            thickness,
                            style,
                        );
                    }
                }
            }
        }
    }
}

fn diff_line_height(node: &Node) -> f32 {
    node.line_height_px(node.font_size(13.0), 1.5).max(1.0)
}

const DIFF_ACCENT_WIDTH: f64 = 3.0;
const DIFF_MARKER_WIDTH: f64 = 24.0;
const CODE_GUTTER_PADDING: f32 = 8.0;
// Shaped monospace digits keep a small right side-bearing. Nudging only the
// number paint origin makes the visible ink sit at the intended optical gap
// while leaving source geometry, clipping, scrolling, and hit-testing intact.
const CODE_GUTTER_OPTICAL_X: f64 = 1.0;
// Monospace digits can sit optically a touch higher than braces and lowercase
// code at the same mathematical baseline. Keep the typographic baseline math
// exact, then move only the painted gutter ink by one physical pixel.
const CODE_GUTTER_OPTICAL_Y_PX: f64 = 1.0;

fn diff_content_inset(node: &Node, max_line_number: u32) -> f64 {
    f64::from(diff_gutter_width(node, max_line_number)) * 2.0
        + DIFF_ACCENT_WIDTH
        + DIFF_MARKER_WIDTH
}

/// Fonts for the browser build. There is no system font database on wasm32, so the
/// page registers font files before creating a tree; every `TextEngine` sees them.
#[cfg(target_arch = "wasm32")]
pub(crate) mod web_fonts {
    use parley::fontique::{Blob, FamilyId, GenericFamily};
    use std::sync::{Arc, Mutex};

    static FONTS: Mutex<Vec<(Blob<u8>, Vec<GenericFamily>)>> = Mutex::new(Vec::new());

    pub(crate) fn register(bytes: Vec<u8>, generics: Vec<GenericFamily>) {
        FONTS
            .lock()
            .unwrap()
            .push((Blob::new(Arc::new(bytes)), generics));
    }

    /// How many fonts are registered: a context made with fewer lacks some.
    pub(crate) fn len() -> usize {
        FONTS.lock().unwrap().len()
    }

    pub(crate) fn context() -> parley::FontContext {
        let mut fonts = parley::FontContext::new();
        let mut generic_families: Vec<(GenericFamily, Vec<FamilyId>)> = Vec::new();
        for (blob, generics) in FONTS.lock().unwrap().iter() {
            let families: Vec<FamilyId> = fonts
                .collection
                .register_fonts(blob.clone(), None)
                .into_iter()
                .map(|(family, _)| family)
                .collect();
            for generic in generics {
                match generic_families
                    .iter_mut()
                    .find(|(known, _)| known == generic)
                {
                    Some((_, ids)) => ids.extend(families.iter().copied()),
                    None => generic_families.push((*generic, families.clone())),
                }
            }
        }
        for (generic, ids) in generic_families {
            fonts
                .collection
                .set_generic_families(generic, ids.into_iter());
        }
        fonts
    }
}

#[cfg(test)]
thread_local! {
    /// Font contexts made on this thread: each builds a collection (the system's font index).
    pub(crate) static CONTEXTS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Fonts the app ships (`createApp(view, { fonts })`), registered before the
/// tree exists so every `TextEngine` resolves them by family name.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod app_fonts {
    use parley::fontique::Blob;
    use std::sync::{Arc, Mutex};

    static FONTS: Mutex<Vec<Blob<u8>>> = Mutex::new(Vec::new());

    /// Registers a font, once: the same bytes again (the app's fonts the text layout API took
    /// before the window did) add nothing. Whether it was new.
    pub(crate) fn register(bytes: impl AsRef<[u8]> + Send + Sync + 'static) -> bool {
        let mut fonts = FONTS.lock().unwrap();
        if fonts.iter().any(|blob| blob.data() == bytes.as_ref()) {
            return false;
        }
        fonts.push(Blob::new(Arc::new(bytes)));
        true
    }

    /// How many fonts are registered: a context made with fewer lacks some.
    pub(crate) fn len() -> usize {
        FONTS.lock().unwrap().len()
    }

    pub(crate) fn context() -> parley::FontContext {
        #[cfg(test)]
        super::CONTEXTS_MADE.with(|made| made.set(made.get() + 1));
        let mut fonts = parley::FontContext::new();
        #[cfg(target_os = "android")]
        android_monospace(&mut fonts.collection);
        for blob in FONTS.lock().unwrap().iter() {
            fonts.collection.register_fonts(blob.clone(), None);
        }
        fonts
    }

    /// fontique maps `monospace` on Android to the fonts.xml family name, which holds no
    /// fonts (they are scanned under their own names), so monospace text fell back glyph
    /// by glyph to Roboto: proportional code, misaligned table columns, spread-out digits.
    #[cfg(target_os = "android")]
    fn android_monospace(collection: &mut parley::fontique::Collection) {
        use parley::fontique::GenericFamily;
        let ids: Vec<_> = ["Droid Sans Mono", "Cutive Mono", "Noto Sans Mono"]
            .into_iter()
            .filter_map(|name| collection.family_by_name(name))
            .filter(|family| !family.fonts().is_empty())
            .map(|family| family.id())
            .collect();
        if !ids.is_empty() {
            collection.set_generic_families(GenericFamily::Monospace, ids.into_iter());
        }
    }
}

/// The user's UI language, read once.
pub(crate) fn ui_locale() -> Option<Language> {
    static LOCALE: std::sync::OnceLock<Option<Language>> = std::sync::OnceLock::new();
    *LOCALE.get_or_init(|| system_ui_language().and_then(|tag| Language::parse(&tag).ok()))
}

#[cfg(windows)]
fn system_ui_language() -> Option<String> {
    use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};
    let (mut count, mut length) = (0u32, 0u32);
    if unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            std::ptr::null_mut(),
            &mut length,
        )
    } == 0
    {
        return None;
    }
    let mut names = vec![0u16; length as usize];
    if unsafe {
        GetUserPreferredUILanguages(
            MUI_LANGUAGE_NAME,
            &mut count,
            names.as_mut_ptr(),
            &mut length,
        )
    } == 0
    {
        return None;
    }
    // A list of NUL-terminated names, most preferred first.
    let first = names.split(|unit| *unit == 0).next()?;
    (!first.is_empty()).then(|| String::from_utf16_lossy(first))
}

/// The POSIX messages locale (`ja_JP.UTF-8`); Android sets `LANG` from the system's.
#[cfg(not(any(windows, target_arch = "wasm32")))]
fn system_ui_language() -> Option<String> {
    let value = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))?;
    let tag = value.split(['.', '@']).next()?.replace('_', "-");
    (!tag.is_empty() && tag != "C" && tag != "POSIX").then_some(tag)
}

#[cfg(target_arch = "wasm32")]
fn system_ui_language() -> Option<String> {
    None
}

/// Puts `locale`'s Han fallback fonts (Japanese, Korean, Chinese) first in the Han fallback of
/// text in no language, which is every text: the characters Chinese, Japanese and Korean share
/// take that language's forms, as in a browser page in that `lang`, and the system's own Han
/// fallback still follows for characters those fonts lack. Set on the collection, it costs
/// shaping nothing; a locale on each text (`StyleProperty::Locale`) made all shaping about half
/// again as slow.
pub(crate) fn prefer_han_fallback(fonts: &mut FontContext, locale: Option<Language>) {
    let han = Script::from_bytes(*b"Hani");
    let key = FallbackKey::new(han, locale.as_ref());
    if locale.is_none() || !key.is_tracked() {
        return;
    }
    let plain = FallbackKey::new(han, None);
    // Simplified Chinese is fontique's default Han locale: it shares the no-language key, so
    // the system's answer without a language comes from a copy.
    let defaults: Vec<_> = if key.is_default() {
        fonts.collection.clone().fallback_families(plain).collect()
    } else {
        fonts.collection.fallback_families(plain).collect()
    };
    let mut families: Vec<_> = fonts.collection.fallback_families(key).collect();
    for family in defaults {
        if !families.contains(&family) {
            families.push(family);
        }
    }
    fonts.collection.set_fallbacks(plain, families.into_iter());
}

/// The fonts of the newest text engine, for text shaped away from it on any thread (SVG
/// `<text>`): a copy of a collection shares the system's font index and the font bytes, so
/// none is built again.
static ENGINE_FONTS: Mutex<Option<FontContext>> = Mutex::new(None);

fn engine_fonts() -> FontContext {
    #[cfg(not(target_arch = "wasm32"))]
    let mut fonts = app_fonts::context();
    #[cfg(target_arch = "wasm32")]
    let mut fonts = web_fonts::context();
    prefer_han_fallback(&mut fonts, ui_locale());
    fonts
}

/// Runs `f` with the text engine's fonts; before any engine was made (no window: tests,
/// tools), with fonts made as an engine makes them.
pub(crate) fn with_engine_fonts<T>(f: impl FnOnce(&mut FontContext) -> T) -> T {
    let mut fonts = ENGINE_FONTS.lock().unwrap_or_else(PoisonError::into_inner);
    f(fonts.get_or_insert_with(engine_fonts))
}

/// The outlines of a run's glyphs as `draw_layout` draws them: at the run's size and variation,
/// a faux bold glyph twice (or, `stroked`, widened as `strokeText` traces it).
pub(crate) struct GlyphOutlines<'a> {
    scaler: swash::scale::Scaler<'a>,
    bold: Option<f64>,
    stroked: bool,
}

impl<'a> GlyphOutlines<'a> {
    pub(crate) fn new(
        run: &parley::Run<'a, TextBrush>,
        outlines: &'a mut swash::scale::ScaleContext,
        stroked: bool,
    ) -> Option<Self> {
        let font = run.font();
        let bold = (run.synthesis().embolden() && !is_color_font(font))
            .then(|| synthetic_bold_offset(run.font_size()));
        let font_ref = swash::FontRef::from_index(font.data.data(), font.index as usize)?;
        let coords: Vec<i16> = run
            .normalized_coords()
            .iter()
            .map(|coord| coord.to_bits())
            .collect();
        let scaler = outlines
            .builder(font_ref)
            .size(run.font_size())
            .normalized_coords(&coords)
            .build();
        Some(Self {
            scaler,
            bold,
            stroked,
        })
    }

    /// Glyph `id`'s outline into `path`: its point `(x, y)` from the glyph's origin (y down) at
    /// `place * (x, y)`.
    pub(crate) fn append(&mut self, id: u32, place: Affine, path: &mut BezPath) {
        use swash::zeno::{Command, PathData};
        let Ok(id) = u16::try_from(id) else {
            return;
        };
        let Some(mut outline) = self.scaler.scale_outline(id) else {
            return;
        };
        // Two traced passes would show each inside the other. swash widens an outline by twice
        // the strength, its left edge in place.
        let second = match self.bold {
            Some(offset) if self.stroked => {
                outline.embolden(offset as f32 / 2.0, 0.0);
                None
            }
            bold => bold,
        };
        for shift in [Some(0.0), second].into_iter().flatten() {
            let p = |v: swash::zeno::Vector| {
                place * vello::kurbo::Point::new(shift + f64::from(v.x), -f64::from(v.y))
            };
            for command in outline.path().commands() {
                match command {
                    Command::MoveTo(a) => path.move_to(p(a)),
                    Command::LineTo(a) => path.line_to(p(a)),
                    Command::QuadTo(a, b) => path.quad_to(p(a), p(b)),
                    Command::CurveTo(a, b, c) => path.curve_to(p(a), p(b), p(c)),
                    Command::Close => path.close_path(),
                }
            }
        }
    }
}

impl TextEngine {
    /// The font and layout contexts, for text shaped apart from nodes (a `<canvas>`).
    pub(crate) fn shaping(&mut self) -> (&mut FontContext, &mut LayoutContext<TextBrush>) {
        (&mut self.fonts, &mut self.context)
    }

    /// One line of `text` in the system UI font at `size` px, for a label the tree draws itself
    /// (the edit menu's).
    pub(crate) fn ui_label(&mut self, text: &str, size: f32) -> Layout<TextBrush> {
        let mut builder = self
            .context
            .ranged_builder(&mut self.fonts, text, 1.0, true);
        builder.push_default(StyleProperty::FontSize(size));
        builder.push_default(StyleProperty::FontFamily(
            default_ui_generic_family().into(),
        ));
        let mut layout = builder.build(text);
        layout.break_all_lines(None);
        layout
    }

    pub fn new() -> Self {
        let fonts = engine_fonts();
        *ENGINE_FONTS.lock().unwrap_or_else(PoisonError::into_inner) = Some(fonts.clone());
        Self::with_fonts(fonts)
    }
    /// An engine with the fonts a window's has, shaping apart from every window (the text
    /// layout API): the fonts other shaping borrows (`with_engine_fonts`) stay a window's. It
    /// shapes a long text as one layout, never in chunks.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn detached() -> Self {
        let mut engine = Self::with_fonts(engine_fonts());
        engine.chunked_text_area_bytes = usize::MAX;
        engine
    }
    fn with_fonts(fonts: FontContext) -> Self {
        Self {
            measure_cache: HashMap::default(),
            fonts,
            context: LayoutContext::new(),
            layouts: HashMap::default(),
            retired: Vec::new(),
            retired_rich: Vec::new(),
            evicted: HashMap::default(),
            unshaped: HashSet::default(),
            markdown_lines: HashMap::default(),
            markdown_shaped: HashMap::default(),
            markdown_changes: HashMap::default(),
            markdown_scroll: HashMap::default(),
            markdown_metrics: HashMap::default(),
            markdown_measured: HashMap::default(),
            markdown_block_widths: HashMap::default(),
            diff_layouts: HashMap::default(),
            code_gutter_layouts: HashMap::default(),
            code_gutter_widths: HashMap::default(),
            code_gutter_styles: HashMap::default(),
            unwrapped_code: HashSet::default(),
            nowrap: HashSet::default(),
            break_word: HashSet::default(),
            clamps: HashMap::default(),
            truncated: HashMap::default(),
            upstream_hits: HashMap::default(),
            measure_scratch: None,
            drawn: HashMap::default(),
            unwrapped: HashSet::default(),
            prealigned: HashSet::default(),
            style_hashes: HashMap::default(),
            batch_style_hashes: None,
            space_advance: None,
            diff_column_widths: HashMap::default(),
            shapes: 0,
            #[cfg(test)]
            markdown_painted_lines: 0,
            #[cfg(test)]
            shaped_when_measured: 0,
            signatures: HashMap::default(),
            content_ids: 0,
            shaped_by: HashMap::default(),
            preshaped: HashMap::default(),
            shared_sizes: HashMap::default(),
            recent: lru::LruCache::new(std::num::NonZeroUsize::new(RECENT_SHAPES).unwrap()),
            workers: Vec::new(),
            alignments: HashMap::default(),
            shadow_images: HashMap::default(),
            ink_images: HashMap::default(),
            scale_context: swash::scale::ScaleContext::new(),
            chunked: HashMap::default(),
            chunked_text_area_bytes: CHUNKED_TEXT_AREA_BYTES,
        }
    }
    pub fn prepare(&mut self, node: &Node) {
        self.evicted.remove(&node.key);
        if !self.unshaped.is_empty() {
            self.unshaped.remove(&node.key);
        }
        if let Some(cache) = self.measure_cache.get_mut(&node.key) {
            cache.sizes.clear();
            cache.natural = None;
            cache.inline_items.clear();
            cache.inline.clear();
        }
        if !node.is_text() {
            return;
        }
        let content = display_text(node);
        let style = self.style_hash(node);
        let previous = self.signatures.get(&node.key).copied();
        let previous_kept = previous.and_then(|(id, _)| self.kept_content(node.key, id));
        let mut hash = None;
        let same = match (previous, previous_kept) {
            (_, Some(kept)) => kept == &*content,
            (Some((id, _)), None) => *hash.insert(hash_text(&content)) == id,
            (None, None) => false,
        };
        let previous_kept = previous_kept.is_some();
        if same
            && previous.is_some_and(|(_, previous)| previous == style)
            && self.layouts.contains_key(&node.key)
        {
            return;
        }
        if !self.upstream_hits.is_empty() {
            self.upstream_hits.remove(&node.key);
        }
        let markdown = node.kind == "markdown";
        let chunked = !markdown && self.chunkable(node, &content);
        let kept =
            chunked || (markdown && matches!(node.rich.as_deref(), Some(RichContent::Text { .. })));
        let id = match previous {
            Some((previous, _)) if same && (kept || !previous_kept) => previous,
            _ if kept => {
                self.content_ids += 1;
                self.content_ids
            }
            _ => hash.unwrap_or_else(|| hash_text(&content)),
        };
        let signature = (id, style);
        if markdown {
            if previous.is_some() && !same {
                self.markdown_scroll.retain(|(id, _), _| id != &node.key);
            }
            self.prepare_markdown_lines(node, &content, signature);
            let mut placeholder = self.context.ranged_builder(&mut self.fonts, "", 1.0, true);
            placeholder.push_default(StyleProperty::FontSize(node.font_size(14.0)));
            self.drawn.remove(&node.key);
            self.layouts
                .insert(node.key, Arc::new(placeholder.build("")));
            self.set_signature(node.key, signature);
            self.alignments.insert(node.key, alignment_for_node(node));
            self.shapes += 1;
            return;
        }
        if chunked {
            self.prepare_chunks(node, &content, signature);
            self.prepare_code_gutter(node, &content, signature.1);
            self.unwrapped_code.remove(&node.key);
            self.nowrap.remove(&node.key);
            self.clamps.remove(&node.key);
            self.drawn.remove(&node.key);
            self.truncated.remove(&node.key);
            self.unwrapped.remove(&node.key);
            self.prealigned.remove(&node.key);
            self.markdown_lines.remove(&node.key);
            self.markdown_shaped.remove(&node.key);
            // No span reaches into an empty window: none is pushed.
            let empty = Arc::new(self.build_text_layout_at(node, "", 0, Some((0, true))));
            self.layouts.insert(node.key, empty);
            self.set_signature(node.key, signature);
            self.alignments.insert(node.key, alignment_for_node(node));
            self.shapes += 1;
            return;
        }
        self.chunked.remove(&node.key);
        // Plain text and buttons shape the same from content and style alone; copy an equal one.
        // (Not one holding controls: its boxes are sized for its own.)
        let shareable = matches!(node.kind.as_str(), "text" | "button")
            && node.rich.is_none()
            && !content.contains(['\t', shape::INLINE_OBJECT]);
        let share_key = (signature.0, signature.1, node.kind == "button");
        let source = shareable
            .then(|| self.shaped_by.get(&share_key))
            .flatten()
            .filter(|id| self.signatures.get(*id) == Some(&signature));
        // An equal text's layout still broken into its unwrapped lines and aligned as this
        // one aligns is shared as it is: breaking or aligning it again would copy it.
        let align = alignment_for_node(node);
        let copied_ready = source.is_some_and(|id| {
            self.unwrapped.contains(id)
                && self.prealigned.contains(id)
                && self.alignments.get(id) == Some(&align)
        });
        let copied = source.and_then(|id| self.layouts.get(id).cloned());
        // A recent layout is already broken into its unwrapped lines and aligned.
        let recent = if copied.is_none() && shareable && content.len() <= RECENT_SHAPE_BYTES {
            self.recent.get(&share_key).cloned()
        } else {
            None
        };
        let ready = recent.is_some() || (copied.is_some() && copied_ready);
        let copied = copied.or(recent);
        let (preshaped, min_content) = match shareable
            .then(|| self.preshaped.remove(&share_key))
            .flatten()
        {
            Some((layout, min_content)) => (Some(layout), min_content),
            None => (None, None),
        };
        // A preshaped layout arrives broken into unwrapped lines; a copied one at its last width.
        let preshaped_broken = copied.is_none() && preshaped.is_some();
        let mut layout = match copied.or_else(|| preshaped.map(Arc::new)) {
            Some(layout) => {
                if shareable && !self.shaped_by.contains_key(&share_key) {
                    self.shaped_by.insert(share_key, node.key);
                }
                layout
            }
            None => {
                let layout = Arc::new(self.build_text_layout(node, &content, content.len()));
                if shareable {
                    self.shaped_by.insert(share_key, node.key);
                }
                layout
            }
        };
        self.truncated.remove(&node.key);
        if text_nowrap(node) {
            self.nowrap.insert(node.key);
        } else {
            self.nowrap.remove(&node.key);
        }
        if overflow_wrap_break_word(node) {
            self.break_word.insert(node.key);
        } else if !self.break_word.is_empty() {
            self.break_word.remove(&node.key);
        }
        match text_line_clamp(node) {
            Some(lines) => self.clamps.insert(node.key, lines),
            None => self.clamps.remove(&node.key),
        };
        // `Code` never wraps, so the line breaking has to happen here rather
        // than being deferred to paint. `draw` also breaks, but a caller that
        // only measures — the a11y pass, the hit test, a snapshot — must see the
        // same line structure, or the gutter numbers a different set of lines
        // than the text does.
        // Aligned now, at its own width: `draw` keeps it as it is when it fits (`prealigned`).
        if !preshaped_broken && !ready {
            break_aligned(Arc::make_mut(&mut layout), None, align);
        }
        if !ready {
            realign(Arc::make_mut(&mut layout), align);
        }
        if shareable && content.len() <= RECENT_SHAPE_BYTES && !self.recent.contains(&share_key) {
            self.recent.put(share_key, layout.clone());
        }
        // The unwrapped lines are what layout asks for first (max-content) and for any wider width.
        if matches!(node.kind.as_str(), "text" | "button") {
            let mut height = layout.height();
            if let Some(extents) = shifted_line_extents(&layout) {
                height += shifted_line_offsets(&extents).1;
            }
            if let Some(lines) = self.clamps.get(&node.key).copied()
                && layout.len() > lines
                && let Some(line) = layout.get(lines - 1)
            {
                height = line.metrics().block_max_coord;
            }
            let size = (layout.width().ceil(), height.ceil());
            let cache = self.measure_cache.entry(node.key).or_default();
            cache.natural = Some((layout.width(), size));
            cache.sizes.push((None, size));
            if let Some(min) = min_content.filter(|_| preshaped_broken) {
                cache.sizes.push((Some(0.0_f32.to_bits()), min));
            }
        }
        self.prepare_code_gutter(node, &content, signature.1);
        if node.kind == "code" {
            // A `Code` block is measured as its own content and scrolls
            // sideways. Recording that here keeps measurement, paint and the
            // hit test agreeing, whether or not the gutter is on.
            self.unwrapped_code.insert(node.key);
        } else {
            self.unwrapped_code.remove(&node.key);
        }
        self.drawn.remove(&node.key);
        // Broken unwrapped above (or by the shaping workers), and aligned. A key already in
        // a map is kept: a text whose content changes every frame copies no id.
        self.unwrapped.insert(node.key);
        self.prealigned.insert(node.key);
        self.layouts.insert(node.key, layout);
        self.markdown_lines.remove(&node.key);
        self.markdown_shaped.remove(&node.key);
        self.set_signature(node.key, signature);
        self.alignments.insert(node.key, alignment_for_node(node));
        self.shapes += 1;
    }
    /// A `Code` block's line numbers, one layout each. A number looks the same whatever its
    /// line holds: those of the last prepare (same style) are kept, the new ones shaped.
    fn prepare_code_gutter(&mut self, node: &Node, content: &str, style: u64) {
        if node.kind != "code" || !node.extra().show_line_numbers {
            self.code_gutter_layouts.remove(&node.key);
            self.code_gutter_widths.remove(&node.key);
            self.code_gutter_styles.remove(&node.key);
            return;
        }
        // Keep the gutter on the exact same typographic grid as the code.
        // A smaller standalone layout can share the mathematical baseline
        // and still look vertically offset because its glyph box and line
        // box use different metrics.
        let gutter_size = node.font_size(13.0);
        let gutter_line_height = node.line_height(1.5);
        let gutter_weight = node.number(StyleKey::FontWeight, 400.0);
        let family = node.string(StyleKey::FontFamily, "monospace").to_string();
        let line_count = content.split('\n').count().max(1);
        let mut gutters = match self.code_gutter_layouts.remove(&node.key) {
            Some(gutters) if self.code_gutter_styles.get(&node.key) == Some(&style) => gutters,
            _ => Vec::with_capacity(line_count),
        };
        gutters.truncate(line_count);
        for line in gutters.len() + 1..=line_count {
            let number = line.to_string();
            let mut gutter = self
                .context
                .ranged_builder(&mut self.fonts, &number, 1.0, true);
            gutter.push_default(StyleProperty::FontSize(gutter_size));
            gutter.push_default(StyleProperty::FontWeight(FontWeight::new(gutter_weight)));
            gutter.push_default(StyleProperty::FontFamily(font_family_from_name(&family)));
            gutter.push_default(StyleProperty::LineHeight(gutter_line_height));
            let mut gutter = compact(gutter.build(&number));
            gutter.break_all_lines(None);
            gutters.push(gutter);
        }
        let widest_number = gutters.iter().map(Layout::width).fold(0.0_f32, f32::max);
        self.code_gutter_widths
            .insert(node.key, (widest_number + CODE_GUTTER_PADDING * 2.0).ceil());
        self.code_gutter_layouts.insert(node.key, gutters);
        self.code_gutter_styles.insert(node.key, style);
    }
    /// Width and line count of the ellipsized layout painted for `id`.
    #[cfg(test)]
    pub(crate) fn truncated_metrics(&mut self, node: &Node, width: f32) -> Option<(f32, usize)> {
        self.ensure_truncated(node, width);
        let (_, _, layout, _, _) = self.truncated.get_mut(&node.key)?;
        let layout = layout.as_mut()?;
        Some((layout.width(), layout.len()))
    }
    /// The string the ellipsized layout painted for `id` shows (`None` when the text fits).
    #[cfg(test)]
    pub(crate) fn truncated_text(&mut self, node: &Node, width: f32) -> Option<String> {
        self.ensure_truncated(node, width);
        let (_, _, layout, head, tail) = self.truncated.get(&node.key)?;
        layout.as_ref()?;
        let text = display_text(node);
        let start = text[..*head].trim_end();
        Some(match tail {
            Some((from, _)) => format!("{start}…{}", &text[*from..]),
            None => format!("{start}…"),
        })
    }
    fn wrap_width(&self, id: NodeKey, width: Option<f32>) -> Option<f32> {
        if self.nowrap.contains(&id) {
            None
        } else {
            width
        }
    }
    /// `text-overflow: ellipsis` and `lineClamp`: the longest prefix that,
    /// followed by "…", fits the clamp (or the width for a nowrap line). The cut is read off
    /// the glyphs of the line the ellipsis ends, as laid out already, so the ellipsized text is
    /// shaped once (again only where shaping across the cut widens it past the width).
    /// `ellipsis-start` and `ellipsis-middle` keep the longest end (or start and end, each about
    /// half the room) of a single line that does not wrap.
    fn ensure_truncated(&mut self, node: &Node, width: f32) {
        let cached = self.truncated.get(&node.key);
        if cached.is_some_and(|(bits, _, _, _, _)| *bits == width.to_bits()) {
            return;
        }
        let known_advance = cached.and_then(|(_, advance, _, _, _)| *advance);
        // An `Input` keeps one line (shaped `NoWrap`): cut as a nowrap text.
        let nowrap = self.nowrap.contains(&node.key) || node.kind == "input";
        let clamp = self.clamps.get(&node.key).copied().unwrap_or(1);
        let wrap = if nowrap { None } else { Some(width) };
        self.drawn.remove(&node.key);
        self.unwrapped.remove(&node.key);
        self.prealigned.remove(&node.key);
        // Broken unwrapped already: breaking it so again gives the same lines (and would copy
        // a layout an equal text shares).
        let unwrapped = wrap.is_none()
            && self
                .layouts
                .get(&node.key)
                .is_some_and(|layout| layout.layout_max_advance().to_bits() == f32::MAX.to_bits());
        let layout = if unwrapped {
            self.layouts.get(&node.key).map(|layout| &**layout)
        } else {
            self.layouts.get_mut(&node.key).map(|layout| {
                let layout = Arc::make_mut(layout);
                layout.break_all_lines(wrap);
                &*layout
            })
        };
        let Some(layout) = layout else {
            return;
        };
        let too_wide = layout.width() > width + 0.5 && (nowrap || layout.len() == 1);
        if layout.len() <= clamp && !too_wide {
            self.truncated
                .insert(node.key, (width.to_bits(), known_advance, None, 0, None));
            return;
        }
        let elide =
            text_overflow(node).filter(|elide| *elide != Elide::End && nowrap && layout.len() == 1);
        let text = display_text(node);
        // The ellipsis ends the last line kept, or a nowrap text's first line too wide.
        let kept = layout.len().min(clamp);
        let last = (0..kept)
            .find(|&index| {
                nowrap
                    && layout.get(index).is_some_and(|line| {
                        line.metrics().advance - line.metrics().hanging_advance > width + 0.5
                    })
            })
            .unwrap_or_else(|| kept.saturating_sub(1));
        // The clusters of that line in text order, with their advances.
        let mut clusters: Vec<(Range<usize>, f32)> = Vec::new();
        let mut line_start = 0;
        if let Some(line) = layout.get(last) {
            clusters.extend(
                line.runs()
                    .flat_map(|run| run.clusters())
                    .map(|cluster| (cluster.text_range(), cluster.advance())),
            );
            clusters.sort_unstable_by_key(|(range, _)| range.start);
            line_start = line.text_range().start;
        }
        let mut ellipsis = None;
        let ellipsis_advance = match known_advance {
            Some(advance) => advance,
            None => {
                let mut built = self.build_text_layout(node, "…", 0);
                built.break_all_lines(None);
                let advance = built.full_width();
                ellipsis = Some(built);
                advance
            }
        };
        let limit = if nowrap { width + 0.5 } else { width };
        if let Some(elide) = elide {
            let (result, head, tail) = self.elide_line(
                node,
                &text,
                &clusters,
                elide,
                (limit - ellipsis_advance, limit),
            );
            self.truncated.insert(
                node.key,
                (
                    width.to_bits(),
                    Some(ellipsis_advance),
                    Some(result),
                    head,
                    Some(tail),
                ),
            );
            return;
        }
        // Each cluster end of that line, with the advance of its text before it (trailing
        // whitespace trimmed, as the ellipsized text trims it).
        let mut cuts: Vec<(usize, f32)> = Vec::with_capacity(clusters.len() + 1);
        cuts.push((line_start, 0.0));
        let (mut advance, mut trimmed) = (0.0_f32, 0.0_f32);
        for (range, cluster_advance) in clusters {
            advance += cluster_advance;
            if !text[range.clone()].chars().all(char::is_whitespace) {
                trimmed = advance;
            }
            cuts.push((range.end, trimmed));
        }
        let mut index = cuts
            .iter()
            .rposition(|(_, advance)| advance + ellipsis_advance <= limit)
            .unwrap_or(0);
        let mut result = None;
        // The text and style it was shaped from are this node's (a change prepares it again,
        // dropping it), its rich spans aside.
        let mut previous = self
            .truncated
            .remove(&node.key)
            .filter(|_| node.rich.is_none())
            .and_then(|(_, _, layout, prefix, tail)| {
                Some((layout.filter(|_| tail.is_none())?, prefix))
            });
        while let Some(&(cut, _)) = cuts.get(index) {
            let prefix = text[..cut].trim_end();
            let built = match previous.take_if(|(_, shaped)| *shaped == prefix.len()) {
                Some((mut layout, _)) => {
                    // As shaped: start-aligned, which `draw` changed.
                    break_aligned(&mut layout, wrap, parley::Alignment::Start);
                    layout
                }
                None => {
                    let mut built =
                        self.build_text_layout(node, &format!("{prefix}…"), prefix.len());
                    built.break_all_lines(wrap);
                    built
                }
            };
            if built.len() <= clamp && (!nowrap || built.width() <= width + 0.5) {
                result = Some((built, prefix.len()));
                break;
            }
            if index == 0 {
                break;
            }
            index -= 1;
        }
        let (result, prefix) = result.unwrap_or_else(|| {
            let mut built = ellipsis.unwrap_or_else(|| self.build_text_layout(node, "…", 0));
            built.break_all_lines(wrap);
            (built, 0)
        });
        self.truncated.insert(
            node.key,
            (
                width.to_bits(),
                Some(ellipsis_advance),
                Some(result),
                prefix,
                None,
            ),
        );
    }
    /// `ellipsis-start` / `ellipsis-middle` of a one-line `text` whose `clusters` (text order,
    /// with advances) are wider than `limit`: the layout of the start kept, "…" and the end
    /// kept, the length of that start and where the end is in `text` and in the layout. `room`
    /// is the limit less the ellipsis; where shaping across the cut widens the line past the
    /// limit, a cluster more goes.
    fn elide_line(
        &mut self,
        node: &Node,
        text: &str,
        clusters: &[(Range<usize>, f32)],
        elide: Elide,
        (room, limit): (f32, f32),
    ) -> (Layout<TextBrush>, usize, (usize, usize)) {
        let count = clusters.len();
        let mut sums = Vec::with_capacity(count + 1);
        sums.push(0.0_f32);
        for (_, advance) in clusters {
            sums.push(sums[sums.len() - 1] + advance);
        }
        let end_advance = |from: usize| sums[count] - sums[from];
        // Clusters kept at the start (`head`), and the first kept at the end (`tail`).
        let mut head = match elide {
            Elide::Middle => sums.iter().rposition(|sum| *sum <= room / 2.0).unwrap_or(0),
            _ => 0,
        };
        let mut tail = (head..=count)
            .find(|&from| sums[head] + end_advance(from) <= room)
            .unwrap_or(count);
        loop {
            let head_end = clusters
                .get(head.wrapping_sub(1))
                .map_or(0, |(range, _)| range.end);
            let tail_start = clusters
                .get(tail)
                .map_or(text.len(), |(range, _)| range.start);
            let start = text[..head_end].trim_end();
            let end = text[tail_start..].trim_start();
            let from = text.len() - end.len();
            let at = start.len() + '…'.len_utf8();
            let mut built =
                self.build_spliced_layout(node, &format!("{start}…{end}"), start.len(), (from, at));
            built.break_all_lines(None);
            if built.width() <= limit || (head == 0 && tail == count) {
                return (built, start.len(), (from, at));
            }
            if head > 0 && (tail == count || sums[head] >= end_advance(tail)) {
                head -= 1;
            } else {
                tail += 1;
            }
        }
    }
    /// One layout per source line. With the style it was shaped with, the lines before the
    /// first change from the previous content keep their layouts as they are, and a later line
    /// whose text, spans and wrapping are those of a previous line keeps that line's layout:
    /// a document that grows (a streamed answer) shapes only its new lines, and looks at no
    /// line before them.
    /// A markdown's rendering `to` landed from the worker, which found where it first differs
    /// from `from`, the rendering it grew from.
    pub(crate) fn note_markdown_change(
        &mut self,
        id: NodeKey,
        from: Weak<RichContent>,
        to: &Arc<RichContent>,
        first: FirstChange,
    ) {
        self.markdown_changes.insert(
            id,
            MarkdownChange {
                from,
                to: Arc::downgrade(to),
                first,
            },
        );
    }
    fn prepare_markdown_lines(&mut self, node: &Node, content: &str, (id, style): (u64, u64)) {
        let Some(rich) = node.rich.as_ref() else {
            return;
        };
        let RichContent::Text { spans, blocks, .. } = &**rich else {
            return;
        };
        let old = self.markdown_lines.remove(&node.key);
        let change = self.markdown_changes.remove(&node.key);
        let shaped = self.markdown_shaped.remove(&node.key);
        let (mut lines, kept) = match (old, shaped.as_ref().filter(|shaped| shaped.style == style))
        {
            (Some(old), Some(shaped)) => {
                let first = if Arc::ptr_eq(&shaped.rich, rich) {
                    FirstChange {
                        span: usize::MAX,
                        block: usize::MAX,
                    }
                } else {
                    // Told by the worker that rendered it, the spans need no comparing here.
                    match change.filter(|change| {
                        std::ptr::eq(change.from.as_ptr(), Arc::as_ptr(&shaped.rich))
                            && std::ptr::eq(change.to.as_ptr(), Arc::as_ptr(rich))
                    }) {
                        Some(change) => change.first,
                        None => rich.first_change_from(&shaped.rich),
                    }
                };
                let common = chunks::common_prefix(&shaped.content, content);
                // A line ending with its line break: one ending the content may go on.
                let kept = old
                    .iter()
                    .take_while(|line| {
                        line.content_end < line.range.end
                            && line.range.end <= common
                            && line.content_end <= first.span
                            && line.range.start < first.block
                    })
                    .count();
                (old, kept)
            }
            _ => (Vec::new(), 0),
        };
        let mut reusable: HashMap<u64, Vec<ReusedLine>> = HashMap::default();
        for line in lines.drain(kept..).rev() {
            reusable
                .entry(line.key)
                .or_default()
                .push((line.layout, line.broken, line.sizes));
        }
        let mut source = match shaped {
            Some(shaped) => {
                self.retired_rich.push(shaped.rich);
                shaped.content
            }
            None => String::new(),
        };
        source.clear();
        source.push_str(content);
        self.markdown_shaped.insert(
            node.key,
            MarkdownShaped {
                style,
                id,
                content: source,
                rich: rich.clone(),
            },
        );
        let tail = lines.last().map_or(0, |line| line.range.end);
        let parts: Vec<(usize, usize, usize)> = {
            let mut start = tail;
            content[tail..]
                .split_inclusive('\n')
                .map(|part| {
                    let end = start + part.len();
                    let line = (start, end, end - usize::from(part.ends_with('\n')));
                    start = end;
                    line
                })
                .collect()
        };
        // Spans and code/table blocks by line, in the order they were pushed before: each
        // line looks at its own instead of every span after it.
        let mut spans_by_end: Vec<_> = spans.iter().filter(|span| span.range.end > tail).collect();
        spans_by_end.sort_by_key(|span| span.range.end);
        let mut line_spans: Vec<Vec<&Span>> = vec![Vec::new(); parts.len()];
        for span in spans_by_end {
            let first = parts.partition_point(|(_, end, _)| *end <= span.range.start);
            let last = parts.partition_point(|(start, _, _)| *start < span.range.end);
            for (index, (start, _, content_end)) in parts.iter().enumerate().take(last).skip(first)
            {
                if span.range.start.max(*start) < span.range.end.min(*content_end) {
                    line_spans[index].push(span);
                }
            }
        }
        let mut blocks_by_end: Vec<_> = blocks
            .iter()
            .filter(|block| {
                block.range.end > tail
                    && matches!(
                        block.kind,
                        MarkdownBlockKind::Code { .. } | MarkdownBlockKind::Table { .. }
                    )
            })
            .collect();
        blocks_by_end.sort_by_key(|block| block.range.end);
        let mut line_blocks: Vec<Option<usize>> = vec![None; parts.len()];
        for block in blocks_by_end {
            let first = parts.partition_point(|(start, _, _)| *start < block.range.start);
            let last = parts.partition_point(|(start, _, _)| *start < block.range.end);
            for slot in &mut line_blocks[first..last.max(first)] {
                slot.get_or_insert(block.range.start);
            }
        }
        lines.reserve(parts.len() + 1);
        for (index, (start, end, content_end)) in parts.iter().copied().enumerate() {
            let value = &content[start..content_end];
            let block_start = line_blocks[index];
            let nowrap = block_start.is_some();
            let local: Vec<Span> = line_spans[index]
                .iter()
                .map(|span| {
                    let mut local = (*span).clone();
                    local.range = span.range.start.max(start) - start
                        ..span.range.end.min(content_end) - start;
                    local
                })
                .collect();
            let key = markdown_line_key(value, nowrap, &local);
            let (layout, broken, sizes) = match reusable.get_mut(&key).and_then(Vec::pop) {
                Some(reused) => reused,
                None => {
                    let mut builder =
                        self.context
                            .ranged_builder(&mut self.fonts, value, 1.0, true);
                    if node.rtl() {
                        builder.set_base_direction(parley::BaseDirection::Rtl);
                    }
                    builder.push_default(StyleProperty::FontSize(node.font_size(14.0)));
                    builder.push_default(StyleProperty::FontWeight(FontWeight::new(
                        node.number(StyleKey::FontWeight, 400.0),
                    )));
                    builder.push_default(StyleProperty::FontFamily(node_font_family(
                        node,
                        default_ui_generic_family(),
                    )));
                    builder.push_default(StyleProperty::LineHeight(node.line_height(1.5)));
                    push_wrap_style(&mut builder, node);
                    for span in &local {
                        push_span(&mut builder, span, node, node.font_size(14.0));
                    }
                    (compact(builder.build(value)), None, Vec::new())
                }
            };
            lines.push(MarkdownLine {
                key,
                broken,
                range: start..end,
                content_end,
                nowrap,
                block_start,
                layout,
                sizes,
                y: 0.0,
                height: 0.0,
            });
        }
        if content.is_empty() || content.ends_with('\n') {
            let key = !markdown_line_key("", false, &[]);
            let (layout, broken, sizes) = match reusable.get_mut(&key).and_then(Vec::pop) {
                Some(reused) => reused,
                None => {
                    let mut builder = self.context.ranged_builder(&mut self.fonts, "", 1.0, true);
                    builder.push_default(StyleProperty::FontSize(node.font_size(14.0)));
                    builder.push_default(StyleProperty::LineHeight(node.line_height(1.5)));
                    (builder.build(""), None, Vec::new())
                }
            };
            lines.push(MarkdownLine {
                key,
                broken,
                range: content.len()..content.len(),
                content_end: content.len(),
                nowrap: false,
                block_start: None,
                layout,
                sizes,
                y: 0.0,
                height: 0.0,
            });
        }
        self.markdown_lines.insert(node.key, lines);
        self.markdown_metrics.remove(&node.key);
        self.markdown_measured.remove(&node.key);
        self.markdown_block_widths.remove(&node.key);
        self.markdown_scroll.retain(|(id, start), _| {
            id != &node.key || blocks.iter().any(|block| block.range.start == *start)
        });
    }
    fn layout_markdown_lines(&mut self, id: NodeKey, width: Option<f32>) -> Option<(f32, f32)> {
        if let Some((cached_width, dimensions)) = self.markdown_metrics.get(&id)
            && *cached_width == width
        {
            return Some(*dimensions);
        }
        let lines = self.markdown_lines.get_mut(&id)?;
        let mut y: f32 = 0.0;
        let mut max_width: f32 = 0.0;
        let mut block_widths = HashMap::<usize, f32>::default();
        for line in lines {
            let wrap = if line.nowrap { None } else { width };
            line.break_at(wrap);
            let (line_width, height) = line.size(wrap);
            line.height = height;
            line.y = y;
            y += height;
            max_width = max_width.max(line_width);
            if let Some(block) = line.block_start {
                block_widths
                    .entry(block)
                    .and_modify(|width| *width = width.max(line_width))
                    .or_insert(line_width);
            }
        }
        if let Some(viewport_width) = width {
            for ((scroll_id, block), scroll) in &mut self.markdown_scroll {
                if *scroll_id == id {
                    *scroll = scroll.clamp(
                        0.0,
                        (block_widths.get(block).copied().unwrap_or(0.0) - viewport_width).max(0.0),
                    );
                }
            }
        }
        let dimensions = (max_width.ceil(), y.ceil());
        self.markdown_block_widths.insert(id, block_widths);
        self.markdown_metrics.insert(id, (width, dimensions));
        Some(dimensions)
    }
    pub fn scroll_markdown_block(&mut self, id: NodeKey, y: f32, width: f32, delta: f32) -> bool {
        self.layout_markdown_lines(id, Some(width.max(0.0)));
        let Some(lines) = self.markdown_lines.get(&id) else {
            return false;
        };
        let Some(block) = lines
            .get(lines.partition_point(|line| y >= line.y + line.height))
            .filter(|line| y >= line.y)
            .and_then(|line| line.block_start)
        else {
            return false;
        };
        let max_width = self
            .markdown_block_widths
            .get(&id)
            .and_then(|widths| widths.get(&block))
            .copied()
            .unwrap_or(0.0);
        let max_scroll = (max_width - width).max(0.0);
        if max_scroll <= 0.0 {
            return false;
        }
        let key = (id, block);
        let current = self.markdown_scroll.get(&key).copied().unwrap_or(0.0);
        let next = (current + delta).clamp(0.0, max_scroll);
        if (next - current).abs() < 0.001 {
            return false;
        }
        self.markdown_scroll.insert(key, next);
        true
    }
    pub fn reveal_markdown_range(
        &mut self,
        id: NodeKey,
        start: usize,
        end: usize,
        width: f32,
    ) -> bool {
        self.layout_markdown_lines(id, Some(width.max(0.0)));
        let Some(line) = self.markdown_lines.get(&id).and_then(|lines| {
            lines
                .get(lines.partition_point(|line| line.range.end <= start))
                .filter(|line| line.range.start <= start && start < line.range.end)
        }) else {
            return false;
        };
        let Some(block) = line.block_start else {
            return false;
        };
        let local_start = start
            .saturating_sub(line.range.start)
            .min(line.content_end - line.range.start);
        let local_end = end
            .saturating_sub(line.range.start)
            .min(line.content_end - line.range.start)
            .max(local_start);
        let anchor = Cursor::from_byte_index(&line.layout, local_start, Affinity::Downstream);
        let focus = Cursor::from_byte_index(&line.layout, local_end, Affinity::Upstream);
        let Some((rect, _)) = Selection::new(anchor, focus)
            .geometry(&line.layout)
            .into_iter()
            .next()
        else {
            return false;
        };
        let key = (id, block);
        let current = self.markdown_scroll.get(&key).copied().unwrap_or(0.0);
        let next = if rect.x0 < f64::from(current) {
            rect.x0 as f32
        } else if rect.x1 > f64::from(current + width) {
            (rect.x1 as f32 - width).max(0.0)
        } else {
            current
        };
        let max_width = self
            .markdown_block_widths
            .get(&id)
            .and_then(|widths| widths.get(&block))
            .copied()
            .unwrap_or(0.0);
        let next = next.clamp(0.0, (max_width - width).max(0.0));
        if (next - current).abs() < 0.001 {
            return false;
        }
        self.markdown_scroll.insert(key, next);
        true
    }
    pub fn markdown_visible_byte_range(
        &mut self,
        id: NodeKey,
        width: f32,
        visible_y: (f64, f64),
    ) -> Option<Range<usize>> {
        self.layout_markdown_lines(id, Some(width.max(0.0)));
        let lines = self.markdown_lines.get(&id)?;
        let first = lines.partition_point(|line| f64::from(line.y + line.height) < visible_y.0);
        let last = lines.partition_point(|line| f64::from(line.y) <= visible_y.1);
        (first < last).then(|| lines[first].range.start..lines[last - 1].range.end)
    }
    /// The size of a markdown's lines broken at `width`, leaving them broken where they were.
    fn measure_markdown_lines(&mut self, id: NodeKey, width: Option<f32>) -> Option<(f32, f32)> {
        if !self.markdown_lines.contains_key(&id) {
            return None;
        }
        let measured = self.markdown_measured.entry(id).or_default();
        if let Some(index) = measured.iter().position(|(at, _)| *at == width) {
            let found = measured.remove(index);
            measured.insert(0, found);
            return Some(found.1);
        }
        let size = match self.markdown_metrics.get(&id) {
            Some((placed, dimensions)) if *placed == width => *dimensions,
            _ => {
                let (mut max_width, mut height, mut broken) = (0.0_f32, 0.0_f32, false);
                for line in self.markdown_lines.get_mut(&id)? {
                    let before = line.broken;
                    let size = line.size(if line.nowrap { None } else { width });
                    broken |= line.broken != before;
                    max_width = max_width.max(size.0);
                    height += size.1;
                }
                // A line broken at this width no longer paints where the lines were placed.
                if broken {
                    self.markdown_metrics.remove(&id);
                }
                (max_width.ceil(), height.ceil())
            }
        };
        // Layout measures a few widths over and over (content sizes, then the one it gets).
        let measured = self.markdown_measured.entry(id).or_default();
        measured.insert(0, (width, size));
        measured.truncate(4);
        Some(size)
    }
    pub fn measure(&mut self, id: NodeKey, width: Option<f32>) -> (f32, f32) {
        if let Some((measured_width, height)) =
            self.measure_markdown_lines(id, width.map(|w| w.max(0.0)))
        {
            return (
                width.map_or(measured_width, |w| measured_width.min(w)),
                height,
            );
        }
        if let Some(size) = self.measure_chunks(id, width) {
            return size;
        }
        let Some(layout) = self.layouts.get(&id) else {
            // Dropped offscreen (`evict`): its sizes are kept.
            return self.cached_size(id, width).unwrap_or((0.0, 0.0));
        };
        // A `Code` block never wraps: its width is its content and the block
        // scrolls sideways instead. Measuring it at a viewport width would
        // reflow the source into fewer, taller lines, which desynchronises the
        // line-number gutter from the text. The height comes from the ink rather
        // than from `Layout::height`, which under-reports a block whose lines
        // include blanks and would size the node too small to hold what it
        // draws. Both apply with and without a gutter, so turning the line
        // numbers on or off never resizes the block.
        if self.unwrapped_code.contains(&id) {
            let width = layout.width().ceil();
            let Some(layout) = self.layouts.get_mut(&id).map(Arc::make_mut) else {
                return (0.0, 0.0);
            };
            return (width, code_content_height(layout));
        }
        let wrap = if self.nowrap.contains(&id) {
            None
        } else {
            width.map(|w| w.max(0.0))
        };
        let break_at = match wrap {
            Some(at) if at == 0.0 && self.break_word.contains(&id) => {
                Some(min_content_break(layout, true))
            }
            _ => wrap,
        };
        // Layout asks for the same text at a handful of widths on every pass
        // (min-content, max-content, the final width), and a window resize asks
        // again for every text: answer repeats from the cache, and any width at
        // least as wide as the unwrapped line from the unwrapped measurement.
        let key = wrap.map(f32::to_bits);
        if let Some(cache) = self.measure_cache.get(&id) {
            if let Some((_, size)) = cache.sizes.iter().find(|(width, _)| *width == key) {
                return *size;
            }
            if let (Some(w), Some((natural, size))) = (wrap, cache.natural)
                && w >= natural
            {
                return size;
            }
        }
        let clamp = self.clamps.get(&id).copied();
        // An equal text measured that layout at this width already: the same size.
        let shared_key = self
            .layouts
            .get(&id)
            .filter(|layout| Arc::strong_count(layout) > 1)
            .map(|layout| (Arc::as_ptr(layout) as usize, key, clamp));
        if let Some(&(_, natural, size)) = shared_key.and_then(|at| self.shared_sizes.get(&at)) {
            let cache = self.measure_cache.entry(id).or_default();
            if wrap.is_none() {
                cache.natural = Some((natural, size));
            }
            if cache.sizes.len() >= 4 {
                cache.sizes.remove(0);
            }
            cache.sizes.push((key, size));
            return size;
        }
        // A layout an equal text shares (or the recent-shapes cache holds) is measured on a
        // copy dropped after: breaking it in place would copy it for good (`Arc::make_mut`),
        // and every equal label would end up holding its own.
        let layout: &Layout<TextBrush> = if let Some(shared) = self
            .layouts
            .get(&id)
            .filter(|layout| Arc::strong_count(layout) > 1)
        {
            // One copy per shared layout: the equal labels after the first break that copy again.
            // (A weak reference keeps the address from being reused for another layout.)
            if self
                .measure_scratch
                .as_ref()
                .is_none_or(|(of, _)| !std::ptr::eq(of.as_ptr(), Arc::as_ptr(shared)))
            {
                self.measure_scratch = Some((Arc::downgrade(shared), (**shared).clone()));
            }
            let (_, copy) = self.measure_scratch.as_mut().expect("set above");
            copy.break_all_lines(break_at);
            copy
        } else {
            // Breaking for a measure undoes how `draw` and `prepare` broke and aligned it.
            self.drawn.remove(&id);
            self.prealigned.remove(&id);
            if wrap.is_none() {
                self.unwrapped.insert(id);
            } else {
                self.unwrapped.remove(&id);
            }
            let Some(layout) = self.layouts.get_mut(&id).map(Arc::make_mut) else {
                return (0.0, 0.0);
            };
            layout.break_all_lines(break_at);
            layout
        };
        let mut height = layout.height();
        if let Some(extents) = shifted_line_extents(layout) {
            height += shifted_line_offsets(&extents).1;
        }
        if let Some(lines) = clamp
            && layout.len() > lines
            && let Some(line) = layout.get(lines - 1)
        {
            height = line.metrics().block_max_coord;
        }
        let natural = layout.width();
        let size = (natural.ceil(), height.ceil());
        if let Some(at) = shared_key
            && let Some(shared) = self.layouts.get(&id)
        {
            if self.shared_sizes.len() >= SHARED_SIZES {
                self.shared_sizes.clear();
            }
            // The weak reference keeps the address from being reused for another layout.
            self.shared_sizes
                .insert(at, (Arc::downgrade(shared), natural, size));
        }
        let cache = match self.measure_cache.get_mut(&id) {
            Some(cache) => cache,
            None => self.measure_cache.entry(id).or_default(),
        };
        if wrap.is_none() {
            cache.natural = Some((natural, size));
        }
        if cache.sizes.len() >= 4 {
            cache.sizes.remove(0);
        }
        cache.sizes.push((key, size));
        size
    }
    /// `measure` of a text holding controls (HTML phrasing content): its U+FFFC boxes take the
    /// controls' sizes and baselines (`inline.items`), and `inline.positions` says where each
    /// lies in its lines. Cached by width while the controls keep their sizes.
    pub fn measure_inline(
        &mut self,
        id: NodeKey,
        width: Option<f32>,
        inline: &mut taffy::InlineLayout,
    ) -> (f32, f32) {
        let wrap = if self.nowrap.contains(&id) {
            None
        } else {
            width.map(|w| w.max(0.0))
        };
        let key = wrap.map(f32::to_bits);
        let cache = self.measure_cache.entry(id).or_default();
        // Sizes `measure` would answer leave the controls out.
        cache.sizes.clear();
        cache.natural = None;
        if cache.inline_items == inline.items {
            if let Some(at) = cache
                .inline
                .iter()
                .position(|measured| measured.wrap == key)
            {
                // Most recent last: the content sizes every layout asks for stay.
                let measured = cache.inline.remove(at);
                inline.positions.clone_from(&measured.positions);
                let size = measured.size;
                cache.inline.push(measured);
                return size;
            }
        } else {
            cache.inline.clear();
            cache.inline_items.clone_from(&inline.items);
        }
        let align = self.alignments.get(&id).copied().unwrap_or_default();
        let clamp = self.clamps.get(&id).copied();
        self.drawn.remove(&id);
        self.prealigned.remove(&id);
        self.unwrapped.remove(&id);
        let Some(layout) = self.layouts.get_mut(&id).map(Arc::make_mut) else {
            return (0.0, 0.0);
        };
        let boxes = layout.inline_boxes().len();
        for (index, item) in inline.items.iter().enumerate().take(boxes) {
            layout.edit_inline_box(index, |inline_box| {
                inline_box.width = item.size.width;
                inline_box.height = item.size.height;
                inline_box.baseline = item.baseline;
            });
        }
        // Broken and aligned as `draw` breaks and aligns it: the boxes lie where the text paints them.
        break_aligned(layout, wrap, align);
        inline.positions.clear();
        inline
            .positions
            .resize(inline.items.len(), taffy::geometry::Point::ZERO);
        for line in layout.lines() {
            for item in line.items() {
                if let PositionedLayoutItem::InlineBox(placed) = item
                    && let Some(position) = inline.positions.get_mut(placed.id as usize)
                {
                    *position = taffy::geometry::Point {
                        x: placed.x,
                        y: placed.y,
                    };
                }
            }
        }
        let mut height = layout.height();
        if let Some(lines) = clamp
            && layout.len() > lines
            && let Some(line) = layout.get(lines - 1)
        {
            height = line.metrics().block_max_coord;
        }
        let size = (layout.width().ceil(), height.ceil());
        let baseline = layout_first_baseline(layout);
        let cache = self.measure_cache.entry(id).or_default();
        if cache.inline.len() >= 4 {
            cache.inline.remove(0);
        }
        cache.inline.push(InlineMeasured {
            wrap: key,
            size,
            positions: inline.positions.clone(),
            baseline,
        });
        size
    }
    /// Paints a plain text layout once more in a single colour, offset by the
    /// caller, before the real text is drawn on top. With `blur` (the CSS
    /// blur radius) the glyphs are rasterized to a coverage mask, blurred on
    /// the CPU and drawn as one cached image, so every renderer shows the same
    /// gaussian.
    pub fn draw_shadow<P: PaintTarget>(
        &mut self,
        target: &mut P,
        node: &Node,
        origin: (f64, f64),
        color: Color,
        blur: f64,
        scale: f64,
    ) {
        let id = node.key;
        let Some(layout) = self.layouts.get(&id) else {
            self.shadow_images.remove(&id);
            return;
        };
        if blur <= 0.0 {
            self.shadow_images.remove(&id);
            draw_layout_with(target, layout, origin, color, scale, true);
            return;
        }
        let mut recorder = crate::shadow::ShadowRecorder::default();
        draw_layout_with(&mut recorder, layout, origin, color, scale, true);
        let sigma = blur / 2.0 * scale;
        let Some(base) = recorder.base() else {
            return;
        };
        let signature = recorder.signature(base, sigma, color);
        let stale = self
            .shadow_images
            .get(&id)
            .is_none_or(|cached| cached.0 != signature);
        if stale {
            match crate::shadow::rasterize(
                &mut self.scale_context,
                &recorder,
                base,
                sigma,
                crate::shadow::Ink::Solid(color),
            ) {
                Some((image, offset)) => {
                    self.shadow_images.insert(id, (signature, image, offset));
                }
                None => {
                    self.shadow_images.remove(&id);
                    return;
                }
            }
        }
        if let Some((_, image, offset)) = self.shadow_images.get(&id) {
            target.draw_image(
                &format!("text-shadow:{}", node.id),
                image,
                Affine::translate((base.0 + offset.0, base.1 + offset.1)),
            );
        }
    }

    /// Paints text filled with a gradient (CSS `background-clip: text`):
    /// the glyph coverage is rasterized once, each pixel takes the gradient
    /// colour, and the cached image is drawn, identically on every renderer.
    pub fn draw_gradient<P: PaintTarget>(
        &mut self,
        target: &mut P,
        node: &Node,
        area: TextDrawArea,
        gradient: &crate::paint::PaintGradient,
        local_to_device: Affine,
        scale: f64,
    ) {
        use std::hash::{Hash, Hasher};
        let mut recorder = crate::shadow::ShadowRecorder::default();
        self.draw(&mut recorder, node, area, Color::BLACK, scale);
        let Some(base) = recorder.base() else {
            self.ink_images.remove(&node.key);
            return;
        };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        format!("{gradient:?}{:?}", local_to_device.as_coeffs()).hash(&mut hasher);
        base.0.to_bits().hash(&mut hasher);
        base.1.to_bits().hash(&mut hasher);
        let signature = recorder.signature(base, 0.0, Color::BLACK) ^ hasher.finish();
        let stale = self
            .ink_images
            .get(&node.key)
            .is_none_or(|cached| cached.0 != signature);
        if stale {
            let ink = crate::shadow::Ink::Gradient {
                gradient,
                device_to_local: local_to_device.inverse(),
            };
            match crate::shadow::rasterize(&mut self.scale_context, &recorder, base, 0.0, ink) {
                Some((image, offset)) => {
                    self.ink_images.insert(node.key, (signature, image, offset));
                }
                None => {
                    self.ink_images.remove(&node.key);
                    return;
                }
            }
        }
        if let Some((_, image, offset)) = self.ink_images.get(&node.key) {
            target.draw_image(
                &format!("text-ink:{}", node.id),
                image,
                Affine::translate((base.0 + offset.0, base.1 + offset.1)),
            );
        }
    }

    pub fn draw<P: PaintTarget>(
        &mut self,
        target: &mut P,
        node: &Node,
        area: TextDrawArea,
        color: Color,
        scale: f64,
    ) {
        let TextDrawArea {
            origin,
            width,
            visible_y,
            scroll_x,
            editing,
        } = area;
        if node.kind == "markdown" {
            #[cfg(test)]
            {
                self.markdown_painted_lines = 0;
            }
            self.layout_markdown_lines(node.key, Some(width.max(0.0)));
            if let Some(lines) = self.markdown_lines.get(&node.key) {
                let first =
                    lines.partition_point(|line| f64::from(line.y + line.height) < visible_y.0);
                for line in lines[first..]
                    .iter()
                    .take_while(|line| f64::from(line.y) <= visible_y.1)
                {
                    #[cfg(test)]
                    {
                        self.markdown_painted_lines += 1;
                    }
                    let scroll = line
                        .block_start
                        .and_then(|start| self.markdown_scroll.get(&(node.key, start)))
                        .copied()
                        .unwrap_or(0.0);
                    if line.nowrap {
                        target.push_clip(
                            Fill::NonZero,
                            Affine::scale(scale),
                            &Rect::new(
                                origin.0,
                                origin.1 + f64::from(line.y),
                                origin.0 + f64::from(width),
                                origin.1 + f64::from(line.y + line.height),
                            ),
                        );
                    }
                    draw_layout(
                        target,
                        &line.layout,
                        (origin.0 - f64::from(scroll), origin.1 + f64::from(line.y)),
                        color,
                        scale,
                    );
                    if line.nowrap {
                        target.pop_layer();
                    }
                }
            }
            return;
        }
        if self.chunked.contains_key(&node.key) {
            self.draw_chunks(target, node, &area, color, scale);
            return;
        }
        let gutter_width = self.code_gutter_width(node);
        let ellipsis = text_ellipsis(node) && !editing;
        if ellipsis {
            self.ensure_truncated(node, width.max(0.0));
        }
        let nowrap = self.nowrap.contains(&node.key);
        let truncated = ellipsis
            && self
                .truncated
                .get(&node.key)
                .is_some_and(|(_, _, layout, _, _)| layout.is_some());
        let wrap = if matches!(
            node.kind.as_str(),
            "text" | "markdown" | "textarea" | "input"
        ) && !nowrap
        {
            Some(width.max(0.0))
        } else {
            None
        };
        let align = alignment_for_node(node);
        // Broken and aligned for this width when last drawn, and not touched since: a
        // repaint draws it as it is (breaking costs as much as the rest of the paint).
        let key = (wrap.map_or(u32::MAX, f32::to_bits), align);
        // Shaped, unwrapped and start-aligned by `prepare`, and narrow enough for the width:
        // breaking and aligning again would give the same lines and positions (and copy a
        // layout shared with an equal text).
        let as_prepared = !truncated
            && matches!(align, parley::Alignment::Start | parley::Alignment::Left)
            && self.prealigned.contains(&node.key)
            && self
                .layouts
                .get(&node.key)
                .is_some_and(|layout| !layout.is_rtl() && wrap.is_none_or(|w| w >= layout.width()));
        if as_prepared {
            self.drawn.insert(node.key, key);
        } else if truncated || self.drawn.get(&node.key) != Some(&key) {
            // Still broken into its unwrapped lines (as shaped) and as narrow as the width:
            // breaking at the width gives the same lines.
            let unwrapped = !truncated && self.unwrapped.contains(&node.key);
            let layout = if truncated {
                self.truncated
                    .get_mut(&node.key)
                    .and_then(|(_, _, layout, _, _)| layout.as_mut())
            } else {
                self.layouts.get_mut(&node.key).map(Arc::make_mut)
            };
            let Some(layout) = layout else {
                return;
            };
            // An `Input` aligns in its content box, not at its own width: always break it there.
            // Lines aligned at their own width sit where the box puts them only when they are
            // start-aligned left to right.
            let fits = (unwrapped
                && node.kind != "input"
                && matches!(align, parley::Alignment::Start | parley::Alignment::Left)
                && !layout.is_rtl()
                && wrap.is_none_or(|width| width >= layout.width()))
                || breaks_as_is(layout, wrap, align);
            if !fits {
                break_aligned(layout, wrap, align);
            }
            realign(layout, align);
            if !truncated {
                if !fits && wrap.is_some() {
                    self.unwrapped.remove(&node.key);
                }
                // Aligned at this width now, no longer as `prepare` left it.
                self.prealigned.remove(&node.key);
            }
            if truncated {
                self.drawn.remove(&node.key);
            } else {
                self.drawn.insert(node.key, key);
            }
        }
        // The node's runs lie in a truncated layout where its start and end were kept.
        let (layout, window): (&Layout<TextBrush>, shape::RunWindow) = if truncated {
            match self.truncated.get(&node.key) {
                Some((_, _, Some(layout), head, tail)) => (layout, (*head, *tail)),
                _ => return,
            }
        } else {
            match self.layouts.get(&node.key) {
                Some(layout) => (layout, (usize::MAX, None)),
                None => return,
            }
        };
        if node.kind == "code" && node.extra().show_line_numbers {
            let gutter_color = crate::tree::node_color(node, StyleKey::GutterColor, "#8b949e");
            if let Some(gutters) = self.code_gutter_layouts.get(&node.key) {
                // First align every number to the exact source baseline, then
                // apply a one-physical-pixel optical correction to the painted
                // gutter only. Source geometry and hit testing stay unchanged.
                let y_offsets = code_gutter_y_offsets(layout, gutters);
                for (gutter, y_offset) in gutters.iter().zip(y_offsets) {
                    let width = f64::from(gutter.width());
                    draw_layout(
                        target,
                        gutter,
                        (
                            origin.0 + f64::from(gutter_width)
                                - width
                                - f64::from(CODE_GUTTER_PADDING)
                                + CODE_GUTTER_OPTICAL_X,
                            origin.1 + y_offset + CODE_GUTTER_OPTICAL_Y_PX / scale.max(0.01),
                        ),
                        gutter_color,
                        scale,
                    );
                }
            }
            // Keep horizontal scrolling inside the source column. The outer
            // node clip includes the fixed gutter, so without a second clip a
            // scrolled line can paint back across its own line numbers.
            let source_left = origin.0 + f64::from(gutter_width);
            let source_right = (origin.0 + f64::from(width)).max(source_left);
            target.push_clip(
                Fill::NonZero,
                Affine::scale(scale),
                &Rect::new(
                    source_left,
                    origin.1 + visible_y.0,
                    source_right,
                    origin.1 + visible_y.1,
                ),
            );
            draw_layout(
                target,
                layout,
                (source_left - scroll_x, origin.1),
                color,
                scale,
            );
            target.pop_layer();
            return;
        }
        if node.kind == "markdown"
            && let Some(rich) = &node.rich
            && let RichContent::Text { task_markers, .. } = rich.as_ref()
            && !task_markers.is_empty()
        {
            draw_task_markers(
                target,
                layout,
                task_markers,
                origin,
                TaskMarkerPaintStyle {
                    font_size: node.font_size(14.0),
                    marker_color: task_marker_color(node),
                    check_color: crate::tree::node_color(
                        node,
                        StyleKey::TaskMarkerCheckColor,
                        "#ffffff",
                    ),
                },
                scale,
            );
        }
        let origin = if node.kind == "code" {
            (origin.0 - scroll_x, origin.1)
        } else {
            origin
        };
        if node.kind == "text" && node.extra().runs.is_some() {
            let text = display_text(node);
            let runs = shape::window_runs(node, &text, window);
            for run in &runs {
                let Some(background) = run_background(run.style) else {
                    continue;
                };
                if !run.style.at(StyleKey::Padding).is_null()
                    || !run.style.at(StyleKey::Radius).is_null()
                    || run_hidden(run.style)
                {
                    continue;
                }
                let anchor = Cursor::from_byte_index(layout, run.start, Affinity::Downstream);
                let focus = Cursor::from_byte_index(layout, run.end, Affinity::Upstream);
                for (rect, _) in Selection::new(anchor, focus).geometry(layout) {
                    target.fill(
                        Fill::NonZero,
                        Affine::scale(scale),
                        background,
                        &Rect::new(
                            origin.0 + rect.x0,
                            origin.1 + rect.y0,
                            origin.0 + rect.x1,
                            origin.1 + rect.y1,
                        ),
                    );
                }
            }
            // A hidden run's box keeps its room in the lines (`shape_text`) unpainted.
            for chip in text_chips(&runs) {
                if !run_hidden(chip.style) {
                    draw_chip(target, layout, &chip, origin, scale);
                }
            }
        }
        draw_layout(target, layout, origin, color, scale);
    }

    pub fn draw_markdown_blocks<P: PaintTarget>(
        &mut self,
        target: &mut P,
        node: &Node,
        origin: (f64, f64),
        width: f32,
        scale: f64,
        visible_y: (f64, f64),
    ) {
        if node.kind == "markdown" {
            self.layout_markdown_lines(node.key, Some(width.max(0.0)));
            let Some(lines) = self.markdown_lines.get(&node.key) else {
                return;
            };
            let Some(RichContent::Text {
                blocks,
                task_markers,
                ..
            }) = node.rich.as_deref()
            else {
                return;
            };
            let transform = Affine::scale(scale);
            let right = origin.0 + f64::from(width);
            for block in blocks {
                let Some((top, bottom)) = markdown_block_extent(lines, &block.range) else {
                    continue;
                };
                if bottom < visible_y.0 || top > visible_y.1 {
                    continue;
                }
                match &block.kind {
                    MarkdownBlockKind::Code { .. } | MarkdownBlockKind::Quote => {
                        let quote = matches!(block.kind, MarkdownBlockKind::Quote);
                        let background = crate::tree::node_color(
                            node,
                            if quote {
                                StyleKey::MarkdownQuoteBackground
                            } else {
                                StyleKey::MarkdownCodeBackground
                            },
                            "#f6f8fa",
                        );
                        target.fill(
                            Fill::NonZero,
                            transform,
                            background,
                            &Rect::new(
                                origin.0 - 4.0,
                                origin.1 + top - 2.0,
                                right,
                                origin.1 + bottom + 2.0,
                            ),
                        );
                        if quote {
                            target.fill(
                                Fill::NonZero,
                                transform,
                                crate::tree::node_color(
                                    node,
                                    StyleKey::MarkdownQuoteAccent,
                                    "#64748b",
                                ),
                                &Rect::new(
                                    origin.0 - 4.0,
                                    origin.1 + top - 2.0,
                                    origin.0 - 1.0,
                                    origin.1 + bottom + 2.0,
                                ),
                            );
                        }
                    }
                    MarkdownBlockKind::Table { rows, header } => {
                        for (index, row) in rows.iter().enumerate() {
                            if let Some((row_top, row_bottom)) = markdown_block_extent(lines, row) {
                                if *header == Some(index) {
                                    target.fill(
                                        Fill::NonZero,
                                        transform,
                                        crate::tree::node_color(
                                            node,
                                            StyleKey::MarkdownTableHeaderBackground,
                                            "#f6f8fa",
                                        ),
                                        &Rect::new(
                                            origin.0 - 4.0,
                                            origin.1 + row_top - 2.0,
                                            right,
                                            origin.1 + row_bottom + 2.0,
                                        ),
                                    );
                                }
                                target.fill(
                                    Fill::NonZero,
                                    transform,
                                    crate::tree::node_color(
                                        node,
                                        StyleKey::MarkdownTableRule,
                                        "#d0d7de",
                                    ),
                                    &Rect::new(
                                        origin.0 - 4.0,
                                        origin.1 + row_bottom + 1.0,
                                        right,
                                        origin.1 + row_bottom + 2.0,
                                    ),
                                );
                            }
                        }
                    }
                }
            }
            for marker in task_markers {
                if let Some(line) =
                    lines.get(lines.partition_point(|line| line.range.end <= marker.range.start))
                    && line.range.start <= marker.range.start
                    && marker.range.start < line.range.end
                {
                    if f64::from(line.y + line.height) < visible_y.0
                        || f64::from(line.y) > visible_y.1
                    {
                        continue;
                    }
                    let local = marker.range.start - line.range.start
                        ..marker.range.end.min(line.content_end) - line.range.start;
                    draw_task_markers(
                        target,
                        &line.layout,
                        &[TaskMarker {
                            range: local,
                            checked: marker.checked,
                        }],
                        (origin.0, origin.1 + f64::from(line.y)),
                        TaskMarkerPaintStyle {
                            font_size: node.font_size(14.0),
                            marker_color: task_marker_color(node),
                            check_color: crate::tree::node_color(
                                node,
                                StyleKey::TaskMarkerCheckColor,
                                "#ffffff",
                            ),
                        },
                        scale,
                    );
                }
            }
            return;
        }
        self.drawn.remove(&node.key);
        self.unwrapped.remove(&node.key);
        self.prealigned.remove(&node.key);
        let Some(layout) = self.layouts.get_mut(&node.key).map(Arc::make_mut) else {
            return;
        };
        let Some(rich) = &node.rich else {
            return;
        };
        let RichContent::Text { blocks, .. } = rich.as_ref() else {
            return;
        };
        break_aligned(layout, Some(width.max(0.0)), alignment_for_node(node));
        draw_markdown_blocks(target, layout, blocks, node, origin, width, scale);
    }

    pub fn measure_diff(&mut self, node: &Node) -> (f32, f32) {
        let Some(rich) = &node.rich else {
            return (0.0, 0.0);
        };
        let RichContent::Diff {
            rows,
            max_columns,
            max_line_number,
            ..
        } = rich.as_ref()
        else {
            return (0.0, 0.0);
        };
        let line_height = diff_line_height(node);
        // The widest gutter in the patch bounds the content inset, so every
        // file's code column starts at the same x and the rows stay aligned
        // even though each file sizes its own gutter.
        let gutter = diff_gutter_width(node, *max_line_number);
        let family = node.string(StyleKey::FontFamily, "monospace");
        let size = node.font_size(13.0);
        let column_width = match self.diff_column_widths.get(&node.key) {
            Some((cached_family, cached_size, width))
                if cached_family == family && *cached_size == size =>
            {
                *width
            }
            _ => {
                let mut builder = self.context.ranged_builder(&mut self.fonts, "W", 1.0, true);
                builder.push_default(StyleProperty::FontSize(size));
                builder.push_default(StyleProperty::FontWeight(FontWeight::new(700.0)));
                builder.push_default(StyleProperty::FontFamily(font_family_from_name(family)));
                let mut reference = builder.build("W");
                reference.break_all_lines(None);
                let width = reference.width().max(size * 0.62);
                self.diff_column_widths
                    .insert(node.key, (family.to_string(), size, width));
                width
            }
        };
        (
            (*max_columns as f32 * column_width
                + gutter * 2.0
                + DIFF_ACCENT_WIDTH as f32
                + DIFF_MARKER_WIDTH as f32)
                .ceil(),
            rows.len() as f32 * line_height,
        )
    }

    pub fn draw_diff<P: PaintTarget>(
        &mut self,
        target: &mut P,
        node: &Node,
        area: DiffPaintArea,
        foreground: Color,
        decorations: DiffPaintDecorations<'_>,
        scale: f64,
    ) {
        let Some(rich) = &node.rich else {
            return;
        };
        let RichContent::Diff { rows, .. } = rich.as_ref() else {
            return;
        };
        let line_height = f64::from(diff_line_height(node));
        if line_height <= 0.0 {
            return;
        }
        let start =
            (((area.clip.y0 - area.origin.1) / line_height).floor() as isize - 2).max(0) as usize;
        let end =
            (((area.clip.y1 - area.origin.1) / line_height).ceil() as usize + 2).min(rows.len());
        if start >= end {
            return;
        }
        let mut largest_end = 0usize;
        let highlight_prefix_ends: Vec<usize> = decorations
            .highlights
            .iter()
            .map(|highlight| {
                largest_end = largest_end.max(highlight.range.end);
                largest_end
            })
            .collect();
        self.diff_layouts
            .entry(node.key)
            .or_default()
            .retain(|index, _| *index >= start && *index < end);
        for (index, row) in rows.iter().enumerate().take(end).skip(start) {
            if !self.diff_layouts[&node.key].contains_key(&index) {
                let layout = self.build_diff_row(node, row);
                self.diff_layouts
                    .get_mut(&node.key)
                    .unwrap()
                    .insert(index, layout);
                self.shapes += 1;
            }
            let layouts = &self.diff_layouts[&node.key][&index];
            let y = area.origin.1 + index as f64 * line_height;
            let (background, text_color) = diff_row_colors(node, row.kind);
            if let Some(background) = background {
                target.fill(
                    Fill::NonZero,
                    Affine::scale(scale),
                    background,
                    &Rect::new(area.rect.x0, y, area.rect.x1, y + line_height),
                );
            }
            let gutter = f64::from(diff_gutter_width(node, row.gutter_digits as u32));
            let marker_width = DIFF_MARKER_WIDTH;
            let accent_width = DIFF_ACCENT_WIDTH;
            let old_x = area.origin.0 + accent_width;
            let new_x = old_x + gutter;
            let marker_x = new_x + gutter;
            let text_x = marker_x + marker_width;
            if let Some(accent) = diff_accent_color(node, row.kind) {
                target.fill(
                    Fill::NonZero,
                    Affine::scale(scale),
                    accent,
                    &Rect::new(
                        area.rect.x0,
                        y,
                        area.rect.x0 + accent_width,
                        y + line_height,
                    ),
                );
            }
            let gutter_color = crate::tree::node_color(node, StyleKey::DiffGutterColor, "#8b949e");
            if let Some(layout) = &layouts.old {
                draw_layout(target, layout, (old_x + 4.0, y), gutter_color, scale);
            }
            if let Some(layout) = &layouts.new {
                draw_layout(target, layout, (new_x + 4.0, y), gutter_color, scale);
            }
            if let Some(layout) = &layouts.marker {
                draw_layout(
                    target,
                    layout,
                    (marker_x + 6.0, y),
                    text_color.unwrap_or(foreground),
                    scale,
                );
            }
            for emphasis in &row.emphasis {
                let offset = row.content_offset();
                if emphasis.end <= offset || emphasis.start >= emphasis.end {
                    continue;
                }
                let anchor = Cursor::from_byte_index(
                    &layouts.content,
                    emphasis.start.max(offset) - offset,
                    Affinity::Downstream,
                );
                let focus = Cursor::from_byte_index(
                    &layouts.content,
                    emphasis.end - offset,
                    Affinity::Upstream,
                );
                for (box_rect, _) in Selection::new(anchor, focus).geometry(&layouts.content) {
                    let fill = if row.kind == DiffRowKind::Added {
                        crate::tree::node_color(
                            node,
                            StyleKey::DiffAddedEmphasisBackground,
                            "#bbf7d0",
                        )
                    } else {
                        crate::tree::node_color(
                            node,
                            StyleKey::DiffRemovedEmphasisBackground,
                            "#fecaca",
                        )
                    };
                    target.fill(
                        Fill::NonZero,
                        Affine::scale(scale),
                        fill,
                        &Rect::new(
                            text_x + box_rect.x0,
                            y + box_rect.y0,
                            text_x + box_rect.x1,
                            y + box_rect.y1,
                        ),
                    );
                }
            }
            let last_highlight = decorations
                .highlights
                .partition_point(|highlight| highlight.range.start < row.range.end);
            let first_highlight = highlight_prefix_ends[..last_highlight]
                .partition_point(|end| *end <= row.range.start);
            for highlight in &decorations.highlights[first_highlight..last_highlight] {
                let start = highlight.range.start.max(row.range.start);
                let end = highlight.range.end.min(row.range.end);
                let offset = row.content_offset();
                if start >= end || end - row.range.start <= offset {
                    continue;
                }
                let anchor = Cursor::from_byte_index(
                    &layouts.content,
                    (start - row.range.start).max(offset) - offset,
                    Affinity::Downstream,
                );
                let focus = Cursor::from_byte_index(
                    &layouts.content,
                    end - row.range.start - offset,
                    Affinity::Upstream,
                );
                for (box_rect, _) in Selection::new(anchor, focus).geometry(&layouts.content) {
                    target.fill(
                        Fill::NonZero,
                        Affine::scale(scale),
                        highlight.color,
                        &Rect::new(
                            text_x + box_rect.x0,
                            y + box_rect.y0,
                            text_x + box_rect.x1,
                            y + box_rect.y1,
                        ),
                    );
                }
            }
            if let Some((selection_start, selection_end)) = decorations.selection {
                let start = selection_start.max(row.range.start);
                let end = selection_end.min(row.range.end);
                let offset = row.content_offset();
                if start < end && end - row.range.start > offset {
                    let anchor = Cursor::from_byte_index(
                        &layouts.content,
                        (start - row.range.start).max(offset) - offset,
                        Affinity::Downstream,
                    );
                    let focus = Cursor::from_byte_index(
                        &layouts.content,
                        end - row.range.start - offset,
                        Affinity::Upstream,
                    );
                    for (box_rect, _) in Selection::new(anchor, focus).geometry(&layouts.content) {
                        target.fill(
                            Fill::NonZero,
                            Affine::scale(scale),
                            decorations.selection_color,
                            &Rect::new(
                                text_x + box_rect.x0,
                                y + box_rect.y0,
                                text_x + box_rect.x1,
                                y + box_rect.y1,
                            ),
                        );
                    }
                }
            }
            draw_layout(
                target,
                &layouts.content,
                (text_x, y),
                text_color.unwrap_or(foreground),
                scale,
            );
        }
    }

    fn build_diff_row(&mut self, node: &Node, row: &DiffRow) -> DiffRowLayouts {
        let mut builder =
            self.context
                .ranged_builder(&mut self.fonts, row.content_text(), 1.0, true);
        builder.push_default(StyleProperty::FontSize(node.font_size(13.0)));
        builder.push_default(StyleProperty::FontFamily(font_family_from_name(
            node.string(StyleKey::FontFamily, "monospace"),
        )));
        builder.push_default(StyleProperty::LineHeight(node.line_height(1.5)));
        if matches!(row.kind, DiffRowKind::Header | DiffRowKind::Hunk) {
            builder.push_default(StyleProperty::FontWeight(FontWeight::new(650.0)));
        }
        let offset = row.content_offset();
        for span in &row.syntax {
            if span.range.end <= offset {
                continue;
            }
            builder.push(
                StyleProperty::Brush(TextBrush::color(syntax_color(node, span.kind).to_string())),
                span.range.start.max(offset) - offset..span.range.end - offset,
            );
        }
        for range in &row.emphasis {
            if range.end <= offset {
                continue;
            }
            builder.push(
                StyleProperty::FontWeight(FontWeight::new(700.0)),
                range.start.max(offset) - offset..range.end - offset,
            );
        }
        let mut content = compact(builder.build(row.content_text()));
        content.break_all_lines(None);
        let old = row
            .old_line
            .map(|line| self.build_diff_chrome(node, &line.to_string()));
        let new = row
            .new_line
            .map(|line| self.build_diff_chrome(node, &line.to_string()));
        let marker = match row.kind {
            DiffRowKind::Added => Some("+"),
            DiffRowKind::Removed => Some("−"),
            DiffRowKind::Context => Some("·"),
            _ => None,
        }
        .map(|marker| self.build_diff_chrome(node, marker));
        DiffRowLayouts {
            content,
            old,
            new,
            marker,
        }
    }

    fn build_diff_chrome(&mut self, node: &Node, value: &str) -> Layout<TextBrush> {
        let mut builder = self
            .context
            .ranged_builder(&mut self.fonts, value, 1.0, true);
        builder.push_default(StyleProperty::FontSize(
            (node.font_size(13.0) * 0.88).max(9.0),
        ));
        builder.push_default(StyleProperty::FontFamily(font_family_from_name(
            node.string(StyleKey::FontFamily, "monospace"),
        )));
        builder.push_default(StyleProperty::LineHeight(node.line_height(1.5)));
        let mut layout = compact(builder.build(value));
        layout.break_all_lines(None);
        layout
    }

    /// As `hit_at`, in a diff's rows: the caret index nearest (x, y) and whether the character
    /// under it is the one before.
    pub fn diff_hit_at(&mut self, node: &Node, x: f32, y: f32) -> Option<(usize, bool)> {
        let RichContent::Diff { rows, .. } = node.rich.as_ref()?.as_ref() else {
            return None;
        };
        let line_height = diff_line_height(node);
        if line_height <= 0.0 || rows.is_empty() {
            return None;
        }
        let index = (y.max(0.0) / line_height).floor() as usize;
        let row = rows.get(index)?;
        if !self
            .diff_layouts
            .get(&node.key)
            .is_some_and(|layouts| layouts.contains_key(&index))
        {
            let layout = self.build_diff_row(node, row);
            self.diff_layouts
                .entry(node.key)
                .or_default()
                .insert(index, layout);
        }
        // The same per-file gutter the row was painted with, so a click maps to
        // the same character the reader sees under the pointer.
        let content_inset = diff_content_inset(node, row.gutter_digits as u32) as f32;
        if x < content_inset {
            return Some((row.range.start, false));
        }
        let content_x = (x - content_inset).max(0.0);
        let layouts = self.diff_layouts.get(&node.key)?.get(&index)?;
        let cursor = Cursor::from_point(&layouts.content, content_x, line_height * 0.5);
        Some((
            row.range.start + row.content_offset() + cursor.index().min(row.content_text().len()),
            cursor.affinity() == Affinity::Upstream,
        ))
    }
    /// Where the caret of an empty field sits in a line box `width` wide: CSS lays the empty
    /// line out in the field's direction (`alignment_for_node`), at its `textAlign` edge or
    /// centre, whatever its placeholder's direction.
    pub fn empty_caret_x(&self, id: NodeKey, width: f32) -> f64 {
        let width = f64::from(width.max(0.0));
        match self
            .alignments
            .get(&id)
            .copied()
            .unwrap_or(parley::Alignment::Start)
        {
            parley::Alignment::Center => width / 2.0,
            parley::Alignment::End | parley::Alignment::Right => (width - 1.0).max(0.0),
            _ => 0.0,
        }
    }
    pub fn caret_rect(
        &mut self,
        id: NodeKey,
        index: usize,
        width: Option<f32>,
    ) -> Option<parley::BoundingBox> {
        if self.chunked.contains_key(&id) {
            return self.chunk_caret_rect(id, index, width);
        }
        let upstream = match self.upstream_hits.get(&id) {
            Some(&hit) if hit == index => true,
            Some(_) => {
                self.upstream_hits.remove(&id);
                false
            }
            None => false,
        };
        self.caret_rect_at(id, index, upstream, width)
    }
    /// The caret box at byte `index` of a text shaped as one layout, on the line before a soft
    /// break there when `upstream`, else on the line after it.
    pub(crate) fn caret_rect_at(
        &mut self,
        id: NodeKey,
        index: usize,
        upstream: bool,
        width: Option<f32>,
    ) -> Option<parley::BoundingBox> {
        let layout = self.broken_layout(id, width)?;
        let mut rect =
            Cursor::from_byte_index(layout, index, affinity(upstream)).geometry(layout, 1.0);
        let dy = shifted_y(layout, rect.y0) - rect.y0;
        rect.y0 += dy;
        rect.y1 += dy;
        Some(rect)
    }
    /// The caret one character (or word) to the left or right of byte `index` on screen,
    /// through right-to-left runs as they show: its index and whether it is upstream.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn visual_move(
        &mut self,
        id: NodeKey,
        (index, upstream): (usize, bool),
        (right, word): (bool, bool),
        width: Option<f32>,
    ) -> Option<(usize, bool)> {
        let layout = self.broken_layout(id, width)?;
        let cursor = Cursor::from_byte_index(layout, index, affinity(upstream));
        let moved = match (right, word) {
            (true, false) => cursor.next_visual(layout),
            (false, false) => cursor.previous_visual(layout),
            (true, true) => cursor.next_visual_word(layout),
            (false, true) => cursor.previous_visual_word(layout),
        };
        Some((moved.index(), moved.affinity() == Affinity::Upstream))
    }
    /// The lines of a text shaped as one layout broken at `width`, placed as `range_rects`
    /// places them (raised and lowered runs grow the lines they are on).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn line_boxes(&mut self, id: NodeKey, width: Option<f32>) -> Vec<LineBox> {
        let Some(layout) = self.broken_layout(id, width) else {
            return vec![];
        };
        let offsets = shifted_line_extents(layout).map(|extents| shifted_line_offsets(&extents).0);
        layout
            .lines()
            .enumerate()
            .map(|(index, line)| {
                let metrics = line.metrics();
                let shift = offsets.as_ref().map_or(0.0, |offsets| offsets[index]);
                LineBox {
                    range: line.text_range(),
                    left: metrics.offset + metrics.inline_min_coord,
                    advance: metrics.advance,
                    top: metrics.block_min_coord + shift,
                    bottom: metrics.block_max_coord + shift,
                    baseline: metrics.baseline + shift,
                    ascent: metrics.baseline - metrics.content_block_min_coord,
                    descent: metrics.content_block_max_coord - metrics.baseline,
                }
            })
            .collect()
    }
    /// The widest line's advance of a text shaped as one layout broken at `width`, unrounded
    /// (`measure` rounds a box's width up).
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn layout_width(&mut self, id: NodeKey, width: Option<f32>) -> f32 {
        self.broken_layout(id, width).map_or(0.0, Layout::width)
    }
    /// The grapheme boundary after (`forward`) or before byte `index` of `text`, shaped as one
    /// layout: Parley's clusters, which a caret steps over whole.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn grapheme_boundary(
        &mut self,
        id: NodeKey,
        text: &str,
        (index, forward): (usize, bool),
        width: Option<f32>,
    ) -> usize {
        let index = index.min(text.len());
        let next_char = |at: usize| at + text[at..].chars().next().map_or(0, char::len_utf8);
        let previous_char =
            |at: usize| at - text[..at].chars().next_back().map_or(0, char::len_utf8);
        let Some(layout) = self.broken_layout(id, width) else {
            return if forward {
                next_char(index)
            } else {
                previous_char(index)
            };
        };
        if forward {
            if index >= text.len() {
                return text.len();
            }
            parley::Cluster::from_byte_index(layout, index)
                .map(|cluster| cluster.text_range())
                .filter(|range| range.end > index)
                .map_or_else(|| next_char(index), |range| range.end)
        } else {
            if index == 0 {
                return 0;
            }
            parley::Cluster::from_byte_index(layout, index - 1)
                .map(|cluster| cluster.text_range())
                .filter(|range| range.start < index)
                .map_or_else(|| previous_char(index), |range| range.start)
        }
    }
    /// The word (or run of space or punctuation) around byte `index` of `text`, shaped as one
    /// layout, as Parley's word boundaries cut it: what a double click selects. At the end of
    /// the text, the word before it.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn word_at(
        &mut self,
        id: NodeKey,
        text: &str,
        index: usize,
        width: Option<f32>,
    ) -> (usize, usize) {
        let at = index.min(text.len());
        let Some(at) = (at < text.len())
            .then_some(at)
            .or_else(|| at.checked_sub(1))
        else {
            return (0, 0);
        };
        let character = |at: usize| {
            let mut start = at;
            while !text.is_char_boundary(start) {
                start -= 1;
            }
            (
                start,
                start + text[start..].chars().next().map_or(0, char::len_utf8),
            )
        };
        let Some(layout) = self.broken_layout(id, width) else {
            return character(at);
        };
        let Some(mut cluster) = parley::Cluster::from_byte_index(layout, at) else {
            return character(at);
        };
        let mut first = !cluster.is_word_boundary();
        if first && let Some(previous) = cluster.previous_logical_word() {
            cluster = previous;
            first = false;
        }
        let start = if first { 0 } else { cluster.text_range().start };
        let end = cluster
            .next_logical_word()
            .map_or(text.len(), |next| next.text_range().start);
        (start, end.max(start))
    }
    /// The caret box at `index` for a lookup (assistive tools) that must not move where the
    /// field's own caret is drawn.
    pub fn position_rect(
        &mut self,
        id: NodeKey,
        index: usize,
        width: Option<f32>,
    ) -> Option<parley::BoundingBox> {
        let hit = self.upstream_hits.remove(&id);
        let rect = self.caret_rect(id, index, width);
        if let Some(hit) = hit {
            self.upstream_hits.insert(id, hit);
        }
        rect
    }
    pub fn range_rects(
        &mut self,
        id: NodeKey,
        start: usize,
        end: usize,
        width: Option<f32>,
    ) -> Vec<parley::BoundingBox> {
        if start >= end {
            return vec![];
        }
        if self.chunked.contains_key(&id) {
            return self.chunk_range_rects(id, start, end, width);
        }
        if self.markdown_lines.contains_key(&id) {
            self.layout_markdown_lines(id, width);
            let mut result = Vec::new();
            let lines = &self.markdown_lines[&id];
            let first = lines.partition_point(|line| line.range.end <= start);
            let last = lines.partition_point(|line| line.range.start < end);
            for line in &lines[first..last] {
                let local_start =
                    start.max(line.range.start).min(line.content_end) - line.range.start;
                let local_end = end.min(line.content_end).max(line.range.start) - line.range.start;
                if local_start < local_end {
                    let anchor =
                        Cursor::from_byte_index(&line.layout, local_start, Affinity::Downstream);
                    let focus =
                        Cursor::from_byte_index(&line.layout, local_end, Affinity::Upstream);
                    for (rect, _) in Selection::new(anchor, focus).geometry(&line.layout) {
                        let scroll = line
                            .block_start
                            .and_then(|block| self.markdown_scroll.get(&(id, block)))
                            .copied()
                            .unwrap_or(0.0);
                        let x0 = rect.x0 - f64::from(scroll);
                        let x1 = rect.x1 - f64::from(scroll);
                        let (x0, x1) = if line.nowrap
                            && let Some(width) = width
                        {
                            (
                                x0.clamp(0.0, f64::from(width)),
                                x1.clamp(0.0, f64::from(width)),
                            )
                        } else {
                            (x0, x1)
                        };
                        if x0 < x1 {
                            result.push(parley::BoundingBox::new(
                                x0,
                                rect.y0 + f64::from(line.y),
                                x1,
                                rect.y1 + f64::from(line.y),
                            ));
                        }
                    }
                }
            }
            return result;
        }
        // Hidden text lies under the ellipsis.
        if let Some((layout, head, (from, at))) = self.elided(id) {
            let start = if start <= head {
                start
            } else if start < from {
                head
            } else {
                start - from + at
            };
            let end = if end <= head {
                end
            } else if end <= from {
                at
            } else {
                end - from + at
            };
            return layout_range_rects(layout, start, end);
        }
        let Some(layout) = self.broken_layout(id, width) else {
            return vec![];
        };
        layout_range_rects(layout, start, end)
    }
    /// Whether the text of `id` runs right to left (its first paragraph's direction).
    pub fn is_rtl(&self, id: NodeKey) -> bool {
        if let Some(text) = self.chunked.get(&id) {
            return text
                .chunks
                .first()
                .is_some_and(|chunk| chunk.layout.is_rtl());
        }
        self.layouts.get(&id).is_some_and(|layout| layout.is_rtl())
    }
    /// Where the lines of `id` broken at `width` reach sideways (`layout_line_extent`).
    pub fn line_extent(&mut self, id: NodeKey, width: Option<f32>) -> (f32, f32) {
        if self.chunked.contains_key(&id) {
            return self.chunk_line_extent(id, width);
        }
        self.broken_layout(id, width)
            .map_or((0.0, 0.0), layout_line_extent)
    }
    /// `range_rects` of the text `start..end` shows: none over the ellipsis, which hides the rest
    /// (an inline run's ink).
    pub fn shown_range_rects(
        &mut self,
        id: NodeKey,
        start: usize,
        end: usize,
        width: Option<f32>,
    ) -> Vec<parley::BoundingBox> {
        let Some((_, head, (from, _))) = self.elided(id) else {
            return self.range_rects(id, start, end, width);
        };
        let mut rects = self.range_rects(id, start, end.min(head), width);
        rects.extend(self.range_rects(id, start.max(from), end, width));
        rects
    }
    /// A one-line static text cut at its start or middle as last painted (`elide_line`): that
    /// layout, the end of the start kept, and where the end kept starts in the text and in the
    /// layout. Its runs, selection and pointer go by what it shows.
    fn elided(&self, id: NodeKey) -> Option<(&Layout<TextBrush>, usize, (usize, usize))> {
        if self.truncated.is_empty() || !self.nowrap.contains(&id) {
            return None;
        }
        let (_, _, layout, head, tail) = self.truncated.get(&id)?;
        Some((layout.as_ref()?, *head, (*tail)?))
    }
    /// The baseline of the line at `y` (as `range_rects` places lines) of a text shaped as one
    /// layout; `None` for markdown and chunked texts.
    pub fn line_baseline(&mut self, id: NodeKey, y: f64, width: Option<f32>) -> Option<f64> {
        if self.chunked.contains_key(&id) || self.markdown_lines.contains_key(&id) {
            return None;
        }
        let layout = self.broken_layout(id, width)?;
        let offsets = shifted_line_extents(layout).map(|extents| shifted_line_offsets(&extents).0);
        let last = layout.len().checked_sub(1)?;
        layout.lines().enumerate().find_map(|(index, line)| {
            let offset = offsets.as_ref().map_or(0.0, |offsets| offsets[index]);
            let metrics = line.metrics();
            (y < f64::from(metrics.block_max_coord + offset) || index == last)
                .then(|| f64::from(metrics.baseline + offset))
        })
    }
    pub fn index_at(&mut self, id: NodeKey, x: f32, y: f32, width: Option<f32>) -> Option<usize> {
        self.hit_at(id, x, y, width).map(|(index, _)| index)
    }
    /// The caret index nearest (x, y), as `index_at`, and whether the character under the
    /// point is the one before it rather than the one after (the point is over its trailing
    /// half, or past the end of its line).
    pub fn hit_at(
        &mut self,
        id: NodeKey,
        x: f32,
        y: f32,
        width: Option<f32>,
    ) -> Option<(usize, bool)> {
        if self.chunked.contains_key(&id) {
            return self.chunk_hit_at(id, x, y, width);
        }
        if self.markdown_lines.contains_key(&id) {
            self.layout_markdown_lines(id, width);
            let lines = self.markdown_lines.get(&id)?;
            let line = lines
                .get(lines.partition_point(|line| y >= line.y + line.height))
                .or_else(|| lines.last())?;
            let scroll = line
                .block_start
                .and_then(|block| self.markdown_scroll.get(&(id, block)))
                .copied()
                .unwrap_or(0.0);
            let cursor = Cursor::from_point(&line.layout, x + scroll, (y - line.y).max(0.0));
            return Some((
                (line.range.start + cursor.index()).min(line.content_end),
                cursor.affinity() == Affinity::Upstream,
            ));
        }
        // Past the ellipsis' start: at the end of the text it hides, or in the end kept.
        if let Some((layout, head, (from, at))) = self.elided(id) {
            let cursor = Cursor::from_point(layout, x, y);
            let index = cursor.index();
            return Some((
                if index <= head {
                    index
                } else {
                    index.max(at) - at + from
                },
                cursor.affinity() == Affinity::Upstream,
            ));
        }
        let layout = self.broken_layout(id, width)?;
        let cursor = Cursor::from_point(layout, x, y);
        // Only a soft wrap gives one index two caret places; past a hard break the caret
        // belongs where typing inserts, on the next line.
        let soft_end = cursor.affinity() == Affinity::Upstream
            && cursor
                .upstream_cluster(layout)
                .is_some_and(|cluster| cluster.is_soft_line_break());
        if soft_end {
            self.upstream_hits.insert(id, cursor.index());
        } else if !self.upstream_hits.is_empty() {
            self.upstream_hits.remove(&id);
        }
        Some((cursor.index(), cursor.affinity() == Affinity::Upstream))
    }
    /// The layout of `id` broken at `width` (unless it never wraps) with its alignment. One
    /// already broken into those lines at those positions is used as it is: breaking it again
    /// would cost as much and copy a layout shared with an equal text.
    fn broken_layout(&mut self, id: NodeKey, width: Option<f32>) -> Option<&Layout<TextBrush>> {
        let align = self
            .alignments
            .get(&id)
            .copied()
            .unwrap_or(parley::Alignment::Start);
        let width = self.wrap_width(id, width).map(|width| width.max(0.0));
        if !breaks_as_is(self.layouts.get(&id)?, width, align) {
            self.drawn.remove(&id);
            self.unwrapped.remove(&id);
            self.prealigned.remove(&id);
            break_aligned(Arc::make_mut(self.layouts.get_mut(&id)?), width, align);
        }
        self.layouts.get(&id).map(|layout| &**layout)
    }

    pub(crate) fn accessibility_lines(
        &mut self,
        id: NodeKey,
        value: &str,
        width: Option<f32>,
    ) -> Vec<AccessibilityTextLine> {
        if self.chunked.contains_key(&id) {
            return self.chunk_accessibility_lines(id, value, width);
        }
        if self.markdown_lines.contains_key(&id) {
            self.layout_markdown_lines(id, width);
            let mut result = Vec::new();
            let mut visual_index = 0;
            for line in &self.markdown_lines[&id] {
                let Some(local_value) = value.get(line.range.start..line.content_end) else {
                    continue;
                };
                let mut visual = markdown_accessibility_lines(line, local_value, visual_index);
                let scroll = line
                    .block_start
                    .and_then(|block| self.markdown_scroll.get(&(id, block)))
                    .copied()
                    .unwrap_or(0.0);
                for run in &mut visual {
                    run.x0 -= f64::from(scroll);
                    run.x1 -= f64::from(scroll);
                }
                if line.range.end > line.content_end
                    && let Some(last) = visual.last_mut()
                {
                    last.byte_range.end = line.range.end;
                    last.character_positions
                        .push(last.character_positions.last().copied().unwrap_or(0.0));
                    last.character_widths.push(0.0);
                }
                visual_index += line.layout.lines().count();
                result.extend(visual);
            }
            return result;
        }
        let align = self
            .alignments
            .get(&id)
            .copied()
            .unwrap_or(parley::Alignment::Start);
        self.drawn.remove(&id);
        self.unwrapped.remove(&id);
        self.prealigned.remove(&id);
        let Some(layout) = self.layouts.get_mut(&id).map(Arc::make_mut) else {
            return vec![];
        };
        let width = width.map(|width| width.max(0.0));
        // Broken so already (as last drawn): breaking it again gives the same lines.
        if layout.alignment() != Some(align)
            || layout.layout_max_advance().to_bits() != width.unwrap_or(f32::MAX).to_bits()
        {
            break_aligned(layout, width, align);
        }
        layout_accessibility_lines(layout, value)
    }

    /// Horizontal space reserved for a `Code` line-number gutter.
    ///
    /// After `prepare`, this is derived from the widest actually shaped number,
    /// plus 8px of padding on each side. The fallback only covers geometry
    /// queries that happen before the text engine has prepared the node.
    pub fn code_gutter_width(&self, node: &Node) -> f32 {
        if node.kind != "code" || !node.extra().show_line_numbers {
            return 0.0;
        }
        self.code_gutter_widths
            .get(&node.key)
            .copied()
            .unwrap_or_else(|| estimated_code_gutter_width(node))
    }

    pub fn code_gutter_inset(&self, node: &Node) -> f32 {
        self.code_gutter_width(node)
    }

    /// The first line's baseline from the top of the text's content box, as last broken by
    /// `measure`: what `align: baseline` lines up. `None` before the text has lines.
    pub fn first_baseline(&self, id: NodeKey) -> Option<f32> {
        if let Some(baseline) = self.evicted.get(&id) {
            return *baseline;
        }
        if let Some(lines) = self.markdown_lines.get(&id) {
            let line = lines.first()?;
            // Measured from cached sizes, it may be broken at another width.
            let measured = self
                .markdown_measured
                .get(&id)
                .and_then(|measured| measured.first())
                .and_then(|&(width, _)| line.baseline(if line.nowrap { None } else { width }));
            return Some(
                line.y
                    + match measured {
                        Some(baseline) => baseline,
                        None => line.layout.lines().next()?.metrics().baseline,
                    },
            );
        }
        // A text holding controls: as last measured, which a cached width leaves unbroken.
        if let Some(measured) = self
            .measure_cache
            .get(&id)
            .and_then(|cache| cache.inline.last())
        {
            return measured.baseline;
        }
        layout_first_baseline(self.layouts.get(&id)?)
    }
}

fn layout_first_baseline(layout: &Layout<TextBrush>) -> Option<f32> {
    let baseline = layout.lines().next()?.metrics().baseline;
    // Raised runs on the first line grow it upward and move its baseline down.
    let shift = shifted_line_extents(layout)
        .and_then(|extents| extents.first().map(|(top, _)| *top))
        .unwrap_or(0.0);
    Some(baseline + shift)
}

/// Origin offsets that make each gutter number share the exact baseline of the
/// source line it labels.
fn code_gutter_y_offsets(layout: &Layout<TextBrush>, gutters: &[Layout<TextBrush>]) -> Vec<f64> {
    layout
        .lines()
        .zip(gutters)
        .filter_map(|(line, gutter)| {
            let gutter_baseline = gutter.lines().next()?.metrics().baseline;
            Some(f64::from(line.metrics().baseline) - f64::from(gutter_baseline))
        })
        .collect()
}

/// Height a `Code` block needs to hold every line it draws.
fn code_content_height(layout: &mut Layout<TextBrush>) -> f32 {
    // Parley exposes absolute block coordinates for every shaped line. The
    // bottom of the last line is the full painted extent; cursor y0 plus
    // descent only covers part of that box and clips short multi-line blocks.
    layout
        .lines()
        .map(|line| line.metrics().block_max_coord)
        .fold(layout.height(), f32::max)
        .ceil()
}

fn estimated_code_gutter_width(node: &Node) -> f32 {
    if node.kind != "code" || !node.extra().show_line_numbers {
        return 0.0;
    }
    // `prepare` replaces this estimate with the actual shaped width.
    let digits = node.text.split('\n').count().max(1).to_string().len() as f32;
    (digits * node.font_size(13.0) * 0.62 + CODE_GUTTER_PADDING * 2.0).ceil()
}

fn diff_gutter_width(node: &Node, max_line_number: u32) -> f32 {
    let digits = max_line_number.max(1).to_string().len() as f32;
    (digits * node.font_size(13.0) * 0.56 + 14.0).max(32.0)
}

#[cfg(test)]
pub(crate) mod layout_tests;
#[cfg(test)]
mod rich_measure_tests;

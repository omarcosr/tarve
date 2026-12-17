//! SVG `<text>`. usvg is built without a text layout of its own (that brings a second font
//! database and shaper), so before it parses, each `<text>` becomes a group of paths: its
//! glyphs, laid out by parley in the text engine's fonts (`crate::text::with_engine_fonts`)
//! and outlined as the app draws its own text. What the glyphs look like (font, size,
//! positions, `text-anchor`, `<textPath>`) is read here, style sheets included; how they are
//! painted (fill, stroke, opacity, `currentColor`) stays declarations for usvg.

use std::{borrow::Cow, collections::HashMap, fmt::Write as _, ops::Range};

use parley::{FontFamily, FontStyle, FontWeight, FontWidth, Layout, LayoutContext, StyleProperty};
use resvg::usvg::roxmltree::{self, Node, NodeId};
use swash::scale::ScaleContext;
use vello::kurbo::{Affine, BezPath, PathEl, Point, Rect, Shape};

use crate::canvas::Shaper;
use crate::text::{GlyphOutlines, TextBrush};

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XLINK_NS: &str = "http://www.w3.org/1999/xlink";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// A browser's default font size (`medium`).
const MEDIUM: f64 = 16.0;

/// Properties of the text itself.
const TEXT: &[&str] = &[
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "font-stretch",
    "font-kerning",
    "letter-spacing",
    "word-spacing",
    "text-anchor",
    "dominant-baseline",
    "baseline-shift",
    "text-decoration",
    "direction",
    "display",
];

/// Inherited paint: a path takes those its `<text>` and spans set, and inherits the others.
const PAINT: &[&str] = &[
    "fill",
    "fill-opacity",
    "fill-rule",
    "stroke",
    "stroke-width",
    "stroke-opacity",
    "stroke-linecap",
    "stroke-linejoin",
    "stroke-miterlimit",
    "stroke-dasharray",
    "stroke-dashoffset",
    "color",
    "visibility",
    "clip-rule",
    "paint-order",
];

/// The `<text>` element's own (not inherited), with their initial values: on its group.
const GROUP: &[(&str, &str)] = &[
    ("opacity", "1"),
    ("filter", "none"),
    ("mask", "none"),
    ("clip-path", "none"),
    ("mix-blend-mode", "normal"),
    ("isolation", "auto"),
];

/// `source` with its `<text>` elements as paths; `None` when it has none or does not parse
/// (usvg tells why).
pub(super) fn outlined(source: &str) -> Option<String> {
    let options = roxmltree::ParsingOptions {
        allow_dtd: true,
        ..Default::default()
    };
    let document = roxmltree::Document::parse_with_options(source, options).ok()?;
    // Before the root element is the DTD, whose entities hold markup that is no element.
    let mut previous_end = document.root_element().range().start;
    let texts: Vec<Node<'_, '_>> = document
        .descendants()
        .filter(|node| is(node, "text") && !node.ancestors().skip(1).any(|up| is(&up, "text")))
        .filter(|node| {
            // An element from a DTD entity is not where its range says.
            let range = node.range();
            let at_source = range.start >= previous_end
                && source
                    .get(range.clone())
                    .is_some_and(|text| text.starts_with("<text"));
            if at_source {
                previous_end = range.end;
            }
            at_source
        })
        .collect();
    if texts.is_empty() {
        return None;
    }
    let sheet = style_sheet(&document);
    let viewport = viewport(document.root_element());
    let mut known_above = HashMap::new();
    let groups: Vec<String> = crate::text::with_engine_fonts(|fonts| {
        let mut layouts = LayoutContext::new();
        let mut outlines = ScaleContext::new();
        let mut shaper = Shaper {
            fonts,
            layouts: &mut layouts,
            outlines: &mut outlines,
        };
        texts
            .iter()
            .map(|&text| {
                let above = inherited(text.parent_element(), &sheet, &mut known_above);
                let mut text = Text::new(text, above, &sheet, &document);
                text.positions(viewport);
                let (paths, cells) = text.lay_out(&mut shaper);
                text.group(&paths, cells)
            })
            .collect()
    });
    let mut out =
        String::with_capacity(source.len() + groups.iter().map(String::len).sum::<usize>());
    let mut copied = 0;
    for (text, group) in texts.iter().zip(&groups) {
        let range = text.range();
        out.push_str(&source[copied..range.start]);
        out.push_str(group);
        copied = range.end;
    }
    out.push_str(&source[copied..]);
    Some(out)
}

/// An element of the SVG namespace named `name`.
fn is(node: &Node<'_, '_>, name: &str) -> bool {
    node.is_element()
        && node.tag_name().name() == name
        && node.tag_name().namespace() == Some(SVG_NS)
}

/// The document's style sheets, as usvg reads them.
fn style_sheet<'a>(document: &'a roxmltree::Document<'_>) -> simplecss::StyleSheet<'a> {
    let mut sheet = simplecss::StyleSheet::new();
    for node in document.descendants().filter(|node| is(node, "style")) {
        if node
            .attribute("type")
            .is_some_and(|kind| kind != "text/css")
        {
            continue;
        }
        if let Some(text) = node.text() {
            sheet.parse_more(text);
        }
    }
    sheet
}

/// What percentages of `x` and `y` are of: the root's `viewBox`, else its size.
fn viewport(root: Node<'_, '_>) -> (f64, f64) {
    let numbers: Vec<f64> = root
        .attribute("viewBox")
        .map(|view_box| {
            svgtypes::NumberListParser::from(view_box)
                .filter_map(Result::ok)
                .collect()
        })
        .unwrap_or_default();
    if let [_, _, width, height] = numbers[..]
        && width > 0.0
        && height > 0.0
    {
        return (width, height);
    }
    let side = |name: &str| {
        root.attribute(name)
            .and_then(|value| length(value, MEDIUM, 100.0))
            .filter(|side| *side > 0.0)
            .unwrap_or(100.0)
    };
    (side("width"), side("height"))
}

struct XmlNode<'a, 'i>(Node<'a, 'i>);

impl simplecss::Element for XmlNode<'_, '_> {
    fn parent_element(&self) -> Option<Self> {
        self.0.parent_element().map(XmlNode)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        self.0.prev_sibling_element().map(XmlNode)
    }

    fn has_local_name(&self, name: &str) -> bool {
        self.0.tag_name().name() == name
    }

    fn attribute_matches(&self, name: &str, operator: simplecss::AttributeOperator<'_>) -> bool {
        self.0
            .attribute(name)
            .is_some_and(|value| operator.matches(value))
    }

    fn pseudo_class_matches(&self, class: simplecss::PseudoClass<'_>) -> bool {
        class == simplecss::PseudoClass::FirstChild && self.prev_sibling_element().is_none()
    }
}

/// The declarations an element gets: its attributes, then the style sheets' rules (by
/// specificity), then its `style`. A later one wins unless only an earlier one is `!important`.
struct Declared<'a>(Vec<(&'a str, &'a str, bool)>);

impl<'a> Declared<'a> {
    fn of(node: Node<'a, '_>, sheet: &simplecss::StyleSheet<'a>) -> Self {
        let mut declared = Self(Vec::new());
        for attribute in node.attributes() {
            if attribute.namespace().is_none() && known(attribute.name()) {
                declared.set(attribute.name(), attribute.value(), false);
            }
        }
        for rule in &sheet.rules {
            if rule.selector.matches(&XmlNode(node)) {
                for declaration in &rule.declarations {
                    declared.declare(declaration);
                }
            }
        }
        if let Some(style) = node.attribute("style") {
            for declaration in simplecss::DeclarationTokenizer::from(style) {
                declared.declare(&declaration);
            }
        }
        declared
    }

    fn declare(&mut self, declaration: &simplecss::Declaration<'a>) {
        if declaration.name != "font" {
            if known(declaration.name) {
                self.set(declaration.name, declaration.value, declaration.important);
            }
            return;
        }
        let Ok(font) = svgtypes::FontShorthand::from_str(declaration.value) else {
            return;
        };
        for (name, value) in [
            ("font-style", font.font_style.unwrap_or("normal")),
            ("font-weight", font.font_weight.unwrap_or("normal")),
            ("font-stretch", font.font_stretch.unwrap_or("normal")),
            ("font-size", font.font_size),
            ("font-family", font.font_family),
        ] {
            self.set(name, value, declaration.important);
        }
    }

    fn set(&mut self, name: &'a str, value: &'a str, important: bool) {
        let value = value.trim();
        match self.0.iter_mut().find(|(known, ..)| *known == name) {
            Some(slot) if important || !slot.2 => *slot = (name, value, important),
            Some(_) => {}
            None => self.0.push((name, value, important)),
        }
    }

    /// The value of `name`; `inherit` is the parent's, as when none is set.
    fn get(&self, name: &str) -> Option<&'a str> {
        self.0
            .iter()
            .find(|(known, ..)| *known == name)
            .map(|(_, value, _)| *value)
            .filter(|value| *value != "inherit")
    }
}

/// The `<text>` element's own that its group keeps as they are: a `<switch>` reads the
/// conditions, and CSS transforms override the `transform` attribute.
const CONDITIONS: &[&str] = &["systemLanguage", "requiredExtensions", "requiredFeatures"];
const TRANSFORM: &[&str] = &["transform", "transform-origin"];

fn known(name: &str) -> bool {
    TEXT.contains(&name)
        || PAINT.contains(&name)
        || TRANSFORM.contains(&name)
        || GROUP.iter().any(|(known, _)| *known == name)
}

#[derive(Clone, Copy, PartialEq)]
enum Anchor {
    Start,
    Middle,
    End,
}

/// `dominant-baseline`: which of the font's baselines sits on the text's `y`.
#[derive(Clone, Copy)]
enum Baseline {
    Alphabetic,
    Middle,
    Central,
    Hanging,
    Mathematical,
    TextTop,
    TextBottom,
}

/// The inherited text properties, computed.
#[derive(Clone)]
struct Font<'a> {
    /// The CSS family list; empty for the browser's default.
    family: &'a str,
    size: f64,
    weight: f32,
    style: FontStyle,
    stretch: f32,
    kerning: bool,
    letter_spacing: f64,
    word_spacing: f64,
    anchor: Anchor,
    baseline: Baseline,
    rtl: bool,
    /// `xml:space="preserve"`.
    preserve: bool,
}

impl Default for Font<'_> {
    fn default() -> Self {
        Self {
            family: "",
            size: MEDIUM,
            weight: 400.0,
            style: FontStyle::Normal,
            stretch: 1.0,
            kerning: true,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            anchor: Anchor::Start,
            baseline: Baseline::Alphabetic,
            rtl: false,
            preserve: false,
        }
    }
}

impl<'a> Font<'a> {
    /// The properties of `node`, which `declared` declares, inheriting this.
    fn inherit(&self, declared: &Declared<'a>, node: Node<'_, '_>) -> Self {
        let mut font = self.clone();
        if let Some(family) = declared.get("font-family") {
            font.family = family;
        }
        if let Some(size) = declared
            .get("font-size")
            .and_then(|value| font_size(value, self.size))
        {
            font.size = size;
        }
        if let Some(weight) = declared
            .get("font-weight")
            .and_then(|value| font_weight(value, self.weight))
        {
            font.weight = weight;
        }
        match declared.get("font-style") {
            Some("normal") => font.style = FontStyle::Normal,
            Some("italic") => font.style = FontStyle::Italic,
            Some(value) if value.starts_with("oblique") => font.style = FontStyle::Oblique(None),
            _ => {}
        }
        if let Some(stretch) = declared.get("font-stretch").and_then(font_stretch) {
            font.stretch = stretch;
        }
        match declared.get("font-kerning") {
            Some("none") => font.kerning = false,
            Some("auto" | "normal") => font.kerning = true,
            _ => {}
        }
        let size = font.size;
        let spacing = |name: &str| {
            declared.get(name).and_then(|value| match value {
                "normal" => Some(0.0),
                value => length(value, size, size),
            })
        };
        if let Some(spacing) = spacing("letter-spacing") {
            font.letter_spacing = spacing;
        }
        if let Some(spacing) = spacing("word-spacing") {
            font.word_spacing = spacing;
        }
        match declared.get("text-anchor") {
            Some("start") => font.anchor = Anchor::Start,
            Some("middle") => font.anchor = Anchor::Middle,
            Some("end") => font.anchor = Anchor::End,
            _ => {}
        }
        font.baseline = match declared.get("dominant-baseline") {
            Some("auto" | "alphabetic") => Baseline::Alphabetic,
            Some("middle") => Baseline::Middle,
            Some("central") => Baseline::Central,
            Some("hanging") => Baseline::Hanging,
            Some("mathematical") => Baseline::Mathematical,
            Some("text-top" | "text-before-edge" | "before-edge") => Baseline::TextTop,
            Some("text-bottom" | "text-after-edge" | "after-edge" | "ideographic") => {
                Baseline::TextBottom
            }
            _ => font.baseline,
        };
        match declared.get("direction") {
            Some("ltr") => font.rtl = false,
            Some("rtl") => font.rtl = true,
            _ => {}
        }
        match node.attribute((XML_NS, "space")) {
            Some("preserve") => font.preserve = true,
            Some("default") => font.preserve = false,
            _ => {}
        }
        font
    }

    /// The family list parley resolves: after the families asked for, a browser's default
    /// (serif), then sans-serif where no serif font is mapped.
    fn families(&self) -> String {
        if self.family.is_empty() {
            "serif, sans-serif".to_owned()
        } else {
            format!("{}, serif, sans-serif", self.family)
        }
    }
}

/// The paints a paint server can fill or stroke text with.
const SERVED: [&str; 2] = ["fill", "stroke"];

/// What an element hands its children: the text properties, and its `SERVED` paints.
type Above<'a> = (Font<'a>, [Option<&'a str>; 2]);

/// What `node` hands its children, from its ancestors' down; kept per element.
fn inherited<'a>(
    node: Option<Node<'a, '_>>,
    sheet: &simplecss::StyleSheet<'a>,
    known: &mut HashMap<NodeId, Above<'a>>,
) -> Above<'a> {
    let Some(node) = node else {
        return Above::default();
    };
    if let Some(above) = known.get(&node.id()) {
        return above.clone();
    }
    let (font, paint) = inherited(node.parent_element(), sheet, known);
    let declared = Declared::of(node, sheet);
    let above = (
        font.inherit(&declared, node),
        [0, 1].map(|which| declared.get(SERVED[which]).or(paint[which])),
    );
    known.insert(node.id(), above.clone());
    above
}

fn font_size(value: &str, parent: f64) -> Option<f64> {
    let keyword = match value {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => MEDIUM,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "smaller" => parent / 1.2,
        "larger" => parent * 1.2,
        value => return length(value, parent, parent).filter(|size| *size >= 0.0),
    };
    Some(keyword)
}

/// CSS Fonts 4 weights, `bolder` and `lighter` from the parent's.
fn font_weight(value: &str, parent: f32) -> Option<f32> {
    Some(match value {
        "normal" => 400.0,
        "bold" => 700.0,
        "bolder" if parent < 350.0 => 400.0,
        "bolder" if parent < 550.0 => 700.0,
        "bolder" if parent < 900.0 => 900.0,
        "bolder" => parent,
        "lighter" if parent < 100.0 => parent,
        "lighter" if parent < 550.0 => 100.0,
        "lighter" if parent < 750.0 => 400.0,
        "lighter" => 700.0,
        value => value
            .parse::<f32>()
            .ok()
            .filter(|weight| (1.0..=1000.0).contains(weight))?,
    })
}

fn font_stretch(value: &str) -> Option<f32> {
    Some(match value {
        "ultra-condensed" => 0.5,
        "extra-condensed" => 0.625,
        "condensed" => 0.75,
        "semi-condensed" => 0.875,
        "normal" => 1.0,
        "semi-expanded" => 1.125,
        "expanded" => 1.25,
        "extra-expanded" => 1.5,
        "ultra-expanded" => 2.0,
        value => {
            value
                .strip_suffix('%')?
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|percent| *percent > 0.0)?
                / 100.0
        }
    })
}

/// A length in user units: `em` of `font_size`, percentages of `percent_of`.
fn length(value: &str, font_size: f64, percent_of: f64) -> Option<f64> {
    value
        .trim()
        .parse::<svgtypes::Length>()
        .ok()
        .map(|length| resolve(length, font_size, percent_of))
}

fn resolve(length: svgtypes::Length, font_size: f64, percent_of: f64) -> f64 {
    use svgtypes::LengthUnit;
    let number = length.number;
    match length.unit {
        LengthUnit::None | LengthUnit::Px => number,
        LengthUnit::Em => number * font_size,
        LengthUnit::Ex => number * font_size / 2.0,
        LengthUnit::In => number * 96.0,
        LengthUnit::Cm => number * 96.0 / 2.54,
        LengthUnit::Mm => number * 96.0 / 25.4,
        LengthUnit::Pt => number * 4.0 / 3.0,
        LengthUnit::Pc => number * 16.0,
        LengthUnit::Percent => number / 100.0 * percent_of,
    }
}

/// What the characters of a `<text>`, a `<tspan>` or a `<textPath>` look like.
struct Span<'a> {
    font: Font<'a>,
    /// The paint declared on it and the spans holding it, the innermost's last.
    paint: Vec<(&'a str, &'a str)>,
    /// The span holding it; none for the `<text>`'s own.
    parent: Option<usize>,
    /// Its own `baseline-shift`, up from its parent's baseline: px, and heights of its font
    /// (`sub` and `super` shift by half the font's ascent plus descent, as Blink does).
    shift: (f64, f64),
    /// `text-decoration` lines: 1 underline, 2 overline, 4 line-through.
    decoration: u8,
}

impl<'a> Span<'a> {
    fn new(
        font: Font<'a>,
        paint: Vec<(&'a str, &'a str)>,
        declared: &Declared<'a>,
        (parent, shift): (Option<usize>, (f64, f64)),
        decoration: u8,
    ) -> Self {
        let mut paint = paint;
        for name in PAINT {
            if let Some(value) = declared.get(name) {
                match paint.iter_mut().find(|(known, _)| known == name) {
                    Some(slot) => slot.1 = value,
                    None => paint.push((name, value)),
                }
            }
        }
        let decoration = declared.get("text-decoration").map_or(0, |value| {
            value.split_whitespace().fold(0, |lines, token| {
                lines
                    | match token {
                        "underline" => 1,
                        "overline" => 2,
                        "line-through" => 4,
                        _ => 0,
                    }
            })
        }) | decoration;
        Self {
            font,
            paint,
            parent,
            shift,
            decoration,
        }
    }

    /// The span of `node`, which `declared` declares, in this one (span `index`).
    fn child(&self, index: usize, declared: &Declared<'a>, node: Node<'_, '_>) -> Self {
        let font = self.font.inherit(declared, node);
        let shift = match declared.get("baseline-shift") {
            None | Some("baseline") => (0.0, 0.0),
            Some("sub") => (0.0, -0.5),
            Some("super") => (0.0, 0.5),
            Some(value) => (length(value, font.size, font.size).unwrap_or(0.0), 0.0),
        };
        Self::new(
            font,
            self.paint.clone(),
            declared,
            (Some(index), shift),
            self.decoration,
        )
    }
}

#[derive(Clone)]
struct Char {
    c: char,
    span: usize,
    path: Option<usize>,
    x: Option<f64>,
    y: Option<f64>,
    dx: f64,
    dy: f64,
    rotate: f64,
}

/// A `<textPath>`'s path, flattened: each line and the length along the path where it starts.
struct TextPath {
    lines: Vec<(Point, Point, f64)>,
    length: f64,
    start: f64,
}

impl TextPath {
    /// The point `distance` along the path and the path's angle there.
    fn at(&self, distance: f64) -> Option<(Point, f64)> {
        if !(0.0..=self.length).contains(&distance) {
            return None;
        }
        let index = self
            .lines
            .partition_point(|(.., start)| *start <= distance)
            .checked_sub(1)?;
        let (from, to, start) = self.lines[index];
        let along = to - from;
        let t = (distance - start) / along.hypot();
        Some((from.lerp(to, t.clamp(0.0, 1.0)), along.atan2()))
    }
}

/// `textLength` over a chunk's characters (`Text::text_lengths`): each one's shift along the
/// line, the x it is stretched about and by how much, and what the chunk grew by.
struct TextLengths {
    shift: Vec<f64>,
    stretch: Vec<(f64, f64)>,
    total: f64,
}

impl TextLengths {
    /// Where `x` of character `index` goes.
    fn x(&self, index: usize, x: f64) -> f64 {
        let (origin, scale) = self.stretch[index];
        origin + (x - origin) * scale + self.shift[index]
    }
}

/// A `<text>` element read: its characters with their spans and positions.
struct Text<'a, 'i> {
    node: Node<'a, 'i>,
    declared: Declared<'a>,
    document: &'a roxmltree::Document<'i>,
    sheet: &'a simplecss::StyleSheet<'a>,
    chars: Vec<Char>,
    spans: Vec<Span<'a>>,
    paths: Vec<TextPath>,
    /// Each element and the characters it holds, in document order: positions are read from
    /// them in turn, an inner one's over its parent's.
    elements: Vec<(Node<'a, 'i>, usize, Range<usize>)>,
    /// `textLength` of elements, innermost first: their characters, the length, and whether
    /// `lengthAdjust` stretches the glyphs too.
    lengths: Vec<(Range<usize>, f64, bool)>,
    /// Each span's baseline above the text's, in px (`Text::rise`).
    rises: Vec<f64>,
    /// The `SERVED` paints the `<text>` inherits.
    above: [Option<&'a str>; 2],
    /// Whether the last character kept is a space: a space after it collapses.
    after_space: bool,
}

impl<'a, 'i> Text<'a, 'i> {
    fn new(
        node: Node<'a, 'i>,
        (font, above): Above<'a>,
        sheet: &'a simplecss::StyleSheet<'a>,
        document: &'a roxmltree::Document<'i>,
    ) -> Self {
        let declared = Declared::of(node, sheet);
        let root = Span::new(
            font.inherit(&declared, node),
            Vec::new(),
            &declared,
            (None, (0.0, 0.0)),
            0,
        );
        let mut text = Self {
            node,
            declared,
            document,
            sheet,
            chars: Vec::new(),
            spans: vec![root],
            paths: Vec::new(),
            elements: vec![(node, 0, 0..0)],
            lengths: Vec::new(),
            rises: Vec::new(),
            above,
            after_space: true,
        };
        if text.declared.get("display") != Some("none") {
            text.walk(node, 0, None);
        }
        // A trailing space goes, as a leading one did.
        if text
            .chars
            .last()
            .is_some_and(|last| last.c == ' ' && !text.spans[last.span].font.preserve)
        {
            text.chars.pop();
        }
        text.elements[0].2.end = text.chars.len();
        text
    }

    /// The characters under `node`, spaces collapsed as a browser collapses them unless
    /// `xml:space` preserves them, and the spans they are in.
    fn walk(&mut self, node: Node<'a, 'i>, span: usize, path: Option<usize>) {
        for child in node.children() {
            if child.is_text() {
                let preserve = self.spans[span].font.preserve;
                for c in child.text().unwrap_or_default().chars() {
                    let c = if matches!(c, '\r' | '\n' | '\t') {
                        ' '
                    } else {
                        c
                    };
                    if c == ' ' && self.after_space && !preserve {
                        continue;
                    }
                    self.after_space = c == ' ';
                    self.chars.push(Char {
                        c,
                        span,
                        path,
                        x: None,
                        y: None,
                        dx: 0.0,
                        dy: 0.0,
                        rotate: 0.0,
                    });
                }
                continue;
            }
            let name = child.tag_name().name();
            // A `<textPath>` lies directly in its `<text>`; an `<a>` is a span.
            let along = name == "textPath" && node == self.node;
            if child.tag_name().namespace() != Some(SVG_NS)
                || !(along || matches!(name, "tspan" | "a"))
            {
                continue;
            }
            let declared = Declared::of(child, self.sheet);
            if declared.get("display") == Some("none") {
                continue;
            }
            let child_path = if along {
                match self.text_path(child, self.spans[span].font.size) {
                    Some(index) => Some(index),
                    None => continue,
                }
            } else {
                path
            };
            let child_span = self.spans.len();
            self.spans
                .push(self.spans[span].child(span, &declared, child));
            let element = self.elements.len();
            self.elements
                .push((child, child_span, self.chars.len()..self.chars.len()));
            self.walk(child, child_span, child_path);
            self.elements[element].2.end = self.chars.len();
        }
    }

    /// The path a `<textPath>` lays its text along: a `<path>` by `href`, in its own
    /// transform.
    fn text_path(&mut self, node: Node<'_, '_>, font_size: f64) -> Option<usize> {
        let href = node
            .attribute("href")
            .or_else(|| node.attribute((XLINK_NS, "href")))?;
        let id = svgtypes::IRI::from_str(href).ok()?.0;
        let target = self
            .document
            .descendants()
            .find(|candidate| candidate.attribute("id") == Some(id))?;
        if !is(&target, "path") {
            return None;
        }
        let mut path = BezPath::from_svg(target.attribute("d")?).ok()?;
        if let Some(transform) = target
            .attribute("transform")
            .and_then(|value| value.parse::<svgtypes::Transform>().ok())
        {
            let svgtypes::Transform { a, b, c, d, e, f } = transform;
            path.apply_affine(Affine::new([a, b, c, d, e, f]));
        }
        let (mut lines, mut total) = (Vec::new(), 0.0);
        let (mut first, mut last) = (None, None);
        let mut line_to = |to: Point, last: &mut Option<Point>| {
            if let Some(from) = *last {
                let step = from.distance(to);
                if step > 0.0 {
                    lines.push((from, to, total));
                    total += step;
                }
            }
            *last = Some(to);
        };
        vello::kurbo::flatten(&path, 0.05, |element| match element {
            PathEl::MoveTo(to) => {
                first = Some(to);
                last = Some(to);
            }
            PathEl::LineTo(to) => line_to(to, &mut last),
            PathEl::ClosePath => {
                if let Some(to) = first {
                    line_to(to, &mut last);
                }
            }
            PathEl::QuadTo(..) | PathEl::CurveTo(..) => {}
        });
        let start = node
            .attribute("startOffset")
            .and_then(|value| length(value, font_size, total))
            .unwrap_or(0.0);
        self.paths.push(TextPath {
            lines,
            length: total,
            start,
        });
        Some(self.paths.len() - 1)
    }

    /// Each character's `x`, `y`, `dx`, `dy` and `rotate` from the lists of the elements
    /// holding it: a list's first value is its element's first character's.
    fn positions(&mut self, (width, height): (f64, f64)) {
        let count = self.chars.len();
        for (node, span, range) in &self.elements {
            let chars = &mut self.chars[range.start.min(count)..range.end.min(count)];
            let size = self.spans[*span].font.size;
            if !is(node, "textPath") {
                for (name, percent_of) in
                    [("x", width), ("y", height), ("dx", width), ("dy", height)]
                {
                    let Some(list) = node.attribute(name) else {
                        continue;
                    };
                    let values = svgtypes::LengthListParser::from(list)
                        .filter_map(Result::ok)
                        .map(|length| resolve(length, size, percent_of));
                    for (char, value) in chars.iter_mut().zip(values) {
                        match name {
                            "x" => char.x = Some(value),
                            "y" => char.y = Some(value),
                            "dx" => char.dx = value,
                            _ => char.dy = value,
                        }
                    }
                }
            }
            if let Some(list) = node.attribute("rotate") {
                let angles: Vec<f64> = svgtypes::NumberListParser::from(list)
                    .filter_map(Result::ok)
                    .collect();
                if let Some(&last) = angles.last() {
                    for (index, char) in chars.iter_mut().enumerate() {
                        char.rotate = angles.get(index).copied().unwrap_or(last);
                    }
                }
            }
        }
        // Along a path, a character's place is its distance on it.
        for char in self.chars.iter_mut().filter(|char| char.path.is_some()) {
            (char.x, char.y) = (None, None);
        }
        for (node, span, range) in self.elements.iter().rev() {
            let size = self.spans[*span].font.size;
            if let Some(length) = node
                .attribute("textLength")
                .and_then(|value| length(value, size, width))
                .filter(|length| *length >= 0.0)
                && range.start < range.end.min(count)
            {
                let glyphs = node.attribute("lengthAdjust") == Some("spacingAndGlyphs");
                self.lengths
                    .push((range.start..range.end.min(count), length, glyphs));
            }
        }
    }

    /// What `textLength` does to the characters `chunk_start..` of a chunk: the shift each
    /// character takes, and the x it is stretched about and by how much. `bounds` are where
    /// each character starts and ends along the line, `order` those starting a cluster, left to
    /// right. An element spans from its first character's start to its last one's end in the
    /// chunk's direction (right-to-left text is worked as its mirror image), and is spaced or
    /// stretched in that order, as Chrome does: the characters after a spaced element move
    /// one step more than its last one (SVG 2 leaves them where its last one ended), and an
    /// element with one step is not spaced. Innermost first, each element measured as those
    /// inside it left it; one with a `textLength` inside another takes a single step there,
    /// after its first character, as SVG 2's "resolved descendant node" does.
    fn text_lengths(
        &self,
        chunk_start: usize,
        bounds: &[(f64, f64)],
        order: &[usize],
        rtl: bool,
    ) -> TextLengths {
        let count = bounds.len();
        let line = |index: usize| {
            let (start, end) = bounds[index];
            if rtl { (-end, -start) } else { (start, end) }
        };
        let order: Vec<usize> = if rtl {
            order.iter().rev().copied().collect()
        } else {
            order.to_vec()
        };
        let at = |index: usize, stretch: &[(f64, f64)], shift: &[f64]| {
            let (start, end) = line(index);
            let (origin, scale) = stretch[index];
            (
                origin + (start - origin) * scale + shift[index],
                origin + (end - origin) * scale + shift[index],
            )
        };
        let extent = |stretch: &[(f64, f64)], shift: &[f64]| {
            let (first, last) = order.iter().fold(
                (f64::INFINITY, f64::NEG_INFINITY),
                |(first, last), &index| {
                    let (start, end) = at(index, stretch, shift);
                    (first.min(start), last.max(end))
                },
            );
            last - first
        };
        let mut shift = vec![0.0; count];
        let mut stretch = vec![(0.0, 1.0); count];
        let natural = extent(&stretch, &shift);
        for (element, (range, length, glyphs)) in self.lengths.iter().enumerate() {
            let inside = |index: usize| range.contains(&(chunk_start + index));
            let (Some(begin), Some(end)) = (
                order.iter().position(|&index| inside(index)),
                order.iter().rposition(|&index| inside(index)),
            ) else {
                continue;
            };
            let members = || {
                order[begin..=end]
                    .iter()
                    .copied()
                    .filter(|&index| inside(index))
            };
            let (first, last) = members().fold(
                (f64::INFINITY, f64::NEG_INFINITY),
                |(first, last), index| {
                    let (start, end) = at(index, &stretch, &shift);
                    (first.min(start), last.max(end))
                },
            );
            let extent = last - first;
            let delta = length - extent;
            if *glyphs && extent > 0.0 {
                // Where the element's characters are now goes to `first + (x - first) * scale`.
                let scale = length / extent;
                for (position, &index) in order.iter().enumerate().skip(begin) {
                    if inside(index) {
                        let (origin, inner) = stretch[index];
                        stretch[index] = (origin, inner * scale);
                        shift[index] = (origin - first) * (scale - 1.0) + shift[index] * scale;
                    } else if position < end {
                        let start = at(index, &stretch, &shift).0;
                        shift[index] += (start - first) * (scale - 1.0);
                    } else {
                        shift[index] += delta;
                    }
                }
            } else {
                // A step follows each of the element's own characters, and the first
                // character of each element inside it with a `textLength` of its own.
                let inner = &self.lengths[..element];
                let mut spaced = Vec::new();
                let steps: Vec<bool> = order[begin..]
                    .iter()
                    .map(|&index| {
                        if !inside(index) {
                            return false;
                        }
                        let char = chunk_start + index;
                        let within = inner.iter().rposition(|(inner, ..)| {
                            inner.contains(&char)
                                && range.start <= inner.start
                                && inner.end <= range.end
                        });
                        within.is_none_or(|within| {
                            let first = !spaced.contains(&within);
                            if first {
                                spaced.push(within);
                            }
                            first
                        })
                    })
                    .collect();
                let points = steps.iter().filter(|step| **step).count();
                if points < 2 {
                    continue;
                }
                let step = delta / (points - 1) as f64;
                let mut moved = 0.0;
                for (&index, takes) in order[begin..].iter().zip(steps) {
                    shift[index] += moved;
                    if takes {
                        moved += step;
                    }
                }
            }
        }
        let total = if order.is_empty() {
            0.0
        } else {
            extent(&stretch, &shift) - natural
        };
        if rtl {
            // Back from the mirror image, grown to the right as left-to-right text is.
            for (slot, shift) in stretch.iter_mut().zip(&mut shift) {
                slot.0 = -slot.0;
                *shift = total - *shift;
            }
        }
        TextLengths {
            shift,
            stretch,
            total,
        }
    }

    /// The glyphs of each span, in the text's user space, and when a paint server spans the
    /// bounding box, the box of their cells (advance by ascent plus descent): a browser's
    /// bounding box of the text. A chunk (the characters from one with an `x` or `y` to the
    /// next, and those along one path) is shaped as one line.
    fn lay_out(&mut self, shaper: &mut Shaper<'_>) -> (Vec<BezPath>, Option<Rect>) {
        self.rises = self.rises(shaper);
        let cells = self
            .spans
            .iter()
            .any(|span| (0..SERVED.len()).any(|which| self.box_paint(span, which).is_some()));
        let mut paths = vec![BezPath::new(); self.spans.len()];
        let mut bounds = None;
        let mut at = (0.0, 0.0);
        let mut start = 0;
        while start < self.chars.len() {
            let first = &self.chars[start];
            let end = (start + 1..self.chars.len())
                .find(|&index| {
                    let char = &self.chars[index];
                    char.path != first.path || char.x.is_some() || char.y.is_some()
                })
                .unwrap_or(self.chars.len());
            at = (first.x.unwrap_or(at.0), first.y.unwrap_or(at.1));
            at = self.chunk(
                start,
                &self.chars[start..end],
                at,
                shaper,
                &mut paths,
                cells.then_some(&mut bounds),
            );
            start = end;
        }
        (paths, bounds)
    }

    /// Each span's `baseline-shift` added to those of the spans holding it, up, in px: `sub`
    /// and `super` in the font of the span setting them, whatever the size of those inside.
    fn rises(&self, shaper: &mut Shaper<'_>) -> Vec<f64> {
        let mut rises: Vec<f64> = Vec::with_capacity(self.spans.len());
        for (index, span) in self.spans.iter().enumerate() {
            let (px, heights) = span.shift;
            let mut rise = span.parent.map_or(0.0, |parent| rises[parent]) + px;
            if heights != 0.0 {
                rise += heights * self.font_height(shaper, index);
            }
            rises.push(rise);
        }
        rises
    }

    /// The ascent plus descent of span `span`'s first font, each rounded as Blink rounds them.
    fn font_height(&self, shaper: &mut Shaper<'_>, span: usize) -> f64 {
        let space = Char {
            c: ' ',
            span,
            path: None,
            x: None,
            y: None,
            dx: 0.0,
            dy: 0.0,
            rotate: 0.0,
        };
        let layout = self.shape(shaper, " ", &[0], &[space], false);
        let run = layout.lines().next().and_then(|line| line.runs().next());
        run.map_or(0.0, |run| {
            let metrics = run.font_metrics();
            f64::from(metrics.ascent.round() + metrics.descent.round())
        })
    }

    /// Lays out one chunk from `(x, y)`, adds its glyphs to `paths` and its cells to `cells`:
    /// where the text goes on.
    fn chunk(
        &self,
        chunk_start: usize,
        chunk: &[Char],
        (x, y): (f64, f64),
        shaper: &mut Shaper<'_>,
        paths: &mut [BezPath],
        mut cells: Option<&mut Option<Rect>>,
    ) -> (f64, f64) {
        let text: String = chunk.iter().map(|char| char.c).collect();
        let starts: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
        let rtl = self.spans[0].font.rtl;
        let layout = self.shape(shaper, &text, &starts, chunk, rtl);
        let Some(line) = layout.lines().next() else {
            return (x, y);
        };
        let mut offsets = Vec::with_capacity(chunk.len());
        let (mut dx, mut dy) = (0.0, 0.0);
        for char in chunk {
            dx += char.dx;
            dy += char.dy;
            offsets.push((dx, dy));
        }
        let advance = f64::from(line.metrics().advance);
        let index_of = |cluster: &parley::layout::Cluster<'_, _>| {
            starts
                .partition_point(|&at| at <= cluster.text_range().start)
                .saturating_sub(1)
        };
        // Each character's start and end along the line, and those starting a cluster left to
        // right, for `textLength`.
        let lengths = (!self.lengths.is_empty()).then(|| {
            let mut bounds = vec![(f64::INFINITY, f64::NEG_INFINITY); chunk.len()];
            let mut order = Vec::with_capacity(chunk.len());
            let mut pen = f64::from(line.metrics().offset);
            for run in line.runs() {
                for cluster in run.visual_clusters() {
                    let index = index_of(&cluster);
                    let start = pen + offsets[index].0;
                    pen += f64::from(cluster.advance());
                    let bound = &mut bounds[index];
                    if bound.0 > bound.1 {
                        order.push(index);
                    }
                    *bound = (bound.0.min(start), bound.1.max(pen + offsets[index].0));
                }
            }
            self.text_lengths(chunk_start, &bounds, &order, rtl)
        });
        let grown = lengths.as_ref().map_or(0.0, |lengths| lengths.total);
        // From the first character's start (its `dx` on) to the last one's end.
        let extent = advance + dx - chunk[0].dx + grown;
        let anchor = match (self.spans[chunk[0].span].font.anchor, rtl) {
            (Anchor::Middle, _) => -extent / 2.0,
            (Anchor::Start, false) | (Anchor::End, true) => 0.0,
            _ => -extent,
        };
        let path = chunk[0].path.map(|index| &self.paths[index]);
        let origin = match path {
            Some(path) => (path.start + anchor, 0.0),
            None => (x + anchor, y),
        };
        let mut pen = f64::from(line.metrics().offset);
        for run in line.runs() {
            let metrics = run.font_metrics();
            let slant =
                crate::text::synthetic_glyph_transform(Affine::IDENTITY, run.synthesis(), 0.0);
            let mut glyphs = GlyphOutlines::new(&run, shaper.outlines, false);
            for cluster in run.visual_clusters() {
                let index = index_of(&cluster);
                let char = &chunk[index];
                let span = &self.spans[char.span];
                let (dx, dy) = offsets[index];
                let rise =
                    baseline_offset(span.font.baseline, metrics) - self.rises[char.span] + dy;
                // `textLength` moves the character and may stretch its glyphs.
                let moved = |x: f64| lengths.as_ref().map_or(x, |lengths| lengths.x(index, x));
                let scale = lengths
                    .as_ref()
                    .map_or(1.0, |lengths| lengths.stretch[index].1);
                let stretch = Affine::scale_non_uniform(scale, 1.0);
                let left = pen;
                for glyph in cluster.glyphs() {
                    let advance = f64::from(glyph.advance);
                    let local = (
                        moved(pen + f64::from(glyph.x) + dx),
                        f64::from(glyph.y) + rise,
                    );
                    if let (Some(glyphs), Some(place)) = (
                        glyphs.as_mut(),
                        place(origin, local, advance * scale, char.rotate, path),
                    ) {
                        glyphs.append(glyph.id, place * stretch * slant, &mut paths[char.span]);
                    }
                    pen += advance;
                }
                if span.decoration == 0 && cells.is_none() {
                    continue;
                }
                let width = (pen - left) * scale;
                let Some(place) = place(origin, (moved(left + dx), rise), width, char.rotate, path)
                else {
                    continue;
                };
                if let Some(cells) = cells.as_deref_mut() {
                    let (ascent, descent) = (metrics.ascent.round(), metrics.descent.round());
                    let cell = Rect::new(0.0, -f64::from(ascent), width, f64::from(descent));
                    let cell = place.transform_rect_bbox(cell);
                    *cells = Some(cells.map_or(cell, |cells| cells.union(cell)));
                }
                if span.decoration != 0 && pen > left {
                    for (line, top, thickness) in [
                        (1, -metrics.underline_offset, metrics.underline_size),
                        (2, -metrics.ascent, metrics.underline_size),
                        (4, -metrics.strikethrough_offset, metrics.strikethrough_size),
                    ] {
                        if span.decoration & line != 0 {
                            let (top, bottom) = (f64::from(top), f64::from(top + thickness));
                            let bar = Rect::new(0.0, top, width, bottom);
                            paths[char.span]
                                .extend(bar.path_elements(0.1).map(|element| place * element));
                        }
                    }
                }
            }
        }
        match path {
            Some(_) => (x, y + dy),
            None => (origin.0 + advance + dx + grown, y + dy),
        }
    }

    fn shape(
        &self,
        shaper: &mut Shaper<'_>,
        text: &str,
        starts: &[usize],
        chunk: &[Char],
        rtl: bool,
    ) -> Layout<TextBrush> {
        let mut builder = shaper.layouts.ranged_builder(shaper.fonts, text, 1.0, true);
        builder.set_base_direction(if rtl {
            parley::BaseDirection::Rtl
        } else {
            parley::BaseDirection::Ltr
        });
        let mut from = 0;
        while from < chunk.len() {
            let span = chunk[from].span;
            let to = (from..chunk.len())
                .find(|&index| chunk[index].span != span)
                .unwrap_or(chunk.len());
            let range = starts[from]..starts.get(to).copied().unwrap_or(text.len());
            let font = &self.spans[span].font;
            let size = font.size as f32;
            builder.push(
                StyleProperty::FontFamily(FontFamily::Source(Cow::Owned(font.families()))),
                range.clone(),
            );
            builder.push(StyleProperty::FontSize(size), range.clone());
            // `font-optical-sizing: auto`, as browsers draw text.
            builder.push(crate::text::optical_size(size), range.clone());
            builder.push(
                StyleProperty::FontWeight(FontWeight::new(font.weight)),
                range.clone(),
            );
            builder.push(StyleProperty::FontStyle(font.style), range.clone());
            if font.stretch != 1.0 {
                builder.push(
                    StyleProperty::FontWidth(FontWidth::from_ratio(font.stretch)),
                    range.clone(),
                );
            }
            if font.letter_spacing != 0.0 {
                builder.push(
                    StyleProperty::LetterSpacing(font.letter_spacing as f32),
                    range.clone(),
                );
            }
            if font.word_spacing != 0.0 {
                builder.push(
                    StyleProperty::WordSpacing(font.word_spacing as f32),
                    range.clone(),
                );
            }
            if !font.kerning {
                builder.push(
                    StyleProperty::FontFeatures(parley::FontFeatures::Source(Cow::Borrowed(
                        "\"kern\" 0",
                    ))),
                    range,
                );
            }
            from = to;
        }
        let mut layout = builder.build(text);
        layout.break_all_lines(None);
        layout
    }

    /// The group that takes the element's place: its glyphs as one path per span, and with
    /// `cells`, the text's box, servers of their own for those painted over a bounding box.
    fn group(&self, paths: &[BezPath], cells: Option<Rect>) -> String {
        let mut out = String::new();
        if self.declared.get("display") == Some("none") {
            return out;
        }
        // A clip path takes shapes, not groups.
        let clip = self
            .node
            .ancestors()
            .skip(1)
            .any(|above| is(&above, "clipPath"));
        let id = self.node.attribute("id");
        // A transform from CSS (a rule, `style`) wins over the attribute, as for any element.
        let mut css_transform = String::new();
        for name in TRANSFORM {
            if let Some(value) = self.declared.get(name)
                && self.node.attribute(*name) != Some(value)
            {
                let _ = write!(css_transform, "{name}:{value};");
            }
        }
        let own = |out: &mut String| {
            for name in TRANSFORM.iter().chain(CONDITIONS) {
                attribute(out, name, self.node.attribute(*name));
            }
        };
        if !clip {
            out.push_str("<g");
            attribute(&mut out, "id", id);
            own(&mut out);
            // Inline, so no style rule for groups reaches it.
            let mut style = css_transform.clone();
            for (name, initial) in GROUP {
                let _ = write!(
                    style,
                    "{name}:{};",
                    self.declared.get(name).unwrap_or(initial)
                );
            }
            for name in PAINT.iter().filter(|name| **name != "paint-order") {
                let _ = write!(style, "{name}:inherit;");
            }
            attribute(&mut out, "style", Some(&style));
            out.push('>');
        }
        // Spans painted alike are one path.
        let mut painted: Vec<(String, String, Rect, &Span<'a>)> = Vec::new();
        for (span, path) in self.spans.iter().zip(paths) {
            if path.elements().is_empty() {
                continue;
            }
            // Inline, so no style rule for paths reaches it: the paint the spans set, and
            // what the group around it has for the rest. Glyphs overlap themselves (a faux
            // bold draws each twice), so they fill whole whatever the text's fill rule, and
            // carry no markers.
            let mut style = String::from("font-size:");
            number(&mut style, span.font.size);
            style.push_str(
                "px;display:inline;fill-rule:nonzero;clip-rule:nonzero;\
                 marker-start:none;marker-mid:none;marker-end:none;",
            );
            if clip {
                style.push_str(&css_transform);
            }
            for (name, initial) in GROUP {
                let _ = write!(style, "{name}:{initial};");
            }
            for name in PAINT
                .iter()
                .filter(|name| !matches!(**name, "fill-rule" | "clip-rule"))
            {
                match span.paint.iter().find(|(known, _)| known == name) {
                    Some((_, value)) => {
                        let _ = write!(style, "{name}:{value};");
                    }
                    None if *name != "paint-order" => {
                        let _ = write!(style, "{name}:inherit;");
                    }
                    None => {}
                }
            }
            let mut data = String::new();
            path_data(&mut data, path);
            let bounds = match cells {
                Some(_) => path.bounding_box(),
                None => Rect::ZERO,
            };
            match painted.iter_mut().find(|(known, ..)| *known == style) {
                Some((_, joined, joined_bounds, _)) => {
                    joined.push(' ');
                    joined.push_str(&data);
                    *joined_bounds = joined_bounds.union(bounds);
                }
                None => painted.push((style, data, bounds, span)),
            }
        }
        // A gradient or pattern over the bounding box spans the whole text's, as in a
        // browser, not each path's: one of its own takes it over the text's box.
        if let Some(cells) = cells.filter(|cells| !clip && cells.area() > 0.0) {
            for (index, (style, _, bounds, span)) in painted.iter_mut().enumerate() {
                if bounds.area() <= 0.0 {
                    continue;
                }
                for (which, name) in SERVED.into_iter().enumerate() {
                    let Some(paint) = self.box_paint(span, which) else {
                        continue;
                    };
                    let own = format!("tarve-text-{}-{index}-{name}", self.node.id().get());
                    self.server(&mut out, &paint, &own, cells, *bounds);
                    *style = style.replacen(
                        &format!(";{name}:{};", paint.declared.unwrap_or("inherit")),
                        &format!(";{name}:url(#{own}){};", paint.fallback),
                        1,
                    );
                }
            }
        }
        for (index, (style, data, ..)) in painted.iter().enumerate() {
            out.push_str("<path");
            if clip {
                attribute(&mut out, "id", id.filter(|_| index == 0));
                own(&mut out);
            }
            attribute(&mut out, "d", Some(data));
            attribute(&mut out, "style", Some(style));
            out.push_str("/>");
        }
        if !clip {
            out.push_str("</g>");
        }
        out
    }

    /// The gradient or pattern span `span`'s fill (`which` 0) or stroke (1) links, its own or
    /// inherited, when it spans the bounding box.
    fn box_paint(&self, span: &Span<'a>, which: usize) -> Option<BoxPaint<'a, 'i>> {
        let declared = span
            .paint
            .iter()
            .find(|(known, _)| *known == SERVED[which])
            .map(|(_, value)| *value);
        let value = declared.or(self.above[which])?;
        let Ok(svgtypes::Paint::FuncIRI(link, _)) = svgtypes::Paint::from_str(value) else {
            return None;
        };
        let fallback = &value[value.find(')')? + 1..];
        let find = |id: &str| {
            self.document
                .descendants()
                .find(|node| node.attribute("id") == Some(id))
        };
        // Patterns take attributes from patterns, gradients from gradients.
        let kind = |node: &Node<'_, '_>| {
            if is(node, "pattern") {
                Some(true)
            } else if is(node, "linearGradient") || is(node, "radialGradient") {
                Some(false)
            } else {
                None
            }
        };
        let target = find(link)?;
        let pattern = kind(&target)?;
        let mut chain = vec![target];
        loop {
            let node = chain[chain.len() - 1];
            let next = node
                .attribute("href")
                .or_else(|| node.attribute((XLINK_NS, "href")))
                .and_then(|href| svgtypes::IRI::from_str(href).ok())
                .and_then(|iri| find(iri.0))
                .filter(|next| kind(next) == Some(pattern) && !chain.contains(next));
            match next {
                Some(next) => chain.push(next),
                None => break,
            }
        }
        let paint = BoxPaint {
            declared,
            link,
            fallback,
            chain,
        };
        let boxed = if pattern {
            paint.get("patternUnits") != Some("userSpaceOnUse")
                || paint.get("patternContentUnits") == Some("objectBoundingBox")
                    && paint.get("viewBox").is_none()
        } else {
            paint.get("gradientUnits") != Some("userSpaceOnUse")
        };
        boxed.then_some(paint)
    }

    /// Writes the server `id` that paints a path whose box is `bounds` as `paint` paints the
    /// text's box `cells`.
    fn server(
        &self,
        out: &mut String,
        paint: &BoxPaint<'a, 'i>,
        id: &str,
        cells: Rect,
        bounds: Rect,
    ) {
        let tag = paint.chain[0].tag_name().name();
        let _ = write!(out, "<{tag}");
        attribute(out, "id", Some(id));
        attribute(out, "href", Some(&format!("#{}", paint.link)));
        if tag == "pattern" {
            // The tile in user space, and its content scaled by the text's box.
            let size = |name: &str, of: f64| {
                paint
                    .get(name)
                    .and_then(|value| length(value, MEDIUM, of))
                    .unwrap_or(0.0)
            };
            let (width, height) = if paint.get("patternUnits") == Some("userSpaceOnUse") {
                let (width, height) = viewport(self.document.root_element());
                (size("width", width), size("height", height))
            } else {
                let (width, height) = (
                    size("width", 1.0) * cells.width(),
                    size("height", 1.0) * cells.height(),
                );
                attribute(out, "patternUnits", Some("userSpaceOnUse"));
                for (name, value) in [
                    ("x", cells.x0 + size("x", 1.0) * cells.width()),
                    ("y", cells.y0 + size("y", 1.0) * cells.height()),
                    ("width", width),
                    ("height", height),
                ] {
                    let mut text = String::new();
                    number(&mut text, value);
                    attribute(out, name, Some(&text));
                }
                (width, height)
            };
            if paint.get("patternContentUnits") == Some("objectBoundingBox")
                && paint.get("viewBox").is_none()
            {
                let view_box = format!("0 0 {} {}", width / cells.width(), height / cells.height());
                attribute(out, "viewBox", Some(&view_box));
                attribute(out, "preserveAspectRatio", Some("none"));
            }
            // usvg reads the transform from the server itself, not through `href`.
            attribute(out, "patternTransform", paint.get("patternTransform"));
        } else {
            let mut transform = String::from("matrix(");
            for value in [
                cells.width() / bounds.width(),
                0.0,
                0.0,
                cells.height() / bounds.height(),
                (cells.x0 - bounds.x0) / bounds.width(),
                (cells.y0 - bounds.y0) / bounds.height(),
            ] {
                let _ = write!(transform, "{value} ");
            }
            transform.push(')');
            if let Some(given) = paint.get("gradientTransform") {
                transform.push(' ');
                transform.push_str(given);
            }
            attribute(out, "gradientTransform", Some(&transform));
        }
        out.push_str("/>");
    }
}

/// A gradient or pattern that a span's fill or stroke links (`Text::box_paint`), spanning the
/// bounding box.
struct BoxPaint<'a, 'i> {
    /// The paint as the span declares it; none when the `<text>` inherits it.
    declared: Option<&'a str>,
    /// The id it links, and what follows the link (a fallback).
    link: &'a str,
    fallback: &'a str,
    /// The server, then those it takes attributes from by `href`, as usvg reads them.
    chain: Vec<Node<'a, 'i>>,
}

impl<'a> BoxPaint<'a, '_> {
    /// The server's attribute `name`, its own or one it takes by `href`.
    fn get(&self, name: &str) -> Option<&'a str> {
        self.chain.iter().find_map(|node| node.attribute(name))
    }
}

/// How far below the alphabetic baseline the line `baseline` names is set (y down), in a font
/// with `metrics`.
fn baseline_offset(baseline: Baseline, metrics: &parley::FontMetrics) -> f64 {
    let (ascent, descent) = (f64::from(metrics.ascent), f64::from(metrics.descent));
    match baseline {
        Baseline::Alphabetic => 0.0,
        Baseline::Middle => f64::from(metrics.x_height.unwrap_or(metrics.ascent / 2.0)) / 2.0,
        Baseline::Central => (ascent - descent) / 2.0,
        Baseline::Hanging => ascent * 0.8,
        Baseline::Mathematical => ascent / 2.0,
        Baseline::TextTop => ascent,
        Baseline::TextBottom => -descent,
    }
}

/// Where a glyph is set: `local` is its origin from the chunk's (x along it, y down from
/// its baseline), turned by `rotate` degrees; along a path, its middle sits on it.
fn place(
    origin: (f64, f64),
    (x, y): (f64, f64),
    advance: f64,
    rotate: f64,
    path: Option<&TextPath>,
) -> Option<Affine> {
    let turn = Affine::rotate(rotate.to_radians());
    match path {
        None => Some(Affine::translate((origin.0 + x, origin.1 + y)) * turn),
        Some(path) => {
            let (point, angle) = path.at(origin.0 + x + advance / 2.0)?;
            Some(
                Affine::translate(point.to_vec2())
                    * Affine::rotate(angle)
                    * Affine::translate((-advance / 2.0, y))
                    * turn,
            )
        }
    }
}

fn attribute(out: &mut String, name: &str, value: Option<&str>) {
    let Some(value) = value else {
        return;
    };
    let _ = write!(out, " {name}=\"");
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
    out.push('"');
}

fn path_data(out: &mut String, path: &BezPath) {
    fn points(out: &mut String, command: char, points: &[Point]) {
        out.push(command);
        for point in points {
            number(out, point.x);
            out.push(' ');
            number(out, point.y);
            out.push(' ');
        }
    }
    for element in path.elements() {
        match *element {
            PathEl::MoveTo(p) => points(out, 'M', &[p]),
            PathEl::LineTo(p) => points(out, 'L', &[p]),
            PathEl::QuadTo(a, b) => points(out, 'Q', &[a, b]),
            PathEl::CurveTo(a, b, c) => points(out, 'C', &[a, b, c]),
            PathEl::ClosePath => out.push('Z'),
        }
    }
}

/// `value` to a thousandth of a user unit.
fn number(out: &mut String, value: f64) {
    let rounded = (value * 1000.0).round() / 1000.0;
    let _ = write!(out, "{}", rounded + 0.0);
}

use super::*;
use serde_json::json;
use std::sync::Arc;
use vello::kurbo::Point;

/// The family of `single_face_font`.
const ONE_FACE: &str = "Tarve Testface";
/// `single_face_font` with a colour table, as an emoji font has.
const COLOR_FACE: &str = "Tarve Colorful";

/// Inter (shipped for the headless build) cut down to one static upright regular face named
/// `family`: without its variation tables bold and italic have to be synthesized. `extra`
/// adds tables, or replaces Inter's of the same tag.
pub(crate) fn single_face_font(family: &str, extra: &[([u8; 4], &[u8])]) -> Vec<u8> {
    const SOURCE: &[u8] = include_bytes!("../../../packages/headless/fonts/InterVariable.ttf");
    let read16 = |at: usize| usize::from(u16::from_be_bytes([SOURCE[at], SOURCE[at + 1]]));
    let read32 = |at: usize| u32::from_be_bytes(SOURCE[at..at + 4].try_into().unwrap()) as usize;
    let mut tables: Vec<([u8; 4], Vec<u8>)> = (0..read16(4))
        .map(|index| {
            let record = 12 + 16 * index;
            let tag: [u8; 4] = SOURCE[record..record + 4].try_into().unwrap();
            let (offset, length) = (read32(record + 8), read32(record + 12));
            (tag, SOURCE[offset..offset + length].to_vec())
        })
        .filter(|(tag, _)| {
            !matches!(
                tag,
                b"fvar" | b"gvar" | b"avar" | b"HVAR" | b"MVAR" | b"STAT"
            ) && extra.iter().all(|(extra, _)| extra != tag)
        })
        .collect();
    for (tag, data) in &mut tables {
        if tag == b"name" {
            rename(data, "Inter Variable", family);
            rename(data, "InterVariable", &family.replace(' ', ""));
        }
    }
    tables.extend(extra.iter().map(|(tag, data)| (*tag, data.to_vec())));
    tables.sort_by_key(|(tag, _)| *tag);
    let count = tables.len() as u16;
    let selector = 15 - count.leading_zeros() as u16;
    let range = (1 << selector) * 16;
    let mut font = SOURCE[..4].to_vec();
    for value in [count, range, selector, count * 16 - range] {
        font.extend(value.to_be_bytes());
    }
    let mut body = Vec::new();
    for (tag, data) in &tables {
        let offset = 12 + 16 * tables.len() + body.len();
        font.extend(tag);
        font.extend(0_u32.to_be_bytes());
        font.extend((offset as u32).to_be_bytes());
        font.extend((data.len() as u32).to_be_bytes());
        body.extend(data);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    font.extend(body);
    font
}

/// Replaces `from` with `to` (as long) in a `name` table, in its one-byte and UTF-16 records.
fn rename(data: &mut [u8], from: &str, to: &str) {
    assert_eq!(from.len(), to.len());
    let utf16 =
        |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_be_bytes).collect() };
    for (from, to) in [
        (from.as_bytes().to_vec(), to.as_bytes().to_vec()),
        (utf16(from), utf16(to)),
    ] {
        let mut at = 0;
        while let Some(found) = data[at..]
            .windows(from.len())
            .position(|window| window == from)
        {
            data[at + found..at + found + from.len()].copy_from_slice(&to);
            at += found + from.len();
        }
    }
}

fn engine_with_test_fonts() -> TextEngine {
    // COLR version 0 without glyphs.
    let colr = [0_u8, 0, 0, 0, 0, 0, 0, 14, 0, 0, 0, 14, 0, 0];
    let mut engine = TextEngine::new();
    for font in [
        single_face_font(ONE_FACE, &[]),
        single_face_font(COLOR_FACE, &[(*b"COLR", &colr)]),
    ] {
        engine
            .fonts
            .collection
            .register_fonts(parley::fontique::Blob::new(Arc::new(font)), None);
    }
    engine
}

#[derive(Debug, PartialEq)]
enum Painted {
    Glyphs {
        transform: Affine,
        color: [u8; 4],
        glyphs: Vec<(u32, f32, f32)>,
    },
    Layer(f32),
    Pop,
}

#[derive(Default)]
struct PaintLog {
    painted: Vec<Painted>,
    images: Vec<vello::peniko::ImageData>,
}

type GlyphRun<'a> = (Affine, &'a [(u32, f32, f32)]);

impl PaintLog {
    fn glyph_runs(&self) -> Vec<GlyphRun<'_>> {
        self.painted
            .iter()
            .filter_map(|painted| match painted {
                Painted::Glyphs {
                    transform, glyphs, ..
                } => Some((*transform, glyphs.as_slice())),
                _ => None,
            })
            .collect()
    }
}

impl PaintTarget for PaintLog {
    fn box_shadow(&mut self, _: Affine, _: Rect, _: Rect, _: Color, _: f64, _: f64, _: bool) {}
    fn fill<S: vello::kurbo::Shape>(&mut self, _: Fill, _: Affine, _: Color, _: &S) {}
    fn stroke<S: vello::kurbo::Shape>(&mut self, _: &Stroke, _: Affine, _: Color, _: &S) {}
    fn push_clip<S: vello::kurbo::Shape>(&mut self, _: Fill, _: Affine, _: &S) {}
    fn push_opacity<S: vello::kurbo::Shape>(&mut self, alpha: f32, _: Affine, _: &S) {
        self.painted.push(Painted::Layer(alpha));
    }
    fn pop_layer(&mut self) {
        self.painted.push(Painted::Pop);
    }
    fn draw_image(&mut self, _: &str, image: &vello::peniko::ImageData, _: Affine) {
        self.images.push(image.clone());
    }
    fn draw_glyphs(
        &mut self,
        _: &vello::peniko::FontData,
        _: f32,
        _: &[i16],
        transform: Affine,
        color: Color,
        glyphs: &[PaintGlyph],
    ) {
        self.painted.push(Painted::Glyphs {
            transform,
            color: color.to_rgba8().to_u8_array(),
            glyphs: glyphs
                .iter()
                .map(|glyph| (glyph.id, glyph.x, glyph.y))
                .collect(),
        });
    }
}

fn label(text: &str, style: serde_json::Value) -> Node {
    serde_json::from_value(json!({"id": "label", "kind": "text", "text": text, "style": style}))
        .unwrap()
}

fn painted(style: serde_json::Value, color: Color) -> PaintLog {
    let node = label("Hamburgefonts", style);
    let mut engine = engine_with_test_fonts();
    engine.prepare(&node);
    engine.measure(node.key, None);
    let mut target = PaintLog::default();
    engine.draw(
        &mut target,
        &node,
        TextDrawArea {
            origin: (10.0, 20.0),
            width: 400.0,
            visible_y: (0.0, 100.0),
            scroll_x: 0.0,
            editing: false,
        },
        color,
        1.0,
    );
    target
}

#[test]
fn faux_bold_and_italic_are_drawn_where_the_family_lacks_the_face() {
    let plain = painted(
        json!({"fontFamily": ONE_FACE, "fontSize": 20}),
        Color::BLACK,
    );
    let plain = plain.glyph_runs();
    assert_eq!(plain.len(), 1, "one run of the regular face");

    let bold = painted(
        json!({"fontFamily": ONE_FACE, "fontSize": 20, "fontWeight": 700}),
        Color::BLACK,
    );
    let bold = bold.glyph_runs();
    assert_eq!(
        bold.len(),
        2,
        "a faux bold run is drawn twice, the second time shifted sideways"
    );
    let (first, second) = (bold[0], bold[1]);
    assert_eq!(first.1, second.1, "the same glyphs both times");
    let shift = second.0.translation().x - first.0.translation().x;
    assert!(shift > 0.0 && shift < 2.0, "shifted by {shift}");
    assert_eq!(second.0.translation().y, first.0.translation().y);

    let italic = painted(
        json!({"fontFamily": ONE_FACE, "fontSize": 20, "fontStyle": "italic"}),
        Color::BLACK,
    );
    let italic = italic.glyph_runs();
    assert_eq!(italic.len(), 1);
    let (slanted, glyphs) = italic[0];
    let (upright, upright_glyphs) = plain[0];
    assert_eq!(
        glyphs, upright_glyphs,
        "slanting changes no glyph or position"
    );
    let &(_, x, y) = glyphs.last().unwrap();
    let origin = Point::new(f64::from(x), f64::from(y));
    let above = Point::new(origin.x, origin.y - 10.0);
    let on_baseline = slanted * origin;
    assert!(
        (on_baseline - upright * origin).hypot() < 1e-6,
        "glyph origins stay on the baseline where upright text has them"
    );
    assert!(
        (slanted * above).x > on_baseline.x,
        "a point above the baseline leans right"
    );
}

#[test]
fn translucent_faux_bold_blends_its_two_passes_once() {
    let half = Color::from_rgba8(20, 40, 60, 128);
    let bold = painted(
        json!({"fontFamily": ONE_FACE, "fontSize": 20, "fontWeight": 700}),
        half,
    );
    let opaque = [20, 40, 60, 255];
    match bold.painted.as_slice() {
        [
            Painted::Layer(alpha),
            Painted::Glyphs { color: first, .. },
            Painted::Glyphs { color: second, .. },
            Painted::Pop,
        ] => {
            assert!((alpha - 128.0 / 255.0).abs() < 1e-3, "layer alpha {alpha}");
            assert_eq!(
                (*first, *second),
                (opaque, opaque),
                "opaque inside the layer"
            );
        }
        other => panic!("both passes inside one layer of the colour's alpha: {other:?}"),
    }
    let solid = painted(
        json!({"fontFamily": ONE_FACE, "fontSize": 20, "fontWeight": 700}),
        Color::BLACK,
    );
    assert!(
        !solid
            .painted
            .iter()
            .any(|painted| matches!(painted, Painted::Layer(_))),
        "an opaque colour needs no layer"
    );
}

#[test]
fn colour_fonts_get_no_faux_bold() {
    let bold = painted(
        json!({"fontFamily": COLOR_FACE, "fontSize": 20, "fontWeight": 700}),
        Color::BLACK,
    );
    assert_eq!(
        bold.glyph_runs().len(),
        1,
        "a colour (emoji) font is drawn once, not smeared by a second pass"
    );
}

#[test]
fn blurred_shadows_of_faux_italic_text_slant() {
    // Where a tall stem's ink sits across the top and the bottom rows of the shadow image.
    let lean = |style: serde_json::Value| -> f64 {
        let node = label("l", style);
        let mut engine = engine_with_test_fonts();
        engine.prepare(&node);
        engine.measure(node.key, None);
        let mut target = PaintLog::default();
        engine.draw_shadow(&mut target, &node, (10.0, 10.0), Color::BLACK, 1.0, 1.0);
        let image = target.images.pop().expect("a blurred shadow image");
        let (width, height) = (image.width as usize, image.height as usize);
        let pixels = image.data.data();
        let centre = |rows: std::ops::Range<usize>| {
            let (mut sum, mut weight) = (0.0, 0.0);
            for y in rows {
                for x in 0..width {
                    let alpha = f64::from(pixels[(y * width + x) * 4 + 3]);
                    sum += alpha * x as f64;
                    weight += alpha;
                }
            }
            sum / weight
        };
        centre(0..height / 3) - centre(height - height / 3..height)
    };
    let upright = lean(json!({"fontFamily": ONE_FACE, "fontSize": 60}));
    let italic = lean(json!({"fontFamily": ONE_FACE, "fontSize": 60, "fontStyle": "italic"}));
    assert!(
        upright.abs() < 1.0,
        "an upright stem stands straight: {upright}"
    );
    assert!(italic > 4.0, "a faux italic stem leans right: {italic}");
}

fn wrapped_textarea(value: &str, others: Vec<Node>) -> crate::tree::Tree {
    let mut field: Node = serde_json::from_value(json!({
        "id": "field", "kind": "textarea",
        "style": {"width": 240, "height": 120, "fontSize": 14, "userSelect": "text"}
    }))
    .unwrap();
    field.extra_mut().value = Some(value.into());
    let mut children = vec![field];
    children.extend(others);
    let root: Node = serde_json::from_value(json!({
        "id": "root", "kind": "window", "style": {}, "children": children
    }))
    .unwrap();
    let mut tree = crate::tree::Tree::new(root);
    tree.compute(300.0, 260.0).unwrap();
    let _ = tree.focus("field");
    tree
}

const WRAPPING: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda";

#[test]
fn hovering_other_text_keeps_the_caret_at_a_soft_wrapped_line_end() {
    let mut link = label("Open the docs", json!({"fontSize": 16}));
    link.id = "para".into();
    link.extra_mut().runs =
        crate::protocol::runs_from_json(json!([{"start": 0, "end": 4, "style": {}, "id": "open"}]));
    let mut tree = wrapped_textarea(WRAPPING, vec![link]);
    tree.key("End");
    let end = tree.ime_cursor_area().unwrap();
    let rect = tree.entries["para"].rect;
    tree.pointer_move(rect.x0 + 6.0, (rect.y0 + rect.y1) / 2.0);
    assert_eq!(
        tree.text_run_at_pointer(),
        Some(("para".into(), "open".into())),
        "the hover probe hit-tested the link"
    );
    assert_eq!(tree.ime_cursor_area().unwrap(), end, "the caret stayed put");
}

#[test]
fn an_assistive_tool_scrolling_to_text_keeps_the_caret_at_a_soft_wrapped_line_end() {
    let mut tree = wrapped_textarea(WRAPPING, vec![]);
    tree.key("End");
    let end = tree.ime_cursor_area().unwrap();
    let _ = tree.accessibility_scroll_text_position_into_view("field", 0, None);
    assert_eq!(tree.ime_cursor_area().unwrap(), end, "the caret stayed put");
}

#[test]
fn moving_the_caret_away_and_back_puts_it_at_the_next_line_start() {
    let mut tree = wrapped_textarea(WRAPPING, vec![]);
    tree.place_caret_for_test("field", 0);
    let first_line = tree.ime_cursor_area().unwrap();
    tree.key("End");
    let caret = tree.caret_for_test();
    tree.key("ArrowRight");
    tree.key("ArrowLeft");
    assert_eq!(tree.caret_for_test(), caret);
    let back = tree.ime_cursor_area().unwrap();
    assert!(
        back.y0 > first_line.y0 && back.x0 <= first_line.x0,
        "arrowed back, the caret is at the start of the second line: {back:?}"
    );
}

#[test]
fn a_click_past_a_hard_line_break_puts_the_caret_where_typing_inserts() {
    let value = "שלום עולם\nשלום";
    let mut node: Node = serde_json::from_value(json!({
        "id": "field", "kind": "textarea", "style": {"fontSize": 14}
    }))
    .unwrap();
    node.extra_mut().value = Some(value.into());
    let mut engine = TextEngine::new();
    engine.prepare(&node);
    let width = Some(240.0);
    engine.measure(node.key, width);
    let first = *engine.layouts[&node.key].get(0).unwrap().metrics();
    let middle = (first.block_min_coord + first.block_max_coord) / 2.0;
    // Left of the first (right-aligned) line, where its line break sits.
    let index = engine.index_at(node.key, 1.0, middle, width).unwrap();
    assert_eq!(index, value.find('\n').unwrap() + 1, "past the line break");
    let caret = engine.caret_rect(node.key, index, width).unwrap();
    assert!(
        caret.y0 >= f64::from(first.block_max_coord),
        "drawn on the second line, where typing inserts: {caret:?}"
    );
}

#[test]
fn end_on_a_soft_wrapped_line_puts_the_caret_at_the_end_of_that_line() {
    let value = WRAPPING;
    let mut tree = wrapped_textarea(value, vec![]);
    tree.place_caret_for_test("field", 0);
    let first_line = tree.ime_cursor_area().unwrap();
    tree.key("End");
    let caret = tree.caret_for_test();
    assert!(
        caret > 0 && caret < value.len(),
        "the first line wraps softly at {caret}"
    );
    let end = tree.ime_cursor_area().unwrap();
    assert_eq!(end.y0, first_line.y0, "the caret stays on the first line");
    assert!(end.x0 > first_line.x0, "at its end");

    tree.key("End");
    assert_eq!(tree.caret_for_test(), caret, "End again stays put");
    tree.key("ShiftHome");
    assert_eq!(
        tree.selected_text().as_deref(),
        Some(&value[..caret]),
        "Shift+Home from there selects the first line"
    );
}
